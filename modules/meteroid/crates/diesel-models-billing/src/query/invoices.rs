use crate::errors::IntoDbResult;
use crate::invoices::{
    ConsolidatedMemberLinesRow, DetailedInvoiceRow, InvoiceListFlags, InvoiceLockRow, InvoiceRow,
    InvoiceRowLinesPatch, InvoiceRowNew, InvoiceWithCustomerRow, UnsettledInvoiceRow,
};

use crate::lock::CustomerLock;
use crate::{DbResult, PgConn};

use crate::enums::{
    ConnectorProviderEnum, EInvoicingStatusEnum, InvoicePaymentStatus, InvoiceStatusEnum,
};
use crate::extend::connection_metadata;
use crate::extend::filtering::{ListFilter, render_list_filter};
use crate::extend::order::{OrderByParam, OrderDirection};
use crate::extend::pagination::{Paginate, PaginatedVec, PaginationRequest};
use crate::payments::PaymentTransactionRow;
use chrono::NaiveDateTime;
use common_domain::ids::{
    AliasOr, BaseId, ConnectorId, CustomerId, InvoiceId, InvoicingEntityId, ProductId,
    StoredDocumentId, SubscriptionId, TenantId,
};
use diesel::{
    BelongingToDsl, BoolExpressionMethods, JoinOnDsl, NullableExpressionMethods,
    PgTextExpressionMethods, SelectableHelper,
};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl};
use error_stack::ResultExt;

/// Whole days an invoice is past due on its customer's calendar at the instant bound between
/// the two parts: its due day is the date its `due_at` holds (`PaymentTerms::due_day_of`), never
/// re-zoned.
const OVERDUE_DAYS_FROM: &str = "((SELECT billing_day(customer_zone_at(\"customer\".\"timezone\", \
     \"customer\".\"timezone_history\", a.at), a.at) FROM (SELECT ";
const OVERDUE_DAYS_TO: &str = "::timestamptz AS at) a) - \"invoice\".\"due_at\"::date)";

/// UTC midnight `offset_days` from `day`.
fn midnight(day: chrono::NaiveDate, offset_days: i64) -> NaiveDateTime {
    common_domain::timezone::Timezone::UTC
        .start_of(day + chrono::Duration::days(offset_days))
        .naive_utc()
}

/// The static merge key of recurring drafts consolidated together, besides the customer.
#[derive(Debug, Clone, Copy)]
pub struct ConsolidationKey<'a> {
    pub invoice_date: chrono::NaiveDate,
    pub currency: &'a str,
    pub auto_advance: bool,
    pub invoicing_entity_id: InvoicingEntityId,
    pub net_terms: i32,
    pub purchase_order: Option<&'a str>,
}

impl InvoiceRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<InvoiceRow> {
        use crate::schema::invoice::dsl::invoice;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(invoice).values((
            self,
            crate::schema::invoice::created_at.eq(common_clock::now()),
        ));

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting invoice")
            .into_db_result()
    }
}

impl InvoiceRow {
    /// Locks the invoice's customer, then the invoice (`crate::lock`).
    pub async fn select_for_update_by_id(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_invoice_id: InvoiceId,
    ) -> DbResult<InvoiceLockRow> {
        use crate::customers::CustomerRow;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let invoice_customer_id: common_domain::ids::CustomerId = i_dsl::invoice
            .select(i_dsl::customer_id)
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::id.eq(param_invoice_id))
            .first(conn)
            .await
            .attach("Error while fetching invoice customer_id")
            .into_db_result()?;
        let lock = CustomerRow::lock(conn, param_tenant_id, invoice_customer_id).await?;
        let invoice = Self::lock_by_id(conn, &lock, param_invoice_id).await?;
        Ok(InvoiceLockRow { lock, invoice })
    }

    /// Locks the invoice's customer only (`crate::lock`).
    pub async fn lock_customer_of(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_invoice_id: InvoiceId,
    ) -> DbResult<CustomerLock> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let customer: common_domain::ids::CustomerId = i_dsl::invoice
            .select(i_dsl::customer_id)
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::id.eq(param_invoice_id))
            .first(conn)
            .await
            .attach("Error while fetching invoice customer_id")
            .into_db_result()?;
        crate::customers::CustomerRow::lock(conn, param_tenant_id, customer).await
    }

    /// FOR UPDATE, not NO KEY: drafts are deleted.
    pub async fn lock_by_id(
        conn: &mut PgConn,
        lock: &CustomerLock,
        param_invoice_id: InvoiceId,
    ) -> DbResult<InvoiceRow> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let invoice_query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(lock.tenant_id()))
            .filter(i_dsl::id.eq(param_invoice_id))
            .for_update();

        let invoice_query = crate::debug_sql(invoice_query);

        let invoice: InvoiceRow = invoice_query
            .first(conn)
            .await
            .attach("Error while locking invoice by id")
            .into_db_result()?;
        lock.covers(conn, invoice.tenant_id, invoice.customer_id)?;
        Ok(invoice)
    }

    /// Get the backdate_invoices flag from the subscription (if any)
    pub async fn get_subscription_backdate_flag(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> DbResult<bool> {
        use crate::schema::subscription::dsl as s_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = s_dsl::subscription
            .select(s_dsl::backdate_invoices)
            .filter(s_dsl::id.eq(subscription_id))
            .filter(s_dsl::tenant_id.eq(tenant_id));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while fetching subscription backdate flag")
            .into_db_result()
    }

    /// `(subscription_id, backdate_invoices, auto_advance_invoices, grace_period_hours,
    /// consolidate_recurring_invoices)` per subscription; grace resolved via the customer's
    /// invoicing entity.
    pub async fn get_subscriptions_projection_context(
        conn: &mut PgConn,
        subscription_ids: &[SubscriptionId],
    ) -> DbResult<Vec<(SubscriptionId, bool, bool, i32, bool, Option<NaiveDateTime>)>> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::invoicing_entity::dsl as ie_dsl;
        use crate::schema::subscription::dsl as s_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = s_dsl::subscription
            .inner_join(c_dsl::customer.on(s_dsl::customer_id.eq(c_dsl::id)))
            .inner_join(ie_dsl::invoicing_entity.on(c_dsl::invoicing_entity_id.eq(ie_dsl::id)))
            .filter(s_dsl::id.eq_any(subscription_ids))
            .select((
                s_dsl::id,
                s_dsl::backdate_invoices,
                s_dsl::auto_advance_invoices,
                ie_dsl::grace_period_hours,
                ie_dsl::consolidate_recurring_invoices,
                s_dsl::terminated_at,
            ));

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while fetching subscriptions projection context")
            .into_db_result()
    }

    pub async fn find_child_id_by_parent(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_parent_invoice_id: InvoiceId,
    ) -> DbResult<Option<InvoiceId>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::parent_invoice_id.eq(param_parent_invoice_id))
            .select(i_dsl::id)
            .first::<InvoiceId>(conn)
            .await
            .optional()
            .attach("Error while finding child invoice by parent id")
            .into_db_result()
    }

    /// Batch form of [`Self::find_child_id_by_parent`], returning `(parent_id, child_id)` pairs
    /// for the parents that have a correction. Keeps list endpoints at one query per page.
    pub async fn find_child_ids_by_parents(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_parent_invoice_ids: &[InvoiceId],
    ) -> DbResult<Vec<(InvoiceId, InvoiceId)>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if param_parent_invoice_ids.is_empty() {
            return Ok(vec![]);
        }

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::parent_invoice_id.eq_any(param_parent_invoice_ids))
            .select((i_dsl::parent_invoice_id.assume_not_null(), i_dsl::id))
            .load::<(InvoiceId, InvoiceId)>(conn)
            .await
            .attach("Error while finding child invoices by parent ids")
            .into_db_result()
    }

    pub async fn find_by_id(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_invoice_id: InvoiceId,
    ) -> DbResult<InvoiceRow> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::id.eq(param_invoice_id));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding invoice by id")
            .into_db_result()
    }

    /// Sets only the `custom_properties` bag on an invoice. Allowed at any status: custom
    /// properties are external workflow metadata (e.g. tax-filing / accounting-export status) that
    /// legitimately changes after finalization, unlike the invoice's financial content.
    /// Returns `None` only when the invoice doesn't exist.
    pub async fn update_custom_properties(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_invoice_id: InvoiceId,
        custom_properties: serde_json::Value,
    ) -> DbResult<Option<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::id.eq(param_invoice_id))
            .set(i_dsl::custom_properties.eq(custom_properties));

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .optional()
            .attach("Error while updating invoice custom_properties")
            .into_db_result()
    }

    /// Stamps (or clears, with `None`) the collection decision; the only writer of the column.
    pub async fn set_auto_charge_requested(
        conn: &mut PgConn,
        param_invoice_id: InvoiceId,
        param_tenant_id: TenantId,
        requested_at: Option<NaiveDateTime>,
    ) -> DbResult<usize> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::id.eq(param_invoice_id))
            .set(i_dsl::auto_charge_requested_at.eq(requested_at));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while setting invoice auto_charge_requested_at")
            .into_db_result()
    }

    pub async fn find_detailed_by_id(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_invoice_id: InvoiceId,
    ) -> DbResult<DetailedInvoiceRow> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::invoice::dsl as i_dsl;
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::product_family::dsl as pf_dsl;
        use crate::schema::subscription::dsl as s_dsl;

        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .inner_join(c_dsl::customer.on(i_dsl::customer_id.eq(c_dsl::id)))
            .left_join(s_dsl::subscription.on(i_dsl::subscription_id.eq(s_dsl::id.nullable())))
            .left_join(pv_dsl::plan_version.on(s_dsl::plan_version_id.eq(pv_dsl::id)))
            .left_join(p_dsl::plan.on(pv_dsl::plan_id.eq(p_dsl::id)))
            .left_join(pf_dsl::product_family.on(p_dsl::product_family_id.eq(pf_dsl::id)))
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::id.eq(param_invoice_id))
            .select(DetailedInvoiceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding invoice by id")
            .into_db_result()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_customer_id: Option<CustomerId>,
        param_subscription_id: Option<SubscriptionId>,
        param_status: Option<InvoiceStatusEnum>,
        param_payment_status: Option<InvoicePaymentStatus>,
        param_einvoicing_status: Option<EInvoicingStatusEnum>,
        flags: InvoiceListFlags,
        param_issued_only: bool,
        param_query: Option<String>,
        filters: Vec<ListFilter>,
        order_by: Option<&str>,
        pagination: PaginationRequest,
    ) -> DbResult<PaginatedVec<InvoiceWithCustomerRow>> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::invoice::dsl as i_dsl;
        use crate::schema::invoice_finalize_failure::dsl as f_dsl;

        // Joined on its key and read only by `blocked`: unused, the planner drops the join.
        let mut query = i_dsl::invoice
            .inner_join(c_dsl::customer.on(i_dsl::customer_id.eq(c_dsl::id)))
            .left_join(
                f_dsl::invoice_finalize_failure.on(f_dsl::invoice_id
                    .eq(i_dsl::id)
                    .and(f_dsl::tenant_id.eq(i_dsl::tenant_id))),
            )
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .select(InvoiceWithCustomerRow::as_select())
            .into_boxed();

        // Hide consolidated children from customer/global listings (the parent represents them).
        // A subscription-scoped listing keeps them, so a subscription still shows its own
        // contribution (linked to the consolidated parent it was merged into).
        if param_subscription_id.is_none() {
            query = query.filter(i_dsl::consolidated_into_invoice_id.is_null());
        }

        if let Some(param_customer_id) = param_customer_id {
            query = query.filter(i_dsl::customer_id.eq(param_customer_id));
        }

        if let Some(param_subscription_id) = param_subscription_id {
            let parents =
                Self::consolidated_parent_ids(conn, param_tenant_id, param_subscription_id).await?;
            query = query.filter(
                i_dsl::subscription_id
                    .eq(param_subscription_id)
                    .or(i_dsl::id.eq_any(parents)),
            );
        }

        if let Some(param_status) = param_status {
            query = query.filter(i_dsl::status.eq(param_status));
        }

        if let Some(param_payment_status) = param_payment_status {
            query = query.filter(i_dsl::payment_status.eq(param_payment_status));
        }

        if let Some(param_einvoicing_status) = param_einvoicing_status {
            query = query.filter(i_dsl::einvoicing_status.eq(param_einvoicing_status));
        }

        // Overdue as the receivables count it: finalized, still owed, due before the day of `at`
        // on the invoice customer's calendar.
        if let Some(at) = flags.overdue_at {
            query = query
                .filter(i_dsl::status.eq(InvoiceStatusEnum::Finalized))
                .filter(i_dsl::payment_status.eq_any([
                    InvoicePaymentStatus::Unpaid,
                    InvoicePaymentStatus::PartiallyPaid,
                    InvoicePaymentStatus::Errored,
                ]))
                .filter(i_dsl::amount_due.gt(0))
                .filter(i_dsl::voided_at.is_null())
                .filter(i_dsl::marked_as_uncollectible_at.is_null())
                .filter(i_dsl::consolidated_into_invoice_id.is_null())
                .filter(
                    diesel::dsl::sql::<diesel::sql_types::Bool>(OVERDUE_DAYS_FROM)
                        .bind::<diesel::sql_types::Timestamptz, _>(at.and_utc())
                        .sql(OVERDUE_DAYS_TO)
                        .sql(" > 0"),
                );
            // No customer's day is more than one day from the UTC day of `at`: these bounds on the
            // column let its index narrow the rows before each customer's day is read.
            let utc_day = common_domain::timezone::Timezone::UTC.day_of(at.and_utc());
            let fewest_days = flags.overdue_min_days.unwrap_or(1);
            query = query.filter(i_dsl::due_at.lt(midnight(utc_day, 2 - i64::from(fewest_days))));
            if let Some(max_days) = flags.overdue_max_days {
                query = query.filter(i_dsl::due_at.ge(midnight(utc_day, -1 - i64::from(max_days))));
            }
            if let Some(min_days) = flags.overdue_min_days {
                query = query.filter(
                    diesel::dsl::sql::<diesel::sql_types::Bool>(OVERDUE_DAYS_FROM)
                        .bind::<diesel::sql_types::Timestamptz, _>(at.and_utc())
                        .sql(OVERDUE_DAYS_TO)
                        .sql(" >= ")
                        .bind::<diesel::sql_types::Integer, _>(
                            i32::try_from(min_days).unwrap_or(i32::MAX),
                        ),
                );
            }
            if let Some(max_days) = flags.overdue_max_days {
                query = query.filter(
                    diesel::dsl::sql::<diesel::sql_types::Bool>(OVERDUE_DAYS_FROM)
                        .bind::<diesel::sql_types::Timestamptz, _>(at.and_utc())
                        .sql(OVERDUE_DAYS_TO)
                        .sql(" <= ")
                        .bind::<diesel::sql_types::Integer, _>(
                            i32::try_from(max_days).unwrap_or(i32::MAX),
                        ),
                );
            }
        }

        if flags.blocked {
            query = query
                .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
                .filter(f_dsl::invoice_id.nullable().is_not_null());
        }

        // In payment recovery: a failed payment whose retry is scheduled, the invoice still owed.
        if flags.in_recovery {
            query = query
                .filter(i_dsl::status.eq(InvoiceStatusEnum::Finalized))
                .filter(i_dsl::payment_status.eq_any([
                    InvoicePaymentStatus::Unpaid,
                    InvoicePaymentStatus::PartiallyPaid,
                    InvoicePaymentStatus::Errored,
                ]))
                .filter(i_dsl::amount_due.gt(0))
                .filter(i_dsl::voided_at.is_null())
                .filter(i_dsl::marked_as_uncollectible_at.is_null())
                .filter(i_dsl::consolidated_into_invoice_id.is_null())
                .filter(i_dsl::next_payment_attempt_at.is_not_null());
        }

        // "Issued" = anything a customer should see: everything except a not-yet-finalized Draft or
        // a terminal Closed (a period that settled with nothing to bill). Both are the only statuses
        // that lack `finalized_at`, so gate on that instead of enumerating statuses — this keeps
        // pagination correct (the filter runs in SQL, not after the page is fetched) and excludes
        // any future non-issued state automatically.
        if param_issued_only {
            query = query.filter(i_dsl::finalized_at.is_not_null());
        }

        if let Some(param_query) = param_query
            && !param_query.trim().is_empty()
        {
            let pattern = format!("%{param_query}%");
            query = query.filter(
                c_dsl::name
                    .ilike(pattern.clone())
                    .or(i_dsl::invoice_number.ilike(pattern)),
            );
        }

        for f in filters {
            query = query.filter(render_list_filter(f, "invoice.custom_properties"));
        }

        let order = OrderByParam::parse(order_by, "billing_period_start.desc");

        match (order.column.as_str(), order.direction) {
            ("created_at", OrderDirection::Asc) => {
                query = query.order((i_dsl::created_at.asc(), i_dsl::id.asc()))
            }
            ("created_at", OrderDirection::Desc) => {
                query = query.order((i_dsl::created_at.desc(), i_dsl::id.desc()))
            }
            ("invoice_number", OrderDirection::Asc) => {
                query = query.order((i_dsl::invoice_number.asc(), i_dsl::id.asc()))
            }
            ("invoice_number", OrderDirection::Desc) => {
                query = query.order((i_dsl::invoice_number.desc(), i_dsl::id.desc()))
            }
            ("customer_name", OrderDirection::Asc) => {
                query = query.order((c_dsl::name.asc(), i_dsl::id.asc()))
            }
            ("customer_name", OrderDirection::Desc) => {
                query = query.order((c_dsl::name.desc(), i_dsl::id.desc()))
            }
            ("amount", OrderDirection::Asc) => {
                query = query.order((i_dsl::total.asc(), i_dsl::id.asc()))
            }
            ("amount", OrderDirection::Desc) => {
                query = query.order((i_dsl::total.desc(), i_dsl::id.desc()))
            }
            ("invoice_date", OrderDirection::Asc) => {
                query = query.order((i_dsl::invoice_date.asc(), i_dsl::id.asc()))
            }
            ("invoice_date", OrderDirection::Desc) => {
                query = query.order((i_dsl::invoice_date.desc(), i_dsl::id.desc()))
            }
            ("billing_period_start", OrderDirection::Asc) => {
                query = query.order((i_dsl::billing_period_start.asc(), i_dsl::id.asc()))
            }
            ("billing_period_start", OrderDirection::Desc) => {
                query = query.order((i_dsl::billing_period_start.desc(), i_dsl::id.desc()))
            }
            ("status", OrderDirection::Asc) => {
                query = query.order((i_dsl::status.asc(), i_dsl::id.asc()))
            }
            ("status", OrderDirection::Desc) => {
                query = query.order((i_dsl::status.desc(), i_dsl::id.desc()))
            }
            ("payment_status", OrderDirection::Asc) => {
                query = query.order((i_dsl::payment_status.asc(), i_dsl::id.asc()))
            }
            ("payment_status", OrderDirection::Desc) => {
                query = query.order((i_dsl::payment_status.desc(), i_dsl::id.desc()))
            }
            _ => query = query.order((i_dsl::billing_period_start.desc(), i_dsl::id.desc())),
        }

        let paginated_query = query.paginate(pagination);

        let paginated_query = crate::debug_sql(paginated_query);

        paginated_query
            .load_and_count_pages(conn)
            .await
            .attach("Error while fetching invoices")
            .into_db_result()
    }

    /// The issued supplies whose tax point (`invoice_date`) falls within `[from, to]`: finalized
    /// or uncollectible, consolidated children left to their parent, in `(invoice_date, id)`
    /// order. A page resumes after `after`, the previous page's last `(invoice_date, id)`.
    pub async fn list_for_tax_report_page(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        param_invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(chrono::NaiveDate, InvoiceId)>,
        limit: i64,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::consolidated_into_invoice_id.is_null())
            .filter(i_dsl::status.eq_any(vec![
                InvoiceStatusEnum::Finalized,
                InvoiceStatusEnum::Uncollectible,
            ]))
            .filter(i_dsl::invoice_date.ge(from))
            .filter(i_dsl::invoice_date.le(to))
            .select(InvoiceRow::as_select())
            .into_boxed();

        if let Some(entity_id) = param_invoicing_entity_id {
            query = query.filter(i_dsl::invoicing_entity_id.eq(entity_id));
        }

        // Keyset cursor: strictly after (date, id) under the (invoice_date, id) order.
        if let Some((after_date, after_id)) = after {
            query = query.filter(
                i_dsl::invoice_date.gt(after_date).or(i_dsl::invoice_date
                    .eq(after_date)
                    .and(i_dsl::id.gt(after_id))),
            );
        }

        query
            .order((i_dsl::invoice_date.asc(), i_dsl::id.asc()))
            .limit(limit)
            .load(conn)
            .await
            .attach("Error while fetching a tax report page")
            .into_db_result()
    }

    /// The invoices issued (finalized, voided or written off since) with an `invoice_date` within
    /// `[from, to]`, consolidated children left to their parent, in `(invoice_date, id)` order
    /// after `after`.
    pub async fn list_issued_page(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        from: chrono::NaiveDate,
        to: chrono::NaiveDate,
        param_invoicing_entity_id: Option<InvoicingEntityId>,
        after: Option<(chrono::NaiveDate, InvoiceId)>,
        limit: i64,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::consolidated_into_invoice_id.is_null())
            .filter(i_dsl::finalized_at.is_not_null())
            .filter(i_dsl::invoice_date.ge(from))
            .filter(i_dsl::invoice_date.le(to))
            .select(InvoiceRow::as_select())
            .into_boxed();

        if let Some(entity_id) = param_invoicing_entity_id {
            query = query.filter(i_dsl::invoicing_entity_id.eq(entity_id));
        }
        if let Some((after_date, after_id)) = after {
            query = query.filter(
                i_dsl::invoice_date.gt(after_date).or(i_dsl::invoice_date
                    .eq(after_date)
                    .and(i_dsl::id.gt(after_id))),
            );
        }

        query
            .order((i_dsl::invoice_date.asc(), i_dsl::id.asc()))
            .limit(limit)
            .load(conn)
            .await
            .attach("Error while fetching a page of issued invoices")
            .into_db_result()
    }

    /// The tenant's invoices among `ids`, in `(invoice_date, id)` order.
    pub async fn list_of_tenant_by_ids(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        ids: &[InvoiceId],
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if ids.is_empty() {
            return Ok(Vec::new());
        }
        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::id.eq_any(ids.to_vec()))
            .order((i_dsl::invoice_date.asc(), i_dsl::id.asc()))
            .select(InvoiceRow::as_select())
            .load(conn)
            .await
            .attach("Error while fetching the tenant's invoices by ids")
            .into_db_result()
    }

    pub async fn list_with_transactions(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_customer_id: Option<AliasOr<CustomerId>>,
        param_subscription_id: Option<SubscriptionId>,
        param_statuses: Option<Vec<InvoiceStatusEnum>>,
        param_einvoicing_status: Option<EInvoicingStatusEnum>,
        param_query: Option<String>,
        order_by: Option<&str>,
        pagination: PaginationRequest,
    ) -> DbResult<PaginatedVec<(InvoiceWithCustomerRow, Vec<PaymentTransactionRow>)>> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = i_dsl::invoice
            .inner_join(c_dsl::customer.on(i_dsl::customer_id.eq(c_dsl::id)))
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .select(InvoiceWithCustomerRow::as_select())
            .into_boxed();

        // Hide consolidated children from customer/global listings (the parent represents them);
        // keep them in a subscription-scoped listing so the subscription shows its contribution.
        if param_subscription_id.is_none() {
            query = query.filter(i_dsl::consolidated_into_invoice_id.is_null());
        }

        if let Some(param_customer_id) = param_customer_id {
            match param_customer_id {
                AliasOr::Id(id) => {
                    query = query.filter(
                        i_dsl::customer_id
                            .eq(id)
                            .or(c_dsl::alias.eq(id.as_base62())),
                    );
                }
                AliasOr::Alias(alias) => {
                    query = query.filter(c_dsl::alias.eq(alias));
                }
            };
        }

        if let Some(param_subscription_id) = param_subscription_id {
            let parents =
                Self::consolidated_parent_ids(conn, param_tenant_id, param_subscription_id).await?;
            query = query.filter(
                i_dsl::subscription_id
                    .eq(param_subscription_id)
                    .or(i_dsl::id.eq_any(parents)),
            );
        }

        if let Some(param_statuses) = param_statuses {
            query = query.filter(i_dsl::status.eq_any(param_statuses));
        }

        if let Some(param_einvoicing_status) = param_einvoicing_status {
            query = query.filter(i_dsl::einvoicing_status.eq(param_einvoicing_status));
        }

        if let Some(param_query) = param_query
            && !param_query.trim().is_empty()
        {
            let pattern = format!("%{param_query}%");
            query = query.filter(
                c_dsl::name
                    .ilike(pattern.clone())
                    .or(i_dsl::invoice_number.ilike(pattern)),
            );
        }

        let order = OrderByParam::parse(order_by, "billing_period_start.desc");

        match (order.column.as_str(), order.direction) {
            ("created_at", OrderDirection::Asc) => {
                query = query.order((i_dsl::created_at.asc(), i_dsl::id.asc()))
            }
            ("created_at", OrderDirection::Desc) => {
                query = query.order((i_dsl::created_at.desc(), i_dsl::id.desc()))
            }
            ("invoice_number", OrderDirection::Asc) => {
                query = query.order((i_dsl::invoice_number.asc(), i_dsl::id.asc()))
            }
            ("invoice_number", OrderDirection::Desc) => {
                query = query.order((i_dsl::invoice_number.desc(), i_dsl::id.desc()))
            }
            ("customer_name", OrderDirection::Asc) => {
                query = query.order((c_dsl::name.asc(), i_dsl::id.asc()))
            }
            ("customer_name", OrderDirection::Desc) => {
                query = query.order((c_dsl::name.desc(), i_dsl::id.desc()))
            }
            ("amount", OrderDirection::Asc) => {
                query = query.order((i_dsl::total.asc(), i_dsl::id.asc()))
            }
            ("amount", OrderDirection::Desc) => {
                query = query.order((i_dsl::total.desc(), i_dsl::id.desc()))
            }
            ("invoice_date", OrderDirection::Asc) => {
                query = query.order((i_dsl::invoice_date.asc(), i_dsl::id.asc()))
            }
            ("invoice_date", OrderDirection::Desc) => {
                query = query.order((i_dsl::invoice_date.desc(), i_dsl::id.desc()))
            }
            ("billing_period_start", OrderDirection::Asc) => {
                query = query.order((i_dsl::billing_period_start.asc(), i_dsl::id.asc()))
            }
            ("billing_period_start", OrderDirection::Desc) => {
                query = query.order((i_dsl::billing_period_start.desc(), i_dsl::id.desc()))
            }
            ("status", OrderDirection::Asc) => {
                query = query.order((i_dsl::status.asc(), i_dsl::id.asc()))
            }
            ("status", OrderDirection::Desc) => {
                query = query.order((i_dsl::status.desc(), i_dsl::id.desc()))
            }
            ("payment_status", OrderDirection::Asc) => {
                query = query.order((i_dsl::payment_status.asc(), i_dsl::id.asc()))
            }
            ("payment_status", OrderDirection::Desc) => {
                query = query.order((i_dsl::payment_status.desc(), i_dsl::id.desc()))
            }
            _ => query = query.order((i_dsl::billing_period_start.desc(), i_dsl::id.desc())),
        }

        let paginated_query = query.paginate(pagination);

        let paginated_query = crate::debug_sql(paginated_query);

        let paginated_rows: PaginatedVec<InvoiceWithCustomerRow> = paginated_query
            .load_and_count_pages(conn)
            .await
            .attach("Error while fetching invoices")
            .into_db_result()?;

        // Fetch transactions using belonging_to
        let invoices: Vec<&InvoiceRow> = paginated_rows
            .items
            .iter()
            .map(|row| &row.invoice)
            .collect();

        let transactions: Vec<PaymentTransactionRow> =
            PaymentTransactionRow::belonging_to(&invoices)
                .select(PaymentTransactionRow::as_select())
                .load(conn)
                .await
                .attach("Error while listing payment transactions for invoices")
                .into_db_result()?;

        // Group transactions by invoice
        let items: Vec<(InvoiceWithCustomerRow, Vec<PaymentTransactionRow>)> = paginated_rows
            .items
            .into_iter()
            .map(|invoice_row| {
                let txs: Vec<PaymentTransactionRow> = transactions
                    .iter()
                    .filter(|tx| tx.invoice_id == Some(invoice_row.invoice.id))
                    .cloned()
                    .collect();
                (invoice_row, txs)
            })
            .collect();

        Ok(PaginatedVec {
            total_results: paginated_rows.total_results,
            total_is_lower_bound: paginated_rows.total_is_lower_bound,
            total_pages: paginated_rows.total_pages,
            items,
        })
    }

    pub async fn list_by_ids(
        conn: &mut PgConn,
        param_invoice_ids: Vec<InvoiceId>,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::id.eq_any(param_invoice_ids))
            .select(InvoiceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while fetching invoices by ids")
            .into_db_result()
    }

    pub async fn list_detailed_by_ids(
        conn: &mut PgConn,
        param_invoice_ids: Vec<InvoiceId>,
    ) -> DbResult<Vec<DetailedInvoiceRow>> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::invoice::dsl as i_dsl;
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::product_family::dsl as pf_dsl;
        use crate::schema::subscription::dsl as s_dsl;

        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .inner_join(c_dsl::customer.on(i_dsl::customer_id.eq(c_dsl::id)))
            .left_join(s_dsl::subscription.on(i_dsl::subscription_id.eq(s_dsl::id.nullable())))
            .left_join(pv_dsl::plan_version.on(s_dsl::plan_version_id.eq(pv_dsl::id)))
            .left_join(p_dsl::plan.on(pv_dsl::plan_id.eq(p_dsl::id)))
            .left_join(pf_dsl::product_family.on(p_dsl::product_family_id.eq(pf_dsl::id)))
            .filter(i_dsl::id.eq_any(param_invoice_ids))
            .select(DetailedInvoiceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while finding invoice by id")
            .into_db_result()
    }

    pub async fn insert_invoice_batch(
        conn: &mut PgConn,
        invoices: Vec<InvoiceRowNew>,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl::invoice;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(invoice).values(
            invoices
                .iter()
                .map(|row| {
                    (
                        row,
                        crate::schema::invoice::created_at.eq(common_clock::now()),
                    )
                })
                .collect::<Vec<_>>(),
        );

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while inserting invoice")
            .into_db_result()
    }

    pub async fn finalize(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
        new_invoice_number: String,
        payment_reference: String,
        coupons: serde_json::Value,
        finalized_at: NaiveDateTime,
        invoice_date: chrono::NaiveDate,
        due_at: Option<NaiveDateTime>,
        net_terms: i32,
    ) -> DbResult<usize> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let now = common_clock::now().naive_utc();

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::status.ne_all(vec![
                InvoiceStatusEnum::Finalized,
                InvoiceStatusEnum::Void,
                InvoiceStatusEnum::Closed,
            ]))
            .set((
                i_dsl::status.eq(InvoiceStatusEnum::Finalized),
                i_dsl::data_updated_at.eq(now),
                i_dsl::finalized_at.eq(finalized_at),
                i_dsl::invoice_date.eq(invoice_date),
                i_dsl::due_at.eq(due_at),
                i_dsl::net_terms.eq(net_terms),
                i_dsl::invoice_number.eq(new_invoice_number),
                i_dsl::reference.eq(payment_reference),
                i_dsl::coupons.eq(coupons),
                // Finalized: no grace left to wait for.
                i_dsl::finalize_after.eq(None::<NaiveDateTime>),
            ));

        let query = crate::debug_sql(query);

        let updated = query
            .execute(conn)
            .await
            .attach("Error while finalizing invoice")
            .into_db_result()?;

        // Same lost-update guard as `close`: callers hold FOR UPDATE and have checked `can_edit`,
        // so a zero-row update means the invoice reached a terminal state under us. Left unchecked
        // it still bumps the invoicing entity's number counter and emits `invoice.finalized` for an
        // invoice that was never finalized.
        if updated != 1 {
            return Err(crate::errors::DatabaseError::ValidationError(format!(
                "finalize() updated {updated} rows for invoice {id}, expected exactly 1"
            ))
            .into());
        }

        Ok(updated)
    }

    /// Records when a dispute first withdrew money still lost on the invoice's payments, or
    /// clears it once none is; the earliest stamp is kept while some stays disputed.
    pub async fn sync_payment_disputed_at(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
        disputed: bool,
        at: NaiveDateTime,
    ) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let target = i_dsl::invoice
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id));
        let query = if disputed {
            diesel::update(target.filter(i_dsl::payment_disputed_at.is_null()))
                .set(i_dsl::payment_disputed_at.eq(Some(at)))
                .execute(conn)
                .await
        } else {
            diesel::update(target.filter(i_dsl::payment_disputed_at.is_not_null()))
                .set(i_dsl::payment_disputed_at.eq(None::<NaiveDateTime>))
                .execute(conn)
                .await
        };
        query
            .map(|_| ())
            .attach("Error while recording an invoice's disputed payment")
            .into_db_result()
    }

    /// Records what a finalizing invoice carried in and out, with the amount it then asks.
    pub async fn set_carried_balance(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
        carried_balance: i64,
        amount_due: i64,
    ) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::status.eq(crate::enums::InvoiceStatusEnum::Draft))
            .set((
                i_dsl::carried_balance.eq(carried_balance),
                i_dsl::amount_due.eq(amount_due),
            ))
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while recording carried balances")
            .into_db_result()
    }

    /// Moves an issued invoice's carried balance by `delta`, a credit note cancelling part of a
    /// carried debt.
    pub async fn adjust_carried_balance(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
        delta: i64,
    ) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .set(i_dsl::carried_balance.eq(i_dsl::carried_balance + delta))
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while adjusting a carried balance")
            .into_db_result()
    }

    /// Writes an issued invoice's settled state (`billing_core::settlement`): its amount due and
    /// payment status, `paid_at` when it becomes paid (kept while it stays paid, cleared once it
    /// owes again). The only writer of these columns on an issued invoice.
    pub async fn write_settlement(
        conn: &mut PgConn,
        lock: &crate::lock::CustomerLock,
        id: InvoiceId,
        amount_due: i64,
        payment_status: InvoicePaymentStatus,
        paid_at: Option<NaiveDateTime>,
    ) -> DbResult<InvoiceRow> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        lock.on(conn);
        let target = i_dsl::invoice
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(lock.tenant_id()))
            .filter(i_dsl::customer_id.eq(lock.customer_id()));
        let paid = payment_status == InvoicePaymentStatus::Paid;
        if let Some(paid_at) = paid_at.filter(|_| paid) {
            diesel::update(target)
                .set((
                    i_dsl::paid_at.eq(Some(paid_at)),
                    i_dsl::next_payment_attempt_at.eq(None::<NaiveDateTime>),
                ))
                .execute(conn)
                .await
                .attach("Error while stamping an invoice paid")
                .into_db_result()?;
        } else if !paid {
            diesel::update(target)
                .set(i_dsl::paid_at.eq(None::<NaiveDateTime>))
                .execute(conn)
                .await
                .attach("Error while clearing an invoice's paid date")
                .into_db_result()?;
        }
        diesel::update(target)
            .set((
                i_dsl::amount_due.eq(amount_due),
                i_dsl::payment_status.eq(payment_status),
            ))
            .get_result(conn)
            .await
            .attach("Error while writing an invoice's settlement")
            .into_db_result()
    }

    pub async fn save_invoice_documents(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
        pdf_document_id: StoredDocumentId,
        xml_document_id: Option<StoredDocumentId>,
        einvoicing_status: Option<EInvoicingStatusEnum>,
        einvoicing_report: Option<serde_json::Value>,
    ) -> DbResult<usize> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .set((
                i_dsl::pdf_document_id.eq(pdf_document_id),
                i_dsl::xml_document_id.eq(xml_document_id),
                i_dsl::einvoicing_status.eq(einvoicing_status),
                i_dsl::einvoicing_report.eq(einvoicing_report),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while saving invoice documents")
            .into_db_result()
    }

    /// A customer's subscription-period drafts whose stored lines may have drifted from current
    /// usage, for the billing controller's background refresh.
    ///
    /// Staleness is measured from `data_updated_at` (the last refresh), not from
    /// `invoice_date`: gating on the invoice date makes every draft older than the interval
    /// match forever, so the sweep would never converge.
    ///
    /// `horizon_days` bounds how long a draft stays worth recomputing, measured from
    /// `billing_period_start`. Period and grace are two
    /// different axes: the billing period selects events by `timestamp` (the only time bound the
    /// metering query carries), while grace is a wall-clock allowance for those events to be
    /// *ingested* before the invoice finalizes. This horizon sits on the grace axis — it is the
    /// ingestion allowance for a draft that never got one, since `auto_advance = false` schedules
    /// no finalization and would otherwise be recomputed hourly forever.
    ///
    /// Being on that axis, it must never cut in before grace itself: while an entity's grace
    /// window is open the system is still explicitly waiting for late usage on that period, so a
    /// draft stays eligible for the longer of the two. Past both, refreshing bets on late events
    /// still arriving; nothing structurally stops one (a backdated event is always in-window), but
    /// re-querying metering hourly forever on that chance is not worth it.
    ///
    /// This bounds the background refresh only: the operator's refresh action has no horizon, and
    /// every finalization path recomputes from current usage, so what is billed never depends on
    /// it — only what a draft displays beforehand.
    ///
    /// Excluded here rather than in the caller, so a large backlog of ineligible drafts can
    /// never crowd out a page:
    /// - non-`Draft` statuses — `can_edit()` is `Draft`-only, so refreshing one errors;
    /// - non-`Recurring` or subscription-less invoices — `compute_invoice` reuses their stored
    ///   lines by design, so a refresh can only cost a round trip;
    /// - consolidated children — the parent is the canonical document;
    /// - manually edited drafts — a refresh regenerates the lines the operator took ownership of;
    /// - drafts with a payment in flight — moving `amount_due` under a live intent desyncs the
    ///   invoice from the money the provider is already capturing.
    pub async fn list_refreshable_drafts_of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        stale_after_hours: i32,
        horizon_days: i64,
        limit: i64,
    ) -> DbResult<Vec<InvoiceId>> {
        use crate::schema::invoice::dsl as i_dsl;
        let query = refreshable_drafts_filter(
            stale_after_hours,
            horizon_days,
            common_clock::now().naive_utc(),
        )
        .filter(i_dsl::tenant_id.eq(tenant_id))
        .filter(i_dsl::customer_id.eq(customer_id))
        .select(i_dsl::id)
        .limit(limit);

        let query = crate::debug_sql(query);

        diesel_async::RunQueryDsl::get_results(query, conn)
            .await
            .attach("Error while listing a customer's refreshable draft invoices")
            .into_db_result()
    }

    pub async fn upsert_conn_meta(
        conn: &mut PgConn,
        provider: ConnectorProviderEnum,
        invoice_id: InvoiceId,
        connector_id: ConnectorId,
        external_id: &str,
        external_company_id: &str,
    ) -> DbResult<()> {
        connection_metadata::upsert(
            conn,
            "invoice",
            provider.as_meta_key(),
            invoice_id.as_uuid(),
            connector_id,
            external_id,
            external_company_id,
        )
        .await
        .map(|_| ())
    }

    pub async fn delete(conn: &mut PgConn, id: InvoiceId, tenant_id: TenantId) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::delete(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while deleting invoice")
            .into_db_result()
    }

    pub async fn void(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
        voided_at: NaiveDateTime,
    ) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Finalized))
            .set((
                i_dsl::status.eq(InvoiceStatusEnum::Void),
                i_dsl::voided_at.eq(voided_at),
                i_dsl::finalize_after.eq(None::<NaiveDateTime>),
                i_dsl::next_payment_attempt_at.eq(None::<NaiveDateTime>),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while voiding invoice")
            .into_db_result()?;
        Self::set_dunning_cancel_at(conn, tenant_id, id, None).await
    }

    /// Close a draft that settled with nothing to bill (no line items). A closed invoice is
    /// terminal and never receives a sequential number, so it consumes no numbering slot (no gap).
    ///
    /// The `status = Draft` guard scopes the update to a still-editable invoice. Callers hold
    /// `FOR UPDATE` and have checked `can_edit`, so exactly one row must change; updating zero
    /// means a lost update (the invoice reached a terminal state under us), which we surface as an
    /// error that rolls back the settlement rather than swallow.
    pub async fn close(conn: &mut PgConn, id: InvoiceId, tenant_id: TenantId) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
            .set((
                i_dsl::status.eq(InvoiceStatusEnum::Closed),
                i_dsl::finalize_after.eq(None::<NaiveDateTime>),
                i_dsl::next_payment_attempt_at.eq(None::<NaiveDateTime>),
            ));

        let query = crate::debug_sql(query);

        let updated = query
            .execute(conn)
            .await
            .attach("Error while closing invoice")
            .into_db_result()?;

        if updated != 1 {
            return Err(crate::errors::DatabaseError::ValidationError(format!(
                "close() updated {updated} rows for invoice {id}, expected exactly 1"
            ))
            .into());
        }

        Ok(())
    }

    /// Closes a draft an operator deleted, its lines kept: billing from facts reads them as
    /// voided (R-124). Only a draft is waived; anything else is an error.
    pub async fn waive(conn: &mut PgConn, id: InvoiceId, tenant_id: TenantId) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let now = common_clock::now().naive_utc();
        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
            .set((
                i_dsl::status.eq(InvoiceStatusEnum::Closed),
                i_dsl::waived_at.eq(now),
                i_dsl::finalize_after.eq(None::<NaiveDateTime>),
                i_dsl::next_payment_attempt_at.eq(None::<NaiveDateTime>),
            ));

        let query = crate::debug_sql(query);

        let updated = query
            .execute(conn)
            .await
            .attach("Error while waiving invoice")
            .into_db_result()?;

        if updated != 1 {
            return Err(crate::errors::DatabaseError::ValidationError(format!(
                "waive() updated {updated} rows for invoice {id}, expected exactly 1"
            ))
            .into());
        }

        Ok(())
    }

    /// False when the invoice was not finalized: nothing was written off.
    pub async fn mark_as_uncollectible(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
    ) -> DbResult<bool> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Finalized))
            .set((
                i_dsl::status.eq(InvoiceStatusEnum::Uncollectible),
                i_dsl::marked_as_uncollectible_at.eq(common_clock::now().naive_utc()),
                i_dsl::next_payment_attempt_at.eq(None::<NaiveDateTime>),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .map(|updated| updated > 0)
            .attach("Error while marking invoice as uncollectible")
            .into_db_result()
    }

    /// A written-off invoice collected again: issued and due as before it was written off.
    /// False when it was not written off.
    pub async fn reverse_write_off(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
    ) -> DbResult<bool> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Uncollectible))
            .set((
                i_dsl::status.eq(InvoiceStatusEnum::Finalized),
                i_dsl::marked_as_uncollectible_at.eq(None::<NaiveDateTime>),
            ))
            .execute(conn)
            .await
            .map(|updated| updated > 0)
            .attach("Error while reversing an invoice's write-off")
            .into_db_result()
    }

    pub async fn find_last_by_subscription_id(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
    ) -> DbResult<Option<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Finalized))
            .order(i_dsl::billing_period_start.desc())
            .limit(1)
            .select(InvoiceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding last invoice by subscription id")
            .into_db_result()
    }

    /// The ids of every invoice of the subscription, any status: what a step issued is the
    /// difference of a read before it and one after.
    pub async fn list_ids_of_subscription(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
    ) -> DbResult<Vec<InvoiceId>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .order(i_dsl::id.asc())
            .select(i_dsl::id);

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing the invoices of a subscription")
            .into_db_result()
    }

    /// Whether an invoice of the subscription's own (a consolidated member's included) billed it or
    /// may still: a draft, a voided one, or one issued for an amount. One closed with nothing to
    /// bill, or issued at zero, did not.
    pub async fn subscription_billed(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
    ) -> DbResult<bool> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel::dsl::exists;
        use diesel_models_core::run::RunQueryDsl;

        diesel::select(exists(
            i_dsl::invoice
                .filter(i_dsl::tenant_id.eq(param_tenant_id))
                .filter(i_dsl::subscription_id.eq(param_subscription_id))
                .filter(i_dsl::status.ne(InvoiceStatusEnum::Closed))
                .filter(
                    i_dsl::status
                        .eq(InvoiceStatusEnum::Draft)
                        .or(i_dsl::status.eq(InvoiceStatusEnum::Void))
                        .or(i_dsl::subtotal.ne(0))
                        .or(i_dsl::total.ne(0)),
                ),
        ))
        .get_result(conn)
        .await
        .attach("Error while checking whether the subscription was billed")
        .into_db_result()
    }

    /// The consolidated invoices the subscription's drafts were merged into: they bill it, though
    /// they carry no subscription of their own.
    pub async fn consolidated_parent_ids(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
    ) -> DbResult<Vec<InvoiceId>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::consolidated_into_invoice_id.is_not_null())
            .group_by(i_dsl::consolidated_into_invoice_id)
            .select(i_dsl::consolidated_into_invoice_id.assume_not_null());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing the consolidated invoices of a subscription")
            .into_db_result()
    }

    /// The issued invoices billing the subscription (its own, and the consolidated ones in
    /// `parent_ids`) not yet paid in full, voided or written off, oldest due first.
    pub async fn list_unsettled_by_subscription(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        parent_ids: &[InvoiceId],
    ) -> DbResult<Vec<UnsettledInvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel::PgSortExpressionMethods;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(
                i_dsl::subscription_id
                    .eq(param_subscription_id)
                    .or(i_dsl::id.eq_any(parent_ids)),
            )
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Finalized))
            .filter(i_dsl::payment_status.ne(InvoicePaymentStatus::Paid))
            .filter(i_dsl::voided_at.is_null())
            .filter(i_dsl::marked_as_uncollectible_at.is_null())
            .filter(i_dsl::consolidated_into_invoice_id.is_null())
            .order((
                i_dsl::due_at.asc().nulls_last(),
                i_dsl::invoice_date.asc(),
                i_dsl::id.asc(),
            ))
            .select(UnsettledInvoiceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing the unsettled invoices of a subscription")
            .into_db_result()
    }

    /// Those of `subscription_ids` past due at `now`: an open invoice billing them (a
    /// consolidated one their invoices went into included) is overdue on its customer's calendar,
    /// or its last payment failed.
    pub async fn list_past_due_subscription_ids(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_ids: &[SubscriptionId],
        now: chrono::DateTime<chrono::Utc>,
    ) -> DbResult<Vec<SubscriptionId>> {
        use diesel::sql_types;
        use diesel_models_core::run::RunQueryDsl;

        #[derive(diesel::QueryableByName)]
        struct PastDue {
            #[diesel(sql_type = sql_types::Uuid)]
            subscription_id: SubscriptionId,
        }

        if subscription_ids.is_empty() {
            return Ok(Vec::new());
        }
        diesel::sql_query(
            r#"
            SELECT DISTINCT COALESCE(m.subscription_id, i.subscription_id) AS subscription_id
            FROM invoice i
            LEFT JOIN invoice m
              ON i.subscription_id IS NULL
             AND m.tenant_id = i.tenant_id
             AND m.consolidated_into_invoice_id = i.id
            JOIN customer c ON c.id = i.customer_id
            WHERE i.tenant_id = $1
              AND COALESCE(m.subscription_id, i.subscription_id) = ANY($2)
              AND i.status = 'FINALIZED'
              AND i.payment_status IN ('UNPAID', 'PARTIALLY_PAID', 'ERRORED')
              AND i.amount_due > 0
              AND i.voided_at IS NULL
              AND i.marked_as_uncollectible_at IS NULL
              AND i.consolidated_into_invoice_id IS NULL
              AND (i.due_at::date < billing_day(customer_zone_at(c.timezone, c.timezone_history, $3), $3)
                   OR EXISTS (SELECT 1 FROM payment_transaction t
                              WHERE t.tenant_id = $1 AND t.invoice_id = i.id
                                AND t.status = 'FAILED'
                                AND t.payment_type IN ('PAYMENT', 'TOP_UP', 'AUTO_TOPUP')))
            "#,
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Array<sql_types::Uuid>, _>(subscription_ids)
        .bind::<sql_types::Timestamptz, _>(now)
        .load::<PastDue>(conn)
        .await
        .map(|rows| rows.into_iter().map(|row| row.subscription_id).collect())
        .attach("Error while listing past-due subscriptions")
        .into_db_result()
    }

    /// The lines the subscription contributed to each of `parent_ids`.
    pub async fn list_member_lines(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        parent_ids: &[InvoiceId],
    ) -> DbResult<Vec<ConsolidatedMemberLinesRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if parent_ids.is_empty() {
            return Ok(Vec::new());
        }
        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::consolidated_into_invoice_id.eq_any(parent_ids))
            .select(ConsolidatedMemberLinesRow::as_select());

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while listing the consolidated lines of a subscription")
            .into_db_result()
    }

    /// Whether an invoice of the subscription other than `except` bills a credit line of one of its
    /// one-time ("once") credit components or add-ons of `product_id`. A void invoice (or a draft
    /// merged into a voided consolidated invoice) counts only while the credit its line granted
    /// was not taken back whole: credit that lapsed or was spent before the void is never granted
    /// twice.
    pub async fn subscription_billed_once_credit(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        param_product_id: ProductId,
        except: Option<InvoiceId>,
    ) -> DbResult<bool> {
        use diesel::sql_types;
        use diesel_models_core::run::RunQueryDsl;

        #[derive(diesel::QueryableByName)]
        struct Billed {
            #[diesel(sql_type = sql_types::Bool)]
            billed: bool,
        }

        diesel::sql_query(
            r#"
            WITH once_credit AS (
                SELECT sc.id::text AS id, 'sub_component_id' AS line_key
                FROM subscription_component sc
                LEFT JOIN price p ON p.id = sc.price_id
                WHERE sc.subscription_id = $2
                  AND sc.product_id = $3
                  AND CASE WHEN sc.price_id IS NULL
                           THEN sc.legacy_fee @> '{"Credit": {"once": true}}'
                           ELSE p.pricing @> '{"type": "Credit", "once": true}' END
                UNION ALL
                SELECT sa.id::text, 'sub_add_on_id'
                FROM subscription_add_on sa
                LEFT JOIN price p ON p.id = sa.price_id
                WHERE sa.subscription_id = $2
                  AND sa.product_id = $3
                  AND CASE WHEN sa.price_id IS NULL
                           THEN sa.legacy_fee @> '{"Credit": {"once": true}}'
                           ELSE p.pricing @> '{"type": "Credit", "once": true}' END
            ), included AS (
                SELECT g.id, g.invoice_id, g.line_local_id, g.amount
                FROM customer_credit_grant g
                WHERE g.tenant_id = $1
                  AND g.subscription_id = $2
                  AND g.source_kind = 'INCLUDED_CREDIT'
                  AND g.line_local_id IS NOT NULL
            ), reversed AS (
                SELECT e.grant_id, -SUM(e.amount) AS amount
                FROM customer_credit_entry e
                JOIN included ON included.id = e.grant_id
                WHERE e.kind = 'REVERSAL'
                GROUP BY e.grant_id
            ), kept AS (
                SELECT included.invoice_id, included.line_local_id
                FROM included
                LEFT JOIN reversed ON reversed.grant_id = included.id
                WHERE included.amount > COALESCE(reversed.amount, 0)
            )
            SELECT EXISTS (
                SELECT 1
                FROM invoice i
                JOIN once_credit oc
                  ON i.line_items @> jsonb_build_array(
                         jsonb_build_object('kind', 'Credit', oc.line_key, oc.id))
                LEFT JOIN invoice parent ON parent.id = i.consolidated_into_invoice_id
                LEFT JOIN kept
                  ON kept.invoice_id IN (i.id, parent.id)
                 AND i.line_items @> jsonb_build_array(
                         jsonb_build_object('kind', 'Credit', oc.line_key, oc.id,
                                            'local_id', kept.line_local_id))
                WHERE i.tenant_id = $1
                  AND i.subscription_id = $2
                  AND ($4::uuid IS NULL OR i.id <> $4)
                  AND ((i.status <> 'VOID' AND (parent.id IS NULL OR parent.status <> 'VOID'))
                       OR kept.invoice_id IS NOT NULL)
            ) AS billed
            "#,
        )
        .bind::<sql_types::Uuid, _>(param_tenant_id)
        .bind::<sql_types::Uuid, _>(param_subscription_id)
        .bind::<sql_types::Uuid, _>(param_product_id)
        .bind::<sql_types::Nullable<sql_types::Uuid>, _>(except)
        .get_result::<Billed>(conn)
        .await
        .map(|row| row.billed)
        .attach("Error while looking up a billed one-time credit")
        .into_db_result()
    }

    /// Whether a void invoice of the subscription carried a one-time ("once") credit line of
    /// `product_id`: [`Self::subscription_billed_once_credit`] then decides if it still counts.
    pub async fn subscription_voided_once_credit(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        param_product_id: ProductId,
    ) -> DbResult<bool> {
        use diesel::sql_types;
        use diesel_models_core::run::RunQueryDsl;

        #[derive(diesel::QueryableByName)]
        struct Voided {
            #[diesel(sql_type = sql_types::Bool)]
            voided: bool,
        }

        diesel::sql_query(
            r#"
            WITH once_credit AS (
                SELECT sc.id::text AS id, 'sub_component_id' AS line_key
                FROM subscription_component sc
                LEFT JOIN price p ON p.id = sc.price_id
                WHERE sc.subscription_id = $2
                  AND sc.product_id = $3
                  AND CASE WHEN sc.price_id IS NULL
                           THEN sc.legacy_fee @> '{"Credit": {"once": true}}'
                           ELSE p.pricing @> '{"type": "Credit", "once": true}' END
                UNION ALL
                SELECT sa.id::text, 'sub_add_on_id'
                FROM subscription_add_on sa
                LEFT JOIN price p ON p.id = sa.price_id
                WHERE sa.subscription_id = $2
                  AND sa.product_id = $3
                  AND CASE WHEN sa.price_id IS NULL
                           THEN sa.legacy_fee @> '{"Credit": {"once": true}}'
                           ELSE p.pricing @> '{"type": "Credit", "once": true}' END
            )
            SELECT EXISTS (
                SELECT 1
                FROM invoice i
                JOIN once_credit oc
                  ON i.line_items @> jsonb_build_array(
                         jsonb_build_object('kind', 'Credit', oc.line_key, oc.id))
                WHERE i.tenant_id = $1
                  AND i.subscription_id = $2
                  AND i.status = 'VOID'
            ) AS voided
            "#,
        )
        .bind::<sql_types::Uuid, _>(param_tenant_id)
        .bind::<sql_types::Uuid, _>(param_subscription_id)
        .bind::<sql_types::Uuid, _>(param_product_id)
        .get_result::<Voided>(conn)
        .await
        .map(|row| row.voided)
        .attach("Error while looking up a voided one-time credit")
        .into_db_result()
    }

    /// Locks (FOR UPDATE, ordered by id to avoid deadlocks) the draft recurring invoices that
    /// can merge into one invoice for a customer, matching the static merge key. The
    /// payment-method part of the key is applied by the caller.
    pub async fn find_consolidation_candidates(
        conn: &mut PgConn,
        lock: &CustomerLock,
        key: &ConsolidationKey<'_>,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::enums::InvoiceType;
        use crate::query::payment_transactions::LIVE_PAYMENT_STATUSES;
        use crate::schema::invoice::dsl as i_dsl;
        use crate::schema::payment_transaction::dsl as pt_dsl;
        use diesel::PgExpressionMethods;
        use diesel_models_core::run::RunQueryDsl;

        lock.on(conn);
        let (param_tenant_id, param_customer_id) = (lock.tenant_id(), lock.customer_id());
        let query = i_dsl::invoice
            .select(InvoiceRow::as_select())
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::customer_id.eq(param_customer_id))
            .filter(i_dsl::billing_period_start.eq(key.invoice_date))
            .filter(i_dsl::currency.eq(key.currency.to_string()))
            .filter(i_dsl::auto_advance.eq(key.auto_advance))
            .filter(i_dsl::invoicing_entity_id.eq(key.invoicing_entity_id))
            // net_terms drives the due date, which the parent inherits from the trigger; only
            // merge subscriptions that share it so the consolidated due date is well-defined.
            .filter(i_dsl::net_terms.eq(key.net_terms))
            // The consolidated invoice states one purchase order: drafts under different ones
            // (or one with and one without) are issued apart.
            .filter(
                i_dsl::purchase_order.is_not_distinct_from(key.purchase_order.map(str::to_owned)),
            )
            .filter(i_dsl::invoice_type.eq(InvoiceType::Recurring))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
            .filter(i_dsl::manual.eq(false))
            .filter(i_dsl::subscription_id.is_not_null())
            .filter(i_dsl::parent_invoice_id.is_null())
            .filter(i_dsl::consolidated_into_invoice_id.is_null())
            // An overridden due date is the draft's own; a consolidated invoice states one (R-218).
            .filter(i_dsl::due_date_overridden_at.is_null())
            // A draft with a live payment attached is owned by a payment flow (checkout
            // acceptance, card 3DS). Merging it would bill the same period twice — once via
            // the consolidated parent, once when the in-flight charge settles — and strand
            // the settlement, which cannot finalize a consolidated child.
            .filter(diesel::dsl::not(diesel::dsl::exists(
                pt_dsl::payment_transaction
                    .filter(pt_dsl::invoice_id.eq(i_dsl::id.nullable()))
                    .filter(pt_dsl::tenant_id.eq(param_tenant_id))
                    .filter(pt_dsl::status.eq_any(LIVE_PAYMENT_STATUSES)),
            )))
            .order_by(i_dsl::id.asc())
            .for_update();

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while finding consolidation candidates")
            .into_db_result()
    }

    /// Marks a set of draft invoices as consolidated into a parent invoice. They keep their
    /// Draft status (for MRR/idempotency) but are no longer finalized or charged on their own.
    pub async fn mark_consolidated_into(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        child_ids: &[InvoiceId],
        param_parent_invoice_id: InvoiceId,
    ) -> DbResult<usize> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        // Credits are recomputed once on the consolidated parent and deducted there; the child
        // never finalizes, so clear its draft-time applied_credits (and re-derive amount_due) to
        // avoid leaving stale financials that any aggregate over child rows would double-count.
        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::id.eq_any(child_ids))
            .set((
                i_dsl::consolidated_into_invoice_id.eq(Some(param_parent_invoice_id)),
                i_dsl::applied_credits.eq(0i64),
                i_dsl::amount_due.eq(i_dsl::total),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while marking invoices as consolidated")
            .into_db_result()
    }

    /// Lists the per-subscription child invoices that were consolidated into the given parent.
    pub async fn list_consolidated_children(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_parent_invoice_id: InvoiceId,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::consolidated_into_invoice_id.eq(param_parent_invoice_id))
            .order_by(i_dsl::id.asc())
            .select(InvoiceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing consolidated children")
            .into_db_result()
    }

    /// Transaction-scoped advisory lock, used to serialize consolidation per
    /// (tenant, customer, invoice_date) so concurrent FinalizeInvoice events elect one leader.
    pub async fn advisory_xact_lock(conn: &mut PgConn, key: i64) -> DbResult<()> {
        use diesel::sql_types::BigInt;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query("SELECT pg_advisory_xact_lock($1)")
            .bind::<BigInt, _>(key)
            .execute(conn)
            .await
            .attach("Error acquiring consolidation advisory lock")
            .into_db_result()?;
        Ok(())
    }

    /// The recurring invoice that handled the subscription's period starting on that date, a voided
    /// one included (only an explicit regeneration bills a voided period again); a live invoice
    /// comes first.
    pub async fn find_existing_recurring_invoice(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        param_period_start: chrono::NaiveDate,
    ) -> DbResult<Option<InvoiceRow>> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::billing_period_start.eq(param_period_start))
            .filter(i_dsl::invoice_type.eq(InvoiceType::Recurring))
            .order((
                i_dsl::status.eq(InvoiceStatusEnum::Void).asc(),
                i_dsl::created_at.desc(),
            ))
            .select(InvoiceRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding existing recurring invoice")
            .into_db_result()
    }

    /// The subscription's final invoice not voided: it has at most one.
    pub async fn find_final_invoice(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
    ) -> DbResult<Option<InvoiceRow>> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::invoice_type.eq(InvoiceType::Final))
            .filter(i_dsl::status.ne(InvoiceStatusEnum::Void))
            .select(InvoiceRow::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a subscription's final invoice")
            .into_db_result()
    }

    /// Whether the subscription changed within the period starting on `period_start` (at
    /// `period_start_at`, its customer's midnight) after its invoice was issued at `since`: an
    /// adjustment invoice, a component, add-on or seat change effective in the period, or a plan
    /// switch or update applying to it.
    pub async fn subscription_changed_within_period(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        period_start: chrono::NaiveDate,
        period_start_at: NaiveDateTime,
        since: NaiveDateTime,
    ) -> DbResult<bool> {
        use diesel::sql_types::{Bool, Date, Timestamp, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        #[derive(diesel::QueryableByName)]
        struct Changed {
            #[diesel(sql_type = Bool)]
            changed: bool,
        }

        diesel::sql_query(
            r#"SELECT (
                EXISTS (SELECT 1 FROM invoice
                    WHERE tenant_id = $1 AND subscription_id = $2
                      AND invoice_type = 'ADJUSTMENT' AND status <> 'VOID'
                      AND billing_period_start >= $3)
                OR EXISTS (SELECT 1 FROM subscription_component
                    WHERE subscription_id = $2 AND (effective_from > $3 OR effective_to > $3))
                OR EXISTS (SELECT 1 FROM subscription_add_on
                    WHERE subscription_id = $2
                      AND (effective_from > $3 OR effective_to > $3 OR created_at > $4))
                OR EXISTS (SELECT 1 FROM slot_transaction
                    WHERE subscription_id = $2
                      AND (effective_at > $5 OR transaction_at > $4))
                OR EXISTS (SELECT 1 FROM subscription_event
                    WHERE subscription_id = $2 AND event_type IN ('SWITCH', 'UPDATED')
                      AND (applies_to > $3 OR (applies_to = $3 AND created_at > $4)))
            ) AS changed"#,
        )
        .bind::<Uuid, _>(param_tenant_id)
        .bind::<Uuid, _>(param_subscription_id)
        .bind::<Date, _>(period_start)
        .bind::<Timestamp, _>(since)
        .bind::<Timestamp, _>(period_start_at)
        .get_result::<Changed>(conn)
        .await
        .map(|row| row.changed)
        .attach("Error while checking the subscription's changes within the period")
        .into_db_result()
    }

    /// Whether another recurring invoice of the subscription billed the period starting on that
    /// date (a voided one included).
    pub async fn period_billed_by_another_recurring_invoice(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        param_period_start: chrono::NaiveDate,
        param_except: InvoiceId,
    ) -> DbResult<bool> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel::dsl::exists;
        use diesel_models_core::run::RunQueryDsl;

        diesel::select(exists(
            i_dsl::invoice
                .filter(i_dsl::tenant_id.eq(param_tenant_id))
                .filter(i_dsl::subscription_id.eq(param_subscription_id))
                .filter(i_dsl::billing_period_start.eq(param_period_start))
                .filter(i_dsl::invoice_type.eq(InvoiceType::Recurring))
                .filter(i_dsl::id.ne(param_except)),
        ))
        .get_result(conn)
        .await
        .attach("Error while checking the period's other recurring invoices")
        .into_db_result()
    }

    /// The subscription's invoices not issued yet that started by `at`: its own drafts, unless
    /// merged into a consolidated invoice already issued.
    pub async fn list_unissued_started_by(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        at: chrono::NaiveDate,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let drafts: Vec<InvoiceRow> = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
            .filter(i_dsl::billing_period_start.le(at))
            .select(InvoiceRow::as_select())
            .load(conn)
            .await
            .attach("Error while listing unissued invoices")
            .into_db_result()?;
        let parents: Vec<InvoiceId> = drafts
            .iter()
            .filter_map(|draft| draft.consolidated_into_invoice_id)
            .collect();
        let issued_parents: Vec<InvoiceId> = if parents.is_empty() {
            vec![]
        } else {
            i_dsl::invoice
                .filter(i_dsl::tenant_id.eq(param_tenant_id))
                .filter(i_dsl::id.eq_any(&parents))
                .filter(i_dsl::status.ne(InvoiceStatusEnum::Draft))
                .select(i_dsl::id)
                .load(conn)
                .await
                .attach("Error while reading consolidated invoices")
                .into_db_result()?
        };
        Ok(drafts
            .into_iter()
            .filter(|draft| {
                draft
                    .consolidated_into_invoice_id
                    .is_none_or(|parent| !issued_parents.contains(&parent))
            })
            .collect())
    }

    /// The two earliest period starts of the subscription's recurring invoices on or after `from`,
    /// and the latest before `before` (any status: a voided or closed renewal still opened its period).
    pub async fn recurring_period_starts_around(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        from: chrono::NaiveDate,
        before: chrono::NaiveDate,
    ) -> DbResult<(Vec<chrono::NaiveDate>, Option<chrono::NaiveDate>)> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel::dsl::max;
        use diesel_models_core::run::RunQueryDsl;

        let first: Vec<chrono::NaiveDate> = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::invoice_type.eq(InvoiceType::Recurring))
            .filter(i_dsl::billing_period_start.ge(from))
            .select(i_dsl::billing_period_start)
            .distinct()
            .order(i_dsl::billing_period_start.asc())
            .limit(2)
            .load(conn)
            .await
            .attach("Error while reading the first renewals of a cadence")
            .into_db_result()?;
        let previous: Option<chrono::NaiveDate> = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::invoice_type.eq(InvoiceType::Recurring))
            .filter(i_dsl::billing_period_start.lt(before))
            .select(max(i_dsl::billing_period_start))
            .first(conn)
            .await
            .attach("Error while reading the previous renewal")
            .into_db_result()?;
        Ok((first, previous))
    }

    /// The line items of the subscription's recurring invoices for the period starting `on`.
    pub async fn recurring_line_items_on(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        on: chrono::NaiveDate,
    ) -> DbResult<Vec<serde_json::Value>> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::invoice_type.eq(InvoiceType::Recurring))
            .filter(i_dsl::billing_period_start.eq(on))
            .select(i_dsl::line_items)
            .load(conn)
            .await
            .attach("Error while reading a renewal's lines")
            .into_db_result()
    }

    /// The subscription's invoices dated in `[period_start, period_end)` that bill or will bill
    /// (drafts, issued, uncollectible; never void), excluding `except`. A draft merged into a
    /// consolidated invoice is replaced by that invoice once it is issued; it carries no
    /// subscription, so the caller keeps the subscription's lines only.
    pub async fn list_period_spend_invoices(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        period_start: chrono::NaiveDate,
        period_end: chrono::NaiveDate,
        except: Option<InvoiceId>,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let billing = [
            InvoiceStatusEnum::Draft,
            InvoiceStatusEnum::Finalized,
            InvoiceStatusEnum::Uncollectible,
        ];
        let rows: Vec<InvoiceRow> = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::billing_period_start.ge(period_start))
            .filter(i_dsl::billing_period_start.lt(period_end))
            .filter(i_dsl::status.eq_any(billing))
            .select(InvoiceRow::as_select())
            .load(conn)
            .await
            .attach("Error while listing a period's invoices")
            .into_db_result()?;
        let parents: Vec<InvoiceId> = rows
            .iter()
            .filter_map(|row| row.consolidated_into_invoice_id)
            .collect();
        let issued_parents: Vec<InvoiceRow> = if parents.is_empty() {
            vec![]
        } else {
            i_dsl::invoice
                .filter(i_dsl::tenant_id.eq(param_tenant_id))
                .filter(i_dsl::id.eq_any(&parents))
                .filter(i_dsl::status.eq_any([
                    InvoiceStatusEnum::Finalized,
                    InvoiceStatusEnum::Uncollectible,
                ]))
                .select(InvoiceRow::as_select())
                .load(conn)
                .await
                .attach("Error while loading a period's consolidated invoices")
                .into_db_result()?
        };
        let mut invoices: Vec<InvoiceRow> = rows
            .into_iter()
            .filter(|row| Some(row.id) != except)
            .filter(|row| {
                row.consolidated_into_invoice_id
                    .is_none_or(|parent| !issued_parents.iter().any(|p| p.id == parent))
            })
            .collect();
        invoices.extend(issued_parents.into_iter().filter(|p| Some(p.id) != except));
        Ok(invoices)
    }

    /// The Recurring invoice that opened the subscription's billing: its cycle-0 one from its
    /// billing start on (a free trial's come before), else the first predating the cycle column.
    /// None when no such invoice was written. No correction.
    pub async fn find_opening_recurring_invoice(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
    ) -> DbResult<Option<InvoiceRow>> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use crate::schema::subscription::dsl as s_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let billing_start: Option<chrono::NaiveDate> = s_dsl::subscription
            .filter(s_dsl::tenant_id.eq(param_tenant_id))
            .filter(s_dsl::id.eq(param_subscription_id))
            .select(s_dsl::billing_start_date)
            .first(conn)
            .await
            .optional()
            .attach("Error while reading a subscription's billing start")
            .into_db_result()?
            .flatten();
        let mut query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::invoice_type.eq(InvoiceType::Recurring))
            .filter(i_dsl::parent_invoice_id.is_null())
            .filter(i_dsl::cycle_index.eq(0).or(i_dsl::cycle_index.is_null()))
            .into_boxed();
        if let Some(billing_start) = billing_start {
            query = query.filter(i_dsl::billing_period_start.ge(billing_start));
        }
        query
            .order((
                i_dsl::cycle_index.is_null().asc(),
                i_dsl::billing_period_start.asc(),
                i_dsl::status.eq(InvoiceStatusEnum::Void).asc(),
                i_dsl::created_at.asc(),
            ))
            .select(InvoiceRow::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a subscription's opening invoice")
            .into_db_result()
    }

    /// Finalized invoices that advance-billed any part of the current period and
    /// could therefore be credited by a mid-period amendment: the period's
    /// `Recurring` invoice (`billing_period_start == period_start`) plus any `Adjustment`
    /// invoices issued by earlier immediate amendments within the same period
    /// (`period_start <= billing_period_start < period_end`).
    ///
    /// The upper bound is exclusive so the *next* period's recurring invoice
    /// (whose `billing_period_start == period_end`) is never picked up.
    pub async fn list_creditable_period_invoices(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_subscription_id: SubscriptionId,
        period_start: chrono::NaiveDate,
        period_end: chrono::NaiveDate,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::billing_period_start.ge(period_start))
            .filter(i_dsl::billing_period_start.lt(period_end))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Finalized))
            // One-off invoices of the subscription bill its seats and add-ons mid-period.
            .filter(
                i_dsl::invoice_type
                    .eq(InvoiceType::Recurring)
                    .or(i_dsl::invoice_type.eq(InvoiceType::Adjustment))
                    .or(i_dsl::invoice_type.eq(InvoiceType::OneOff)),
            )
            .select(InvoiceRow::as_select());

        let query = crate::debug_sql(query);

        let mut invoices: Vec<InvoiceRow> = query
            .load(conn)
            .await
            .attach("Error while listing creditable period invoices")
            .into_db_result()?;

        // A period draft merged into a consolidated invoice is never issued: its parent, which
        // carries no subscription, billed the period's lines.
        let parents: Vec<InvoiceId> = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .filter(i_dsl::subscription_id.eq(param_subscription_id))
            .filter(i_dsl::billing_period_start.ge(period_start))
            .filter(i_dsl::billing_period_start.lt(period_end))
            .filter(i_dsl::consolidated_into_invoice_id.is_not_null())
            .select(i_dsl::consolidated_into_invoice_id.assume_not_null())
            .distinct()
            .load(conn)
            .await
            .attach("Error while listing consolidated parents of a period")
            .into_db_result()?;
        if !parents.is_empty() {
            invoices.extend(
                i_dsl::invoice
                    .filter(i_dsl::tenant_id.eq(param_tenant_id))
                    .filter(i_dsl::id.eq_any(&parents))
                    .filter(i_dsl::status.eq(InvoiceStatusEnum::Finalized))
                    .select(InvoiceRow::as_select())
                    .load(conn)
                    .await
                    .attach("Error while loading consolidated parents of a period")
                    .into_db_result()?,
            );
        }
        Ok(invoices)
    }
}

impl InvoiceRow {
    /// Overwrites the frozen annex snapshot of a draft. Status-filtered: an issued document's
    /// appendix must never move.
    pub async fn update_annexes(
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
        annexes: serde_json::Value,
    ) -> DbResult<usize> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i_dsl::invoice)
            .filter(
                i_dsl::id
                    .eq(id)
                    .and(i_dsl::tenant_id.eq(tenant_id))
                    .and(i_dsl::status.eq(InvoiceStatusEnum::Draft)),
            )
            .set(i_dsl::annexes.eq(annexes))
            .execute(conn)
            .await
            .attach("Error while updating invoice annexes")
            .into_db_result()
    }
}

impl InvoiceRow {
    /// A page of the tenant's invoices with their customer, in id order, those after `after`, at
    /// most `limit` (API v2 lists by keyset). As in [`Self::list`], a subscription's page takes the
    /// consolidated invoices its drafts were merged into, and any other page leaves a merged draft
    /// to its consolidated invoice. `updated_after` reads `updated_at` (every edit of the row,
    /// `invoice_touch`) and, for a row never written since its creation, `created_at`.
    #[allow(clippy::too_many_arguments)]
    pub async fn list_page(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        param_customer_id: Option<CustomerId>,
        param_subscription_id: Option<SubscriptionId>,
        param_statuses: Option<Vec<InvoiceStatusEnum>>,
        param_payment_statuses: Option<Vec<InvoicePaymentStatus>>,
        param_currency: Option<String>,
        param_issued_after: Option<NaiveDateTime>,
        param_updated_after: Option<NaiveDateTime>,
        param_created_after: Option<chrono::DateTime<chrono::Utc>>,
        param_created_before: Option<chrono::DateTime<chrono::Utc>>,
        after: Option<InvoiceId>,
        newest_first: bool,
        limit: i64,
    ) -> DbResult<Vec<InvoiceWithCustomerRow>> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = i_dsl::invoice
            .inner_join(c_dsl::customer.on(i_dsl::customer_id.eq(c_dsl::id)))
            .filter(i_dsl::tenant_id.eq(param_tenant_id))
            .select(InvoiceWithCustomerRow::as_select())
            .into_boxed();
        match param_subscription_id {
            Some(subscription_id) => {
                let parents =
                    Self::consolidated_parent_ids(conn, param_tenant_id, subscription_id).await?;
                query = query.filter(
                    i_dsl::subscription_id
                        .eq(subscription_id)
                        .or(i_dsl::id.eq_any(parents)),
                );
            }
            None => query = query.filter(i_dsl::consolidated_into_invoice_id.is_null()),
        }
        if let Some(customer_id) = param_customer_id {
            query = query.filter(i_dsl::customer_id.eq(customer_id));
        }
        if let Some(statuses) = param_statuses {
            query = query.filter(i_dsl::status.eq_any(statuses));
        }
        if let Some(payment_statuses) = param_payment_statuses {
            query = query.filter(i_dsl::payment_status.eq_any(payment_statuses));
        }
        if let Some(currency) = param_currency {
            query = query.filter(i_dsl::currency.eq(currency));
        }
        if let Some(at) = param_issued_after {
            query = query.filter(i_dsl::finalized_at.gt(at));
        }
        // `updated_at` is set on every edit of the row (`invoice_touch`; migration
        // `invoice_updated_at` carried a refresh older than it in), never by a refresh that moved
        // no line; the creation reads a row never written since.
        if let Some(at) = param_updated_after {
            query = query.filter(i_dsl::updated_at.gt(at).or(i_dsl::created_at.gt(at)));
        }
        if let Some(at) = param_created_after {
            query = query.filter(i_dsl::created_at.gt(at));
        }
        if let Some(at) = param_created_before {
            query = query.filter(i_dsl::created_at.lt(at));
        }
        query = match (after, newest_first) {
            (Some(after), true) => query.filter(i_dsl::id.lt(after)),
            (Some(after), false) => query.filter(i_dsl::id.gt(after)),
            (None, _) => query,
        };
        let query = if newest_first {
            query.order(i_dsl::id.desc())
        } else {
            query.order(i_dsl::id.asc())
        }
        .limit(limit);

        let query = crate::debug_sql(query);

        query
            .load(conn)
            .await
            .attach("Error while fetching a page of invoices")
            .into_db_result()
    }
}

impl crate::invoices::InvoiceRowIdentityPatch {
    /// Freezes the resolved customer/seller identity at finalization. Deliberately unfiltered on
    /// status: the caller runs inside the finalize transaction, on the locked row.
    pub async fn update_identity(
        &self,
        conn: &mut PgConn,
        id: InvoiceId,
        tenant_id: TenantId,
    ) -> DbResult<usize> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id).and(i_dsl::tenant_id.eq(tenant_id)))
            .set(self);

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while freezing invoice identity")
            .into_db_result()
    }
}

impl InvoiceRowLinesPatch {
    /// Stamps `data_updated_at` alongside the lines: it is what the background sweep measures
    /// staleness from, and what the invoice view shows as "last refreshed". Without it the
    /// column only ever moves at finalization, so a refreshed draft still reads as stale.
    pub async fn update_lines(
        &self,
        id: InvoiceId,
        tenant_id: TenantId,
        conn: &mut PgConn,
    ) -> DbResult<usize> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let now = common_clock::now().naive_utc();

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id).and(i_dsl::tenant_id.eq(tenant_id)))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
            .set((self, i_dsl::data_updated_at.eq(now)));

        let query = crate::debug_sql(query);

        let updated = query
            .execute(conn)
            .await
            .attach("Error while updating invoice lines")
            .into_db_result()?;
        // Only a draft's lines are written (R-050): a finalized invoice is never edited.
        if updated != 1 {
            return Err(crate::errors::DatabaseError::ValidationError(format!(
                "update_lines() updated {updated} rows for invoice {id}, expected one draft"
            ))
            .into());
        }
        Ok(updated)
    }
}

/// Eligibility predicate for [`InvoiceRow::list_refreshable_drafts_of`], split out so the SQL it
/// produces can be pinned by a test without a connection.
///
/// `now` is bound as a cutoff rather than compared against `CURRENT_TIMESTAMP`: `data_updated_at`
/// is a naive timestamp, so a timestamptz comparison would resolve through the session TimeZone.
/// Passing the same UTC clock `update_lines` stamps with keeps both sides in one frame.
fn refreshable_drafts_filter(
    stale_after_hours: i32,
    horizon_days: i64,
    now: NaiveDateTime,
) -> crate::schema::invoice::BoxedQuery<'static, diesel::pg::Pg> {
    use crate::schema::invoice::dsl as i_dsl;
    use crate::schema::payment_transaction::dsl as pt_dsl;

    // Uncorrelated: a correlated EXISTS cannot name an outer column here, since the subquery's
    // only query source is `payment_transaction`. NULL `invoice_id`s are excluded because
    // `<> ALL` over a set containing NULL is never true.
    let invoices_with_payment_in_flight = pt_dsl::payment_transaction
        .filter(pt_dsl::invoice_id.is_not_null())
        .filter(pt_dsl::payment_type.eq_any(crate::enums::PaymentTypeEnum::COLLECTIONS))
        .filter(pt_dsl::status.eq_any([
            crate::enums::PaymentStatusEnum::Pending,
            crate::enums::PaymentStatusEnum::Ready,
        ]))
        .select(pt_dsl::invoice_id);

    i_dsl::invoice
        .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
        .filter(i_dsl::invoice_type.eq_any([
            crate::enums::InvoiceType::Recurring,
            crate::enums::InvoiceType::Final,
        ]))
        .filter(i_dsl::subscription_id.is_not_null())
        .filter(i_dsl::consolidated_into_invoice_id.is_null())
        .filter(i_dsl::manually_edited_at.is_null())
        .filter(i_dsl::id.nullable().ne_all(invoices_with_payment_in_flight))
        .filter(
            i_dsl::data_updated_at.is_null().or(i_dsl::data_updated_at
                .assume_not_null()
                .lt(now - chrono::Duration::hours(stale_after_hours.into()))),
        )
        // Both bounds key on `billing_period_start`, the period this invoice settles and the same
        // anchor `schedule_invoice_finalization` gives the grace deadline. `invoice_date` became
        // the emission date at finalization, so it no longer describes the period being waited on.
        // The period started at the customer's midnight, so each bound compares it with a day of
        // the customer's calendar, as the controller's due times do. Scalar subqueries rather than
        // joins, so the query source stays `invoice` alone; COALESCE keeps a 0-hour grace explicit.
        .filter(
            diesel::dsl::sql::<diesel::sql_types::Bool>(
                "(\"invoice\".\"billing_period_start\" > (SELECT billing_day(customer_zone_at(\
                 c.timezone, c.timezone_history, a.at), a.at) FROM (SELECT ",
            )
            .bind::<diesel::sql_types::Timestamptz, _>(now.and_utc())
            .sql(
                "::timestamptz AS at) a, \"customer\" c \
                 WHERE c.id = \"invoice\".\"customer_id\") - CAST(",
            )
            .bind::<diesel::sql_types::BigInt, _>(horizon_days)
            .sql(
                " AS INTEGER) OR \"invoice\".\"billing_period_start\" > (SELECT billing_day(\
                 customer_zone_at(c.timezone, c.timezone_history, a.at), a.at) FROM (SELECT ",
            )
            .bind::<diesel::sql_types::Timestamptz, _>(now.and_utc())
            .sql(
                " - COALESCE((SELECT \"grace_period_hours\" FROM \"invoicing_entity\" \
                 WHERE \"invoicing_entity\".\"id\" = \"invoice\".\"invoicing_entity_id\"), 0) \
                 * INTERVAL '1 hour' AS at) a, \"customer\" c \
                 WHERE c.id = \"invoice\".\"customer_id\"))",
            ),
        )
        .into_boxed()
}

impl crate::invoices::InvoiceRowPatch {
    pub async fn update(
        &self,
        id: InvoiceId,
        tenant_id: TenantId,
        conn: &mut PgConn,
    ) -> DbResult<usize> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id).and(i_dsl::tenant_id.eq(tenant_id)))
            .filter(i_dsl::status.eq(crate::enums::InvoiceStatusEnum::Draft))
            .set(self);

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while updating draft invoice")
            .into_db_result()
    }
}

/// An invoice's deadlines: when its draft is finalized, when its payment is tried again.
impl InvoiceRow {
    /// Every document of the subscription by kind and period start (an adjustment's is its
    /// date), voided ones included: a void forgives what it billed (R-096).
    pub async fn written_slots_of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> DbResult<Vec<(crate::enums::InvoiceType, chrono::NaiveDate)>> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::subscription_id.eq(subscription_id))
            .filter(i_dsl::invoice_type.eq_any([
                InvoiceType::Recurring,
                InvoiceType::Final,
                InvoiceType::Adjustment,
            ]))
            .select((i_dsl::invoice_type, i_dsl::billing_period_start))
            .load(conn)
            .await
            .attach("Error while listing a subscription's documents")
            .into_db_result()
    }

    /// The subscription's drafts, oldest period first.
    pub async fn drafts_of_subscription(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> DbResult<Vec<InvoiceRow>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::subscription_id.eq(subscription_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
            .order((
                i_dsl::billing_period_start.asc(),
                i_dsl::created_at.asc(),
                i_dsl::id.asc(),
            ))
            .select(InvoiceRow::as_select())
            .load(conn)
            .await
            .attach("Error while listing a subscription's drafts")
            .into_db_result()
    }

    /// The subscription's recurring drafts of periods starting on or after `from`, but those merged
    /// into a consolidated invoice: issued through it, they bill as it does.
    pub async fn recurring_drafts_from(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        from: chrono::NaiveDate,
    ) -> DbResult<Vec<InvoiceId>> {
        use crate::enums::InvoiceType;
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::subscription_id.eq(subscription_id))
            .filter(i_dsl::invoice_type.eq(InvoiceType::Recurring))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
            .filter(i_dsl::consolidated_into_invoice_id.is_null())
            .filter(i_dsl::billing_period_start.ge(from))
            .select(i_dsl::id)
            .load(conn)
            .await
            .attach("Error while listing a subscription's drafts")
            .into_db_result()
    }

    /// The deadlines the subscription's invoices still wait for: (finalize_after,
    /// next_payment_attempt_at).
    pub async fn deadlines_of_subscription(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> DbResult<Vec<(Option<NaiveDateTime>, Option<NaiveDateTime>)>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        use crate::schema::invoice_dunning_cancel::dsl as d_dsl;

        // Only a draft is finalized: another invoice's `finalize_after` is a deadline nothing
        // takes, which the controller would wake for at once, forever.
        let draft = || i_dsl::status.eq(InvoiceStatusEnum::Draft);
        let mut deadlines: Vec<(Option<NaiveDateTime>, Option<NaiveDateTime>)> = i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::subscription_id.eq(subscription_id))
            .filter(
                draft()
                    .and(i_dsl::finalize_after.is_not_null())
                    .or(i_dsl::next_payment_attempt_at.is_not_null()),
            )
            .select((
                diesel::dsl::case_when(draft(), i_dsl::finalize_after)
                    .otherwise(None::<NaiveDateTime>),
                i_dsl::next_payment_attempt_at,
            ))
            .load(conn)
            .await
            .attach("Error while reading a subscription's invoice deadlines")
            .into_db_result()?;
        // A dunning cancellation wakes the controller as a payment attempt does.
        let cancels: Vec<NaiveDateTime> = d_dsl::invoice_dunning_cancel
            .filter(d_dsl::tenant_id.eq(tenant_id))
            .filter(d_dsl::subscription_id.eq(subscription_id))
            .select(d_dsl::cancel_at)
            .load(conn)
            .await
            .attach("Error while reading a subscription's dunning cancellations")
            .into_db_result()?;
        deadlines.extend(cancels.into_iter().map(|at| (None, Some(at))));
        Ok(deadlines)
    }

    /// The customer's invoices whose dunning cancellation is due by `now`, earliest first.
    pub async fn list_due_dunning_cancels_of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        now: NaiveDateTime,
        limit: i64,
    ) -> DbResult<Vec<(InvoiceId, Option<SubscriptionId>)>> {
        use crate::schema::invoice_dunning_cancel::dsl as d_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let due: Vec<(InvoiceId, SubscriptionId)> = d_dsl::invoice_dunning_cancel
            .filter(d_dsl::tenant_id.eq(tenant_id))
            .filter(d_dsl::customer_id.eq(customer_id))
            .filter(d_dsl::cancel_at.le(now))
            .order_by(d_dsl::cancel_at.asc())
            .limit(limit)
            .select((d_dsl::invoice_id, d_dsl::subscription_id))
            .load(conn)
            .await
            .attach("Error while listing the invoices due for a dunning cancellation")
            .into_db_result()?;
        Ok(due.into_iter().map(|(i, s)| (i, Some(s))).collect())
    }

    /// Sets, or clears with `None`, when the subscription of this unpaid invoice ends. A set
    /// deadline is kept: the first hard decline starts the clock.
    pub async fn set_dunning_cancel_at(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
        at: Option<NaiveDateTime>,
    ) -> DbResult<()> {
        use crate::schema::invoice_dunning_cancel::dsl as d_dsl;
        use diesel::sql_types::{Timestamp, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        match at {
            Some(at) => {
                diesel::sql_query(
                    "INSERT INTO invoice_dunning_cancel
                         (invoice_id, tenant_id, customer_id, subscription_id, cancel_at)
                     SELECT i.id, i.tenant_id, i.customer_id, i.subscription_id, $3
                     FROM invoice i
                     WHERE i.id = $1 AND i.tenant_id = $2 AND i.subscription_id IS NOT NULL
                     ON CONFLICT (invoice_id) DO NOTHING",
                )
                .bind::<Uuid, _>(id)
                .bind::<Uuid, _>(tenant_id)
                .bind::<Timestamp, _>(at)
                .execute(conn)
                .await
            }
            None => {
                diesel::delete(d_dsl::invoice_dunning_cancel)
                    .filter(d_dsl::invoice_id.eq(id))
                    .filter(d_dsl::tenant_id.eq(tenant_id))
                    .execute(conn)
                    .await
            }
        }
        .attach("Error while setting an invoice's dunning cancellation")
        .into_db_result()
        .map(|_| ())
    }

    /// When the subscription of this unpaid invoice ends for a hard decline, if it does.
    pub async fn dunning_cancel_at(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
    ) -> DbResult<Option<NaiveDateTime>> {
        use crate::schema::invoice_dunning_cancel::dsl as d_dsl;
        use diesel_models_core::run::RunQueryDsl;

        d_dsl::invoice_dunning_cancel
            .filter(d_dsl::invoice_id.eq(id))
            .filter(d_dsl::tenant_id.eq(tenant_id))
            .select(d_dsl::cancel_at)
            .first(conn)
            .await
            .optional()
            .attach("Error while reading an invoice's dunning cancellation")
            .into_db_result()
    }

    /// The dunning cancellation due by `now`, taken: false when another run took it.
    pub async fn take_due_dunning_cancel(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
        now: NaiveDateTime,
    ) -> DbResult<bool> {
        use crate::schema::invoice_dunning_cancel::dsl as d_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::delete(d_dsl::invoice_dunning_cancel)
            .filter(d_dsl::invoice_id.eq(id))
            .filter(d_dsl::tenant_id.eq(tenant_id))
            .filter(d_dsl::cancel_at.le(now))
            .execute(conn)
            .await
            .map(|taken| taken > 0)
            .attach("Error while taking an invoice's dunning cancellation")
            .into_db_result()
    }

    /// Moves this invoice's dunning cancellation to `at`, counting a failed cancellation when
    /// `failed`: the failures counted so far, `None` when it has none.
    pub async fn postpone_dunning_cancel(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
        at: NaiveDateTime,
        failed: bool,
    ) -> DbResult<Option<i32>> {
        use crate::schema::invoice_dunning_cancel::dsl as d_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(
            d_dsl::invoice_dunning_cancel
                .filter(d_dsl::invoice_id.eq(id))
                .filter(d_dsl::tenant_id.eq(tenant_id)),
        )
        .set((
            d_dsl::cancel_at.eq(at),
            d_dsl::attempts.eq(d_dsl::attempts + i32::from(failed)),
        ))
        .returning(d_dsl::attempts)
        .get_result(conn)
        .await
        .optional()
        .attach("Error while postponing an invoice's dunning cancellation")
        .into_db_result()
    }

    /// The customer's drafts whose grace ended by `now`, earliest first.
    pub async fn list_due_finalizations_of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        now: NaiveDateTime,
        limit: i64,
    ) -> DbResult<Vec<InvoiceId>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::customer_id.eq(customer_id))
            .filter(i_dsl::status.eq(InvoiceStatusEnum::Draft))
            .filter(i_dsl::finalize_after.le(now))
            .order_by(i_dsl::finalize_after.asc())
            .limit(limit)
            .select(i_dsl::id)
            .load(conn)
            .await
            .attach("Error while listing the drafts due for finalization")
            .into_db_result()
    }

    /// The customer's invoices whose next payment attempt is due by `now`, earliest first.
    pub async fn list_due_payment_attempts_of(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        now: NaiveDateTime,
        limit: i64,
    ) -> DbResult<Vec<(InvoiceId, Option<SubscriptionId>)>> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        i_dsl::invoice
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::customer_id.eq(customer_id))
            .filter(i_dsl::next_payment_attempt_at.le(now))
            .order_by(i_dsl::next_payment_attempt_at.asc())
            .limit(limit)
            .select((i_dsl::id, i_dsl::subscription_id))
            .load(conn)
            .await
            .attach("Error while listing the invoices due for a payment attempt")
            .into_db_result()
    }

    /// When the draft is finalized, its grace over; None once it waits for nothing.
    pub async fn set_finalize_after(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
        at: Option<NaiveDateTime>,
    ) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .set(i_dsl::finalize_after.eq(at))
            .execute(conn)
            .await
            .attach("Error while setting an invoice's finalization deadline")
            .into_db_result()
            .map(|_| ())
    }

    /// The invoice's payment attempt due by `now`, taken: false when another run took it, or it
    /// is no longer due.
    pub async fn take_due_payment_attempt(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
        now: NaiveDateTime,
    ) -> DbResult<bool> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::next_payment_attempt_at.le(now))
            .set(i_dsl::next_payment_attempt_at.eq(None::<NaiveDateTime>))
            .execute(conn)
            .await
            .map(|taken| taken > 0)
            .attach("Error while taking an invoice's payment attempt")
            .into_db_result()
    }

    /// The draft's finalization due by `now`, taken: false when another run took it, or it is
    /// no longer due.
    pub async fn take_due_finalization(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
        now: NaiveDateTime,
    ) -> DbResult<bool> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .filter(i_dsl::finalize_after.le(now))
            .set(i_dsl::finalize_after.eq(None::<NaiveDateTime>))
            .execute(conn)
            .await
            .map(|taken| taken > 0)
            .attach("Error while taking a draft's finalization")
            .into_db_result()
    }

    /// Turns its automatic collection on or off; off, no attempt stays planned.
    pub async fn set_auto_collection(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
        enabled: bool,
    ) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let target = i_dsl::invoice
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id));
        let updated = if enabled {
            diesel::update(target)
                .set(i_dsl::auto_collection.eq(true))
                .execute(conn)
                .await
        } else {
            diesel::update(target)
                .set((
                    i_dsl::auto_collection.eq(false),
                    i_dsl::next_payment_attempt_at.eq(None::<NaiveDateTime>),
                ))
                .execute(conn)
                .await
        };
        updated
            .attach("Error while setting an invoice's automatic collection")
            .into_db_result()
            .map(|_| ())
    }

    /// When the invoice's payment is tried again; None once no attempt is left to make.
    pub async fn set_next_payment_attempt_at(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: InvoiceId,
        at: Option<NaiveDateTime>,
    ) -> DbResult<()> {
        use crate::schema::invoice::dsl as i_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i_dsl::invoice)
            .filter(i_dsl::id.eq(id))
            .filter(i_dsl::tenant_id.eq(tenant_id))
            .set(i_dsl::next_payment_attempt_at.eq(at))
            .execute(conn)
            .await
            .attach("Error while setting an invoice's next payment attempt")
            .into_db_result()
            .map(|_| ())
    }
}

#[cfg(test)]
mod refreshable_drafts_tests {
    use common_domain::timezone::UtcDay;
    use diesel::debug_query;

    fn where_clause() -> String {
        let now = chrono::NaiveDate::from_ymd_opt(2026, 8, 25)
            .unwrap()
            .utc_and_hms_opt(12, 0, 0)
            .unwrap();
        let sql = debug_query::<diesel::pg::Pg, _>(&super::refreshable_drafts_filter(1, 7, now))
            .to_string();
        let (_, predicate) = sql.split_once("WHERE ").expect("query has a WHERE clause");
        predicate.to_string()
    }

    /// The predicate this replaced gated on the invoice's own date, so every draft older than
    /// the interval matched forever and the sweep never converged. Staleness must be measured
    /// from the last refresh.
    /// Staleness gates on `data_updated_at`; `billing_period_start` carries the separate horizon
    /// bound, so both columns appear — what matters is which sits next to `data_updated_at`.
    #[test]
    fn staleness_is_measured_from_the_last_refresh() {
        let sql = where_clause();
        assert!(
            sql.contains(
                r#"("invoice"."data_updated_at" IS NULL) OR ("invoice"."data_updated_at" <"#
            ),
            "staleness must gate on the last refresh: {sql}"
        );
    }

    /// A draft nobody is waiting on any more should stop being recomputed rather than
    /// re-querying metering hourly forever.
    /// `invoice_date` is the emission date once finalized, so it cannot anchor a bound about the
    /// period being waited on — both time bounds key on the period, as the grace deadline does.
    #[test]
    fn time_bounds_key_on_the_period_not_the_emission_date() {
        let sql = where_clause();
        assert!(
            !sql.contains(r#""invoice"."invoice_date""#),
            "time bounds must not key on the emission date: {sql}"
        );
    }

    #[test]
    fn drafts_past_the_horizon_are_dropped() {
        let sql = where_clause();
        assert!(
            sql.contains(r#""invoice"."billing_period_start" > "#),
            "missing horizon bound on billing_period_start: {sql}"
        );
    }

    /// The horizon is an ingestion allowance, the same axis grace sits on, so it must not cut in
    /// while the entity's own grace window is still open and late usage is still expected.
    #[test]
    fn an_open_grace_window_keeps_a_draft_eligible_past_the_horizon() {
        let sql = where_clause();
        assert!(
            sql.contains("grace_period_hours") && sql.contains("INTERVAL '1 hour'"),
            "horizon must not cut in before grace: {sql}"
        );
    }

    /// A `CURRENT_TIMESTAMP` comparison against this naive column would resolve through the
    /// session TimeZone; the cutoff is bound instead.
    #[test]
    fn the_cutoff_is_bound_not_taken_from_the_session_clock() {
        let sql = where_clause();
        assert!(!sql.contains("CURRENT_TIMESTAMP"), "{sql}");
    }

    #[test]
    fn only_untouched_recurring_subscription_drafts_are_eligible() {
        let sql = where_clause();
        for clause in [
            "\"status\" =",
            "\"invoice_type\" =",
            "\"subscription_id\" IS NOT NULL",
            "\"consolidated_into_invoice_id\" IS NULL",
            "\"manually_edited_at\" IS NULL",
        ] {
            assert!(sql.contains(clause), "missing {clause} in: {sql}");
        }
    }

    /// Refreshing under a live intent moves `amount_due` away from the amount the provider is
    /// already capturing, which `FinalizeAfterPayment` asserts on.
    #[test]
    fn drafts_with_a_payment_in_flight_are_excluded() {
        let sql = where_clause();
        assert!(sql.contains("!= ALL"), "{sql}");
        assert!(sql.contains("payment_transaction"), "{sql}");
    }
}

/// When a draft finalizes.
#[derive(Debug, Clone, diesel::Queryable)]
pub struct DraftFinalization {
    pub invoice_id: InvoiceId,
    pub finalize_after: NaiveDateTime,
}

/// A customer's stored instants, read and moved when its zones change (ADR-0029).
impl DraftFinalization {
    /// The customer's invoices finalizing at or after `from`.
    pub async fn of_customer_from(
        conn: &mut PgConn,
        customer_id: CustomerId,
        from: NaiveDateTime,
    ) -> DbResult<Vec<Self>> {
        use crate::schema::invoice::dsl as i;
        use diesel_models_core::run::RunQueryDsl;

        i::invoice
            .filter(i::customer_id.eq(customer_id))
            .filter(i::finalize_after.ge(from))
            .select((i::id, i::finalize_after.assume_not_null()))
            .load(conn)
            .await
            .attach("Error while reading a customer's draft finalizations")
            .into_db_result()
    }

    pub async fn move_to(
        conn: &mut PgConn,
        invoice_id: InvoiceId,
        finalize_after: NaiveDateTime,
    ) -> DbResult<()> {
        use crate::schema::invoice::dsl as i;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(i::invoice.filter(i::id.eq(invoice_id)))
            .set(i::finalize_after.eq(finalize_after))
            .execute(conn)
            .await
            .attach("Error while moving a draft's finalization")
            .into_db_result()
            .map(drop)
    }
}
