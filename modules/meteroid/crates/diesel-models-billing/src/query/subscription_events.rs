use crate::errors::IntoDbResult;

use crate::enums::SubscriptionEventType;
use crate::lock::CustomerLock;
use crate::subscription_events::{SettlingEnding, SettlingSwitchDue, SubscriptionEventRow};
use crate::{DbResult, PgConn};
use chrono::NaiveDate;

use common_domain::ids::{BaseId, SubscriptionId};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl, SelectableHelper};
use error_stack::ResultExt;

#[derive(diesel::QueryableByName)]
struct FirstSwitch {
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    version: Option<String>,
    #[diesel(sql_type = diesel::sql_types::Date)]
    applies_to: NaiveDate,
}

#[derive(diesel::QueryableByName)]
struct PlanSwitch {
    #[diesel(sql_type = diesel::sql_types::Date)]
    applies_to: NaiveDate,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    old_version: Option<String>,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    new_version: Option<String>,
}

#[derive(diesel::QueryableByName)]
struct CadenceOrigin {
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Date>)]
    origin: Option<NaiveDate>,
}

impl SubscriptionEventRow {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<SubscriptionEventRow> {
        use crate::schema::subscription_event::dsl::subscription_event;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(subscription_event)
            .values(self)
            .returning(SubscriptionEventRow::as_returning());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting slot transaction")
            .into_db_result()
    }

    pub async fn insert_batch(
        conn: &mut PgConn,
        events: Vec<&SubscriptionEventRow>,
    ) -> DbResult<Vec<SubscriptionEventRow>> {
        use crate::schema::subscription_event::dsl::subscription_event;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(subscription_event)
            .values(events)
            .returning(SubscriptionEventRow::as_returning());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while inserting slot transaction")
            .into_db_result()
    }

    pub async fn fetch_by_subscription_id_and_date(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        date: NaiveDate,
    ) -> DbResult<Vec<SubscriptionEventRow>> {
        use crate::schema::subscription_event::dsl::{
            applies_to, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        let query = subscription_event
            .filter(subscription_id.eq(subscription_uid))
            .filter(applies_to.eq(date))
            .select(SubscriptionEventRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching subscription events")
            .into_db_result()
    }

    /// Whether a switch to `to` on `on` is recorded: a plan transition is emitted once.
    pub async fn switch_recorded(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        to: common_domain::ids::PlanVersionId,
        on: NaiveDate,
    ) -> DbResult<bool> {
        use crate::schema::subscription_event::dsl::{
            applies_to, event_type, subscription_event, subscription_id,
        };
        use diesel::dsl::exists;
        use diesel_models_core::run::RunQueryDsl;

        diesel::select(exists(
            subscription_event
                .filter(subscription_id.eq(subscription_uid))
                .filter(event_type.eq(SubscriptionEventType::Switch))
                .filter(applies_to.eq(on))
                .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(&format!(
                    "details ->> 'new_plan_version_id' = '{to}'"
                ))),
        ))
        .get_result(conn)
        .await
        .attach("Error while looking for a recorded switch")
        .into_db_result()
    }

    /// Whether the change written as facts by `event` has its Switch row: the state applied it.
    pub async fn change_applied(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        event: common_domain::ids::ScheduledEventId,
    ) -> DbResult<bool> {
        Self::switch_of(conn, subscription_uid, event.as_uuid()).await
    }

    /// Whether the seat change `transaction`, waiting for a renewal, has its Switch row: its
    /// taking effect was recorded.
    pub async fn seat_change_applied(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        transaction: common_domain::ids::SlotTransactionId,
    ) -> DbResult<bool> {
        Self::switch_of(conn, subscription_uid, transaction.as_uuid()).await
    }

    async fn switch_of(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        event: uuid::Uuid,
    ) -> DbResult<bool> {
        use crate::schema::subscription_event::dsl::{
            event_type, subscription_event, subscription_id,
        };
        use diesel::dsl::exists;
        use diesel_models_core::run::RunQueryDsl;

        diesel::select(exists(
            subscription_event
                .filter(subscription_id.eq(subscription_uid))
                .filter(event_type.eq(SubscriptionEventType::Switch))
                .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(&format!(
                    "details ->> 'event' = '{event}'"
                ))),
        ))
        .get_result(conn)
        .await
        .attach("Error while looking for a change's switch")
        .into_db_result()
    }

    /// The days the subscription switched plan, on or before `up_to`, latest first. Amendments,
    /// recorded as switches to the same plan, are left out.
    pub async fn list_plan_switch_dates(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        up_to: NaiveDate,
    ) -> DbResult<Vec<NaiveDate>> {
        use crate::schema::subscription_event::dsl::{
            applies_to, event_type, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        subscription_event
            .filter(subscription_id.eq(subscription_uid))
            .filter(event_type.eq(SubscriptionEventType::Switch))
            .filter(applies_to.le(up_to))
            .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                "details ->> 'old_plan_version_id' IS DISTINCT FROM details ->> 'new_plan_version_id'",
            ))
            .order_by(applies_to.desc())
            .select(applies_to)
            .distinct()
            .load::<NaiveDate>(conn)
            .await
            .attach("Error while listing plan switches")
            .into_db_result()
    }

    /// The subscription's first switch to another plan: the plan version it left, and its date.
    pub async fn first_plan_switch(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
    ) -> DbResult<Option<(common_domain::ids::PlanVersionId, NaiveDate)>> {
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "SELECT details ->> 'old_plan_version_id' AS version, applies_to \
             FROM subscription_event \
             WHERE subscription_id = $1 AND event_type = 'SWITCH' \
               AND details ->> 'old_plan_version_id' IS DISTINCT FROM details ->> 'new_plan_version_id' \
             ORDER BY applies_to, created_at LIMIT 1",
        )
        .bind::<diesel::sql_types::Uuid, _>(subscription_uid)
        .get_result::<FirstSwitch>(conn)
        .await
        .optional()
        .map(|row| {
            row.and_then(|row| Some((row.version?.parse().ok()?, row.applies_to)))
        })
        .attach("Error while reading a subscription's first plan switch")
        .into_db_result()
    }

    /// The subscription's switches to another plan, earliest first: day, version left, version
    /// taken. Amendments, recorded as switches to the same plan, are left out.
    pub async fn plan_switches(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
    ) -> DbResult<
        Vec<(
            NaiveDate,
            common_domain::ids::PlanVersionId,
            common_domain::ids::PlanVersionId,
        )>,
    > {
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "SELECT applies_to, details ->> 'old_plan_version_id' AS old_version, \
                    details ->> 'new_plan_version_id' AS new_version \
             FROM subscription_event \
             WHERE subscription_id = $1 AND event_type = 'SWITCH' \
               AND details ->> 'old_plan_version_id' IS DISTINCT FROM details ->> 'new_plan_version_id' \
             ORDER BY applies_to, created_at",
        )
        .bind::<diesel::sql_types::Uuid, _>(subscription_uid)
        .get_results::<PlanSwitch>(conn)
        .await
        .map(|rows| {
            rows.into_iter()
                .filter_map(|row| {
                    Some((
                        row.applies_to,
                        row.old_version?.parse().ok()?,
                        row.new_version?.parse().ok()?,
                    ))
                })
                .collect()
        })
        .attach("Error while listing a subscription's plan switches")
        .into_db_result()
    }

    /// The plan version the subscription started on, when a plan switch since left it.
    pub async fn starting_plan_version(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
    ) -> DbResult<Option<common_domain::ids::PlanVersionId>> {
        Ok(Self::first_plan_switch(conn, subscription_uid)
            .await?
            .map(|(version, _)| version))
    }

    /// Where the grid of the cadence the plan switch on `on` opened starts, once recorded.
    pub async fn cadence_origin(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        on: NaiveDate,
    ) -> DbResult<Option<NaiveDate>> {
        use diesel::sql_types::{Date, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "SELECT max((details ->> 'cadence_origin')::date) AS origin \
             FROM subscription_event \
             WHERE subscription_id = $1 AND applies_to = $2 AND event_type = 'SWITCH' \
               AND details ->> 'old_plan_version_id' IS DISTINCT FROM details ->> 'new_plan_version_id'",
        )
        .bind::<Uuid, _>(subscription_uid)
        .bind::<Date, _>(on)
        .get_result::<CadenceOrigin>(conn)
        .await
        .map(|row| row.origin)
        .attach("Error while reading the origin of a cadence")
        .into_db_result()
    }

    /// The start of the period a plan switch on `on` cut short when it restarted the billing
    /// cycle; None when it kept the cycle.
    pub async fn cut_period_start(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        on: NaiveDate,
    ) -> DbResult<Option<NaiveDate>> {
        use diesel::sql_types::{Date, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "SELECT max((details -> 'cycle_reset' ->> 'cut_period_start')::date) AS origin \
             FROM subscription_event \
             WHERE subscription_id = $1 AND applies_to = $2 AND event_type = 'SWITCH'",
        )
        .bind::<Uuid, _>(subscription_uid)
        .bind::<Date, _>(on)
        .get_result::<CadenceOrigin>(conn)
        .await
        .map(|row| row.origin)
        .attach("Error while reading the period a billing cycle reset cut short")
        .into_db_result()
    }

    /// Records, unless already recorded, where the grid of the cadence the plan switch on `on`
    /// opened starts. The subscription must be the locked customer's.
    pub async fn record_cadence_origin(
        conn: &mut PgConn,
        lock: &CustomerLock,
        subscription_uid: SubscriptionId,
        on: NaiveDate,
        origin: NaiveDate,
    ) -> DbResult<usize> {
        use diesel::sql_types::{Date, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        lock.on(conn);
        let recorded = diesel::sql_query(
            "UPDATE subscription_event e \
             SET details = COALESCE(e.details, '{}'::jsonb) || jsonb_build_object('cadence_origin', $3::date) \
             WHERE e.subscription_id = $1 AND e.applies_to = $2 AND e.event_type = 'SWITCH' \
               AND e.details ->> 'old_plan_version_id' IS DISTINCT FROM e.details ->> 'new_plan_version_id' \
               AND e.details ->> 'cadence_origin' IS NULL \
               AND EXISTS (SELECT 1 FROM subscription s \
                           WHERE s.id = $1 AND s.tenant_id = $4 AND s.customer_id = $5)",
        )
        .bind::<Uuid, _>(subscription_uid)
        .bind::<Date, _>(on)
        .bind::<Date, _>(origin)
        .bind::<Uuid, _>(lock.tenant_id())
        .bind::<Uuid, _>(lock.customer_id())
        .execute(conn)
        .await
        .attach("Error while recording the origin of a cadence")
        .into_db_result()?;
        if recorded > 0 {
            crate::query::subscription_facts::record_window_origin(
                conn,
                subscription_uid,
                on,
                origin,
            )
            .await?;
        }
        Ok(recorded)
    }

    /// The subscription's cancellation events not booked yet removed, when its cancellation is
    /// withdrawn: their churn would otherwise be booked on the ending's day. Returns how many.
    pub async fn delete_unbooked_cancellations(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
    ) -> DbResult<usize> {
        use crate::schema::subscription_event::dsl::{
            bi_mrr_movement_log_id, event_type, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::delete(subscription_event)
            .filter(subscription_id.eq(subscription_uid))
            .filter(event_type.eq(SubscriptionEventType::Cancelled))
            .filter(bi_mrr_movement_log_id.is_null());

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while removing a withdrawn cancellation's events")
            .into_db_result()
    }

    pub async fn fetch_by_subscription_id_and_event_type(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        param_event_type: SubscriptionEventType,
        date: NaiveDate,
    ) -> DbResult<Option<SubscriptionEventRow>> {
        use crate::schema::subscription_event::dsl::{
            applies_to, event_type, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        let query = subscription_event
            .filter(subscription_id.eq(subscription_uid))
            .filter(event_type.eq(param_event_type))
            .filter(applies_to.eq(date))
            .select(SubscriptionEventRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .optional()
            .attach("Error while fetching subscription event by type")
            .into_db_result()
    }

    /// Whether an immediate plan change applied on `on`. Seat and amendment switches change no
    /// plan and are left out.
    pub async fn plan_switched_on(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        on: NaiveDate,
    ) -> DbResult<bool> {
        use crate::schema::subscription_event::dsl::{
            applies_to, event_type, subscription_event, subscription_id,
        };
        use diesel::dsl::exists;
        use diesel_models_core::run::RunQueryDsl;

        diesel::select(exists(
            subscription_event
                .filter(subscription_id.eq(subscription_uid))
                .filter(event_type.eq(SubscriptionEventType::Switch))
                .filter(applies_to.eq(on))
                .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                    "details ? 'new_plan_version_id' AND details ->> 'mode' = 'immediate'",
                )),
        ))
        .get_result(conn)
        .await
        .attach("Error while looking for a plan switch")
        .into_db_result()
    }

    /// Days in `[from, to)` an immediate plan change of the subscription settled the old plan on.
    pub async fn list_settling_switches(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        from: NaiveDate,
        to: NaiveDate,
    ) -> DbResult<Vec<NaiveDate>> {
        use crate::schema::subscription_event::dsl::{
            applies_to, event_type, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        subscription_event
            .filter(subscription_id.eq(subscription_uid))
            .filter(event_type.eq(SubscriptionEventType::Switch))
            .filter(applies_to.ge(from))
            .filter(applies_to.lt(to))
            .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                "details ->> 'outgoing' = 'settled'",
            ))
            .select(applies_to)
            .distinct()
            .order_by(applies_to.asc())
            .load(conn)
            .await
            .attach("Error while listing the plan switches that settle the old plan")
            .into_db_result()
    }

    /// When the settling plan switches of the subscription at `at` were requested, the earliest:
    /// a change written ahead when it was scheduled, an immediate one when it ran.
    pub async fn settling_switch_requested_at(
        conn: &mut PgConn,
        tenant_id: common_domain::ids::TenantId,
        subscription_uid: SubscriptionId,
        at: NaiveDate,
    ) -> DbResult<Option<chrono::NaiveDateTime>> {
        use diesel_models_core::run::RunQueryDsl;

        #[derive(diesel::QueryableByName)]
        struct Requested {
            #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Timestamp>)]
            requested_at: Option<chrono::NaiveDateTime>,
        }
        diesel::sql_query(
            "SELECT MIN(COALESCE(c.created_at, ev.created_at)) AS requested_at
             FROM subscription_event ev
             JOIN subscription s ON s.id = ev.subscription_id AND s.tenant_id = $1
             LEFT JOIN subscription_change c
               ON c.subscription_id = ev.subscription_id AND c.id::text = ev.details ->> 'event'
             WHERE ev.subscription_id = $2 AND ev.event_type = 'SWITCH' AND ev.applies_to = $3
               AND ev.details ->> 'outgoing' = 'settled'",
        )
        .bind::<diesel::sql_types::Uuid, _>(tenant_id)
        .bind::<diesel::sql_types::Uuid, _>(subscription_uid)
        .bind::<diesel::sql_types::Date, _>(at)
        .get_result::<Requested>(conn)
        .await
        .map(|row| row.requested_at)
        .attach("Error while reading when the plan switches of a day were requested")
        .into_db_result()
    }

    /// The settling plan switches of the subscription at `at`, oldest first: when each ran and
    /// the seats it read (`details -> 'seats'`, absent on switches of earlier releases).
    pub async fn list_settling_switch_records(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        at: NaiveDate,
    ) -> DbResult<Vec<(chrono::NaiveDateTime, Option<serde_json::Value>)>> {
        use crate::schema::subscription_event::dsl::{
            applies_to, created_at, event_type, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        subscription_event
            .filter(subscription_id.eq(subscription_uid))
            .filter(event_type.eq(SubscriptionEventType::Switch))
            .filter(applies_to.eq(at))
            .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                "details ->> 'outgoing' = 'settled'",
            ))
            .select((
                created_at,
                diesel::dsl::sql::<diesel::sql_types::Nullable<diesel::sql_types::Jsonb>>(
                    "details -> 'seats'",
                ),
            ))
            .order_by(created_at.asc())
            .load(conn)
            .await
            .attach("Error while reading the plan switches of a day")
            .into_db_result()
    }

    /// Days before `to` an immediate cancellation of the subscription settled its lines on: one
    /// backdated before `from` ends every day of a draft issued after it.
    pub async fn list_settling_cancellations(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        to: NaiveDate,
    ) -> DbResult<Vec<NaiveDate>> {
        use crate::schema::subscription_event::dsl::{
            applies_to, event_type, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        subscription_event
            .filter(subscription_id.eq(subscription_uid))
            .filter(event_type.eq(SubscriptionEventType::Cancelled))
            .filter(applies_to.lt(to))
            .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                "details ->> 'outgoing' = 'settled'",
            ))
            .select(applies_to)
            .distinct()
            .order_by(applies_to.asc())
            .load(conn)
            .await
            .attach("Error while listing the cancellations that settle a subscription's lines")
            .into_db_result()
    }

    /// Whether every settling switch of the subscription on `at` is an immediate amendment's.
    pub async fn settling_switches_are_amendments(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        at: NaiveDate,
    ) -> DbResult<bool> {
        use crate::schema::subscription_event::dsl::{
            applies_to, event_type, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        let kinds: Vec<Option<String>> = subscription_event
            .filter(subscription_id.eq(subscription_uid))
            .filter(event_type.eq(SubscriptionEventType::Switch))
            .filter(applies_to.eq(at))
            .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                "details ->> 'outgoing' = 'settled'",
            ))
            .select(diesel::dsl::sql::<
                diesel::sql_types::Nullable<diesel::sql_types::Text>,
            >("details ->> 'kind'"))
            .load(conn)
            .await
            .attach("Error while reading the settling switches of a day")
            .into_db_result()?;
        Ok(!kinds.is_empty()
            && kinds
                .iter()
                .all(|kind| kind.as_deref() == Some("amendment")))
    }

    /// What the settling cancellation of the subscription on `at` recorded (`details`).
    pub async fn settling_cancellation(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        at: NaiveDate,
    ) -> DbResult<Option<serde_json::Value>> {
        use crate::schema::subscription_event::dsl::{
            applies_to, created_at, details, event_type, subscription_event, subscription_id,
        };
        use diesel_models_core::run::RunQueryDsl;

        subscription_event
            .filter(subscription_id.eq(subscription_uid))
            .filter(event_type.eq(SubscriptionEventType::Cancelled))
            .filter(applies_to.eq(at))
            .filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                "details ->> 'outgoing' = 'settled'",
            ))
            .order_by(created_at.desc())
            .select(details)
            .first::<Option<serde_json::Value>>(conn)
            .await
            .optional()
            .map(Option::flatten)
            .attach("Error while reading a settling cancellation")
            .into_db_result()
    }

    /// Drops the `Cancelled` events of a live subscription that no ending applied yet: neither
    /// booked as churn nor settling its lines. A cancellation still to apply has one; a revoked or
    /// replaced one leaves none (R-141).
    pub async fn withdraw_pending_cancellation(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
    ) -> DbResult<usize> {
        use diesel::sql_types::Uuid;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "DELETE FROM subscription_event ev \
             WHERE ev.subscription_id = $1 AND ev.event_type = 'CANCELLED' \
               AND ev.bi_mrr_movement_log_id IS NULL \
               AND (ev.details IS NULL OR NOT ev.details ? 'outgoing') \
               AND EXISTS (SELECT 1 FROM subscription s WHERE s.id = $1 \
                 AND s.status IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE', 'TRIAL_EXPIRED'))",
        )
        .bind::<Uuid, _>(subscription_uid)
        .execute(conn)
        .await
        .attach("Error while withdrawing the event of a pending cancellation")
        .into_db_result()
    }

    /// Marks the latest cancellation of the subscription on `at` as settling its lines, with what a
    /// later settlement needs (`record`). None was scheduled: 0.
    pub async fn record_settling_cancellation(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
        at: NaiveDate,
        record: serde_json::Value,
    ) -> DbResult<usize> {
        use diesel::sql_types::{Date, Jsonb, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "UPDATE subscription_event \
             SET details = COALESCE(details, '{}'::jsonb) || $3 \
             WHERE id = (SELECT id FROM subscription_event \
                         WHERE subscription_id = $1 AND applies_to = $2 AND event_type = 'CANCELLED' \
                         ORDER BY created_at DESC, id DESC LIMIT 1)",
        )
        .bind::<Uuid, _>(subscription_uid)
        .bind::<Date, _>(at)
        .bind::<Jsonb, _>(record)
        .execute(conn)
        .await
        .attach("Error while recording a settling cancellation")
        .into_db_result()
    }

    /// Records the notes a plan change or cancellation issued on its event: what marks the lines it
    /// settled.
    pub async fn record_ending_notes(
        conn: &mut PgConn,
        kind: SettlingEnding,
        subscription_uid: SubscriptionId,
        at: NaiveDate,
        note_ids: &[uuid::Uuid],
    ) -> DbResult<usize> {
        use diesel::sql_types::{Date, Jsonb, Text, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        let ids =
            serde_json::to_value(note_ids.iter().map(ToString::to_string).collect::<Vec<_>>())
                .unwrap_or_default();
        diesel::sql_query(
            "UPDATE subscription_event \
             SET details = jsonb_set(details, '{notes}', COALESCE(details -> 'notes', '[]'::jsonb) || $3) \
             WHERE subscription_id = $1 AND applies_to = $2 AND event_type::text = $4 \
               AND details ->> 'outgoing' = 'settled'",
        )
        .bind::<Uuid, _>(subscription_uid)
        .bind::<Date, _>(at)
        .bind::<Jsonb, _>(ids)
        .bind::<Text, _>(kind.event_type())
        .execute(conn)
        .await
        .attach("Error while recording the notes of a plan change or cancellation")
        .into_db_result()
    }

    /// Every note the subscription's plan changes and cancellations issued.
    pub async fn list_ending_note_ids(
        conn: &mut PgConn,
        subscription_uid: SubscriptionId,
    ) -> DbResult<Vec<uuid::Uuid>> {
        use diesel::sql_types::{Text, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        #[derive(diesel::QueryableByName)]
        struct Note {
            #[diesel(sql_type = Text)]
            id: String,
        }
        let notes: Vec<Note> = diesel::sql_query(
            "SELECT jsonb_array_elements_text(details -> 'notes') AS id FROM subscription_event \
             WHERE subscription_id = $1 AND event_type IN ('SWITCH', 'CANCELLED') \
               AND details ? 'notes'",
        )
        .bind::<Uuid, _>(subscription_uid)
        .load(conn)
        .await
        .attach("Error while listing the notes of plan changes and cancellations")
        .into_db_result()?;
        Ok(notes
            .into_iter()
            .filter_map(|note| note.id.parse().ok())
            .collect())
    }

    /// The plan change or cancellation at `at` has nothing left to settle: no invoice it ended
    /// lines of is unissued.
    pub async fn mark_settling_ending_complete(
        conn: &mut PgConn,
        kind: SettlingEnding,
        subscription_uid: SubscriptionId,
        at: NaiveDate,
    ) -> DbResult<usize> {
        use diesel::sql_types::{Date, Text, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "UPDATE subscription_event SET details = details || '{\"outgoing_complete\": true}' \
             WHERE subscription_id = $1 AND applies_to = $2 AND event_type::text = $3 \
               AND details ->> 'outgoing' = 'settled'",
        )
        .bind::<Uuid, _>(subscription_uid)
        .bind::<Date, _>(at)
        .bind::<Text, _>(kind.event_type())
        .execute(conn)
        .await
        .attach("Error while completing a plan change or cancellation")
        .into_db_result()
    }

    /// The next `limit` plan switches (or cancellations) that settle the lines they ended and may
    /// still have invoices to settle, keyset ordered on (day, subscription) after `after`, each
    /// flagged `due` for a check at `now`: backoff elapsed, or an issued invoice of the
    /// subscription, or a consolidated invoice holding one of its drafts, changed since the last
    /// check (issued by any release).
    pub async fn list_incomplete_settling_endings(
        conn: &mut PgConn,
        kind: SettlingEnding,
        after: Option<(NaiveDate, SubscriptionId)>,
        limit: i64,
        now: chrono::NaiveDateTime,
        customer: Option<common_domain::ids::CustomerId>,
    ) -> DbResult<Vec<SettlingSwitchDue>> {
        use diesel::sql_types::{BigInt, Bool, Date, Timestamp, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        #[derive(diesel::QueryableByName)]
        struct Pending {
            #[diesel(sql_type = Uuid)]
            tenant_id: common_domain::ids::TenantId,
            #[diesel(sql_type = Uuid)]
            customer_id: common_domain::ids::CustomerId,
            #[diesel(sql_type = Uuid)]
            subscription_id: SubscriptionId,
            #[diesel(sql_type = Date)]
            applies_to: NaiveDate,
            #[diesel(sql_type = Bool)]
            invoices_changed: bool,
            #[diesel(sql_type = Bool)]
            due: bool,
        }

        let (after_day, after_subscription) = after
            .map(|(day, subscription)| (day, subscription.as_uuid()))
            .unwrap_or((
                NaiveDate::from_ymd_opt(1, 1, 1).unwrap_or_default(),
                uuid::Uuid::nil(),
            ));
        let rows: Vec<Pending> = diesel::sql_query(kind.incomplete_page())
            .bind::<Date, _>(after_day)
            .bind::<Uuid, _>(after_subscription)
            .bind::<BigInt, _>(limit)
            .bind::<Timestamp, _>(now)
            .bind::<diesel::sql_types::Nullable<Uuid>, _>(customer.map(|id| id.as_uuid()))
            .load(conn)
            .await
            .attach("Error while listing plan switches or cancellations to settle")
            .into_db_result()?;
        Ok(rows
            .into_iter()
            .map(|row| SettlingSwitchDue {
                tenant_id: row.tenant_id,
                customer_id: row.customer_id,
                subscription_id: row.subscription_id,
                applies_to: row.applies_to,
                invoices_changed: row.invoices_changed,
                due: row.due,
            })
            .collect())
    }

    /// Records a check that left the plan change or cancellation at `at` incomplete: the next one
    /// is due after twice the last wait (10 minutes to a day), or after 10 minutes again when
    /// `reset`.
    pub async fn record_settling_ending_check(
        conn: &mut PgConn,
        kind: SettlingEnding,
        subscription_uid: SubscriptionId,
        at: NaiveDate,
        now: chrono::NaiveDateTime,
        reset: bool,
    ) -> DbResult<usize> {
        use diesel::sql_types::{Bool, Date, Text, Timestamp, Uuid};
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "UPDATE subscription_event \
             SET outgoing_checked_at = $3, \
                 outgoing_next_check_at = $3 + LEAST(interval '1 day', GREATEST(interval '10 minutes', \
                   CASE WHEN $4 THEN interval '0' \
                        ELSE 2 * COALESCE(outgoing_next_check_at - outgoing_checked_at, interval '0') END)) \
             WHERE subscription_id = $1 AND applies_to = $2 AND event_type::text = $5 \
               AND details ->> 'outgoing' = 'settled'",
        )
        .bind::<Uuid, _>(subscription_uid)
        .bind::<Date, _>(at)
        .bind::<Timestamp, _>(now)
        .bind::<Bool, _>(reset)
        .bind::<Text, _>(kind.event_type())
        .execute(conn)
        .await
        .attach("Error while recording a plan change or cancellation check")
        .into_db_result()
    }

    pub async fn update_mrr_delta(
        conn: &mut PgConn,
        event_id: uuid::Uuid,
        delta: i64,
    ) -> DbResult<()> {
        use crate::schema::subscription_event::dsl::{id, mrr_delta, subscription_event};
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(subscription_event)
            .filter(id.eq(event_id))
            .set(mrr_delta.eq(Some(delta)));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while updating subscription event mrr delta")
            .into_db_result()
    }

    pub async fn update_mrr_movement_log_id(
        conn: &mut PgConn,
        event_id: uuid::Uuid,
        mrr_log_id: uuid::Uuid,
    ) -> DbResult<()> {
        use crate::schema::subscription_event::dsl::{
            bi_mrr_movement_log_id, id, subscription_event,
        };
        use diesel::ExpressionMethods;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(subscription_event)
            .filter(id.eq(event_id))
            .set(bi_mrr_movement_log_id.eq(Some(mrr_log_id)));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while updating subscription event mrr movement log id")
            .into_db_result()
    }
}

impl SubscriptionEventRow {
    /// Withdraws the churn a cancellation scheduled and not booked yet, when it is undone: true
    /// when there was one. The subscription must be the locked customer's.
    pub async fn withdraw_unbooked_cancellation(
        conn: &mut PgConn,
        lock: &CustomerLock,
        subscription_uid: SubscriptionId,
    ) -> DbResult<bool> {
        use diesel::sql_types::Uuid;
        use diesel_models_core::run::RunQueryDsl;

        lock.on(conn);
        diesel::sql_query(
            "DELETE FROM subscription_event e \
             WHERE e.subscription_id = $1 AND e.event_type = 'CANCELLED' \
               AND e.bi_mrr_movement_log_id IS NULL \
               AND EXISTS (SELECT 1 FROM subscription s \
                           WHERE s.id = $1 AND s.tenant_id = $2 AND s.customer_id = $3)",
        )
        .bind::<Uuid, _>(subscription_uid)
        .bind::<Uuid, _>(lock.tenant_id())
        .bind::<Uuid, _>(lock.customer_id())
        .execute(conn)
        .await
        .map(|withdrawn| withdrawn > 0)
        .attach("Error while withdrawing an undone cancellation's churn")
        .into_db_result()
    }
}
