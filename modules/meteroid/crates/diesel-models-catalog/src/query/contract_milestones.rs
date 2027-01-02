use chrono::{DateTime, Days, NaiveDate, NaiveDateTime, Utc};
use common_domain::ids::{QuoteId, SubscriptionId, SubscriptionPriceComponentId, TenantId};
use common_domain::timezone::Timezone;
use diesel::{
    ExpressionMethods, JoinOnDsl, NullableExpressionMethods, OptionalExtension, QueryDsl,
    SelectableHelper,
};
use diesel_models_core::calendar::{billing_day, customer_zone_at};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;
use uuid::Uuid;

use crate::contract_milestones::{QuoteMilestoneRow, SubscriptionMilestoneRow};
use crate::enums::SubscriptionStatusEnum;
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};

impl QuoteMilestoneRow {
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> DbResult<Vec<QuoteMilestoneRow>> {
        use crate::schema::quote_milestone::dsl as m;
        m::quote_milestone
            .filter(m::tenant_id.eq(tenant_id))
            .filter(m::quote_id.eq(quote_id))
            .order(m::position.asc())
            .select(QuoteMilestoneRow::as_select())
            .load(conn)
            .await
            .attach("Error while listing a quote's milestones")
            .into_db_result()
    }

    /// The quote's milestones replaced by `rows`.
    pub async fn replace(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_id: QuoteId,
        rows: &[QuoteMilestoneRow],
    ) -> DbResult<()> {
        use crate::schema::quote_milestone::dsl as m;
        diesel::delete(m::quote_milestone)
            .filter(m::tenant_id.eq(tenant_id))
            .filter(m::quote_id.eq(quote_id))
            .execute(conn)
            .await
            .attach("Error while replacing a quote's milestones")
            .into_db_result()?;
        if rows.is_empty() {
            return Ok(());
        }
        diesel::insert_into(m::quote_milestone)
            .values(rows)
            .execute(conn)
            .await
            .attach("Error while writing a quote's milestones")
            .map(|_| ())
            .into_db_result()
    }
}

impl SubscriptionMilestoneRow {
    pub async fn insert_batch(
        conn: &mut PgConn,
        rows: &[SubscriptionMilestoneRow],
    ) -> DbResult<()> {
        use crate::schema::subscription_milestone::dsl as m;
        if rows.is_empty() {
            return Ok(());
        }
        diesel::insert_into(m::subscription_milestone)
            .values(rows)
            .execute(conn)
            .await
            .attach("Error while writing a subscription's milestones")
            .map(|_| ())
            .into_db_result()
    }

    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> DbResult<Vec<SubscriptionMilestoneRow>> {
        use crate::schema::subscription_milestone::dsl as m;
        m::subscription_milestone
            .filter(m::tenant_id.eq(tenant_id))
            .filter(m::subscription_id.eq(subscription_id))
            .order(m::position.asc())
            .select(SubscriptionMilestoneRow::as_select())
            .load(conn)
            .await
            .attach("Error while listing a subscription's milestones")
            .into_db_result()
    }

    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: Uuid,
    ) -> DbResult<Option<SubscriptionMilestoneRow>> {
        use crate::schema::subscription_milestone::dsl as m;
        m::subscription_milestone
            .filter(m::tenant_id.eq(tenant_id))
            .filter(m::id.eq(id))
            .select(SubscriptionMilestoneRow::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while reading a milestone")
            .into_db_result()
    }

    /// The milestones due by their customer's day at `now`, unbilled and not waived, of
    /// subscriptions still live: `(tenant, subscription, milestone)`, the earliest first.
    pub async fn list_due(
        conn: &mut PgConn,
        now: DateTime<Utc>,
        limit: i64,
    ) -> DbResult<Vec<(TenantId, SubscriptionId, Uuid)>> {
        use crate::schema::customer::dsl as c;
        use crate::schema::subscription::dsl as s;
        use crate::schema::subscription_milestone::dsl as m;
        // No zone is more than 14 hours ahead of UTC: no customer's day is past tomorrow in UTC.
        // The bound lets the due-date index narrow the rows before each customer's day is read.
        let latest_day = Timezone::UTC.day_of(now) + Days::new(1);
        m::subscription_milestone
            .inner_join(s::subscription.on(s::id.eq(m::subscription_id)))
            .inner_join(c::customer.on(c::id.eq(s::customer_id)))
            .filter(m::component_id.is_null())
            .filter(m::billed_at.is_null())
            .filter(m::waived_at.is_null())
            .filter(m::due_date.le(latest_day))
            .filter(
                m::due_date.le(billing_day(
                    customer_zone_at(c::timezone, c::timezone_history, now),
                    now,
                )
                .nullable()),
            )
            .filter(s::status.eq_any([
                SubscriptionStatusEnum::Active,
                SubscriptionStatusEnum::TrialActive,
                SubscriptionStatusEnum::TrialExpired,
            ]))
            .order(m::due_date.asc())
            .limit(limit)
            .select((m::tenant_id, m::subscription_id, m::id))
            .load(conn)
            .await
            .attach("Error while listing the milestones due")
            .into_db_result()
    }

    pub async fn set_due_date(
        conn: &mut PgConn,
        id: Uuid,
        due_date: Option<NaiveDate>,
    ) -> DbResult<()> {
        use crate::schema::subscription_milestone::dsl as m;
        diesel::update(m::subscription_milestone.filter(m::id.eq(id)))
            .set(m::due_date.eq(due_date))
            .execute(conn)
            .await
            .attach("Error while dating a milestone")
            .map(|_| ())
            .into_db_result()
    }

    pub async fn mark_billed(
        conn: &mut PgConn,
        id: Uuid,
        component_id: SubscriptionPriceComponentId,
        on_ending: bool,
        at: NaiveDateTime,
    ) -> DbResult<()> {
        use crate::schema::subscription_milestone::dsl as m;
        diesel::update(m::subscription_milestone.filter(m::id.eq(id)))
            .set((
                m::component_id.eq(Some(component_id)),
                m::on_ending.eq(on_ending),
                m::billed_at.eq(Some(at)),
            ))
            .execute(conn)
            .await
            .attach("Error while recording a milestone billed")
            .map(|_| ())
            .into_db_result()
    }

    pub async fn waive(
        conn: &mut PgConn,
        id: Uuid,
        reason: &str,
        at: NaiveDateTime,
    ) -> DbResult<()> {
        use crate::schema::subscription_milestone::dsl as m;
        diesel::update(m::subscription_milestone.filter(m::id.eq(id)))
            .set((
                m::waived_at.eq(Some(at)),
                m::waived_reason.eq(Some(reason.to_string())),
            ))
            .execute(conn)
            .await
            .attach("Error while waiving a milestone")
            .map(|_| ())
            .into_db_result()
    }

    /// Waived by an ending: pending again once its cancellation is withdrawn.
    pub async fn mark_ending_waived(conn: &mut PgConn, id: Uuid) -> DbResult<()> {
        use crate::schema::subscription_milestone::dsl as m;
        diesel::update(m::subscription_milestone.filter(m::id.eq(id)))
            .set(m::on_ending.eq(true))
            .execute(conn)
            .await
            .attach("Error while recording a milestone waived by an ending")
            .map(|_| ())
            .into_db_result()
    }

    /// The milestones an ending billed or waived, back to pending: its cancellation withdrawn.
    /// Returns the fee rows to remove.
    pub async fn release_ending(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
    ) -> DbResult<Vec<SubscriptionPriceComponentId>> {
        use crate::schema::subscription_milestone::dsl as m;
        let ending = m::subscription_milestone
            .filter(m::subscription_id.eq(subscription_id))
            .filter(m::on_ending.eq(true));
        let rows: Vec<Option<SubscriptionPriceComponentId>> = ending
            .select(m::component_id)
            .load(conn)
            .await
            .attach("Error while reading an ending's milestones")
            .into_db_result()?;
        diesel::update(ending)
            .set((
                m::component_id.eq(None::<SubscriptionPriceComponentId>),
                m::on_ending.eq(false),
                m::billed_at.eq(None::<NaiveDateTime>),
                m::waived_at.eq(None::<NaiveDateTime>),
                m::waived_reason.eq(None::<String>),
            ))
            .execute(conn)
            .await
            .attach("Error while releasing an ending's milestones")
            .into_db_result()?;
        Ok(rows.into_iter().flatten().collect())
    }
}
