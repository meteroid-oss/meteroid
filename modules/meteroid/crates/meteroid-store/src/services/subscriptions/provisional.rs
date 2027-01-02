//! Subscriptions to a plan that bills nothing, whose currency follows their customer's
//! (ADR-0028, R-212, `subscription.currency_provisional`). Only money fixes a customer's currency.
use crate::hooks::CreditControlHooks;
use crate::repositories::plans::version_bills_nothing_tx;
use crate::services::subscriptions::currency::{SubscriptionCurrency, plan_options_of};
use crate::services::subscriptions::timeline_items::ChangeRows;
use crate::store::PgConn;
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{
    AddOnId, BaseId, CustomerId, PlanOptionId, PlanVersionId, PriceComponentId, PriceId,
    SubscriptionId, SubscriptionPriceComponentId, TenantId,
};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::customers::CustomerRow;
use diesel_models::enums::SubscriptionChangeKindEnum;
use diesel_models::lock::CustomerLock;
use diesel_models::plans::PlanRow;
use diesel_models::prices::PriceRow;
use diesel_models::subscription_changes::SubscriptionChangeRow;
use diesel_models::subscription_facts::SubscriptionPlanWindowRow;
use diesel_models::subscription_phases::{SubscriptionPhaseRow, SubscriptionTermRow};
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::{Report, bail};
use meteroid_domain::StoreResult;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::errors::StoreError;
use meteroid_domain::outbox_event::{OutboxEvent, SubscriptionEvent, SubscriptionUpdateType};
use meteroid_domain::plan_options::PlanOptionRef;
use meteroid_domain::price_components::PriceEntry;
use meteroid_domain::prices::{Price, Pricing};
use meteroid_domain::scheduled_events::{
    ComponentMapping, ResolvedAddOnInsert, ResolvedComponentInsert, ScheduledEventData,
};
use meteroid_domain::subscription_phases::{
    PhaseAddOn, PhaseComponent, PhaseTerms, SubscriptionPhase,
};
use meteroid_domain::subscriptions::Subscription;
use std::collections::HashMap;

fn normalized(currency: &str) -> String {
    currency.trim().to_ascii_uppercase()
}

fn invalid(message: String) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message))
}

/// Whether each version bills nothing (`version_bills_nothing_tx`), read once per version.
#[derive(Default)]
struct BillsNothing(HashMap<PlanVersionId, bool>);

impl BillsNothing {
    async fn of(
        &mut self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        version: PlanVersionId,
    ) -> StoreResult<bool> {
        if let Some(free) = self.0.get(&version) {
            return Ok(*free);
        }
        let free = version_bills_nothing_tx(conn, version, tenant_id).await?;
        self.0.insert(version, free);
        Ok(free)
    }
}

/// The day a plan written ahead of `subscription_id` (a phase switching plan) starts billing,
/// its rows priced in the subscription's currency already; none when no plan of its windows
/// but `current` bills.
async fn bills_ahead_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    current: PlanVersionId,
    bills_nothing: &mut BillsNothing,
) -> StoreResult<Option<NaiveDate>> {
    let windows = SubscriptionPlanWindowRow::list_by_subscription(conn, subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    for window in windows {
        if window.plan_version_id != current
            && !bills_nothing
                .of(conn, tenant_id, window.plan_version_id)
                .await?
        {
            return Ok(Some(window.from_date));
        }
    }
    Ok(None)
}

/// Why provisional `id`, on `version` and in `held`, can't move to another currency: it bills, a
/// plan written ahead of it bills in `held` (unless the change moving it rewrites what is
/// `ahead`, R-162), or a document or credit is in `held` already.
async fn refusal_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    id: SubscriptionId,
    version: PlanVersionId,
    held: &str,
    ahead: bool,
    bills_nothing: &mut BillsNothing,
) -> StoreResult<Option<String>> {
    let id62 = id.as_base62();
    if !bills_nothing.of(conn, tenant_id, version).await? {
        return Ok(Some(format!("subscription {id62} already bills in {held}")));
    }
    if ahead && let Some(from) = bills_ahead_tx(conn, tenant_id, id, version, bills_nothing).await?
    {
        return Ok(Some(format!(
            "subscription {id62} has a plan from {from} billing in {held}"
        )));
    }
    let billed = SubscriptionRow::billed_in(conn, tenant_id, id, held)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    if billed.invoice {
        return Ok(Some(format!("subscription {id62} has invoices in {held}")));
    }
    if billed.wallet {
        return Ok(Some(format!(
            "the customer holds credit in {held}, which subscription {id62} is priced in"
        )));
    }
    Ok(None)
}

/// A subscription-updated event per subscription of `ids`, their currency just written.
async fn emit_updated_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: &[SubscriptionId],
) -> StoreResult<()> {
    let mut events = Vec::with_capacity(ids.len());
    for id in ids {
        let subscription: Subscription =
            SubscriptionRow::get_subscription_by_id(conn, &tenant_id, *id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .try_into()?;
        let mut event: SubscriptionEvent = subscription.into();
        event.change_type = Some(SubscriptionUpdateType::BillingConfigurationUpdated);
        events.push(OutboxEvent::subscription_updated(event));
    }
    if events.is_empty() {
        return Ok(());
    }
    crate::repositories::entity_activity::record_outbox_events_tx(
        conn,
        tenant_id,
        &Actor::System,
        events,
    )
    .await
}

/// Where the counterpart of a price is sought: the cells of the plan charge it prices (none for
/// a charge of no plan), or the prices of its add-on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Scope {
    Component(Option<PriceComponentId>),
    AddOn(AddOnId),
}

/// What a price becomes in another currency.
enum Follow {
    /// In that currency already.
    Stays,
    /// It bills money: never re-pointed (`refusal_tx` refuses a move over money).
    Money,
    /// The catalog price it becomes.
    To(PriceId),
    /// No catalog price fits: the same price, made in that currency.
    Clone,
}

/// The prices a moved subscription's rows and pending changes name, the catalog prices each may
/// become, and those each became, so a change and the rows it wrote take the same.
#[derive(Default)]
struct Repricing {
    prices: HashMap<PriceId, PriceRow>,
    clones: HashMap<PriceId, PriceId>,
    /// Each plan charge's cells, as read, with their option.
    cells: HashMap<PriceComponentId, Vec<(PlanOptionId, PriceId)>>,
    /// Each add-on's prices, its own included.
    offered: HashMap<AddOnId, Vec<PriceId>>,
    moved: HashMap<(Scope, PriceId), PriceId>,
}

impl Repricing {
    async fn load(
        &mut self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        ids: impl IntoIterator<Item = PriceId>,
    ) -> StoreResult<()> {
        let mut missing: Vec<PriceId> = ids
            .into_iter()
            .filter(|id| !self.prices.contains_key(id))
            .collect();
        missing.sort_by_key(|id| id.as_uuid());
        missing.dedup();
        if missing.is_empty() {
            return Ok(());
        }
        for row in PriceRow::list_by_ids(conn, &missing, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
        {
            self.prices.insert(row.id, row);
        }
        Ok(())
    }

    /// Reads `prices`, and the catalog prices of `components` and `add_ons` they may become.
    async fn load_scopes(
        &mut self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        prices: Vec<PriceId>,
        components: Vec<PriceComponentId>,
        add_ons: Vec<AddOnId>,
    ) -> StoreResult<()> {
        use diesel_models::add_ons::{AddOnPriceRow, AddOnRow};
        use diesel_models::plan_component_prices::PlanComponentPriceRow;

        let mut components: Vec<PriceComponentId> = components
            .into_iter()
            .filter(|id| !self.cells.contains_key(id))
            .collect();
        components.sort_by_key(|id| id.as_uuid());
        components.dedup();
        if !components.is_empty() {
            for id in &components {
                self.cells.entry(*id).or_default();
            }
            for cell in PlanComponentPriceRow::list_by_component_ids(conn, &components)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
            {
                self.cells
                    .entry(cell.plan_component_id)
                    .or_default()
                    .push((cell.option_id, cell.price_id));
            }
        }

        let mut add_ons: Vec<AddOnId> = add_ons
            .into_iter()
            .filter(|id| !self.offered.contains_key(id))
            .collect();
        add_ons.sort_by_key(|id| id.as_uuid());
        add_ons.dedup();
        if !add_ons.is_empty() {
            let mut offered = AddOnPriceRow::list_by_add_on_ids(conn, &add_ons)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
            for add_on_id in &add_ons {
                let own = AddOnRow::get_by_id(conn, tenant_id, *add_on_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?
                    .price_id;
                let prices = offered.remove(add_on_id).unwrap_or_default();
                let prices = if prices.contains(&own) {
                    prices
                } else {
                    prices.into_iter().chain([own]).collect()
                };
                self.offered.insert(*add_on_id, prices);
            }
        }

        let candidates: Vec<PriceId> = self
            .cells
            .values()
            .flatten()
            .map(|(_, price)| *price)
            .chain(self.offered.values().flatten().copied())
            .collect();
        self.load(conn, tenant_id, prices.into_iter().chain(candidates))
            .await
    }

    fn get(&self, id: PriceId) -> StoreResult<&PriceRow> {
        self.prices.get(&id).ok_or_else(|| {
            Report::new(StoreError::ValueNotFound(format!(
                "price {} not found",
                id.as_base62()
            )))
        })
    }

    fn in_currency(&self, id: PriceId, currency: &str) -> StoreResult<bool> {
        Ok(self.get(id)?.currency.trim().eq_ignore_ascii_case(currency))
    }

    fn bills_money(&self, id: PriceId) -> StoreResult<bool> {
        let price: Price = self.get(id)?.clone().try_into()?;
        Ok(is_money(&price.pricing))
    }

    /// The catalog prices of `scope`, those of `option` first.
    fn candidates(&self, scope: Scope, option: Option<PlanOptionId>) -> Vec<PriceId> {
        match scope {
            Scope::Component(Some(component)) => {
                let mut cells = self.cells.get(&component).cloned().unwrap_or_default();
                cells.sort_by_key(|(cell_option, _)| Some(*cell_option) != option);
                cells.into_iter().map(|(_, price)| price).collect()
            }
            Scope::Component(None) => Vec::new(),
            Scope::AddOn(add_on_id) => self.offered.get(&add_on_id).cloned().unwrap_or_default(),
        }
    }

    /// Of `candidates`, the catalog price `old` becomes in `currency`: same product, cadence and
    /// unit, billing nothing (the row stays at what it was sold at), not archived.
    fn counterpart(
        &self,
        old: PriceId,
        candidates: &[PriceId],
        currency: &str,
    ) -> StoreResult<Option<PriceId>> {
        let was = self.get(old)?;
        for id in candidates {
            let Some(row) = self.prices.get(id) else {
                continue;
            };
            if row.archived_at.is_none()
                && row.effective_from.is_none()
                && row.currency.trim().eq_ignore_ascii_case(currency)
                && row.product_id == was.product_id
                && meteroid_domain::enums::BillingPeriodEnum::from(row.cadence.clone())
                    == meteroid_domain::enums::BillingPeriodEnum::from(was.cadence.clone())
                && row.credit_unit_id == was.credit_unit_id
                && !self.bills_money(*id)?
            {
                return Ok(Some(*id));
            }
        }
        Ok(None)
    }

    /// What `old`, priced in `scope` (its option's cells first), becomes in `currency`: the
    /// catalog price it became there already, else its plan's cell or its add-on's price billing
    /// nothing, else the same price made in `currency`.
    fn follows(
        &self,
        old: PriceId,
        scope: Scope,
        option: Option<PlanOptionId>,
        currency: &str,
    ) -> StoreResult<Follow> {
        if self.in_currency(old, currency)? {
            return Ok(Follow::Stays);
        }
        if self.bills_money(old)? {
            return Ok(Follow::Money);
        }
        if let Some(new) = self.moved.get(&(scope, old)) {
            return Ok(Follow::To(*new));
        }
        Ok(
            match self.counterpart(old, &self.candidates(scope, option), currency)? {
                Some(new) => Follow::To(new),
                None => Follow::Clone,
            },
        )
    }

    /// The price `old` is re-pointed to in `currency` ([`Self::follows`]); none when it stays.
    async fn repoint(
        &mut self,
        conn: &mut PgConn,
        old: PriceId,
        scope: Scope,
        option: Option<PlanOptionId>,
        currency: &str,
        row_name: &str,
    ) -> StoreResult<Option<PriceId>> {
        match self.follows(old, scope, option, currency)? {
            Follow::Stays | Follow::Money => Ok(None),
            Follow::To(new) => {
                self.moved.insert((scope, old), new);
                Ok(Some(new))
            }
            Follow::Clone => Ok(Some(self.clone_in(conn, old, currency, row_name).await?)),
        }
    }

    /// `old`, billing nothing, as a price of the subscription's own in `currency`, made once.
    async fn clone_in(
        &mut self,
        conn: &mut PgConn,
        old: PriceId,
        currency: &str,
        row_name: &str,
    ) -> StoreResult<PriceId> {
        if let Some(clone) = self.clones.get(&old) {
            return Ok(*clone);
        }
        let was = self.get(old)?.clone();
        // A credit's worth is in its currency: no amount to carry over is in another.
        if was.credit_unit_id.is_some() {
            return Err(invalid(format!(
                "{row_name} is priced in credits worth {}, and its plan has no such price in {currency}",
                was.currency
            )));
        }
        let made = diesel_models::prices::PriceRowNew {
            id: PriceId::new(),
            product_id: was.product_id,
            cadence: was.cadence,
            currency: currency.to_owned(),
            pricing: was.pricing,
            tenant_id: was.tenant_id,
            catalog: false,
            credit_unit_id: None,
            credit_unit_rate: None,
        }
        .insert(conn)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
        self.clones.insert(old, made.id);
        self.prices.insert(made.id, made.clone());
        Ok(made.id)
    }
}

/// The option a subscription holds on each day: the one the last pending switch on or before it
/// names, else its own (as `phases::option_in_force_tx` reads it).
struct Options {
    timezone_history: TimezoneHistory,
    current: Option<PlanOptionId>,
    switches: Vec<(NaiveDateTime, Option<PlanOptionId>)>,
}

impl Options {
    /// The subscription's own option, and the switches of its `pending` changes.
    async fn read_tx(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: SubscriptionId,
        pending: &[(SubscriptionChangeRow, ScheduledEventData)],
    ) -> StoreResult<Self> {
        let held = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, id).await?;
        Ok(Self {
            timezone_history: held.timezone_history()?,
            current: held.subscription.plan_option_id,
            switches: pending
                .iter()
                .filter_map(|(row, data)| match data {
                    ScheduledEventData::ApplyPlanChange {
                        new_plan_option_id, ..
                    } => Some((row.effective_at, *new_plan_option_id)),
                    _ => None,
                })
                .collect(),
        })
    }

    fn on(&self, day: NaiveDate) -> Option<PlanOptionId> {
        let at = self.timezone_history.start_of(day).naive_utc();
        self.switches
            .iter()
            .filter(|(from, _)| *from <= at)
            .max_by_key(|(from, _)| *from)
            .map_or(self.current, |(_, option)| *option)
    }
}

/// The changes of `id` still to take effect, as recorded. Read under the customer's lock, as every
/// write and application of them.
async fn pending_changes_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    id: SubscriptionId,
) -> StoreResult<Vec<(SubscriptionChangeRow, ScheduledEventData)>> {
    let changes = SubscriptionChangeRow::list_pending(
        conn,
        &tenant_id,
        id,
        &[
            SubscriptionChangeKindEnum::PlanChange,
            SubscriptionChangeKindEnum::Amendment,
            SubscriptionChangeKindEnum::Phase,
        ],
    )
    .await
    .map_err(Into::<Report<StoreError>>::into)?;
    let mut recorded = Vec::with_capacity(changes.len());
    for row in changes {
        let data = ScheduledEventData::try_from(&row.change)?;
        recorded.push((row, data));
    }
    Ok(recorded)
}

/// The rows of `subscription_id`, just moved to `currency` while it bills nothing, re-pointed in
/// place at the prices it is sold at there ([`Repricing::follows`]), each on the option held on
/// its first day. Rows billing money are left to the change that moves it (`refusal_tx` refuses
/// a move over money otherwise); unpriced rows have none.
async fn reprice_rows_tx(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
    rows: &FactRows,
    options: &Options,
    currency: &str,
    repricing: &mut Repricing,
) -> StoreResult<()> {
    use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
    use diesel_models::subscription_components::SubscriptionComponentRow;

    let mut moved_components = Vec::new();
    for row in &rows.components {
        let Some(old) = row.price_id else { continue };
        let scope = Scope::Component(row.price_component_id);
        let option = options.on(row.effective_from);
        if let Some(new) = repricing
            .repoint(conn, old, scope, option, currency, &row.name)
            .await?
        {
            moved_components.push((row.id, new));
        }
    }
    SubscriptionComponentRow::set_prices(conn, subscription_id, &moved_components)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

    let mut moved_add_ons = Vec::new();
    for row in &rows.add_ons {
        let Some(old) = row.price_id else { continue };
        let scope = Scope::AddOn(row.add_on_id);
        if let Some(new) = repricing
            .repoint(conn, old, scope, None, currency, &row.name)
            .await?
        {
            moved_add_ons.push((row.id, new));
        }
    }
    SubscriptionAddOnRow::set_prices(conn, subscription_id, &moved_add_ons)
        .await
        .map_err(Into::<Report<StoreError>>::into)
}

/// A subscription's fee rows, closed and future-dated ones included.
struct FactRows {
    components: Vec<diesel_models::subscription_components::SubscriptionComponentRow>,
    add_ons: Vec<diesel_models::subscription_add_ons::SubscriptionAddOnRow>,
}

impl FactRows {
    async fn read_tx(conn: &mut PgConn, id: SubscriptionId) -> StoreResult<Self> {
        use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
        use diesel_models::subscription_components::SubscriptionComponentRow;

        Ok(Self {
            components: SubscriptionComponentRow::list_fact_rows(conn, id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?,
            add_ons: SubscriptionAddOnRow::list_fact_rows(conn, id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?,
        })
    }

    /// The plan charge of the fee of `lineage` in force on `on` (else its first row); none for a
    /// fee of no plan.
    fn charge_of(
        &self,
        lineage: SubscriptionPriceComponentId,
        on: NaiveDate,
    ) -> Option<PriceComponentId> {
        let of_lineage: Vec<_> = self
            .components
            .iter()
            .filter(|row| crate::services::subscriptions::phases::lineage_of(row) == lineage)
            .collect();
        of_lineage
            .iter()
            .rfind(|row| row.effective_from <= on)
            .or(of_lineage.first())
            .and_then(|row| row.price_component_id)
    }
}

/// A price a pending change or a phase names, as its counterpart is sought.
struct PriceSlot<'a> {
    price: &'a mut PriceId,
    scope: Scope,
    option: Option<PlanOptionId>,
    /// A plan change's charge: its target must offer the price, which a price made for the
    /// subscription never is, and the change is resolved again on that.
    offered: bool,
    name: &'a str,
}

fn component_slots<'a>(
    inserts: &'a mut [ResolvedComponentInsert],
    option: Option<PlanOptionId>,
    slots: &mut Vec<PriceSlot<'a>>,
) {
    for insert in inserts {
        let ResolvedComponentInsert {
            price_id: Some(price),
            price_component_id,
            name,
            ..
        } = insert
        else {
            continue;
        };
        slots.push(PriceSlot {
            price,
            scope: Scope::Component(*price_component_id),
            option,
            offered: false,
            name: name.as_str(),
        });
    }
}

fn add_on_slots<'a>(inserts: &'a mut [ResolvedAddOnInsert], slots: &mut Vec<PriceSlot<'a>>) {
    for insert in inserts {
        let ResolvedAddOnInsert {
            price_id: Some(price),
            add_on_id,
            name,
            ..
        } = insert
        else {
            continue;
        };
        slots.push(PriceSlot {
            price,
            scope: Scope::AddOn(*add_on_id),
            option: None,
            offered: false,
            name: name.as_str(),
        });
    }
}

/// Every price `data` names: a plan change's charges (on the option it moves to) and the add-ons
/// it floors, an amendment's or a phase's charges (on the option `held` on its day) and add-ons.
fn price_slots(data: &mut ScheduledEventData, held: Option<PlanOptionId>) -> Vec<PriceSlot<'_>> {
    let mut slots = Vec::new();
    match data {
        ScheduledEventData::ApplyPlanChange {
            new_plan_option_id,
            component_mappings,
            addon_insert,
            ..
        } => {
            let option = *new_plan_option_id;
            for mapping in component_mappings.iter_mut() {
                let (component, price, name) = match mapping {
                    ComponentMapping::Matched {
                        target_component_id,
                        price_id,
                        name,
                        ..
                    }
                    | ComponentMapping::Added {
                        target_component_id,
                        price_id: Some(price_id),
                        name,
                        ..
                    } => (*target_component_id, price_id, name),
                    ComponentMapping::Added { price_id: None, .. }
                    | ComponentMapping::Removed { .. } => continue,
                };
                slots.push(PriceSlot {
                    price,
                    scope: Scope::Component(Some(component)),
                    option,
                    offered: true,
                    name: name.as_str(),
                });
            }
            add_on_slots(addon_insert, &mut slots);
        }
        ScheduledEventData::ApplyAmendment {
            component_insert,
            addon_insert,
            ..
        }
        | ScheduledEventData::ApplyPhase {
            component_insert,
            addon_insert,
            ..
        } => {
            component_slots(component_insert, held, &mut slots);
            add_on_slots(addon_insert, &mut slots);
        }
    }
    slots
}

/// Every catalog price a phase's `terms` price a charge or an add-on at (`PriceEntry::Existing`),
/// a charge on the option `held` on its start. A price of its own (`PriceEntry::New`) is an amount
/// resolved in the subscription's currency, as `price` is: nothing to re-point. Its switch of plan
/// is priced from its plan when written again, its prices named by its pending change.
fn term_slots<'a>(
    terms: &'a mut PhaseTerms,
    start: NaiveDate,
    held: Option<PlanOptionId>,
    rows: &FactRows,
) -> Vec<PriceSlot<'a>> {
    let mut slots = Vec::new();
    for component in &mut terms.components {
        let PhaseComponent {
            price_entry: Some(PriceEntry::Existing(price)),
            lineage,
            plan_component,
            name,
            ..
        } = component
        else {
            continue;
        };
        let charge = match (*plan_component, *lineage) {
            (Some(charge), _) => Some(charge),
            (None, Some(lineage)) => rows.charge_of(lineage, start),
            (None, None) => None,
        };
        slots.push(PriceSlot {
            price,
            scope: Scope::Component(charge),
            option: held,
            offered: false,
            name: name.as_deref().unwrap_or("A charge"),
        });
    }
    for add_on in &mut terms.add_ons {
        let PhaseAddOn {
            price_entry: Some(PriceEntry::Existing(price)),
            add_on_id,
            name,
            ..
        } = add_on
        else {
            continue;
        };
        slots.push(PriceSlot {
            price,
            scope: Scope::AddOn(*add_on_id),
            option: None,
            offered: false,
            name: name.as_deref().unwrap_or("An add-on"),
        });
    }
    slots
}

fn change_kind(kind: &SubscriptionChangeKindEnum) -> &'static str {
    match kind {
        SubscriptionChangeKindEnum::PlanChange => "plan change",
        SubscriptionChangeKindEnum::Amendment => "amendment",
        SubscriptionChangeKindEnum::Phase => "phase",
    }
}

/// The prices slots name, and the charges and add-ons their counterparts are sought in.
#[derive(Default)]
struct Named {
    prices: Vec<PriceId>,
    components: Vec<PriceComponentId>,
    add_ons: Vec<AddOnId>,
}

impl Named {
    fn note(&mut self, slot: &PriceSlot<'_>) {
        self.prices.push(*slot.price);
        match slot.scope {
            Scope::Component(Some(component)) => self.components.push(component),
            Scope::AddOn(add_on_id) => self.add_ons.push(add_on_id),
            Scope::Component(None) => {}
        }
    }
}

/// A change of a moved subscription still to take effect, as recorded, and the option held on
/// its day.
struct PendingChange {
    row: SubscriptionChangeRow,
    data: ScheduledEventData,
    held: Option<PlanOptionId>,
}

/// A live phase of a moved subscription, its terms as stored, and the option held on its start.
struct LivePhase {
    phase: SubscriptionPhase,
    held: Option<PlanOptionId>,
}

/// Why a slot of a pending change or a phase can't follow to `currency`: it names a price billing
/// money, which nothing of a provisional subscription records, or a plan change's charge whose
/// target has no price billing nothing in `currency`.
fn slot_refusal(
    repricing: &Repricing,
    slot: &PriceSlot<'_>,
    currency: &str,
) -> StoreResult<Option<String>> {
    // A price gone fails what names it as it would have: nothing to re-point.
    if !repricing.prices.contains_key(&*slot.price) {
        return Ok(None);
    }
    Ok(
        match repricing.follows(*slot.price, slot.scope, slot.option, currency)? {
            Follow::Money => Some(format!(
                "billing {} in {}",
                slot.name,
                normalized(&repricing.get(*slot.price)?.currency)
            )),
            Follow::Clone if slot.offered => Some(format!(
                "to a plan with no price in {currency} for {}",
                slot.name
            )),
            Follow::Stays | Follow::To(_) | Follow::Clone => None,
        },
    )
}

/// The price `slot` is re-pointed to in `currency`; none when it stays, or when it is one
/// [`slot_refusal`] names (left to a move that rewrites what names it, `fix_tx` of a plan change).
async fn repoint_slot(
    conn: &mut PgConn,
    repricing: &mut Repricing,
    slot: &PriceSlot<'_>,
    currency: &str,
) -> StoreResult<Option<PriceId>> {
    if !repricing.prices.contains_key(&*slot.price)
        || slot_refusal(repricing, slot, currency)?.is_some()
    {
        return Ok(None);
    }
    repricing
        .repoint(
            conn,
            *slot.price,
            slot.scope,
            slot.option,
            currency,
            slot.name,
        )
        .await
}

/// Every price a dated item's lifted boundary names, its charges on the option `held` on its day.
fn change_row_slots(rows: &mut ChangeRows, held: Option<PlanOptionId>) -> Vec<PriceSlot<'_>> {
    let mut slots = Vec::new();
    component_slots(&mut rows.component_insert, held, &mut slots);
    add_on_slots(&mut rows.addon_insert, &mut slots);
    slots
}

/// What a timeline replay still holds in memory once a boundary it wrote again moved the
/// subscription to `currency` (a switch to a plan that bills, `retarget_tx`): the lifted phases'
/// terms and dated items' boundaries it writes later, re-pointed as [`CurrencyMove`] re-points
/// what is stored. Refused, naming the phase or item, for one that can't follow.
pub(crate) async fn repoint_replay_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    currency: &str,
    mut phases: Vec<(NaiveDate, String, &mut PhaseTerms)>,
    mut items: Vec<(NaiveDate, String, &mut ChangeRows)>,
) -> StoreResult<()> {
    let currency = normalized(currency);
    let pending = pending_changes_tx(conn, tenant_id, subscription_id).await?;
    let options = Options::read_tx(conn, tenant_id, subscription_id, &pending).await?;
    let rows = FactRows::read_tx(conn, subscription_id).await?;

    // A lifted phase's own switch is withdrawn: the option its terms name, else the last pending.
    let mut held = Vec::with_capacity(phases.len());
    for (start, _, terms) in &phases {
        held.push(phase_option_tx(conn, tenant_id, terms, options.on(*start)).await?);
    }
    let mut named = Named::default();
    for ((start, _, terms), held) in phases.iter_mut().zip(&held) {
        for slot in term_slots(terms, *start, *held, &rows) {
            named.note(&slot);
        }
    }
    for (on, _, change) in &mut items {
        for slot in change_row_slots(change, options.on(*on)) {
            named.note(&slot);
        }
    }
    let mut repricing = Repricing::default();
    repricing
        .load_scopes(
            conn,
            tenant_id,
            named.prices,
            named.components,
            named.add_ons,
        )
        .await?;

    for ((start, label, terms), held) in phases.iter_mut().zip(&held) {
        for slot in term_slots(terms, *start, *held, &rows) {
            if let Some(why) = slot_refusal(&repricing, &slot, &currency)? {
                return Err(invalid(format!(
                    "{label} on {start} can't be written again in {currency}: {why}"
                )));
            }
        }
    }
    for (on, label, change) in &mut items {
        for slot in change_row_slots(change, options.on(*on)) {
            if let Some(why) = slot_refusal(&repricing, &slot, &currency)? {
                return Err(invalid(format!(
                    "{label} on {on} can't be written again in {currency}: {why}"
                )));
            }
        }
    }
    for ((start, _, terms), held) in phases.iter_mut().zip(&held) {
        for slot in term_slots(terms, *start, *held, &rows) {
            if let Some(new) = repoint_slot(conn, &mut repricing, &slot, &currency).await? {
                *slot.price = new;
            }
        }
    }
    for (on, _, change) in &mut items {
        for slot in change_row_slots(change, options.on(*on)) {
            if let Some(new) = repoint_slot(conn, &mut repricing, &slot, &currency).await? {
                *slot.price = new;
            }
        }
    }
    Ok(())
}

/// A provisional subscription about to move currency, with what it re-points: its pending
/// changes, its phases' terms and its rows. Read, and checked, before anything is written, under
/// the customer's lock, as every write and application of them: none applies meanwhile.
struct CurrencyMove {
    id: SubscriptionId,
    tenant_id: TenantId,
    options: Options,
    pending: Vec<PendingChange>,
    phases: Vec<LivePhase>,
    /// The terms its contract's next renewal applies (a rollout's), from the term's end.
    renewal: Option<Renewal>,
    rows: FactRows,
    repricing: Repricing,
}

struct Renewal {
    on: NaiveDate,
    terms: PhaseTerms,
    held: Option<PlanOptionId>,
}

/// The option a phase holds from its start: the one its switch of plan names by alias, else
/// `held`. A switch naming none takes the option a plan change picks on its day, which its own
/// change, pending, names and `held` reads.
async fn phase_option_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    terms: &PhaseTerms,
    held: Option<PlanOptionId>,
) -> StoreResult<Option<PlanOptionId>> {
    let Some(plan) = &terms.plan else {
        return Ok(held);
    };
    let Some(alias) = &plan.option else {
        return Ok(held);
    };
    Ok(plan_options_of(conn, tenant_id, &[plan.plan_version_id])
        .await?
        .remove(&plan.plan_version_id)
        .unwrap_or_default()
        .into_iter()
        .find(|option| option.alias.eq_ignore_ascii_case(alias))
        .map(|option| option.id)
        .or(held))
}

impl CurrencyMove {
    async fn read_tx(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: SubscriptionId,
    ) -> StoreResult<Self> {
        let recorded = pending_changes_tx(conn, tenant_id, id).await?;
        let options = Options::read_tx(conn, tenant_id, id, &recorded).await?;
        let mut pending: Vec<PendingChange> = recorded
            .into_iter()
            .map(|(row, data)| PendingChange {
                held: options.on(options.timezone_history.day_of(row.effective_at.and_utc())),
                row,
                data,
            })
            .collect();
        let mut phases = Vec::new();
        for phase in
            crate::services::subscriptions::phases::list_phases_tx(conn, tenant_id, id).await?
        {
            let held = phase_option_tx(conn, tenant_id, &phase.terms, options.on(phase.start_date))
                .await?;
            phases.push(LivePhase { phase, held });
        }
        let mut renewal = None;
        if let Some(term) = SubscriptionTermRow::find(conn, &tenant_id, id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            && let Some(stored) = term.renewal_terms
        {
            let terms: PhaseTerms = serde_json::from_value(stored).map_err(|error| {
                Report::new(StoreError::SerdeError("renewal terms".into(), error))
            })?;
            let held = phase_option_tx(conn, tenant_id, &terms, options.on(term.term_end)).await?;
            renewal = Some(Renewal {
                on: term.term_end,
                terms,
                held,
            });
        }
        let rows = FactRows::read_tx(conn, id).await?;

        let mut named = Named::default();
        for change in &mut pending {
            for slot in price_slots(&mut change.data, change.held) {
                named.note(&slot);
            }
        }
        for live in &mut phases {
            for slot in term_slots(
                &mut live.phase.terms,
                live.phase.start_date,
                live.held,
                &rows,
            ) {
                named.note(&slot);
            }
        }
        if let Some(renewal) = &mut renewal {
            for slot in term_slots(&mut renewal.terms, renewal.on, renewal.held, &rows) {
                named.note(&slot);
            }
        }
        let Named {
            mut prices,
            mut components,
            mut add_ons,
        } = named;
        for row in &rows.components {
            prices.extend(row.price_id);
            components.extend(row.price_component_id);
        }
        for row in &rows.add_ons {
            prices.extend(row.price_id);
            add_ons.push(row.add_on_id);
        }
        let mut repricing = Repricing::default();
        repricing
            .load_scopes(conn, tenant_id, prices, components, add_ons)
            .await?;
        Ok(Self {
            id,
            tenant_id,
            options,
            pending,
            phases,
            renewal,
            rows,
            repricing,
        })
    }

    /// Why what it re-points can't follow to `currency` ([`slot_refusal`]), naming the change or
    /// phase.
    fn refusal(&mut self, currency: &str) -> StoreResult<Option<String>> {
        let id62 = self.id.as_base62();
        for change in &mut self.pending {
            for slot in price_slots(&mut change.data, change.held) {
                if let Some(why) = slot_refusal(&self.repricing, &slot, currency)? {
                    return Ok(Some(format!(
                        "subscription {id62} has a {} on {} ({}) {why}",
                        change_kind(&change.row.kind),
                        self.options
                            .timezone_history
                            .day_of(change.row.effective_at.and_utc()),
                        change.row.id.as_base62()
                    )));
                }
            }
        }
        for live in &mut self.phases {
            let (start, label) = (live.phase.start_date, live.phase.label.clone());
            for slot in term_slots(
                &mut live.phase.terms,
                live.phase.start_date,
                live.held,
                &self.rows,
            ) {
                if let Some(why) = slot_refusal(&self.repricing, &slot, currency)? {
                    let label = label.as_deref().unwrap_or("phase");
                    return Ok(Some(format!(
                        "subscription {id62} has a phase from {start} ({label}) {why}"
                    )));
                }
            }
        }
        if let Some(renewal) = &mut self.renewal {
            let on = renewal.on;
            for slot in term_slots(&mut renewal.terms, on, renewal.held, &self.rows) {
                if let Some(why) = slot_refusal(&self.repricing, &slot, currency)? {
                    return Ok(Some(format!(
                        "subscription {id62} has a contract renewal on {on} {why}"
                    )));
                }
            }
        }
        Ok(None)
    }

    /// Its pending changes, its phases' terms, then its rows, re-pointed at the prices it is sold
    /// at in `currency`, the same for a change, the phase that wrote it and the rows it wrote.
    async fn write_tx(mut self, conn: &mut PgConn, currency: &str) -> StoreResult<()> {
        for mut change in std::mem::take(&mut self.pending) {
            let mut changed = false;
            for slot in price_slots(&mut change.data, change.held) {
                if let Some(new) = repoint_slot(conn, &mut self.repricing, &slot, currency).await? {
                    *slot.price = new;
                    changed = true;
                }
            }
            if changed {
                let recorded = serde_json::to_value(&change.data).map_err(|error| {
                    Report::new(StoreError::SerdeError(
                        "Failed to serialize ScheduledEventData".to_string(),
                        error,
                    ))
                })?;
                SubscriptionChangeRow::set_change(conn, &change.row.id, recorded)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
            }
        }
        for mut live in std::mem::take(&mut self.phases) {
            let mut changed = false;
            for slot in term_slots(
                &mut live.phase.terms,
                live.phase.start_date,
                live.held,
                &self.rows,
            ) {
                if let Some(new) = repoint_slot(conn, &mut self.repricing, &slot, currency).await? {
                    *slot.price = new;
                    changed = true;
                }
            }
            if changed {
                let terms = serde_json::to_value(&live.phase.terms).map_err(|error| {
                    Report::new(StoreError::SerdeError("phase terms".to_string(), error))
                })?;
                SubscriptionPhaseRow::set_terms(conn, live.phase.id, terms)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
            }
        }
        if let Some(mut renewal) = self.renewal.take() {
            let mut changed = false;
            for slot in term_slots(&mut renewal.terms, renewal.on, renewal.held, &self.rows) {
                if let Some(new) = repoint_slot(conn, &mut self.repricing, &slot, currency).await? {
                    *slot.price = new;
                    changed = true;
                }
            }
            if changed {
                let terms = serde_json::to_value(&renewal.terms).map_err(|error| {
                    Report::new(StoreError::SerdeError("renewal terms".to_string(), error))
                })?;
                SubscriptionTermRow::set_renewal_terms(conn, &self.tenant_id, self.id, terms)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
            }
        }
        reprice_rows_tx(
            conn,
            self.id,
            &self.rows,
            &self.options,
            currency,
            &mut self.repricing,
        )
        .await
    }
}

/// The locked customer's provisional subscriptions take `currency`, its own (rule 6); they stay
/// provisional. Run whenever a money path reads or sets the customer's currency, so one an older
/// version set without them is caught up; nothing differing, it reads one query. Refused, never
/// skipped, for one that can't follow (`refusal_tx`, [`CurrencyMove::refusal`]).
pub(crate) async fn align_tx(
    conn: &mut PgConn,
    lock: &CustomerLock,
    currency: &str,
) -> StoreResult<()> {
    // Boxed: every money path awaits it, and its future would overflow their layouts.
    Box::pin(align_boxed_tx(conn, lock, currency)).await
}

async fn align_boxed_tx(conn: &mut PgConn, lock: &CustomerLock, currency: &str) -> StoreResult<()> {
    let (tenant_id, customer_id) = (lock.tenant_id(), lock.customer_id());
    let currency = normalized(currency);
    let differing =
        SubscriptionRow::list_provisional_of_customer(conn, tenant_id, customer_id, &currency)
            .await?;
    if differing.is_empty() {
        return Ok(());
    }
    let mut bills_nothing = BillsNothing::default();
    let mut follow = Vec::with_capacity(differing.len());
    let mut moves = Vec::with_capacity(differing.len());
    for (id, version, held) in differing {
        let mut moving = CurrencyMove::read_tx(conn, tenant_id, id).await?;
        let why = match refusal_tx(
            conn,
            tenant_id,
            id,
            version,
            &held,
            true,
            &mut bills_nothing,
        )
        .await?
        {
            Some(why) => Some(why),
            None => moving.refusal(&currency)?,
        };
        if let Some(why) = why {
            return Err(invalid(format!(
                "The customer's currency can't become {currency}: {why}"
            )));
        }
        follow.push(id);
        moves.push(moving);
    }
    SubscriptionRow::set_currency(conn, tenant_id, customer_id, &follow, &currency, true).await?;
    for moving in moves {
        moving.write_tx(conn, &currency).await?;
    }
    emit_updated_tx(conn, tenant_id, &follow).await
}

/// Provisional `subscription_id` of the locked customer takes `currency` and stays provisional:
/// a plan written ahead of it (a phase) bills there from its day, priced in it now, and fixes
/// it when it applies (`settle_on_step_tx`). Refused when it can't move (`refusal_tx`,
/// [`CurrencyMove::refusal`]) or the customer holds another currency.
pub(crate) async fn retarget_tx(
    conn: &mut PgConn,
    lock: &CustomerLock,
    subscription_id: SubscriptionId,
    currency: &str,
) -> StoreResult<()> {
    let (tenant_id, customer_id) = (lock.tenant_id(), lock.customer_id());
    let currency = normalized(currency);
    let row = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
        .await?
        .subscription;
    if !row.currency_provisional || row.currency.eq_ignore_ascii_case(&currency) {
        return Ok(());
    }
    if let Some(held) = CustomerRow::find_by_id(conn, &customer_id, &tenant_id)
        .await?
        .currency
        .filter(|held| !held.trim().eq_ignore_ascii_case(&currency))
    {
        return Err(invalid(format!(
            "The customer is billed in {}: the subscription can't be priced in {currency}",
            normalized(&held)
        )));
    }
    let mut bills_nothing = BillsNothing::default();
    let mut moving = CurrencyMove::read_tx(conn, tenant_id, subscription_id).await?;
    let why = match refusal_tx(
        conn,
        tenant_id,
        subscription_id,
        row.plan_version_id,
        &row.currency,
        true,
        &mut bills_nothing,
    )
    .await?
    {
        Some(why) => Some(why),
        None => moving.refusal(&currency)?,
    };
    if let Some(why) = why {
        return Err(invalid(format!(
            "The subscription can't be priced in {currency}: {why}"
        )));
    }
    SubscriptionRow::set_currency(
        conn,
        tenant_id,
        customer_id,
        &[subscription_id],
        &currency,
        true,
    )
    .await?;
    moving.write_tx(conn, &currency).await?;
    emit_updated_tx(conn, tenant_id, &[subscription_id]).await
}

async fn held_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
) -> StoreResult<Option<String>> {
    Ok(CustomerRow::find_by_id(conn, &customer_id, &tenant_id)
        .await?
        .currency
        .map(|held| normalized(&held)))
}

/// The currency plans a change of a subscription of `customer_id` may move to are sold in: its
/// `own`, or, `provisional`, its customer's; none for a provisional one whose customer has none,
/// each target then priced as [`currency_on_leaving_tx`] picks.
pub(crate) async fn currency_offered_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
    provisional: bool,
    own: &str,
) -> StoreResult<Option<String>> {
    if !provisional {
        return Ok(Some(own.to_owned()));
    }
    held_tx(conn, tenant_id, customer_id).await
}

/// The currency a subscription of `customer_id`, `provisional` or not, bills in once it leaves
/// for `target` (rule 7): its customer's, else the one a new subscription to `target` would be
/// sold in (the option `asked`). None when it is not provisional or `target` bills nothing: it
/// keeps its own.
pub(crate) async fn currency_on_leaving_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
    provisional: bool,
    target: PlanVersionId,
    asked: Option<&PlanOptionRef>,
) -> StoreResult<Option<String>> {
    if !provisional || version_bills_nothing_tx(conn, target, tenant_id).await? {
        return Ok(None);
    }
    if let Some(held) = held_tx(conn, tenant_id, customer_id).await? {
        return Ok(Some(held));
    }
    let plan = PlanRow::get_with_version(conn, target, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let version = plan.version.ok_or_else(|| {
        Report::new(StoreError::ValueNotFound(
            "Target plan version not found".to_string(),
        ))
    })?;
    let components =
        crate::repositories::price_components::price_components_of(conn, target, tenant_id).await?;
    let options = plan_options_of(conn, tenant_id, &[target])
        .await?
        .remove(&target)
        .unwrap_or_default();
    let sold = SubscriptionCurrency::for_new_subscription(
        None,
        None,
        &version.currency,
        &options,
        &components,
        asked,
        &[],
        None,
    )?;
    Ok(Some(sold.currency))
}

/// What fixing a provisional subscription in another currency does with what is ahead of it: its
/// plans written ahead, pending changes and phases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ahead {
    /// Checked: one that can't follow refuses the move (`refusal_tx`, [`CurrencyMove::refusal`]).
    Checked,
    /// Written again by the plan change moving it (R-162): one that can't follow is left to it.
    Rewritten,
}

/// The provisional `subscription_id` of the locked customer starts billing in `currency`
/// (rule 7): this one is fixed in it, the customer adopts it and its other provisional
/// subscriptions take it; what is `ahead` of it follows. Refused, before anything is written,
/// when the customer holds another currency or the subscription is fixed in another.
pub(crate) async fn fix_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    lock: &CustomerLock,
    subscription_id: SubscriptionId,
    currency: &str,
    ahead: Ahead,
) -> StoreResult<()> {
    let (tenant_id, customer_id) = (lock.tenant_id(), lock.customer_id());
    let currency = normalized(currency);
    // Read under the lock: one fixed meanwhile in another currency never changes it.
    let row = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
        .await?
        .subscription;
    if row.customer_id != customer_id {
        bail!(StoreError::ValueNotFound(format!(
            "Subscription {} of the customer not found",
            subscription_id.as_base62()
        )));
    }
    if !row.currency_provisional {
        if !row.currency.eq_ignore_ascii_case(&currency) {
            return Err(invalid(format!(
                "The subscription is billed in {}, and a subscription never changes currency",
                row.currency
            )));
        }
        return crate::repositories::customers::bill_in_customer_currency(
            conn, controls, lock, &currency,
        )
        .await;
    }
    if let Some(held) = CustomerRow::find_by_id(conn, &customer_id, &tenant_id)
        .await?
        .currency
        .filter(|held| !held.trim().eq_ignore_ascii_case(&currency))
    {
        return Err(invalid(format!(
            "The customer is billed in {}: the subscription can't start billing in {currency}",
            normalized(&held)
        )));
    }
    let mut moving = None;
    if !row.currency.eq_ignore_ascii_case(&currency) {
        let mut bills_nothing = BillsNothing::default();
        let checked = ahead == Ahead::Checked;
        let mut read = CurrencyMove::read_tx(conn, tenant_id, subscription_id).await?;
        let why = match refusal_tx(
            conn,
            tenant_id,
            subscription_id,
            row.plan_version_id,
            &row.currency,
            checked,
            &mut bills_nothing,
        )
        .await?
        {
            Some(why) => Some(why),
            None if checked => read.refusal(&currency)?,
            None => None,
        };
        if let Some(why) = why {
            return Err(invalid(format!(
                "The subscription can't start billing in {currency}: {why}"
            )));
        }
        moving = Some(read);
    }
    // Fixed first, so the alignment the adoption runs leaves it out.
    SubscriptionRow::set_currency(
        conn,
        tenant_id,
        customer_id,
        &[subscription_id],
        &currency,
        false,
    )
    .await?;
    if let Some(moving) = moving {
        moving.write_tx(conn, &currency).await?;
    }
    emit_updated_tx(conn, tenant_id, &[subscription_id]).await?;
    crate::repositories::customers::bill_in_customer_currency(conn, controls, lock, &currency).await
}

/// [`fix_tx`] under the customer's lock, taken first in the transaction or held already.
pub(crate) async fn fix_locked_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    subscription_id: SubscriptionId,
    currency: &str,
    ahead: Ahead,
) -> StoreResult<()> {
    let lock = SubscriptionRow::lock_customer_of(conn, subscription_id).await?;
    fix_tx(conn, controls, &lock, subscription_id, currency, ahead).await
}

/// A provisional subscription billing money of its own on its plan (an add-on, an amendment's
/// or a phase's price, a minimum): fixed in its customer's currency, else the one the money is
/// `priced_in`, else its own, returned; none when it is not provisional. Refused when the
/// customer holds another currency than `priced_in`, or when what is ahead of it can't follow.
pub(crate) async fn bill_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    priced_in: Option<&str>,
) -> StoreResult<Option<String>> {
    let row = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
        .await?
        .subscription;
    let Some(currency) = currency_on_billing_tx(
        conn,
        tenant_id,
        row.customer_id,
        row.currency_provisional,
        &row.currency,
        priced_in,
    )
    .await?
    else {
        return Ok(None);
    };
    if let Some(priced_in) = priced_in
        && !priced_in.trim().eq_ignore_ascii_case(&currency)
    {
        return Err(invalid(format!(
            "The customer is billed in {currency}: the subscription can't be billed in {}",
            normalized(priced_in)
        )));
    }
    // Money of its own rewrites nothing ahead: what can't follow refuses it.
    fix_locked_tx(conn, controls, subscription_id, &currency, Ahead::Checked).await?;
    Ok(Some(currency))
}

/// The currency a subscription of `customer_id`, `provisional` or not, billing money on its plan
/// is fixed in: its customer's, else the one the money is `priced_in`, else its `own`; none when
/// it is not provisional.
pub(crate) async fn currency_on_billing_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
    provisional: bool,
    own: &str,
    priced_in: Option<&str>,
) -> StoreResult<Option<String>> {
    if !provisional {
        return Ok(None);
    }
    let held = CustomerRow::find_by_id(conn, &customer_id, &tenant_id)
        .await?
        .currency;
    Ok(Some(normalized(
        held.as_deref().or(priced_in).unwrap_or(own),
    )))
}

/// Money a price bills: a positive amount (`Pricing::charges`), or credit, which mints a wallet
/// in its currency.
pub(crate) fn is_money(pricing: &Pricing) -> bool {
    pricing.charges() || matches!(pricing, Pricing::Credit { .. })
}

/// Whether `entry` bills money, and its currency.
pub(crate) async fn entry_money_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    entry: &PriceEntry,
) -> StoreResult<Option<String>> {
    match entry {
        PriceEntry::New(input) => Ok(is_money(&input.pricing).then(|| normalized(&input.currency))),
        PriceEntry::Existing(price_id) => {
            let price: Price = diesel_models::prices::PriceRow::find_by_id_and_tenant_id(
                conn, *price_id, tenant_id,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .try_into()?;
            Ok(is_money(&price.pricing).then(|| normalized(&price.currency)))
        }
    }
}

/// Whether add-on `add_on_id` bills money at its own price, and the price's currency.
pub(crate) async fn add_on_money_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    add_on_id: AddOnId,
) -> StoreResult<Option<String>> {
    let add_on = diesel_models::add_ons::AddOnRow::get_by_id(conn, tenant_id, add_on_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    entry_money_tx(conn, tenant_id, &PriceEntry::Existing(add_on.price_id)).await
}

/// What a change bills of its own: none, or money in the currencies its prices name (empty:
/// amounts in the subscription's currency).
#[derive(Debug, Default)]
pub(crate) struct Money {
    pub bills: bool,
    pub currencies: Vec<String>,
}

impl Money {
    pub fn add(&mut self, priced_in: Option<String>) {
        self.bills = true;
        if let Some(currency) = priced_in
            && !self.currencies.contains(&currency)
        {
            self.currencies.push(currency);
        }
    }

    /// The one currency its prices name; none when they name none. Prices in several are
    /// refused: one subscription bills in one currency.
    pub fn priced_in(&self) -> StoreResult<Option<&str>> {
        match self.currencies.as_slice() {
            [] => Ok(None),
            [one] => Ok(Some(one.as_str())),
            several => Err(invalid(format!(
                "The prices asked are in {}: a subscription bills in one currency",
                several.join(", ")
            ))),
        }
    }
}

/// [`bill_tx`] when `money` bills; none otherwise.
pub(crate) async fn bill_money_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    money: &Money,
) -> StoreResult<Option<String>> {
    if !money.bills {
        return Ok(None);
    }
    bill_tx(
        conn,
        controls,
        tenant_id,
        subscription_id,
        money.priced_in()?,
    )
    .await
}

/// A step of the lifecycle on a provisional subscription: fixed in its currency when its plan,
/// or one it switches to in the step, bills, or a document due bills money; else caught up with
/// its customer's currency (one an older version set without it). True when it was written.
pub(crate) async fn settle_on_step_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    row: &SubscriptionRow,
    versions: &[PlanVersionId],
    money_due: bool,
) -> StoreResult<bool> {
    if !row.currency_provisional {
        return Ok(false);
    }
    Box::pin(settle_boxed_tx(conn, controls, row, versions, money_due)).await
}

async fn settle_boxed_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    row: &SubscriptionRow,
    versions: &[PlanVersionId],
    money_due: bool,
) -> StoreResult<bool> {
    if !row.currency_provisional {
        return Ok(false);
    }
    let mut bills_nothing = BillsNothing::default();
    let mut bills = money_due;
    for version in versions {
        if bills {
            break;
        }
        bills = !bills_nothing.of(conn, row.tenant_id, *version).await?;
    }
    let lock = SubscriptionRow::lock_customer_of(conn, row.id).await?;
    if bills {
        fix_tx(conn, controls, &lock, row.id, &row.currency, Ahead::Checked).await?;
        return Ok(true);
    }
    let held = CustomerRow::find_by_id(conn, &row.customer_id, &row.tenant_id)
        .await?
        .currency;
    match held {
        Some(held) if !held.trim().eq_ignore_ascii_case(&row.currency) => {
            align_tx(conn, &lock, &held).await?;
            Ok(true)
        }
        _ => Ok(false),
    }
}
