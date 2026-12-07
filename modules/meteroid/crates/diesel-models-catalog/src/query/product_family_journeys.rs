use crate::errors::IntoDbResult;
use crate::product_family_journeys::{PricingPageSwitchesRow, ProductFamilyJourneyRow};
use crate::{DbResult, PgConn};
use common_domain::ids::{CustomerId, ProductFamilyId, TenantId};
use diesel::sql_types::{Array, BigInt, Bool, Text, Uuid};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl, QueryableByName, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl ProductFamilyJourneyRow {
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> DbResult<Option<ProductFamilyJourneyRow>> {
        use crate::schema::product_family_journey::dsl as j;

        let query = j::product_family_journey
            .filter(j::tenant_id.eq(tenant_id))
            .filter(j::product_family_id.eq(product_family_id))
            .select(ProductFamilyJourneyRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a product family's journey")
            .into_db_result()
    }

    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Vec<ProductFamilyJourneyRow>> {
        use crate::schema::product_family_journey::dsl as j;

        let query = j::product_family_journey
            .filter(j::tenant_id.eq(tenant_id))
            .select(ProductFamilyJourneyRow::as_select());
        let query = crate::debug_sql(query);
        query
            .load(conn)
            .await
            .attach("Error while listing journeys")
            .into_db_result()
    }

    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<ProductFamilyJourneyRow> {
        use crate::schema::product_family_journey::dsl as j;

        let query = diesel::insert_into(j::product_family_journey)
            .values(self)
            .on_conflict(j::product_family_id)
            .do_update()
            .set((
                j::signup_plan_id.eq(self.signup_plan_id),
                j::signup_option.eq(self.signup_option.clone()),
                j::get_started.eq(self.get_started.clone()),
                j::signup_url.eq(self.signup_url.clone()),
                j::checkout_allow_coupon_codes.eq(self.checkout_allow_coupon_codes),
                j::checkout_require_billing_address.eq(self.checkout_require_billing_address),
                j::checkout_tax_id_collection.eq(self.checkout_tax_id_collection),
                j::checkout_only_buyer_type.eq(self.checkout_only_buyer_type),
                j::checkout_success_url.eq(self.checkout_success_url.clone()),
                j::checkout_cancel_url.eq(self.checkout_cancel_url.clone()),
                // A checkout token, once made, is never replaced nor cleared.
                j::checkout_token.eq(diesel::dsl::sql::<diesel::sql_types::Nullable<Text>>(
                    "COALESCE(product_family_journey.checkout_token, excluded.checkout_token)",
                )),
                // Kept while on: customers cancelled since then return, not those before.
                j::cancelled_return_since.eq(diesel::dsl::sql::<
                    diesel::sql_types::Nullable<diesel::sql_types::Timestamptz>,
                >(
                    "CASE WHEN excluded.cancelled_return_since IS NULL THEN NULL
                     ELSE COALESCE(product_family_journey.cancelled_return_since,
                                   excluded.cancelled_return_since) END",
                )),
                j::updated_at.eq(common_clock::now()),
            ))
            .returning(ProductFamilyJourneyRow::as_returning());
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while saving a product family's journey")
            .into_db_result()
    }

    /// The journey whose hosted checkout `token` names, of any tenant.
    pub async fn find_by_checkout_token(
        conn: &mut PgConn,
        token: &str,
    ) -> DbResult<Option<ProductFamilyJourneyRow>> {
        use crate::schema::product_family_journey::dsl as j;

        let query = j::product_family_journey
            .filter(j::checkout_token.eq(token))
            .select(ProductFamilyJourneyRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a journey by its checkout token")
            .into_db_result()
    }

    /// Sets the checkout token of a journey without one; none when it has one already.
    pub async fn set_checkout_token_if_missing(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        token: &str,
    ) -> DbResult<Option<ProductFamilyJourneyRow>> {
        use crate::schema::product_family_journey::dsl as j;

        let query = diesel::update(j::product_family_journey)
            .filter(j::tenant_id.eq(tenant_id))
            .filter(j::product_family_id.eq(product_family_id))
            .filter(j::checkout_token.is_null())
            .set(j::checkout_token.eq(token))
            .returning(ProductFamilyJourneyRow::as_returning());
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .optional()
            .attach("Error while setting a journey's checkout token")
            .into_db_result()
    }
}

impl PricingPageSwitchesRow {
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> DbResult<Option<PricingPageSwitchesRow>> {
        use crate::schema::product_family_journey::dsl as j;

        let query = j::product_family_journey
            .filter(j::tenant_id.eq(tenant_id))
            .filter(j::product_family_id.eq(product_family_id))
            .select(PricingPageSwitchesRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a pricing page's switches")
            .into_db_result()
    }

    /// Writes the switches only: the journey's other columns keep their values (or defaults).
    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<PricingPageSwitchesRow> {
        use crate::schema::product_family_journey::dsl as j;

        let query = diesel::insert_into(j::product_family_journey)
            .values(self)
            .on_conflict(j::product_family_id)
            .do_update()
            .set((
                j::page_options.eq(self.page_options.clone()),
                j::page_currencies.eq(self.page_currencies.clone()),
                j::updated_at.eq(common_clock::now()),
            ))
            .returning(PricingPageSwitchesRow::as_returning());
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while saving a pricing page's switches")
            .into_db_result()
    }
}

/// `c`, a customer of `$1` not archived, has no subscription still going to a plan of family `$2`.
const PLANLESS: &str = "c.tenant_id = $1 AND c.archived_at IS NULL AND NOT EXISTS (
    SELECT 1 FROM subscription s
    JOIN plan_version pv ON pv.id = s.plan_version_id
    JOIN plan p ON p.id = pv.plan_id
    WHERE s.tenant_id = $1 AND s.customer_id = c.id AND p.product_family_id = $2
      AND s.status NOT IN ('CANCELLED', 'ABORTED', 'COMPLETED'))";

/// `c` had a subscription to a plan of family `$2` that ended.
const CHURNED: &str = "EXISTS (
    SELECT 1 FROM subscription s
    JOIN plan_version pv ON pv.id = s.plan_version_id
    JOIN plan p ON p.id = pv.plan_id
    WHERE s.tenant_id = $1 AND s.customer_id = c.id AND p.product_family_id = $2
      AND s.status IN ('CANCELLED', 'COMPLETED'))";

/// How many customers have no plan in a product family, per currency (empty: none yet) and churn.
#[derive(QueryableByName, Debug, Clone, PartialEq, Eq)]
pub struct PlanlessCount {
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = Bool)]
    pub churned: bool,
    #[diesel(sql_type = BigInt)]
    pub customers: i64,
}

#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type = Uuid)]
    id: CustomerId,
}

#[derive(QueryableByName)]
struct BoolRow {
    #[diesel(sql_type = Bool)]
    value: bool,
}

pub async fn count_planless(
    conn: &mut PgConn,
    tenant_id: TenantId,
    product_family_id: ProductFamilyId,
) -> DbResult<Vec<PlanlessCount>> {
    diesel::sql_query(format!(
        "SELECT upper(coalesce(c.currency, '')) AS currency, {CHURNED} AS churned,
                count(*) AS customers
         FROM customer c WHERE {PLANLESS} GROUP BY 1, 2"
    ))
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(product_family_id)
    .get_results(conn)
    .await
    .attach("Error while counting the customers without a plan in a product family")
    .into_db_result()
}

/// The customers not archived whose start in family `$2` is unfinished: a subscription pending
/// its activation or its trial's checkout, none active.
pub async fn count_unfinished(
    conn: &mut PgConn,
    tenant_id: TenantId,
    product_family_id: ProductFamilyId,
) -> DbResult<i64> {
    #[derive(QueryableByName)]
    struct CountRow {
        #[diesel(sql_type = BigInt)]
        customers: i64,
    }
    let in_family = |statuses: &str| {
        format!(
            "EXISTS (SELECT 1 FROM subscription s
                JOIN plan_version pv ON pv.id = s.plan_version_id
                JOIN plan p ON p.id = pv.plan_id
                WHERE s.tenant_id = $1 AND s.customer_id = c.id AND p.product_family_id = $2
                  AND s.status IN ({statuses}))"
        )
    };
    diesel::sql_query(format!(
        "SELECT count(*) AS customers FROM customer c
         WHERE c.tenant_id = $1 AND c.archived_at IS NULL AND {} AND NOT {}",
        in_family("'PENDING_ACTIVATION', 'TRIAL_EXPIRED'"),
        in_family("'ACTIVE', 'TRIAL_ACTIVE'"),
    ))
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(product_family_id)
    .get_result::<CountRow>(conn)
    .await
    .map(|row| row.customers)
    .attach("Error while counting the customers with an unfinished start in a product family")
    .into_db_result()
}

/// Those paying in one of `currencies` (upper-case), churned ones only with `include_churned`.
pub async fn planless_customer_ids(
    conn: &mut PgConn,
    tenant_id: TenantId,
    product_family_id: ProductFamilyId,
    currencies: &[String],
    include_churned: bool,
) -> DbResult<Vec<CustomerId>> {
    diesel::sql_query(format!(
        "SELECT c.id FROM customer c WHERE {PLANLESS}
           AND upper(coalesce(c.currency, '')) = ANY($3) AND ($4 OR NOT {CHURNED})
         ORDER BY c.id"
    ))
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(product_family_id)
    .bind::<Array<Text>, _>(currencies)
    .bind::<Bool, _>(include_churned)
    .get_results::<IdRow>(conn)
    .await
    .map(|rows| rows.into_iter().map(|row| row.id).collect())
    .attach("Error while listing the customers without a plan in a product family")
    .into_db_result()
}

/// What an eligibility rule reads of a customer: its billing address and custom properties.
#[derive(QueryableByName, Debug, Clone)]
pub struct PlanlessFacts {
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Jsonb>)]
    pub billing_address: Option<serde_json::Value>,
    #[diesel(sql_type = diesel::sql_types::Jsonb)]
    pub custom_properties: serde_json::Value,
}

/// `planless_customer_ids`, as what an eligibility rule reads of each.
pub async fn planless_customer_facts(
    conn: &mut PgConn,
    tenant_id: TenantId,
    product_family_id: ProductFamilyId,
    currencies: &[String],
    include_churned: bool,
) -> DbResult<Vec<PlanlessFacts>> {
    diesel::sql_query(format!(
        "SELECT c.billing_address, c.custom_properties FROM customer c WHERE {PLANLESS}
           AND upper(coalesce(c.currency, '')) = ANY($3) AND ($4 OR NOT {CHURNED})"
    ))
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(product_family_id)
    .bind::<Array<Text>, _>(currencies)
    .bind::<Bool, _>(include_churned)
    .get_results(conn)
    .await
    .attach("Error while reading the customers without a plan in a product family")
    .into_db_result()
}

/// Which customers `planless_customers_page` reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanlessCandidates {
    /// No plan in the family and none ended there, paying in one of the currencies.
    Never,
    /// No plan in the family since theirs ended.
    Ended,
    /// No plan and none ended, paying in none of the currencies (in any, with `all_currencies`),
    /// and those whose start in the family is unfinished.
    LeftOff { all_currencies: bool },
}

/// A customer `planless_customers_page` reads: who it is, and what the sign-up plan checks.
#[derive(QueryableByName, Debug, Clone)]
pub struct PlanlessCustomer {
    #[diesel(sql_type = Uuid)]
    pub id: CustomerId,
    #[diesel(sql_type = Text)]
    pub name: String,
    #[diesel(sql_type = diesel::sql_types::Nullable<Text>)]
    pub billing_email: Option<String>,
    #[diesel(sql_type = Text)]
    pub currency: String,
    #[diesel(sql_type = Bool)]
    pub unfinished: bool,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Jsonb>)]
    pub billing_address: Option<serde_json::Value>,
    #[diesel(sql_type = diesel::sql_types::Jsonb)]
    pub custom_properties: serde_json::Value,
}

/// Up to `limit` of `candidates` by name, after `after` (a name and id).
pub async fn planless_customers_page(
    conn: &mut PgConn,
    tenant_id: TenantId,
    product_family_id: ProductFamilyId,
    candidates: PlanlessCandidates,
    currencies: &[String],
    after: Option<(&str, CustomerId)>,
    limit: i64,
) -> DbResult<Vec<PlanlessCustomer>> {
    let in_family = |statuses: &str| {
        format!(
            "EXISTS (SELECT 1 FROM subscription s
                JOIN plan_version pv ON pv.id = s.plan_version_id
                JOIN plan p ON p.id = pv.plan_id
                WHERE s.tenant_id = $1 AND s.customer_id = c.id AND p.product_family_id = $2
                  AND s.status IN ({statuses}))"
        )
    };
    let unfinished = format!(
        "(c.tenant_id = $1 AND c.archived_at IS NULL AND {} AND NOT {})",
        in_family("'PENDING_ACTIVATION', 'TRIAL_EXPIRED'"),
        in_family("'ACTIVE', 'TRIAL_ACTIVE'"),
    );
    let currency = "upper(coalesce(c.currency, ''))";
    let filter = match candidates {
        PlanlessCandidates::Never => {
            format!("{PLANLESS} AND NOT {CHURNED} AND {currency} = ANY($3)")
        }
        PlanlessCandidates::Ended => format!("{PLANLESS} AND {CHURNED}"),
        PlanlessCandidates::LeftOff { all_currencies } => format!(
            "(({PLANLESS} AND NOT {CHURNED} AND ({all_currencies} OR NOT {currency} = ANY($3)))
              OR {unfinished})"
        ),
    };
    diesel::sql_query(format!(
        "SELECT c.id, c.name, c.billing_email, {currency} AS currency, {unfinished} AS unfinished,
                c.billing_address, c.custom_properties
         FROM customer c
         WHERE {filter} AND ($4::text IS NULL OR (c.name, c.id) > ($4, $5))
         ORDER BY c.name, c.id
         LIMIT $6"
    ))
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(product_family_id)
    .bind::<Array<Text>, _>(currencies)
    .bind::<diesel::sql_types::Nullable<Text>, _>(after.map(|(name, _)| name))
    .bind::<diesel::sql_types::Nullable<Uuid>, _>(after.map(|(_, id)| id))
    .bind::<BigInt, _>(limit)
    .get_results(conn)
    .await
    .attach("Error while listing the customers without a plan in a product family")
    .into_db_result()
}

pub async fn is_planless(
    conn: &mut PgConn,
    tenant_id: TenantId,
    product_family_id: ProductFamilyId,
    customer_id: CustomerId,
) -> DbResult<bool> {
    diesel::sql_query(format!(
        "SELECT EXISTS (SELECT 1 FROM customer c WHERE {PLANLESS} AND c.id = $3) AS value"
    ))
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(product_family_id)
    .bind::<Uuid, _>(customer_id)
    .get_result::<BoolRow>(conn)
    .await
    .map(|row| row.value)
    .attach("Error while checking a customer has no plan in a product family")
    .into_db_result()
}

#[derive(QueryableByName)]
struct FamilyRow {
    #[diesel(sql_type = Uuid)]
    product_family_id: ProductFamilyId,
}

/// The product families whose journey takes `$2`, a customer not archived, back to its sign-up
/// plan: its latest subscription there was cancelled since the journey turned it on, to a plan
/// other than the sign-up plan, and nothing there is still going.
pub async fn families_returning(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
) -> DbResult<Vec<ProductFamilyId>> {
    diesel::sql_query(
        "SELECT DISTINCT p.product_family_id
         FROM subscription s
         JOIN plan_version pv ON pv.id = s.plan_version_id
         JOIN plan p ON p.id = pv.plan_id
         JOIN product_family_journey j
           ON j.product_family_id = p.product_family_id AND j.tenant_id = s.tenant_id
         JOIN subscription_ending e ON e.subscription_id = s.id AND e.kind = 'CANCEL'
         JOIN customer c ON c.id = s.customer_id AND c.tenant_id = s.tenant_id
         WHERE s.tenant_id = $1 AND s.customer_id = $2 AND s.status = 'CANCELLED'
           AND c.archived_at IS NULL
           AND j.cancelled_return_since IS NOT NULL
           AND e.at >= (j.cancelled_return_since AT TIME ZONE 'UTC')
           AND p.id IS DISTINCT FROM j.signup_plan_id
           AND NOT EXISTS (
               SELECT 1 FROM subscription later
               JOIN plan_version lpv ON lpv.id = later.plan_version_id
               JOIN plan lp ON lp.id = lpv.plan_id
               WHERE later.tenant_id = $1 AND later.customer_id = $2
                 AND lp.product_family_id = p.product_family_id
                 AND later.id <> s.id
                 AND (later.created_at > s.created_at
                      OR later.status NOT IN ('CANCELLED', 'ABORTED', 'COMPLETED')))",
    )
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(customer_id)
    .get_results::<FamilyRow>(conn)
    .await
    .map(|rows| rows.into_iter().map(|row| row.product_family_id).collect())
    .attach("Error while listing the product lines a cancelled customer returns to")
    .into_db_result()
}
