//! A quote as v2 reads it: its own fields for a list, and on a single one its charges rendered
//! as plans render theirs, its add-ons, coupons, minimum, price schedule and term, signatures
//! and totals. The webhook worker reads a quote's events through it too.
use super::model::{
    ContractValue, ConversionError, CustomerActions, Quote, QuoteCharge, QuoteChargeOrigin,
    QuoteCountersigner, QuoteInvoicing, QuoteOfferGrants, QuotePhase, QuoteRecipient,
    QuoteRecurringTotal, QuoteSection, QuoteSignature, QuoteSigners, QuoteTerm, QuoteTotals,
    QuoteTrial, QuotedAddOn, VolumeAgreementRef,
};
use crate::v2::Reader;
use crate::v2::charges::{StoredCharge, render};
use crate::v2::offers::{GrantNames, NamedOffer, NoOffer, OfferInput, OfferOfThePlan, offer_refs};
use crate::v2::phase_terms::{PhasePlan, minimum_out, seats_out, terms_out};
use crate::v2::plans::Minimum;
use crate::v2::problem::Problem;
use crate::v2::references::CatalogNames;
use crate::v2::refs::{ReferenceIds, Refs};
use crate::v2::subscriptions::model::AddOnOverride;
use crate::v2::subscriptions::render::fee_charge;
use common_domain::ids::{AddOnId, ManagedQuantityId, PlanId, PlanVersionId, QuoteId, TenantId};
use common_utils::decimals::ToSubunit;
use meteroid_domain::constants::Currencies;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::plan_minimums::MinimumScope;
use meteroid_domain::quotes::{self as domain, DetailedQuote};
use meteroid_domain::{PlanVersionFilter, SubscriptionFee};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::plans::PlansInterfaceAuto;
use meteroid_store::repositories::{ManagedQuantitiesInterface, QuotesInterface};
use rust_decimal::Decimal;
use std::collections::{BTreeMap, HashMap};

/// The plan and version number of each plan version named.
async fn versions(
    reader: &impl Reader,
    tenant_id: TenantId,
    ids: Vec<PlanVersionId>,
) -> Result<HashMap<PlanVersionId, (PlanId, i32)>, Problem> {
    let mut known = HashMap::new();
    for id in ids {
        if known.contains_key(&id) {
            continue;
        }
        let plan = reader.store().get_plan_by_version_id(id, tenant_id).await?;
        let number = plan.version.as_ref().map_or(0, |version| version.version);
        known.insert(id, (plan.plan.id, number));
    }
    Ok(known)
}

fn precision(currency: &str) -> u8 {
    Currencies::resolve_currency_precision(currency).unwrap_or(2)
}

fn minor(amount: Decimal, precision: u8) -> i64 {
    amount.to_subunit_opt(precision).unwrap_or_default()
}

/// A quote's totals in minor units.
pub fn totals_out(totals: &domain::QuoteTotals) -> QuoteTotals {
    let precision = precision(&totals.currency);
    QuoteTotals {
        currency: totals.currency.clone(),
        recurring: totals
            .recurring
            .iter()
            .map(|total| QuoteRecurringTotal {
                cadence: total.period.as_billing_period_opt().map(Into::into),
                amount: minor(total.amount, precision),
                list_amount: minor(total.list_amount, precision),
            })
            .collect(),
        usage: totals.has_usage,
        first_invoice: totals
            .first_invoice_subtotal
            .map(|amount| minor(amount, precision)),
        first_invoice_date: totals.first_invoice_on,
        contract: totals.contract.as_ref().map(|value| ContractValue {
            term_months: value.term_months,
            months: value.months,
            total: minor(value.total, precision),
            committed_total: minor(value.committed_total, precision),
            annual: minor(value.annual, precision),
            years: value
                .years
                .iter()
                .map(|year| minor(*year, precision))
                .collect(),
            phases: value
                .phases
                .iter()
                .map(|phase| phase.map(|amount| minor(amount, precision)))
                .collect(),
        }),
    }
}

/// What a quote's totals read as, best-effort: a quote whose totals cannot be computed still
/// reads.
pub async fn totals(
    reader: &impl Reader,
    tenant_id: TenantId,
    detailed: &DetailedQuote,
) -> Option<QuoteTotals> {
    match reader.services().quote_totals(tenant_id, detailed).await {
        Ok(totals) => Some(totals_out(&totals)),
        Err(error) => {
            log::warn!("no totals for quote {}: {error:?}", detailed.quote.id);
            None
        }
    }
}

pub fn term_out(term: &meteroid_domain::subscription_phases::QuoteTerm) -> QuoteTerm {
    QuoteTerm {
        term_months: term.term_months,
        auto_renew: term.auto_renew,
        renewal_months: Some(term.renewal_months),
        notice_days: term.notice_days,
        uplift_percent: term.uplift_percent,
        cancellation: term.cancellation.into(),
    }
}

/// A quote's own fields, as lists read it.
fn base(
    quote: &domain::Quote,
    refs: &Refs,
    versions: &HashMap<PlanVersionId, (PlanId, i32)>,
) -> Quote {
    let (plan_id, number) = versions
        .get(&quote.plan_version_id)
        .copied()
        .unwrap_or_else(|| (PlanId::default(), 0));
    let timezone_history = refs
        .customer_timezone_history(quote.customer_id)
        .cloned()
        .unwrap_or_default();
    Quote {
        id: quote.id,
        number: quote.quote_number.clone(),
        status: quote.status.into(),
        customer: refs.customer(quote.customer_id),
        plan: refs.plan(plan_id, Some(number), quote.plan_option.clone()),
        currency: quote.currency.clone(),
        start_date: quote.billing_start_date,
        end_date: quote.billing_end_date,
        billing_day_anchor: quote
            .billing_day_anchor
            .and_then(|day| u16::try_from(day).ok()),
        activation: quote.activation_condition.clone().into(),
        trial: quote
            .trial_duration_days
            .and_then(|days| u32::try_from(days).ok())
            .filter(|days| *days > 0)
            .map(|days| QuoteTrial {
                days,
                features_of: quote
                    .trial_plan_id
                    .map(|plan_id| refs.plan(plan_id, None, None).code),
                at_end: quote.trial_end_action.into(),
            }),
        quantities: None,
        levels: None,
        charges: None,
        add_ons: None,
        coupons: None,
        minimum: None,
        phases: None,
        term: None,
        volume_agreement: None,
        totals: None,
        signers: QuoteSigners {
            recipients: quote
                .recipients
                .iter()
                .map(|r| QuoteRecipient {
                    name: r.name.clone(),
                    email: r.email.clone(),
                })
                .collect(),
            countersigners: quote
                .countersigners
                .iter()
                .map(|c| QuoteCountersigner {
                    name: c.name.clone(),
                    email: c.email.clone(),
                    title: c.title.clone(),
                    automatic: c.automatic,
                })
                .collect(),
            level: quote.signature_level.into(),
        },
        signatures: None,
        approval: quote.approval_status.into(),
        customer_actions: CustomerActions {
            questions: quote.allow_questions,
            change_requests: quote.allow_change_requests,
            decline: quote.allow_decline,
        },
        invoicing: QuoteInvoicing {
            net_terms: u32::try_from(quote.net_terms).unwrap_or_default(),
            purchase_order: quote.purchase_order.clone(),
            memo: quote.invoice_memo.clone(),
            auto_finalize: quote.auto_advance_invoices,
            charge_automatically: quote.charge_automatically,
        },
        payment_methods: quote.payment_methods_config.clone().map(Into::into),
        create_subscription_on_acceptance: quote.create_subscription_on_acceptance,
        subscription: quote
            .converted_to_subscription_id
            .map(|id| refs.subscription(id)),
        conversion_error: None,
        offer: None,
        offer_grants: None,
        expires_at: quote.expires_at.map(ApiDateTime::utc),
        timezone: timezone_history
            .zone_at(common_clock::now())
            .name()
            .to_owned(),
        sent_at: quote
            .last_sent_at
            .or(quote.published_at)
            .map(ApiDateTime::utc),
        accepted_at: quote.accepted_at.map(ApiDateTime::utc),
        declined_at: quote.declined_at.map(ApiDateTime::utc),
        decline_reason: quote.decline_reason.clone(),
        converted_at: quote.converted_at.map(ApiDateTime::utc),
        overview: quote.overview.clone(),
        terms: quote.terms_and_services.clone(),
        sections: quote
            .sections
            .iter()
            .map(|section| QuoteSection {
                title: section.title.clone(),
                body: section.body.clone(),
                placement: section.placement.into(),
            })
            .collect(),
        internal_notes: quote.internal_notes.clone(),
        hubspot_deal_id: quote.hubspot_deal_id.clone(),
        custom_properties: if quote.custom_properties.is_null() {
            serde_json::json!({})
        } else {
            quote.custom_properties.clone()
        },
        warnings: quote.warnings.clone(),
        created_at: ApiDateTime::utc(quote.created_at),
        updated_at: ApiDateTime::utc(quote.updated_at.unwrap_or(quote.created_at)),
    }
}

fn reference_ids(quote: &domain::Quote, ids: &mut ReferenceIds) {
    ids.customers.push(quote.customer_id);
    ids.subscriptions.extend(quote.converted_to_subscription_id);
    ids.plans.extend(quote.trial_plan_id);
}

/// Quotes as lists read them, their references read in one round.
pub async fn summaries(
    reader: &impl Reader,
    tenant_id: TenantId,
    quotes: &[domain::Quote],
) -> Result<Vec<Quote>, Problem> {
    let named: Vec<PlanVersionId> = quotes.iter().map(|q| q.plan_version_id).collect();
    let versions = versions(reader, tenant_id, named).await?;
    let mut ids = ReferenceIds::default();
    for quote in quotes {
        reference_ids(quote, &mut ids);
    }
    ids.plans
        .extend(versions.values().map(|(plan_id, _)| *plan_id));
    let refs = Refs::load(reader.store(), tenant_id, &ids).await?;
    Ok(quotes
        .iter()
        .map(|quote| base(quote, &refs, &versions))
        .collect())
}

/// A quote as lists read it.
pub async fn summary(
    reader: &impl Reader,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> Result<Quote, Problem> {
    let quote = reader.store().get_quote_by_id(tenant_id, quote_id).await?;
    let mut read = summaries(reader, tenant_id, std::slice::from_ref(&quote)).await?;
    read.pop().ok_or_else(Problem::internal)
}

/// A quote read whole, by its id.
pub async fn quote(
    reader: &impl Reader,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> Result<Quote, Problem> {
    let detailed = reader
        .store()
        .get_detailed_quote_by_id(tenant_id, quote_id)
        .await?;
    whole(reader, tenant_id, &detailed).await
}

/// A quote's charges as plans render theirs; none when v2 cannot express one.
async fn charges(
    reader: &impl Reader,
    tenant_id: TenantId,
    detailed: &DetailedQuote,
    refs: &Refs,
) -> Result<Option<Vec<QuoteCharge>>, Problem> {
    let quote = &detailed.quote;
    // A one-time fee renders on the quote's shortest recurring cadence.
    let period = detailed
        .components
        .iter()
        .map(|c| c.period)
        .chain(detailed.add_ons.iter().map(|a| a.period))
        .filter_map(|period| period.as_billing_period_opt())
        .min()
        .unwrap_or(BillingPeriodEnum::Monthly);
    let mut sources: Vec<(
        QuoteChargeOrigin,
        Option<AddOnId>,
        Option<Decimal>,
        StoredCharge,
    )> = Vec::new();
    for component in &detailed.components {
        let Some(product_id) = component.product_id else {
            log::warn!("quote {}: a charge without a product", quote.id);
            return Ok(None);
        };
        let origin = if component.price_component_id.is_some() {
            QuoteChargeOrigin::Plan
        } else {
            QuoteChargeOrigin::Added
        };
        sources.push((
            origin,
            None,
            component.discount_percent,
            fee_charge(
                &component.name,
                product_id,
                &component.fee,
                component.period,
                period,
                &quote.currency,
            ),
        ));
    }
    for add_on in &detailed.add_ons {
        let Some(product_id) = add_on.product_id else {
            log::warn!("quote {}: an add-on without a product", quote.id);
            return Ok(None);
        };
        sources.push((
            QuoteChargeOrigin::AddOn,
            Some(add_on.add_on_id),
            add_on.discount_percent,
            fee_charge(
                &add_on.name,
                product_id,
                &add_on.fee,
                add_on.period,
                period,
                &quote.currency,
            ),
        ));
    }
    let names = CatalogNames::load(reader, tenant_id, sources.iter().map(|s| &s.3)).await?;
    let mut charges = Vec::with_capacity(sources.len());
    for (index, (origin, add_on, discount_percent, stored)) in sources.iter().enumerate() {
        match render(stored, &[], &names, &format!("/charges/{index}")) {
            Ok(charge) => charges.push(QuoteCharge {
                origin: *origin,
                add_on: add_on.map(|id| refs.add_on(id)),
                discount_percent: *discount_percent,
                charge,
            }),
            Err(problem) => {
                log::warn!(
                    "quote {}: a charge v2 cannot express: {problem:?}",
                    quote.id
                );
                return Ok(None);
            }
        }
    }
    Ok(Some(charges))
}

/// A quote's price schedule.
async fn phases(
    reader: &impl Reader,
    tenant_id: TenantId,
    detailed: &DetailedQuote,
) -> Result<Vec<QuotePhase>, Problem> {
    template_out(reader, tenant_id, &detailed.phases).await
}

/// Phases at offsets (a quote's schedule, a plan version's template), each read as written.
pub async fn template_out(
    reader: &impl Reader,
    tenant_id: TenantId,
    phases: &[meteroid_domain::trial_offers::PlanPhaseTemplate],
) -> Result<Vec<QuotePhase>, Problem> {
    let terms: Vec<_> = phases.iter().map(|phase| &phase.terms).collect();
    let read = terms_out(reader, tenant_id, &terms, None).await?;
    let named: Vec<PlanVersionId> = phases
        .iter()
        .filter_map(|phase| phase.terms.plan.as_ref())
        .map(|plan| plan.plan_version_id)
        .collect();
    let switched = versions(reader, tenant_id, named).await?;
    let mut ids = ReferenceIds::default();
    ids.plans
        .extend(switched.values().map(|(plan_id, _)| *plan_id));
    let refs = Refs::load(reader.store(), tenant_id, &ids).await?;
    Ok(phases
        .iter()
        .zip(read)
        .map(|(phase, read)| QuotePhase {
            offset_months: phase.offset_months,
            label: phase.label.clone(),
            charges: read.charges,
            add_ons: read.add_ons,
            promotions: read.promotions,
            min_seats: seats_out(&phase.terms.min_seats),
            minimum: minimum_out(&phase.terms.minimum),
            plan: phase.terms.plan.as_ref().map(|plan| {
                let (plan_id, number) = switched
                    .get(&plan.plan_version_id)
                    .copied()
                    .unwrap_or_else(|| (PlanId::default(), 0));
                PhasePlan {
                    plan: refs.plan(plan_id, None, None).code,
                    version: Some(number),
                    option: plan.option.clone(),
                }
            }),
        })
        .collect())
}

/// The price the quote sells its add-on `index` at when it is its own, not one of the add-on's,
/// as a write takes it: read off its rendered charge (`charges`, after the plan's).
fn own_price(
    detailed: &DetailedQuote,
    charges: Option<&[QuoteCharge]>,
    index: usize,
) -> Option<AddOnOverride> {
    let add_on = detailed.add_ons.get(index)?;
    if !add_on.custom_price {
        return None;
    }
    let price = charges?
        .get(detailed.components.len() + index)?
        .charge
        .prices
        .first()?;
    Some(AddOnOverride {
        name: Some(add_on.name.clone()),
        price: price.model.clone(),
        cadence: Some(price.cadence),
    })
}

/// The own price of a discounted add-on `index`, its list price before the discount: a
/// discounted line bills its own fee, linked to no price.
async fn discounted_own_price(
    reader: &impl Reader,
    tenant_id: TenantId,
    detailed: &DetailedQuote,
    index: usize,
) -> Result<Option<AddOnOverride>, Problem> {
    let Some(add_on) = detailed.add_ons.get(index) else {
        return Ok(None);
    };
    let (Some(_), Some(list), Some(product_id), None) = (
        add_on.discount_percent,
        add_on.list_fee.as_ref(),
        add_on.product_id,
        add_on.price_id,
    ) else {
        return Ok(None);
    };
    let period = add_on
        .period
        .as_billing_period_opt()
        .unwrap_or(BillingPeriodEnum::Monthly);
    let listed = fee_charge(
        &add_on.name,
        product_id,
        list,
        add_on.period,
        period,
        &detailed.quote.currency,
    );
    let definition = reader
        .store()
        .get_add_on_by_id(tenant_id, add_on.add_on_id)
        .await?;
    let catalog = crate::v2::add_ons::stored(&definition);
    let names = CatalogNames::load(reader, tenant_id, [&listed, &catalog]).await?;
    let (Ok(listed), Ok(catalog)) = (
        render(&listed, &[], &names, ""),
        render(&catalog, &[], &names, ""),
    ) else {
        log::warn!(
            "quote {}: the list price of add-on {} not read",
            detailed.quote.id,
            add_on.add_on_id
        );
        return Ok(None);
    };
    let Some(price) = listed.prices.first() else {
        return Ok(None);
    };
    let at_catalog = catalog.prices.iter().any(|catalog| {
        catalog.currency.eq_ignore_ascii_case(&price.currency)
            && catalog.cadence == price.cadence
            && catalog.model == price.model
    });
    Ok((!at_catalog).then(|| AddOnOverride {
        name: Some(add_on.name.clone()),
        price: price.model.clone(),
        cadence: Some(price.cadence),
    }))
}

/// What the quote's offer gives: frozen at publish, else as it stands.
async fn offer_grants(
    reader: &impl Reader,
    tenant_id: TenantId,
    view: &domain::QuoteOfferView,
) -> Result<QuoteOfferGrants, Problem> {
    let names = GrantNames::load(reader, tenant_id, &view.grants).await?;
    let offer = match view.offer_id {
        Some(id) => offer_refs(reader, tenant_id, &[id]).await?.remove(&id),
        None => None,
    };
    Ok(QuoteOfferGrants {
        offer,
        grants: view.grants.iter().map(|grant| names.grant(grant)).collect(),
        frozen_at: view.frozen_at.map(ApiDateTime::utc),
    })
}

/// The seats the quote sells, by managed quantity code: each seat charge's and seat add-on's
/// starting count.
async fn quantities(
    reader: &impl Reader,
    tenant_id: TenantId,
    detailed: &DetailedQuote,
) -> Result<BTreeMap<String, String>, Problem> {
    let seats: Vec<(ManagedQuantityId, u32)> = detailed
        .components
        .iter()
        .map(|component| &component.fee)
        .chain(detailed.add_ons.iter().map(|add_on| &add_on.fee))
        .filter_map(|fee| match fee {
            SubscriptionFee::Slot {
                quantity_id: Some(quantity_id),
                initial_slots,
                ..
            } => Some((*quantity_id, *initial_slots)),
            _ => None,
        })
        .collect();
    if seats.is_empty() {
        return Ok(BTreeMap::new());
    }
    let codes: HashMap<ManagedQuantityId, String> = reader
        .store()
        .list_managed_quantities(tenant_id)
        .await?
        .into_iter()
        .map(|quantity| (quantity.id, quantity.code))
        .collect();
    Ok(seats
        .into_iter()
        .map(|(id, count)| {
            let code = codes.get(&id).cloned().unwrap_or_else(|| id.to_string());
            (code, count.to_string())
        })
        .collect())
}

/// The level each usage-levels charge of the plan is quoted at, by product code.
async fn levels(
    reader: &impl Reader,
    tenant_id: TenantId,
    detailed: &DetailedQuote,
    plan_id: PlanId,
    number: i32,
    refs: &Refs,
) -> Result<BTreeMap<String, String>, Problem> {
    let capacities: Vec<_> = detailed
        .components
        .iter()
        .filter(|component| {
            component.price_component_id.is_some()
                && matches!(component.fee, SubscriptionFee::Capacity { .. })
        })
        .collect();
    if capacities.is_empty() {
        return Ok(BTreeMap::new());
    }
    let fp = meteroid_store::repositories::PlansInterface::get_full_plan(
        reader.store(),
        plan_id,
        tenant_id,
        PlanVersionFilter::Version(number),
    )
    .await?;
    Ok(capacities
        .into_iter()
        .filter_map(|component| {
            let SubscriptionFee::Capacity { included, .. } = &component.fee else {
                return None;
            };
            let sold = fp
                .price_components
                .iter()
                .find(|plan_component| Some(plan_component.id) == component.price_component_id)?;
            if meteroid_domain::usage_levels::levels(sold).is_empty() {
                return None;
            }
            Some((
                refs.product(component.product_id?).code,
                included.to_string(),
            ))
        })
        .collect())
}

/// A quote read whole from its details.
pub async fn whole(
    reader: &impl Reader,
    tenant_id: TenantId,
    detailed: &DetailedQuote,
) -> Result<Quote, Problem> {
    let quote = &detailed.quote;
    let versions = versions(reader, tenant_id, vec![quote.plan_version_id]).await?;
    let mut ids = ReferenceIds::default();
    reference_ids(quote, &mut ids);
    ids.plans
        .extend(versions.values().map(|(plan_id, _)| *plan_id));
    ids.add_ons
        .extend(detailed.add_ons.iter().map(|add_on| add_on.add_on_id));
    ids.coupons
        .extend(detailed.coupons.iter().map(|coupon| coupon.coupon_id));
    if let Some(minimum) = &detailed.minimum
        && let MinimumScope::Products(products) = &minimum.scope
    {
        ids.products.extend(products.iter().copied());
    }
    ids.products
        .extend(detailed.components.iter().filter_map(|c| c.product_id));
    let refs = Refs::load(reader.store(), tenant_id, &ids).await?;
    let mut read = base(quote, &refs, &versions);
    read.charges = charges(reader, tenant_id, detailed, &refs).await?;
    read.quantities = Some(quantities(reader, tenant_id, detailed).await?);
    if let Some((plan_id, number)) = versions.get(&quote.plan_version_id).copied() {
        read.levels = Some(levels(reader, tenant_id, detailed, plan_id, number, &refs).await?);
    }
    let mut add_ons = Vec::with_capacity(detailed.add_ons.len());
    for (index, add_on) in detailed.add_ons.iter().enumerate() {
        let price_override = match own_price(detailed, read.charges.as_deref(), index) {
            Some(price) => Some(price),
            None => discounted_own_price(reader, tenant_id, detailed, index).await?,
        };
        add_ons.push(QuotedAddOn {
            add_on: refs.add_on(add_on.add_on_id),
            name: add_on.name.clone(),
            quantity: add_on.quantity,
            price_override,
        });
    }
    read.add_ons = Some(add_ons);
    read.coupons = Some(
        detailed
            .coupons
            .iter()
            .map(|coupon| refs.coupon(coupon.coupon_id))
            .collect(),
    );
    read.minimum = detailed.minimum.as_ref().map(|minimum| Minimum {
        amount: minimum.amount_subunit,
        currency: Some(quote.currency.clone()),
        products: match &minimum.scope {
            MinimumScope::AllComponents => None,
            // A product the conversion makes reads by its name.
            MinimumScope::Products(products) => Some(
                products
                    .iter()
                    .map(|id| refs.product(*id).code)
                    .chain(minimum.pending_extra_product_names.iter().cloned())
                    .collect(),
            ),
        },
    });
    read.phases = Some(phases(reader, tenant_id, detailed).await?);
    read.term = detailed.term.as_ref().map(term_out);
    read.volume_agreement =
        detailed
            .volume_agreement
            .as_ref()
            .map(|agreement| VolumeAgreementRef {
                id: agreement.id,
                name: agreement.name.clone(),
            });
    read.signatures = Some(
        detailed
            .signatures
            .iter()
            .map(|signature| QuoteSignature {
                name: signature.signed_by_name.clone(),
                email: signature.signed_by_email.clone(),
                title: signature.signed_by_title.clone(),
                role: signature.signer_role.into(),
                signed_at: ApiDateTime::utc(signature.signed_at),
            })
            .collect(),
    );
    read.offer = Some(match detailed.offer.as_ref().map(|offer| offer.ask) {
        None => OfferInput::None(NoOffer {}),
        Some(domain::QuoteOfferAsk::Plan) => OfferInput::Plan(OfferOfThePlan {}),
        Some(domain::QuoteOfferAsk::Offer(id)) => OfferInput::Offer(NamedOffer {
            offer: id.to_string(),
        }),
    });
    read.offer_grants = match &detailed.offer {
        Some(view) => Some(offer_grants(reader, tenant_id, view).await?),
        None => None,
    };
    read.conversion_error = detailed
        .conversion_failure
        .as_ref()
        .map(|failure| ConversionError {
            message: failure.error.clone(),
            failed_at: ApiDateTime::utc(failure.failed_at),
        });
    read.totals = totals(reader, tenant_id, detailed).await;
    Ok(read)
}
