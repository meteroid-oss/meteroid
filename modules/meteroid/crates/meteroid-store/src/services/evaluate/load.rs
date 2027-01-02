//! A subscription's facts as `evaluate` reads them, from the rows that record them:
//! nothing is inferred from its state, and a fact still to be decided fails the load.

use common_domain::timezone_history::TimezoneHistory;
use std::collections::{BTreeMap, HashMap};

use billing_core::charge::Fee;
use billing_core::facts::{
    AfterTrial, CouponFact, Ending, EndingKind, Facts, FeeFact, MinimumFact, MinimumScope,
    PlanWindow, SeatStep, Start, Trial,
};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use common_domain::ids::{
    BaseId, BillableMetricId, CustomerId, ManagedQuantityId, PriceId, ProductId, RateCardId,
    SlotTransactionId, SubscriptionId, TenantId,
};
use diesel_models::billable_metrics::BillableMetricRow;
use diesel_models::enums::SlotTransactionStatusEnum;
use diesel_models::prices::PriceRow;
use diesel_models::slot_transactions::SlotTransactionRow;
use diesel_models::subscription_add_ons::{SubscriptionAddOnRow, SubscriptionAddOnRowNew};
use diesel_models::subscription_adjustments::{
    SubscriptionAdjustmentComponentRow, SubscriptionAdjustmentRow,
};
use diesel_models::subscription_components::{
    SubscriptionComponentRow, SubscriptionComponentRowNew,
};
use diesel_models::subscription_facts::{
    ENDING_CANCEL, ENDING_COMPLETE, SubscriptionEndingRow, SubscriptionPlanWindowRow,
    SubscriptionStartSettledRow, SubscriptionTrialRow,
};
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use uuid::Uuid;

use super::pricer::{Resolved, StoreFee, fee_of, pinned_prices};
use crate::repositories::subscriptions::slots::name_seat_quantities;
use crate::repositories::subscriptions::{
    ChargeShapes, fetch_price_credit_units, fetch_price_lineages, price_in_force,
    resolve_fee_from_maps, restore_stored_fee_credit_units, usage_attribution,
};
use crate::services::facts::pending::{MinimumChange, PendingFacts, PlanWindowFact, SeatSeed};
use crate::store::PgConn;
use billing_core::pricing::CardRates;
use diesel_models::rate_cards::{RateCardEntryRow, RateCardRow};
use meteroid_domain::Price;
use meteroid_domain::StoreResult;
use meteroid_domain::UsagePricingModel;
use meteroid_domain::constants::Currencies;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::rate_cards::{RateCard, RateCardEntry, RateCardUnmatched};
use meteroid_domain::{
    AppliedCouponDetailed, BillableMetric, LineItem, Subscription, SubscriptionAddOn,
    SubscriptionComponent, SubscriptionDetails, SubscriptionFee,
};

/// A fact the rows do not hold yet: the load fails rather than guess it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FactsError {
    #[error(
        "subscription {subscription}: the cadence origin of plan windows {windows:?} is still to be decided"
    )]
    OriginPending {
        subscription: SubscriptionId,
        windows: Vec<Uuid>,
    },
    #[error("subscription {subscription} has no plan window")]
    NoPlanWindow { subscription: SubscriptionId },
    #[error("subscription {subscription}: fee row {row} has no price to bill")]
    UnpricedFee {
        subscription: SubscriptionId,
        row: Uuid,
    },
}

fn facts_error(error: FactsError) -> Report<StoreError> {
    Report::new(error).change_context(StoreError::InvoiceComputationError)
}

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::<Report<StoreError>>::into)
}

/// What [`load_facts`] read: the facts, and what reading their usage needs.
#[derive(Clone, Debug)]
pub struct LoadedFacts {
    pub facts: Facts<StoreFee>,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    /// The metrics the fees read, scoped as the subscription's usage is attributed (D2).
    pub metrics: Vec<BillableMetric>,
    /// Seats bought and still paying: not facts until their payment settles.
    pub pending_seats: Vec<SlotTransactionId>,
    /// The volume agreements the subscription is a member of (ADR-0021).
    pub pool: Option<Box<crate::services::volume_agreements::PoolContext>>,
}

/// A fee row resolved to the domain, a closed one as stored, an open one from its price.
enum Row {
    Component(SubscriptionComponent),
    AddOn(SubscriptionAddOn),
}

impl Row {
    fn id(&self) -> Uuid {
        match self {
            Row::Component(c) => c.id.as_uuid(),
            Row::AddOn(a) => a.id.as_uuid(),
        }
    }

    fn lineage(&self) -> Fee {
        match self {
            Row::Component(c) => Fee::Component(c.lineage()),
            Row::AddOn(a) => Fee::AddOn(a.lineage()),
        }
    }

    /// A component of the plan version it was written with, not one an amendment added.
    fn plan_component(&self) -> bool {
        matches!(self, Row::Component(c) if !c.added_by_amendment && c.price_component_id.is_some())
    }

    fn window(&self) -> (NaiveDate, Option<NaiveDate>) {
        match self {
            Row::Component(c) => (c.effective_from, c.effective_to),
            Row::AddOn(a) => (a.effective_from, a.effective_to),
        }
    }

    fn fee(&self) -> &SubscriptionFee {
        match self {
            Row::Component(c) => &c.fee,
            Row::AddOn(a) => &a.fee,
        }
    }

    /// The same row over `[from, to)`, a part of its window.
    fn within(&self, from: NaiveDate, to: Option<NaiveDate>) -> Row {
        match self {
            Row::Component(c) => Row::Component(SubscriptionComponent {
                effective_from: from,
                effective_to: to,
                ..c.clone()
            }),
            Row::AddOn(a) => Row::AddOn(SubscriptionAddOn {
                effective_from: from,
                effective_to: to,
                ..a.clone()
            }),
        }
    }

    fn store_fee(&self, resolved: Resolved<'_>) -> StoreResult<StoreFee> {
        match self {
            Row::Component(c) => fee_of(c, resolved),
            Row::AddOn(a) => fee_of(a, resolved),
        }
    }

    fn pinned(
        &self,
        draft: Option<&[LineItem]>,
    ) -> BTreeMap<BTreeMap<String, String>, rust_decimal::Decimal> {
        let Some(draft) = draft else {
            return BTreeMap::new();
        };
        // A row cut by a dated price pins only the lines of its own part (R-097).
        let (from, to) = self.window();
        let own: Vec<LineItem> = draft
            .iter()
            .filter(|line| line.start_date >= from && to.is_none_or(|to| line.end_date <= to))
            .cloned()
            .collect();
        match self {
            Row::Component(c) => pinned_prices(c, &own),
            Row::AddOn(a) => pinned_prices(a, &own),
        }
    }
}

/// A priced row's window `[from, to)` cut at each successor of its price's lineage taking over
/// inside it, with the lineage member in force on each part (R-097).
fn price_parts(
    (from, to): (NaiveDate, Option<NaiveDate>),
    lineage: &[PriceRow],
) -> Vec<(NaiveDate, Option<NaiveDate>, PriceId)> {
    let mut cuts: Vec<NaiveDate> = lineage
        .iter()
        .filter_map(|row| row.effective_from)
        .filter(|at| *at > from && to.is_none_or(|to| *at < to))
        .collect();
    cuts.sort();
    cuts.dedup();
    let starts: Vec<NaiveDate> = std::iter::once(from).chain(cuts.iter().copied()).collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(i, start)| {
            let member = price_in_force(lineage, *start)?;
            Some((*start, starts.get(i + 1).copied().or(to), member.id))
        })
        .collect()
}

/// The reconcile watermarks `(reconcile_from, arrears_from)` once everything before `on` is
/// settled: periods ending by `on`, what they bill at their end included, are never computed again.
pub(crate) fn settled_before(
    (reconcile_from, arrears_from): (Option<NaiveDate>, Option<NaiveDate>),
    on: NaiveDate,
) -> (Option<NaiveDate>, Option<NaiveDate>) {
    (
        Some(reconcile_from.map_or(on, |from| from.max(on))),
        arrears_from.map(|from| from.max(on)),
    )
}

/// A billing cycle restarted on `on`. The fees billed in advance are settled up to `on`, as the old
/// billing day billed them. The usage is settled only up to the start of the period the restart
/// cuts short, so that period's usage up to `on` still bills, on the change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Restart {
    pub on: NaiveDate,
    pub cut_period_start: NaiveDate,
}

pub(crate) fn restarted(
    (reconcile_from, arrears_from): (Option<NaiveDate>, Option<NaiveDate>),
    restart: Restart,
) -> (Option<NaiveDate>, Option<NaiveDate>) {
    let Restart {
        on,
        cut_period_start,
    } = restart;
    (
        Some(reconcile_from.map_or(on, |from| from.max(on))),
        Some(arrears_from.map_or(cut_period_start, |from| from.max(cut_period_start))),
    )
}

/// The rows a change not yet written would write, laid over the stored ones by a preview, which
/// writes nothing.
#[derive(Clone, Debug)]
pub struct Overlay {
    pub rows: PendingFacts,
    /// The billing day a change ending a free trial moves the grid to.
    pub billing_day_anchor: Option<u32>,
    /// A change leaving a plan billing nothing: what came before its day is settled for good, as
    /// it writes the reconcile watermark ([`settled_before`]).
    pub settled_before: Option<NaiveDate>,
    /// A change restarting the billing cycle, as it writes the reconcile watermarks
    /// ([`restarted`]).
    pub restart: Option<Restart>,
    /// The instant of a cancellation not recorded yet, requested on `rows.on`: the ending a
    /// preview lays over.
    pub cancelled_at: Option<chrono::DateTime<chrono::Utc>>,
    /// A plan change: its coupons rescoped to `rows.plan_window`'s plan on `rows.on`, as the
    /// change writes them.
    pub rescopes_coupons: bool,
    /// Whether that cancellation keeps the advance billed (R-196).
    pub ending_keeps_advance: bool,
    /// The one-time rows that cancellation writes on its day (a termination fee, milestones it
    /// bills), written in the preview's transaction: billed at the ending in place of those a
    /// recorded cancellation wrote (R-196, R-197).
    pub ending_rows: Vec<uuid::Uuid>,
    /// What the change's own documents bill, read as issued lines by the invoices after it. A
    /// change on a boundary bills that period's charges itself, so the next renewal must not
    /// catch them up again.
    pub billed: Vec<billing_core::IssuedLine>,
}

impl Overlay {
    pub fn of(rows: PendingFacts) -> Self {
        Self {
            rows,
            billing_day_anchor: None,
            settled_before: None,
            restart: None,
            cancelled_at: None,
            rescopes_coupons: false,
            ending_keeps_advance: false,
            ending_rows: Vec::new(),
            billed: Vec::new(),
        }
    }

    /// The subscription cancelled at `at`, requested on `requested_on`, nothing else changed.
    pub fn of_cancellation(
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        requested_on: NaiveDate,
        at: chrono::DateTime<chrono::Utc>,
    ) -> Self {
        Self {
            rows: PendingFacts {
                event_id: common_domain::ids::ScheduledEventId::new(),
                tenant_id,
                subscription_id,
                on: requested_on,
                plan_window: None,
                closes_components: Vec::new(),
                opens_components: Vec::new(),
                closes_add_ons: Vec::new(),
                opens_add_ons: Vec::new(),
                seat_seeds: Vec::new(),
                set_seats: Vec::new(),
                scheduled_at: None,
                minimum: MinimumChange::Kept,
            },
            billing_day_anchor: None,
            settled_before: None,
            restart: None,
            cancelled_at: Some(at),
            rescopes_coupons: false,
            ending_keeps_advance: false,
            ending_rows: Vec::new(),
            billed: Vec::new(),
        }
    }

    /// The same, keeping the advance billed for the period it falls in (R-196).
    pub fn keeping_advance(self, keeps: bool) -> Self {
        Self {
            ending_keeps_advance: keeps,
            ..self
        }
    }

    /// The same, billing `rows` at the ending: the rows its early ending wrote.
    pub fn billing_at_ending(self, rows: Vec<uuid::Uuid>) -> Self {
        Self {
            ending_rows: rows,
            ..self
        }
    }
}

/// The facts of `subscription_id`, read on `conn` in the caller's snapshot. A legacy row is read
/// as stored, a priced row from the price in force on each day (R-097); `draft` is the draft
/// being refreshed, whose pinned unit prices its usage keeps.
pub async fn load_facts(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    as_of: NaiveDate,
    draft: Option<&[LineItem]>,
) -> StoreResult<LoadedFacts> {
    load_facts_with(conn, tenant_id, subscription_id, as_of, draft, None).await
}

/// [`load_facts`], with the rows of `overlay` laid over the stored ones as writing them would.
pub async fn load_facts_with(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    as_of: NaiveDate,
    draft: Option<&[LineItem]>,
    overlay: Option<&Overlay>,
) -> StoreResult<LoadedFacts> {
    // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
    let mut loaded = Box::pin(load_facts_of(
        conn,
        tenant_id,
        subscription_id,
        as_of,
        draft,
        overlay,
        None,
    ))
    .await?;
    loaded.pool =
        crate::services::volume_agreements::load_pool(conn, tenant_id, subscription_id, as_of)
            .await?
            .map(Box::new);
    Ok(loaded)
}

/// [`load_facts`] without the subscription's agreements: a peer's facts, read for its usage.
pub(crate) async fn load_facts_unpooled(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    as_of: NaiveDate,
) -> StoreResult<LoadedFacts> {
    Box::pin(load_facts_of(
        conn,
        tenant_id,
        subscription_id,
        as_of,
        None,
        None,
        None,
    ))
    .await
}

/// The stored facts of `details`' subscription with its fee rows replaced by `details`' own (the
/// subscription moved to another plan version, say), every plan window on its plan version: what
/// it would have billed on them. No watermark: every period is computed whole.
pub(crate) async fn load_facts_on_rows(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    as_of: NaiveDate,
) -> StoreResult<LoadedFacts> {
    let sub = &details.subscription;
    if let Some(row) = details
        .price_components
        .iter()
        .map(|c| c.id.as_uuid())
        .chain(details.add_ons.iter().map(|a| a.id.as_uuid()))
        .find(|id| details.unpriced_rows.contains(id))
    {
        return Err(facts_error(FactsError::UnpricedFee {
            subscription: sub.id,
            row,
        }));
    }
    let rows: Vec<Row> = details
        .price_components
        .iter()
        .cloned()
        .map(Row::Component)
        .chain(details.add_ons.iter().cloned().map(Row::AddOn))
        .collect();
    let mut loaded = Box::pin(load_facts_of(
        conn,
        sub.tenant_id,
        sub.id,
        as_of,
        None,
        None,
        Some(rows),
    ))
    .await?;
    for window in &mut loaded.facts.plan_windows {
        window.plan_version = sub.plan_version_id;
    }
    loaded.facts.reconcile_from = None;
    loaded.facts.arrears_from = None;
    Ok(loaded)
}

/// What the trial's recorded end makes of its end: a manual end holds it until it converts, an
/// end without a card awaiting payment leaves the start unsettled (R-179, R-167).
pub(crate) fn after_trial(
    timezone_history: &TimezoneHistory,
    row: &SubscriptionTrialRow,
) -> AfterTrial {
    use meteroid_domain::trials::{TrialEnd, TrialOutcome};
    let outcome = row.outcome.as_deref().and_then(TrialOutcome::parse);
    // Cancelled after its end, it was awaiting a payment: never settled.
    let cancelled_after_its_end = outcome == Some(TrialOutcome::Cancelled)
        && row
            .ended_at
            .is_some_and(|at| at.and_utc() > timezone_history.start_of(row.until_date));
    match (TrialEnd::parse(&row.end_action), outcome) {
        (TrialEnd::Manual, outcome) if outcome != Some(TrialOutcome::Converted) => {
            AfterTrial::AwaitsDecision
        }
        (_, Some(TrialOutcome::AwaitingPayment)) => AfterTrial::AwaitsPayment,
        _ if cancelled_after_its_end => AfterTrial::AwaitsPayment,
        _ => AfterTrial::Bills,
    }
}

/// [`load_facts_with`], the fee rows `replaced` when given.
async fn load_facts_of(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    as_of: NaiveDate,
    draft: Option<&[LineItem]>,
    overlay: Option<&Overlay>,
    replaced: Option<Vec<Row>>,
) -> StoreResult<LoadedFacts> {
    let subscription: Subscription =
        db(SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await)?
            .try_into()?;
    let currency = Currencies::resolve_currency(&subscription.currency).ok_or_else(|| {
        Report::new(StoreError::ValueNotFound(format!(
            "Currency {} not found",
            subscription.currency
        )))
    })?;

    let mut plan_windows = plan_windows(conn, subscription_id).await?;
    let mut trial = db(SubscriptionTrialRow::find(conn, subscription_id).await)?.map(|row| Trial {
        from: row.from_date,
        until: row.until_date,
        free: row.free,
        after: after_trial(&subscription.timezone_history, &row),
    });
    let settled = db(SubscriptionStartSettledRow::find(conn, subscription_id).await)?;
    let checkout = settled.is_none()
        && db(diesel_models::checkout_sessions::CheckoutSessionRow::exists_uncompleted_for_subscription(
            conn,
            tenant_id,
            subscription_id,
        )
        .await)?;
    let ending_rows = db(SubscriptionEndingRow::list_of(conn, tenant_id, subscription_id).await)?;
    let ending_day_invoiced = crate::services::subscriptions::terminate::ending_day_invoiced(
        conn,
        &subscription.timezone_history,
        tenant_id,
        subscription_id,
        &ending_rows,
    )
    .await?;
    let mut ending_keeps_advance = ending_rows
        .iter()
        .any(|row| row.kind == ENDING_CANCEL && row.keeps_advance);
    let mut ending_fee_rows = if ending_rows.iter().any(|row| row.kind == ENDING_CANCEL) {
        Box::pin(crate::services::subscriptions::lock_in::rows_of_ending_tx(
            conn,
            tenant_id,
            subscription_id,
        ))
        .await?
    } else {
        Vec::new()
    };
    let timezone_history = subscription.timezone_history.clone();
    let (mut ending, end_date, mut ending_recorded) = endings(&timezone_history, ending_rows);
    let mut ending_day_invoiced = ending_day_invoiced;
    // A cancellation previewed: requested now, after any invoice of its day already written.
    if let Some(at) = overlay.and_then(|overlay| overlay.cancelled_at) {
        let cancel = Ending::new(&timezone_history, at, EndingKind::Cancel);
        ending = Some(cancel);
        ending_keeps_advance = overlay.is_some_and(|overlay| overlay.ending_keeps_advance);
        ending_fee_rows = overlay
            .map(|overlay| overlay.ending_rows.clone())
            .unwrap_or_default();
        ending_recorded = overlay.map(|overlay| overlay.rows.on);
        ending_day_invoiced = db(
            diesel_models::invoices::InvoiceRow::find_existing_recurring_invoice(
                conn,
                tenant_id,
                subscription_id,
                cancel.on(),
            )
            .await,
        )?
        .is_some();
    }
    let change = overlay.map(|overlay| &overlay.rows);
    if let Some(window) = change.and_then(|change| change.plan_window.as_ref()) {
        lay_plan_window(&mut plan_windows, window);
        if let (Some(trial), Some(until)) = (trial.as_mut(), window.trial_until) {
            trial.until = until;
        }
    }

    let rows = match replaced {
        Some(rows) => rows,
        None => fee_rows(conn, tenant_id, subscription_id, as_of, change).await?,
    };
    let rate_cards = Box::pin(rate_cards_of(conn, tenant_id, &rows, currency.code)).await?;
    let rows = cut_at_rate_changes(rows, &rate_cards);
    let mut metrics = metrics_of(conn, &subscription, &rows).await?;
    rated_dimensions(&mut metrics, &rows, &rate_cards);
    let floors = usage_floors(conn, subscription_id).await?;
    let mut fees = Vec::with_capacity(rows.len());
    for row in &rows {
        let fee = row.store_fee(Resolved {
            currency: &currency,
            metrics: &metrics,
            pinned: row.pinned(draft),
            rate_cards: &rate_cards,
            timezone_history: subscription.timezone_history.clone(),
        })?;
        let (from, to) = row.window();
        fees.push(FeeFact {
            id: row.id(),
            lineage: row.lineage(),
            from,
            to,
            billing: fee.billing(),
            cadence: fee.cadence(),
            plan_component: row.plan_component(),
            usage_from: floors.get(&row.id()).copied(),
            fee,
        });
    }

    let transactions = db(SlotTransactionRow::list_by_subscription_id(
        conn,
        tenant_id,
        subscription_id,
        None,
        None,
    )
    .await)?;
    let mut seats = seat_steps(&timezone_history, &rows, &transactions);
    let pending_seats = transactions
        .iter()
        .filter(|t| t.status == SlotTransactionStatusEnum::Pending)
        .map(|t| t.id)
        .collect();
    let mut minimums = minimums(conn, subscription_id).await?;
    let mut watermarks = db(SubscriptionRow::reconcile_from(conn, subscription_id).await)?;
    if let Some(on) = overlay.and_then(|overlay| overlay.settled_before) {
        watermarks = settled_before(watermarks, on);
    }
    if let Some(restart) = overlay.and_then(|overlay| overlay.restart) {
        watermarks = restarted(watermarks, restart);
    }
    let (reconcile_from, arrears_from) = watermarks;
    if let Some(change) = change {
        lay_seat_seeds(&mut seats, &rows, &change.seat_seeds, change.on);
        lay_seat_seeds(&mut seats, &rows, &change.set_seats, change.on);
        lay_minimum(&mut minimums, &change.minimum, change.on);
    }

    Ok(LoadedFacts {
        facts: Facts {
            timezone_history,
            subscription: subscription_id,
            billing_day_anchor: overlay
                .and_then(|overlay| overlay.billing_day_anchor)
                .unwrap_or(u32::from(subscription.billing_day_anchor)),
            start: Start {
                date: subscription.start_date,
                settled: settled.map(|row| row.at.and_utc()),
                checkout,
                usage_from: db(SubscriptionRow::usage_from(conn, subscription_id).await)?
                    .map(|at| at.and_utc()),
            },
            trial,
            plan_windows,
            fees,
            seats,
            coupons: coupons(conn, subscription_id).await?,
            minimums,
            ending,
            end_date,
            reconcile_from,
            arrears_from,
            ending_recorded,
            ending_day_invoiced,
            ending_keeps_advance,
            ending_rows: ending_fee_rows,
        },
        tenant_id,
        customer_id: subscription.customer_id,
        metrics,
        pending_seats,
        pool: None,
    })
}

/// Where the subscription's rows a late change wrote read their metric's usage from (R-143).
async fn usage_floors(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
) -> StoreResult<HashMap<Uuid, DateTime<Utc>>> {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::errors::IntoDbResult;
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::subscription_add_on::dsl as a;
    use diesel_models::schema::subscription_component::dsl as c;
    let components: Vec<(Uuid, Option<DateTime<Utc>>)> = db(c::subscription_component
        .filter(c::subscription_id.eq(subscription_id))
        .filter(c::usage_from.is_not_null())
        .select((c::id, c::usage_from))
        .load(conn)
        .await
        .into_db_result())?;
    let add_ons: Vec<(Uuid, Option<DateTime<Utc>>)> = db(a::subscription_add_on
        .filter(a::subscription_id.eq(subscription_id))
        .filter(a::usage_from.is_not_null())
        .select((a::id, a::usage_from))
        .load(conn)
        .await
        .into_db_result())?;
    Ok(components
        .into_iter()
        .chain(add_ons)
        .filter_map(|(id, at)| at.map(|at| (id, at)))
        .collect())
}

/// An add-on row as the facts read it, before it is written: from its stored fee, so a purchase is
/// priced the same whether its row is written yet or not.
pub fn add_on_fact(
    timezone_history: &TimezoneHistory,
    add_on: &SubscriptionAddOn,
    currency: &str,
    metrics: &[BillableMetric],
) -> StoreResult<FeeFact<StoreFee>> {
    let currency = Currencies::resolve_currency(currency).ok_or_else(|| {
        Report::new(StoreError::ValueNotFound(format!(
            "Currency {currency} not found"
        )))
    })?;
    let row = Row::AddOn(add_on.clone());
    let fee = row.store_fee(Resolved {
        currency: &currency,
        metrics,
        pinned: BTreeMap::new(),
        rate_cards: &HashMap::new(),
        timezone_history: timezone_history.clone(),
    })?;
    let (from, to) = row.window();
    Ok(FeeFact {
        id: row.id(),
        lineage: row.lineage(),
        from,
        to,
        billing: fee.billing(),
        cadence: fee.cadence(),
        plan_component: row.plan_component(),
        usage_from: None,
        fee,
    })
}

/// The facts a subscription not created yet would record from `details`: one plan window from its
/// billing start, its rows and the seats its slot fees start with. Without its trial: a preview
/// prices what it bills from its billing start.
pub(crate) async fn facts_of_details(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
) -> StoreResult<LoadedFacts> {
    let subscription = &details.subscription;
    let currency = Currencies::resolve_currency(&subscription.currency).ok_or_else(|| {
        Report::new(StoreError::ValueNotFound(format!(
            "Currency {} not found",
            subscription.currency
        )))
    })?;
    let start = subscription
        .billing_start_date
        .unwrap_or(subscription.start_date);
    let rows: Vec<Row> = details
        .price_components
        .iter()
        .cloned()
        .map(Row::Component)
        .chain(details.add_ons.iter().cloned().map(Row::AddOn))
        .collect();
    let rate_cards = Box::pin(rate_cards_of(
        conn,
        subscription.tenant_id,
        &rows,
        currency.code,
    ))
    .await?;
    let rows = cut_at_rate_changes(rows, &rate_cards);
    let mut metrics = metrics_of(conn, subscription, &rows).await?;
    rated_dimensions(&mut metrics, &rows, &rate_cards);
    let mut fees = Vec::with_capacity(rows.len());
    for row in &rows {
        let fee = row.store_fee(Resolved {
            currency: &currency,
            metrics: &metrics,
            pinned: BTreeMap::new(),
            rate_cards: &rate_cards,
            timezone_history: subscription.timezone_history.clone(),
        })?;
        let (from, to) = row.window();
        fees.push(FeeFact {
            id: row.id(),
            lineage: row.lineage(),
            from,
            to,
            billing: fee.billing(),
            cadence: fee.cadence(),
            plan_component: row.plan_component(),
            usage_from: None,
            fee,
        });
    }
    let seats = rows
        .iter()
        .filter_map(|row| match row.fee() {
            SubscriptionFee::Slot { initial_slots, .. } => Some(SeatStep {
                id: SlotTransactionId::new(),
                lineage: row.lineage(),
                at: row.window().0,
                quantity: u64::from(*initial_slots),
                removed_at_renewal: 0,
            }),
            _ => None,
        })
        .collect();
    Ok(LoadedFacts {
        facts: Facts {
            timezone_history: subscription.timezone_history.clone(),
            subscription: subscription.id,
            billing_day_anchor: u32::from(subscription.billing_day_anchor),
            start: Start {
                date: start,
                settled: Some(subscription.timezone_history.start_of(start)),
                checkout: false,
                usage_from: None,
            },
            trial: None,
            plan_windows: vec![PlanWindow {
                plan_version: subscription.plan_version_id,
                from: start,
                to: None,
                cadence: subscription.period.as_months(),
                cadence_origin: start,
            }],
            fees,
            seats,
            coupons: Vec::new(),
            minimums: Vec::new(),
            ending: None,
            end_date: subscription.end_date,
            reconcile_from: None,
            arrears_from: None,
            ending_recorded: None,
            ending_day_invoiced: false,
            ending_keeps_advance: false,
            ending_rows: Vec::new(),
        },
        tenant_id: subscription.tenant_id,
        customer_id: subscription.customer_id,
        metrics,
        pending_seats: Vec::new(),
        pool: None,
    })
}

async fn plan_windows(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<PlanWindow>> {
    let pending = db(SubscriptionPlanWindowRow::pending_origins_of(conn, subscription_id).await)?;
    if !pending.is_empty() {
        return Err(facts_error(FactsError::OriginPending {
            subscription: subscription_id,
            windows: pending,
        }));
    }
    let windows: Vec<PlanWindow> =
        db(SubscriptionPlanWindowRow::list_by_subscription(conn, subscription_id).await)?
            .into_iter()
            .map(|row| PlanWindow {
                plan_version: row.plan_version_id,
                from: row.from_date,
                to: row.to_date,
                cadence: BillingPeriodEnum::from(row.cadence).as_months(),
                cadence_origin: row.cadence_origin,
            })
            .collect();
    if windows.is_empty() {
        return Err(facts_error(FactsError::NoPlanWindow {
            subscription: subscription_id,
        }));
    }
    Ok(windows)
}

/// The cancellation as the ending, with the day it was requested, the fixed term as the end date:
/// the core takes the earlier.
fn endings(
    timezone_history: &TimezoneHistory,
    rows: Vec<SubscriptionEndingRow>,
) -> (Option<Ending>, Option<NaiveDate>, Option<NaiveDate>) {
    let mut ending = None;
    let mut end_date = None;
    let mut recorded = None;
    for row in rows {
        match row.kind.as_str() {
            ENDING_CANCEL => {
                ending = Some(Ending::new(
                    timezone_history,
                    row.at.and_utc(),
                    EndingKind::Cancel,
                ));
                recorded = Some(timezone_history.day_of(row.requested_at.and_utc()));
            }
            ENDING_COMPLETE => end_date = Some(timezone_history.day_of(row.at.and_utc())),
            _ => {}
        }
    }
    (ending, end_date, recorded)
}

/// A plan window opened as `SubscriptionPlanWindowRow::open` opens it: the open one closed at its
/// start, or replaced when it opened on or after it.
fn lay_plan_window(windows: &mut Vec<PlanWindow>, window: &PlanWindowFact) {
    let mut from = window.from_date;
    if let Some(open) = windows.iter().rposition(|w| w.to.is_none()) {
        if windows[open].from < from {
            windows[open].to = Some(from);
        } else {
            from = windows[open].from;
            windows.remove(open);
        }
    }
    windows.push(PlanWindow {
        plan_version: window.plan_version_id,
        from,
        to: None,
        cadence: window.cadence.as_months(),
        cadence_origin: window.cadence_origin,
    });
}

/// The rows a change closes end on its date, those it opens start then.
fn lay_fee_rows(
    components: &mut Vec<SubscriptionComponentRow>,
    add_ons: &mut Vec<SubscriptionAddOnRow>,
    change: &PendingFacts,
) {
    let on = change.on;
    for row in components
        .iter_mut()
        .filter(|row| row.effective_to.is_none() && change.closes_components.contains(&row.id))
    {
        row.effective_to = Some(on);
    }
    for row in add_ons
        .iter_mut()
        .filter(|row| row.effective_to.is_none() && change.closes_add_ons.contains(&row.id))
    {
        row.effective_to = Some(on);
    }
    components.extend(change.opens_components.iter().map(component_row_of));
    add_ons.extend(change.opens_add_ons.iter().map(add_on_row_of));
}

/// A component row not written yet, as it reads once written.
pub(crate) fn component_row_of(row: &SubscriptionComponentRowNew) -> SubscriptionComponentRow {
    SubscriptionComponentRow {
        id: row.id,
        name: row.name.clone(),
        subscription_id: row.subscription_id,
        price_component_id: row.price_component_id,
        product_id: row.product_id,
        period: row.period.clone(),
        legacy_fee: row.legacy_fee.clone(),
        price_id: row.price_id,
        effective_from: row.effective_from,
        effective_to: None,
        lineage_id: row.lineage_id,
        added_by_amendment: row.added_by_amendment,
        usage_from: None,
    }
}

/// An add-on row not written yet, as it reads once written.
pub(crate) fn add_on_row_of(row: &SubscriptionAddOnRowNew) -> SubscriptionAddOnRow {
    SubscriptionAddOnRow {
        id: row.id,
        name: row.name.clone(),
        subscription_id: row.subscription_id,
        add_on_id: row.add_on_id,
        period: row.period.clone(),
        legacy_fee: row.legacy_fee.clone(),
        created_at: common_clock::now().naive_utc(),
        product_id: row.product_id,
        price_id: row.price_id,
        quantity: row.quantity,
        effective_from: row.effective_from,
        effective_to: None,
        lineage_id: row.lineage_id,
        added_by_amendment: row.added_by_amendment,
        usage_from: None,
    }
}

/// The seats a change records on `on` for each slot fee of their quantity, as the slot
/// transactions it writes would read: the day's last step counts.
fn lay_seat_seeds(seats: &mut Vec<SeatStep>, rows: &[Row], seeds: &[SeatSeed], on: NaiveDate) {
    for seed in seeds {
        let mut lineages: Vec<Fee> = rows
            .iter()
            .filter(|row| match (row.fee(), seed.quantity_id) {
                (SubscriptionFee::Slot { quantity_id, .. }, Some(seeded)) => {
                    *quantity_id == Some(seeded)
                }
                (SubscriptionFee::Slot { unit, .. }, None) => *unit == seed.unit,
                _ => false,
            })
            .map(Row::lineage)
            .collect();
        lineages.sort();
        lineages.dedup();
        for lineage in lineages {
            seats.retain(|step| !(step.lineage == lineage && step.at == on));
            seats.push(SeatStep {
                id: SlotTransactionId::new(),
                lineage,
                at: on,
                quantity: u64::try_from(seed.slots).unwrap_or(0),
                removed_at_renewal: 0,
            });
        }
    }
    seats.sort_by(|a, b| (&a.lineage, a.at).cmp(&(&b.lineage, b.at)));
}

/// What a plan change makes of the minimum from `on`, as `refresh_subscription_minimum_on_plan_change`
/// writes it.
fn lay_minimum(minimums: &mut Vec<MinimumFact>, change: &MinimumChange, on: NaiveDate) {
    let (amount, scope) = match change {
        MinimumChange::Kept => return,
        MinimumChange::Ended => (None, None),
        MinimumChange::Replaced {
            amount_subunit,
            includes_all_components,
            products,
        } => {
            let scope = if *includes_all_components {
                Some(MinimumScope::AllComponents)
            } else {
                products.iter().min().copied().map(MinimumScope::Product)
            };
            (Some(*amount_subunit), scope)
        }
    };
    minimums.retain(|minimum| minimum.from < on);
    for minimum in minimums.iter_mut() {
        if minimum.to.is_none_or(|to| to > on) {
            minimum.to = Some(on);
        }
    }
    if let (Some(amount), Some(scope)) = (amount, scope) {
        minimums.push(MinimumFact {
            id: Uuid::from_u128(u128::from(on.num_days_from_ce().unsigned_abs())),
            from: on,
            to: None,
            amount,
            scope,
        });
    }
}

/// Every component and add-on row: a priced (v2) row from its price, a stored one as stored, its
/// credit unit restored once closed.
async fn fee_rows(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    as_of: NaiveDate,
    change: Option<&PendingFacts>,
) -> StoreResult<Vec<Row>> {
    let mut components = db(SubscriptionComponentRow::list_fact_rows(conn, subscription_id).await)?;
    let mut add_ons = db(SubscriptionAddOnRow::list_fact_rows(conn, subscription_id).await)?;
    if let Some(change) = change {
        lay_fee_rows(&mut components, &mut add_ons, change);
    }
    let roots: Vec<PriceId> = components
        .iter()
        .filter_map(|r| r.price_id)
        .chain(add_ons.iter().filter_map(|r| r.price_id))
        .collect();
    let lineages = fetch_price_lineages(conn, tenant_id, &roots).await?;
    // A priced row is priced in its charge's structure (R-139).
    let shapes = ChargeShapes::load(conn, tenant_id, &components, &add_ons).await?;
    // Every member of each lineage, by its own id: a part is priced from the one in force.
    let mut prices: HashMap<PriceId, Price> = HashMap::new();
    for row in lineages.values().flatten() {
        prices.insert(row.id, Price::try_from(row.clone())?);
    }
    let units = fetch_price_credit_units(conn, tenant_id, &prices).await?;
    let parts = |price_id: Option<PriceId>, window: (NaiveDate, Option<NaiveDate>)| {
        price_id
            .and_then(|root| lineages.get(&root))
            .map(|lineage| price_parts(window, lineage))
            .unwrap_or_default()
    };
    let unpriced = |row: Uuid| {
        facts_error(FactsError::UnpricedFee {
            subscription: subscription_id,
            row,
        })
    };

    let mut rows = Vec::with_capacity(components.len() + add_ons.len());
    let mut restore: Vec<usize> = Vec::new();
    for row in components {
        if row.price_id.is_none() {
            if row.effective_to.is_some_and(|to| to <= as_of) {
                restore.push(rows.len());
            }
            rows.push(Row::Component(row.try_into()?));
            continue;
        }
        let window = (row.effective_from, row.effective_to);
        let parts = parts(row.price_id, window);
        if parts.is_empty() {
            return Err(unpriced(row.id.as_uuid()));
        }
        let shape = shapes.of_component(&row);
        for (from, to, member) in parts {
            let (period, fee) =
                resolve_fee_from_maps(Some(member), shape.as_ref(), &prices, &units)
                    .ok_or_else(|| unpriced(row.id.as_uuid()))?;
            rows.push(Row::Component(SubscriptionComponent {
                id: row.id,
                price_component_id: row.price_component_id,
                product_id: row.product_id,
                subscription_id: row.subscription_id,
                name: row.name.clone(),
                period,
                fee,
                price_id: row.price_id,
                effective_from: from,
                effective_to: to,
                lineage_id: row.lineage_id,
                added_by_amendment: row.added_by_amendment,
            }));
        }
    }
    for row in add_ons {
        if row.price_id.is_none() {
            if row.effective_to.is_some_and(|to| to <= as_of) {
                restore.push(rows.len());
            }
            rows.push(Row::AddOn(row.try_into()?));
            continue;
        }
        let window = (row.effective_from, row.effective_to);
        let parts = parts(row.price_id, window);
        if parts.is_empty() {
            return Err(unpriced(row.id.as_uuid()));
        }
        let shape = shapes.of_add_on(&row);
        for (from, to, member) in parts {
            let (period, fee) =
                resolve_fee_from_maps(Some(member), shape.as_ref(), &prices, &units)
                    .ok_or_else(|| unpriced(row.id.as_uuid()))?;
            rows.push(Row::AddOn(SubscriptionAddOn {
                id: row.id,
                subscription_id: row.subscription_id,
                add_on_id: row.add_on_id,
                name: row.name.clone(),
                period,
                fee,
                created_at: row.created_at,
                product_id: row.product_id,
                price_id: row.price_id,
                quantity: row.quantity,
                effective_from: from,
                effective_to: to,
                lineage_id: row.lineage_id,
                added_by_amendment: row.added_by_amendment,
            }));
        }
    }
    restore_stored_fee_credit_units(
        conn,
        tenant_id,
        rows.iter_mut()
            .enumerate()
            .filter(|(i, _)| restore.contains(i))
            .map(|(_, row)| match row {
                Row::Component(c) => (c.price_id, &mut c.fee),
                Row::AddOn(a) => (a.price_id, &mut a.fee),
            })
            .collect(),
    )
    .await?;
    // Seats are counted by quantity: a fee recorded before quantities were named gets its own.
    name_seat_quantities(
        conn,
        tenant_id,
        rows.iter_mut()
            .map(|row| match row {
                Row::Component(c) => &mut c.fee,
                Row::AddOn(a) => &mut a.fee,
            })
            .collect(),
    )
    .await?;
    Ok(rows)
}

fn rate_card_of(fee: &SubscriptionFee) -> Option<RateCardId> {
    match fee {
        SubscriptionFee::Usage {
            model: UsagePricingModel::RateCard { rate_card_id, .. },
            ..
        } => Some(*rate_card_id),
        _ => None,
    }
}

/// The rate cards the rows' usage prices name, with all their entries in `currency` (R-132).
async fn rate_cards_of(
    conn: &mut PgConn,
    tenant_id: TenantId,
    rows: &[Row],
    currency: &str,
) -> StoreResult<HashMap<RateCardId, CardRates>> {
    card_rates(
        conn,
        tenant_id,
        rows.iter().filter_map(|row| rate_card_of(row.fee())),
        currency,
    )
    .await
}

/// The cards of `ids`, with all their entries in the prices' `currency` (all of a credit card),
/// rated at a multiplier of one.
pub(crate) async fn card_rates(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: impl Iterator<Item = RateCardId>,
    currency: &str,
) -> StoreResult<HashMap<RateCardId, CardRates>> {
    let mut cards = HashMap::new();
    for id in ids {
        if cards.contains_key(&id) {
            continue;
        }
        let card: RateCard = db(RateCardRow::find(conn, tenant_id, id).await)?
            .ok_or_else(|| Report::new(StoreError::ValueNotFound(format!("rate card {id}"))))?
            .try_into()?;
        let stored: Vec<RateCardEntry> =
            db(RateCardEntryRow::list_by_card(conn, tenant_id, id).await)?
                .into_iter()
                .map(RateCardEntry::from)
                .collect();
        let entries = card
            .entries_in(&stored, currency)
            .into_iter()
            .map(|entry| billing_core::rate_card::Entry {
                key: entry.key.clone(),
                effective_from: entry.effective_from,
                rate: entry.rate,
                label: entry.label.clone(),
            })
            .collect();
        cards.insert(
            id,
            CardRates {
                dimensions: card.dimensions,
                entries,
                unit_size: card.unit_size,
                multiplier: rust_decimal::Decimal::ONE,
                ignore_unrated: card.on_unmatched == RateCardUnmatched::Ignore,
                on: NaiveDate::MIN,
            },
        );
    }
    Ok(cards)
}

/// A row priced by a rate card cut at each day one of the card's entries takes over inside it,
/// so each part is rated by the entries of its first day (R-132).
fn cut_at_rate_changes(rows: Vec<Row>, cards: &HashMap<RateCardId, CardRates>) -> Vec<Row> {
    let mut cut = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(card) = rate_card_of(row.fee()).and_then(|id| cards.get(&id)) else {
            cut.push(row);
            continue;
        };
        let (from, to) = row.window();
        let mut days: Vec<NaiveDate> = card
            .entries
            .iter()
            .map(|entry| entry.effective_from)
            .filter(|day| *day > from && to.is_none_or(|to| *day < to))
            .collect();
        days.sort();
        days.dedup();
        let starts: Vec<NaiveDate> = std::iter::once(from).chain(days.iter().copied()).collect();
        for (i, start) in starts.iter().enumerate() {
            cut.push(row.within(*start, starts.get(i + 1).copied().or(to)));
        }
    }
    cut
}

/// Each metric rated by dimension, by a rate card or a price's own rates, is read grouped by
/// the dimensions they key.
fn rated_dimensions(
    metrics: &mut [BillableMetric],
    rows: &[Row],
    cards: &HashMap<RateCardId, CardRates>,
) {
    for row in rows {
        let keyed = match row.fee() {
            SubscriptionFee::Usage {
                model: UsagePricingModel::DimensionRates(rates),
                ..
            } => Some(&rates.dimensions),
            fee => rate_card_of(fee)
                .and_then(|id| cards.get(&id))
                .map(|card| &card.dimensions),
        };
        let (Some(keyed), Some(metric_id)) = (keyed, row.fee().metric_id()) else {
            continue;
        };
        if let Some(metric) = metrics.iter_mut().find(|metric| metric.id == metric_id) {
            for dimension in keyed {
                if !metric.rated_dimensions.contains(dimension) {
                    metric.rated_dimensions.push(dimension.clone());
                }
            }
        }
    }
}

/// The metrics the rows read, scoped by the subscription's usage attribution (D2).
async fn metrics_of(
    conn: &mut PgConn,
    subscription: &Subscription,
    rows: &[Row],
) -> StoreResult<Vec<BillableMetric>> {
    let mut ids: Vec<BillableMetricId> = Vec::new();
    for id in rows.iter().filter_map(|row| row.fee().metric_id()) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let scopes = usage_attribution::subscription_usage_scopes(conn, subscription).await?;
    db(BillableMetricRow::get_by_ids(conn, &ids, &subscription.tenant_id).await)?
        .into_iter()
        .map(|row| TryInto::<BillableMetric>::try_into(row).map(|metric| scopes.apply(metric)))
        .collect()
}

/// The seats each slot fee bills from the day an active transaction of its managed quantity
/// changed them, the day's last counting: one of no seats sets the count (first at its instant),
/// the others add theirs, as the ledger's reads do. Fees counting one quantity share its count,
/// whatever their unit (R-137). Pending upgrades are no fact until their payment settles.
fn seat_steps(
    timezone_history: &TimezoneHistory,
    rows: &[Row],
    transactions: &[SlotTransactionRow],
) -> Vec<SeatStep> {
    let mut lineages: Vec<(ManagedQuantityId, Fee)> = rows
        .iter()
        .filter_map(|row| match row.fee() {
            SubscriptionFee::Slot {
                quantity_id: Some(quantity),
                ..
            } => Some((*quantity, row.lineage())),
            _ => None,
        })
        .collect();
    lineages.sort_by(|a, b| (a.0.as_uuid(), &a.1).cmp(&(b.0.as_uuid(), &b.1)));
    lineages.dedup();
    let mut active: Vec<&SlotTransactionRow> = transactions
        .iter()
        .filter(|t| t.status == SlotTransactionStatusEnum::Active)
        .collect();
    active.sort_by_key(|t| (t.effective_at, t.delta != 0, t.transaction_at));
    let mut counts: HashMap<ManagedQuantityId, i32> = HashMap::new();
    let mut by_day: BTreeMap<(Fee, NaiveDate), SeatStep> = BTreeMap::new();
    for transaction in active {
        let count = match counts.get(&transaction.managed_quantity_id) {
            Some(count) if transaction.delta != 0 => count + transaction.delta,
            _ => transaction.prev_active_slots + transaction.delta,
        };
        counts.insert(transaction.managed_quantity_id, count);
        let quantity = u64::try_from(count).unwrap_or(0);
        let removed = if transaction.removal_waits_for_renewal {
            u64::try_from(-transaction.delta).unwrap_or(0)
        } else {
            0
        };
        for (_, lineage) in lineages
            .iter()
            .filter(|(quantity, _)| *quantity == transaction.managed_quantity_id)
        {
            let at = timezone_history.day_of(transaction.effective_at.and_utc());
            let earlier = by_day
                .get(&(lineage.clone(), at))
                .filter(|_| transaction.delta != 0)
                .map_or(0, |step| step.removed_at_renewal);
            by_day.insert(
                (lineage.clone(), at),
                SeatStep {
                    id: transaction.id,
                    lineage: lineage.clone(),
                    at,
                    quantity,
                    removed_at_renewal: earlier + removed,
                },
            );
        }
    }
    by_day.into_values().collect()
}

/// The coupons discounting invoices: from their date, for their invoices; a credit coupon pays
/// through the wallet and a removed one discounts nothing.
async fn coupons(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<CouponFact>> {
    let rows = db(
        diesel_models::applied_coupons::AppliedCouponDetailedRow::list_by_subscription_id(
            conn,
            &subscription_id,
        )
        .await,
    )?;
    let mut coupons = Vec::new();
    for row in rows {
        let from = row.applied_coupon.effective_from;
        let applied: AppliedCouponDetailed = row.try_into()?;
        if applied.coupon.is_credit() || !applied.applied_coupon.is_active {
            continue;
        }
        coupons.push(CouponFact {
            id: applied.applied_coupon.id,
            from,
            invoices: applied
                .coupon
                .recurring_value
                .map(|n| u32::try_from(n).unwrap_or(0)),
            until: applied.lasts_until(),
        });
    }
    Ok(coupons)
}

/// The dated minimums. The core names one product per scope: a minimum over several products is
/// read under its first, its commitment never compared before billing read the facts (R-022,
/// OQ17).
async fn minimums(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<MinimumFact>> {
    let rows = db(SubscriptionAdjustmentRow::list_minimum_facts(conn, subscription_id).await)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut products: HashMap<NaiveDate, Vec<ProductId>> = HashMap::new();
    for scope in db(
        SubscriptionAdjustmentComponentRow::list_minimum_fact_scopes(conn, subscription_id).await,
    )? {
        products
            .entry(scope.effective_from)
            .or_default()
            .push(scope.product_id);
    }
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let scope = if row.includes_all_components {
                MinimumScope::AllComponents
            } else {
                MinimumScope::Product(products.get(&row.effective_from)?.iter().min().copied()?)
            };
            Some(MinimumFact {
                // A minimum is keyed by its date: one per kind starts on a day.
                id: Uuid::from_u128(u128::from(
                    row.effective_from.num_days_from_ce().unsigned_abs(),
                )),
                from: row.effective_from,
                to: row.effective_to,
                amount: row.amount_subunit,
                scope,
            })
        })
        .collect())
}
