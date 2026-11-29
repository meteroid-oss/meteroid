//! What a charge names, resolved before it is written ([`resolve_refs`]) and named back by code
//! when it is read ([`CatalogNames`]).
use crate::v2::Reader;
use crate::v2::charges::{Charge, ChargeRefs, Names, PriceModel, Quantity, StoredCharge};
use crate::v2::ids;
use crate::v2::problem::Problem;
use common_domain::ids::{
    BaseId, BillableMetricId, CreditUnitId, ManagedQuantityId, ProductId, RateCardId, TenantId,
};
use meteroid_store::domain::price_components::UsagePricingModel;
use meteroid_store::domain::prices::{FeeStructure, Pricing};
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use meteroid_store::repositories::products::ProductInterface;
use meteroid_store::repositories::{
    CreditUnitsInterface, ManagedQuantitiesInterface, RateCardsInterface,
};
use std::collections::HashMap;

/// A reference not found, read as the field naming it.
fn not_found(field: String, what: &'static str, raw: &str) -> impl FnOnce(Problem) -> Problem {
    let raw = raw.to_owned();
    move |problem: Problem| {
        if problem.status == 404 {
            Problem::field(field, "not_found", format!("{what} {raw} not found"))
        } else {
            problem
        }
    }
}

/// A credit unit by id or code.
async fn credit_unit_id(
    state: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<CreditUnitId, Problem> {
    let raw = raw.trim();
    let unit = match ids::parse_id::<CreditUnitId>(raw) {
        Some(id) => state.store().get_credit_unit(tenant_id, id).await?,
        None => {
            state
                .store()
                .find_credit_unit_by_code(tenant_id, raw)
                .await?
        }
    };
    Ok(unit.id)
}

/// Resolves the product, metric, managed quantity, rate cards, credit units and the products a
/// grant pays that `charge` names; `path` is its JSON pointer. An archived managed quantity or rate card is refused: a charge written now is a
/// new use of it.
pub async fn resolve_refs(
    state: &impl Reader,
    tenant_id: TenantId,
    charge: &Charge,
    path: &str,
) -> Result<ChargeRefs, Problem> {
    let product_id = ids::product_id_in(state.store(), tenant_id, &charge.product)
        .await
        .map_err(not_found(
            format!("{path}/product"),
            "product",
            &charge.product,
        ))?;
    let product = state
        .store()
        .find_product_by_id(product_id, tenant_id)
        .await?;
    resolve_refs_of(state, tenant_id, charge, path, product_id, product.name).await
}

/// What `charge` names besides its product, given as `product_id` and `product_name`.
pub async fn resolve_refs_of(
    state: &impl Reader,
    tenant_id: TenantId,
    charge: &Charge,
    path: &str,
    product_id: ProductId,
    product_name: String,
) -> Result<ChargeRefs, Problem> {
    let mut refs = ChargeRefs {
        product_id,
        product_name,
        metric_id: None,
        quantity: None,
        rate_cards: HashMap::new(),
        credit_units: HashMap::new(),
        products: HashMap::new(),
    };
    match &charge.quantity {
        Some(Quantity::Metered(metered)) => {
            let metric = ids::metric(state.store(), tenant_id, &metered.metric)
                .await
                .map_err(not_found(
                    format!("{path}/quantity/metric"),
                    "metric",
                    &metered.metric,
                ))?;
            refs.metric_id = Some(metric.id);
        }
        Some(Quantity::Managed(managed)) => {
            let quantity = ids::quantity(state, tenant_id, &managed.quantity)
                .await
                .map_err(not_found(
                    format!("{path}/quantity/quantity"),
                    "managed quantity",
                    &managed.quantity,
                ))?;
            if quantity.archived_at.is_some() {
                return Err(Problem::field(
                    format!("{path}/quantity/quantity"),
                    "archived",
                    format!("managed quantity {} is archived", quantity.code),
                ));
            }
            refs.quantity = Some((quantity.id, quantity.name));
        }
        _ => {}
    }
    for (index, price) in charge.prices.iter().enumerate() {
        if let PriceModel::RateCard(model) = &price.model
            && !refs.rate_cards.contains_key(&model.rate_card)
        {
            let id = ids::rate_card_id(state.store(), tenant_id, &model.rate_card)
                .await
                .map_err(not_found(
                    format!("{path}/prices/{index}/model/rate_card"),
                    "rate card",
                    &model.rate_card,
                ))?;
            let card = state.store().find_rate_card(tenant_id, id).await?;
            if card.archived_at.is_some() {
                return Err(Problem::field(
                    format!("{path}/prices/{index}/model/rate_card"),
                    "archived",
                    format!("rate card {} is archived", card.code),
                ));
            }
            refs.rate_cards.insert(model.rate_card.clone(), id);
        }
    }
    for (index, price) in charge.prices.iter().enumerate() {
        let at = format!("{path}/prices/{index}");
        let mut units: Vec<(String, String)> = Vec::new();
        if let Some(unit) = &price.credit_unit {
            units.push((unit.unit.clone(), format!("{at}/credit_unit/unit")));
        }
        if let Some(grant) = &price.grant {
            if let Some(unit) = &grant.credit_unit {
                units.push((unit.clone(), format!("{at}/grant/credit_unit")));
            }
            for (k, raw) in grant.products.iter().enumerate() {
                if refs.products.contains_key(raw) {
                    continue;
                }
                let id = ids::product_id_in(state.store(), tenant_id, raw)
                    .await
                    .map_err(not_found(
                        format!("{at}/grant/products/{k}"),
                        "product",
                        raw,
                    ))?;
                refs.products.insert(raw.clone(), id);
            }
        }
        for (raw, field) in units {
            if refs.credit_units.contains_key(&raw) {
                continue;
            }
            let id = credit_unit_id(state, tenant_id, &raw)
                .await
                .map_err(not_found(field, "credit unit", &raw))?;
            refs.credit_units.insert(raw, id);
        }
    }
    Ok(refs)
}

/// The codes of what stored charges name, loaded once for all of them.
#[derive(Debug, Default)]
pub struct CatalogNames {
    products: HashMap<ProductId, String>,
    metrics: HashMap<BillableMetricId, String>,
    quantities: HashMap<ManagedQuantityId, String>,
    rate_cards: HashMap<RateCardId, String>,
    credit_units: HashMap<CreditUnitId, String>,
}

impl CatalogNames {
    pub async fn load<'a>(
        state: &impl Reader,
        tenant_id: TenantId,
        charges: impl IntoIterator<Item = &'a StoredCharge>,
    ) -> Result<Self, Problem> {
        let mut product_ids = Vec::new();
        let mut metric_ids = Vec::new();
        let mut needs_quantities = false;
        let mut needs_rate_cards = false;
        let mut needs_credit_units = false;
        for charge in charges {
            product_ids.push(charge.product_id);
            for price in &charge.prices {
                needs_credit_units |= price.credit_unit.is_some();
                if let Pricing::Credit {
                    credit_unit_id,
                    pays_for,
                    ..
                } = &price.pricing
                {
                    needs_credit_units |= credit_unit_id.is_some();
                    product_ids.extend(pays_for.iter().copied());
                }
            }
            match &charge.structure {
                Some(FeeStructure::Usage { metric_id, .. })
                | Some(FeeStructure::Capacity { metric_id }) => metric_ids.push(*metric_id),
                Some(FeeStructure::Slot { .. }) => needs_quantities = true,
                _ => {}
            }
            needs_rate_cards |= charge.prices.iter().any(|price| {
                matches!(
                    price.pricing,
                    Pricing::Usage(UsagePricingModel::RateCard { .. })
                )
            });
        }
        product_ids.sort_by_key(|id| id.as_uuid());
        product_ids.dedup();
        metric_ids.sort_by_key(|id| id.as_uuid());
        metric_ids.dedup();

        let mut names = CatalogNames::default();
        if !product_ids.is_empty() {
            names.products = state
                .store()
                .find_products_by_ids(&product_ids, tenant_id)
                .await?
                .into_iter()
                .map(|product| (product.id, product.code))
                .collect();
        }
        if !metric_ids.is_empty() {
            names.metrics = state
                .store()
                .find_billable_metrics_by_ids(&metric_ids, tenant_id)
                .await?
                .into_iter()
                .map(|metric| (metric.id, metric.catalog_code))
                .collect();
        }
        if needs_quantities {
            names.quantities = state
                .store()
                .list_managed_quantities(tenant_id)
                .await?
                .into_iter()
                .map(|quantity| (quantity.id, quantity.code))
                .collect();
        }
        if needs_rate_cards {
            // Archived cards too: the prices they rate are read back by their code.
            names.rate_cards = state
                .store()
                .list_rate_cards_after(tenant_id, None, None, true, None, false, usize::MAX)
                .await?
                .into_iter()
                .map(|card| (card.id, card.code))
                .collect();
        }
        if needs_credit_units {
            // Archived units too: the prices in them are read back by their code.
            names.credit_units = state
                .store()
                .list_credit_units(tenant_id, true)
                .await?
                .into_iter()
                .map(|unit| (unit.id, unit.code.into_inner()))
                .collect();
        }
        Ok(names)
    }
}

impl Names for CatalogNames {
    fn product(&self, id: ProductId) -> String {
        self.products
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    fn metric(&self, id: BillableMetricId) -> String {
        self.metrics
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    fn quantity(&self, id: ManagedQuantityId) -> String {
        self.quantities
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    fn rate_card(&self, id: RateCardId) -> String {
        self.rate_cards
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }

    fn credit_unit(&self, id: CreditUnitId) -> String {
        self.credit_units
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }
}
