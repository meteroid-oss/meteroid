//! Home's next 30 days, today included: the committed fees scheduled to bill each day, the
//! renewals, endings, plan changes, trials converting, commitments lapsing and discounts ending.
//! Everything is read in a few queries over the tenant and decided here, in the reporting
//! currency at today's rates.
use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Days, NaiveDate};
use common_domain::ids::{BaseId, CustomerId, ManagedQuantityId, SubscriptionId, TenantId};
use common_domain::timezone::Timezone;
use common_domain::timezone_history::TimezoneHistory;
use common_utils::decimals::ToSubunit;
use diesel_models::query::home_outlook as query;
use diesel_models::query::home_outlook::OutlookSubscriptionRow;
use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
use diesel_models::subscription_components::SubscriptionComponentRow;
use diesel_models::subscription_facts::SubscriptionPlanWindowRow;
use error_stack::Report;
use rust_decimal::Decimal;

use crate::repositories::SubscriptionInterface;
use crate::repositories::TenantInterface;
use crate::repositories::subscriptions::slots::name_seat_quantities;
use crate::repositories::subscriptions::{each_row_on, load_subscription_minimum_on};
use crate::services::ServicesEdge;
use crate::services::fx::reporting_fx;
use crate::services::renewals::list_upcoming;
use crate::services::subscriptions::plan_change::{
    at_live_count, held_seat_quantities, seats_after_change,
};
use crate::services::subscriptions::utils::{calculate_mrr, fee_period_total_cents, monthly_share};
use crate::store::PgConn;
use meteroid_domain::StoreResult;
use meteroid_domain::constants::Currencies;
use meteroid_domain::coupons::{CouponDiscount, CouponDuration};
use meteroid_domain::enums::{BillingPeriodEnum, BillingType, SubscriptionFeeBillingPeriod};
use meteroid_domain::errors::StoreError;
use meteroid_domain::fx::FxTable;
use meteroid_domain::home_outlook::{
    BillingTimeline, HomeOutlook, OUTLOOK_DAYS, OutlookCommitments, OutlookDay,
    OutlookDiscountsEnding, OutlookEnding, OutlookPlanChanges, OutlookRenewals, OutlookRow,
    OutlookTrialsConverting, PlanWindowGrid, ScheduledInvoicing, SeatChange, seats_at,
    top_customers,
};
use meteroid_domain::home_rows::HomeRows;
use meteroid_domain::renewals::{Renewal, RenewalMode};
use meteroid_domain::scheduled_events::{ScheduledEvent, ScheduledEventData};
use meteroid_domain::subscription_add_ons::SubscriptionAddOn;
use meteroid_domain::subscription_components::{SubscriptionComponent, SubscriptionFee};
use meteroid_domain::subscription_coupons::AppliedCouponDetailed;
use meteroid_domain::trials::{TrialEnd, TrialOutcome};

/// Customers listed beside a row.
const LISTED_CUSTOMERS: usize = 3;

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::<Report<StoreError>>::into)
}

fn days(from: NaiveDate, to: NaiveDate) -> impl Iterator<Item = NaiveDate> {
    from.iter_days().take_while(move |day| *day <= to)
}

impl ServicesEdge {
    /// The outlook from today, of `rows` only; `period_sources`: renewals not dated by a contract
    /// term are counted (the retention gate, as the renewals list decides it).
    pub async fn home_outlook(
        &self,
        tenant_id: TenantId,
        rows: &HomeRows<OutlookRow>,
        period_sources: bool,
    ) -> StoreResult<HomeOutlook> {
        let now = common_clock::now();
        let today = Timezone::UTC.day_of(now);
        let to = today + Days::new(OUTLOOK_DAYS - 1);
        let mut outlook = HomeOutlook {
            currency: String::new(),
            from: today,
            to,
            invoicing: None,
            renewals: None,
            ending: None,
            plan_changes: None,
            trials_converting: None,
            commitments: None,
            discounts_ending: None,
        };
        if rows.is_empty() {
            let currency = self
                .store
                .get_reporting_currency_by_tenant_id(tenant_id)
                .await?;
            outlook.currency = currency.code.to_string();
            return Ok(outlook);
        }

        let mut reporting = Reporting::new(reporting_fx(&self.store, tenant_id, today).await?);
        outlook.currency = reporting.fx.target().to_string();
        let upcoming = if rows.any(&[OutlookRow::Renewals, OutlookRow::Ending]) {
            let mut upcoming = list_upcoming(
                &self.store,
                tenant_id,
                (OUTLOOK_DAYS - 1) as u32,
                now,
                period_sources,
            )
            .await?;
            // Each renewal is resolved on its customer's day; the outlook ends on its own last day.
            upcoming.retain(|renewal| renewal.date <= to);
            upcoming
        } else {
            Vec::new()
        };

        let mut conn = self.store.get_conn().await?;
        let loaded = if rows.any(&[
            OutlookRow::Invoicing,
            OutlookRow::TrialsConverting,
            OutlookRow::PlanChanges,
            OutlookRow::DiscountsEnding,
        ]) {
            Some(Loaded::load(&mut conn, tenant_id, today, to).await?)
        } else {
            None
        };
        let loaded_for = |row: OutlookRow| loaded.as_ref().filter(|_| rows.contains(row));

        if let Some(loaded) = loaded_for(OutlookRow::Invoicing) {
            outlook.invoicing = Some(loaded.invoicing(today, to, &mut reporting));
        }
        if let Some(loaded) = loaded_for(OutlookRow::TrialsConverting) {
            outlook.trials_converting = Some(loaded.trials_converting(today, to, &mut reporting));
        }
        if rows.contains(OutlookRow::Ending) {
            outlook.ending = Some(ending(&upcoming, &mut reporting));
        }
        if rows.contains(OutlookRow::Renewals) {
            outlook.renewals =
                Some(renewing(&mut conn, tenant_id, today, &upcoming, &mut reporting).await?);
        }
        if let Some(loaded) = loaded_for(OutlookRow::PlanChanges) {
            outlook.plan_changes = Some(
                self.plan_changes(&mut conn, tenant_id, today, to, loaded, &mut reporting)
                    .await?,
            );
        }
        if rows.contains(OutlookRow::Commitments) {
            outlook.commitments =
                Some(commitments(&mut conn, tenant_id, today, to, &mut reporting).await?);
        }
        if let Some(loaded) = loaded_for(OutlookRow::DiscountsEnding) {
            outlook.discounts_ending = Some(
                loaded
                    .discounts_ending(&mut conn, tenant_id, today, to, &mut reporting)
                    .await?,
            );
        }
        Ok(outlook)
    }

    /// The pending plan changes, the latest of each subscription: its MRR once applied less its
    /// MRR before, as applying it states it.
    async fn plan_changes(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        today: NaiveDate,
        to: NaiveDate,
        loaded: &Loaded,
        reporting: &mut Reporting,
    ) -> StoreResult<OutlookPlanChanges> {
        // A day of any zone lies within the UTC day before and after it; each change is then kept
        // on its customer's day.
        let rows = db(query::list_plan_changes(
            conn,
            tenant_id,
            Timezone::UTC.start_of(today - Days::new(1)).naive_utc(),
            Timezone::UTC.start_of(to + Days::new(2)).naive_utc(),
        )
        .await)?;
        let mut latest: BTreeMap<SubscriptionId, ScheduledEvent> = BTreeMap::new();
        for row in rows {
            let event = match ScheduledEvent::try_from(row) {
                Ok(event) => event,
                Err(error) => {
                    log::warn!("A plan change left out of the outlook does not read: {error:?}");
                    continue;
                }
            };
            let on_its_day = loaded
                .subscriptions
                .get(&event.subscription_id)
                .map(|live| live.calendar.day_of(event.scheduled_time.and_utc()))
                .is_some_and(|day| (today..=to).contains(&day));
            if !on_its_day {
                continue;
            }
            let later = latest
                .get(&event.subscription_id)
                .is_none_or(|kept| kept.scheduled_time < event.scheduled_time);
            if later {
                latest.insert(event.subscription_id, event);
            }
        }

        let mut out = OutlookPlanChanges::default();
        for (subscription_id, event) in latest {
            let Some(live) = loaded.subscriptions.get(&subscription_id) else {
                continue;
            };
            out.subscriptions += 1;
            match self
                .mrr_change(conn, tenant_id, today, live, loaded, &event)
                .await
            {
                Ok(change) => {
                    if let Some(change) = reporting.convert(change, &live.row.currency) {
                        out.mrr_change += change;
                    }
                }
                Err(error) => log::warn!(
                    "The MRR change of plan change {} is left out of the outlook: {error:?}",
                    event.id
                ),
            }
        }
        Ok(out)
    }

    async fn mrr_change(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        today: NaiveDate,
        live: &Live,
        loaded: &Loaded,
        event: &ScheduledEvent,
    ) -> StoreResult<i64> {
        let subscription_id = live.row.id;
        let on = live.calendar.day_of(event.scheduled_time.and_utc());
        let before_day = today.min(on.pred_opt().unwrap_or(on));

        let mut before = self
            .store
            .get_subscription_details_minimal_with_conn(conn, tenant_id, subscription_id)
            .await?;
        let mut after = before.clone();
        before.price_components = loaded.components_on(subscription_id, before_day);
        before.add_ons = loaded.add_ons_on(subscription_id, before_day);
        before.minimum = load_subscription_minimum_on(conn, subscription_id, before_day).await?;
        after.price_components = loaded.components_on(subscription_id, on);
        after.add_ons = loaded.add_ons_on(subscription_id, on);
        after.minimum = load_subscription_minimum_on(conn, subscription_id, on).await?;
        if let Some(window) = live.window_on(on) {
            after.subscription.period = BillingPeriodEnum::from(window.cadence.clone());
            after.subscription.plan_version_id = window.plan_version_id;
        }
        let seats_after = match &event.event_data {
            ScheduledEventData::ApplyPlanChange {
                component_mappings, ..
            } => seats_after_change(
                &before.subscription.timezone_history,
                component_mappings,
                &held_seat_quantities(&before),
                on,
            ),
            _ => HashMap::new(),
        };
        let mrr_after = self
            .services
            .mrr_after_change(conn, &before, &after, on, seats_after)
            .await?;
        Ok(mrr_after - before.subscription.mrr_cents as i64)
    }
}

/// Today's rates into the reporting currency; a currency without one is left out, logged once.
struct Reporting {
    fx: FxTable,
    missing: HashSet<String>,
}

impl Reporting {
    fn new(fx: FxTable) -> Self {
        Reporting {
            fx,
            missing: HashSet::new(),
        }
    }

    fn convert(&mut self, amount: i64, currency: &str) -> Option<i64> {
        let converted = self.fx.convert(amount, currency);
        if converted.is_none() && self.missing.insert(currency.to_string()) {
            log::warn!(
                "No FX rate from {currency} to {}: its amounts are left out of the outlook",
                self.fx.target()
            );
        }
        converted
    }
}

/// A subscription that still bills, and where its fees bill.
struct Live {
    row: OutlookSubscriptionRow,
    precision: u8,
    /// None: it bills nothing (a start not settled, a trial awaiting a decision).
    timeline: Option<BillingTimeline>,
    /// Its cancellation or end date, the earlier.
    end: Option<NaiveDate>,
    windows: Vec<SubscriptionPlanWindowRow>,
    /// Its customer's calendar, which its periods, end and seat counts follow.
    calendar: TimezoneHistory,
}

impl Live {
    fn new(
        row: OutlookSubscriptionRow,
        windows: Vec<SubscriptionPlanWindowRow>,
    ) -> StoreResult<Self> {
        let calendar = db(row.timezone_history())?;
        let precision = Currencies::resolve_currency_precision(&row.currency).unwrap_or(2);
        let free_trial_until = row.trial_until.filter(|_| row.trial_free == Some(true));
        let billing_start =
            free_trial_until.map_or(row.start_date, |until| until.max(row.start_date));
        let outcome = row.trial_outcome.as_deref().and_then(TrialOutcome::parse);
        let awaits_decision = free_trial_until.is_some()
            && row.trial_end_action.as_deref().map(TrialEnd::parse) == Some(TrialEnd::Manual)
            && outcome != Some(TrialOutcome::Converted);
        let unsettled = row.status == "PENDING_ACTIVATION" && !row.start_settled;
        let timeline = (!awaits_decision && !unsettled).then(|| {
            BillingTimeline::new(
                billing_start,
                free_trial_until.is_some_and(|until| until > row.start_date),
                u32::try_from(row.billing_day_anchor).unwrap_or(1),
                windows
                    .iter()
                    .map(|window| PlanWindowGrid {
                        from: window.from_date,
                        origin: window.cadence_origin,
                        cadence: BillingPeriodEnum::from(window.cadence.clone()).as_months(),
                    })
                    .collect(),
            )
        });
        let end = [row.cancel_at, row.complete_at]
            .into_iter()
            .flatten()
            .map(|at| calendar.day_of(at.and_utc()))
            .min();
        Ok(Live {
            row,
            precision,
            timeline,
            end,
            windows,
            calendar,
        })
    }

    /// The plan window in force on `on`.
    fn window_on(&self, on: NaiveDate) -> Option<&SubscriptionPlanWindowRow> {
        self.windows
            .iter()
            .filter(|window| window.from_date <= on)
            .max_by_key(|window| window.from_date)
    }

    /// Its period invoices from `from` to `to`, today's left out once written.
    fn invoice_dates(&self, today: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
        let Some(timeline) = &self.timeline else {
            return Vec::new();
        };
        timeline
            .invoice_dates(today, to, self.end)
            .into_iter()
            .filter(|day| !(*day == today && self.row.invoiced_today))
            .collect()
    }

    /// Its MRR once its first paid period books what its creation recorded.
    fn mrr_once_booked(&self) -> i64 {
        self.row.mrr_cents + self.row.unbooked_created_mrr
    }
}

/// When a committed fee is due: at the start of its period, or at its end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Due {
    Advance,
    Arrears,
}

/// A fee row in force at some day of the outlook.
struct Fee {
    from: NaiveDate,
    to: Option<NaiveDate>,
    /// Where the run of rows of its lineage billing alike started: the grid is that day's.
    run_start: NaiveDate,
    period: SubscriptionFeeBillingPeriod,
    fee: SubscriptionFee,
    /// An add-on's instances.
    quantity: i64,
}

impl Fee {
    fn in_force(&self, on: NaiveDate) -> bool {
        self.from <= on && self.to.is_none_or(|to| on < to)
    }

    /// Committed fees only: usage, one-time fees and credit granted once bill nothing ahead.
    fn due(&self) -> Option<Due> {
        if self.period == SubscriptionFeeBillingPeriod::OneTime {
            return None;
        }
        match &self.fee {
            SubscriptionFee::Recurring {
                billing_type: BillingType::Arrears,
                ..
            } => Some(Due::Arrears),
            SubscriptionFee::Recurring { .. }
            | SubscriptionFee::Rate { .. }
            | SubscriptionFee::Slot { .. }
            | SubscriptionFee::Capacity { .. }
            | SubscriptionFee::Credit { once: false, .. } => Some(Due::Advance),
            SubscriptionFee::Credit { once: true, .. }
            | SubscriptionFee::OneTime { .. }
            | SubscriptionFee::Usage { .. } => None,
        }
    }
}

/// Everything the outlook reads of the tenant's subscriptions that still bill.
struct Loaded {
    subscriptions: BTreeMap<SubscriptionId, Live>,
    /// The rows in force at some day from the day before today to the outlook's end, read on
    /// their prices.
    components: HashMap<SubscriptionId, Vec<SubscriptionComponent>>,
    add_ons: HashMap<SubscriptionId, Vec<SubscriptionAddOn>>,
    run_starts: HashMap<uuid::Uuid, NaiveDate>,
    seats: HashMap<(SubscriptionId, ManagedQuantityId), Vec<SeatChange>>,
}

impl Loaded {
    async fn load(
        conn: &mut PgConn,
        tenant_id: TenantId,
        today: NaiveDate,
        to: NaiveDate,
    ) -> StoreResult<Self> {
        let rows = db(query::list_subscriptions(conn, tenant_id, today).await)?;
        let mut windows: HashMap<SubscriptionId, Vec<SubscriptionPlanWindowRow>> = HashMap::new();
        for window in db(query::list_plan_windows(conn, tenant_id).await)? {
            windows
                .entry(window.subscription_id)
                .or_default()
                .push(window);
        }
        let subscriptions: BTreeMap<SubscriptionId, Live> = rows
            .into_iter()
            .map(|row| {
                let windows = windows.remove(&row.id).unwrap_or_default();
                Ok((row.id, Live::new(row, windows)?))
            })
            .collect::<StoreResult<_>>()?;

        let component_rows = db(query::list_components(conn, tenant_id).await)?;
        let add_on_rows = db(query::list_add_ons(conn, tenant_id).await)?;
        let run_starts = run_starts(&component_rows, &add_on_rows);
        let near = |from: NaiveDate, until: Option<NaiveDate>| {
            from <= to && until.is_none_or(|until| until >= today)
        };
        let component_rows: Vec<SubscriptionComponentRow> = component_rows
            .into_iter()
            .filter(|row| near(row.effective_from, row.effective_to))
            .collect();
        let add_on_rows: Vec<SubscriptionAddOnRow> = add_on_rows
            .into_iter()
            .filter(|row| near(row.effective_from, row.effective_to))
            .collect();
        let (mut components, mut add_ons) =
            resolve(conn, tenant_id, component_rows, add_on_rows, today, to).await?;
        name_seat_quantities(
            conn,
            tenant_id,
            components
                .iter_mut()
                .map(|c| &mut c.fee)
                .chain(add_ons.iter_mut().map(|a| &mut a.fee))
                .collect(),
        )
        .await?;

        let mut by_subscription: HashMap<SubscriptionId, Vec<SubscriptionComponent>> =
            HashMap::new();
        for component in components {
            by_subscription
                .entry(component.subscription_id)
                .or_default()
                .push(component);
        }
        let mut add_ons_by_subscription: HashMap<SubscriptionId, Vec<SubscriptionAddOn>> =
            HashMap::new();
        for add_on in add_ons {
            add_ons_by_subscription
                .entry(add_on.subscription_id)
                .or_default()
                .push(add_on);
        }

        let mut seats: HashMap<(SubscriptionId, ManagedQuantityId), Vec<SeatChange>> =
            HashMap::new();
        let horizon = Timezone::UTC.start_of(to + Days::new(1)).naive_utc();
        for row in db(query::list_seat_transactions(conn, tenant_id, horizon).await)? {
            seats
                .entry((row.subscription_id, row.managed_quantity_id))
                .or_default()
                .push(SeatChange {
                    effective_at: row.effective_at,
                    recorded_at: row.transaction_at,
                    delta: row.delta,
                    prev_active_slots: row.prev_active_slots,
                });
        }

        Ok(Loaded {
            subscriptions,
            components: by_subscription,
            add_ons: add_ons_by_subscription,
            run_starts,
            seats,
        })
    }

    fn components_on(
        &self,
        subscription_id: SubscriptionId,
        on: NaiveDate,
    ) -> Vec<SubscriptionComponent> {
        self.components
            .get(&subscription_id)
            .map(|rows| {
                rows.iter()
                    .filter(|c| c.effective_from <= on && c.effective_to.is_none_or(|to| on < to))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn add_ons_on(&self, subscription_id: SubscriptionId, on: NaiveDate) -> Vec<SubscriptionAddOn> {
        self.add_ons
            .get(&subscription_id)
            .map(|rows| {
                rows.iter()
                    .filter(|a| a.effective_from <= on && a.effective_to.is_none_or(|to| on < to))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn fees_of(&self, subscription_id: SubscriptionId) -> Vec<Fee> {
        let run_start =
            |id: uuid::Uuid, from: NaiveDate| self.run_starts.get(&id).copied().unwrap_or(from);
        let components = self
            .components
            .get(&subscription_id)
            .into_iter()
            .flatten()
            .map(|c| Fee {
                from: c.effective_from,
                to: c.effective_to,
                run_start: run_start(c.id.as_uuid(), c.effective_from),
                period: c.period,
                fee: c.fee.clone(),
                quantity: 1,
            });
        let add_ons = self
            .add_ons
            .get(&subscription_id)
            .into_iter()
            .flatten()
            .map(|a| Fee {
                from: a.effective_from,
                to: a.effective_to,
                run_start: run_start(a.id.as_uuid(), a.effective_from),
                period: a.period,
                fee: a.fee.clone(),
                quantity: i64::from(a.quantity.max(0)),
            });
        components.chain(add_ons).collect()
    }

    /// What `fee` bills for one of its periods on `day`, at the seats its quantity holds then.
    fn period_total(&self, live: &Live, fee: &Fee, day: NaiveDate) -> i64 {
        let mut charged = fee.fee.clone();
        if let Some(quantity) = charged.seat_quantity()
            && let Some(changes) = self.seats.get(&(live.row.id, quantity))
            && let Some(count) = seats_at(changes, live.calendar.start_of(day).naive_utc())
        {
            let count = u32::try_from(count.max(0)).unwrap_or(u32::MAX);
            at_live_count(&mut charged, &HashMap::from([(quantity, count)]));
        }
        fee_period_total_cents(&charged, live.precision) * fee.quantity
    }

    /// Each subscription's committed fees on the days they are due: an advance fee on each start
    /// of its period, an arrears fee on each end, on the fee's own grid.
    fn invoicing(
        &self,
        today: NaiveDate,
        to: NaiveDate,
        reporting: &mut Reporting,
    ) -> ScheduledInvoicing {
        #[derive(Default)]
        struct DayTotal {
            amount: i64,
            subscriptions: HashSet<SubscriptionId>,
            customers: HashMap<CustomerId, (String, i64)>,
        }
        let mut totals: BTreeMap<NaiveDate, DayTotal> = BTreeMap::new();

        for live in self.subscriptions.values() {
            let Some(timeline) = &live.timeline else {
                continue;
            };
            let billing_start = timeline.billing_start();
            let mut due: BTreeMap<NaiveDate, i64> = BTreeMap::new();
            for fee in self.fees_of(live.row.id) {
                let Some(when) = fee.due() else {
                    continue;
                };
                let months = u32::try_from(fee.period.as_months()).unwrap_or(1).max(1);
                let Some(grid) = timeline.fee_grid(fee.run_start, months) else {
                    continue;
                };
                for day in days(today, to) {
                    if day == today && live.row.invoiced_today {
                        continue;
                    }
                    let billed = match when {
                        Due::Advance => {
                            day >= billing_start
                                && live.end.is_none_or(|end| day < end)
                                && fee.in_force(day)
                        }
                        Due::Arrears => {
                            day > billing_start
                                && live.end.is_none_or(|end| day <= end)
                                && day.pred_opt().is_some_and(|last| fee.in_force(last))
                        }
                    };
                    if !billed || !grid.is_boundary(day) {
                        continue;
                    }
                    let amount = self.period_total(live, &fee, day);
                    if amount != 0 {
                        *due.entry(day).or_default() += amount;
                    }
                }
            }
            for (day, amount) in due {
                let Some(amount) = reporting.convert(amount, &live.row.currency) else {
                    continue;
                };
                let total = totals.entry(day).or_default();
                total.amount += amount;
                total.subscriptions.insert(live.row.id);
                total
                    .customers
                    .entry(live.row.customer_id)
                    .or_insert_with(|| (live.row.customer_name.clone(), 0))
                    .1 += amount;
            }
        }

        let days: Vec<OutlookDay> = days(today, to)
            .map(|date| match totals.remove(&date) {
                Some(total) => OutlookDay {
                    date,
                    amount: total.amount,
                    subscriptions: total.subscriptions.len() as i64,
                    top_customer: top_customers(total.customers, 1).into_iter().next(),
                },
                None => OutlookDay {
                    date,
                    amount: 0,
                    subscriptions: 0,
                    top_customer: None,
                },
            })
            .collect();
        ScheduledInvoicing {
            total: days.iter().map(|day| day.amount).sum(),
            days,
        }
    }

    /// The running trials converting at their end within the outlook, at the MRR their first
    /// paid period books.
    fn trials_converting(
        &self,
        today: NaiveDate,
        to: NaiveDate,
        reporting: &mut Reporting,
    ) -> OutlookTrialsConverting {
        let mut out = OutlookTrialsConverting::default();
        for live in self.subscriptions.values() {
            let row = &live.row;
            let converting = row
                .trial_until
                .is_some_and(|until| until >= today && until <= to)
                && row.trial_outcome.is_none()
                && row.trial_end_action.as_deref().map(TrialEnd::parse) == Some(TrialEnd::Convert);
            if !converting {
                continue;
            }
            out.subscriptions += 1;
            if let Some(mrr) = reporting.convert(live.mrr_once_booked(), &row.currency) {
                out.mrr += mrr;
            }
        }
        out
    }

    /// The subscriptions whose coupons stop discounting within the outlook, and the monthly
    /// discount they stop.
    async fn discounts_ending(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        today: NaiveDate,
        to: NaiveDate,
        reporting: &mut Reporting,
    ) -> StoreResult<OutlookDiscountsEnding> {
        let rows = db(query::list_applied_coupons(conn, tenant_id).await)?;
        let mut subscriptions: HashSet<SubscriptionId> = HashSet::new();
        let mut out = OutlookDiscountsEnding::default();
        for row in rows {
            let coupon: AppliedCouponDetailed = match row.try_into() {
                Ok(coupon) => coupon,
                // A code giving an offer is never applied as a discount.
                Err(_) => continue,
            };
            if !coupon.is_invoice_applicable() {
                continue;
            }
            let Some(live) = self
                .subscriptions
                .get(&coupon.applied_coupon.subscription_id)
            else {
                continue;
            };
            let Some(ends_on) = discount_end(&coupon, live, today, to) else {
                continue;
            };
            if ends_on < today || ends_on > to {
                continue;
            }
            subscriptions.insert(live.row.id);
            if let Some(increase) = self.monthly_discount(&coupon, live, today, reporting) {
                out.mrr_increase += increase;
            }
        }
        out.subscriptions = subscriptions.len() as i64;
        Ok(out)
    }

    /// What the coupon takes off a month, in the reporting currency: its share of the MRR it
    /// discounts, or its fixed amount per invoice spread over the subscription's period.
    fn monthly_discount(
        &self,
        coupon: &AppliedCouponDetailed,
        live: &Live,
        today: NaiveDate,
        reporting: &mut Reporting,
    ) -> Option<i64> {
        match coupon.coupon.discount.as_ref()? {
            CouponDiscount::Percentage(percentage) => {
                let scope = &coupon.coupon.add_on_ids;
                let base = if scope.is_empty() {
                    live.mrr_once_booked()
                } else {
                    self.add_ons_on(live.row.id, today)
                        .iter()
                        .filter(|a| scope.contains(&a.add_on_id))
                        .map(|a| {
                            calculate_mrr(&a.fee, &a.period, live.precision)
                                * i64::from(a.quantity.max(0))
                        })
                        .sum()
                };
                let monthly = meteroid_tax::round_to_minor(
                    Decimal::from(base) * *percentage / Decimal::ONE_HUNDRED,
                );
                reporting.convert(monthly, &live.row.currency)
            }
            CouponDiscount::Fixed { currency, amount } => {
                let precision = Currencies::resolve_currency_precision(currency).unwrap_or(2);
                let per_invoice = amount.to_subunit_opt(precision)?;
                let monthly = monthly_share(per_invoice, period_months(&live.row.period));
                reporting.convert(monthly, currency)
            }
            CouponDiscount::Credit { .. } => None,
        }
    }
}

/// Reads the rows on today's prices; a row priced from a later day (a price lineage starting
/// within the outlook) on the outlook's last day's.
async fn resolve(
    conn: &mut PgConn,
    tenant_id: TenantId,
    component_rows: Vec<SubscriptionComponentRow>,
    add_on_rows: Vec<SubscriptionAddOnRow>,
    today: NaiveDate,
    to: NaiveDate,
) -> StoreResult<(Vec<SubscriptionComponent>, Vec<SubscriptionAddOn>)> {
    let mut components = Vec::with_capacity(component_rows.len());
    let mut add_ons = Vec::with_capacity(add_on_rows.len());
    let (read_components, read_add_ons) = each_row_on(
        conn,
        tenant_id,
        component_rows.clone(),
        add_on_rows.clone(),
        today,
    )
    .await?;
    let mut later_components = Vec::new();
    for (read, row) in read_components.into_iter().zip(component_rows) {
        match read {
            Ok(component) => components.push(component),
            Err(_) => later_components.push(row),
        }
    }
    let mut later_add_ons = Vec::new();
    for (read, row) in read_add_ons.into_iter().zip(add_on_rows) {
        match read {
            Ok(add_on) => add_ons.push(add_on),
            Err(_) => later_add_ons.push(row),
        }
    }
    if later_components.is_empty() && later_add_ons.is_empty() {
        return Ok((components, add_ons));
    }
    let (read_components, read_add_ons) = each_row_on(
        conn,
        tenant_id,
        later_components.clone(),
        later_add_ons.clone(),
        to,
    )
    .await?;
    for (read, row) in read_components.into_iter().zip(later_components) {
        match read {
            Ok(component) => components.push(component),
            Err(error) => log::warn!(
                "Component {} of subscription {} is left out of the outlook: {error:?}",
                row.id,
                row.subscription_id
            ),
        }
    }
    for (read, row) in read_add_ons.into_iter().zip(later_add_ons) {
        match read {
            Ok(add_on) => add_ons.push(add_on),
            Err(error) => log::warn!(
                "Add-on {} of subscription {} is left out of the outlook: {error:?}",
                row.id,
                row.subscription_id
            ),
        }
    }
    Ok((components, add_ons))
}

/// Where each row's run starts: consecutive rows of a lineage of the same period bill as one run,
/// on the grid of the plan window the run started in (R-084).
fn run_starts(
    components: &[SubscriptionComponentRow],
    add_ons: &[SubscriptionAddOnRow],
) -> HashMap<uuid::Uuid, NaiveDate> {
    struct Link {
        id: uuid::Uuid,
        from: NaiveDate,
        to: Option<NaiveDate>,
        period: SubscriptionFeeBillingPeriod,
    }
    let mut lineages: HashMap<uuid::Uuid, Vec<Link>> = HashMap::new();
    for row in components {
        lineages
            .entry(row.lineage_id.unwrap_or(row.id).as_uuid())
            .or_default()
            .push(Link {
                id: row.id.as_uuid(),
                from: row.effective_from,
                to: row.effective_to,
                period: SubscriptionFeeBillingPeriod::from(row.period.clone()),
            });
    }
    for row in add_ons {
        lineages
            .entry(row.lineage_id.unwrap_or(row.id).as_uuid())
            .or_default()
            .push(Link {
                id: row.id.as_uuid(),
                from: row.effective_from,
                to: row.effective_to,
                period: SubscriptionFeeBillingPeriod::from(row.period.clone()),
            });
    }
    let mut starts = HashMap::new();
    for (_, mut links) in lineages {
        links.sort_by_key(|link| link.from);
        let mut previous: Option<(&Link, NaiveDate)> = None;
        for link in &links {
            let start = match previous {
                Some((last, start)) if last.to == Some(link.from) && last.period == link.period => {
                    start
                }
                _ => link.from,
            };
            starts.insert(link.id, start);
            previous = Some((link, start));
        }
    }
    starts
}

/// The day the coupon stops discounting: its months' or phase's end, the day its subscription
/// left its plans, or the invoice after the last one its count of invoices discounts.
fn discount_end(
    coupon: &AppliedCouponDetailed,
    live: &Live,
    today: NaiveDate,
    to: NaiveDate,
) -> Option<NaiveDate> {
    let by_date = coupon.discount_ends_on();
    let by_invoices = match coupon.coupon.duration() {
        CouponDuration::Invoices(invoices) => {
            let used = i64::from(coupon.applied_coupon.applied_count.unwrap_or(0));
            usize::try_from(i64::from(invoices) - used)
                .ok()
                .and_then(|left| live.invoice_dates(today, to).get(left).copied())
        }
        CouponDuration::Forever | CouponDuration::Months(_) => None,
    };
    [by_date, by_invoices].into_iter().flatten().min()
}

fn period_months(period: &str) -> i64 {
    match period {
        "QUARTERLY" => 3,
        "SEMIANNUAL" => 6,
        "ANNUAL" => 12,
        _ => 1,
    }
}

/// Renewals ending without renewing: fixed terms and end dates, cancellations aside.
fn ending(renewals: &[Renewal], reporting: &mut Reporting) -> OutlookEnding {
    let mut out = OutlookEnding::default();
    let mut customers: HashMap<CustomerId, (String, i64)> = HashMap::new();
    for renewal in renewals.iter().filter(|r| r.mode == RenewalMode::Ending) {
        out.subscriptions += 1;
        let Some(mrr) = reporting.convert(renewal.mrr_cents, &renewal.currency) else {
            continue;
        };
        out.mrr += mrr;
        customers
            .entry(renewal.customer_id)
            .or_insert_with(|| (renewal.customer_name.clone(), 0))
            .1 += mrr;
    }
    out.customers = top_customers(customers, LISTED_CUSTOMERS);
    out
}

/// Renewals renewing, their ARR, and those whose price changes at or before the renewal.
async fn renewing(
    conn: &mut PgConn,
    tenant_id: TenantId,
    today: NaiveDate,
    renewals: &[Renewal],
    reporting: &mut Reporting,
) -> StoreResult<OutlookRenewals> {
    let renewing: Vec<&Renewal> = renewals
        .iter()
        .filter(|r| r.mode == RenewalMode::Renewing)
        .collect();
    let ids: Vec<SubscriptionId> = renewing.iter().map(|r| r.subscription_id).collect();
    let changes: HashMap<SubscriptionId, query::OutlookPriceChangeRow> =
        db(query::list_price_changes(conn, tenant_id, &ids, today).await)?
            .into_iter()
            .map(|row| (row.subscription_id, row))
            .collect();
    let mut out = OutlookRenewals::default();
    for renewal in renewing {
        out.subscriptions += 1;
        if let Some(arr) = reporting.convert(renewal.mrr_cents * 12, &renewal.currency) {
            out.arr += arr;
        }
        let changes_price = changes.get(&renewal.subscription_id).is_some_and(|change| {
            change.term_changes_price || change.rollout_on.is_some_and(|on| on <= renewal.date)
        });
        if changes_price {
            out.with_price_change += 1;
        }
    }
    Ok(out)
}

/// Paid credit lapsing with value left, and minimums ending. A grant in credit units is valued at
/// what it was paid, in proportion to what is left of it.
async fn commitments(
    conn: &mut PgConn,
    tenant_id: TenantId,
    today: NaiveDate,
    to: NaiveDate,
    reporting: &mut Reporting,
) -> StoreResult<OutlookCommitments> {
    let grants = db(query::list_lapsing_grants(
        conn,
        tenant_id,
        Timezone::UTC.start_of(today),
        Timezone::UTC.start_of(to + Days::new(1)),
    )
    .await)?;
    let mut out = OutlookCommitments::default();
    let mut customers: HashMap<CustomerId, (String, i64)> = HashMap::new();
    for grant in grants {
        let (granted, remaining, currency) = if grant.in_credit_units {
            let (Some(cost), Some(currency)) = (grant.cost_minor, grant.cost_currency.as_deref())
            else {
                log::warn!(
                    "Credit grant {} in credit units has no cost: left out of the outlook",
                    grant.id
                );
                continue;
            };
            if grant.amount <= 0 {
                continue;
            }
            let remaining = meteroid_tax::round_to_minor(
                Decimal::from(cost) * Decimal::from(grant.remaining) / Decimal::from(grant.amount),
            );
            (cost, remaining, currency)
        } else {
            (
                grant.amount,
                grant.remaining,
                grant.wallet_currency.as_str(),
            )
        };
        let (Some(granted), Some(remaining)) = (
            reporting.convert(granted, currency),
            reporting.convert(remaining, currency),
        ) else {
            continue;
        };
        out.credit_grants += 1;
        out.granted += granted;
        out.remaining += remaining;
        customers
            .entry(grant.customer_id)
            .or_insert_with(|| (grant.customer_name.clone(), 0))
            .1 += remaining;
    }
    out.customers = top_customers(customers, LISTED_CUSTOMERS);
    out.minimums_ending = db(query::count_minimums_ending(conn, tenant_id, today, to).await)?;
    Ok(out)
}
