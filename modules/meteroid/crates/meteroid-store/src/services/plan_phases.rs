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
use diesel_models::trial_offers::{
    PlanVersionPhaseRow, PlanVersionTermRow, QuotePhaseRow, QuoteTermRow,
};
use error_stack::Report;
use meteroid_domain::subscription_phases::{baked, price_list_rates};
use std::collections::HashMap;

use crate::services::Services;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::quotes::{DetailedQuote, QuoteSchedule};
use meteroid_domain::subscription_components::SubscriptionFee;
use meteroid_domain::subscription_phases::{
    PhaseComponent, PhaseMinimum, QuoteTerm, SubscriptionPhaseInput,
};
use meteroid_domain::trial_offers::PlanPhaseTemplate;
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
                    validate_tx(conn, tenant_id, plan_version_id, &mut phases, true, true).await?;
                    on_every_period(&phases, &template_fees(&components))?;
                    refuse_ambiguous_amounts(&phases, &components)?;
                    promotions_givable_in(
                        &phases,
                        &meteroid_domain::price_cells::currencies(&components),
                    )?;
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

    pub(in crate::services) async fn get_plan_version_term(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
    ) -> StoreResult<Option<QuoteTerm>> {
        let mut conn = self.store.get_conn().await?;
        plan_version_term_tx(&mut conn, tenant_id, plan_version_id).await
    }

    /// Replaces a draft version's default term, or removes it: checked against the version's
    /// fees, as a quote's term is (ADR-0022 §2).
    pub(in crate::services) async fn set_plan_version_term(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
        term: Option<QuoteTerm>,
    ) -> StoreResult<Option<QuoteTerm>> {
        self.store
            .transaction(|conn| {
                async move {
                    let version =
                        db(diesel_models::plan_versions::PlanVersionRow::select_for_update_by_id_and_tenant(
                            conn,
                            plan_version_id,
                            tenant_id,
                        )
                        .await)?;
                    if !version.is_draft_version {
                        return Err(invalid(
                            "a published version's default term is kept: change it in a draft version",
                        ));
                    }
                    let row = match &term {
                        Some(term) => {
                            let components = {
                                use crate::repositories::price_components::PriceComponentInterface;
                                self.store
                                    .list_price_components_with_conn(conn, plan_version_id, tenant_id)
                                    .await?
                            };
                            let fees = template_fees(&components);
                            term.check(fees.iter().map(|fee| (fee.name.as_str(), fee.months.as_slice())))
                                .map_err(invalid)?;
                            let (cancellation, fee_subunit, fee_percent) = term.cancellation.columns();
                            Some(PlanVersionTermRow {
                                plan_version_id,
                                tenant_id,
                                term_months: i32::try_from(term.term_months).unwrap_or(i32::MAX),
                                auto_renew: term.auto_renew,
                                renewal_months: i32::try_from(term.renewal_months)
                                    .unwrap_or(i32::MAX),
                                notice_days: i32::try_from(term.notice_days).unwrap_or(i32::MAX),
                                uplift_percent: term.uplift_percent,
                                cancellation,
                                termination_fee_subunit: fee_subunit,
                                termination_fee_percent: fee_percent,
                                updated_at: common_clock::now().naive_utc(),
                            })
                        }
                        None => None,
                    };
                    db(PlanVersionTermRow::replace(conn, tenant_id, plan_version_id, row.as_ref())
                        .await)?;
                    Ok(term)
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

pub(crate) async fn plan_version_term_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
) -> StoreResult<Option<QuoteTerm>> {
    Ok(
        db(PlanVersionTermRow::find(conn, tenant_id, plan_version_id).await)?
            .as_ref()
            .map(QuoteTerm::from_plan_row),
    )
}

/// The term a creation asks, its plan version's default resolved: with whether it is the default.
pub(crate) async fn creation_term_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    asked: &meteroid_domain::CreationTerm,
) -> StoreResult<Option<(QuoteTerm, bool)>> {
    use meteroid_domain::CreationTerm;
    Ok(match asked {
        CreationTerm::Plan => plan_version_term_tx(conn, tenant_id, plan_version_id)
            .await?
            .map(|term| (term, true)),
        CreationTerm::None => None,
        CreationTerm::Own(term) => Some((term.clone(), false)),
    })
}

/// The term a quote converts with: its own only, so what is billed is what was signed. The editor
/// starts a new quote with its plan version's default.
pub(crate) async fn converted_quote_term_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> StoreResult<Option<QuoteTerm>> {
    Ok(
        crate::repositories::quotes::detailed_quote_tx(conn, tenant_id, quote_id)
            .await?
            .term,
    )
}

/// The quote locked for a change of its `what` ("term is"), which only a draft takes: what was
/// sent is signed as it was.
pub(crate) async fn lock_draft_tx(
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
        false,
    )
    .await?;
    // A share is of the line as sold, its discount in: what the subscription bills from the start
    // and a creation reads it against.
    let fees: Vec<_> = detailed
        .components
        .iter()
        .map(|c| (c.price_component_id, &c.fee))
        .collect();
    price_list_rates(
        &mut phases,
        &fees,
        meteroid_domain::subscription_phases::precision_of(&detailed.quote.currency),
    )?;
    check_quote_schedule(&detailed, &phases)?;
    promotions_givable_in(&phases, std::slice::from_ref(&detailed.quote.currency))?;
    for fee in phases
        .iter()
        .flat_map(|phase| &phase.terms.components)
        .filter_map(|component| component.start_fee.as_deref())
    {
        if !detailed
            .components
            .iter()
            .any(|c| c.price_component_id.is_none() && c.name.trim() == fee.trim())
        {
            return Err(invalid(format!(
                "{fee}: a phase prices a fee the quote sells besides the plan's"
            )));
        }
    }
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
    components: &[meteroid_domain::price_components::PriceComponent],
) -> Vec<PeriodicFee> {
    components
        .iter()
        .map(|component| {
            let mut months: Vec<u32> = component
                .prices
                .iter()
                .filter(|price| !meteroid_domain::price_cells::cadence_free(&price.pricing))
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
                    Some(meteroid_domain::prices::FeeStructure::Slot { .. })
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
            months: component.period.recurring_months().into_iter().collect(),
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
                || phase.terms.components.iter().any(|c| {
                    (c.plan_component.is_some() && c.plan_component == fee.component)
                        || (fee.component.is_none()
                            && c.start_fee.as_deref().map(str::trim) == Some(fee.name.trim()))
                })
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
    let fees = quote_fees(quote);
    term.check(
        fees.iter()
            .map(|fee| (fee.name.as_str(), fee.months.as_slice())),
    )
    .map_err(invalid)?;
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

/// Phases at offsets, charges by plan component of the plan version or of a plan a phase before
/// switched to, or by the product a phase adds (R-190). What offset 0 prices into the creation's
/// rows, every later phase restates: a charge it leaves as sold, at its list price.
async fn validate_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    phases: &mut [PlanPhaseTemplate],
    make_products: bool,
    // A template's or a creation's: it may price a fee by option and currency.
    template: bool,
) -> StoreResult<()> {
    let mut components = components_of(conn, tenant_id, plan_version_id).await?;
    let own: Vec<PriceComponentId> = components.keys().copied().collect();
    let mut previous: Option<u32> = None;
    // From a switch on, the plan switched to bills: the start's fees end there.
    let mut switched = false;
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
            // As a subscription's phase: a switch bills the new plan's charges, at most repriced.
            if terms
                .components
                .iter()
                .any(|c| c.removed || c.product.is_some() || c.start_fee.is_some())
            {
                return Err(invalid(
                    "a phase switching plan bills the new plan's charges: add or remove charges in a later phase",
                ));
            }
            switched = true;
        }
        for component in &mut terms.components {
            let pricing = component.pricing().map_err(Report::new)?;
            if component.product.is_some()
                && matches!(
                    pricing,
                    meteroid_domain::subscription_phases::PhasePricing::Kept
                )
            {
                return Err(invalid(
                    "a charge a phase adds is priced in every phase stating it: it has no price before",
                ));
            }
            if !component.cells.is_empty() {
                if !template {
                    return Err(invalid(
                        "a quote's phase prices by amounts in its currency: prices by option and currency are a plan's",
                    ));
                }
                if !component.plan_component.is_some_and(|id| own.contains(&id)) {
                    return Err(invalid(
                        "prices by option and currency price a fee of the template's own plan",
                    ));
                }
                let mut seen = std::collections::HashSet::new();
                for cell in &mut component.cells {
                    cell.currency = cell.currency.trim().to_ascii_uppercase();
                    match &cell.price {
                        // A price of its own is in the cell's currency, as a subscription's is
                        // in its own.
                        meteroid_domain::price_components::PriceEntry::New(input) => {
                            if !input.currency.trim().eq_ignore_ascii_case(&cell.currency) {
                                return Err(invalid(format!(
                                    "a price by option and currency is in its cell's currency, {}",
                                    cell.currency
                                )));
                            }
                        }
                        meteroid_domain::price_components::PriceEntry::Existing(price_id) => {
                            let price =
                                db(diesel_models::prices::PriceRow::find_by_id_and_tenant_id(
                                    conn, *price_id, tenant_id,
                                )
                                .await)?;
                            if !price.currency.trim().eq_ignore_ascii_case(&cell.currency) {
                                return Err(invalid(format!(
                                    "a catalog price by option and currency is in its cell's currency, {}",
                                    cell.currency
                                )));
                            }
                        }
                    }
                    if !seen.insert((cell.option, cell.currency.clone())) {
                        return Err(invalid(format!(
                            "a phase prices a fee once in {} for each option",
                            cell.currency
                        )));
                    }
                }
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
            if let Some(fee) = &component.start_fee {
                if component.lineage.is_some()
                    || component.plan_component.is_some()
                    || component.product.is_some()
                    || component.list_rate.is_some()
                {
                    return Err(invalid(
                        "a fee sold at the start is named by its name alone, priced by an amount or a price",
                    ));
                }
                if phase.offset_months == 0 || switched {
                    return Err(invalid(
                        "a fee sold at the start is priced by a later phase, before any plan switch",
                    ));
                }
                if fee.trim().is_empty() {
                    return Err(invalid("a fee sold at the start is named"));
                }
                component.name = Some(fee.trim().to_string());
                continue;
            }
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

/// An amount names one price: a template prices a plan charge sold at several (by option,
/// currency or cadence) as a share of its list price, else one figure would bill 10 a month in
/// one option and 10 a year in another. On a plan sold in several currencies it prices every
/// fee so, and sets no minimum or add-on amount (R-154).
pub(crate) fn refuse_ambiguous_amounts(
    phases: &[PlanPhaseTemplate],
    components: &[meteroid_domain::price_components::PriceComponent],
) -> StoreResult<()> {
    for phase in phases {
        for component in &phase.terms.components {
            if component.list_rate.is_some() || component.removed {
                continue;
            }
            let Some(sold) = component
                .plan_component
                .and_then(|id| components.iter().find(|c| c.id == id))
            else {
                continue;
            };
            if !component.cells.is_empty() {
                every_cell_priced(phase, component, sold)?;
                continue;
            }
            if sold.prices.len() > 1 {
                return Err(invalid(format!(
                    "{} is sold at several prices (by option, currency or cadence): a template prices it by option and currency, or as a share of its list price",
                    sold.name
                )));
            }
        }
    }
    let currencies = meteroid_domain::price_cells::currencies(components);
    if currencies.len() < 2 {
        return Ok(());
    }
    if phases
        .iter()
        .flat_map(|phase| &phase.terms.components)
        .any(|component| {
            component.list_rate.is_none() && component.cells.is_empty() && !component.removed
        })
    {
        return Err(invalid(format!(
            "the plan is sold in {}: a template prices each fee by option and currency, or as a share of its list price",
            currencies.join(", ")
        )));
    }
    if phases.iter().any(|phase| {
        matches!(phase.terms.minimum, PhaseMinimum::Amount { .. })
            || phase.terms.add_ons.iter().any(|add_on| {
                add_on.price.is_some() || add_on.fee.is_some() || add_on.price_entry.is_some()
            })
    }) {
        return Err(invalid(format!(
            "the plan is sold in {}: a template's minimum and add-on prices are set on each subscription, not in an amount",
            currencies.join(", ")
        )));
    }
    Ok(())
}

/// A fee a phase prices by option and currency has one amount for each option and currency the
/// plan sells it in, and none for another: a subscription finds its own, whichever it buys.
fn every_cell_priced(
    phase: &PlanPhaseTemplate,
    component: &PhaseComponent,
    sold: &meteroid_domain::price_components::PriceComponent,
) -> StoreResult<()> {
    let currency_of = |price_id| {
        sold.prices
            .iter()
            .find(|price| price.id == price_id)
            .map(|price| price.currency.trim().to_ascii_uppercase())
    };
    let mut sold_in: Vec<_> = sold
        .option_prices
        .iter()
        .filter_map(|cell| currency_of(cell.price_id).map(|currency| (cell.option_id, currency)))
        .collect();
    sold_in.sort();
    sold_in.dedup();
    let mut priced: Vec<_> = component
        .cells
        .iter()
        .map(|cell| (cell.option, cell.currency.trim().to_ascii_uppercase()))
        .collect();
    priced.sort();
    let at = phase_name(phase);
    if let Some((_, currency)) = sold_in.iter().find(|cell| !priced.contains(cell)) {
        return Err(invalid(format!(
            "{}: {at} has no price in {currency} for an option the plan sells it in",
            sold.name
        )));
    }
    if let Some((_, currency)) = priced.iter().find(|cell| !sold_in.contains(cell)) {
        return Err(invalid(format!(
            "{}: {at} prices it in {currency} for an option the plan does not sell it in",
            sold.name
        )));
    }
    Ok(())
}

/// Refuses publishing a version whose template no longer fits its prices: amounts copied from
/// a version selling a charge at one price onto a draft that sells it in another currency,
/// option or cadence as well (R-154).
pub(crate) async fn ensure_template_fits_prices_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
) -> StoreResult<()> {
    let phases = template_tx(conn, tenant_id, plan_version_id).await?;
    if phases.is_empty() {
        return Ok(());
    }
    let components = crate::repositories::price_components::price_components_of(
        conn,
        plan_version_id,
        tenant_id,
    )
    .await?;
    refuse_ambiguous_amounts(&phases, &components)?;
    promotions_givable_in(
        &phases,
        &meteroid_domain::price_cells::currencies(&components),
    )
}

fn phase_name(phase: &PlanPhaseTemplate) -> String {
    match phase
        .label
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        Some(label) => label.to_string(),
        None => format!("the phase at {} months", phase.offset_months),
    }
}

/// Every phase promotion givable in each currency a subscription may bill in (R-189): a credit
/// in another currency, or a fixed discount with no amount in it, would refuse the creation.
fn promotions_givable_in(phases: &[PlanPhaseTemplate], currencies: &[String]) -> StoreResult<()> {
    use meteroid_domain::errors::NotApplicable;
    use meteroid_domain::offers::GrantDefinition;
    for phase in phases {
        for promotion in &phase.terms.promotions {
            for currency in currencies {
                let currency = currency.trim().to_ascii_uppercase();
                let Some(reason) = crate::services::offers::resolve::definition_not_givable_in(
                    &promotion.definition,
                    &currency,
                ) else {
                    continue;
                };
                let at = phase_name(phase);
                return Err(invalid(match (&promotion.definition, reason) {
                    (GrantDefinition::Credit(credit), NotApplicable::Currency) => format!(
                        "{at}: a promotion gives credit in {}, and a subscription may bill in {currency}",
                        credit.currency
                    ),
                    _ => format!(
                        "{at}: a promotion gives a fixed discount with no amount in {currency}, a currency a subscription may bill in"
                    ),
                }));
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
    // A creation (and a template's preview) may name prices by option and currency: it takes
    // its own option's and currency's.
    validate_tx(
        conn,
        tenant_id,
        plan_version_id,
        &mut phases,
        make_products,
        true,
    )
    .await?;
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

/// Every phase of a template or quote a creation writes for the subscription just inserted, on its
/// renewals from its billing start (a free trial's end). The phase at offset 0 is written whole,
/// its label and the prices and seat floors its rows already took included: applied at the billing
/// start, it changes nothing they bill, and the timeline lists each phase asked (R-193).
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
    let rows = db(
        diesel_models::subscription_components::SubscriptionComponentRow::list_fact_rows(
            conn,
            subscription.id,
        )
        .await,
    )?;
    // After the phase a trial offer's fallback wrote, if any.
    let first_seq = crate::services::subscriptions::phases::list_phases_tx(
        conn,
        subscription.tenant_id,
        subscription.id,
    )
    .await?
    .len();
    for (seq, template) in phases.iter().enumerate() {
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
        resolve_start_fees(&rows, &mut terms)?;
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

/// The fees sold at the start a phase names ([`PhaseComponent::start_fee`]) as the lineages of the
/// rows the creation wrote for them; one it does not sell is refused.
fn resolve_start_fees(
    rows: &[diesel_models::subscription_components::SubscriptionComponentRow],
    terms: &mut meteroid_domain::subscription_phases::PhaseTerms,
) -> StoreResult<()> {
    for component in &mut terms.components {
        let Some(fee) = component.start_fee.take() else {
            continue;
        };
        let row = rows
            .iter()
            .find(|row| {
                row.price_component_id.is_none()
                    && row.lineage_id.is_none()
                    && row.name.trim() == fee.trim()
            })
            .ok_or_else(|| {
                invalid(format!(
                    "{fee}: a phase prices a fee the subscription is sold with besides the plan's"
                ))
            })?;
        component.lineage = Some(crate::services::subscriptions::phases::lineage_of(row));
    }
    Ok(())
}
