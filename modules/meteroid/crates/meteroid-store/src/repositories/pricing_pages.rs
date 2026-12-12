//! Pricing pages: each plan's copy for one, and a product line's ladder priced as a visitor sees
//! it, in one currency in one option. Sales-led plans show here too, never self-serve. Read by a public page later: nothing internal beyond plan
//! ids leaves here.
use std::collections::{HashMap, HashSet};

use crate::repositories::entitlements::{EntitlementsInterface, ResolveTarget};
use crate::repositories::purchase_links::validate_redirect_url;
use crate::store::{PgConn, Store};
use common_domain::ids::{
    BillableMetricId, FeatureId, PlanId, PlanVersionId, PriceComponentId, PriceId, ProductFamilyId,
    ProductId, TenantId,
};
use diesel_models::billable_metrics::BillableMetricRow;
use diesel_models::enums::{PlanStatusEnum, PlanTypeEnum};
use diesel_models::plan_component_prices::PlanComponentPriceRow;
use diesel_models::plan_versions::PlanVersionRow;
use diesel_models::plans::PlanRow;
use diesel_models::price_components::PriceComponentRow;
use diesel_models::prices::PriceRow;
use diesel_models::product_families::ProductFamilyRow;
use diesel_models::product_family_journeys::PricingPageSwitchesRow;
use diesel_models::products::ProductRow;
use diesel_models::tenants::TenantRow;
use error_stack::Report;
use meteroid_domain::Price;
use meteroid_domain::StoreResult;
use meteroid_domain::entitlements::{ConfigValue, ResolvedEntitlement, ResolvedEntitlementValue};
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::{PlanOption, valid_alias};
use meteroid_domain::price_cells::{OptionPricing, currencies, sold_options};
use meteroid_domain::price_components::{OptionPrice, PriceComponent};
use meteroid_domain::price_headline::{Catalog, card_period, in_order, narrowed, priced};
use meteroid_domain::prices::{FeeStructure, extract_legacy_pricing};
use meteroid_domain::pricing_pages::{
    CardCustomPrice, CustomPrice, MAX_CUSTOM_AMOUNT_CHARS, MAX_CUSTOM_PRICE_LINES,
    MAX_CUSTOM_PRICES, custom_price_for,
};
use meteroid_domain::pricing_pages::{
    CardExtra, CardLevel, CardLevels, CardPrice, Highlight, LadderSeller, MAX_COPY_CHARS,
    MAX_HIDDEN_CHARGES, MAX_HIGHLIGHTS, MAX_ORDERED_CHARGES, MAX_PAGE_CURRENCIES, MAX_PAGE_OPTIONS,
    PageOption, PlanPricingCharges, PlanPricingPage, PricingCard, PricingCharge, PricingPage,
    PricingPageRequest, PricingPageSwitches, RenderedHighlight, format_quantity, levels_more,
    money, monthly_equivalent, saving_percent,
};
use meteroid_domain::product_family_journeys::with_card_params;
use rust_decimal::Decimal;
use scoped_futures::ScopedFutureExt;

#[async_trait::async_trait]
pub trait PricingPagesInterface {
    async fn get_plan_pricing_page(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
    ) -> StoreResult<PlanPricingPage>;

    /// The copy of each of the tenant's plans among `plan_ids`, in one read; a plan not the
    /// tenant's is left out.
    async fn get_plan_pricing_pages(
        &self,
        tenant_id: TenantId,
        plan_ids: &[PlanId],
    ) -> StoreResult<HashMap<PlanId, PlanPricingPage>>;

    /// The charges of the plan's published version (else its draft) its card can be led by or
    /// leave off, one per product: fixed fees first, then seats, usage, one-time fees and packs.
    async fn plan_pricing_charges(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
    ) -> StoreResult<PlanPricingCharges>;

    /// Replaces the plan's copy. Marking it popular unmarks the other plans of its product line.
    /// A feature highlight is one the plan's published version grants, each at most once. The
    /// card's order and what it leaves off name products of the catalog.
    async fn update_plan_pricing_page(
        &self,
        tenant_id: TenantId,
        page: PlanPricingPage,
    ) -> StoreResult<PlanPricingPage>;

    /// A plan's live fields (`patch`), what it is sold for (`sold_for`, `Some(None)` the
    /// customer) and its copy (`page`) written together, in one transaction: all or none. A
    /// `patch` changing nothing is not written.
    async fn update_plan_listing(
        &self,
        actor: meteroid_domain::entity_activity::Actor,
        patch: meteroid_domain::PlanPatch,
        sold_for: Option<Option<common_domain::ids::ResourceTypeId>>,
        page: Option<PlanPricingPage>,
        trial: Option<meteroid_domain::trials::PlanTrialChange>,
    ) -> StoreResult<()>;

    /// The product line's active ladder but its unlisted plans, priced in one currency in one
    /// option (see [`PricingPageRequest`]).
    async fn pricing_page(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        request: PricingPageRequest,
    ) -> StoreResult<PricingPage>;

    async fn get_pricing_page_switches(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<PricingPageSwitches>;

    /// Each option named is one a priced plan on offer sells, each currency one a priced plan on
    /// offer is sold in; an empty list is none named.
    async fn save_pricing_page_switches(
        &self,
        tenant_id: TenantId,
        switches: PricingPageSwitches,
    ) -> StoreResult<PricingPageSwitches>;
}

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

fn highlights_of(row: &PlanRow) -> StoreResult<Vec<Highlight>> {
    serde_json::from_value(row.pricing_highlights.clone()).map_err(|e| {
        Report::new(StoreError::SerdeError(
            "Failed to deserialize pricing highlights".to_owned(),
            e,
        ))
    })
}

fn custom_prices_of(row: &PlanRow) -> StoreResult<Vec<CustomPrice>> {
    serde_json::from_value(row.pricing_custom_prices.clone()).map_err(|e| {
        Report::new(StoreError::SerdeError(
            "Failed to deserialize custom card prices".to_owned(),
            e,
        ))
    })
}

fn custom_prices_json(prices: &[CustomPrice]) -> StoreResult<serde_json::Value> {
    serde_json::to_value(prices).map_err(|e| {
        Report::new(StoreError::SerdeError(
            "Failed to serialize custom card prices".to_owned(),
            e,
        ))
    })
}

fn page_of(row: &PlanRow) -> StoreResult<PlanPricingPage> {
    Ok(PlanPricingPage {
        plan_id: row.id,
        tagline: row.pricing_tagline.clone(),
        popular: row.pricing_popular,
        cta_label: row.pricing_cta_label.clone(),
        highlights: highlights_of(row)?,
        sales_led: row.pricing_sales_led,
        hide_price: row.pricing_hide_price,
        unlisted: row.pricing_unlisted,
        contact_url: row.pricing_contact_url.clone(),
        product_order: order_of(row),
        hidden_product_ids: hidden_of(row),
        custom_prices: custom_prices_of(row)?,
    })
}

fn order_of(row: &PlanRow) -> Vec<ProductId> {
    row.pricing_product_order
        .iter()
        .flatten()
        .copied()
        .collect()
}

fn hidden_of(row: &PlanRow) -> Vec<ProductId> {
    row.pricing_hidden_product_ids
        .iter()
        .flatten()
        .copied()
        .collect()
}

/// Trimmed, none when blank.
fn trimmed(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// Trimmed, none when blank, refused past the limit.
fn checked_copy(value: Option<String>, what: &str) -> StoreResult<Option<String>> {
    let value = trimmed(value);
    if value
        .as_ref()
        .is_some_and(|v| v.chars().count() > MAX_COPY_CHARS)
    {
        return Err(invalid(format!(
            "Keep the {what} under {MAX_COPY_CHARS} characters"
        )));
    }
    Ok(value)
}

fn checked_highlights(highlights: Vec<Highlight>) -> StoreResult<Vec<Highlight>> {
    if highlights.len() > MAX_HIGHLIGHTS {
        return Err(invalid(format!("Pick at most {MAX_HIGHLIGHTS} highlights")));
    }
    let mut features = HashSet::new();
    highlights
        .into_iter()
        .map(|highlight| match highlight {
            Highlight::Feature(id) => {
                if !features.insert(id) {
                    return Err(invalid("Pick each feature once"));
                }
                Ok(Highlight::Feature(id))
            }
            Highlight::Text(text) => {
                let text = text.trim().to_owned();
                if text.is_empty() {
                    return Err(invalid("Enter the highlight's text"));
                }
                if text.chars().count() > MAX_COPY_CHARS {
                    return Err(invalid(format!(
                        "Keep each highlight under {MAX_COPY_CHARS} characters"
                    )));
                }
                Ok(Highlight::Text(text))
            }
        })
        .collect()
}

/// Trimmed, blank lines dropped, currencies upper-case. Refused: no amount, copy past its limit,
/// two prices for the same option and currency.
fn checked_custom_prices(prices: Vec<CustomPrice>) -> StoreResult<Vec<CustomPrice>> {
    if prices.len() > MAX_CUSTOM_PRICES {
        return Err(invalid(format!(
            "Write at most {MAX_CUSTOM_PRICES} custom prices"
        )));
    }
    let mut seen = HashSet::new();
    prices
        .into_iter()
        .map(|custom| {
            let option = trimmed(custom.option);
            if option.as_deref().is_some_and(|alias| !valid_alias(alias)) {
                return Err(invalid("Pick the custom price's option among the plan's"));
            }
            let currency = trimmed(custom.currency).map(|c| c.to_ascii_uppercase());
            if currency
                .as_deref()
                .is_some_and(|c| c.len() != 3 || !c.chars().all(|ch| ch.is_ascii_alphabetic()))
            {
                return Err(invalid("Pick the custom price's currency by its code"));
            }
            if !seen.insert((option.clone(), currency.clone())) {
                return Err(invalid("Write one custom price per option and currency"));
            }
            let amount = custom.price.amount.trim().to_owned();
            if amount.is_empty() {
                return Err(invalid("Enter the custom price's amount"));
            }
            if amount.chars().count() > MAX_CUSTOM_AMOUNT_CHARS {
                return Err(invalid(format!(
                    "Keep the custom price's amount under {MAX_CUSTOM_AMOUNT_CHARS} characters"
                )));
            }
            let lines = custom
                .price
                .lines
                .into_iter()
                .map(|line| checked_copy(Some(line), "custom price's lines"))
                .filter_map(Result::transpose)
                .collect::<StoreResult<Vec<String>>>()?;
            if lines.len() > MAX_CUSTOM_PRICE_LINES {
                return Err(invalid(format!(
                    "Write at most {MAX_CUSTOM_PRICE_LINES} lines under a custom price"
                )));
            }
            Ok(CustomPrice {
                option,
                currency,
                price: CardCustomPrice {
                    amount,
                    detail: checked_copy(custom.price.detail, "line under the custom price")?,
                    detail_hint: checked_copy(custom.price.detail_hint, "custom price's tooltip")?,
                    lines,
                },
            })
        })
        .collect()
}

/// Each product once, in the order given.
fn distinct(ids: Vec<ProductId>) -> Vec<ProductId> {
    let mut checked: Vec<ProductId> = Vec::with_capacity(ids.len());
    for id in ids {
        if !checked.contains(&id) {
            checked.push(id);
        }
    }
    checked
}

/// Each product ordered once; refused past the limit.
fn checked_order(order: Vec<ProductId>) -> StoreResult<Vec<ProductId>> {
    let checked = distinct(order);
    if checked.len() > MAX_ORDERED_CHARGES {
        return Err(invalid(format!(
            "Order at most {MAX_ORDERED_CHARGES} charges on the card"
        )));
    }
    Ok(checked)
}

/// Each product hidden once; refused past the limit.
fn checked_hidden(hidden: Vec<ProductId>) -> StoreResult<Vec<ProductId>> {
    let checked = distinct(hidden);
    if checked.len() > MAX_HIDDEN_CHARGES {
        return Err(invalid(format!(
            "Leave at most {MAX_HIDDEN_CHARGES} charges off the card"
        )));
    }
    Ok(checked)
}

/// `row` as it reads with `draft`'s copy, unsaved: what an editor previews. Blank copy is none
/// and what only a sales-led plan has is dropped, as saving reads them; nothing is refused.
fn with_draft(row: &mut PlanRow, draft: &PlanPricingPage) -> StoreResult<()> {
    let highlights: Vec<Highlight> = draft
        .highlights
        .iter()
        .filter_map(|highlight| match highlight {
            Highlight::Text(text) => trimmed(Some(text.clone())).map(Highlight::Text),
            feature => Some(feature.clone()),
        })
        .collect();
    row.pricing_highlights = serde_json::to_value(&highlights).map_err(|e| {
        Report::new(StoreError::SerdeError(
            "Failed to serialize pricing highlights".to_owned(),
            e,
        ))
    })?;
    row.pricing_tagline = trimmed(draft.tagline.clone());
    row.pricing_popular = draft.popular;
    row.pricing_cta_label = trimmed(draft.cta_label.clone());
    row.pricing_sales_led = draft.sales_led;
    row.pricing_hide_price = draft.hide_price;
    row.pricing_unlisted = draft.unlisted;
    row.pricing_contact_url = trimmed(draft.contact_url.clone());
    row.pricing_product_order = draft.product_order.iter().copied().map(Some).collect();
    row.pricing_hidden_product_ids = draft.hidden_product_ids.iter().copied().map(Some).collect();
    // As saving reads them; one it would refuse is left off the preview.
    let custom_prices: Vec<CustomPrice> = draft
        .custom_prices
        .iter()
        .filter_map(|custom| checked_custom_prices(vec![custom.clone()]).ok())
        .flatten()
        .collect();
    row.pricing_custom_prices = custom_prices_json(&custom_prices)?;
    Ok(())
}

/// A ladder plan with its published version, that version's options and components.
struct LadderPlan {
    plan: PlanRow,
    version: PlanVersionRow,
    options: Vec<PlanOption>,
    components: Vec<PriceComponent>,
    /// It bills nothing (`bills_nothing`): free, in every currency (ADR-0028).
    free: bool,
}

impl LadderPlan {
    fn bills_nothing(&self) -> bool {
        self.free
    }

    /// The options it sells in `currency` and shows: a hidden one is sold when named, never
    /// advertised.
    fn sold_in(&self, currency: &str) -> Vec<&PlanOption> {
        let mut sold = sold_options(&self.options, &self.components, currency);
        sold.retain(|option| !option.hidden);
        sold
    }

    /// Whether it has a price in `currency`: a pre-currency charge is priced in its version's.
    fn priced_in(&self, currency: &str) -> bool {
        currencies(&self.components)
            .iter()
            .any(|c| c.eq_ignore_ascii_case(currency))
            || (self.components.iter().any(|c| c.legacy_pricing.is_some())
                && self.version.currency.eq_ignore_ascii_case(currency))
    }

    /// Whether it is priced and shows the option `alias` in some currency.
    fn sells_alias(&self, alias: &str) -> bool {
        !self.bills_nothing()
            && currencies(&self.components)
                .iter()
                .any(|currency| self.sold_in(currency).iter().any(|o| o.alias == alias))
    }
}

/// The option a card shows for `alias`, of those its plan `sold`: the one so named, else its
/// default (the first), then marked a fallback.
fn shown_option<'a>(
    sold: &[&'a PlanOption],
    alias: Option<&str>,
) -> Option<(&'a PlanOption, bool)> {
    match alias.and_then(|alias| sold.iter().find(|o| o.alias.eq_ignore_ascii_case(alias))) {
        Some(named) => Some((*named, false)),
        None => sold.first().map(|default| (*default, alias.is_some())),
    }
}

/// Under a card priced in its default for want of the option shown: how it bills when it sells
/// that one only ("Billed monthly"), else that option's name ("Annual only").
fn option_note(
    sold: &[&PlanOption],
    option: &PlanOption,
    period: Option<BillingPeriodEnum>,
) -> Option<String> {
    match sold {
        [_] => period.map(|period| {
            // As the page words a billed amount: "$1,490 billed yearly".
            let adverb = match period {
                BillingPeriodEnum::Monthly => "monthly",
                BillingPeriodEnum::Quarterly => "quarterly",
                BillingPeriodEnum::Semiannual => "every 6 months",
                BillingPeriodEnum::Annual => "yearly",
            };
            format!("Billed {adverb}")
        }),
        _ => Some(format!("{} only", option.name)),
    }
}

/// The options a visitor switches between, of those each priced plan `sold`: the ones two plans
/// sell at least, so a switch moves more than one card. None shared: those of the plans selling
/// several, else every one. In ladder then option order.
fn page_options(priced: &[&Vec<&PlanOption>]) -> Vec<PageOption> {
    fn distinct<'a>(options: impl Iterator<Item = &'a PlanOption>) -> Vec<PageOption> {
        let mut distinct: Vec<PageOption> = Vec::new();
        for option in options {
            if !distinct
                .iter()
                .any(|o| o.alias.eq_ignore_ascii_case(&option.alias))
            {
                distinct.push(PageOption {
                    alias: option.alias.clone(),
                    name: option.name.clone(),
                });
            }
        }
        distinct
    }
    let sellers = |alias: &str| {
        priced
            .iter()
            .filter(|sold| sold.iter().any(|o| o.alias.eq_ignore_ascii_case(alias)))
            .count()
    };
    let all = distinct(priced.iter().flat_map(|sold| sold.iter().copied()));
    let shared: Vec<PageOption> = all
        .iter()
        .filter(|o| sellers(&o.alias) >= 2)
        .cloned()
        .collect();
    if !shared.is_empty() {
        return shared;
    }
    let several = distinct(
        priced
            .iter()
            .filter(|sold| sold.len() > 1)
            .flat_map(|sold| sold.iter().copied()),
    );
    if several.is_empty() { all } else { several }
}

/// The options a visitor switches between: those `named` that a priced plan sells, in their
/// order, each named as the first plan selling it names it. None of them sold, or none named:
/// [`page_options`].
fn switch_options(priced: &[&Vec<&PlanOption>], named: Option<&[String]>) -> Vec<PageOption> {
    let chosen: Vec<PageOption> = named
        .unwrap_or_default()
        .iter()
        .filter_map(|alias| {
            priced
                .iter()
                .flat_map(|sold| sold.iter())
                .find(|o| o.alias.eq_ignore_ascii_case(alias))
                .map(|o| PageOption {
                    alias: o.alias.clone(),
                    name: o.name.clone(),
                })
        })
        .collect();
    if chosen.is_empty() {
        page_options(priced)
    } else {
        chosen
    }
}

/// The currencies a visitor switches between, of those `sold` (each with how many plans sell
/// it), and whether `named` chose them: those it names, in its order; none of them sold, or none
/// named, every one.
fn offered_currencies(
    sold: Vec<(String, usize)>,
    named: Option<&[String]>,
) -> (Vec<(String, usize)>, bool) {
    let chosen: Vec<(String, usize)> = named
        .unwrap_or_default()
        .iter()
        .filter_map(|code| {
            sold.iter()
                .find(|(c, _)| c.eq_ignore_ascii_case(code))
                .cloned()
        })
        .collect();
    if chosen.is_empty() {
        (sold, false)
    } else {
        (chosen, true)
    }
}

/// Of the currencies `sold`, those `selling` an option the page's switches name, so a page never
/// shows an option they leave out. None of them: every one.
fn currencies_selling(
    sold: Vec<(String, usize)>,
    selling: impl Fn(&str) -> bool,
) -> Vec<(String, usize)> {
    let kept: Vec<(String, usize)> = sold
        .iter()
        .filter(|(currency, _)| selling(currency))
        .cloned()
        .collect();
    if kept.is_empty() { sold } else { kept }
}

/// Whether a priced plan of `plans` shows one of the options `aliases` in `currency`.
fn sells_named_in(plans: &[&LadderPlan], aliases: &[String], currency: &str) -> bool {
    plans.iter().any(|plan| {
        !plan.bills_nothing()
            && plan.sold_in(currency).iter().any(|o| {
                aliases
                    .iter()
                    .any(|alias| o.alias.eq_ignore_ascii_case(alias))
            })
    })
}

/// The aliases a page's switches name, checked against the ladder's `plans`; none for an empty
/// list.
fn checked_page_options(
    aliases: Vec<String>,
    plans: &[LadderPlan],
) -> StoreResult<Option<Vec<String>>> {
    let aliases: Vec<String> = aliases
        .into_iter()
        .map(|alias| alias.trim().to_ascii_lowercase())
        .collect();
    if aliases.len() > MAX_PAGE_OPTIONS {
        return Err(invalid(format!(
            "A pricing page switches between {MAX_PAGE_OPTIONS} options at most"
        )));
    }
    for (at, alias) in aliases.iter().enumerate() {
        if !valid_alias(alias) {
            return Err(invalid(format!("\"{alias}\" is not an option alias")));
        }
        if aliases[..at].contains(alias) {
            return Err(invalid(format!("The option {alias} is named twice")));
        }
        if !plans.iter().any(|plan| plan.sells_alias(alias)) {
            return Err(invalid(format!(
                "No priced plan on offer sells the option {alias}"
            )));
        }
    }
    Ok(Some(aliases).filter(|aliases| !aliases.is_empty()))
}

/// The currencies a page's switches name, checked against the ladder's `plans`; none for an
/// empty list.
fn checked_page_currencies(
    codes: Vec<String>,
    plans: &[LadderPlan],
) -> StoreResult<Option<Vec<String>>> {
    let codes: Vec<String> = codes
        .into_iter()
        .map(|code| code.trim().to_ascii_uppercase())
        .collect();
    if codes.len() > MAX_PAGE_CURRENCIES {
        return Err(invalid(format!(
            "A pricing page switches between {MAX_PAGE_CURRENCIES} currencies at most"
        )));
    }
    for (at, code) in codes.iter().enumerate() {
        if codes[..at].contains(code) {
            return Err(invalid(format!("The currency {code} is named twice")));
        }
        if !plans.iter().any(|plan| {
            !plan.bills_nothing() && plan.priced_in(code) && !plan.sold_in(code).is_empty()
        }) {
            return Err(invalid(format!(
                "No priced plan on offer is sold in {code}"
            )));
        }
    }
    Ok(Some(codes).filter(|codes| !codes.is_empty()))
}

/// The card's price in `option`; none when the plan is not sold in it in the currency. Its
/// saving reads against `monthly`, another option of the plan billed monthly.
fn card_price(
    plan: &LadderPlan,
    option: Option<&PlanOption>,
    monthly: Option<&PlanOption>,
    currency: &str,
    catalog: &Catalog,
    precision: Option<u8>,
) -> Option<CardPrice> {
    if plan.bills_nothing() {
        return Some(CardPrice {
            amount: money(Decimal::ZERO, precision),
            period: None,
            monthly_equivalent: None,
            saving_percent: None,
            from_lowest: false,
            partial: false,
            extras: vec![],
            levels: None,
        });
    }
    let pricing = |option: &PlanOption| OptionPricing::new(option.id, currency);
    let option = pricing(option?);
    if !option.sells(&plan.components) {
        return None;
    }
    let components = narrowed(&plan.components, &option);
    let period = card_period(&components);
    let on_period = in_order(
        priced(&components, period, catalog),
        &order_of(&plan.plan),
        &hidden_of(&plan.plan),
    );
    let amount = money(on_period.fixed, precision);
    let shown = |amount: Decimal| {
        amount.round_dp_with_strategy(
            u32::from(precision.unwrap_or(2)),
            rust_decimal::RoundingStrategy::MidpointAwayFromZero,
        )
    };
    let monthly = period
        .filter(|p| p.as_months() > 1)
        .and(monthly)
        .map(|monthly| narrowed(&plan.components, &pricing(monthly)))
        .filter(|monthly| card_period(monthly) == Some(BillingPeriodEnum::Monthly))
        .map(|monthly| priced(&monthly, Some(BillingPeriodEnum::Monthly), catalog))
        .filter(|monthly| !monthly.partial && monthly.from_lowest == on_period.from_lowest)
        .map(|monthly| shown(monthly.fixed));
    Some(CardPrice {
        monthly_equivalent: period
            .and_then(|period| monthly_equivalent(shown(on_period.fixed), period, precision)),
        saving_percent: match (period, monthly) {
            (Some(period), Some(monthly)) if !on_period.partial => {
                saving_percent(shown(on_period.fixed), period, monthly)
            }
            _ => None,
        },
        amount,
        period,
        from_lowest: on_period.from_lowest,
        partial: on_period.partial,
        extras: on_period
            .extras
            .into_iter()
            .map(|extra| CardExtra {
                amount: extra.amount.map(|a| money(a, precision)),
                ..extra
            })
            .collect(),
        // Each level read as the card's amount is: per month beside a longer period.
        levels: on_period.levels.map(|levels| CardLevels {
            levels: levels
                .levels
                .into_iter()
                .map(|level| CardLevel {
                    monthly_equivalent: period.and_then(|period| {
                        monthly_equivalent(shown(level.amount), period, precision)
                    }),
                    amount: money(level.amount, precision),
                    overage_rate: level.overage_rate.map(|rate| money(rate, precision)),
                    included: level.included,
                })
                .collect(),
            ..levels
        }),
    })
}

fn render_highlight(
    highlight: &Highlight,
    resolved: &HashMap<FeatureId, ResolvedEntitlement>,
) -> Option<RenderedHighlight> {
    let feature_id = match highlight {
        Highlight::Text(text) => {
            return Some(RenderedHighlight {
                text: text.clone(),
                feature_id: None,
            });
        }
        Highlight::Feature(id) => *id,
    };
    let entitlement = resolved.get(&feature_id)?;
    let name = &entitlement.feature.name;
    let text = match &entitlement.value {
        ResolvedEntitlementValue::Boolean { enabled } => enabled.then(|| name.clone())?,
        ResolvedEntitlementValue::Metered { enabled, limit, .. } => {
            if !enabled {
                return None;
            }
            match limit {
                Some(limit) => format!("{} {name}", format_quantity(*limit)),
                None => format!("Unlimited {name}"),
            }
        }
        ResolvedEntitlementValue::Config { value } => match value {
            ConfigValue::Number(number) => format!("{} {name}", format_quantity(*number)),
            ConfigValue::Boolean(enabled) => enabled.then(|| name.clone())?,
            ConfigValue::Text(text) => format!("{name}: {text}"),
            ConfigValue::Json(_) => name.clone(),
        },
    };
    Some(RenderedHighlight {
        text,
        feature_id: Some(feature_id),
    })
}

impl Store {
    /// The active, non-custom plans of the ladder with their published versions and components,
    /// read in a few bulk queries.
    async fn ladder_plans(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<Vec<LadderPlan>> {
        let plans: Vec<PlanRow> = PlanRow::list_ladder(conn, tenant_id, product_family_id)
            .await?
            .into_iter()
            .filter(|plan| {
                matches!(plan.status, PlanStatusEnum::Active)
                    && plan.plan_type != PlanTypeEnum::Custom
            })
            .collect();
        let version_ids: Vec<PlanVersionId> =
            plans.iter().filter_map(|p| p.active_version_id).collect();
        if version_ids.is_empty() {
            return Ok(vec![]);
        }
        let mut versions: HashMap<PlanVersionId, PlanVersionRow> =
            PlanVersionRow::list_by_ids_and_tenant_id(conn, &version_ids, tenant_id)
                .await?
                .into_iter()
                .map(|version| (version.id, version))
                .collect();
        let mut rows =
            PriceComponentRow::get_by_plan_version_ids(conn, &version_ids, tenant_id).await?;
        let component_ids: Vec<PriceComponentId> =
            rows.values().flatten().map(|row| row.id).collect();
        let links = if component_ids.is_empty() {
            vec![]
        } else {
            PlanComponentPriceRow::list_by_component_ids(conn, &component_ids).await?
        };
        let price_ids: Vec<PriceId> = links.iter().map(|link| link.price_id).collect();
        let prices: HashMap<PriceId, Price> = if price_ids.is_empty() {
            HashMap::new()
        } else {
            PriceRow::list_by_ids(conn, &price_ids, tenant_id)
                .await?
                .into_iter()
                .map(|row| Price::try_from(row).map(|price| (price.id, price)))
                .collect::<Result<HashMap<_, _>, _>>()?
        };
        let mut prices_of: HashMap<PriceComponentId, Vec<Price>> = HashMap::new();
        let mut links_of: HashMap<PriceComponentId, Vec<OptionPrice>> = HashMap::new();
        for link in &links {
            if let Some(price) = prices.get(&link.price_id) {
                links_of
                    .entry(link.plan_component_id)
                    .or_default()
                    .push(OptionPrice {
                        option_id: link.option_id,
                        price_id: link.price_id,
                    });
                // A price the same in several options is one price.
                let prices = prices_of.entry(link.plan_component_id).or_default();
                if !prices.iter().any(|p| p.id == price.id) {
                    prices.push(price.clone());
                }
            }
        }
        let mut options_of = crate::services::subscriptions::currency::plan_options_of(
            conn,
            tenant_id,
            &version_ids,
        )
        .await?;
        let with_minimum: HashSet<PlanVersionId> =
            diesel_models::plan_version_adjustments::PlanVersionAdjustmentRow::list_by_plan_version_ids(
                conn,
                &version_ids,
            )
            .await?
            .into_iter()
            .map(|row| row.plan_version_id)
            .collect();

        let mut ladder = Vec::with_capacity(plans.len());
        for plan in plans {
            let Some(version) = plan.active_version_id.and_then(|id| versions.remove(&id)) else {
                continue;
            };
            let mut components = Vec::new();
            for row in rows.remove(&version.id).unwrap_or_default() {
                let legacy_fee = row.legacy_fee.clone();
                let mut component: PriceComponent = row.try_into()?;
                component.prices = prices_of.remove(&component.id).unwrap_or_default();
                component.option_prices = links_of.remove(&component.id).unwrap_or_default();
                if component.prices.is_empty()
                    && let Some(legacy_fee) = legacy_fee
                {
                    component.legacy_pricing = Some(extract_legacy_pricing(
                        &legacy_fee,
                        version.currency.clone(),
                    )?);
                }
                components.push(component);
            }
            let free = meteroid_domain::price_components::bills_nothing(
                &components,
                with_minimum.contains(&version.id),
            );
            ladder.push(LadderPlan {
                plan,
                options: options_of.remove(&version.id).unwrap_or_default(),
                version,
                components,
                free,
            });
        }
        Ok(ladder)
    }

    async fn catalog_of(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        plans: &[LadderPlan],
    ) -> StoreResult<Catalog> {
        // The metrics the charges bill, each charge reading its own structure.
        let metric_ids: Vec<BillableMetricId> = plans
            .iter()
            .flat_map(|p| p.components.iter())
            .filter_map(|c| c.structure().and_then(FeeStructure::metric_id))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let metrics = if metric_ids.is_empty() {
            HashMap::new()
        } else {
            BillableMetricRow::get_by_ids(conn, &metric_ids, &tenant_id)
                .await?
                .into_iter()
                .map(|metric| (metric.id, metric))
                .collect()
        };
        Ok(Catalog { metrics })
    }
}

/// The currency shown, of those `offered`: the one asked when offered; else the first when the
/// page's switches `named` them; else the tenant's when offered, else the one selling most of
/// the ladder, else the tenant's.
fn chosen_currency(
    offered: &[(String, usize)],
    named: bool,
    request: &PricingPageRequest,
    tenant_currency: &str,
) -> String {
    let sold_in = |currency: &str| {
        offered
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(currency.trim()))
            .map(|(c, _)| c.clone())
    };
    request
        .currency
        .as_deref()
        .and_then(sold_in)
        .or_else(|| offered.first().filter(|_| named).map(|(c, _)| c.clone()))
        .or_else(|| sold_in(tenant_currency))
        .or_else(|| {
            offered
                .iter()
                .rev()
                .max_by_key(|(_, count)| *count)
                .map(|(c, _)| c.clone())
        })
        .unwrap_or_else(|| tenant_currency.to_ascii_uppercase())
}

#[async_trait::async_trait]
impl PricingPagesInterface for Store {
    async fn get_plan_pricing_page(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
    ) -> StoreResult<PlanPricingPage> {
        let mut conn = self.get_conn().await?;
        let row = PlanRow::find_by_id(&mut conn, plan_id, tenant_id).await?;
        page_of(&row)
    }

    async fn get_plan_pricing_pages(
        &self,
        tenant_id: TenantId,
        plan_ids: &[PlanId],
    ) -> StoreResult<HashMap<PlanId, PlanPricingPage>> {
        if plan_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut conn = self.get_conn().await?;
        PlanRow::list_by_ids(&mut conn, plan_ids, tenant_id)
            .await?
            .iter()
            .map(|row| -> StoreResult<(PlanId, PlanPricingPage)> { Ok((row.id, page_of(row)?)) })
            .collect()
    }

    async fn plan_pricing_charges(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
    ) -> StoreResult<PlanPricingCharges> {
        let mut conn = self.get_conn().await?;
        let plan = PlanRow::find_by_id(&mut conn, plan_id, tenant_id).await?;
        let product_family_id = plan.product_family_id;
        let Some(version) = plan.active_version_id.or(plan.draft_version_id) else {
            return Ok(PlanPricingCharges {
                product_family_id,
                charges: vec![],
            });
        };
        let rows = PriceComponentRow::get_by_plan_version_ids(&mut conn, &[version], tenant_id)
            .await?
            .remove(&version)
            .unwrap_or_default();
        // Named as the version's charge, read as it bills; a product charged twice is chosen
        // once. An included product (no structure) charges nothing to show.
        let mut seen = HashSet::new();
        let mut charges: Vec<PricingCharge> = Vec::new();
        for row in rows {
            let Some(structure) =
                meteroid_domain::price_components::structure_of_json(row.fee_structure)?
            else {
                continue;
            };
            let Some(product_id) = row.product_id.filter(|id| seen.insert(*id)) else {
                continue;
            };
            charges.push(PricingCharge::of(product_id, row.name, &structure));
        }
        charges.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
        Ok(PlanPricingCharges {
            product_family_id,
            charges,
        })
    }

    async fn update_plan_listing(
        &self,
        actor: meteroid_domain::entity_activity::Actor,
        patch: meteroid_domain::PlanPatch,
        sold_for: Option<Option<common_domain::ids::ResourceTypeId>>,
        page: Option<PlanPricingPage>,
        trial: Option<meteroid_domain::trials::PlanTrialChange>,
    ) -> StoreResult<()> {
        use common_domain::ids::BaseId;
        use meteroid_domain::entity_activity::{Activity, ActivityType, AuditInput, EntityType};

        let mut changed: Vec<&'static str> = Vec::new();
        if patch.name.is_some() {
            changed.push("name");
        }
        if patch.description.is_some() {
            changed.push("description");
        }
        if patch.self_service_rank.is_some() {
            changed.push("self_service_rank");
        }
        if patch.issues_license.is_some() {
            changed.push("issues_license");
        }
        let changes_row = !changed.is_empty() || patch.active_version_id.is_some();
        if sold_for.is_some() {
            changed.push("sold_for_resource_type_id");
        }
        let (plan_id, tenant_id) = (patch.id, patch.tenant_id);
        let row_patch: diesel_models::plans::PlanRowPatch = patch.into();
        self.transaction(|conn| {
            let actor = &actor;
            async move {
                if changes_row {
                    row_patch.update(conn).await?;
                }
                if let Some(sold_for) = sold_for {
                    crate::repositories::plans::set_sold_for(conn, tenant_id, plan_id, sold_for)
                        .await?;
                }
                if !changed.is_empty() {
                    let activity = Activity::new(
                        ActivityType::EntityUpdated,
                        EntityType::Plan,
                        plan_id.as_uuid(),
                    )
                    .with_metadata(serde_json::json!({
                        "changes": changed
                            .iter()
                            .map(|field| serde_json::json!({ "field": field }))
                            .collect::<Vec<_>>(),
                    }));
                    self.internal
                        .record_audit_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                        .await?;
                }
                if let Some(page) = page {
                    if page.plan_id != plan_id {
                        return Err(invalid("The copy is another plan's"));
                    }
                    self.write_plan_pricing_page_tx(conn, tenant_id, page)
                        .await?;
                }
                match trial {
                    None => {}
                    Some(meteroid_domain::trials::PlanTrialChange::Terms(terms)) => {
                        crate::services::trials::catalog::set_plan_trial_tx(
                            &self.internal,
                            conn,
                            actor,
                            tenant_id,
                            plan_id,
                            terms,
                        )
                        .await?;
                    }
                    Some(meteroid_domain::trials::PlanTrialChange::StartOffer(change)) => {
                        crate::services::offers::catalog::set_plan_start_offer_tx(
                            &self.internal,
                            conn,
                            actor,
                            tenant_id,
                            plan_id,
                            change,
                        )
                        .await?;
                    }
                }
                Ok(())
            }
            .scope_boxed()
        })
        .await
    }

    async fn update_plan_pricing_page(
        &self,
        tenant_id: TenantId,
        page: PlanPricingPage,
    ) -> StoreResult<PlanPricingPage> {
        self.transaction(|conn| {
            async move { self.write_plan_pricing_page_tx(conn, tenant_id, page).await }
                .scope_boxed()
        })
        .await
    }

    async fn pricing_page(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        request: PricingPageRequest,
    ) -> StoreResult<PricingPage> {
        let mut conn = self.get_conn().await?;
        let family = ProductFamilyRow::find_by_id(&mut conn, product_family_id, tenant_id).await?;
        let tenant = TenantRow::find_by_id(&mut conn, tenant_id).await?;
        let get_started = crate::repositories::product_family_journeys::journey_tx(
            &mut conn,
            tenant_id,
            product_family_id,
        )
        .await?
        .get_started_url(&self.settings.public_url);
        let mut plans = self
            .ladder_plans(&mut conn, tenant_id, product_family_id)
            .await?;
        if let Some(draft) = &request.draft {
            for plan in &mut plans {
                if plan.plan.id == draft.plan_id {
                    with_draft(&mut plan.plan, draft)?;
                } else if draft.popular {
                    // As saving it would: one popular plan per product line.
                    plan.plan.pricing_popular = false;
                }
            }
        }
        // Everything below, cards, currencies and options alike, reads the listed plans only.
        plans.retain(|plan| !plan.plan.pricing_unlisted);
        let catalog = self.catalog_of(&mut conn, tenant_id, &plans).await?;

        let mut currencies: Vec<String> = plans
            .iter()
            .flat_map(|p| p.components.iter())
            .flat_map(|c| c.prices.iter())
            .map(|price| price.currency.trim().to_ascii_uppercase())
            .collect();
        currencies.sort();
        currencies.dedup();
        let priced_plans: Vec<&LadderPlan> = plans.iter().filter(|p| !p.bills_nothing()).collect();
        let sold: Vec<(String, usize)> = currencies
            .into_iter()
            .map(|currency| {
                let count = priced_plans
                    .iter()
                    .filter(|p| !p.sold_in(&currency).is_empty())
                    .count();
                (currency, count)
            })
            .filter(|(_, count)| *count > 0)
            .collect();
        let switches: PricingPageSwitches =
            PricingPageSwitchesRow::find(&mut conn, tenant_id, product_family_id)
                .await?
                .map_or_else(
                    || PricingPageSwitches::automatic(product_family_id),
                    Into::into,
                );
        let sold = match switches.options.as_deref() {
            Some(aliases) => currencies_selling(sold, |currency| {
                sells_named_in(&priced_plans, aliases, currency)
            }),
            None => sold,
        };
        let (sold, named) = offered_currencies(sold, switches.currencies.as_deref());
        let currency = chosen_currency(&sold, named, &request, &tenant.reporting_currency);
        let precision =
            meteroid_domain::constants::Currencies::resolve_currency_precision(&currency);

        let plan_options: Vec<Vec<&PlanOption>> =
            plans.iter().map(|plan| plan.sold_in(&currency)).collect();
        let priced: Vec<&Vec<&PlanOption>> = plans
            .iter()
            .zip(&plan_options)
            .filter(|(plan, _)| !plan.bills_nothing())
            .map(|(_, sold)| sold)
            .collect();
        let options = switch_options(&priced, switches.options.as_deref());
        let shown = request
            .option
            .as_deref()
            .and_then(|asked| {
                options
                    .iter()
                    .find(|o| o.alias.eq_ignore_ascii_case(asked.trim()))
            })
            .or_else(|| options.first())
            .map(|o| o.alias.clone());

        // How the option shown bills where it is sold: a plan of one option billing alike needs
        // no note ("Billed monthly" under Monthly says nothing).
        let shown_period = shown.as_deref().and_then(|alias| {
            plans
                .iter()
                .zip(plan_options.iter())
                .find_map(|(plan, sold)| {
                    sold.iter()
                        .find(|o| o.alias.eq_ignore_ascii_case(alias))
                        .and_then(|o| {
                            card_period(&narrowed(
                                &plan.components,
                                &OptionPricing::new(o.id, &currency),
                            ))
                        })
                })
        });
        // Where a card's usage levels go past their largest ("More").
        let sellers: Vec<LadderSeller<'_>> = plans
            .iter()
            .map(|plan| LadderSeller {
                name: &plan.plan.name,
                sales_led: plan.plan.pricing_sales_led,
                contact_url: plan.plan.pricing_contact_url.as_deref(),
            })
            .collect();
        let plan_ids: Vec<PlanId> = plans.iter().map(|plan| plan.plan.id).collect();
        let trials =
            crate::services::trials::catalog::plan_trials_tx(&mut conn, tenant_id, &plan_ids)
                .await?;
        let mut cards: Vec<PricingCard> = Vec::with_capacity(plans.len());
        let mut not_sold = Vec::new();
        for (at, (plan, sold)) in plans.iter().zip(plan_options).enumerate() {
            // Not buyable in the currency: off the page, as a visitor could not take it.
            if sold.is_empty() && !plan.bills_nothing() && !plan.plan.pricing_sales_led {
                not_sold.push(plan.plan.name.clone());
                continue;
            }
            let highlights = highlights_of(&plan.plan)?;
            // Resolved per plan: entitlements have no bulk resolution by version yet.
            let resolved: HashMap<FeatureId, ResolvedEntitlement> = if highlights
                .iter()
                .any(|h| matches!(h, Highlight::Feature(_)))
            {
                self.resolve_entitlements_for_entity(
                    &mut conn,
                    tenant_id,
                    ResolveTarget::PlanVersion(plan.version.id),
                )
                .await?
                .into_iter()
                .map(|entitlement| (entitlement.feature.id, entitlement))
                .collect()
            } else {
                HashMap::new()
            };

            let (option, fallback) = match shown_option(&sold, shown.as_deref()) {
                Some((option, fallback)) => (Some(option), fallback),
                None => (None, false),
            };
            // The saving reads against the option billing the same plan monthly.
            let monthly = sold.iter().copied().find(|o| {
                let cells = narrowed(&plan.components, &OptionPricing::new(o.id, &currency));
                Some(o.id) != option.map(|shown| shown.id)
                    && card_period(&cells) == Some(BillingPeriodEnum::Monthly)
            });
            let hide_price = plan.plan.pricing_sales_led && plan.plan.pricing_hide_price;
            // A hidden price never leaves here: the page is public.
            let mut price = card_price(plan, option, monthly, &currency, &catalog, precision)
                .filter(|_| !hide_price);
            if let Some(levels) = price.as_mut().and_then(|price| price.levels.as_mut()) {
                levels.more = levels_more(&sellers, at);
            }
            let option_note = match (option, &price) {
                (Some(_), Some(price))
                    if fallback && sold.len() == 1 && price.period == shown_period =>
                {
                    None
                }
                (Some(option), Some(price)) if fallback && !plan.bills_nothing() => {
                    option_note(&sold, option, price.period)
                }
                _ => None,
            };
            let free = price
                .as_ref()
                .is_some_and(|p| p.amount.is_zero() && p.extras.is_empty() && !p.partial);
            // As the editor's preview passes it: the option shown when the plan sells it.
            let cta_url = get_started
                .as_deref()
                .filter(|_| !plan.plan.pricing_sales_led)
                .and_then(|base| {
                    let passed = option.filter(|_| shown.is_some() && !fallback);
                    with_card_params(
                        base,
                        plan.plan.id,
                        &currency,
                        passed.map(|o| o.alias.as_str()),
                    )
                });
            let custom_price = custom_price_for(
                &custom_prices_of(&plan.plan)?,
                option.map(|o| o.alias.as_str()),
                &currency,
            )
            .cloned();
            let includes_plan_name = cards.last().map(|card| card.plan_name.clone());
            cards.push(PricingCard {
                plan_id: plan.plan.id,
                plan_name: plan.plan.name.clone(),
                tagline: plan.plan.pricing_tagline.clone(),
                popular: plan.plan.pricing_popular,
                cta_label: plan.plan.pricing_cta_label.clone(),
                free,
                price,
                options: sold.iter().map(|o| o.alias.clone()).collect(),
                includes_plan_name,
                highlights: highlights
                    .iter()
                    .filter_map(|h| render_highlight(h, &resolved))
                    .collect(),
                trial_days: trials
                    .get(&plan.plan.id)
                    .map(|trial| trial.offer.duration_days),
                sales_led: plan.plan.pricing_sales_led,
                hide_price,
                contact_url: plan
                    .plan
                    .pricing_contact_url
                    .clone()
                    .filter(|_| plan.plan.pricing_sales_led),
                option_note,
                cta_url,
                custom_price,
            });
        }

        Ok(PricingPage {
            product_family_id,
            product_family_name: family.name,
            currency,
            option: shown,
            options,
            currencies: sold.into_iter().map(|(currency, _)| currency).collect(),
            cards,
            not_sold,
        })
    }

    async fn get_pricing_page_switches(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<PricingPageSwitches> {
        let mut conn = self.get_conn().await?;
        ProductFamilyRow::find_by_id(&mut conn, product_family_id, tenant_id).await?;
        Ok(
            PricingPageSwitchesRow::find(&mut conn, tenant_id, product_family_id)
                .await?
                .map_or_else(
                    || PricingPageSwitches::automatic(product_family_id),
                    Into::into,
                ),
        )
    }

    async fn save_pricing_page_switches(
        &self,
        tenant_id: TenantId,
        switches: PricingPageSwitches,
    ) -> StoreResult<PricingPageSwitches> {
        let mut conn = self.get_conn().await?;
        let product_family_id = switches.product_family_id;
        ProductFamilyRow::find_by_id(&mut conn, product_family_id, tenant_id).await?;
        let mut plans = self
            .ladder_plans(&mut conn, tenant_id, product_family_id)
            .await?;
        // What the page's switches name is checked against what the page shows.
        plans.retain(|plan| !plan.plan.pricing_unlisted);
        let options = switches
            .options
            .map(|aliases| checked_page_options(aliases, &plans))
            .transpose()?
            .flatten();
        let currencies = switches
            .currencies
            .map(|codes| checked_page_currencies(codes, &plans))
            .transpose()?
            .flatten();
        if let (Some(aliases), Some(codes)) = (&options, &currencies) {
            let plans: Vec<&LadderPlan> = plans.iter().collect();
            if let Some(code) = codes
                .iter()
                .find(|code| !sells_named_in(&plans, aliases, code))
            {
                return Err(invalid(format!(
                    "None of the page's options is sold in {code}"
                )));
            }
        }
        let stored = |values: Option<Vec<String>>| {
            values.map(|values| values.into_iter().map(Some).collect())
        };
        Ok(PricingPageSwitchesRow {
            product_family_id,
            tenant_id,
            page_options: stored(options),
            page_currencies: stored(currencies),
        }
        .upsert(&mut conn)
        .await?
        .into())
    }
}

impl Store {
    /// `update_plan_pricing_page` inside the caller's transaction.
    pub(crate) async fn write_plan_pricing_page_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        page: PlanPricingPage,
    ) -> StoreResult<PlanPricingPage> {
        let tagline = checked_copy(page.tagline, "tagline")?;
        let cta_label = checked_copy(page.cta_label, "button's text")?;
        let highlights = checked_highlights(page.highlights)?;
        let product_order = checked_order(page.product_order)?;
        let hidden_product_ids = checked_hidden(page.hidden_product_ids)?;
        let custom_prices = custom_prices_json(&checked_custom_prices(page.custom_prices)?)?;
        let sales_led = page.sales_led;
        // Hiding the price and the contact link only read for a sales-led plan (the cards gate
        // them), but stay stored, so a plan sold self-serve for a while keeps them.
        let hide_price = page.hide_price;
        let unlisted = page.unlisted;
        let contact_url = page
            .contact_url
            .map(|url| url.trim().to_owned())
            .filter(|url| !url.is_empty());
        validate_redirect_url("The contact link", contact_url.as_deref()).map_err(Report::new)?;
        let highlights_json = serde_json::to_value(&highlights).map_err(|e| {
            Report::new(StoreError::SerdeError(
                "Failed to serialize pricing highlights".to_owned(),
                e,
            ))
        })?;
        let (plan_id, popular) = (page.plan_id, page.popular);
        let plan = PlanRow::find_by_id(conn, plan_id, tenant_id).await?;
        let chosen: Vec<ProductId> = distinct(
            product_order
                .iter()
                .chain(hidden_product_ids.iter())
                .copied()
                .collect(),
        );
        if !chosen.is_empty() {
            // Products, not charges: the choice holds in every version pricing them.
            let known: HashSet<ProductId> = ProductRow::list_by_ids(conn, &chosen, tenant_id)
                .await?
                .into_iter()
                .map(|row| row.id)
                .collect();
            if chosen.iter().any(|id| !known.contains(id)) {
                return Err(invalid("Pick charges among the products of the catalog"));
            }
        }
        let feature_ids: Vec<FeatureId> = highlights
            .iter()
            .filter_map(|h| match h {
                Highlight::Feature(id) => Some(*id),
                Highlight::Text(_) => None,
            })
            .collect();
        if !feature_ids.is_empty() {
            // Only what the published version grants: a highlight shows its value.
            let granted: HashMap<FeatureId, ResolvedEntitlement> = match plan.active_version_id {
                Some(version) => self
                    .resolve_entitlements_for_entity(
                        conn,
                        tenant_id,
                        ResolveTarget::PlanVersion(version),
                    )
                    .await?
                    .into_iter()
                    .map(|entitlement| (entitlement.feature.id, entitlement))
                    .collect(),
                None => HashMap::new(),
            };
            if feature_ids
                .iter()
                .any(|id| render_highlight(&Highlight::Feature(*id), &granted).is_none())
            {
                return Err(invalid(
                    "Pick highlights among the features the plan's published version grants",
                ));
            }
        }
        if popular {
            // Locked, so two plans marked at once never both hold the flag.
            PlanRow::lock_by_product_family(conn, plan.product_family_id, tenant_id).await?;
            PlanRow::clear_pricing_popular(conn, tenant_id, plan.product_family_id, plan.id)
                .await?;
        }
        let row = PlanRow::update_pricing_page(
            conn,
            plan.id,
            tenant_id,
            tagline,
            popular,
            cta_label,
            highlights_json,
            sales_led,
            hide_price,
            unlisted,
            contact_url,
            product_order,
            hidden_product_ids,
            custom_prices,
        )
        .await?;
        page_of(&row)
    }
}

/// The tenant's active plan versions billing nothing (`bills_nothing`, ADR-0028), by content
/// whatever their type: sold in every currency, so a currency filter of plans keeps them. One SQL
/// pass; the prices and legacy fees it cannot read are judged here as the domain reads them.
pub(crate) async fn free_active_versions_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> StoreResult<Vec<PlanVersionId>> {
    let rows = PlanRow::list_active_versions_billing_nothing(conn, tenant_id).await?;
    let mut billing: HashSet<PlanVersionId> = HashSet::new();
    let mut seen: HashSet<PlanVersionId> = HashSet::new();
    let mut free: Vec<PlanVersionId> = Vec::new();
    for row in rows {
        let money = match (row.pricing, row.legacy_fee) {
            (Some(pricing), _) => {
                let pricing: meteroid_domain::prices::Pricing = serde_json::from_value(pricing)
                    .map_err(|e| {
                        Report::new(StoreError::SerdeError(
                            "Failed to deserialize Pricing".to_string(),
                            e,
                        ))
                    })?;
                pricing.charges()
                    || matches!(pricing, meteroid_domain::prices::Pricing::Credit { .. })
            }
            (None, Some(legacy_fee)) => extract_legacy_pricing(&legacy_fee, row.currency)?
                .pricing_entries
                .iter()
                .any(|(_, pricing)| {
                    pricing.charges()
                        || matches!(pricing, meteroid_domain::prices::Pricing::Credit { .. })
                }),
            (None, None) => false,
        };
        if money {
            billing.insert(row.version_id);
        }
        if seen.insert(row.version_id) {
            free.push(row.version_id);
        }
    }
    free.retain(|version| !billing.contains(version));
    Ok(free)
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::{BaseId, PlanOptionId};

    fn option(alias: &str, name: &str) -> PlanOption {
        PlanOption {
            id: PlanOptionId::new(),
            plan_version_id: PlanVersionId::new(),
            name: name.to_string(),
            alias: alias.to_string(),
            position: 0,
            hidden: false,
        }
    }

    fn aliases(options: &[PageOption]) -> Vec<&str> {
        options.iter().map(|o| o.alias.as_str()).collect()
    }

    fn named(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    fn asking(currency: Option<&str>) -> PricingPageRequest {
        PricingPageRequest {
            currency: currency.map(str::to_string),
            option: None,
            draft: None,
        }
    }

    #[test]
    fn named_options_keep_their_order_and_drop_those_unsold() {
        let (monthly, annual) = (option("monthly", "Monthly"), option("annual", "Yearly"));
        let starter = vec![&monthly];
        let pro = vec![&monthly, &annual];
        let priced = [&starter, &pro];
        let chosen = named(&["annual", "quarterly", "monthly"]);
        let options = switch_options(&priced, Some(chosen.as_slice()));
        assert_eq!(aliases(&options), ["annual", "monthly"]);
        assert_eq!(options[0].name, "Yearly");
    }

    #[test]
    fn an_option_one_plan_sells_shows_when_named() {
        let (monthly, annual) = (option("monthly", "Monthly"), option("annual", "Annual"));
        let starter = vec![&monthly];
        let pro = vec![&monthly, &annual];
        let priced = [&starter, &pro];
        assert_eq!(aliases(&switch_options(&priced, None)), ["monthly"]);
        let chosen = named(&["monthly", "annual"]);
        assert_eq!(
            aliases(&switch_options(&priced, Some(chosen.as_slice()))),
            ["monthly", "annual"]
        );
    }

    #[test]
    fn options_named_but_none_sold_fall_back_to_those_shared() {
        let (monthly, annual) = (option("monthly", "Monthly"), option("annual", "Annual"));
        let starter = vec![&monthly, &annual];
        let pro = vec![&monthly, &annual];
        let priced = [&starter, &pro];
        let chosen = named(&["quarterly"]);
        assert_eq!(
            aliases(&switch_options(&priced, Some(chosen.as_slice()))),
            ["monthly", "annual"]
        );
    }

    #[test]
    fn named_currencies_keep_their_order_and_the_first_is_shown() {
        let sold = vec![
            ("BRL".to_string(), 2),
            ("EUR".to_string(), 3),
            ("USD".to_string(), 3),
        ];
        let chosen = named(&["eur", "USD", "GBP"]);
        let (offered, by_name) = offered_currencies(sold, Some(chosen.as_slice()));
        assert!(by_name);
        assert_eq!(
            offered.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(),
            ["EUR", "USD"]
        );
        assert_eq!(
            chosen_currency(&offered, by_name, &asking(None), "USD"),
            "EUR"
        );
        assert_eq!(
            chosen_currency(&offered, by_name, &asking(Some("usd")), "EUR"),
            "USD"
        );
        assert_eq!(
            chosen_currency(&offered, by_name, &asking(Some("BRL")), "USD"),
            "EUR"
        );
    }

    #[test]
    fn unnamed_currencies_default_to_the_tenants() {
        let sold = vec![("EUR".to_string(), 3), ("USD".to_string(), 1)];
        let (offered, by_name) = offered_currencies(sold, None);
        assert!(!by_name);
        assert_eq!(offered.len(), 2);
        assert_eq!(
            chosen_currency(&offered, by_name, &asking(None), "USD"),
            "USD"
        );
        assert_eq!(
            chosen_currency(&offered, by_name, &asking(None), "GBP"),
            "EUR"
        );
    }

    #[test]
    fn named_options_keep_the_currencies_selling_one() {
        let sold = vec![
            ("EUR".to_string(), 2),
            ("GBP".to_string(), 1),
            ("USD".to_string(), 2),
        ];
        let kept = currencies_selling(sold.clone(), |currency| currency != "GBP");
        assert_eq!(
            kept.iter().map(|(c, _)| c.as_str()).collect::<Vec<_>>(),
            ["EUR", "USD"]
        );
        assert_eq!(currencies_selling(sold, |_| false).len(), 3);
    }

    #[test]
    fn currencies_named_but_none_sold_offer_every_one() {
        let sold = vec![("EUR".to_string(), 1), ("USD".to_string(), 1)];
        let chosen = named(&["GBP"]);
        let (offered, by_name) = offered_currencies(sold, Some(chosen.as_slice()));
        assert!(!by_name);
        assert_eq!(offered.len(), 2);
    }
}
