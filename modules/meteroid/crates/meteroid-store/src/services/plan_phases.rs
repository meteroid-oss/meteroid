//! Phases at offsets from a subscription's billing start: a plan version's template (R-154) and a
//! quote's phases (R-155). Creating the subscription writes them: the phase at offset 0 prices the
//! fees it starts with, each later one is a phase of its own on its renewal. Terms are absolute
//! over the rows it starts with, so what offset 0 prices every later phase restates: a charge it
//! leaves as sold, at its list price.
use chrono::{Datelike, Months};
use common_domain::actor::Actor;
use common_domain::ids::{PlanVersionId, PriceComponentId, QuoteId, TenantId};
use diesel_models::PgConn;
use diesel_models::plans::PlanRow;
use diesel_models::price_components::PriceComponentRow;
use diesel_models::subscriptions::SubscriptionRowNew;
use diesel_models::trial_offers::{PlanVersionPhaseRow, QuotePhaseRow, QuoteTermRow};
use error_stack::Report;
use std::collections::HashMap;

use crate::StoreResult;
use crate::domain::quotes::{DetailedQuote, QuoteSchedule};
use crate::domain::subscription_components::SubscriptionFee;
use crate::domain::subscription_phases::{
    PhaseComponent, PhaseMinimum, QuoteTerm, SubscriptionPhaseInput,
};
use crate::domain::trial_offers::PlanPhaseTemplate;
use crate::errors::StoreError;
use crate::services::Services;
use scoped_futures::ScopedFutureExt;

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

fn template_of(
    offset_months: i32,
    label: Option<String>,
    terms: serde_json::Value,
) -> StoreResult<PlanPhaseTemplate> {
    Ok(PlanPhaseTemplate {
        offset_months: u32::try_from(offset_months).unwrap_or_default(),
        label,
        terms: serde_json::from_value(terms)
            .map_err(|error| Report::new(StoreError::SerdeError("phase terms".into(), error)))?,
    })
}

fn terms_json(phase: &PlanPhaseTemplate) -> StoreResult<serde_json::Value> {
    serde_json::to_value(&phase.terms)
        .map_err(|error| Report::new(StoreError::SerdeError("phase terms".into(), error)))
}

fn seq_of(seq: usize) -> i32 {
    i32::try_from(seq).unwrap_or(i32::MAX)
}

impl Services {
    pub(in crate::services) async fn list_plan_version_phases(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
    ) -> StoreResult<Vec<PlanPhaseTemplate>> {
        let mut conn = self.store.get_conn().await?;
        template_tx(&mut conn, tenant_id, plan_version_id).await
    }

    /// Replaces the plan version's template; subscriptions already created keep their phases.
    pub(in crate::services) async fn set_plan_version_phases(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
        phases: Vec<PlanPhaseTemplate>,
    ) -> StoreResult<Vec<PlanPhaseTemplate>> {
        self.store
            .transaction(|conn| {
                async move {
                    let mut phases = phases;
                    for phase in &mut phases {
                        crate::services::subscriptions::phases::name_seats_tx(
                            conn,
                            tenant_id,
                            &mut phase.terms.min_seats,
                        )
                        .await?;
                    }
                    let components = {
                        use crate::repositories::price_components::PriceComponentInterface;
                        self.store
                            .list_price_components_with_conn(conn, plan_version_id, tenant_id)
                            .await?
                    };
                    let currencies = crate::domain::price_cells::currencies(&components);
                    validate_tx(conn, tenant_id, plan_version_id, &mut phases, true).await?;
                    on_every_period(&phases, &template_fees(&components))?;
                    if currencies.len() > 1
                        && phases
                            .iter()
                            .flat_map(|phase| &phase.terms.components)
                            .any(|component| component.list_rate.is_none() && !component.removed)
                    {
                        return Err(invalid(format!(
                            "the plan is sold in {}: a template prices each fee as a share of its list price",
                            currencies.join(", ")
                        )));
                    }
                    let now = common_clock::now().naive_utc();
                    let mut rows = Vec::new();
                    for (seq, phase) in phases.iter().enumerate() {
                        rows.push(PlanVersionPhaseRow {
                            id: uuid::Uuid::now_v7(),
                            tenant_id,
                            plan_version_id,
                            seq: seq_of(seq),
                            offset_months: i32::try_from(phase.offset_months).unwrap_or(i32::MAX),
                            label: phase.label.clone(),
                            terms: terms_json(phase)?,
                            created_at: now,
                        });
                    }
                    db(PlanVersionPhaseRow::replace_for_version(
                        conn,
                        &tenant_id,
                        plan_version_id,
                        &rows,
                    )
                    .await)?;
                    Ok(phases)
                }
                .scope_boxed()
            })
            .await
    }

    pub(in crate::services) async fn get_quote_term(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<Option<QuoteTerm>> {
        let mut conn = self.store.get_conn().await?;
        Ok(
            db(QuoteTermRow::find(&mut conn, tenant_id, quote_id).await)?
                .as_ref()
                .map(QuoteTerm::from_row),
        )
    }

    /// Replaces a draft quote's contract term, or removes it, and the quote's document with it:
    /// what a recipient signs states its term (ADR-0022 §2).
    pub(in crate::services) async fn set_quote_term(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        term: Option<QuoteTerm>,
    ) -> StoreResult<Option<QuoteTerm>> {
        self.store
            .transaction(|conn| {
                async move {
                    lock_draft_tx(conn, tenant_id, quote_id, "term is").await?;
                    let phases = quote_phases_tx(conn, tenant_id, quote_id).await?;
                    let written = write_quote_schedule_tx(
                        conn,
                        tenant_id,
                        quote_id,
                        QuoteSchedule { phases, term },
                    )
                    .await?;
                    crate::repositories::quote_signing::refresh_quote_document_tx(
                        conn, tenant_id, quote_id,
                    )
                    .await?;
                    Ok(written.term)
                }
                .scope_boxed()
            })
            .await
    }

    pub(in crate::services) async fn list_quote_phases(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<Vec<PlanPhaseTemplate>> {
        let mut conn = self.store.get_conn().await?;
        quote_phases_tx(&mut conn, tenant_id, quote_id).await
    }

    /// Replaces a draft quote's phases, written on the subscription it converts to, and the
    /// quote's document with them: what a recipient signs states its ramp (R-155).
    pub(in crate::services) async fn set_quote_phases(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        phases: Vec<PlanPhaseTemplate>,
    ) -> StoreResult<Vec<PlanPhaseTemplate>> {
        self.store
            .transaction(|conn| {
                async move {
                    lock_draft_tx(conn, tenant_id, quote_id, "phases are").await?;
                    let term = db(QuoteTermRow::find(conn, tenant_id, quote_id).await)?
                        .as_ref()
                        .map(QuoteTerm::from_row);
                    let written = write_quote_schedule_tx(
                        conn,
                        tenant_id,
                        quote_id,
                        QuoteSchedule { phases, term },
                    )
                    .await?;
                    crate::repositories::quote_signing::refresh_quote_document_tx(
                        conn, tenant_id, quote_id,
                    )
                    .await?;
                    Ok(written.phases)
                }
                .scope_boxed()
            })
            .await
    }
}

/// The quote locked for a change of its `what` ("term is"), which only a draft takes: what was
/// sent is signed as it was.
async fn lock_draft_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    what: &str,
) -> StoreResult<()> {
    let quote = db(diesel_models::quotes::QuoteRow::find_by_id_for_update(
        conn, tenant_id, quote_id,
    )
    .await)?;
    if quote.status != diesel_models::enums::QuoteStatusEnum::Draft {
        return Err(invalid(format!(
            "a quote's {what} set while it is a draft: what was sent is signed as it was"
        )));
    }
    Ok(())
}

/// Writes a quote's phases and term as the subscription it converts to bills them, against its
/// stored lines and dates: list rates resolved, products to make made, each checked to convert
/// (R-155, ADR-0022 §2). The caller locks the quote and refreshes its document.
pub(crate) async fn write_quote_schedule_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    schedule: QuoteSchedule,
) -> StoreResult<QuoteSchedule> {
    let QuoteSchedule { mut phases, term } = schedule;
    for phase in &mut phases {
        crate::services::subscriptions::phases::name_seats_tx(
            conn,
            tenant_id,
            &mut phase.terms.min_seats,
        )
        .await?;
    }
    let mut detailed =
        crate::repositories::quotes::detailed_quote_tx(conn, tenant_id, quote_id).await?;
    validate_tx(
        conn,
        tenant_id,
        detailed.quote.plan_version_id,
        &mut phases,
        true,
    )
    .await?;
    let fees: Vec<_> = detailed
        .components
        .iter()
        .map(|c| (c.price_component_id, c.list_fee.as_ref().unwrap_or(&c.fee)))
        .collect();
    price_list_rates(
        &mut phases,
        &fees,
        crate::domain::subscription_phases::precision_of(&detailed.quote.currency),
    )?;
    check_quote_schedule(&detailed, &phases)?;
    detailed.phases = phases.clone();
    detailed.term = term.clone();
    check_quote_term(&detailed, false)?;

    let now = common_clock::now().naive_utc();
    let mut rows = Vec::new();
    for (seq, phase) in phases.iter().enumerate() {
        rows.push(QuotePhaseRow {
            id: uuid::Uuid::now_v7(),
            tenant_id,
            quote_id,
            seq: seq_of(seq),
            offset_months: i32::try_from(phase.offset_months).unwrap_or(i32::MAX),
            label: phase.label.clone(),
            terms: terms_json(phase)?,
            created_at: now,
        });
    }
    db(QuotePhaseRow::replace_for_quote(conn, &tenant_id, quote_id, &rows).await)?;
    let row = term.as_ref().map(|term| QuoteTermRow {
        quote_id,
        tenant_id,
        term_months: i32::try_from(term.term_months).unwrap_or(i32::MAX),
        auto_renew: term.auto_renew,
        renewal_months: i32::try_from(term.renewal_months).unwrap_or(i32::MAX),
        notice_days: i32::try_from(term.notice_days).unwrap_or(i32::MAX),
        uplift_percent: term.uplift_percent,
        updated_at: now,
        cancellation: term.cancellation.columns().0,
        termination_fee_subunit: term.cancellation.columns().1,
        termination_fee_percent: term.cancellation.columns().2,
    });
    db(QuoteTermRow::replace(conn, tenant_id, quote_id, row.as_ref()).await)?;
    Ok(QuoteSchedule { phases, term })
}

/// A fee by plan component: its name, the months of each cadence it bills on, and whether it
/// counts seats (a phase's floor changes it).
struct PeriodicFee {
    component: Option<PriceComponentId>,
    name: String,
    months: Vec<u32>,
    seats: bool,
}

fn template_fees(
    components: &[crate::domain::price_components::PriceComponent],
) -> Vec<PeriodicFee> {
    components
        .iter()
        .map(|component| {
            let mut months: Vec<u32> = component
                .prices
                .iter()
                .filter(|price| !crate::domain::price_cells::cadence_free(&price.pricing))
                .map(|price| price.cadence.as_months())
                .collect();
            months.sort_unstable();
            months.dedup();
            PeriodicFee {
                component: Some(component.id),
                name: component.name.clone(),
                months,
                seats: matches!(
                    component.fee_structure,
                    Some(crate::domain::prices::FeeStructure::Slot { .. })
                ),
            }
        })
        .collect()
}

fn quote_fees(quote: &DetailedQuote) -> Vec<PeriodicFee> {
    quote
        .components
        .iter()
        .map(|component| PeriodicFee {
            component: component.price_component_id,
            name: component.name.clone(),
            months: u32::try_from(component.period.as_months())
                .ok()
                .filter(|months| *months > 0)
                .into_iter()
                .collect(),
            seats: matches!(component.fee, SubscriptionFee::Slot { .. }),
        })
        .collect()
}

/// A phase at an offset starts on a renewal of every fee it changes, whatever cadence it is sold
/// on: its offset is a whole number of each of their periods (R-154). A phase from a switch on
/// prices another plan's fees, checked when it is written.
fn on_every_period(phases: &[PlanPhaseTemplate], fees: &[PeriodicFee]) -> StoreResult<()> {
    for phase in phases
        .iter()
        .take_while(|phase| phase.terms.plan.is_none())
        .filter(|phase| phase.offset_months > 0)
    {
        let changed = fees.iter().filter(|fee| {
            (fee.seats && !phase.terms.min_seats.is_empty())
                || phase
                    .terms
                    .components
                    .iter()
                    .any(|c| c.plan_component.is_some() && c.plan_component == fee.component)
        });
        for fee in changed {
            if let Some(months) = fee
                .months
                .iter()
                .find(|months| !phase.offset_months.is_multiple_of(**months))
            {
                return Err(invalid(format!(
                    "{} is billed every {months} months: a phase at {} months does not start one of its periods",
                    fee.name, phase.offset_months
                )));
            }
        }
    }
    Ok(())
}

/// What a quote's phases need for the subscription it converts to to bill them as signed: each
/// on a renewal of the fees it changes, and renewals on the billing start's day (R-155).
pub(crate) fn check_quote_schedule(
    quote: &DetailedQuote,
    phases: &[PlanPhaseTemplate],
) -> StoreResult<()> {
    if phases.iter().all(|phase| phase.offset_months == 0) {
        return Ok(());
    }
    on_every_period(phases, &quote_fees(quote))?;
    let quote = &quote.quote;
    if let Some(anchor) = quote.billing_day_anchor {
        let on_start = quote.trial_duration_days.unwrap_or(0) == 0
            && quote
                .billing_start_date
                .is_some_and(|start| i32::try_from(start.day()).ok() == Some(anchor));
        if !on_start {
            return Err(invalid(
                "a quote with phases renews on its billing start's day: remove its billing day anchor",
            ));
        }
    }
    Ok(())
}

/// What a quote's term needs for the subscription it converts to to renew as signed (ADR-0022
/// §2): its ends on a renewal of every recurring fee, on the billing start's day, after today.
pub(crate) fn check_quote_term(quote: &DetailedQuote, sending: bool) -> StoreResult<()> {
    let Some(term) = &quote.term else {
        return Ok(());
    };
    let q = &quote.quote;
    if q.billing_end_date.is_some() {
        return Err(invalid(
            "a quote with a contract term ends with it: remove its end date",
        ));
    }
    if !(1..=120).contains(&term.term_months) || !(1..=120).contains(&term.renewal_months) {
        return Err(invalid("a term and its renewal last 1 to 120 months"));
    }
    for fee in quote_fees(quote) {
        for months in &fee.months {
            for (what, length) in [("term", term.term_months), ("renewal", term.renewal_months)] {
                if !length.is_multiple_of(*months) {
                    return Err(invalid(format!(
                        "{} is billed every {months} months: a {length}-month {what} does not end one of its periods",
                        fee.name
                    )));
                }
            }
        }
    }
    if let Some(anchor) = q.billing_day_anchor {
        let on_start = q
            .billing_start_date
            .is_some_and(|start| i32::try_from(start.day()).ok() == Some(anchor));
        if !on_start {
            return Err(invalid(
                "a quote with a contract term renews on its billing start's day: remove its billing day anchor",
            ));
        }
    }
    if u64::from(term.notice_days) >= u64::from(term.term_months) * 28 {
        return Err(invalid("the notice is shorter than the term"));
    }
    term.cancellation.validate().map_err(invalid)?;
    if sending
        && let Some(start) = q.billing_start_date
        && start
            .checked_add_months(Months::new(term.term_months))
            .is_some_and(|end| end <= common_clock::now().date_naive())
    {
        return Err(invalid("the contract term has already ended"));
    }
    Ok(())
}

async fn components_of(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
) -> StoreResult<HashMap<PriceComponentId, String>> {
    Ok(
        db(PriceComponentRow::list_by_plan_version_id(conn, tenant_id, plan_version_id).await)?
            .into_iter()
            .map(|component| (component.id, component.name))
            .collect(),
    )
}

/// What the phase at offset 0 prices into the creation's own rows: a plan charge by one amount
/// or a share of its list price. Everything else it states is a phase from the billing start.
fn baked(component: &crate::domain::subscription_phases::PhaseComponent) -> bool {
    component.plan_component.is_some()
        && component.product.is_none()
        && !component.removed
        && component.price_entry.is_none()
        && (component.price.is_some() || component.fee.is_some() || component.list_rate.is_some())
}

/// Which of a template's or quote's `phases` a creation writes as phases: every later one, and the
/// one at offset 0 when it states more than the creation's rows take (R-193).
pub(crate) fn written_as_phases(phases: Vec<PlanPhaseTemplate>) -> Vec<PlanPhaseTemplate> {
    phases
        .into_iter()
        .filter(|phase| phase.offset_months > 0 || starts_as_phase(&phase.terms))
        .collect()
}

/// Whether the phase at offset 0 states more than the creation's rows take ([`baked`]): it is
/// then also written as a phase from the billing start (R-193).
pub(crate) fn starts_as_phase(terms: &crate::domain::subscription_phases::PhaseTerms) -> bool {
    terms.components.iter().any(|component| !baked(component))
        || !terms.add_ons.is_empty()
        || !terms.promotions.is_empty()
}

/// Phases at offsets, charges by plan component of the plan version or of a plan a phase before
/// switched to, or by the product a phase adds (R-190). What offset 0 prices into the creation's
/// rows, every later phase restates: a charge it leaves as sold, at its list price.
async fn validate_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    phases: &mut [PlanPhaseTemplate],
    make_products: bool,
) -> StoreResult<()> {
    let mut components = components_of(conn, tenant_id, plan_version_id).await?;
    let own: Vec<PriceComponentId> = components.keys().copied().collect();
    let mut previous: Option<u32> = None;
    for phase in phases.iter_mut() {
        if previous.is_some_and(|offset| offset >= phase.offset_months) {
            return Err(invalid("phases at offsets start one after another"));
        }
        previous = Some(phase.offset_months);
        let terms = &mut phase.terms;
        if terms.prorated {
            return Err(invalid("phases at offsets start on renewals"));
        }
        if make_products {
            crate::services::subscriptions::phases::make_new_products_tx(
                conn,
                tenant_id,
                plan_version_id,
                terms,
            )
            .await?;
        }
        if let Some(plan) = &mut terms.plan {
            if phase.offset_months == 0 {
                return Err(invalid("nothing switches plan at offset 0: sell that plan"));
            }
            plan.name = Some(
                db(PlanRow::get_with_version(conn, plan.plan_version_id, tenant_id).await)?
                    .plan
                    .name,
            );
            components.extend(components_of(conn, tenant_id, plan.plan_version_id).await?);
        }
        for component in &mut terms.components {
            let pricing = component.pricing().map_err(Report::new)?;
            if component.product.is_some()
                && matches!(
                    pricing,
                    crate::domain::subscription_phases::PhasePricing::Kept
                )
            {
                return Err(invalid(
                    "a charge a phase adds is priced in every phase stating it: it has no price before",
                ));
            }
            if let Some(rate) = component.list_rate {
                crate::services::subscriptions::phases::validate_price(rate)?;
                if !component.plan_component.is_some_and(|id| own.contains(&id)) {
                    return Err(invalid(
                        "a share of the list price prices a fee of the template's own plan",
                    ));
                }
            }
            component
                .price
                .map(crate::services::subscriptions::phases::validate_price)
                .transpose()?;
            if component.product.is_some() {
                if component.lineage.is_some() || component.plan_component.is_some() {
                    return Err(invalid(
                        "a charge a phase adds is named by its product alone",
                    ));
                }
                if component
                    .name
                    .as_deref()
                    .is_none_or(|n| n.trim().is_empty())
                {
                    return Err(invalid("a charge a phase adds has a name"));
                }
                continue;
            }
            match component.plan_component.and_then(|id| components.get(&id)) {
                Some(name) if component.lineage.is_none() => component.name = Some(name.clone()),
                _ => {
                    return Err(invalid(
                        "a phase at an offset names each fee by a plan component of its plan",
                    ));
                }
            }
        }
        let mut add_ons = std::collections::HashSet::new();
        for add_on in &mut terms.add_ons {
            add_on.pricing().map_err(Report::new)?;
            add_on
                .price
                .map(crate::services::subscriptions::phases::validate_price)
                .transpose()?;
            if add_on.quantity == 0 || !add_ons.insert(add_on.add_on_id) {
                return Err(invalid(
                    "a phase names each add-on once, with a quantity of at least one",
                ));
            }
            add_on.name = Some(
                db(
                    diesel_models::add_ons::AddOnRow::get_by_id(conn, tenant_id, add_on.add_on_id)
                        .await,
                )?
                .name,
            );
        }
        for promotion in &terms.promotions {
            crate::services::phase_offers::validate(promotion)?;
        }
    }
    if let Some(first) = phases.first().filter(|phase| phase.offset_months == 0) {
        if first.terms.minimum != PhaseMinimum::Kept {
            return Err(invalid(
                "the plan's minimum is its own: a later phase sets another",
            ));
        }
        // What offset 0 prices goes into the creation's rows: a later phase that leaves a charge
        // as sold bills it at its list price again, stated as a share of 1 of it.
        let baked_components: Vec<_> = first
            .terms
            .components
            .iter()
            .filter(|c| baked(c))
            .map(|c| (c.plan_component, c.name.clone()))
            .collect();
        let floors: Vec<_> = first
            .terms
            .min_seats
            .iter()
            .map(|s| s.quantity_id)
            .collect();
        for later in phases[1..]
            .iter_mut()
            .take_while(|phase| phase.terms.plan.is_none())
        {
            for (plan_component, name) in &baked_components {
                if !later
                    .terms
                    .components
                    .iter()
                    .any(|l| l.plan_component == *plan_component)
                {
                    later.terms.components.push(PhaseComponent {
                        plan_component: *plan_component,
                        list_rate: Some(rust_decimal::Decimal::ONE),
                        name: name.clone(),
                        ..PhaseComponent::default()
                    });
                }
            }
            if !floors.iter().all(|quantity_id| {
                later
                    .terms
                    .min_seats
                    .iter()
                    .any(|l| l.quantity_id == *quantity_id)
            }) {
                return Err(invalid(format!(
                    "the phase at {} months sets no seat floor where the first sets one: give each later phase its seats",
                    later.offset_months
                )));
            }
        }
    }
    Ok(())
}

/// The plan version's template, in order.
pub(crate) async fn template_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
) -> StoreResult<Vec<PlanPhaseTemplate>> {
    db(PlanVersionPhaseRow::list_for_version(conn, &tenant_id, plan_version_id).await)?
        .into_iter()
        .map(|row| template_of(row.offset_months, row.label, row.terms))
        .collect()
}

/// The phases a subscription on `plan_version_id` is created with: `asked`, checked as a
/// template is, else the version's template (R-193).
pub(crate) async fn creation_phases_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    asked: Option<Vec<PlanPhaseTemplate>>,
    make_products: bool,
) -> StoreResult<Vec<PlanPhaseTemplate>> {
    let Some(mut phases) = asked else {
        return template_tx(conn, tenant_id, plan_version_id).await;
    };
    for phase in &mut phases {
        crate::services::subscriptions::phases::name_seats_tx(
            conn,
            tenant_id,
            &mut phase.terms.min_seats,
        )
        .await?;
    }
    validate_tx(conn, tenant_id, plan_version_id, &mut phases, make_products).await?;
    let components = crate::repositories::price_components::price_components_of(
        conn,
        plan_version_id,
        tenant_id,
    )
    .await?;
    on_every_period(&phases, &template_fees(&components))?;
    Ok(phases)
}

/// The quote's phases, in order.
pub(crate) async fn quote_phases_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> StoreResult<Vec<PlanPhaseTemplate>> {
    db(QuotePhaseRow::list_for_quote(conn, &tenant_id, quote_id).await)?
        .into_iter()
        .map(|row| template_of(row.offset_months, row.label, row.terms))
        .collect()
}

/// Each of `fees` (by plan component) as the phase at offset 0 of `phases` prices it into the
/// creation's rows ([`baked`]) and floors it: none for one it leaves as it is. Refused when that
/// phase names a plan component none of them has, or prices one by tiers or packages by one
/// amount (R-154, R-155).
pub(crate) fn priced_at_start(
    phases: &[PlanPhaseTemplate],
    fees: &[(Option<PriceComponentId>, &SubscriptionFee)],
    precision: u32,
) -> StoreResult<Vec<Option<SubscriptionFee>>> {
    let Some(first) = phases.iter().find(|phase| phase.offset_months == 0) else {
        return Ok(vec![None; fees.len()]);
    };
    let mut first = [first.clone()];
    price_list_rates(&mut first, fees, precision)?;
    let terms = &first[0].terms;
    if let Some(missing) = terms
        .components
        .iter()
        .filter_map(|c| c.plan_component)
        .find(|id| !fees.iter().any(|(component, _)| *component == Some(*id)))
    {
        return Err(invalid(format!(
            "the first phase prices plan component {missing}, which the subscription does not have"
        )));
    }
    fees.iter()
        .map(|(component, fee)| {
            let priced_by = terms
                .components
                .iter()
                .find(|c| baked(c) && c.plan_component == *component);
            let mut priced = match priced_by {
                Some(c) if c.fee.is_some() => c.fee.clone().unwrap_or_else(|| (*fee).clone()),
                Some(c) if c.list_rate.is_some() => {
                    fee.scaled(c.list_rate.unwrap_or(rust_decimal::Decimal::ONE), precision)
                }
                Some(c) => crate::domain::subscription_phases::repriced(
                    fee,
                    c.price.unwrap_or_default(),
                )
                .ok_or_else(|| {
                    invalid(format!(
                        "plan component {} is priced by tiers or packages: give the phase a price of it",
                        component.map_or_else(String::new, |id| id.to_string())
                    ))
                })?,
                None => (*fee).clone(),
            };
            let floor = terms.min_seats.iter().find(|s| s.counts(&priced)).cloned();
            if let SubscriptionFee::Slot { min_slots, .. } = &mut priced
                && let Some(floor) = floor
            {
                *min_slots = Some(min_slots.map_or(floor.slots, |min| min.max(floor.slots)));
            }
            Ok((serde_json::to_value(&priced).ok() != serde_json::to_value(*fee).ok())
                .then_some(priced))
        })
        .collect()
}

/// Each share of a list price in `phases` resolved against the fee its plan component lists in
/// `fees`, in the subscription's or quote's currency (R-154): an amount for a fee priced by one,
/// else (a capacity too) the whole fee, every amount of it scaled (R-191).
pub(crate) fn price_list_rates(
    phases: &mut [PlanPhaseTemplate],
    fees: &[(Option<PriceComponentId>, &SubscriptionFee)],
    precision: u32,
) -> StoreResult<()> {
    for component in phases
        .iter_mut()
        .flat_map(|phase| &mut phase.terms.components)
    {
        let Some(rate) = component.list_rate else {
            continue;
        };
        let id = component.plan_component;
        let fee = fees
            .iter()
            .find(|(of, _)| of.is_some() && *of == id)
            .map(|(_, fee)| *fee)
            .ok_or_else(|| {
                invalid(format!(
                    "a phase prices plan component {} as a share of its list price, which the subscription does not have",
                    id.map_or_else(String::new, |id| id.to_string())
                ))
            })?;
        component.list_rate = None;
        match crate::domain::subscription_phases::shared_price_of(fee) {
            Some(list) => {
                component.price = Some(crate::domain::subscription_phases::scaled_price_of(
                    fee, list, rate, precision,
                ));
            }
            // The whole list price, whatever prices it: a charge a later phase leaves as sold.
            None if rate == rust_decimal::Decimal::ONE => {
                component.fee = Some((*fee).clone());
            }
            None => {
                component.fee = Some(fee.share_of(rate, precision).ok_or_else(|| {
                    invalid(format!(
                        "plan component {} is priced by its events: a phase prices it by an amount of its own, not a share",
                        id.map_or_else(String::new, |id| id.to_string())
                    ))
                })?);
            }
        }
    }
    Ok(())
}

/// The phases of a template or quote a creation writes ([`written_as_phases`]) for the
/// subscription just inserted, on its renewals from its billing start (a free trial's end); the
/// phase at offset 0 without what the creation's rows took (R-193).
pub(in crate::services) async fn materialize_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    subscription: &SubscriptionRowNew,
    free_trial_days: Option<u32>,
    phases: &[PlanPhaseTemplate],
) -> StoreResult<()> {
    let mut billing_start = subscription
        .billing_start_date
        .unwrap_or(subscription.start_date);
    if let Some(days) = free_trial_days {
        billing_start += chrono::Duration::days(i64::from(days));
    }
    let loaded = crate::services::evaluate::load::load_facts(
        conn,
        subscription.tenant_id,
        subscription.id,
        billing_start,
        None,
    )
    .await?;
    // After the phase a trial offer's fallback wrote, if any.
    let first_seq = crate::services::subscriptions::phases::list_phases_tx(
        conn,
        subscription.tenant_id,
        subscription.id,
    )
    .await?
    .len();
    for (seq, template) in written_as_phases(phases.to_vec()).iter().enumerate() {
        let due = billing_start
            .checked_add_months(Months::new(template.offset_months))
            .ok_or_else(|| invalid("a phase's start is out of range"))?;
        // Its first renewal from then: a billing day anchor may move the subscription's renewals.
        let start = billing_core::evaluate::renewal_on_or_after(
            &loaded.facts,
            due,
            due.and_time(chrono::NaiveTime::MIN).and_utc(),
        )
        .unwrap_or(due);
        let mut terms = template.terms.clone();
        if template.offset_months == 0 {
            terms.components.retain(|component| !baked(component));
            terms.min_seats.clear();
        }
        crate::services::subscriptions::phases::write_phase_tx(
            services,
            conn,
            actor,
            subscription.tenant_id,
            subscription.id,
            u32::try_from(first_seq + seq).unwrap_or(u32::MAX),
            &SubscriptionPhaseInput {
                start_date: start,
                label: template.label.clone(),
                terms,
            },
        )
        .await?;
    }
    crate::services::phase_offers::sync_tx(
        services,
        conn,
        actor,
        subscription.tenant_id,
        subscription.id,
    )
    .await
}
