//! A credit limit's grant amounts, read from and written to the credit charges of a plan version
//! or an add-on (ADR 0011 §3.15), and the rule in effect per credit unit on a plan version.
use crate::Store;
use crate::repositories::add_ons::AddOnInterface;
use crate::repositories::entitlements::{
    credit_rows_off_tx, ensure_credit_row_tx, ensure_owner_writable,
};
use crate::repositories::plan_options::version_options;
use crate::repositories::price_components::{
    CellWrite, PriceComponentInterface, attach_prices, create_charge_in_cells_tx,
    delete_component_tx, lock_draft_version_tx, write_component_cell_tx,
};
use crate::store::PgConn;
use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, BaseId, CreditUnitId, EntitlementEntityId, FeatureId, PlanOptionId, PlanVersionId,
    TenantId,
};
use diesel_models::add_ons::AddOnRow;
use diesel_models::credit_units::{CreditUnitPriceRow, CreditUnitRow};
use diesel_models::entitlements::{EntitlementRow, FeatureRow};
use diesel_models::plan_versions::PlanVersionRow;
use diesel_models::price_components::PriceComponentRow;
use diesel_models::query::credit_rules::PlanVersionCreditRuleRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::add_ons::{AddOn, AddOnPatch, AddOnPriceChange};
use meteroid_domain::credit_exhausted::{CreditExhaustedRule, RuleSetter};
use meteroid_domain::credit_grants::{
    Agreed, CreditAmount, CreditCharge, CreditChargeRef, CreditGrant, CreditGrantOwner,
    CreditGrantWrite, CreditPeriod, CreditUnitRule, NotEditable, credit_amounts, granted_by,
    overage_prices, with_granted_total,
};
use meteroid_domain::entitlement_policy::AtLimit;
use meteroid_domain::entitlements::Feature;
use meteroid_domain::enums::{BillingPeriodEnum, FeatureStatusEnum};
use meteroid_domain::errors::{EntitlementRefusal, StoreError};
use meteroid_domain::price_cells::{cadence_free, currencies, option_cell};
use meteroid_domain::price_components::{CreditExpiry, PriceComponent, PriceInput};
use meteroid_domain::prices::{FeeStructure, Pricing};
use rust_decimal::Decimal;
use scoped_futures::ScopedFutureExt;
use std::collections::{BTreeMap, HashMap, HashSet};

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

/// The credit charges of an owner, and the prices its usage is priced in.
struct OwnerCharges {
    owner: CreditGrantOwner,
    charges: Vec<CreditCharge>,
    components: Vec<PriceComponent>,
}

impl OwnerCharges {
    fn granted_units(&self) -> HashSet<CreditUnitId> {
        self.charges
            .iter()
            .flat_map(|charge| &charge.prices)
            .filter_map(|price| match &price.pricing {
                Pricing::Credit {
                    credit_unit_id: Some(unit_id),
                    ..
                } => Some(*unit_id),
                _ => None,
            })
            .collect()
    }
}

fn credit_charges_of(components: &[PriceComponent]) -> Vec<CreditCharge> {
    components
        .iter()
        .filter(|component| component.structure().is_some_and(FeeStructure::is_credit))
        .map(|component| CreditCharge {
            charge: CreditChargeRef::Component(component.id),
            prices: component.prices.clone(),
        })
        .collect()
}

fn add_on_charges(add_on: &AddOn) -> OwnerCharges {
    let charges = if add_on
        .fee_structure
        .as_ref()
        .is_some_and(FeeStructure::is_credit)
    {
        vec![CreditCharge {
            charge: CreditChargeRef::AddOn(add_on.id),
            prices: add_on.catalog_prices(),
        }]
    } else {
        Vec::new()
    };
    OwnerCharges {
        owner: CreditGrantOwner::AddOn,
        charges,
        components: Vec::new(),
    }
}

/// The credit units of features read for their grants, and their values where the features allow
/// overage, read once.
struct GrantSources {
    units: HashMap<CreditUnitId, CreditUnitRow>,
    values: HashMap<CreditUnitId, BTreeMap<String, Decimal>>,
}

impl GrantSources {
    async fn load(
        conn: &mut PgConn,
        tenant_id: TenantId,
        features: &[Feature],
    ) -> StoreResult<Self> {
        let mut unit_ids: Vec<CreditUnitId> = features
            .iter()
            .filter_map(|feature| feature.kind.credit_unit_id())
            .collect();
        unit_ids.sort_by_key(|id| id.as_uuid());
        unit_ids.dedup();
        let units: HashMap<CreditUnitId, CreditUnitRow> =
            CreditUnitRow::list_by_ids(conn, tenant_id, &unit_ids)
                .await?
                .into_iter()
                .map(|unit| (unit.id, unit))
                .collect();
        let mut allowing: Vec<CreditUnitId> = features
            .iter()
            .filter(|feature| feature.policy_or_default().at_limit == AtLimit::AllowAndBill)
            .filter_map(|feature| feature.kind.credit_unit_id())
            .collect();
        allowing.sort_by_key(|id| id.as_uuid());
        allowing.dedup();
        let mut values: HashMap<CreditUnitId, BTreeMap<String, Decimal>> = HashMap::new();
        if !allowing.is_empty() {
            for price in
                CreditUnitPriceRow::list_by_units(conn, tenant_id, &allowing, false).await?
            {
                values
                    .entry(price.credit_unit_id)
                    .or_default()
                    .insert(price.currency.trim().to_ascii_uppercase(), price.unit_price);
            }
        }
        Ok(Self { units, values })
    }

    fn grant(
        &self,
        owner: EntitlementEntityId,
        feature: &Feature,
        unit_id: CreditUnitId,
        charges: &OwnerCharges,
    ) -> StoreResult<CreditGrant> {
        let unit = self.units.get(&unit_id).ok_or_else(credit_unit_not_found)?;
        let allows = feature.policy_or_default().at_limit == AtLimit::AllowAndBill;
        let overage = if allows && matches!(owner, EntitlementEntityId::PlanVersion(_)) {
            let none = BTreeMap::new();
            overage_prices(
                unit_id,
                charges.components.iter().flat_map(|c| c.prices.iter()),
                self.values.get(&unit_id).unwrap_or(&none),
            )
        } else {
            Vec::new()
        };
        Ok(CreditGrant {
            feature_id: feature.id,
            owner,
            unit_code: unit.code.clone(),
            amounts: credit_amounts(unit_id, charges.owner, &charges.charges),
            overage_prices: overage,
        })
    }
}

const PUBLISHED_CREDITS: &str = "a published version's credits are fixed: edit them on its draft";

fn not_editable_message(reason: NotEditable, unit: &CreditUnitRow, period: CreditPeriod) -> String {
    let what = match period {
        CreditPeriod::Cycle => "every billing period",
        CreditPeriod::Once => "once",
    };
    match reason {
        NotEditable::Published => PUBLISHED_CREDITS.to_owned(),
        NotEditable::SeveralCharges => format!(
            "several credit charges grant {} {what}: change them in pricing",
            unit.plural_name
        ),
        NotEditable::Varies => format!(
            "the {} granted {what} differ between the charge's prices: change them in pricing",
            unit.plural_name
        ),
        NotEditable::AddOn => format!(
            "an add-on is one charge, which does not grant {} {what}: sell them with an add-on \
             that is a credit pack",
            unit.plural_name
        ),
    }
}

/// The cadence an option's other recurring prices in `currency` share; monthly otherwise.
fn option_cadence(
    components: &[PriceComponent],
    option: PlanOptionId,
    currency: &str,
) -> BillingPeriodEnum {
    let mut cadences: Vec<BillingPeriodEnum> = components
        .iter()
        .filter(|component| !component.structure().is_some_and(FeeStructure::is_credit))
        .flat_map(|component| option_cell(component, option, currency))
        .filter(|price| !cadence_free(&price.pricing))
        .map(|price| price.cadence)
        .collect();
    cadences.sort();
    cadences.dedup();
    match cadences.as_slice() {
        [one] => *one,
        _ => BillingPeriodEnum::Monthly,
    }
}

impl Store {
    async fn owner_charges(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        owner: EntitlementEntityId,
    ) -> StoreResult<OwnerCharges> {
        match owner {
            EntitlementEntityId::PlanVersion(version_id) => {
                let version =
                    PlanVersionRow::find_by_id_and_tenant_id(conn, version_id, tenant_id).await?;
                let components = self
                    .list_price_components_with_conn(conn, version_id, tenant_id)
                    .await?;
                Ok(OwnerCharges {
                    owner: if version.is_draft_version {
                        CreditGrantOwner::DraftVersion
                    } else {
                        CreditGrantOwner::PublishedVersion
                    },
                    charges: credit_charges_of(&components),
                    components,
                })
            }
            EntitlementEntityId::AddOn(add_on_id) => {
                let add_on = self
                    .list_add_ons_by_ids_with_conn(conn, tenant_id, vec![add_on_id])
                    .await?
                    .pop()
                    .ok_or_else(|| {
                        Report::new(StoreError::ValueNotFound(format!("add-on {add_on_id}")))
                    })?;
                Ok(add_on_charges(&add_on))
            }
            _ => Err(invalid(
                "only a plan version or an add-on grants credits from its charges",
            )),
        }
    }

    async fn credit_grant_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        owner: EntitlementEntityId,
        feature: &Feature,
        charges: &OwnerCharges,
    ) -> StoreResult<CreditGrant> {
        let unit_id = credit_unit_of(feature)?;
        let sources = GrantSources::load(conn, tenant_id, std::slice::from_ref(feature)).await?;
        sources.grant(owner, feature, unit_id, charges)
    }

    /// The credit charges of each plan version and add-on among `owners`, read together.
    async fn owners_charges(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        owners: &[EntitlementEntityId],
    ) -> StoreResult<HashMap<EntitlementEntityId, OwnerCharges>> {
        let mut version_ids: Vec<PlanVersionId> = Vec::new();
        let mut add_on_ids: Vec<AddOnId> = Vec::new();
        for owner in owners {
            match owner {
                EntitlementEntityId::PlanVersion(id) => version_ids.push(*id),
                EntitlementEntityId::AddOn(id) => add_on_ids.push(*id),
                _ => {}
            }
        }
        let mut charges = HashMap::with_capacity(owners.len());
        if !version_ids.is_empty() {
            let drafts: HashMap<PlanVersionId, bool> =
                PlanVersionRow::list_by_ids_and_tenant_id(conn, &version_ids, tenant_id)
                    .await?
                    .into_iter()
                    .map(|version| (version.id, version.is_draft_version))
                    .collect();
            let rows =
                PriceComponentRow::get_by_plan_version_ids(conn, &version_ids, tenant_id).await?;
            let mut of_version: Vec<PlanVersionId> = Vec::new();
            let mut components: Vec<PriceComponent> = Vec::new();
            for (version_id, version_rows) in rows {
                for row in version_rows {
                    of_version.push(version_id);
                    components.push(row.try_into()?);
                }
            }
            attach_prices(conn, tenant_id, &mut components).await?;
            let mut by_version: HashMap<PlanVersionId, Vec<PriceComponent>> = HashMap::new();
            for (version_id, component) in of_version.into_iter().zip(components) {
                by_version.entry(version_id).or_default().push(component);
            }
            for (version_id, is_draft) in drafts {
                let components = by_version.remove(&version_id).unwrap_or_default();
                charges.insert(
                    EntitlementEntityId::PlanVersion(version_id),
                    OwnerCharges {
                        owner: if is_draft {
                            CreditGrantOwner::DraftVersion
                        } else {
                            CreditGrantOwner::PublishedVersion
                        },
                        charges: credit_charges_of(&components),
                        components,
                    },
                );
            }
        }
        if !add_on_ids.is_empty() {
            for add_on in self
                .list_add_ons_by_ids_with_conn(conn, tenant_id, add_on_ids)
                .await?
            {
                charges.insert(
                    EntitlementEntityId::AddOn(add_on.id),
                    add_on_charges(&add_on),
                );
            }
        }
        Ok(charges)
    }

    /// The grant of each live limit counted from credits on a plan version or an add-on: those
    /// with a row there, and those whose unit its credit charges grant.
    pub async fn credit_grants_of_owner(
        &self,
        tenant_id: TenantId,
        owner: EntitlementEntityId,
    ) -> StoreResult<Vec<CreditGrant>> {
        Ok(self
            .credit_grants_of_owners(tenant_id, &[owner])
            .await?
            .remove(&owner)
            .unwrap_or_default())
    }

    /// `credit_grants_of_owner` of each of `owners`, in a fixed number of reads; an owner that
    /// grants nothing has no entry.
    pub async fn credit_grants_of_owners(
        &self,
        tenant_id: TenantId,
        owners: &[EntitlementEntityId],
    ) -> StoreResult<HashMap<EntitlementEntityId, Vec<CreditGrant>>> {
        let mut owners: Vec<EntitlementEntityId> = owners
            .iter()
            .copied()
            .filter(|owner| {
                matches!(
                    owner,
                    EntitlementEntityId::PlanVersion(_) | EntitlementEntityId::AddOn(_)
                )
            })
            .collect();
        owners.sort_by_key(|owner| owner.as_uuid());
        owners.dedup();
        if owners.is_empty() {
            return Ok(HashMap::new());
        }
        let mut conn = self.get_conn().await?;
        if !FeatureRow::any_live_counted_from_credits(&mut conn, tenant_id).await? {
            return Ok(HashMap::new());
        }
        let charges = self.owners_charges(&mut conn, tenant_id, &owners).await?;
        let mut row_features: HashMap<EntitlementEntityId, HashSet<FeatureId>> = HashMap::new();
        for row in EntitlementRow::list_open_for_owners(&mut conn, tenant_id, &owners, None).await?
        {
            row_features
                .entry(EntitlementEntityId::from(&row))
                .or_default()
                .insert(row.feature_id);
        }
        let row_feature_ids: Vec<FeatureId> = row_features
            .values()
            .flatten()
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let mut features: HashMap<FeatureId, Feature> = HashMap::new();
        for row in FeatureRow::find_by_ids(&mut conn, tenant_id, &row_feature_ids).await? {
            let feature = Feature::try_from(row)?;
            if feature.kind.credit_unit_id().is_some()
                && feature.status != FeatureStatusEnum::Archived
            {
                features.insert(feature.id, feature);
            }
        }
        let mut granted_units: Vec<CreditUnitId> = charges
            .values()
            .flat_map(|owner| owner.granted_units())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        granted_units.sort_by_key(|id| id.as_uuid());
        let live =
            FeatureRow::list_live_counted_from_credit_units(&mut conn, tenant_id, &granted_units)
                .await?;
        let live_ids: Vec<FeatureId> = live
            .iter()
            .map(|row| row.id)
            .filter(|id| !features.contains_key(id))
            .collect();
        for row in FeatureRow::find_by_ids(&mut conn, tenant_id, &live_ids).await? {
            let feature = Feature::try_from(row)?;
            features.insert(feature.id, feature);
        }
        let mut by_unit: HashMap<CreditUnitId, Vec<FeatureId>> = HashMap::new();
        for row in &live {
            if let Some(unit_id) = row.credit_unit_id {
                by_unit.entry(unit_id).or_default().push(row.id);
            }
        }
        let all: Vec<Feature> = features.values().cloned().collect();
        let sources = GrantSources::load(&mut conn, tenant_id, &all).await?;
        let mut grants = HashMap::with_capacity(owners.len());
        for owner in owners {
            let Some(owner_charges) = charges.get(&owner) else {
                continue;
            };
            let mut of_owner: Vec<&Feature> = row_features
                .get(&owner)
                .into_iter()
                .flatten()
                .filter_map(|id| features.get(id))
                .collect();
            // A unit its charges grant shows its live features, unless a row already names one.
            for unit_id in owner_charges.granted_units() {
                if of_owner
                    .iter()
                    .any(|feature| feature.kind.credit_unit_id() == Some(unit_id))
                {
                    continue;
                }
                of_owner.extend(
                    by_unit
                        .get(&unit_id)
                        .into_iter()
                        .flatten()
                        .filter_map(|id| features.get(id)),
                );
            }
            of_owner.sort_by(|a, b| a.code.cmp(&b.code));
            of_owner.dedup_by_key(|feature| feature.id);
            let mut owner_grants = Vec::with_capacity(of_owner.len());
            for feature in of_owner {
                let unit_id = credit_unit_of(feature)?;
                owner_grants.push(sources.grant(owner, feature, unit_id, owner_charges)?);
            }
            if !owner_grants.is_empty() {
                grants.insert(owner, owner_grants);
            }
        }
        Ok(grants)
    }

    /// The grant of a limit counted from credits on each plan version and add-on holding a row
    /// of it.
    pub async fn credit_grants_of_feature(
        &self,
        tenant_id: TenantId,
        feature_id: FeatureId,
    ) -> StoreResult<Vec<CreditGrant>> {
        let mut conn = self.get_conn().await?;
        let feature: Feature = FeatureRow::find_by_id(&mut conn, feature_id, tenant_id)
            .await?
            .try_into()?;
        let Some(unit_id) = feature.kind.credit_unit_id() else {
            return Ok(Vec::new());
        };
        let mut owners: Vec<EntitlementEntityId> =
            EntitlementRow::list_by_feature(&mut conn, feature_id, tenant_id)
                .await?
                .iter()
                .map(EntitlementEntityId::from)
                .filter(|owner| {
                    matches!(
                        owner,
                        EntitlementEntityId::PlanVersion(_) | EntitlementEntityId::AddOn(_)
                    )
                })
                .collect();
        owners.sort_by_key(|owner| owner.as_uuid());
        owners.dedup();
        let charges = self.owners_charges(&mut conn, tenant_id, &owners).await?;
        let sources =
            GrantSources::load(&mut conn, tenant_id, std::slice::from_ref(&feature)).await?;
        owners
            .into_iter()
            .filter_map(|owner| charges.get(&owner).map(|charges| (owner, charges)))
            .map(|(owner, charges)| sources.grant(owner, &feature, unit_id, charges))
            .collect()
    }

    /// Sets the credits `owner` (a draft plan version or an add-on) grants of `feature_id`'s unit
    /// `period`, through its credit charges, with the `on` row when it has none; `None` removes
    /// the period's included credit. An `off` row stays off, as the write says. `cadence` (every
    /// period only) is the new included charge's, and must be an existing charge's own; none
    /// keeps an option's cadence. One transaction (ADR 0011 §3.15).
    #[allow(clippy::too_many_arguments)]
    pub async fn set_credit_grant_amount(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        owner: EntitlementEntityId,
        feature_id: FeatureId,
        period: CreditPeriod,
        amount: Option<Decimal>,
        cadence: Option<BillingPeriodEnum>,
    ) -> StoreResult<CreditGrantWrite> {
        if cadence.is_some() && period == CreditPeriod::Once {
            return Err(invalid("Credits granted once have no cadence"));
        }
        self.transaction_bumping_tenant(tenant_id, |conn| {
            async move {
                let feature: Feature = FeatureRow::find_by_id(conn, feature_id, tenant_id)
                    .await?
                    .try_into()?;
                if feature.status == FeatureStatusEnum::Archived {
                    return Err(invalid("feature is archived; unarchive it first"));
                }
                let unit_id = credit_unit_of(&feature)?;
                let unit = credit_unit_row(conn, tenant_id, unit_id).await?;
                if let EntitlementEntityId::PlanVersion(version_id) = owner
                    && PlanVersionRow::list_by_ids_and_tenant_id(conn, &[version_id], tenant_id)
                        .await?
                        .iter()
                        .any(|version| !version.is_draft_version)
                {
                    return Err(Report::new(StoreError::FailedPrecondition(
                        PUBLISHED_CREDITS.to_owned(),
                    )));
                }
                ensure_owner_writable(conn, tenant_id, owner).await?;
                match owner {
                    EntitlementEntityId::PlanVersion(version_id) => {
                        lock_draft_version_tx(conn, version_id, tenant_id).await?;
                    }
                    EntitlementEntityId::AddOn(add_on_id) => {
                        AddOnRow::lock_by_id(conn, tenant_id, add_on_id).await?;
                    }
                    _ => {}
                }
                let charges = self.owner_charges(conn, tenant_id, owner).await?;
                let amounts = credit_amounts(unit_id, charges.owner, &charges.charges);
                let target = amounts.of(period).clone();
                if amount.is_some()
                    && let Some(reason) = target.not_editable
                {
                    return Err(invalid(not_editable_message(reason, &unit, period)));
                }
                if amount.is_some()
                    && let Some(cadence) = cadence
                {
                    ensure_same_cadence(&unit, &target, cadence)?;
                }
                match (owner, amount) {
                    (EntitlementEntityId::PlanVersion(version_id), Some(total)) => {
                        self.set_version_credits(
                            conn, tenant_id, version_id, &unit, period, total, cadence, &target,
                            &charges,
                        )
                        .await?;
                    }
                    (EntitlementEntityId::PlanVersion(_), None) => {
                        remove_version_credits(conn, tenant_id, &unit, period, &target).await?;
                    }
                    (EntitlementEntityId::AddOn(add_on_id), Some(total)) => {
                        self.set_add_on_credits(
                            conn, actor, tenant_id, add_on_id, &unit, period, total, &charges,
                        )
                        .await?;
                    }
                    (EntitlementEntityId::AddOn(_), None) => {
                        if !target.charges.is_empty() {
                            return Err(invalid(
                                "an add-on's credits are the add-on itself: archive the add-on, \
                                 or change its price",
                            ));
                        }
                    }
                    _ => {
                        return Err(invalid(
                            "only a plan version or an add-on grants credits from its charges",
                        ));
                    }
                }
                let written = match amount {
                    Some(_) => {
                        ensure_credit_row_tx(conn, tenant_id, owner, &feature, actor).await?
                    }
                    None => None,
                };
                let feature_off = credit_rows_off_tx(conn, tenant_id, owner, feature.id).await?;
                let charges = self.owner_charges(conn, tenant_id, owner).await?;
                let grant = self
                    .credit_grant_tx(conn, tenant_id, owner, &feature, &charges)
                    .await?;
                Ok(CreditGrantWrite {
                    grant,
                    written,
                    feature_off,
                })
            }
            .scope_boxed()
        })
        .await
    }

    /// Writes `total` credits granted `period` on a draft: its one charge's prices, or a new
    /// included charge when it has none.
    #[allow(clippy::too_many_arguments)]
    async fn set_version_credits(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        version_id: PlanVersionId,
        unit: &CreditUnitRow,
        period: CreditPeriod,
        total: Decimal,
        cadence: Option<BillingPeriodEnum>,
        target: &CreditAmount,
        charges: &OwnerCharges,
    ) -> StoreResult<()> {
        let precision = unit_precision(unit)?;
        match target.charges.as_slice() {
            [] => {
                let pricing = included_credit(unit, period, total, precision)?;
                let version = lock_draft_version_tx(conn, version_id, tenant_id).await?;
                let mut priced_in = currencies(&charges.components);
                if priced_in.is_empty() {
                    priced_in.push(version.currency.trim().to_ascii_uppercase());
                }
                let options = version_options(conn, tenant_id, version_id).await?;
                let mut cells: Vec<(PriceInput, Vec<PlanOptionId>)> = Vec::new();
                for currency in &priced_in {
                    for option in &options {
                        let cadence = cadence.unwrap_or_else(|| {
                            option_cadence(&charges.components, option.id, currency)
                        });
                        match cells.iter_mut().find(|(input, _)| {
                            input.currency == *currency && input.cadence == cadence
                        }) {
                            Some((_, linked)) => linked.push(option.id),
                            None => cells.push((
                                PriceInput {
                                    cadence,
                                    currency: currency.clone(),
                                    pricing: pricing.clone(),
                                    credit_unit: None,
                                },
                                vec![option.id],
                            )),
                        }
                    }
                }
                create_charge_in_cells_tx(
                    self,
                    conn,
                    tenant_id,
                    version_id,
                    unit.plural_name.clone(),
                    FeeStructure::Credit {},
                    cells,
                )
                .await?;
            }
            [CreditChargeRef::Component(component_id)] => {
                let component = charges
                    .components
                    .iter()
                    .find(|component| component.id == *component_id)
                    .ok_or_else(|| {
                        Report::new(StoreError::ValueNotFound(format!("charge {component_id}")))
                    })?;
                for price in &component.prices {
                    let Some((granted, _)) = granted_by(price, unit.id) else {
                        continue;
                    };
                    if granted == total.normalize() {
                        continue;
                    }
                    let options: Vec<PlanOptionId> = component
                        .option_prices
                        .iter()
                        .filter(|link| link.price_id == price.id)
                        .map(|link| link.option_id)
                        .collect();
                    if options.is_empty() {
                        continue;
                    }
                    let input = PriceInput {
                        cadence: price.cadence,
                        currency: price.currency.clone(),
                        pricing: with_granted_total(
                            &price.pricing,
                            total,
                            &unit.plural_name,
                            precision,
                        )?,
                        credit_unit: price.credit_unit.clone(),
                    };
                    write_component_cell_tx(
                        self,
                        conn,
                        tenant_id,
                        *component_id,
                        options,
                        vec![input],
                        CellWrite::Level,
                    )
                    .await?;
                }
            }
            _ => {
                return Err(invalid(not_editable_message(
                    NotEditable::SeveralCharges,
                    unit,
                    period,
                )));
            }
        }
        Ok(())
    }

    /// Writes `total` credits granted `period` on an add-on that is a credit pack of the unit,
    /// its prices kept but for the credit.
    #[allow(clippy::too_many_arguments)]
    async fn set_add_on_credits(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        tenant_id: TenantId,
        add_on_id: AddOnId,
        unit: &CreditUnitRow,
        period: CreditPeriod,
        total: Decimal,
        charges: &OwnerCharges,
    ) -> StoreResult<()> {
        let precision = unit_precision(unit)?;
        let Some(charge) = charges.charges.first() else {
            return Err(invalid(not_editable_message(
                NotEditable::AddOn,
                unit,
                period,
            )));
        };
        let mut changed = false;
        let mut inputs = Vec::with_capacity(charge.prices.len());
        for price in &charge.prices {
            let pricing = match granted_by(price, unit.id) {
                Some((granted, of)) if of == period && granted != total.normalize() => {
                    changed = true;
                    with_granted_total(&price.pricing, total, &unit.plural_name, precision)?
                }
                _ => price.pricing.clone(),
            };
            inputs.push(PriceInput {
                cadence: price.cadence,
                currency: price.currency.clone(),
                pricing,
                credit_unit: price.credit_unit.clone(),
            });
        }
        if !changed {
            return Ok(());
        }
        let patch = AddOnPatch {
            id: add_on_id,
            tenant_id,
            name: None,
            description: None,
            self_serviceable: None,
            max_instances_per_subscription: None,
        };
        self.update_add_on_tx(
            conn,
            actor,
            patch,
            Some(AddOnPriceChange::All(inputs)),
            None,
        )
        .await?;
        Ok(())
    }

    /// The rule in effect for each credit unit a plan version's prices refer to, and the feature
    /// setting it (ADR 0011 §3.15).
    pub async fn plan_version_credit_rules(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
    ) -> StoreResult<Vec<CreditUnitRule>> {
        let mut conn = self.get_conn().await?;
        let components = self
            .list_price_components_with_conn(&mut conn, plan_version_id, tenant_id)
            .await?;
        credit_unit_rules_tx(
            &mut conn,
            tenant_id,
            plan_version_id,
            &components,
            self.hooks.credit.available(),
        )
        .await
    }

    /// `plan_version_credit_rules`, from the version's components already read.
    pub async fn plan_version_credit_rules_of(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
        components: &[PriceComponent],
    ) -> StoreResult<Vec<CreditUnitRule>> {
        if components
            .iter()
            .all(|component| component.credit_unit_ids().next().is_none())
        {
            return Ok(Vec::new());
        }
        let mut conn = self.get_conn().await?;
        credit_unit_rules_tx(
            &mut conn,
            tenant_id,
            plan_version_id,
            components,
            self.hooks.credit.available(),
        )
        .await
    }
}

async fn credit_unit_rules_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
    components: &[PriceComponent],
    unset_pauses: bool,
) -> StoreResult<Vec<CreditUnitRule>> {
    let mut unit_ids: Vec<CreditUnitId> = components
        .iter()
        .flat_map(|component| component.credit_unit_ids())
        .collect();
    unit_ids.sort_by_key(|id| id.as_uuid());
    unit_ids.dedup();
    let units = CreditUnitRow::list_by_ids(conn, tenant_id, &unit_ids).await?;
    let codes: Vec<String> = units.iter().map(|unit| unit.code.clone()).collect();
    let rows = PlanVersionCreditRuleRow::list_as_published(
        conn,
        tenant_id,
        &[plan_version_id],
        &codes,
        unset_pauses,
    )
    .await?;
    let mut rules = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(unit) = units
            .iter()
            .find(|unit| unit.code.trim().eq_ignore_ascii_case(&row.denomination))
        else {
            continue;
        };
        rules.push(CreditUnitRule {
            unit_id: unit.id,
            unit_code: unit.code.clone(),
            precision: unit_precision(unit)?,
            rule: CreditExhaustedRule::from_row(
                row.credit_exhausted_rule,
                &row.credit_exhausted_caps,
            ),
            set_by: RuleSetter::of(row.set_by_feature_id, row.set_by_feature_name),
        });
    }
    rules.sort_by(|a, b| a.unit_code.cmp(&b.unit_code));
    Ok(rules)
}

/// Removes the period's one charge of a draft when it is included credit (zero price).
async fn remove_version_credits(
    conn: &mut PgConn,
    tenant_id: TenantId,
    unit: &CreditUnitRow,
    period: CreditPeriod,
    target: &CreditAmount,
) -> StoreResult<()> {
    match target.charges.as_slice() {
        [] => Ok(()),
        [CreditChargeRef::Component(component_id)] => {
            if target.paid {
                return Err(invalid(
                    "A sold credit pack can't be removed from a grant; remove it in pricing",
                ));
            }
            if let Some(reason) = target.not_editable {
                return Err(invalid(not_editable_message(reason, unit, period)));
            }
            delete_component_tx(conn, tenant_id, *component_id).await
        }
        _ => Err(invalid(not_editable_message(
            NotEditable::SeveralCharges,
            unit,
            period,
        ))),
    }
}

fn credit_unit_of(feature: &Feature) -> StoreResult<CreditUnitId> {
    feature.kind.credit_unit_id().ok_or_else(|| {
        invalid(format!(
            "{} is not counted from a credit balance: its rows carry its amount",
            feature.code
        ))
    })
}

async fn credit_unit_row(
    conn: &mut PgConn,
    tenant_id: TenantId,
    unit_id: CreditUnitId,
) -> StoreResult<CreditUnitRow> {
    CreditUnitRow::find_by_id(conn, tenant_id, unit_id)
        .await?
        .ok_or_else(credit_unit_not_found)
}

fn credit_unit_not_found() -> Report<StoreError> {
    EntitlementRefusal::CreditUnitNotFound.report("Credit unit not found")
}

/// Refuses a cadence other than the one every price granting `target` bills on: a grant never
/// changes a charge's cadence, a credit pack's least of all.
fn ensure_same_cadence(
    unit: &CreditUnitRow,
    target: &CreditAmount,
    cadence: BillingPeriodEnum,
) -> StoreResult<()> {
    if target.charges.is_empty() || target.cadence == Some(Agreed::One(cadence)) {
        return Ok(());
    }
    Err(invalid(if target.paid {
        "A grant never changes a credit pack's cadence: change it in pricing".to_owned()
    } else {
        format!(
            "These {} are granted on another cadence: change it in pricing",
            unit.plural_name
        )
    }))
}

fn unit_precision(unit: &CreditUnitRow) -> StoreResult<u8> {
    u8::try_from(unit.precision).map_err(|_| {
        Report::new(StoreError::BillingInvariantViolated(format!(
            "credit unit {} has precision {}",
            unit.id, unit.precision
        )))
    })
}

/// Included credit (a zero-price credit pack of one pack): every period expiring with it, or once
/// without expiry.
fn included_credit(
    unit: &CreditUnitRow,
    period: CreditPeriod,
    total: Decimal,
    precision: u8,
) -> StoreResult<Pricing> {
    let once = period == CreditPeriod::Once;
    let pack = Pricing::Credit {
        unit_price: Decimal::ZERO,
        quantity: 1,
        credit_amount: Decimal::ONE,
        expiry: (!once).then_some(CreditExpiry::BillingPeriod),
        credit_unit_id: Some(unit.id),
        rollover: None,
        once,
        pays_for: Vec::new(),
    };
    Ok(with_granted_total(
        &pack,
        total,
        &unit.plural_name,
        precision,
    )?)
}
