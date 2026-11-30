use crate::repositories::plan_options::{insert_options_and_links, version_options};
use crate::repositories::price_components::charge_structure_tx;
use crate::store::{PgConn, Store};
use common_domain::ids::{
    BaseId, PlanVersionId, PriceComponentId, PriceId, ProductFamilyId, ProductId, TenantId,
};
use diesel_models::plan_component_prices::{PlanComponentPriceRow, PlanComponentPriceRowNew};
use diesel_models::plan_version_options::PlanVersionOptionRow;
use diesel_models::plan_versions::PlanVersionRow;
use diesel_models::plans::PlanRow;
use diesel_models::price_components::PriceComponentRow;
use diesel_models::prices::PriceRowNew;
use diesel_models::products::ProductRowNew;
use error_stack::Report;
use meteroid_domain::Price;
use meteroid_domain::StoreResult;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::enums::FeeTypeEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::{PlanOption, cadence_option_name, in_cadence_option};
use meteroid_domain::price_components::{FeeType, structure_json};
use meteroid_domain::prices::{FeeStructure, extract_fee_structure, extract_pricing};
use scoped_futures::ScopedFutureExt;
use std::collections::HashSet;

const BATCH_SIZE: i64 = 100;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LegacyPlanUpgradeReport {
    pub upgraded: usize,
    /// Left on v1: a fixed fee priced on several cadences would need an option per cadence,
    /// moving the subscriptions that bought the one option they have.
    pub several_cadences: usize,
    pub failed: usize,
}

enum Outcome {
    Upgraded,
    SeveralCadences,
    AlreadyUpgraded,
}

/// A v1 component of a version: its `legacy_fee`, no linked price.
pub(crate) type LegacyComponent = (PriceComponentRow, FeeType);

/// A product a charge of the plan is sold as, latest version first.
pub(crate) struct SoldAs {
    name: String,
    product_id: ProductId,
    structure: FeeStructure,
}

impl SoldAs {
    /// The same charge: its name, and what it bills (kind, metric, counted quantity).
    fn sells(&self, name: &str, structure: &FeeStructure) -> bool {
        self.name == name
            && match (&self.structure, structure) {
                (
                    FeeStructure::Usage { metric_id: a, .. },
                    FeeStructure::Usage { metric_id: b, .. },
                )
                | (
                    FeeStructure::Capacity { metric_id: a },
                    FeeStructure::Capacity { metric_id: b },
                ) => a == b,
                (
                    FeeStructure::Slot { quantity_id: a, .. },
                    FeeStructure::Slot { quantity_id: b, .. },
                ) => a == b,
                (a, b) => a.fee_type() == b.fee_type(),
            }
    }
}

impl Store {
    /// Gives every v1 plan version real prices, as editing it does for its draft. Subscriptions
    /// are left alone: their rows keep billing the fee stored when they were made.
    pub async fn upgrade_legacy_plan_versions(&self) -> StoreResult<LegacyPlanUpgradeReport> {
        let mut report = LegacyPlanUpgradeReport::default();
        let mut after = None;
        loop {
            let batch = {
                let mut conn = self.get_conn().await?;
                PlanVersionRow::list_legacy_pricing(&mut conn, after, BATCH_SIZE)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?
            };
            let Some(&(last, _)) = batch.last() else {
                break;
            };
            after = Some(last);

            for (version_id, tenant_id) in batch {
                let outcome = self
                    .transaction(|conn| {
                        async move { upgrade_version(conn, tenant_id, version_id).await }
                            .scope_boxed()
                    })
                    .await;
                match outcome {
                    Ok(Outcome::Upgraded) => report.upgraded += 1,
                    Ok(Outcome::SeveralCadences) => {
                        log::info!(
                            "Plan version {version_id} of tenant {tenant_id} left on v1: a fee priced on several terms"
                        );
                        report.several_cadences += 1;
                    }
                    Ok(Outcome::AlreadyUpgraded) => {}
                    Err(e) => {
                        log::warn!(
                            "Plan version {version_id} of tenant {tenant_id} not upgraded from v1: {e:?}"
                        );
                        report.failed += 1;
                    }
                }
            }
        }
        Ok(report)
    }
}

async fn upgrade_version(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version_id: PlanVersionId,
) -> StoreResult<Outcome> {
    let version = PlanVersionRow::select_for_update_by_id_and_tenant(conn, version_id, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    if version.uses_product_pricing {
        return Ok(Outcome::AlreadyUpgraded);
    }
    let legacy = legacy_components(conn, tenant_id, version_id).await?;
    if legacy.iter().any(|(_, fee)| several_cadences(fee)) {
        return Ok(Outcome::SeveralCadences);
    }
    let plan = PlanRow::get_with_version(conn, version_id, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .plan;
    let products = sold_as(
        diesel_models::query::price_components::products_by_charge_name(conn, tenant_id, plan.id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?,
    );
    upgrade_legacy_components(
        conn,
        tenant_id,
        version_id,
        &version.currency,
        plan.product_family_id,
        legacy,
        &products,
    )
    .await?;
    PlanVersionRow::mark_product_pricing(conn, version_id, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    Ok(Outcome::Upgraded)
}

/// The charges of `rows` as products they are sold as; a structure no longer read is left out.
fn sold_as(rows: Vec<(String, ProductId, serde_json::Value)>) -> Vec<SoldAs> {
    rows.into_iter()
        .filter_map(|(name, product_id, structure)| {
            serde_json::from_value::<FeeStructure>(structure)
                .ok()
                .map(|structure| SoldAs {
                    name,
                    product_id,
                    structure,
                })
        })
        .collect()
}

/// Only rates and seats are priced per cadence; a usage or one-time price has none.
fn several_cadences(fee: &FeeType) -> bool {
    let (kind, _) = extract_fee_structure(fee);
    if !matches!(kind, FeeTypeEnum::Rate | FeeTypeEnum::Slot) {
        return false;
    }
    let pricing = extract_pricing(fee);
    pricing.iter().any(|(cadence, _)| *cadence != pricing[0].0)
}

pub(crate) async fn legacy_components(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version_id: PlanVersionId,
) -> StoreResult<Vec<LegacyComponent>> {
    let components = PriceComponentRow::list_by_plan_version_id(conn, tenant_id, version_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let ids: Vec<_> = components.iter().map(|c| c.id).collect();
    let linked: HashSet<_> = PlanComponentPriceRow::list_by_component_ids(conn, &ids)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .map(|link| link.plan_component_id)
        .collect();

    components
        .into_iter()
        .filter(|c| !linked.contains(&c.id))
        .filter_map(|c| {
            let fee = c.legacy_fee.clone()?;
            Some(
                serde_json::from_value::<FeeType>(fee)
                    .map(|fee| (c, fee))
                    .map_err(|e| {
                        Report::new(StoreError::SerdeError(
                            "Failed to parse legacy_fee".to_string(),
                            e,
                        ))
                    }),
            )
        })
        .collect()
}

/// Each v1 component gets its fee's structure, a product (its own, else the one the same charge
/// is sold as in `products`, else in the product family's catalog (B14), else a new one) and a
/// price per pricing entry in `currency`. A fee priced on several cadences splits a version of one
/// default option into an option per cadence, as the options migration does (B1); otherwise each
/// price is linked in every option, a cadence's own price in that cadence's option only.
pub(crate) async fn upgrade_legacy_components(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version_id: PlanVersionId,
    currency: &str,
    product_family_id: ProductFamilyId,
    legacy: Vec<LegacyComponent>,
    products: &[SoldAs],
) -> StoreResult<()> {
    if legacy.is_empty() {
        return Ok(());
    }
    let options = version_options(conn, tenant_id, version_id).await?;
    let in_family = sold_as(
        diesel_models::query::price_components::family_products_by_charge_name(
            conn,
            tenant_id,
            product_family_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?,
    );
    let switching = legacy.iter().any(|(_, fee)| several_cadences(fee));
    let mut created: Vec<SoldAs> = Vec::new();

    let mut priced: Vec<(PriceComponentId, Vec<Price>)> = Vec::new();
    for (component, fee) in legacy {
        let (_, fee_structure) = extract_fee_structure(&fee);
        let fee_structure = charge_structure_tx(conn, tenant_id, fee_structure).await?;
        let reused = products
            .iter()
            .chain(&in_family)
            .chain(&created)
            .find(|sold| sold.sells(&component.name, &fee_structure))
            .map(|sold| sold.product_id);
        if component.product_id.is_none()
            && let Some(product_id) = reused
        {
            log::info!(
                "v1 charge {} ({}) of version {version_id} sold as product {product_id}",
                component.id,
                component.name
            );
        }
        let product_id = match component.product_id.or(reused) {
            Some(product_id) => product_id,
            None => {
                let product_id = ProductRowNew {
                    id: ProductId::new(),
                    name: component.name.clone(),
                    description: None,
                    tenant_id,
                    product_family_id,
                    catalog: true,
                    tax_category_id: None,
                    icon: None,
                    color: None,
                }
                .insert(conn)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .id;
                created.push(SoldAs {
                    name: component.name.clone(),
                    product_id,
                    structure: fee_structure.clone(),
                });
                product_id
            }
        };
        let mut upgraded = component.clone();
        upgraded.product_id = Some(product_id);
        upgraded.fee_structure = structure_json(Some(&fee_structure))?;
        upgraded
            .update(conn, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        let mut prices = Vec::new();
        for (cadence, pricing) in extract_pricing(&fee) {
            let row = PriceRowNew {
                id: PriceId::new(),
                product_id,
                cadence: cadence.into(),
                currency: currency.to_owned(),
                pricing: serde_json::to_value(&pricing).map_err(|e| {
                    Report::new(StoreError::SerdeError(
                        "Failed to serialize pricing".to_string(),
                        e,
                    ))
                })?,
                tenant_id,
                catalog: true,
                credit_unit_id: None,
                credit_unit_rate: None,
            }
            .insert(conn)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
            prices.push(Price::try_from(row)?);
        }
        priced.push((component.id, prices));
    }

    if switching
        && options
            .iter()
            .all(|option| cadence_of_option(option).is_none())
    {
        return split_into_cadence_options(conn, tenant_id, version_id, &options, priced).await;
    }
    let mut links = Vec::new();
    for (component_id, prices) in &priced {
        let prices: Vec<&Price> = prices.iter().collect();
        for option in &options {
            let cadence = cadence_of_option(option);
            for price in &prices {
                if cadence.is_none_or(|cadence| in_cadence_option(&prices, price, cadence)) {
                    links.push(PlanComponentPriceRowNew {
                        plan_component_id: *component_id,
                        price_id: price.id,
                        option_id: option.id,
                    });
                }
            }
        }
    }
    if !links.is_empty() {
        PlanComponentPriceRowNew::insert_batch(conn, &links)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    }
    Ok(())
}

/// The cadence an option is named after, as the options migration names them.
fn cadence_of_option(option: &PlanOption) -> Option<BillingPeriodEnum> {
    [
        BillingPeriodEnum::Monthly,
        BillingPeriodEnum::Quarterly,
        BillingPeriodEnum::Semiannual,
        BillingPeriodEnum::Annual,
    ]
    .into_iter()
    .find(|cadence| cadence_option_name(*cadence).1 == option.alias)
}

/// The version's options replaced by one per cadence of its fees priced on several, every
/// charge's prices (those linked already and `priced`) linked as a version written whole is.
async fn split_into_cadence_options(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version_id: PlanVersionId,
    options: &[PlanOption],
    priced: Vec<(PriceComponentId, Vec<Price>)>,
) -> StoreResult<()> {
    let components = PriceComponentRow::list_by_plan_version_id(conn, tenant_id, version_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let ids: Vec<PriceComponentId> = components.iter().map(|c| c.id).collect();
    let mut charges: Vec<(PriceComponentId, Vec<PriceId>)> = Vec::new();
    for link in PlanComponentPriceRow::list_by_component_ids(conn, &ids)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
    {
        match charges
            .iter_mut()
            .find(|(id, _)| *id == link.plan_component_id)
        {
            Some((_, prices)) if !prices.contains(&link.price_id) => prices.push(link.price_id),
            Some(_) => {}
            None => charges.push((link.plan_component_id, vec![link.price_id])),
        }
    }
    charges.extend(
        priced
            .into_iter()
            .map(|(id, prices)| (id, prices.into_iter().map(|price| price.id).collect())),
    );
    for option in options {
        PlanVersionOptionRow::delete(conn, tenant_id, option.id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    }
    insert_options_and_links(conn, tenant_id, version_id, &charges).await?;
    Ok(())
}
