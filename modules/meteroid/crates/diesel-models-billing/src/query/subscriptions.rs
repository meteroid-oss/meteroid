use crate::errors::IntoDbResult;
use chrono::NaiveDate;

use crate::extend::filtering::{ListFilter, render_list_filter};
use crate::subscriptions::{
    BilledIn, SubscriptionForDisplayRow, SubscriptionRow, SubscriptionRowNew, SubscriptionRowPatch,
};
use crate::{DbResult, PgConn};

use diesel::{
    BoolExpressionMethods, ExpressionMethods, JoinOnDsl, NullableExpressionMethods,
    OptionalExtension, PgSortExpressionMethods, PgTextExpressionMethods, QueryDsl,
    SelectableHelper,
};
use diesel_models_core::run::RunQueryDsl;

use crate::enums::ConnectorProviderEnum;
use crate::extend::connection_metadata;
use crate::extend::order::{OrderByParam, OrderDirection};
use crate::extend::pagination::{Paginate, PaginatedVec, PaginationRequest};
use common_domain::ids::{
    BaseId, ConnectorId, CustomerId, InvoiceId, PlanId, SubscriptionId, TenantId,
};
use error_stack::ResultExt;

impl SubscriptionRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<SubscriptionRow> {
        use crate::schema::subscription::dsl::subscription;

        let query = diesel::insert_into(subscription).values(self);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting subscription")
            .into_db_result()
    }
}

impl SubscriptionRow {
    /// Records how the subscriptions were sold (ADR-0022 §4), when nothing recorded it yet.
    pub async fn mark_sold_via(
        conn: &mut PgConn,
        tenant_id: TenantId,
        ids: &[SubscriptionId],
        sold_via: &str,
    ) -> DbResult<usize> {
        use crate::schema::subscription::dsl as s;
        diesel::update(s::subscription)
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::id.eq_any(ids))
            .filter(s::sold_via.is_null())
            .set(s::sold_via.eq(sold_via))
            .execute(conn)
            .await
            .attach("Error while recording how subscriptions were sold")
            .into_db_result()
    }

    /// The customer's subscriptions not ended whose currency is provisional (ADR-0028) and other
    /// than `currency`: id, plan version, currency.
    pub async fn list_provisional_of_customer(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        currency: &str,
    ) -> DbResult<Vec<(SubscriptionId, common_domain::ids::PlanVersionId, String)>> {
        use crate::schema::subscription::dsl as s;
        s::subscription
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::customer_id.eq(customer_id))
            .filter(s::currency_provisional.eq(true))
            .filter(s::currency.ne(currency.trim().to_ascii_uppercase()))
            .filter(s::status.ne_all([
                crate::enums::SubscriptionStatusEnum::Cancelled,
                crate::enums::SubscriptionStatusEnum::Aborted,
                crate::enums::SubscriptionStatusEnum::Completed,
            ]))
            .select((s::id, s::plan_version_id, s::currency))
            .order(s::id)
            .get_results(conn)
            .await
            .attach("Error while listing a customer's provisional subscriptions")
            .into_db_result()
    }

    /// Those of `customer_ids` holding a subscription not ended whose currency is provisional.
    pub async fn customers_with_provisional(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_ids: &[CustomerId],
    ) -> DbResult<Vec<CustomerId>> {
        use crate::schema::subscription::dsl as s;
        if customer_ids.is_empty() {
            return Ok(vec![]);
        }
        s::subscription
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::customer_id.eq_any(customer_ids))
            .filter(s::currency_provisional.eq(true))
            .filter(s::status.ne_all([
                crate::enums::SubscriptionStatusEnum::Cancelled,
                crate::enums::SubscriptionStatusEnum::Aborted,
                crate::enums::SubscriptionStatusEnum::Completed,
            ]))
            .select(s::customer_id)
            .distinct()
            .get_results(conn)
            .await
            .attach("Error while finding customers with provisional subscriptions")
            .into_db_result()
    }

    /// Sets the currency of the customer's subscriptions `ids`, provisional or fixed.
    pub async fn set_currency(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        ids: &[SubscriptionId],
        currency: &str,
        provisional: bool,
    ) -> DbResult<usize> {
        use crate::schema::subscription::dsl as s;
        if ids.is_empty() {
            return Ok(0);
        }
        diesel::update(s::subscription)
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::customer_id.eq(customer_id))
            .filter(s::id.eq_any(ids))
            .set((
                s::currency.eq(currency.trim().to_ascii_uppercase()),
                s::currency_provisional.eq(provisional),
                s::updated_at.eq(Some(common_clock::now())),
            ))
            .execute(conn)
            .await
            .attach("Error while setting subscriptions' currency")
            .into_db_result()
    }

    /// What bills `subscription_id` in `currency` already: an invoice of it not void, or a money
    /// wallet of its customer holding credit in that currency (ADR-0028).
    pub async fn billed_in(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        currency: &str,
    ) -> DbResult<BilledIn> {
        use diesel::sql_types;

        diesel::sql_query(
            r#"
            SELECT EXISTS (
                       SELECT 1 FROM invoice i
                       WHERE i.tenant_id = $1 AND i.subscription_id = $2
                         AND i.status <> 'VOID'
                         AND upper(i.currency) = $3
                   ) AS invoice,
                   EXISTS (
                       SELECT 1
                       FROM subscription s
                       JOIN customer_credit_account a
                         ON a.tenant_id = s.tenant_id AND a.customer_id = s.customer_id
                       JOIN customer_credit_grant g ON g.account_id = a.id
                       WHERE s.tenant_id = $1 AND s.id = $2
                         AND a.credit_unit_id IS NULL
                         AND upper(a.currency) = $3
                   ) AS wallet
            "#,
        )
        .bind::<sql_types::Uuid, _>(tenant_id)
        .bind::<sql_types::Uuid, _>(subscription_id)
        .bind::<sql_types::Text, _>(currency.trim().to_ascii_uppercase())
        .get_result::<BilledIn>(conn)
        .await
        .attach("Error while reading what bills a subscription in its currency")
        .into_db_result()
    }

    /// Non-terminal subscriptions whose billing cursor has not yet reached their customer's day
    /// holding `now`, i.e. the billing worker is still generating their historical invoices.
    pub async fn count_pending_billing_catchup(
        conn: &mut PgConn,
        tenant_id: TenantId,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DbResult<i64> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::subscription::dsl as s_dsl;

        let query = s_dsl::subscription
            .inner_join(c_dsl::customer.on(c_dsl::id.eq(s_dsl::customer_id)))
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .filter(s_dsl::status.eq_any(crate::enums::SubscriptionStatusEnum::not_terminal()))
            // No customer's day is more than a day from the UTC one: the bound on the UTC day
            // lets the index narrow the rows before each customer's day is read.
            .filter(
                diesel::dsl::sql::<diesel::sql_types::Bool>(
                    "\"subscription\".\"current_period_end\" <= billing_day('UTC', ",
                )
                .bind::<diesel::sql_types::Timestamptz, _>(now)
                .sql(
                    ") + 1 AND \"subscription\".\"current_period_end\" \
                     <= (SELECT billing_day(customer_zone_at(\"customer\".\"timezone\", \
                     \"customer\".\"timezone_history\", a.at), a.at) FROM (SELECT ",
                )
                .bind::<diesel::sql_types::Timestamptz, _>(now)
                .sql("::timestamptz AS at) a)"),
            )
            .count();

        query
            .get_result(conn)
            .await
            .attach("Error while counting subscriptions pending billing catch-up")
            .into_db_result()
    }

    pub async fn insert_subscription_batch(
        conn: &mut PgConn,
        batch: Vec<&SubscriptionRowNew>,
    ) -> DbResult<Vec<SubscriptionRow>> {
        use crate::schema::subscription::dsl::subscription;

        let query = diesel::insert_into(subscription).values(batch);

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while inserting subscription batch")
            .into_db_result()
    }

    pub async fn get_subscription_by_id(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
    ) -> DbResult<SubscriptionForDisplayRow> {
        use crate::schema::subscription::dsl::{id, subscription, tenant_id};

        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;

        let query = subscription
            .filter(id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .inner_join(crate::schema::customer::table)
            .inner_join(
                pv_dsl::plan_version.inner_join(p_dsl::plan.on(p_dsl::id.eq(pv_dsl::plan_id))),
            )
            .select(SubscriptionForDisplayRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_result::<SubscriptionForDisplayRow>(conn)
            .await
            .attach("Error while fetching subscription by ID")
            .into_db_result()
    }

    pub async fn get_customer_id(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
    ) -> DbResult<common_domain::ids::CustomerId> {
        use crate::schema::subscription::dsl::{customer_id, id, subscription, tenant_id};

        subscription
            .filter(id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .select(customer_id)
            .get_result(conn)
            .await
            .attach("Error while fetching subscription customer_id")
            .into_db_result()
    }

    /// Single-column status read — cheaper than `get_subscription_by_id` (no plan/customer joins)
    /// for hot-path guards that only need the current lifecycle state.
    pub async fn get_status(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
    ) -> DbResult<crate::enums::SubscriptionStatusEnum> {
        use crate::schema::subscription::dsl::{id, status, subscription, tenant_id};

        subscription
            .filter(id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .select(status)
            .get_result(conn)
            .await
            .attach("Error while fetching subscription status")
            .into_db_result()
    }

    /// The MRR, in minor units of the currency returned beside it.
    pub async fn get_mrr(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
    ) -> DbResult<(i64, String)> {
        use crate::schema::subscription::dsl::{currency, id, mrr_cents, subscription, tenant_id};

        subscription
            .filter(id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .select((mrr_cents, currency))
            .get_result(conn)
            .await
            .attach("Error while fetching subscription MRR")
            .into_db_result()
    }

    pub async fn get_subscription_period_by_id(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
    ) -> DbResult<(NaiveDate, Option<NaiveDate>)> {
        use crate::schema::subscription::dsl::{
            current_period_end, current_period_start, id, subscription, tenant_id,
        };

        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;

        let query = subscription
            .filter(id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .inner_join(crate::schema::customer::table)
            .inner_join(
                pv_dsl::plan_version.inner_join(p_dsl::plan.on(p_dsl::id.eq(pv_dsl::plan_id))),
            )
            .select((current_period_start, current_period_end));

        let query = crate::debug_sql(query);

        query
            .get_result::<(NaiveDate, Option<NaiveDate>)>(conn)
            .await
            .attach("Error while fetching subscription period by ID")
            .into_db_result()
    }

    pub async fn list_subscriptions_by_ids(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_ids: &[SubscriptionId],
    ) -> DbResult<Vec<SubscriptionForDisplayRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::subscription::dsl::{id, subscription, tenant_id};

        let query = subscription
            .filter(id.eq_any(subscription_ids))
            .filter(tenant_id.eq(tenant_id_param))
            .inner_join(crate::schema::customer::table)
            .inner_join(
                pv_dsl::plan_version.inner_join(p_dsl::plan.on(p_dsl::id.eq(pv_dsl::plan_id))),
            )
            .order(id.desc())
            .select(SubscriptionForDisplayRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching subscriptions by IDs")
            .into_db_result()
    }

    pub async fn list_by_customer_ids(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_ids: &[CustomerId],
    ) -> DbResult<Vec<SubscriptionForDisplayRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::subscription::dsl as s_dsl;

        let query = s_dsl::subscription
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .filter(s_dsl::customer_id.eq_any(customer_ids))
            .inner_join(crate::schema::customer::table)
            .inner_join(
                pv_dsl::plan_version.inner_join(p_dsl::plan.on(p_dsl::id.eq(pv_dsl::plan_id))),
            )
            .select(SubscriptionForDisplayRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching subscriptions by customer IDs")
            .into_db_result()
    }

    pub async fn list_by_ids(
        conn: &mut PgConn,
        ids: &[SubscriptionId],
    ) -> DbResult<Vec<SubscriptionForDisplayRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::subscription::dsl as s_dsl;

        let query = s_dsl::subscription
            .filter(s_dsl::id.eq_any(ids))
            .inner_join(crate::schema::customer::table)
            .inner_join(
                pv_dsl::plan_version.inner_join(p_dsl::plan.on(p_dsl::id.eq(pv_dsl::plan_id))),
            )
            .select(SubscriptionForDisplayRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching subscriptions by IDs")
            .into_db_result()
    }

    pub async fn get_subscription_id_by_invoice_id(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        invoice_id: InvoiceId,
    ) -> DbResult<Option<SubscriptionId>> {
        use crate::schema::invoice::dsl as i_dsl;
        use crate::schema::subscription::dsl as s_dsl;

        let query = i_dsl::invoice
            .filter(i_dsl::id.eq(invoice_id))
            .filter(i_dsl::tenant_id.eq(tenant_id_param))
            .inner_join(s_dsl::subscription.on(s_dsl::id.nullable().eq(i_dsl::subscription_id)))
            .select(s_dsl::id);

        let query = crate::debug_sql(query);

        query
            .get_result::<SubscriptionId>(conn)
            .await
            .optional()
            .attach("Error while fetching subscription by invoice ID")
            .into_db_result()
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn list_subscriptions(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        customer_id_opt: Option<CustomerId>,
        plan_id_param_opt: Option<PlanId>,
        status_opt: Option<Vec<crate::enums::SubscriptionStatusEnum>>,
        trial_opt: Option<TrialListFilter>,
        scheduled: ScheduledListFilter,
        param_search: Option<String>,
        filters: Vec<ListFilter>,
        order_by: Option<&str>,
        pagination: PaginationRequest,
    ) -> DbResult<PaginatedVec<SubscriptionForDisplayRow>> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::subscription::dsl::{
            billing_start_date, created_at, customer_id, end_date, id, mrr_cents, status,
            subscription, tenant_id,
        };

        let mut query = subscription
            .filter(tenant_id.eq(tenant_id_param))
            .inner_join(crate::schema::customer::table)
            .inner_join(
                pv_dsl::plan_version.inner_join(p_dsl::plan.on(p_dsl::id.eq(pv_dsl::plan_id))),
            )
            .into_boxed();

        if let Some(customer_id_param) = customer_id_opt {
            query = query.filter(customer_id.eq(customer_id_param));
        }

        if let Some(plan_id_param) = plan_id_param_opt {
            query = query.filter(p_dsl::id.eq(plan_id_param));
        }

        if let Some(status_param) = status_opt {
            query = query.filter(status.eq_any(status_param));
        }

        if let Some(trial) = trial_opt {
            query = query.filter(id.eq_any(trial.subscription_ids(*tenant_id_param)));
        }

        if scheduled.cancelling_after.is_some() || scheduled.plan_change_scheduled {
            query = query.filter(status.eq_any(ScheduledListFilter::live_statuses()));
        }

        if let Some(after) = scheduled.cancelling_after {
            query = query
                .filter(id.eq_any(ScheduledListFilter::cancelling_ids(*tenant_id_param, after)));
        }

        if scheduled.plan_change_scheduled {
            // Applied once a Switch event names it (as `list_pending` reads it), matched by anti-join.
            query = query.filter(
                diesel::dsl::sql::<diesel::sql_types::Bool>(
                    "subscription.id IN (SELECT c.subscription_id FROM subscription_change c \
                     LEFT JOIN subscription_event ev ON ev.subscription_id = c.subscription_id \
                       AND ev.event_type = 'SWITCH' AND ev.details ->> 'event' = c.id::text \
                     WHERE c.tenant_id = ",
                )
                .bind::<diesel::sql_types::Uuid, _>(*tenant_id_param)
                .sql(" AND c.kind = 'PLAN_CHANGE' AND c.withdrawn_at IS NULL AND ev.id IS NULL)"),
            );
        }

        if let Some(param_search) = param_search
            && !param_search.trim().is_empty()
        {
            query = query.filter(
                c_dsl::name
                    .ilike(format!("%{param_search}%"))
                    .or(p_dsl::name.ilike(format!("%{param_search}%"))),
            );
        }

        for f in filters {
            query = query.filter(render_list_filter(f, "subscription.custom_properties"));
        }

        let order = OrderByParam::parse(order_by, "created_at.desc");

        match (order.column.as_str(), order.direction) {
            ("customer_name", OrderDirection::Asc) => {
                query = query.order((c_dsl::name.asc(), id.asc()))
            }
            ("customer_name", OrderDirection::Desc) => {
                query = query.order((c_dsl::name.desc(), id.desc()))
            }
            ("plan_name", OrderDirection::Asc) => {
                query = query.order((p_dsl::name.asc(), id.asc()))
            }
            ("plan_name", OrderDirection::Desc) => {
                query = query.order((p_dsl::name.desc(), id.desc()))
            }
            ("mrr_cents", OrderDirection::Asc) => query = query.order((mrr_cents.asc(), id.asc())),
            ("mrr_cents", OrderDirection::Desc) => {
                query = query.order((mrr_cents.desc(), id.desc()))
            }
            ("billing_start_date", OrderDirection::Asc) => {
                query = query.order((billing_start_date.asc().nulls_last(), id.asc()))
            }
            ("billing_start_date", OrderDirection::Desc) => {
                query = query.order((billing_start_date.desc().nulls_first(), id.desc()))
            }
            ("end_date", OrderDirection::Asc) => {
                query = query.order((end_date.asc().nulls_last(), id.asc()))
            }
            ("end_date", OrderDirection::Desc) => {
                query = query.order((end_date.desc().nulls_first(), id.desc()))
            }
            ("status", OrderDirection::Asc) => query = query.order((status.asc(), id.asc())),
            ("status", OrderDirection::Desc) => query = query.order((status.desc(), id.desc())),
            ("created_at", OrderDirection::Asc) => {
                query = query.order((created_at.asc(), id.asc()))
            }
            ("created_at", OrderDirection::Desc) => {
                query = query.order((created_at.desc(), id.desc()))
            }
            _ => query = query.order((created_at.desc(), id.desc())),
        }

        let paginated_query = query
            .select(SubscriptionForDisplayRow::as_select())
            .paginate(pagination);

        let paginated_query = crate::debug_sql(paginated_query);

        paginated_query
            .load_and_count_pages::<SubscriptionForDisplayRow>(conn)
            .await
            .attach("Error while fetching subscriptions")
            .into_db_result()
    }

    pub async fn upsert_conn_meta(
        conn: &mut PgConn,
        provider: ConnectorProviderEnum,
        subscription_id: SubscriptionId,
        connector_id: ConnectorId,
        external_id: &str,
        external_company_id: &str,
    ) -> DbResult<()> {
        connection_metadata::upsert(
            conn,
            "subscription",
            provider.as_meta_key(),
            subscription_id.as_uuid(),
            connector_id,
            external_id,
            external_company_id,
        )
        .await
        .map(|_| ())
    }

    pub async fn patch(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
        patch: &SubscriptionRowPatch,
    ) -> DbResult<SubscriptionRow> {
        use crate::schema::subscription::dsl::{id, subscription, tenant_id};

        let query = diesel::update(
            subscription
                .filter(id.eq(subscription_id_param))
                .filter(tenant_id.eq(tenant_id_param)),
        )
        .set(patch);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while updating subscription")
            .into_db_result()
    }

    /// Returns subscriptions that should grant entitlements to their customer.
    ///
    /// "Active" here means the customer is currently entitled to the plan's features.
    /// Included statuses:
    ///   - `Active`: regular paid, in-cycle subscription.
    ///   - `TrialActive`: trial in progress — entitlements granted to let trialists evaluate.
    ///
    /// Excluded by design: `PendingActivation`, `TrialExpired`, `Cancelled`, `Aborted`,
    /// `Completed`. Trial expiration intentionally cuts off feature access until the checkout
    /// settles.
    pub async fn find_active_by_customer(
        conn: &mut PgConn,
        customer_id: CustomerId,
        tenant_id: TenantId,
    ) -> DbResult<Vec<SubscriptionRow>> {
        use crate::enums::SubscriptionStatusEnum;
        use crate::schema::subscription::dsl as s_dsl;
        use error_stack::ResultExt;

        let active_statuses = vec![
            SubscriptionStatusEnum::Active,
            SubscriptionStatusEnum::TrialActive,
        ];

        let query = s_dsl::subscription
            .filter(s_dsl::customer_id.eq(customer_id))
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .filter(s_dsl::status.eq_any(active_statuses))
            .select(SubscriptionRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching active subscriptions by customer")
            .into_db_result()
    }

    /// The subscription when it has not started yet.
    pub async fn find_pending_by_id(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> DbResult<Option<SubscriptionRow>> {
        use crate::enums::SubscriptionStatusEnum;
        use crate::schema::subscription::dsl as s_dsl;

        s_dsl::subscription
            .filter(s_dsl::id.eq(subscription_id))
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .filter(s_dsl::status.eq(SubscriptionStatusEnum::PendingActivation))
            .select(SubscriptionRow::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while fetching a pending subscription")
            .into_db_result()
    }

    pub async fn find_active_by_customers(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_ids: &[CustomerId],
    ) -> DbResult<Vec<SubscriptionRow>> {
        use crate::enums::SubscriptionStatusEnum;
        use crate::schema::subscription::dsl as s_dsl;
        use error_stack::ResultExt;

        if customer_ids.is_empty() {
            return Ok(Vec::new());
        }
        s_dsl::subscription
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .filter(s_dsl::customer_id.eq_any(customer_ids))
            .filter(s_dsl::status.eq_any(vec![
                SubscriptionStatusEnum::Active,
                SubscriptionStatusEnum::TrialActive,
            ]))
            .select(SubscriptionRow::as_select())
            .get_results(conn)
            .await
            .attach("Error while fetching the active subscriptions of customers")
            .into_db_result()
    }

    /// The customer's subscriptions usage attribution reads: all but aborted ones, which never bill.
    pub async fn list_for_usage_attribution(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> DbResult<Vec<SubscriptionRow>> {
        use crate::enums::SubscriptionStatusEnum;
        use crate::schema::subscription::dsl as s_dsl;

        let query = s_dsl::subscription
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .filter(s_dsl::customer_id.eq(customer_id))
            .filter(s_dsl::status.ne(SubscriptionStatusEnum::Aborted))
            .select(SubscriptionRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing the subscriptions of a customer for usage attribution")
            .into_db_result()
    }
}

impl SubscriptionForDisplayRow {
    /// A page of the tenant's subscriptions by id, newest first or oldest first, those past
    /// `after`, at most `limit`: API v2's keyset over an unbounded collection (ADR-0013 §3).
    #[allow(clippy::too_many_arguments)]
    pub async fn list_page(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: Option<CustomerId>,
        plan_id: Option<PlanId>,
        status: Option<Vec<crate::enums::SubscriptionStatusEnum>>,
        trial: Option<TrialListFilter>,
        updated_after: Option<chrono::DateTime<chrono::Utc>>,
        created_after: Option<chrono::NaiveDateTime>,
        created_before: Option<chrono::NaiveDateTime>,
        after: Option<SubscriptionId>,
        newest_first: bool,
        limit: i64,
    ) -> DbResult<Vec<SubscriptionForDisplayRow>> {
        use crate::schema::plan::dsl as p_dsl;
        use crate::schema::plan_version::dsl as pv_dsl;
        use crate::schema::subscription::dsl as s_dsl;

        let mut query = s_dsl::subscription
            .filter(s_dsl::tenant_id.eq(tenant_id))
            .inner_join(crate::schema::customer::table)
            .inner_join(
                pv_dsl::plan_version.inner_join(p_dsl::plan.on(p_dsl::id.eq(pv_dsl::plan_id))),
            )
            .into_boxed();
        if let Some(customer_id) = customer_id {
            query = query.filter(s_dsl::customer_id.eq(customer_id));
        }
        if let Some(plan_id) = plan_id {
            query = query.filter(p_dsl::id.eq(plan_id));
        }
        if let Some(status) = status {
            query = query.filter(s_dsl::status.eq_any(status));
        }
        if let Some(trial) = trial {
            query = query.filter(s_dsl::id.eq_any(trial.subscription_ids(tenant_id)));
        }
        if let Some(updated_after) = updated_after {
            // Changed after it: its own row (its creation when never changed since), or what is
            // read beside it as committed (`subscription_activity`). Each arm reads its index.
            use diesel::sql_types::{Timestamp, Timestamptz, Uuid};
            query = query.filter(
                diesel::dsl::sql::<diesel::sql_types::Bool>(
                    "subscription.id IN (SELECT u.id FROM subscription u WHERE u.tenant_id = ",
                )
                .bind::<Uuid, _>(tenant_id)
                .sql(" AND u.updated_at > ")
                .bind::<Timestamptz, _>(updated_after)
                .sql(" UNION ALL SELECT c.id FROM subscription c WHERE c.tenant_id = ")
                .bind::<Uuid, _>(tenant_id)
                .sql(" AND c.updated_at IS NULL AND c.created_at > ")
                .bind::<Timestamp, _>(updated_after.naive_utc())
                .sql(" UNION ALL SELECT a.subscription_id FROM subscription_activity a WHERE a.tenant_id = ")
                .bind::<Uuid, _>(tenant_id)
                .sql(" AND a.updated_at > ")
                .bind::<Timestamptz, _>(updated_after)
                .sql(")"),
            );
        }
        if let Some(created_after) = created_after {
            query = query.filter(s_dsl::created_at.gt(created_after));
        }
        if let Some(created_before) = created_before {
            query = query.filter(s_dsl::created_at.lt(created_before));
        }
        query = match (after, newest_first) {
            (Some(after), true) => query.filter(s_dsl::id.lt(after)),
            (Some(after), false) => query.filter(s_dsl::id.gt(after)),
            (None, _) => query,
        };
        let query = if newest_first {
            query.order(s_dsl::id.desc())
        } else {
            query.order(s_dsl::id.asc())
        }
        .limit(limit)
        .select(SubscriptionForDisplayRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching a page of subscriptions")
            .into_db_result()
    }
}

/// When what API v2 reads beside a subscription last changed (ADR-0013 §10), for those of `ids`
/// that changed since it was kept.
pub async fn subscription_activity(
    conn: &mut PgConn,
    ids: &[SubscriptionId],
) -> DbResult<Vec<(SubscriptionId, chrono::DateTime<chrono::Utc>)>> {
    use crate::schema::subscription_activity::dsl as a_dsl;

    a_dsl::subscription_activity
        .filter(a_dsl::subscription_id.eq_any(ids))
        .select((a_dsl::subscription_id, a_dsl::updated_at))
        .get_results(conn)
        .await
        .attach("Error while reading when subscriptions last changed")
        .into_db_result()
}

/// The changes still to come a subscription list narrows to, of live subscriptions only, each
/// matched in an uncorrelated subselect.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScheduledListFilter {
    /// A cancellation dated after this instant.
    pub cancelling_after: Option<chrono::NaiveDateTime>,
    /// A plan change neither withdrawn nor applied.
    pub plan_change_scheduled: bool,
}

impl ScheduledListFilter {
    fn live_statuses() -> Vec<crate::enums::SubscriptionStatusEnum> {
        use crate::enums::SubscriptionStatusEnum as S;
        vec![
            S::PendingActivation,
            S::TrialActive,
            S::Active,
            S::TrialExpired,
        ]
    }

    fn cancelling_ids(
        tenant_id: TenantId,
        after: chrono::NaiveDateTime,
    ) -> crate::schema::subscription_ending::BoxedQuery<
        'static,
        diesel::pg::Pg,
        diesel::sql_types::Uuid,
    > {
        use crate::schema::subscription_ending::dsl as e;
        e::subscription_ending
            .filter(e::tenant_id.eq(tenant_id))
            .filter(e::kind.eq(crate::subscription_facts::ENDING_CANCEL))
            .filter(e::at.gt(after))
            .select(e::subscription_id)
            .into_boxed()
    }
}

/// The trials a subscription list narrows to, matched in an uncorrelated subselect of
/// `subscription_trial` (a semi-join, never a per-row lookup).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialListFilter {
    /// Running, ending within `days` after its customer's day holding `now`.
    EndingWithin {
        now: chrono::DateTime<chrono::Utc>,
        days: u32,
    },
    /// Ended with this outcome (AWAITING_DECISION, AWAITING_PAYMENT).
    Outcome(&'static str),
}

impl TrialListFilter {
    fn subscription_ids(
        self,
        tenant_id: TenantId,
    ) -> crate::schema::subscription_trial::BoxedQuery<
        'static,
        diesel::pg::Pg,
        diesel::sql_types::Uuid,
    > {
        use crate::schema::subscription_trial::dsl as t;
        let query = t::subscription_trial
            .filter(t::tenant_id.eq(tenant_id))
            .select(t::subscription_id)
            .into_boxed();
        match self {
            TrialListFilter::EndingWithin { now, days } => {
                query.filter(t::outcome.is_null()).filter(
                    diesel::dsl::sql::<diesel::sql_types::Bool>(
                        "(\"subscription_trial\".\"until_date\" - (SELECT billing_day(\
                         customer_zone_at(c.timezone, c.timezone_history, a.at), a.at) \
                         FROM (SELECT ",
                    )
                    .bind::<diesel::sql_types::Timestamptz, _>(now)
                    .sql(
                        "::timestamptz AS at) a, subscription s \
                         JOIN customer c ON c.id = s.customer_id \
                         WHERE s.id = \"subscription_trial\".\"subscription_id\")) BETWEEN 1 AND ",
                    )
                    .bind::<diesel::sql_types::BigInt, _>(i64::from(days)),
                )
            }
            TrialListFilter::Outcome(outcome) => query.filter(t::outcome.eq(outcome)),
        }
    }
}
