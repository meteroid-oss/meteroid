//! What a quote sells, resolved before it is stored: its plan charges priced in one option,
//! changed as a subscription's creation changes them, its add-ons and net terms. The dashboard's
//! API and API v2 write quotes through it, then refresh what the write changed.

use std::collections::HashMap;

use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, BaseId, PriceComponentId, PriceId, ProductFamilyId, QuoteId, TenantId,
};
use error_stack::Report;
use rust_decimal::Decimal;
use serde_json::json;

use crate::repositories::CreditUnitsInterface;
use crate::repositories::PlanOptionInterface;
use crate::repositories::add_ons::AddOnInterfaceAuto;
use crate::repositories::plans::PlansInterfaceAuto;
use crate::repositories::price_components::PriceComponentInterfaceAuto;
use crate::repositories::prices::PriceInterface;
use crate::repositories::quote_approvals::QuoteApprovalsInterface;
use crate::repositories::quote_signing::QuoteSigningInterface;
use crate::services::{PendingMaterialization, ServicesEdge};
use meteroid_domain::StoreResult;
use meteroid_domain::add_ons::AddOn;
use meteroid_domain::credit_units::CreditUnitsById;
use meteroid_domain::enums::{BillingPeriodEnum, QuoteSignatureLevelEnum};
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::PlanOptionRef;
use meteroid_domain::price_cells::{OptionPricing, resolve_option, sold_options};
use meteroid_domain::price_components::{ComponentParameters, PriceEntry, ProductRef};
use meteroid_domain::prices::resolve_fee_from_entry;
use meteroid_domain::quotes::{
    DetailedQuote, QuoteAddOnNew, QuoteAttachment, QuoteNew, QuotePriceComponentNew,
};
use meteroid_domain::subscription_add_ons::SubscriptionAddOnCustomization;
use meteroid_domain::{
    CreateSubscriptionAddOns, CreateSubscriptionComponents, Price, PriceComponent,
};

/// What a quote asks to sell, as a subscription's creation names it.
#[derive(Debug, Clone)]
pub struct QuoteLinesAsked {
    pub plan_version_id: common_domain::ids::PlanVersionId,
    /// The quote's customer: a plan billing nothing is quoted in its currency.
    pub customer_id: common_domain::ids::CustomerId,
    pub currency: String,
    /// None: the first option the currency sells.
    pub option: Option<PlanOptionRef>,
    /// None: no line is stored, the plan's own are billed.
    pub components: Option<CreateSubscriptionComponents>,
    pub add_ons: Option<CreateSubscriptionAddOns>,
    /// None: the plan's, due on receipt when the quote sells credit.
    pub net_terms: Option<i32>,
}

/// A quote's lines as stored.
#[derive(Debug, Clone)]
pub struct QuoteLines {
    /// The option the lines are priced in, by alias; none when no line was asked.
    pub plan_option: Option<String>,
    pub components: Vec<QuotePriceComponentNew>,
    pub add_ons: Vec<QuoteAddOnNew>,
    pub pending_addon_materializations: Vec<PendingMaterialization>,
    pub net_terms: i32,
    /// An added charge sells credit (the `credit_pricing` gate).
    pub creates_credit_product: bool,
}

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

impl ServicesEdge {
    /// The lines of quote `quote_id` as `asked` names them, every price resolved.
    pub async fn resolve_quote_lines(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        asked: QuoteLinesAsked,
    ) -> StoreResult<QuoteLines> {
        let store = &self.store;
        let plan_version_id = asked.plan_version_id;
        let currency = asked.currency.as_str();
        let mut plan_option = None;
        let mut creates_credit_product = false;

        let plan = store
            .get_plan_by_version_id(plan_version_id, tenant_id)
            .await?;
        let version = plan
            .version
            .as_ref()
            .ok_or_else(|| invalid("Plan version not found"))?;
        let plan_components = store
            .list_price_components(plan_version_id, tenant_id)
            .await?;
        let free = meteroid_domain::price_components::bills_nothing(
            &plan_components,
            version.minimum.is_some(),
        );
        // The subscription it converts to bills in the plan's currency; one billing nothing in its
        // customer's, else the tenant's (ADR-0028).
        let expected = if free {
            self.free_quote_currency(tenant_id, asked.customer_id)
                .await?
        } else {
            version.currency.clone()
        };
        if !currency.eq_ignore_ascii_case(&expected) {
            return Err(invalid(if free {
                format!(
                    "The quote is in {currency} but its plan bills nothing: it is quoted in \
                     {expected}, its customer's currency or the tenant's"
                )
            } else {
                format!("The quote is in {currency} but its plan bills in {expected}")
            }));
        }

        let components = match &asked.components {
            None => vec![],
            Some(create_components) => {
                // A quote is priced in its currency, as its subscription will be.
                let mut price_components = plan_components.clone();
                // Priced in one option of the plan: the one asked, else the first sold in the
                // currency.
                let options = store.list_plan_options(tenant_id, plan_version_id).await?;
                let option = match &asked.option {
                    Some(option) => resolve_option(&options, Some(option)),
                    None => match sold_options(&options, &price_components, currency).first() {
                        Some(option) => Ok(*option),
                        None => resolve_option(&options, None),
                    },
                }
                .map_err(|error| invalid(error.current_context().to_string()))?;
                plan_option = Some(option.alias.clone());
                let pricing = OptionPricing::new(option.id, currency);
                // As a subscription's creation does: a removed or overridden component sells
                // nothing.
                for component in &mut price_components {
                    let replaced = create_components.remove_components.contains(&component.id)
                        || create_components
                            .overridden_components
                            .iter()
                            .any(|o| o.component_id == component.id);
                    if replaced {
                        continue;
                    }
                    // Never taken for an included product only for lack of a price in the cell, but
                    // on a plan billing nothing, sold in every currency.
                    if !free && !component.prices.is_empty() && pricing.prices(component).is_empty()
                    {
                        return Err(invalid(format!(
                            "{} has no price in {} for {}",
                            component.name, currency, option.name
                        )));
                    }
                    pricing.narrow(std::slice::from_mut(component));
                }
                // A charge of a plan billing nothing with no price in the currency reads as an
                // included product: it has no line.
                let mut create_components = create_components.clone();
                if free {
                    create_components.parameterized_components.retain(|asked| {
                        price_components
                            .iter()
                            .find(|component| component.id == asked.component_id)
                            .is_none_or(|component| {
                                !component.prices.is_empty() || component.legacy_pricing.is_some()
                            })
                    });
                }
                let create_components = &create_components;
                creates_credit_product = create_components.extra_components.iter().any(|e| {
                    e.fee_structure
                        .as_ref()
                        .or_else(|| e.product_ref.new_product_structure())
                        .is_some_and(|fs| fs.is_credit())
                });

                let existing_price_ids: Vec<PriceId> = create_components
                    .overridden_components
                    .iter()
                    .filter_map(|ov| ov.price_entry.existing_price_id())
                    .chain(
                        create_components
                            .extra_components
                            .iter()
                            .filter_map(|ex| ex.price_entry.existing_price_id()),
                    )
                    .collect();
                let prices: HashMap<PriceId, Price> = if existing_price_ids.is_empty() {
                    HashMap::new()
                } else {
                    store
                        .list_prices_by_ids(&existing_price_ids, tenant_id)
                        .await?
                        .into_iter()
                        .map(|p| (p.id, p))
                        .collect()
                };
                let units = store
                    .get_credit_units_by_ids(
                        tenant_id,
                        price_components
                            .iter()
                            .flat_map(|pc| pc.credit_unit_ids())
                            .chain(prices.values().flat_map(Price::credit_unit_ids))
                            .chain(
                                create_components
                                    .overridden_components
                                    .iter()
                                    .flat_map(|ov| ov.price_entry.new_credit_unit_ids()),
                            )
                            .chain(
                                create_components
                                    .extra_components
                                    .iter()
                                    .flat_map(|ex| ex.price_entry.new_credit_unit_ids()),
                            )
                            .collect(),
                    )
                    .await?;
                quote_components(
                    create_components,
                    &price_components,
                    &prices,
                    &units,
                    quote_id,
                )?
            }
        };

        let (add_ons, pending_addon_materializations) = match &asked.add_ons {
            Some(create_add_ons) if !create_add_ons.add_ons.is_empty() => {
                let add_on_ids: Vec<AddOnId> =
                    create_add_ons.add_ons.iter().map(|a| a.add_on_id).collect();
                let definitions = store.list_add_ons_by_ids(tenant_id, add_on_ids).await?;
                let price_ids: Vec<PriceId> =
                    definitions.iter().flat_map(|a| a.price_ids()).collect();
                let prices: HashMap<PriceId, Price> = store
                    .list_prices_by_ids(&price_ids, tenant_id)
                    .await?
                    .into_iter()
                    .map(|p| (p.id, p))
                    .collect();
                let units = store
                    .get_credit_units_by_ids(
                        tenant_id,
                        prices
                            .values()
                            .flat_map(Price::credit_unit_ids)
                            .chain(
                                create_add_ons
                                    .add_ons
                                    .iter()
                                    .flat_map(|a| a.customization.new_credit_unit_ids()),
                            )
                            .collect(),
                    )
                    .await?;
                // Quoted on the plan's term: the shortest recurring period of its charges.
                let term = components
                    .iter()
                    .filter_map(|c| c.period.as_billing_period_opt())
                    .min();
                quote_add_ons(
                    create_add_ons,
                    &definitions,
                    &prices,
                    &units,
                    quote_id,
                    plan.plan.product_family_id,
                    currency,
                    term,
                )?
            }
            _ => (vec![], vec![]),
        };

        let net_terms = match asked.net_terms {
            Some(net_terms) => net_terms,
            None => {
                // Without lines of its own the quote bills the plan's.
                let sells_credit = if components.is_empty() {
                    store
                        .list_price_components(plan_version_id, tenant_id)
                        .await?
                        .iter()
                        .any(PriceComponent::sells_credit)
                } else {
                    components.iter().any(|c| c.fee.sells_credit())
                } || add_ons.iter().any(|a| a.fee.sells_credit());
                let net_terms = meteroid_domain::subscriptions::default_net_terms(
                    sells_credit,
                    u32::try_from(version.net_terms).unwrap_or(0),
                );
                i32::try_from(net_terms).unwrap_or(version.net_terms)
            }
        };

        Ok(QuoteLines {
            plan_option,
            components,
            add_ons,
            pending_addon_materializations,
            net_terms,
            creates_credit_product,
        })
    }

    /// Recomputes what a quote's write changed: its document hash, contract value, approval
    /// status, and the linked deal.
    pub async fn after_quote_write(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<()> {
        self.store
            .refresh_quote_document(tenant_id, quote_id)
            .await?;
        self.refresh_quote_contract_value(tenant_id, quote_id)
            .await?;
        self.store
            .quote_approval_requirement(tenant_id, quote_id)
            .await?;
        // The quote is written: a CRM unreachable never turns that into a failure.
        if let Err(error) = self.store.sync_quote_to_hubspot(tenant_id, quote_id).await {
            log::error!("quote {quote_id:?} not synced to HubSpot: {error:?}");
        }
        Ok(())
    }

    /// What follows a quote's publication: with `revisions` (`cpq`), its value and a
    /// revision recorded; the linked deal synced.
    pub async fn after_quote_publish(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        revisions: bool,
        actor: &Actor,
    ) -> StoreResult<()> {
        if revisions {
            self.refresh_quote_contract_value(tenant_id, quote_id)
                .await?;
            self.store
                .record_quote_revision(tenant_id, quote_id, Some(actor_label(actor)))
                .await?;
        }
        self.store.sync_quote_to_hubspot(tenant_id, quote_id).await
    }

    /// The approval rules a draft matches without an approval of its current content, by name;
    /// none when it may be published.
    pub async fn quote_unapproved_rules(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<Option<String>> {
        use crate::repositories::QuotesInterface;
        let quote = self.store.get_quote_by_id(tenant_id, quote_id).await?;
        if quote.status != meteroid_domain::enums::QuoteStatusEnum::Draft {
            return Ok(None);
        }
        self.store
            .refresh_quote_document(tenant_id, quote_id)
            .await?;
        let (quote, requirement) = self
            .store
            .quote_approval_requirement(tenant_id, quote_id)
            .await?;
        if requirement.is_satisfied(quote.document_hash.as_deref()) {
            return Ok(None);
        }
        Ok(Some(
            requirement
                .matched_rules
                .iter()
                .map(|r| r.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ))
    }
}

/// Who a revision is recorded for.
pub fn actor_label(actor: &Actor) -> String {
    match actor {
        Actor::User { id } => format!("user:{}", id.as_uuid()),
        Actor::ApiToken { id } => format!("api_token:{}", id.as_uuid()),
        other => format!("{:?}", other.actor_type()).to_lowercase(),
    }
}

fn quote_components(
    components: &CreateSubscriptionComponents,
    price_components: &[PriceComponent],
    prices: &HashMap<PriceId, Price>,
    units: &CreditUnitsById,
    quote_id: QuoteId,
) -> StoreResult<Vec<QuotePriceComponentNew>> {
    let line = |name: String,
                price_component_id: Option<PriceComponentId>,
                product_id,
                period,
                fee,
                is_override: bool,
                price_id: Option<PriceId>| QuotePriceComponentNew {
        name,
        quote_id,
        price_component_id,
        product_id,
        period,
        fee,
        is_override,
        price_id,
        example_usage_quantity: None,
        description: None,
        sort_order: 0,
        discount_percent: None,
        list_fee: None,
    };
    let mut lines = Vec::new();

    // An overridden one is priced by its override below, which takes the parameters (the seat
    // count), as a subscription's creation does.
    for parameterized in &components.parameterized_components {
        if components
            .overridden_components
            .iter()
            .any(|o| o.component_id == parameterized.component_id)
        {
            continue;
        }
        if let Some(price_component) = price_components
            .iter()
            .find(|pc| pc.id == parameterized.component_id)
        {
            let params = ComponentParameters {
                initial_slot_count: parameterized.parameters.initial_slot_count,
                billing_period: parameterized.parameters.billing_period,
                committed_capacity: parameterized.parameters.committed_capacity,
            };
            let resolved = price_component
                .resolve_subscription_fee(units, Some(&params))
                .map_err(Report::new)?;
            lines.push(line(
                price_component.name.clone(),
                Some(price_component.id),
                price_component.product_id,
                resolved.period,
                resolved.fee,
                false,
                resolved.price_id,
            ));
        }
    }

    for overridden in &components.overridden_components {
        if let Some(price_component) = price_components
            .iter()
            .find(|pc| pc.id == overridden.component_id)
        {
            let product_id = price_component.product_id.ok_or_else(|| {
                invalid(format!(
                    "Cannot override component {} — it has no product_id",
                    price_component.id
                ))
            })?;
            let fee_structure = price_component.structure().ok_or_else(|| {
                invalid(format!(
                    "Cannot override component {}: it includes its product with no charge",
                    price_component.id
                ))
            })?;
            let (mut fee, period) =
                resolve_fee_from_entry(fee_structure, &overridden.price_entry, prices, units)
                    .map_err(Report::new)?;
            if let Some(parameterized) = components
                .parameterized_components
                .iter()
                .find(|p| p.component_id == overridden.component_id)
            {
                fee.apply_parameters(&parameterized.parameters);
            }
            lines.push(line(
                overridden.name.clone(),
                Some(price_component.id),
                Some(product_id),
                period,
                fee,
                true,
                overridden.price_entry.existing_price_id(),
            ));
        }
    }

    for extra in &components.extra_components {
        // The charge's own shape, else its new product's, else that of the plan charge its
        // existing price is linked to.
        let linked = extra.price_entry.existing_price_id().and_then(|price_id| {
            price_components
                .iter()
                .find(|pc| pc.prices.iter().any(|p| p.id == price_id))
                .and_then(|pc| pc.structure().cloned())
        });
        let fee_structure = extra
            .fee_structure
            .clone()
            .or_else(|| extra.product_ref.new_product_structure().cloned())
            .or(linked)
            .ok_or_else(|| {
                invalid(format!(
                    "{}: name how the charge bills its product",
                    extra.name
                ))
            })?;
        if matches!(extra.product_ref, ProductRef::New { .. })
            && matches!(extra.price_entry, PriceEntry::Existing(_))
        {
            return Err(invalid("Cannot use existing price with a new product"));
        }
        let (fee, period) =
            resolve_fee_from_entry(&fee_structure, &extra.price_entry, prices, units)
                .map_err(Report::new)?;
        lines.push(line(
            extra.name.clone(),
            None,
            extra.product_ref.existing_product_id(),
            period,
            fee,
            false,
            extra.price_entry.existing_price_id(),
        ));
    }

    // The plan's components neither removed nor configured, as the plan bills them.
    let configured: std::collections::HashSet<PriceComponentId> = components
        .parameterized_components
        .iter()
        .map(|p| p.component_id)
        .chain(
            components
                .overridden_components
                .iter()
                .map(|o| o.component_id),
        )
        .collect();
    for price_component in price_components {
        if components.remove_components.contains(&price_component.id)
            || configured.contains(&price_component.id)
        {
            continue;
        }
        // An included product, or a charge of a plan billing nothing with no price in the
        // quote's currency, bills nothing of its own: no line, as a subscription has no row.
        if price_component.prices.is_empty() && price_component.legacy_pricing.is_none() {
            continue;
        }
        let resolved = price_component
            .resolve_subscription_fee(units, None)
            .map_err(Report::new)?;
        lines.push(line(
            price_component.name.clone(),
            Some(price_component.id),
            price_component.product_id,
            resolved.period,
            resolved.fee,
            false,
            resolved.price_id,
        ));
    }

    Ok(lines)
}

#[allow(clippy::too_many_arguments)]
fn quote_add_ons(
    create_add_ons: &CreateSubscriptionAddOns,
    add_ons: &[AddOn],
    prices: &HashMap<PriceId, Price>,
    units: &CreditUnitsById,
    quote_id: QuoteId,
    product_family_id: ProductFamilyId,
    currency: &str,
    term: Option<BillingPeriodEnum>,
) -> StoreResult<(Vec<QuoteAddOnNew>, Vec<PendingMaterialization>)> {
    let mut lines = Vec::new();
    let mut pending = Vec::new();

    for asked in &create_add_ons.add_ons {
        let add_on = add_ons
            .iter()
            .find(|x| x.id == asked.add_on_id)
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!(
                    "Add-on {} not found",
                    asked.add_on_id
                )))
            })?;
        // A seat add-on bills its quantity's count: one instance at most.
        if add_on.charges_seats() && asked.quantity > 1 {
            return Err(invalid(format!(
                "{} charges per seat: one instance at most",
                add_on.name
            )));
        }
        // Quoted at its price in the quote's currency on its term (the one asked, else the
        // plan's); a price override keeps its own.
        let add_on = match &asked.customization {
            SubscriptionAddOnCustomization::PriceOverride { .. } => add_on.clone(),
            SubscriptionAddOnCustomization::Parameterization(param) => add_on
                .in_currency(currency, param.billing_period.or(term))
                .map_err(|e| invalid(e.to_string()))?,
            SubscriptionAddOnCustomization::None => add_on
                .in_currency(currency, term)
                .map_err(|e| invalid(e.to_string()))?,
        };
        let resolved = add_on
            .resolve_customized(prices, units, &asked.customization)
            .map_err(Report::new)?;

        if resolved.price_id.is_none()
            && let Some(PriceEntry::New(entry)) = &resolved.price_entry
        {
            pending.push(PendingMaterialization {
                component_index: lines.len(),
                name: resolved.name.clone(),
                product_ref: ProductRef::Existing(add_on.product_id),
                price_entry: PriceEntry::New(entry.clone()),
                fee_structure: add_on.fee_structure.clone(),
                product_family_id,
                currency: currency.to_string(),
            });
        }

        lines.push(QuoteAddOnNew {
            quote_id,
            add_on_id: add_on.id,
            name: resolved.name,
            period: resolved.period,
            fee: resolved.fee,
            product_id: resolved.product_id,
            price_id: resolved.price_id,
            quantity: asked.quantity,
            description: None,
            sort_order: 0,
            discount_percent: None,
            list_fee: None,
        });
    }

    Ok((lines, pending))
}

// ── The `cpq` gate ───────────────────────────────────────────

fn line_key(price_component_id: Option<PriceComponentId>, name: &str) -> String {
    price_component_id.map_or_else(|| format!("extra:{name}"), |id| format!("pc:{id}"))
}

/// What the line-editing gate covers, comparable between a request and the stored quote.
fn line_editing(
    components: impl Iterator<Item = (String, Option<String>, i32, Option<Decimal>)>,
    add_ons: impl Iterator<Item = (String, Option<String>, i32, Option<Decimal>)>,
    display_options: &meteroid_domain::quotes::QuoteDisplayOptions,
) -> serde_json::Value {
    let lines: Vec<serde_json::Value> = components
        .chain(add_ons)
        .filter(|(_, description, sort_order, discount)| {
            description.is_some() || *sort_order != 0 || discount.is_some()
        })
        .map(|(key, description, sort_order, discount)| {
            json!([
                key,
                description,
                sort_order,
                discount.map(|d| d.normalize().to_string())
            ])
        })
        .collect();
    json!({
        "lines": lines,
        "display": serde_json::to_value(display_options).unwrap_or_default(),
    })
}

fn requested_line_editing(
    quote: &QuoteNew,
    components: &[QuotePriceComponentNew],
    add_ons: &[QuoteAddOnNew],
) -> serde_json::Value {
    line_editing(
        components.iter().map(|c| {
            (
                line_key(c.price_component_id, &c.name),
                c.description.clone(),
                c.sort_order,
                c.discount_percent,
            )
        }),
        add_ons.iter().map(|a| {
            (
                format!("ao:{}", a.add_on_id),
                a.description.clone(),
                a.sort_order,
                a.discount_percent,
            )
        }),
        &quote.display_options,
    )
}

fn stored_line_editing(stored: Option<&DetailedQuote>) -> serde_json::Value {
    match stored {
        None => line_editing(std::iter::empty(), std::iter::empty(), &Default::default()),
        Some(stored) => line_editing(
            stored.components.iter().map(|c| {
                (
                    line_key(c.price_component_id, &c.name),
                    c.description.clone(),
                    c.sort_order,
                    c.discount_percent,
                )
            }),
            stored.add_ons.iter().map(|a| {
                (
                    format!("ao:{}", a.add_on_id),
                    a.description.clone(),
                    a.sort_order,
                    a.discount_percent,
                )
            }),
            &stored.quote.display_options,
        ),
    }
}

/// Removing files keeps the others as stored, so a lapsed plan can still drop one.
pub fn adds_attachments(requested: &[QuoteAttachment], stored: &[QuoteAttachment]) -> bool {
    let mut kept = stored.iter().map(|a| a.id);
    !requested.iter().all(|a| kept.any(|id| id == a.id))
}

/// Whether a write introduces or changes what `cpq` covers: line presentation and
/// discounts, countersigners, the verified signature level, the CRM link, attached files, a
/// template, restricted customer actions. `stored` is the quote edited, none on creation.
pub fn changes_quotes_full(
    quote: &QuoteNew,
    components: &[QuotePriceComponentNew],
    add_ons: &[QuoteAddOnNew],
    stored: Option<&DetailedQuote>,
) -> bool {
    let stored_quote = stored.map(|s| &s.quote);
    let actions = (
        quote.allow_questions,
        quote.allow_change_requests,
        quote.allow_decline,
    );
    requested_line_editing(quote, components, add_ons) != stored_line_editing(stored)
        || quote.countersigners
            != stored_quote
                .map(|q| q.countersigners.clone())
                .unwrap_or_default()
        || (quote.signature_level == QuoteSignatureLevelEnum::Verified
            && stored_quote.map(|q| q.signature_level) != Some(QuoteSignatureLevelEnum::Verified))
        || (quote.hubspot_deal_id.is_some()
            && quote.hubspot_deal_id != stored_quote.and_then(|q| q.hubspot_deal_id.clone()))
        || adds_attachments(
            &quote.attachments,
            stored_quote.map_or(&[][..], |q| &q.attachments),
        )
        || (quote.template_id.is_some()
            && quote.template_id != stored_quote.and_then(|q| q.template_id))
        || (actions != (true, true, true)
            && Some(actions)
                != stored_quote
                    .map(|q| (q.allow_questions, q.allow_change_requests, q.allow_decline)))
}

impl ServicesEdge {
    /// The currency a quote of a plan billing nothing is in (ADR-0028): its customer's, else the
    /// tenant's, which the subscription it converts to takes provisionally.
    pub async fn free_quote_currency(
        &self,
        tenant_id: TenantId,
        customer_id: common_domain::ids::CustomerId,
    ) -> StoreResult<String> {
        let mut conn = self.store.get_conn().await?;
        if let Some(held) =
            diesel_models::customers::CustomerRow::find_by_id(&mut conn, &customer_id, &tenant_id)
                .await?
                .currency
        {
            return Ok(held.trim().to_ascii_uppercase());
        }
        Ok(
            diesel_models::tenants::TenantRow::find_by_id(&mut conn, tenant_id)
                .await?
                .reporting_currency,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_removing_attachments_keeps_the_rest_as_stored() {
        let file = |n: u128| QuoteAttachment {
            id: common_domain::ids::QuoteAttachmentId::from_const(uuid::Uuid::from_u128(n)),
            filename: format!("{n}.pdf"),
            content_type: "application/pdf".to_string(),
            size_bytes: 1,
            sha256: String::new(),
        };
        let stored = [file(1), file(2), file(3)];
        assert!(!adds_attachments(&stored, &stored));
        assert!(!adds_attachments(&[file(1), file(3)], &stored));
        assert!(!adds_attachments(&[], &stored));
        assert!(adds_attachments(&[file(3), file(1)], &stored), "reordered");
        assert!(adds_attachments(&[file(1), file(4)], &stored), "added");
        assert!(adds_attachments(&[file(1)], &[]));
    }
}
