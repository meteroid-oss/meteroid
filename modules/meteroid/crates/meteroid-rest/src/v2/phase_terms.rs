//! A phase's terms in v2's shape (ADR 0023): the charges it prices, adds or removes, its add-ons,
//! promotions, seat floors, minimum and plan switch. A subscription's timeline (Enterprise) and
//! the phases a creation states read and write them.
use crate::v2::Reader;
use crate::v2::bounds;
use crate::v2::charges::to_domain;
use crate::v2::charges::{
    Charge, ChargePrice, OptionSet, Preset, PriceModel, Quantity, StoredCharge, StoredPrice,
    Timing, render,
};
use crate::v2::entitlements::model::{EntitlementEffect, EntitlementValue};
use crate::v2::ids;
use crate::v2::offers::{
    GrantNames, credit_in, discount_in, discount_value_out, effect_out, entitlement_in,
};
use crate::v2::problem::Problem;
use crate::v2::references::CatalogNames;
use crate::v2::references::{resolve_refs, resolve_refs_of};
use crate::v2::refs::{AddOnRef, FeatureRef};
use crate::v2::subscriptions::render::fee_charge;
use crate::v2::subscriptions::resolve::{
    cells, every_option, not_found_at, override_price, own_charge, own_charge_of, plan_stored,
};
use crate::v2::vocab::{CreditScope, DiscountValue};
use common_domain::ids::{
    AddOnId, BaseId, ManagedQuantityId, PlanId, PriceComponentId, PriceId, ProductId,
    SubscriptionPriceComponentId, TenantId,
};
use meteroid_domain::add_ons::AddOn;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::enums::BillingType;
use meteroid_domain::managed_quantities::ManagedQuantity;
use meteroid_domain::offers::GrantDefinition;
use meteroid_domain::price_components::{PriceEntry, PriceInput};
use meteroid_domain::prices::{FeeStructure, Pricing};
use meteroid_domain::scheduled_events::PhaseSeats;
use meteroid_domain::subscription_phases as domain;
use meteroid_domain::{
    FullPlan, PlanVersionFilter, Price, PriceComponent, SubscriptionComponent, SubscriptionDetails,
};
use meteroid_store::repositories::add_ons::{AddOnInterface, AddOnInterfaceAuto};
use meteroid_store::repositories::prices::PriceInterface;
use meteroid_store::repositories::{CatalogCodesInterface, PlansInterface};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use utoipa::ToSchema;

/// The longest a phase's promotion lasts, in months.
const MAX_PROMOTION_MONTHS: u32 = 120;

/// The minimum commitment a phase bills.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PhaseMinimum {
    /// The one before stays.
    Kept,
    /// No minimum from the phase's start.
    Ended,
    /// This amount per period, in minor units, on `products` (by id or code; every charge when
    /// empty).
    Amount {
        amount: i64,
        #[serde(default)]
        products: Vec<String>,
    },
}

pub fn kept() -> PhaseMinimum {
    PhaseMinimum::Kept
}

/// A charge a phase prices, adds or removes: one of the subscription's (`charge`), one of the
/// plan's (`plan_charge`), or one it adds (`added`, or `new_product` for a product it makes). A
/// charge named is priced by one amount (`price`), an amount in each option and currency the plan
/// sells it in (`prices`, a plan's phases, as its charges list them), a price of any model
/// (`model`) or a catalog price of its product (`price_id`), or `removed`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
pub struct PhaseCharge {
    /// The subscription's charge, in a subscription's timeline: the `id` its charge reads on
    /// `GET /subscriptions/{id_or_external_id}` (`sub_price_…`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "common_domain::ids::string_serde_opt"
    )]
    pub charge: Option<SubscriptionPriceComponentId>,
    /// The plan's charge, by its id or its product's code: of the plan this phase or an earlier
    /// one switches to, else of the plan bought. In a subscription's timeline, a charge of the
    /// plan it is on is named by id only: the `plan_charge` its charge reads on
    /// `GET /subscriptions/{id_or_external_id}` (`price_…`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_charge: Option<String>,
    /// A charge the phase adds, with one price in the subscription's currency, or none and a
    /// catalog price of its product (`price_id`): the next phase restating it continues it, one
    /// leaving it out ends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<Charge>,
    /// A charge the phase adds for a product it makes, as `added`; read so until the phase is
    /// set, then as `added`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_product: Option<PhaseNewProduct>,
    /// Read only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One amount, in the subscription's currency: a rate, a seat's or a unit's price, or a
    /// capacity's base rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub price: Option<Decimal>,
    /// A price of any model, in the subscription's currency and major units, on the charge's
    /// cadence: the charge keeps how it bills its product. Read when v2 can express it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<PriceModel>,
    /// A catalog price of the charge's product, in the subscription's currency.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "common_domain::ids::string_serde_opt"
    )]
    pub price_id: Option<PriceId>,
    /// Billed nothing over the phase; the next phase not removing it bills it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// A plan's phase: the plan charge's price in each option and currency the plan sells it in,
    /// as its `charges` list them (any model; `option` `*` for every option), every one of them;
    /// a subscription takes its own option's and currency's. Needed for a charge sold at several
    /// prices, where one `price` or `model` would name none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prices: Vec<ChargePrice>,
}

/// A charge for a product the phase makes, in the plan's product family and outside the
/// catalog, when the phase is set: a charge's composition and its one price in the
/// subscription's currency.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PhaseNewProduct {
    /// The product's name, 1 to 255 characters; the charge's too.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<Preset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<Quantity>,
    /// Usage free each period before a per-unit price applies (metered quantities only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub included: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timing: Option<Timing>,
    /// One, in the subscription's currency, `*`.
    #[serde(default)]
    pub prices: Vec<ChargePrice>,
}

impl PhaseNewProduct {
    /// The charge it reads as, its product unnamed.
    fn charge(&self) -> Charge {
        Charge {
            product: String::new(),
            name: Some(self.name.clone()),
            preset: self.preset,
            quantity: self.quantity.clone(),
            included: self.included,
            timing: self.timing,
            prices: self.prices.clone(),
        }
    }

    fn of(name: String, charge: Charge) -> Self {
        PhaseNewProduct {
            name,
            preset: charge.preset,
            quantity: charge.quantity,
            included: charge.included,
            timing: charge.timing,
            prices: charge.prices,
        }
    }
}

fn one() -> u32 {
    1
}

/// An add-on over a phase: added at its catalog price, at one amount (`price`), a price of any
/// model (`model`), another catalog price of its product (`price_id`) or `free`, or `removed`.
/// One the phase adds and the next leaves out ends there.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
pub struct PhaseAddOn {
    /// By its id or its code; responses name it by code.
    pub add_on: String,
    /// Instances held, 1 to 2147483647; 1 when left out.
    #[serde(default = "one")]
    pub quantity: u32,
    /// One amount, in the subscription's currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub price: Option<Decimal>,
    /// A price of any model, in the subscription's currency and major units: the add-on keeps
    /// how it bills its product.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<PriceModel>,
    /// A catalog price of the add-on's product, in the subscription's currency.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "common_domain::ids::string_serde_opt"
    )]
    pub price_id: Option<PriceId>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub free: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// Read only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// A catalog object named in a write: by its id or its code, or as a response names it
/// (`{"id": …, "code": …}`, read by its id).
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(untagged)]
pub enum CatalogKey {
    Key(String),
    Ref(CatalogRefInput),
}

/// A catalog object as a response names it.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CatalogRefInput {
    /// Its id.
    pub id: String,
    /// Its code, not read: the id names it.
    #[serde(default)]
    pub code: Option<String>,
}

impl CatalogKey {
    pub fn key(&self) -> &str {
        match self {
            CatalogKey::Key(key) => key,
            CatalogKey::Ref(named) => &named.id,
        }
    }
}

/// A promotion over a phase, from its start, for `months` or the whole phase: a `discount`,
/// promotional `credit` or an `entitlement`. An add-on over a phase is one of its `add_ons`,
/// never a promotion.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PhasePromotionInput {
    Discount(PhaseDiscountInput),
    Credit(PhaseCreditInput),
    Entitlement(PhaseEntitlementInput),
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PhaseDiscountInput {
    pub discount: DiscountValue,
    /// Only these add-ons' lines, by code or id (or as read); the whole invoice when left out.
    #[serde(default)]
    pub add_ons: Vec<CatalogKey>,
    /// 1 to 120, shorter than the phase; the whole phase when left out.
    #[serde(default)]
    pub months: Option<u32>,
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PhaseCreditInput {
    /// Positive, in the major unit of `currency`, as a decimal string.
    #[serde(rename = "amount_decimal")]
    #[schema(value_type = String, format = "decimal", example = "25")]
    pub amount: Decimal,
    /// ISO 4217.
    pub currency: String,
    #[serde(
        rename = "amounts_decimal",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    #[schema(schema_with = crate::v2::vocab::other_amounts)]
    pub amounts: BTreeMap<String, Decimal>,
    /// `customer` when left out.
    #[serde(default)]
    pub scope: Option<CreditScope>,
    /// How long it is spendable; the whole phase when left out.
    #[serde(default)]
    pub months: Option<u32>,
}

#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PhaseEntitlementInput {
    /// The feature, by code or id (or as read).
    pub feature: CatalogKey,
    pub value: EntitlementValue,
    /// `set` when left out.
    #[serde(default)]
    pub effect: Option<EntitlementEffect>,
    /// 1 to 120, shorter than the phase; the whole phase when left out.
    #[serde(default)]
    pub months: Option<u32>,
}

impl PhasePromotionInput {
    fn months(&self) -> Option<u32> {
        match self {
            PhasePromotionInput::Discount(p) => p.months,
            PhasePromotionInput::Credit(p) => p.months,
            PhasePromotionInput::Entitlement(p) => p.months,
        }
    }
}

/// A promotion over a phase, as written.
#[derive(Serialize, ToSchema, Debug, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PhasePromotion {
    Discount(PhaseDiscount),
    Credit(PhaseCredit),
    Entitlement(PhaseEntitlement),
}

#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PhaseDiscount {
    pub discount: DiscountValue,
    /// Only these add-ons' lines; the whole invoice when empty.
    pub add_ons: Vec<AddOnRef>,
    /// Absent: the whole phase.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub months: Option<u32>,
}

#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PhaseCredit {
    /// In the major unit of `currency`, as a decimal string.
    #[serde(rename = "amount_decimal")]
    #[schema(value_type = String, format = "decimal", example = "25")]
    pub amount: Decimal,
    pub currency: String,
    #[serde(
        rename = "amounts_decimal",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    #[schema(schema_with = crate::v2::vocab::other_amounts)]
    pub amounts: BTreeMap<String, Decimal>,
    pub scope: CreditScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub months: Option<u32>,
}

#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct PhaseEntitlement {
    pub feature: FeatureRef,
    pub value: EntitlementValue,
    pub effect: EntitlementEffect,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub months: Option<u32>,
}

/// The least seats of a managed quantity the phase bills, over every charge counting it.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
pub struct PhaseSeatFloor {
    /// The managed quantity, by its id or its code; responses name it by code.
    pub managed_quantity: String,
    /// The least count billed, a whole decimal string.
    #[serde(with = "crate::v2::charges::count_str_u32")]
    #[schema(value_type = String, format = "decimal", example = "10")]
    pub seats: u32,
}

/// The plan a phase switches to, priced from the phase's start.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
pub struct PhasePlan {
    /// By its id or its code.
    pub plan: String,
    /// The published version; none: the active one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i32>,
    /// By alias; none: the subscription's alias when the version has it, else the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option: Option<String>,
}

// ── Writing ─────────────────────────────────────────────────────────

/// A plan's charges as a subscription in `currency` buys them, for plan charges to name.
pub struct PlanCharges {
    pub fp: FullPlan,
    pub cells: Vec<PriceComponent>,
}

impl PlanCharges {
    /// `fp`'s charges in the option `alias` names (the version's first when it has none of
    /// that alias) and `currency`.
    pub fn of(fp: FullPlan, alias: Option<&str>, currency: &str) -> Self {
        let options = &fp.version.options;
        let option = alias
            .and_then(|alias| {
                options
                    .iter()
                    .find(|option| option.alias.eq_ignore_ascii_case(alias.trim()))
            })
            .or_else(|| options.first());
        let cells = cells(&fp, option, currency);
        PlanCharges { fp, cells }
    }

    /// The charge `raw` names, by its id or its product's code.
    fn named(&self, raw: &str, path: &str) -> Result<&PriceComponent, Problem> {
        let raw = raw.trim();
        if let Some(id) = ids::parse_id::<PriceComponentId>(raw) {
            return self
                .cells
                .iter()
                .find(|component| component.id == id)
                .ok_or_else(|| {
                    Problem::field(path, "not_found", format!("The plan has no charge {raw}"))
                });
        }
        crate::v2::subscriptions::resolve::plan_charge(&self.fp, &self.cells, raw, path)
    }
}

/// What a phase's charges are named against: the subscription's currency, its charges (in a
/// subscription's timeline), and the plan its plan charges are of.
pub struct ChargeScope<'a> {
    pub currency: &'a str,
    pub period: BillingPeriodEnum,
    pub subscription: Option<&'a SubscriptionDetails>,
    pub plan: Option<&'a PlanCharges>,
}

/// A phase's terms as a request writes them; its plan and proration are the caller's.
pub struct TermsAsked<'a> {
    pub charges: &'a [PhaseCharge],
    pub add_ons: &'a [PhaseAddOn],
    pub promotions: &'a [PhasePromotionInput],
    pub min_seats: &'a [PhaseSeatFloor],
    pub minimum: &'a PhaseMinimum,
}

/// The terms `asked` at `at`, every reference resolved and checked at its pointer.
pub async fn terms_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    quantities: &[ManagedQuantity],
    asked: TermsAsked<'_>,
    scope: &ChargeScope<'_>,
    at: &str,
) -> Result<domain::PhaseTerms, Problem> {
    Ok(domain::PhaseTerms {
        components: charges_in(reader, tenant_id, asked.charges, scope, at).await?,
        add_ons: add_ons_in(reader, tenant_id, asked.add_ons, scope, at).await?,
        promotions: promotions_in(reader, tenant_id, asked.promotions, scope.currency, at).await?,
        min_seats: seats_in(quantities, asked.min_seats, at)?,
        minimum: minimum_in(reader, tenant_id, asked.minimum, at).await?,
        plan: None,
        prorated: false,
    })
}

/// `problem` with the errors at `from` (or under it) moved to `to`.
fn repath(mut problem: Problem, from: &str, to: &str) -> Problem {
    for error in &mut problem.errors {
        if let Some(rest) = error.path.strip_prefix(from)
            && (rest.is_empty() || rest.starts_with('/'))
        {
            error.path = format!("{to}{rest}");
        }
    }
    problem
}

/// The subscription's row of the charge `lineage` names.
fn lineage_row(
    details: &SubscriptionDetails,
    lineage: SubscriptionPriceComponentId,
) -> Option<&SubscriptionComponent> {
    details
        .price_components
        .iter()
        .find(|component| component.lineage() == lineage)
}

/// The price `model` asks of the subscription's row `row`, refused at `path` (`field` naming
/// the row) when it bills the charge differently.
async fn row_price(
    reader: &impl Reader,
    tenant_id: TenantId,
    row: &SubscriptionComponent,
    model: &PriceModel,
    scope: &ChargeScope<'_>,
    path: &str,
    field: &str,
) -> Result<PriceInput, Problem> {
    let product_id = row.product_id.ok_or_else(|| {
        Problem::not_expressible(
            format!("{path}/{field}"),
            "a charge without a product: price it with API v1",
        )
    })?;
    let stored = fee_charge(
        &row.name,
        product_id,
        &row.fee,
        row.period,
        scope.period,
        scope.currency,
    );
    let cadence = row
        .period
        .as_billing_period_opt()
        .unwrap_or(scope.period)
        .into();
    let price = override_price(
        reader,
        tenant_id,
        &stored,
        model,
        cadence,
        scope.currency,
        path,
    )
    .await
    .map_err(|problem| repath(problem, &format!("{path}/price"), &format!("{path}/model")))?;
    Ok(price)
}

/// The catalog price `id` names, of the charge's `product` when known, in `currency`; refused
/// at `path`.
async fn catalog_price(
    reader: &impl Reader,
    tenant_id: TenantId,
    id: PriceId,
    product: Option<ProductId>,
    currency: &str,
    path: &str,
) -> Result<Price, Problem> {
    let price = reader
        .store()
        .list_prices_by_ids(&[id], tenant_id)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| Problem::field(path, "not_found", format!("price {id} not found")))?;
    if product.is_some_and(|product| product != price.product_id) {
        return Err(Problem::field(
            path,
            "invalid",
            format!("Price {id} is not a price of the charge's product"),
        ));
    }
    if !price.currency.eq_ignore_ascii_case(currency) {
        return Err(Problem::field(
            path,
            "invalid",
            format!(
                "Price {id} is in {}: the subscription is billed in {currency}",
                price.currency
            ),
        ));
    }
    Ok(price)
}

/// The product id a charge for a product still to make is checked and read under.
fn unmade_product() -> ProductId {
    ProductId::from(uuid::Uuid::nil())
}

fn added_component(
    name: String,
    product_id: Option<ProductId>,
    new_product_name: Option<String>,
    fee_structure: FeeStructure,
    price_entry: PriceEntry,
) -> domain::PhaseComponent {
    domain::PhaseComponent {
        product: Some(domain::PhaseProduct {
            product_id,
            fee_structure,
            new_product_name,
        }),
        price_entry: Some(price_entry),
        name: Some(name),
        ..Default::default()
    }
}

/// A charge the phase adds for a catalog product: at its own price, or a catalog price of the
/// product (`price_id`) on the composition `added` states.
async fn added_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    added: &Charge,
    charge: &PhaseCharge,
    scope: &ChargeScope<'_>,
    path: &str,
) -> Result<domain::PhaseComponent, Problem> {
    if charge.price.is_some() || charge.model.is_some() || charge.removed {
        return Err(Problem::field(
            path,
            "invalid",
            "A charge the phase adds is priced by its own `prices`, or a catalog price \
             (`price_id`)",
        ));
    }
    let at = format!("{path}/added");
    let Some(price_id) = charge.price_id else {
        let (name, product_id, fee_structure, price) =
            own_charge(reader, tenant_id, added, scope.currency, &at).await?;
        return Ok(added_component(
            name,
            Some(product_id),
            None,
            fee_structure,
            PriceEntry::New(price),
        ));
    };
    if !added.prices.is_empty() {
        return Err(Problem::field(
            format!("{at}/prices"),
            "invalid",
            "A charge priced by a catalog price (`price_id`) has no prices of its own",
        ));
    }
    let refs = resolve_refs(reader, tenant_id, added, &at).await?;
    let asked = to_domain(added, &refs, &at)?;
    let Some(mut structure) = asked.structure else {
        return Err(Problem::field(
            format!("{at}/quantity"),
            "required",
            "A charge added to a subscription is priced: send its quantity or a preset",
        ));
    };
    let price = catalog_price(
        reader,
        tenant_id,
        price_id,
        Some(asked.product_id),
        scope.currency,
        &format!("{path}/price_id"),
    )
    .await?;
    // One unit each period in advance reads as a flat fee; a unit price bills it as a quantity.
    if matches!(structure, FeeStructure::Rate {})
        && matches!(price.pricing, Pricing::ExtraRecurring { .. })
    {
        structure = FeeStructure::ExtraRecurring {
            billing_type: BillingType::Advance,
        };
    }
    Ok(added_component(
        asked.name,
        Some(asked.product_id),
        None,
        structure,
        PriceEntry::Existing(price_id),
    ))
}

/// A charge the phase adds for a product it makes, at its own price.
async fn new_product_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    new: &PhaseNewProduct,
    charge: &PhaseCharge,
    scope: &ChargeScope<'_>,
    path: &str,
) -> Result<domain::PhaseComponent, Problem> {
    if charge.price.is_some()
        || charge.model.is_some()
        || charge.price_id.is_some()
        || charge.removed
    {
        return Err(Problem::field(
            path,
            "invalid",
            "A charge for a product the phase makes is priced by its own `prices`",
        ));
    }
    let at = format!("{path}/new_product");
    let name = new.name.trim();
    if name.is_empty() {
        return Err(Problem::field(
            format!("{at}/name"),
            "required",
            "The product's name",
        ));
    }
    let asked = new.charge();
    every_option(&asked, &at)?;
    let refs = resolve_refs_of(
        reader,
        tenant_id,
        &asked,
        &at,
        unmade_product(),
        name.to_owned(),
    )
    .await?;
    let (name, _, fee_structure, price) = own_charge_of(&asked, &refs, scope.currency, &at)?;
    Ok(added_component(
        name.clone(),
        None,
        Some(name),
        fee_structure,
        PriceEntry::New(price),
    ))
}

/// The price `charge` gives the subscription's row `row`: of any model, or a catalog one.
async fn row_entry(
    reader: &impl Reader,
    tenant_id: TenantId,
    row: &SubscriptionComponent,
    charge: &PhaseCharge,
    scope: &ChargeScope<'_>,
    path: &str,
    field: &str,
) -> Result<Option<PriceEntry>, Problem> {
    Ok(match (&charge.model, charge.price_id) {
        (Some(model), _) => Some(PriceEntry::New(
            row_price(reader, tenant_id, row, model, scope, path, field).await?,
        )),
        (None, Some(id)) => {
            catalog_price(
                reader,
                tenant_id,
                id,
                row.product_id,
                scope.currency,
                &format!("{path}/price_id"),
            )
            .await?;
            Some(PriceEntry::Existing(id))
        }
        (None, None) => None,
    })
}

/// `prices` as a plan phase's prices by option and currency for the plan charge `component`, each
/// option named by its alias (`*` every option) and each model read as the plan's charges read
/// theirs.
async fn cells_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    plan: &PlanCharges,
    component: PriceComponentId,
    prices: &[ChargePrice],
    at: &str,
) -> Result<Vec<domain::PhaseCell>, Problem> {
    bounds::count(prices.len(), bounds::MAX_CHARGES, at, "prices")?;
    let full = plan
        .fp
        .price_components
        .iter()
        .find(|c| c.id == component)
        .ok_or_else(|| Problem::field(at, "not_found", "The plan has no such charge"))?;
    let stored = plan_stored(full, at)?;
    let mut cells = Vec::new();
    for (k, price) in prices.iter().enumerate() {
        let path = format!("{at}/{k}");
        if price.credit_unit.is_some() || price.grant.is_some() {
            return Err(Problem::field(
                path,
                "invalid",
                "A phase's price by option and currency is in money: it takes no credit unit or \
                 grant",
            ));
        }
        let raw = price.option.trim();
        let options: Vec<_> = if raw == crate::v2::charges::EVERY_OPTION {
            plan.fp.version.options.iter().collect()
        } else {
            let option = plan
                .fp
                .version
                .options
                .iter()
                .find(|option| {
                    option.alias.eq_ignore_ascii_case(raw) || option.id.to_string() == raw
                })
                .ok_or_else(|| {
                    Problem::field(
                        format!("{path}/option"),
                        "not_found",
                        format!("The plan has no option {raw}"),
                    )
                })?;
            vec![option]
        };
        let currency = price.currency.trim().to_ascii_uppercase();
        let input = override_price(
            reader,
            tenant_id,
            &stored,
            &price.model,
            price.cadence,
            &currency,
            &path,
        )
        .await?;
        for option in options {
            cells.push(domain::PhaseCell {
                option: option.id,
                currency: currency.clone(),
                price: PriceEntry::New(input.clone()),
            });
        }
    }
    Ok(cells)
}

async fn charges_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    charges: &[PhaseCharge],
    scope: &ChargeScope<'_>,
    at: &str,
) -> Result<Vec<domain::PhaseComponent>, Problem> {
    bounds::count(
        charges.len(),
        bounds::MAX_CHARGES,
        &format!("{at}/charges"),
        "charges",
    )?;
    let mut components = Vec::with_capacity(charges.len());
    for (k, charge) in charges.iter().enumerate() {
        let path = format!("{at}/charges/{k}");
        let named = [
            charge.charge.is_some(),
            charge.plan_charge.is_some(),
            charge.added.is_some(),
            charge.new_product.is_some(),
        ];
        if named.iter().filter(|named| **named).count() != 1 {
            return Err(Problem::field(
                path,
                "invalid",
                "Name a charge by `charge` (the subscription's) or `plan_charge` (the plan's), \
                 or add one by `added` or `new_product`",
            ));
        }
        let priced = [
            charge.price.is_some(),
            !charge.prices.is_empty(),
            charge.model.is_some(),
            charge.price_id.is_some(),
            charge.removed,
        ];
        if priced.iter().filter(|priced| **priced).count() > 1 {
            return Err(Problem::field(
                path,
                "invalid",
                "A phase prices a charge by `price`, `prices`, `model` or `price_id`, or removes \
                 it: one of them",
            ));
        }
        if !charge.prices.is_empty() && (charge.plan_charge.is_none() || scope.plan.is_none()) {
            return Err(Problem::field(
                format!("{path}/prices"),
                "invalid",
                "`prices` price a plan's charge, named by `plan_charge`, in each option and \
                 currency the plan sells it in",
            ));
        }
        if let Some(added) = &charge.added {
            components.push(added_in(reader, tenant_id, added, charge, scope, &path).await?);
            continue;
        }
        if let Some(new) = &charge.new_product {
            components.push(new_product_in(reader, tenant_id, new, charge, scope, &path).await?);
            continue;
        }
        let mut component = domain::PhaseComponent {
            price: charge.price,
            removed: charge.removed,
            ..Default::default()
        };
        let price_at = format!("{path}/price_id");
        if let Some(lineage) = charge.charge {
            let Some(details) = scope.subscription else {
                return Err(Problem::field(
                    format!("{path}/charge"),
                    "invalid",
                    "A new subscription's phases name its plan's charges by `plan_charge`",
                ));
            };
            if charge.model.is_some() || charge.price_id.is_some() {
                let row = lineage_row(details, lineage).ok_or_else(|| {
                    Problem::field(
                        format!("{path}/charge"),
                        "not_found",
                        format!("The subscription has no charge {lineage}"),
                    )
                })?;
                component.price_entry =
                    row_entry(reader, tenant_id, row, charge, scope, &path, "charge").await?;
            }
            component.lineage = Some(lineage);
        } else if let Some(raw) = &charge.plan_charge {
            let field = format!("{path}/plan_charge");
            let id = match scope.plan {
                Some(plan) => {
                    let found = plan.named(raw, &field)?;
                    if let Some(model) = &charge.model {
                        let stored = plan_stored(found, &field)?;
                        let cadence = found
                            .prices
                            .first()
                            .map(|price| price.cadence)
                            .unwrap_or(scope.period)
                            .into();
                        let price = override_price(
                            reader,
                            tenant_id,
                            &stored,
                            model,
                            cadence,
                            scope.currency,
                            &path,
                        )
                        .await
                        .map_err(|problem| {
                            let problem =
                                repath(problem, &format!("{path}/price"), &format!("{path}/model"));
                            repath(problem, &format!("{path}/charge"), &field)
                        })?;
                        component.price_entry = Some(PriceEntry::New(price));
                    } else if let Some(price_id) = charge.price_id {
                        catalog_price(
                            reader,
                            tenant_id,
                            price_id,
                            found.product_id,
                            scope.currency,
                            &price_at,
                        )
                        .await?;
                        component.price_entry = Some(PriceEntry::Existing(price_id));
                    }
                    found.id
                }
                None => {
                    let id = ids::parse_id::<PriceComponentId>(raw.trim()).ok_or_else(|| {
                        Problem::field(
                            &field,
                            "not_found",
                            format!(
                                "plan charge {}: by its id, unless the phase switches plan",
                                raw.trim()
                            ),
                        )
                    })?;
                    let row = scope.subscription.and_then(|details| {
                        details
                            .price_components
                            .iter()
                            .find(|row| row.price_component_id == Some(id))
                    });
                    if charge.model.is_some() {
                        let row = row.ok_or_else(|| {
                            Problem::field(
                                &field,
                                "not_found",
                                format!("The subscription has no charge of plan charge {id}"),
                            )
                        })?;
                        component.price_entry =
                            row_entry(reader, tenant_id, row, charge, scope, &path, "plan_charge")
                                .await
                                .map_err(|problem| {
                                    repath(problem, &format!("{path}/charge"), &field)
                                })?;
                    } else if let Some(price_id) = charge.price_id {
                        catalog_price(
                            reader,
                            tenant_id,
                            price_id,
                            row.and_then(|row| row.product_id),
                            scope.currency,
                            &price_at,
                        )
                        .await?;
                        component.price_entry = Some(PriceEntry::Existing(price_id));
                    }
                    id
                }
            };
            component.plan_component = Some(id);
            if let Some(plan) = scope.plan.filter(|_| !charge.prices.is_empty()) {
                component.cells = cells_in(
                    reader,
                    tenant_id,
                    plan,
                    id,
                    &charge.prices,
                    &format!("{path}/prices"),
                )
                .await?;
            }
        }
        components.push(component);
    }
    Ok(components)
}

async fn add_on_id(
    reader: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
    path: &str,
) -> Result<AddOnId, Problem> {
    let raw = raw.trim();
    match ids::parse_id::<AddOnId>(raw) {
        Some(id) => Ok(id),
        None => reader
            .store()
            .find_add_on_id_by_code(tenant_id, raw)
            .await
            .map_err(|_| Problem::field(path, "not_found", format!("add-on {raw} not found"))),
    }
}

/// The price `model` asks of `add_on`, billed as it bills its product, in the subscription's
/// currency; refused at `path`.
async fn add_on_price(
    reader: &impl Reader,
    tenant_id: TenantId,
    add_on: &AddOn,
    model: &PriceModel,
    scope: &ChargeScope<'_>,
    path: &str,
) -> Result<PriceInput, Problem> {
    let stored = crate::v2::add_ons::stored(add_on);
    let in_currency = |price: &&StoredPrice| price.currency.eq_ignore_ascii_case(scope.currency);
    let cadence = stored
        .prices
        .iter()
        .filter(in_currency)
        .find(|price| price.cadence == scope.period)
        .or_else(|| stored.prices.iter().find(in_currency))
        .map(|price| price.cadence)
        .unwrap_or(scope.period)
        .into();
    override_price(
        reader,
        tenant_id,
        &stored,
        model,
        cadence,
        scope.currency,
        path,
    )
    .await
    .map_err(|problem| {
        let problem = repath(problem, &format!("{path}/price"), &format!("{path}/model"));
        repath(
            problem,
            &format!("{path}/charge"),
            &format!("{path}/add_on"),
        )
    })
}

async fn add_ons_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    add_ons: &[PhaseAddOn],
    scope: &ChargeScope<'_>,
    at: &str,
) -> Result<Vec<domain::PhaseAddOn>, Problem> {
    bounds::count(
        add_ons.len(),
        bounds::MAX_ADD_ONS,
        &format!("{at}/add_ons"),
        "add-ons",
    )?;
    let mut out = Vec::with_capacity(add_ons.len());
    for (k, add_on) in add_ons.iter().enumerate() {
        let path = format!("{at}/add_ons/{k}");
        if add_on.quantity == 0 || add_on.quantity > i32::MAX as u32 {
            return Err(Problem::field(
                format!("{path}/quantity"),
                "invalid",
                format!("An add-on is held 1 to {} times", i32::MAX),
            ));
        }
        let given = [
            add_on.price.is_some(),
            add_on.model.is_some(),
            add_on.price_id.is_some(),
            add_on.free,
            add_on.removed,
        ];
        if given.iter().filter(|given| **given).count() > 1 {
            return Err(Problem::field(
                path,
                "invalid",
                "A phase prices an add-on by `price`, `model` or `price_id`, or gives it `free`, \
                 or removes it: one of them",
            ));
        }
        let named_at = format!("{path}/add_on");
        let add_on_id = add_on_id(reader, tenant_id, &add_on.add_on, &named_at).await?;
        let price_entry = if add_on.model.is_some() || add_on.price_id.is_some() {
            let definition = reader
                .store()
                .get_add_on_by_id(tenant_id, add_on_id)
                .await
                .map_err(Problem::from)
                .map_err(not_found_at(named_at, "add-on", &add_on.add_on))?;
            match (&add_on.model, add_on.price_id) {
                (Some(model), _) => Some(PriceEntry::New(
                    add_on_price(reader, tenant_id, &definition, model, scope, &path).await?,
                )),
                (None, Some(id)) => {
                    catalog_price(
                        reader,
                        tenant_id,
                        id,
                        Some(definition.product_id),
                        scope.currency,
                        &format!("{path}/price_id"),
                    )
                    .await?;
                    Some(PriceEntry::Existing(id))
                }
                (None, None) => None,
            }
        } else {
            None
        };
        out.push(domain::PhaseAddOn {
            add_on_id,
            quantity: add_on.quantity,
            price: add_on.price,
            price_entry,
            fee: None,
            list_rate: None,
            free: add_on.free,
            removed: add_on.removed,
            name: None,
        });
    }
    Ok(out)
}

async fn promotions_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    promotions: &[PhasePromotionInput],
    currency: &str,
    at: &str,
) -> Result<Vec<domain::PhasePromotion>, Problem> {
    bounds::count(
        promotions.len(),
        crate::v2::offers::MAX_GRANTS,
        &format!("{at}/promotions"),
        "promotions",
    )?;
    let mut out = Vec::with_capacity(promotions.len());
    for (k, promotion) in promotions.iter().enumerate() {
        let path = format!("{at}/promotions/{k}");
        let definition = match promotion {
            PhasePromotionInput::Discount(p) => {
                let add_ons: Vec<String> = p.add_ons.iter().map(|a| a.key().to_owned()).collect();
                GrantDefinition::Discount(
                    discount_in(reader, tenant_id, &p.discount, &add_ons, &path).await?,
                )
            }
            PhasePromotionInput::Credit(p) => GrantDefinition::Credit(credit_in(
                p.amount,
                &p.currency,
                &p.amounts,
                p.scope,
                &path,
            )?),
            PhasePromotionInput::Entitlement(p) => GrantDefinition::Entitlement(
                entitlement_in(
                    reader,
                    tenant_id,
                    p.feature.key(),
                    &p.value,
                    p.effect,
                    &path,
                )
                .await?,
            ),
        };
        promotion_in_currency(&definition, currency, &path)?;
        if let Some(months) = promotion.months()
            && !(1..=MAX_PROMOTION_MONTHS).contains(&months)
        {
            return Err(Problem::field(
                format!("{path}/months"),
                "invalid",
                format!("1 to {MAX_PROMOTION_MONTHS} months"),
            ));
        }
        out.push(domain::PhasePromotion {
            definition,
            months: promotion.months(),
        });
    }
    Ok(out)
}

/// Refuses an amount the subscription's invoices in `currency` never take: a fixed discount in
/// another currency with no amount in it would take off nothing, a credit in another be never drawn.
fn promotion_in_currency(
    definition: &GrantDefinition,
    currency: &str,
    path: &str,
) -> Result<(), Problem> {
    use meteroid_domain::coupons::CouponDiscount;
    let same = |other: &str| other.eq_ignore_ascii_case(currency);
    match definition {
        GrantDefinition::Discount(discount) => match &discount.discount {
            CouponDiscount::Fixed { currency: own, .. }
                if !same(own) && !discount.fixed_amounts.keys().any(|c| same(c)) =>
            {
                Err(Problem::field(
                    format!("{path}/discount"),
                    "invalid",
                    format!(
                        "A fixed discount has an amount in the subscription's currency, {currency}"
                    ),
                ))
            }
            _ => Ok(()),
        },
        GrantDefinition::Credit(credit)
            if !same(&credit.currency) && !credit.amounts.keys().any(|c| same(c)) =>
        {
            Err(Problem::field(
                format!("{path}/currency"),
                "invalid",
                format!("A credit has an amount in the subscription's currency, {currency}"),
            ))
        }
        _ => Ok(()),
    }
}

fn seats_in(
    quantities: &[ManagedQuantity],
    floors: &[PhaseSeatFloor],
    at: &str,
) -> Result<Vec<PhaseSeats>, Problem> {
    let mut min_seats = Vec::with_capacity(floors.len());
    for (k, floor) in floors.iter().enumerate() {
        let raw = floor.managed_quantity.trim();
        let quantity = match ids::parse_id::<ManagedQuantityId>(raw) {
            Some(id) => quantities.iter().find(|q| q.id == id),
            None => quantities.iter().find(|q| q.code == raw),
        }
        .ok_or_else(|| {
            Problem::field(
                format!("{at}/min_seats/{k}/managed_quantity"),
                "not_found",
                format!("managed quantity {raw}"),
            )
        })?;
        min_seats.push(PhaseSeats {
            quantity_id: quantity.id,
            code: quantity.code.clone(),
            slots: floor.seats,
        });
    }
    Ok(min_seats)
}

async fn minimum_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    minimum: &PhaseMinimum,
    at: &str,
) -> Result<domain::PhaseMinimum, Problem> {
    Ok(match minimum {
        PhaseMinimum::Kept => domain::PhaseMinimum::Kept,
        PhaseMinimum::Ended => domain::PhaseMinimum::Ended,
        PhaseMinimum::Amount { amount, products } => {
            let mut ids_of: Vec<ProductId> = Vec::with_capacity(products.len());
            for (k, raw) in products.iter().enumerate() {
                let raw = raw.trim();
                ids_of.push(
                    ids::product_id_in(reader.store(), tenant_id, raw)
                        .await
                        .map_err(|_| {
                            Problem::field(
                                format!("{at}/minimum/products/{k}"),
                                "not_found",
                                format!("product {raw}"),
                            )
                        })?,
                );
            }
            domain::PhaseMinimum::Amount {
                amount_subunit: *amount,
                products: ids_of,
            }
        }
    })
}

/// The plan a phase switches to at `at`: a published version, its charges as one in
/// `currency` buys them.
pub async fn plan_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    plan: &PhasePlan,
    currency: &str,
    at: &str,
) -> Result<(domain::PhasePlan, PlanCharges), Problem> {
    let raw = plan.plan.trim();
    let plan_id = match ids::parse_id::<PlanId>(raw) {
        Some(id) => id,
        None => reader
            .store()
            .find_plan_id_by_code(tenant_id, raw)
            .await
            .map_err(|_| {
                Problem::field(format!("{at}/plan"), "not_found", format!("plan {raw}"))
            })?,
    };
    let filter = match plan.version {
        Some(number) => PlanVersionFilter::Version(number),
        None => PlanVersionFilter::Active,
    };
    let full = reader
        .store()
        .get_full_plan(plan_id, tenant_id, filter)
        .await
        .map_err(|_| {
            Problem::field(
                format!("{at}/version"),
                "not_found",
                "The plan has no such published version",
            )
        })?;
    if full.version.is_draft_version {
        return Err(Problem::field(
            format!("{at}/version"),
            "invalid",
            "A phase switches to a published version",
        ));
    }
    let option = plan
        .option
        .as_deref()
        .map(str::trim)
        .filter(|alias| !alias.is_empty());
    if let Some(alias) = option
        && !full
            .version
            .options
            .iter()
            .any(|known| known.alias.eq_ignore_ascii_case(alias))
    {
        return Err(Problem::field(
            format!("{at}/option"),
            "not_found",
            format!("The plan has no option '{alias}'"),
        ));
    }
    let switch = domain::PhasePlan {
        plan_version_id: full.version.id,
        option: option.map(str::to_owned),
        component_params: vec![],
        name: None,
    };
    Ok((switch, PlanCharges::of(full, option, currency)))
}

// ── Reading ─────────────────────────────────────────────────────────

/// A phase's charges, add-ons and promotions as a response reads them.
pub struct TermsRead {
    pub charges: Vec<PhaseCharge>,
    pub add_ons: Vec<PhaseAddOn>,
    pub promotions: Vec<PhasePromotion>,
}

/// A phase's own price as a stored charge's price reads; a catalog one reads by its id.
fn own_price(entry: Option<&PriceEntry>) -> Option<StoredPrice> {
    let PriceEntry::New(input) = entry? else {
        return None;
    };
    Some(StoredPrice {
        cadence: input.cadence,
        currency: input.currency.clone(),
        pricing: input.pricing.clone(),
        credit_unit: input.credit_unit.clone(),
        options: OptionSet::Every,
    })
}

/// The stored charge a phase's charge reads as: the one it adds (with its own price, if any),
/// or the subscription's row of its lineage at its own price.
fn stored_of(
    component: &domain::PhaseComponent,
    subscription: Option<&SubscriptionDetails>,
) -> Option<StoredCharge> {
    let price = own_price(component.price_entry.as_ref());
    let name = component.name.clone().unwrap_or_default();
    match &component.product {
        Some(product) => Some(StoredCharge {
            name,
            product_id: product.product_id.unwrap_or_else(unmade_product),
            structure: Some(product.fee_structure.clone()),
            prices: price.into_iter().collect(),
        }),
        None => {
            let price = price?;
            let row = lineage_row(subscription?, component.lineage?)?;
            Some(StoredCharge {
                name,
                product_id: row.product_id?,
                structure: Some(FeeStructure::of_fee(&row.fee)),
                prices: vec![price],
            })
        }
    }
}

/// The first price model of `stored`, read.
fn model_of(stored: Option<StoredCharge>, names: &CatalogNames) -> Option<PriceModel> {
    let charge = render(&stored?, &[], names, "/charges").ok()?;
    charge.prices.into_iter().next().map(|price| price.model)
}

/// Each plan phase charge's prices by option and currency as stored charges to read, by phase and
/// charge as `phases` hold them: its plan component's product and structure, the price of each
/// cell (its own, or the catalog price it names), by option id.
async fn cells_stored(
    reader: &impl Reader,
    tenant_id: TenantId,
    phases: &[&domain::PhaseTerms],
) -> Result<Vec<Vec<Vec<(String, StoredCharge)>>>, Problem> {
    let mut out = Vec::with_capacity(phases.len());
    for terms in phases {
        let mut charges = Vec::with_capacity(terms.components.len());
        for component in &terms.components {
            charges.push(component_cells(reader, tenant_id, component).await?);
        }
        out.push(charges);
    }
    Ok(out)
}

/// A plan phase charge's prices by option and currency as stored charges to read; none for a
/// charge priced otherwise.
async fn component_cells(
    reader: &impl Reader,
    tenant_id: TenantId,
    component: &domain::PhaseComponent,
) -> Result<Vec<(String, StoredCharge)>, Problem> {
    use meteroid_store::repositories::price_components::PriceComponentInterface;
    let Some(plan_component) = component
        .plan_component
        .filter(|_| !component.cells.is_empty())
    else {
        return Ok(Vec::new());
    };
    let charge = reader
        .store()
        .get_price_component_by_id(tenant_id, plan_component)
        .await?;
    let Some(product_id) = charge.product_id else {
        return Ok(Vec::new());
    };
    let existing: Vec<PriceId> = component
        .cells
        .iter()
        .filter_map(|cell| cell.price.existing_price_id())
        .collect();
    let catalog = if existing.is_empty() {
        Vec::new()
    } else {
        reader
            .store()
            .list_prices_by_ids(&existing, tenant_id)
            .await?
    };
    let mut cells = Vec::new();
    for cell in &component.cells {
        let price = match &cell.price {
            PriceEntry::New(_) => own_price(Some(&cell.price)),
            PriceEntry::Existing(id) => catalog.iter().find(|p| p.id == *id).map(|p| StoredPrice {
                cadence: p.cadence,
                currency: p.currency.clone(),
                pricing: p.pricing.clone(),
                credit_unit: None,
                options: OptionSet::Every,
            }),
        };
        let Some(price) = price else { continue };
        cells.push((
            cell.option.to_string(),
            StoredCharge {
                name: charge.name.clone(),
                product_id,
                structure: charge.fee_structure.clone(),
                prices: vec![price],
            },
        ));
    }
    Ok(cells)
}

/// Each of `phases`' terms as a response reads them; `subscription` is the subscription whose
/// rows give its charges' structures.
pub async fn terms_out(
    reader: &impl Reader,
    tenant_id: TenantId,
    phases: &[&domain::PhaseTerms],
    subscription: Option<&SubscriptionDetails>,
) -> Result<Vec<TermsRead>, Problem> {
    let mut add_on_ids: Vec<AddOnId> = phases
        .iter()
        .flat_map(|terms| terms.add_ons.iter().map(|add_on| add_on.add_on_id))
        .collect();
    add_on_ids.sort_by_key(|id| id.as_uuid());
    add_on_ids.dedup();
    let add_ons: HashMap<AddOnId, AddOn> = if add_on_ids.is_empty() {
        HashMap::new()
    } else {
        reader
            .store()
            .list_add_ons_by_ids(tenant_id, add_on_ids)
            .await?
            .into_iter()
            .map(|add_on| (add_on.id, add_on))
            .collect()
    };
    let stored: Vec<Vec<Option<StoredCharge>>> = phases
        .iter()
        .map(|terms| {
            terms
                .components
                .iter()
                .map(|component| stored_of(component, subscription))
                .collect()
        })
        .collect();
    let add_ons_stored: Vec<Vec<Option<StoredCharge>>> = phases
        .iter()
        .map(|terms| {
            terms
                .add_ons
                .iter()
                .map(|add_on| {
                    let price = own_price(add_on.price_entry.as_ref())?;
                    let definition = add_ons.get(&add_on.add_on_id)?;
                    Some(StoredCharge {
                        prices: vec![price],
                        ..crate::v2::add_ons::stored(definition)
                    })
                })
                .collect()
        })
        .collect();
    let cells_stored = cells_stored(reader, tenant_id, phases).await?;
    let named: Vec<&StoredCharge> = stored
        .iter()
        .chain(&add_ons_stored)
        .flatten()
        .flatten()
        .chain(
            cells_stored
                .iter()
                .flatten()
                .flatten()
                .map(|(_, stored)| stored),
        )
        .collect();
    let names = CatalogNames::load(reader, tenant_id, named).await?;
    let definitions: Vec<&GrantDefinition> = phases
        .iter()
        .flat_map(|terms| &terms.promotions)
        .map(|promotion| &promotion.definition)
        .collect();
    let grant_names = GrantNames::load_definitions(reader, tenant_id, definitions).await?;

    Ok(phases
        .iter()
        .zip(stored)
        .zip(add_ons_stored)
        .zip(&cells_stored)
        .map(
            |(((terms, stored), add_ons_stored), phase_cells)| TermsRead {
                charges: terms
                    .components
                    .iter()
                    .zip(stored)
                    .zip(phase_cells)
                    .map(|((component, stored), cells)| {
                        let price_id = component
                            .price_entry
                            .as_ref()
                            .and_then(PriceEntry::existing_price_id);
                        let (added, new_product, model) = match &component.product {
                            Some(product) => {
                                let rendered = stored.and_then(|stored| {
                                    render(&stored, &[], &names, "/charges").ok()
                                });
                                match product.product_id {
                                    Some(_) => (rendered, None, None),
                                    None => {
                                        let name = product
                                            .new_product_name
                                            .clone()
                                            .or_else(|| component.name.clone())
                                            .unwrap_or_default();
                                        (
                                            None,
                                            rendered
                                                .map(|charge| PhaseNewProduct::of(name, charge)),
                                            None,
                                        )
                                    }
                                }
                            }
                            None => (None, None, model_of(stored, &names)),
                        };
                        PhaseCharge {
                            charge: component.lineage,
                            plan_charge: component.plan_component.map(|id| id.to_string()),
                            added,
                            new_product,
                            name: component.name.clone(),
                            price: component.price,
                            model,
                            price_id,
                            removed: component.removed,
                            // By option id: a plan's reading names them by alias.
                            prices: cells
                                .iter()
                                .filter_map(|(option, stored)| {
                                    let mut price = render(stored, &[], &names, "/prices")
                                        .ok()?
                                        .prices
                                        .into_iter()
                                        .next()?;
                                    price.option = option.clone();
                                    Some(price)
                                })
                                .collect(),
                        }
                    })
                    .collect(),
                add_ons: terms
                    .add_ons
                    .iter()
                    .zip(add_ons_stored)
                    .map(|(add_on, stored)| PhaseAddOn {
                        add_on: add_ons
                            .get(&add_on.add_on_id)
                            .map(|definition| definition.code.clone())
                            .unwrap_or_else(|| add_on.add_on_id.to_string()),
                        quantity: add_on.quantity,
                        price: add_on.price,
                        model: model_of(stored, &names),
                        price_id: add_on
                            .price_entry
                            .as_ref()
                            .and_then(PriceEntry::existing_price_id),
                        free: add_on.free,
                        removed: add_on.removed,
                        name: add_on.name.clone(),
                    })
                    .collect(),
                promotions: terms
                    .promotions
                    .iter()
                    .filter_map(|promotion| promotion_out(&grant_names, promotion))
                    .collect(),
            },
        )
        .collect())
}

fn promotion_out(names: &GrantNames, promotion: &domain::PhasePromotion) -> Option<PhasePromotion> {
    let months = promotion.months;
    Some(match &promotion.definition {
        GrantDefinition::Discount(d) => PhasePromotion::Discount(PhaseDiscount {
            discount: discount_value_out(&d.discount, &d.fixed_amounts),
            add_ons: names.add_ons(&d.add_on_ids),
            months,
        }),
        GrantDefinition::Credit(c) => PhasePromotion::Credit(PhaseCredit {
            amount: c.amount.normalize(),
            currency: c.currency.clone(),
            amounts: c
                .amounts
                .iter()
                .map(|(currency, amount)| (currency.clone(), amount.normalize()))
                .collect(),
            scope: c.scope.into(),
            months,
        }),
        GrantDefinition::Entitlement(e) => PhasePromotion::Entitlement(PhaseEntitlement {
            feature: names.feature(e.feature_id),
            value: EntitlementValue::from(&e.value),
            effect: effect_out(e.effect),
            months,
        }),
        // Refused on write: a phase's add-ons are its own.
        GrantDefinition::AddOn(_) => return None,
    })
}

pub fn minimum_out(minimum: &domain::PhaseMinimum) -> PhaseMinimum {
    match minimum {
        domain::PhaseMinimum::Kept => PhaseMinimum::Kept,
        domain::PhaseMinimum::Ended => PhaseMinimum::Ended,
        domain::PhaseMinimum::Amount {
            amount_subunit,
            products,
        } => PhaseMinimum::Amount {
            amount: *amount_subunit,
            products: products.iter().map(ToString::to_string).collect(),
        },
    }
}

pub fn seats_out(seats: &[PhaseSeats]) -> Vec<PhaseSeatFloor> {
    seats
        .iter()
        .map(|floor| PhaseSeatFloor {
            managed_quantity: if floor.code.is_empty() {
                floor.quantity_id.to_string()
            } else {
                floor.code.clone()
            },
            seats: floor.slots,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::promotion_in_currency;
    use meteroid_domain::coupons::{CouponCreditScope, CouponDiscount};
    use meteroid_domain::offers::{GrantCredit, GrantDefinition, GrantDiscount};
    use rust_decimal::Decimal;

    fn fixed(currency: &str, amounts: &[&str]) -> GrantDefinition {
        GrantDefinition::Discount(GrantDiscount {
            discount: CouponDiscount::Fixed {
                currency: currency.to_string(),
                amount: Decimal::TEN,
            },
            fixed_amounts: amounts
                .iter()
                .map(|c| (c.to_string(), Decimal::TEN))
                .collect(),
            add_on_ids: vec![],
        })
    }

    fn credit(currency: &str) -> GrantDefinition {
        GrantDefinition::Credit(GrantCredit {
            currency: currency.to_string(),
            amount: Decimal::TEN,
            scope: CouponCreditScope::Customer,
            amounts: Default::default(),
        })
    }

    /// A EUR subscription takes a EUR amount off, or one given in EUR besides; a USD credit never.
    #[test]
    fn a_promotion_has_an_amount_in_the_subscription_s_currency() {
        assert!(promotion_in_currency(&fixed("EUR", &[]), "EUR", "/p").is_ok());
        assert!(promotion_in_currency(&fixed("USD", &["EUR"]), "EUR", "/p").is_ok());
        assert!(promotion_in_currency(&fixed("USD", &[]), "EUR", "/p").is_err());
        assert!(promotion_in_currency(&credit("EUR"), "EUR", "/p").is_ok());
        assert!(promotion_in_currency(&credit("USD"), "EUR", "/p").is_err());
    }
}
