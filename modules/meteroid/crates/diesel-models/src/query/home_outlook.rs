//! Read-only loads Home's next 30 days are built from, each one query over the tenant's
//! subscriptions that still bill (pending, trialing, active).
use crate::applied_coupons::AppliedCouponDetailedRow;
use crate::enums::{SubscriptionChangeKindEnum, SubscriptionStatusEnum};
use crate::errors::IntoDbResult;
use crate::subscription_add_ons::SubscriptionAddOnRow;
use crate::subscription_changes::SubscriptionChangeRow;
use crate::subscription_components::SubscriptionComponentRow;
use crate::subscription_facts::SubscriptionPlanWindowRow;
use crate::{DbResult, PgConn};
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use common_domain::ids::{
    BaseId, CreditGrantId, CustomerId, ManagedQuantityId, SubscriptionId, TenantId,
};
use diesel::{
    BoolExpressionMethods, ExpressionMethods, QueryDsl, QueryableByName, SelectableHelper,
    sql_types,
};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

/// A subscription that still bills, with what decides when it does: its trial, its endings, and
/// whether today's period invoice is written already.
#[derive(Debug, Clone, QueryableByName)]
pub struct OutlookSubscriptionRow {
    #[diesel(sql_type = sql_types::Uuid)]
    pub id: SubscriptionId,
    #[diesel(sql_type = sql_types::Uuid)]
    pub customer_id: CustomerId,
    #[diesel(sql_type = sql_types::Text)]
    pub customer_name: String,
    /// The zone from the customer's last switch on: read with `timezone_history` through
    /// `timezone_history()`, never alone.
    #[diesel(sql_type = sql_types::Text)]
    pub timezone: common_domain::timezone::Timezone,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Jsonb>)]
    pub timezone_history: Option<serde_json::Value>,
    #[diesel(sql_type = sql_types::Text)]
    pub currency: String,
    #[diesel(sql_type = sql_types::Text)]
    pub status: String,
    #[diesel(sql_type = sql_types::Date)]
    pub start_date: NaiveDate,
    #[diesel(sql_type = sql_types::SmallInt)]
    pub billing_day_anchor: i16,
    #[diesel(sql_type = sql_types::Text)]
    pub period: String,
    #[diesel(sql_type = sql_types::BigInt)]
    pub mrr_cents: i64,
    #[diesel(sql_type = sql_types::Bool)]
    pub start_settled: bool,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Date>)]
    pub trial_until: Option<NaiveDate>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Bool>)]
    pub trial_free: Option<bool>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Text>)]
    pub trial_end_action: Option<String>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Text>)]
    pub trial_outcome: Option<String>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamp>)]
    pub cancel_at: Option<NaiveDateTime>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Timestamp>)]
    pub complete_at: Option<NaiveDateTime>,
    /// The `Created` event's MRR not booked yet: what its first paid period adds to `mrr_cents`.
    #[diesel(sql_type = sql_types::BigInt)]
    pub unbooked_created_mrr: i64,
    #[diesel(sql_type = sql_types::Bool)]
    pub invoiced_today: bool,
}

impl OutlookSubscriptionRow {
    /// Its customer's zones (ADR-0029).
    pub fn timezone_history(&self) -> DbResult<common_domain::timezone_history::TimezoneHistory> {
        diesel_models_core::customers::stored_history(self.timezone, self.timezone_history.clone())
    }
}

pub async fn list_subscriptions(
    conn: &mut PgConn,
    tenant_id: TenantId,
    today: NaiveDate,
) -> DbResult<Vec<OutlookSubscriptionRow>> {
    diesel::sql_query(
        "WITH live AS (
             SELECT id FROM subscription
             WHERE tenant_id = $1 AND status IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE')
         ),
         endings AS (
             SELECT e.subscription_id,
                    MIN(e.at) FILTER (WHERE e.kind = 'CANCEL') AS cancel_at,
                    MIN(e.at) FILTER (WHERE e.kind = 'COMPLETE') AS complete_at
             FROM subscription_ending e
             WHERE e.tenant_id = $1
             GROUP BY e.subscription_id
         ),
         created AS (
             SELECT ev.subscription_id, SUM(ev.mrr_delta)::bigint AS unbooked
             FROM subscription_event ev
             JOIN live ON live.id = ev.subscription_id
             WHERE ev.event_type = 'CREATED'
               AND ev.bi_mrr_movement_log_id IS NULL
               AND ev.mrr_delta IS NOT NULL
             GROUP BY ev.subscription_id
         ),
         invoiced AS (
             SELECT i.subscription_id
             FROM invoice i
             WHERE i.tenant_id = $1
               AND i.invoice_type = 'RECURRING'
               AND i.billing_period_start = $2
               AND i.status <> 'VOID'
               AND i.subscription_id IS NOT NULL
             GROUP BY i.subscription_id
         )
         SELECT s.id, s.customer_id, c.name AS customer_name, c.timezone, c.timezone_history,
                s.currency::text AS currency,
                s.status::text AS status, s.start_date, s.billing_day_anchor,
                s.period::text AS period, s.mrr_cents,
                (ss.subscription_id IS NOT NULL) AS start_settled,
                t.until_date AS trial_until, t.free AS trial_free,
                t.end_action AS trial_end_action, t.outcome AS trial_outcome,
                en.cancel_at, en.complete_at,
                COALESCE(cr.unbooked, 0)::bigint AS unbooked_created_mrr,
                (inv.subscription_id IS NOT NULL) AS invoiced_today
         FROM subscription s
         JOIN live ON live.id = s.id
         JOIN customer c ON c.id = s.customer_id AND c.tenant_id = $1
         LEFT JOIN subscription_start_settled ss ON ss.subscription_id = s.id
         LEFT JOIN subscription_trial t ON t.subscription_id = s.id
         LEFT JOIN endings en ON en.subscription_id = s.id
         LEFT JOIN created cr ON cr.subscription_id = s.id
         LEFT JOIN invoiced inv ON inv.subscription_id = s.id",
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .bind::<sql_types::Date, _>(today)
    .get_results::<OutlookSubscriptionRow>(conn)
    .await
    .attach("Error while listing the subscriptions of the outlook")
    .into_db_result()
}

pub async fn list_plan_windows(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> DbResult<Vec<SubscriptionPlanWindowRow>> {
    use crate::schema::subscription as s;
    use crate::schema::subscription_plan_window as w;

    let query = w::table
        .inner_join(s::table)
        .filter(w::tenant_id.eq(tenant_id))
        .filter(s::tenant_id.eq(tenant_id))
        .filter(s::status.eq_any(SubscriptionStatusEnum::not_terminal()))
        .select(SubscriptionPlanWindowRow::as_select());

    let query = crate::debug_sql(query);

    query
        .get_results(conn)
        .await
        .attach("Error while listing the plan windows of the outlook")
        .into_db_result()
}

/// Every component row, closed ones included: a run of rows billing alike keeps the grid it
/// started on.
pub async fn list_components(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> DbResult<Vec<SubscriptionComponentRow>> {
    use crate::schema::subscription as s;
    use crate::schema::subscription_component as sc;

    let query = sc::table
        .inner_join(s::table)
        .filter(s::tenant_id.eq(tenant_id))
        .filter(s::status.eq_any(SubscriptionStatusEnum::not_terminal()))
        .select(SubscriptionComponentRow::as_select());

    let query = crate::debug_sql(query);

    query
        .get_results(conn)
        .await
        .attach("Error while listing the components of the outlook")
        .into_db_result()
}

/// Every add-on row, closed ones included (see [`list_components`]).
pub async fn list_add_ons(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> DbResult<Vec<SubscriptionAddOnRow>> {
    use crate::schema::subscription as s;
    use crate::schema::subscription_add_on as sa;

    let query = sa::table
        .inner_join(s::table)
        .filter(s::tenant_id.eq(tenant_id))
        .filter(s::status.eq_any(SubscriptionStatusEnum::not_terminal()))
        .select(SubscriptionAddOnRow::as_select());

    let query = crate::debug_sql(query);

    query
        .get_results(conn)
        .await
        .attach("Error while listing the add-ons of the outlook")
        .into_db_result()
}

#[derive(Debug, Clone, QueryableByName)]
pub struct OutlookSeatRow {
    #[diesel(sql_type = sql_types::Uuid)]
    pub subscription_id: SubscriptionId,
    #[diesel(sql_type = sql_types::Uuid)]
    pub managed_quantity_id: ManagedQuantityId,
    #[diesel(sql_type = sql_types::Integer)]
    pub delta: i32,
    #[diesel(sql_type = sql_types::Integer)]
    pub prev_active_slots: i32,
    #[diesel(sql_type = sql_types::Timestamp)]
    pub effective_at: NaiveDateTime,
    #[diesel(sql_type = sql_types::Timestamp)]
    pub transaction_at: NaiveDateTime,
}

/// The active seat transactions taking effect before `until`.
pub async fn list_seat_transactions(
    conn: &mut PgConn,
    tenant_id: TenantId,
    until: NaiveDateTime,
) -> DbResult<Vec<OutlookSeatRow>> {
    diesel::sql_query(
        "SELECT st.subscription_id, st.managed_quantity_id, st.delta, st.prev_active_slots,
                st.effective_at, st.transaction_at
         FROM slot_transaction st
         JOIN subscription s ON s.id = st.subscription_id
         WHERE s.tenant_id = $1
           AND s.status IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE')
           AND st.status = 'ACTIVE'
           AND st.effective_at < $2",
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .bind::<sql_types::Timestamp, _>(until)
    .get_results::<OutlookSeatRow>(conn)
    .await
    .attach("Error while listing the seat transactions of the outlook")
    .into_db_result()
}

/// The plan changes not withdrawn taking effect in `[from, until)`.
pub async fn list_plan_changes(
    conn: &mut PgConn,
    tenant_id: TenantId,
    from: NaiveDateTime,
    until: NaiveDateTime,
) -> DbResult<Vec<SubscriptionChangeRow>> {
    use crate::schema::subscription as s;
    use crate::schema::subscription_change as ch;

    let query = ch::table
        .inner_join(s::table)
        .filter(ch::tenant_id.eq(tenant_id))
        .filter(s::tenant_id.eq(tenant_id))
        .filter(s::status.eq_any(SubscriptionStatusEnum::not_terminal()))
        .filter(ch::kind.eq(SubscriptionChangeKindEnum::PlanChange))
        .filter(ch::withdrawn_at.is_null())
        .filter(ch::effective_at.ge(from).and(ch::effective_at.lt(until)))
        .select(SubscriptionChangeRow::as_select());

    let query = crate::debug_sql(query);

    query
        .get_results(conn)
        .await
        .attach("Error while listing the plan changes of the outlook")
        .into_db_result()
}

/// Whether a subscription's renewal carries a price change: its term's (an uplift, renewal terms,
/// a renewal phase or a rollout's), or the first rollout price change still ahead of it.
#[derive(Debug, Clone, QueryableByName)]
pub struct OutlookPriceChangeRow {
    #[diesel(sql_type = sql_types::Uuid)]
    pub subscription_id: SubscriptionId,
    #[diesel(sql_type = sql_types::Bool)]
    pub term_changes_price: bool,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Date>)]
    pub rollout_on: Option<NaiveDate>,
}

/// A rollout counts once scheduled, for the subscriptions it is ready to write or
/// has written on and does not leave at their price.
pub async fn list_price_changes(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_ids: &[SubscriptionId],
    today: NaiveDate,
) -> DbResult<Vec<OutlookPriceChangeRow>> {
    if subscription_ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<uuid::Uuid> = subscription_ids.iter().map(BaseId::as_uuid).collect();
    diesel::sql_query(
        "WITH rollouts AS (
             SELECT x.subscription_id, MIN(x.effective_date) AS first_on
             FROM rollout_subscription x
             JOIN rollout r ON r.id = x.rollout_id AND r.tenant_id = $1
             WHERE x.tenant_id = $1
               AND x.subscription_id = ANY($2)
               AND r.status = 'SCHEDULED'
               AND x.status IN ('READY', 'WRITTEN')
               AND NOT x.left_out_by_hand
               AND x.effective_date >= $3
               AND x.before_cents IS NOT NULL
               AND x.after_cents IS NOT NULL
               AND x.after_cents <> x.before_cents
             GROUP BY x.subscription_id
         )
         SELECT s.id AS subscription_id,
                COALESCE(t.uplift_percent <> 0
                         OR t.renewal_phase_id IS NOT NULL
                         OR t.renewal_terms IS NOT NULL
                         OR t.renewal_rollout_id IS NOT NULL, false) AS term_changes_price,
                ro.first_on AS rollout_on
         FROM subscription s
         LEFT JOIN subscription_term t ON t.subscription_id = s.id AND t.tenant_id = $1
         LEFT JOIN rollouts ro ON ro.subscription_id = s.id
         WHERE s.tenant_id = $1 AND s.id = ANY($2)",
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .bind::<sql_types::Array<sql_types::Uuid>, _>(ids)
    .bind::<sql_types::Date, _>(today)
    .get_results::<OutlookPriceChangeRow>(conn)
    .await
    .attach("Error while listing the price changes of the outlook")
    .into_db_result()
}

/// A paid grant lapsing with some value left, with the wallet it is held in.
#[derive(Debug, Clone, QueryableByName)]
pub struct OutlookGrantRow {
    #[diesel(sql_type = sql_types::Uuid)]
    pub id: CreditGrantId,
    #[diesel(sql_type = sql_types::Uuid)]
    pub customer_id: CustomerId,
    #[diesel(sql_type = sql_types::Text)]
    pub customer_name: String,
    #[diesel(sql_type = sql_types::BigInt)]
    pub amount: i64,
    #[diesel(sql_type = sql_types::BigInt)]
    pub remaining: i64,
    /// A currency code, or the credit unit's code when `in_credit_units`.
    #[diesel(sql_type = sql_types::Text)]
    pub wallet_currency: String,
    #[diesel(sql_type = sql_types::Bool)]
    pub in_credit_units: bool,
    #[diesel(sql_type = sql_types::Nullable<sql_types::BigInt>)]
    pub cost_minor: Option<i64>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Text>)]
    pub cost_currency: Option<String>,
}

/// Paid grants with value left lapsing in `[from, until)`; a grant given for nothing (a cost of
/// zero) is not prepaid.
pub async fn list_lapsing_grants(
    conn: &mut PgConn,
    tenant_id: TenantId,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
) -> DbResult<Vec<OutlookGrantRow>> {
    diesel::sql_query(
        "SELECT g.id, g.customer_id, c.name AS customer_name, g.amount, g.remaining,
                a.currency AS wallet_currency, (a.credit_unit_id IS NOT NULL) AS in_credit_units,
                g.cost_minor, g.cost_currency
         FROM customer_credit_grant g
         JOIN customer_credit_account a ON a.id = g.account_id AND a.tenant_id = $1
         JOIN customer c ON c.id = g.customer_id AND c.tenant_id = $1
         WHERE g.tenant_id = $1
           AND g.classification = 'PAID'
           AND g.remaining > 0
           AND g.lapses_at >= $2
           AND g.lapses_at < $3
           AND (g.cost_minor IS NULL OR g.cost_minor > 0)",
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .bind::<sql_types::Timestamptz, _>(from)
    .bind::<sql_types::Timestamptz, _>(until)
    .get_results::<OutlookGrantRow>(conn)
    .await
    .attach("Error while listing the lapsing grants of the outlook")
    .into_db_result()
}

#[derive(Debug, Clone, QueryableByName)]
pub struct OutlookCountRow {
    #[diesel(sql_type = sql_types::BigInt)]
    pub count: i64,
}

/// Minimum commitments ending in `[from, to]` that no other minimum of the subscription takes
/// over from their end.
pub async fn count_minimums_ending(
    conn: &mut PgConn,
    tenant_id: TenantId,
    from: NaiveDate,
    to: NaiveDate,
) -> DbResult<i64> {
    diesel::sql_query(
        "WITH live AS (
             SELECT id FROM subscription
             WHERE tenant_id = $1 AND status IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE')
         ),
         minimums AS (
             SELECT a.subscription_id, a.effective_from, a.effective_to
             FROM subscription_adjustment a
             JOIN live ON live.id = a.subscription_id
             WHERE a.kind = 'MINIMUM'
         ),
         taken_over AS (
             SELECT subscription_id, effective_from
             FROM minimums
             WHERE effective_from >= $2 AND effective_from <= $3
             GROUP BY subscription_id, effective_from
         )
         SELECT COUNT(*)::bigint AS count
         FROM minimums m
         LEFT JOIN taken_over n
                ON n.subscription_id = m.subscription_id AND n.effective_from = m.effective_to
         WHERE m.effective_to >= $2 AND m.effective_to <= $3
           AND n.subscription_id IS NULL",
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .bind::<sql_types::Date, _>(from)
    .bind::<sql_types::Date, _>(to)
    .get_result::<OutlookCountRow>(conn)
    .await
    .map(|row| row.count)
    .attach("Error while counting the minimums ending in the outlook")
    .into_db_result()
}

/// The coupons still active on the subscriptions.
pub async fn list_applied_coupons(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> DbResult<Vec<AppliedCouponDetailedRow>> {
    use crate::schema::applied_coupon as ac;
    use crate::schema::coupon as c;
    use crate::schema::subscription as s;

    let query = ac::table
        .inner_join(c::table)
        .inner_join(s::table)
        .filter(s::tenant_id.eq(tenant_id))
        .filter(c::tenant_id.eq(tenant_id))
        .filter(s::status.eq_any(SubscriptionStatusEnum::not_terminal()))
        .filter(ac::is_active.eq(true))
        .select(AppliedCouponDetailedRow::as_select());

    let query = crate::debug_sql(query);

    query
        .get_results(conn)
        .await
        .attach("Error while listing the applied coupons of the outlook")
        .into_db_result()
}
