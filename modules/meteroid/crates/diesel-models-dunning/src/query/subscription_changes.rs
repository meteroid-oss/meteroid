//! Changes scheduled for a later date, written as facts when requested.

use chrono::NaiveDateTime;
use diesel::prelude::*;
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

use crate::enums::SubscriptionChangeKindEnum;
use crate::errors::IntoDbResult;
use crate::subscription_changes::{SubscriptionChangeRow, SubscriptionChangeRowNew};
use crate::{DbResult, PgConn};
use common_domain::ids::{ScheduledEventId, SubscriptionId, TenantId};

/// A change the derived state has not applied yet: no Switch row names it.
const NOT_APPLIED_SQL: &str = "NOT EXISTS (SELECT 1 FROM subscription_event ev \
     WHERE ev.subscription_id = subscription_change.subscription_id AND ev.event_type = 'SWITCH' \
       AND ev.details ->> 'event' = subscription_change.id::text)";

fn not_applied() -> diesel::expression::SqlLiteral<diesel::sql_types::Bool> {
    diesel::dsl::sql::<diesel::sql_types::Bool>(NOT_APPLIED_SQL)
}

/// The day change `c` of subscription `$1` takes effect, on its customer's calendar.
const CHANGE_DAY_SQL: &str = "billing_day((SELECT customer_zone_at(cu.timezone, cu.timezone_history, \
     c.effective_at AT TIME ZONE 'UTC') FROM subscription s \
     JOIN customer cu ON cu.id = s.customer_id WHERE s.id = $1), c.effective_at AT TIME ZONE 'UTC')";

impl SubscriptionChangeRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<SubscriptionChangeRow> {
        use crate::schema::subscription_change::dsl::subscription_change;

        let query = diesel::insert_into(subscription_change).values(self);

        let query = crate::debug_sql(query);

        query
            .returning(SubscriptionChangeRow::as_returning())
            .get_result(conn)
            .await
            .attach("Error while recording a scheduled change")
            .into_db_result()
    }
}

impl SubscriptionChangeRow {
    pub async fn get_by_id(
        conn: &mut PgConn,
        id_param: ScheduledEventId,
        tenant_id_param: &TenantId,
    ) -> DbResult<SubscriptionChangeRow> {
        use crate::schema::subscription_change::dsl::{id, subscription_change, tenant_id};

        subscription_change
            .filter(id.eq(id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .select(SubscriptionChangeRow::as_select())
            .get_result(conn)
            .await
            .attach("Error while fetching a scheduled change")
            .into_db_result()
    }

    pub async fn find_by_id(
        conn: &mut PgConn,
        id_param: ScheduledEventId,
        tenant_id_param: &TenantId,
    ) -> DbResult<Option<SubscriptionChangeRow>> {
        use crate::schema::subscription_change::dsl::{id, subscription_change, tenant_id};

        subscription_change
            .filter(id.eq(id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .select(SubscriptionChangeRow::as_select())
            .get_result(conn)
            .await
            .optional()
            .attach("Error while looking for a scheduled change")
            .into_db_result()
    }

    /// Every change of the subscription not withdrawn, applied or not, earliest first.
    pub async fn list_live(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
    ) -> DbResult<Vec<SubscriptionChangeRow>> {
        use crate::schema::subscription_change::dsl::{
            created_at, effective_at, subscription_change, subscription_id, tenant_id, withdrawn_at,
        };

        let query = subscription_change
            .filter(subscription_id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .filter(withdrawn_at.is_null())
            .order_by((effective_at.asc(), created_at.asc()))
            .select(SubscriptionChangeRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing the changes of a subscription")
            .into_db_result()
    }

    /// The subscription's changes of `kinds` still to take effect, earliest first. Read under the
    /// customer's lock, as every write of them.
    pub async fn list_pending(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
        kinds: &[SubscriptionChangeKindEnum],
    ) -> DbResult<Vec<SubscriptionChangeRow>> {
        use crate::schema::subscription_change::dsl::{
            effective_at, kind, subscription_change, subscription_id, tenant_id, withdrawn_at,
        };

        let query = subscription_change
            .filter(subscription_id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .filter(withdrawn_at.is_null())
            .filter(not_applied())
            .filter(kind.eq_any(kinds.to_vec()))
            .order_by(effective_at.asc())
            .select(SubscriptionChangeRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing the scheduled changes still to apply")
            .into_db_result()
    }

    /// Every change of the subscription still to take effect, as its details show them.
    pub async fn list_pending_user_visible(
        conn: &mut PgConn,
        subscription_id_param: SubscriptionId,
        tenant_id_param: &TenantId,
    ) -> DbResult<Vec<SubscriptionChangeRow>> {
        use crate::schema::subscription_change::dsl::{
            effective_at, subscription_change, subscription_id, tenant_id, withdrawn_at,
        };

        let query = subscription_change
            .filter(subscription_id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .filter(withdrawn_at.is_null())
            .filter(not_applied())
            .order_by(effective_at.asc())
            .select(SubscriptionChangeRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing the scheduled changes of a subscription")
            .into_db_result()
    }

    /// The changes of `kind` that took effect by `at`, earliest first.
    pub async fn list_in_force(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
        kind_param: SubscriptionChangeKindEnum,
        at: NaiveDateTime,
    ) -> DbResult<Vec<SubscriptionChangeRow>> {
        use crate::schema::subscription_change::dsl::{
            effective_at, kind, subscription_change, subscription_id, tenant_id, withdrawn_at,
        };

        let query = subscription_change
            .filter(subscription_id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .filter(withdrawn_at.is_null())
            .filter(effective_at.le(at))
            .filter(kind.eq(kind_param))
            .order_by(effective_at.asc())
            .select(SubscriptionChangeRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing the scheduled changes in force")
            .into_db_result()
    }

    /// The changes of `kinds` taking effect by `at` that the derived state has not applied yet.
    pub async fn list_in_force_unapplied(
        conn: &mut PgConn,
        tenant_id_param: &TenantId,
        subscription_id_param: SubscriptionId,
        kinds: &[SubscriptionChangeKindEnum],
        at: NaiveDateTime,
    ) -> DbResult<Vec<SubscriptionChangeRow>> {
        use crate::schema::subscription_change::dsl::{
            created_at, effective_at, kind, subscription_change, subscription_id, tenant_id,
            withdrawn_at,
        };

        let query = subscription_change
            .filter(subscription_id.eq(subscription_id_param))
            .filter(tenant_id.eq(tenant_id_param))
            .filter(withdrawn_at.is_null())
            .filter(effective_at.le(at))
            .filter(kind.eq_any(kinds))
            .filter(not_applied())
            .order_by((effective_at.asc(), created_at.asc()))
            .select(SubscriptionChangeRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing the scheduled changes in force")
            .into_db_result()
    }

    /// Moves a change still to take effect to `effective_at_param`, with the rows it now writes;
    /// returns whether it had not taken effect, nor was withdrawn.
    pub async fn defer(
        conn: &mut PgConn,
        id_param: &ScheduledEventId,
        effective_at_param: NaiveDateTime,
        written_facts_param: serde_json::Value,
    ) -> DbResult<bool> {
        use crate::schema::subscription_change::dsl::{
            effective_at, id, subscription_change, updated_at, withdrawn_at, written_facts,
        };

        let query = diesel::update(subscription_change)
            .filter(id.eq(id_param))
            .filter(withdrawn_at.is_null())
            .filter(not_applied())
            .set((
                effective_at.eq(effective_at_param),
                written_facts.eq(Some(written_facts_param)),
                updated_at.eq(common_clock::now().naive_utc()),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while deferring a scheduled change")
            .into_db_result()
            .map(|updated| updated > 0)
    }

    /// Rewrites what a change still to take effect records, its rows kept; returns whether it had
    /// not taken effect, nor was withdrawn.
    pub async fn set_change(
        conn: &mut PgConn,
        id_param: &ScheduledEventId,
        change_param: serde_json::Value,
    ) -> DbResult<bool> {
        use crate::schema::subscription_change::dsl::{
            change, id, subscription_change, updated_at, withdrawn_at,
        };

        let query = diesel::update(subscription_change)
            .filter(id.eq(id_param))
            .filter(withdrawn_at.is_null())
            .filter(not_applied())
            .set((
                change.eq(change_param),
                updated_at.eq(common_clock::now().naive_utc()),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while rewriting a scheduled change")
            .into_db_result()
            .map(|updated| updated > 0)
    }

    /// Withdraws a change before it took effect; returns whether it had not, nor was withdrawn.
    pub async fn withdraw(
        conn: &mut PgConn,
        id_param: &ScheduledEventId,
        reason: &str,
    ) -> DbResult<bool> {
        use crate::schema::subscription_change::dsl::{
            id, subscription_change, updated_at, withdrawn_at, withdrawn_reason,
        };

        let now = common_clock::now().naive_utc();
        let query = diesel::update(subscription_change)
            .filter(id.eq(id_param))
            .filter(withdrawn_at.is_null())
            .filter(not_applied())
            .set((
                withdrawn_at.eq(Some(now)),
                withdrawn_reason.eq(Some(reason.to_string())),
                updated_at.eq(now),
            ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while withdrawing a scheduled change")
            .map(|updated| updated > 0)
            .into_db_result()
    }
}

impl SubscriptionChangeRow {
    /// Marks the change of `kind` dated `on`, its facts written, as left for the billing
    /// controller to settle, when `on` falls inside the subscription's stored period.
    pub async fn mark_settlement_due_inside_period(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        on: chrono::NaiveDate,
        kind: SubscriptionChangeKindEnum,
    ) -> DbResult<()> {
        diesel::sql_query(
            "INSERT INTO subscription_settlement_due (subscription_id, effective_on, tenant_id, kind)
             SELECT s.id, $2, s.tenant_id, $3 FROM subscription s
             WHERE s.id = $1 AND s.current_period_start < $2
               AND (s.current_period_end IS NULL OR s.current_period_end > $2)
             ON CONFLICT (subscription_id, effective_on) DO NOTHING",
        )
        .bind::<diesel::sql_types::Uuid, _>(subscription_id)
        .bind::<diesel::sql_types::Date, _>(on)
        .bind::<crate::schema::sql_types::SubscriptionChangeKindEnum, _>(kind)
        .execute(conn)
        .await
        .attach("Error while marking a change's settlement due")
        .into_db_result()
        .map(|_| ())
    }

    /// Marks the timeline change of `kind` dated `on`, its facts written ahead, as left for the
    /// billing controller to settle on its day, whichever period it falls in.
    pub async fn mark_settlement_due_on(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        on: chrono::NaiveDate,
        kind: SubscriptionChangeKindEnum,
    ) -> DbResult<()> {
        diesel::sql_query(
            "INSERT INTO subscription_settlement_due (subscription_id, effective_on, tenant_id, kind)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (subscription_id, effective_on) DO NOTHING",
        )
        .bind::<diesel::sql_types::Uuid, _>(subscription_id)
        .bind::<diesel::sql_types::Date, _>(on)
        .bind::<diesel::sql_types::Uuid, _>(tenant_id)
        .bind::<crate::schema::sql_types::SubscriptionChangeKindEnum, _>(kind)
        .execute(conn)
        .await
        .attach("Error while marking a timeline change's settlement due")
        .into_db_result()
        .map(|_| ())
    }

    /// Drops the settlement left to the controller for a scheduled amendment dated `on`, which no
    /// longer takes effect that day; an immediate amendment's of that day stays, and a live phase
    /// of that day, sharing the day's one marker, takes it over.
    pub async fn drop_amendment_settlement_due(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        on: chrono::NaiveDate,
    ) -> DbResult<()> {
        diesel::sql_query(format!(
            "UPDATE subscription_settlement_due d SET kind = 'PHASE'
             WHERE d.subscription_id = $1 AND d.effective_on = $2 AND d.kind = 'AMENDMENT'
               AND NOT EXISTS (SELECT 1 FROM subscription_event ev
                               WHERE ev.subscription_id = $1 AND ev.event_type = 'SWITCH'
                                 AND ev.applies_to = $2 AND ev.details ->> 'mode' = 'immediate')
               AND EXISTS (SELECT 1 FROM subscription_change c
                           WHERE c.subscription_id = $1 AND c.kind = 'PHASE'
                             AND c.withdrawn_at IS NULL AND {CHANGE_DAY_SQL} = $2)"
        ))
        .bind::<diesel::sql_types::Uuid, _>(subscription_id)
        .bind::<diesel::sql_types::Date, _>(on)
        .execute(conn)
        .await
        .attach("Error while handing an amendment's settlement due to its day's phase")
        .into_db_result()?;
        diesel::sql_query(
            "DELETE FROM subscription_settlement_due d
             WHERE d.subscription_id = $1 AND d.effective_on = $2 AND d.kind = 'AMENDMENT'
               AND NOT EXISTS (SELECT 1 FROM subscription_event ev
                               WHERE ev.subscription_id = $1 AND ev.event_type = 'SWITCH'
                                 AND ev.applies_to = $2 AND ev.details ->> 'mode' = 'immediate')",
        )
        .bind::<diesel::sql_types::Uuid, _>(subscription_id)
        .bind::<diesel::sql_types::Date, _>(on)
        .execute(conn)
        .await
        .attach("Error while dropping an amendment's settlement due")
        .into_db_result()
        .map(|_| ())
    }

    /// Drops the settlement left to the controller for a timeline change inside a period on `on`,
    /// once no other timeline change of that day is live; an amendment of that day, sharing the
    /// day's one marker, takes it over.
    pub async fn drop_phase_settlement_due(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        on: chrono::NaiveDate,
    ) -> DbResult<()> {
        diesel::sql_query(format!(
            "UPDATE subscription_settlement_due d SET kind = 'AMENDMENT'
             WHERE d.subscription_id = $1 AND d.effective_on = $2 AND d.kind = 'PHASE'
               AND NOT EXISTS (SELECT 1 FROM subscription_change c
                               WHERE c.subscription_id = $1 AND c.kind = 'PHASE'
                                 AND c.withdrawn_at IS NULL AND {CHANGE_DAY_SQL} = $2)
               AND (EXISTS (SELECT 1 FROM subscription_change c
                            WHERE c.subscription_id = $1 AND c.kind = 'AMENDMENT'
                              AND c.withdrawn_at IS NULL AND {CHANGE_DAY_SQL} = $2)
                    OR EXISTS (SELECT 1 FROM subscription_event ev
                               WHERE ev.subscription_id = $1 AND ev.event_type = 'SWITCH'
                                 AND ev.applies_to = $2 AND ev.details ->> 'mode' = 'immediate'))"
        ))
        .bind::<diesel::sql_types::Uuid, _>(subscription_id)
        .bind::<diesel::sql_types::Date, _>(on)
        .execute(conn)
        .await
        .attach("Error while handing a phase's settlement due to its day's amendment")
        .into_db_result()?;
        diesel::sql_query(format!(
            "DELETE FROM subscription_settlement_due
             WHERE subscription_id = $1 AND effective_on = $2 AND kind = 'PHASE'
               AND NOT EXISTS (SELECT 1 FROM subscription_change c
                               WHERE c.subscription_id = $1 AND c.kind = 'PHASE'
                                 AND c.withdrawn_at IS NULL AND {CHANGE_DAY_SQL} = $2)"
        ))
        .bind::<diesel::sql_types::Uuid, _>(subscription_id)
        .bind::<diesel::sql_types::Date, _>(on)
        .execute(conn)
        .await
        .attach("Error while dropping a phase's settlement due")
        .into_db_result()
        .map(|_| ())
    }

    /// The days of the subscription's changes left for the controller to settle.
    pub async fn settlements_due(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
    ) -> DbResult<Vec<chrono::NaiveDate>> {
        use crate::schema::subscription_settlement_due::dsl as d;
        d::subscription_settlement_due
            .filter(d::subscription_id.eq(subscription_id))
            .select(d::effective_on)
            .load(conn)
            .await
            .attach("Error while listing the settlements due")
            .into_db_result()
    }

    /// The kind of the change dated `on` left for the controller to settle, taken: None when no
    /// change was left so.
    pub async fn take_settlement_due(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        on: chrono::NaiveDate,
    ) -> DbResult<Option<SubscriptionChangeKindEnum>> {
        use crate::schema::subscription_settlement_due::dsl as d;
        diesel::delete(
            d::subscription_settlement_due
                .filter(d::subscription_id.eq(subscription_id))
                .filter(d::effective_on.eq(on)),
        )
        .returning(d::kind)
        .get_result(conn)
        .await
        .optional()
        .attach("Error while taking a change's settlement due")
        .into_db_result()
    }
}

/// A customer's stored instants, read and moved when its zones change (ADR-0029).
impl SubscriptionChangeRow {
    /// The customer's changes not withdrawn, taking effect at or after `from`.
    pub async fn pending_of_customer_from(
        conn: &mut PgConn,
        customer_id: common_domain::ids::CustomerId,
        from: chrono::NaiveDateTime,
    ) -> DbResult<Vec<Self>> {
        use crate::schema::subscription::dsl as s;
        use crate::schema::subscription_change::dsl as c;

        c::subscription_change
            .filter(
                c::subscription_id.eq_any(
                    s::subscription
                        .filter(s::customer_id.eq(customer_id))
                        .select(s::id),
                ),
            )
            .filter(c::withdrawn_at.is_null())
            .filter(c::effective_at.ge(from))
            .select(Self::as_select())
            .load(conn)
            .await
            .attach("Error while reading a customer's pending changes")
            .into_db_result()
    }

    pub async fn move_to(
        conn: &mut PgConn,
        id: &common_domain::ids::ScheduledEventId,
        at: chrono::NaiveDateTime,
    ) -> DbResult<()> {
        use crate::schema::subscription_change::dsl as c;

        diesel::update(c::subscription_change.filter(c::id.eq(id)))
            .set(c::effective_at.eq(at))
            .execute(conn)
            .await
            .attach("Error while moving a pending change")
            .into_db_result()
            .map(drop)
    }
}
