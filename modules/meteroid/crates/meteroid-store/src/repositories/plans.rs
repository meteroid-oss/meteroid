use crate::store::{PgConn, Store};
use meteroid_domain::StoreResult;
use meteroid_domain::constants::Currencies;
use meteroid_domain::entity_activity::{Activity, ActivityType, Actor, AuditInput, EntityType};

use crate::hooks::USAGE_CONTROLS_UNAVAILABLE;
use crate::repositories::entitlements::insert_entitlement_specs;
use crate::repositories::legacy_plan_versions::{legacy_components, upgrade_legacy_components};
use crate::repositories::plan_options::{
    copy_options, insert_options_and_links, options_by_version,
};
use crate::repositories::price_components::{attach_prices, resolve_component_internal};
use common_domain::ids::EntitlementEntityId;
use common_domain::ids::{
    BaseId, PlanId, PlanOptionId, PlanVersionId, PriceComponentId, ProductFamilyId, ProductId,
    ResourceTypeId, TenantId,
};
use common_eventbus::Event;
use diesel_models::entitlements::EntitlementRow;
use diesel_models::plan_component_prices::{PlanComponentPriceRow, PlanComponentPriceRowNew};
use diesel_models::plan_versions::{PlanVersionRow, PlanVersionRowNew, PlanVersionRowPatch};
use diesel_models::plans::{
    FullPlanRow, PlanRow, PlanRowNew, PlanRowOverview, PlanRowPatch, SelfServicePlanRow,
};
use diesel_models::price_components::PriceComponentRow;
use diesel_models::product_families::ProductFamilyRow;
use diesel_models::products::ProductRow;
use diesel_models::tenants::TenantRow;
use error_stack::{Report, bail};
use meteroid_domain::credit_exhausted::CreditExhaustedRule;
use meteroid_domain::entitlements::Entitlement;
use meteroid_domain::errors::StoreError;
use meteroid_domain::prices::{LegacyPricingData, extract_legacy_pricing};
use meteroid_domain::{
    FullPlan, FullPlanNew, PaginatedVec, PaginationRequest, Plan, PlanAndVersionPatch, PlanFilters,
    PlanOverview, PlanPatch, PlanStatusEnum, PlanVersion, PlanVersionFilter, PlanVersionNew,
    PlanVersionNewInternal, PlanWithVersion, PriceComponent, PriceComponentNew, Product,
    ProductFamilyOverview, SelfServicePlan,
};
use meteroid_store_macros::with_conn_delegate;
use rust_decimal::Decimal;
use scoped_futures::ScopedFutureExt;
use std::collections::HashMap;

#[with_conn_delegate]
#[async_trait::async_trait]
pub trait PlansInterface {
    async fn insert_plan(&self, actor: Actor, plan: FullPlanNew) -> StoreResult<FullPlan>;

    /// `insert_plan` within the caller's transaction on `conn`; announce the plan with
    /// [`PlansInterface::announce_plan_created`] once that transaction commits.
    async fn insert_plan_with(
        &self,
        conn: &mut PgConn,
        actor: Actor,
        plan: FullPlanNew,
    ) -> StoreResult<FullPlan>;

    async fn announce_plan_created(&self, actor: Actor, plan: &FullPlan);

    async fn get_plan(
        &self,
        id: PlanId,
        auth_tenant_id: TenantId,
        version_filter: PlanVersionFilter,
    ) -> StoreResult<PlanWithVersion>;

    #[delegated]
    async fn get_plan_by_version_id(
        &self,
        id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanWithVersion>;
    /**
     * Details of a plan irrespective of version
     */
    async fn get_plan_overview(
        &self,
        id: PlanId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanOverview>;

    /// The plan's trial, the one a subscription created on it asking none gets (R-153).
    async fn plan_trial(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
    ) -> StoreResult<Option<meteroid_domain::trials::PlanTrial>>;

    async fn get_full_plan(
        &self,
        id: PlanId,
        auth_tenant_id: TenantId,
        version_filter: PlanVersionFilter,
    ) -> StoreResult<FullPlan>;

    async fn list_plans(
        &self,
        auth_tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        filters: PlanFilters,
        pagination: PaginationRequest,
        order_by: Option<String>,
    ) -> StoreResult<PaginatedVec<PlanOverview>>;

    /// The tenant's plans after `after` in id order, at most `limit`: a keyset page of API v2.
    /// Read as `list_plans` reads them, without what it fills after (`options`,
    /// `priced_options`, `mrr`, `free`). Without `status`, archived plans are left out.
    async fn list_plans_after(
        &self,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        status: Option<Vec<PlanStatusEnum>>,
        after: Option<PlanId>,
        newest_first: bool,
        limit: usize,
    ) -> StoreResult<Vec<PlanOverview>>;

    async fn list_full_plans(
        &self,
        auth_tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        filters: PlanFilters,
        pagination: PaginationRequest,
        order_by: Option<String>,
    ) -> StoreResult<PaginatedVec<FullPlan>>;

    async fn get_plan_version_by_id(
        &self,
        id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanVersion>;

    async fn resolve_published_version_id(
        &self,
        plan_id: PlanId,
        plan_version: Option<i32>,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanVersionId>;

    async fn list_plan_versions(
        &self,
        plan_id: PlanId,
        auth_tenant_id: TenantId,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<PlanVersion>>;

    async fn copy_plan_version_to_draft(
        &self,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanVersion>;

    async fn publish_plan_version(
        &self,
        actor: Actor,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanVersion>;

    async fn discard_draft_plan_version(
        &self,
        actor: Actor,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()>;

    async fn patch_published_plan(
        &self,
        actor: Actor,
        patch: PlanPatch,
    ) -> StoreResult<PlanOverview>;

    async fn patch_draft_plan(
        &self,
        actor: Actor,
        patch: PlanAndVersionPatch,
    ) -> StoreResult<PlanWithVersion>;

    async fn archive_plan(
        &self,
        actor: Actor,
        id: PlanId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()>;
    /// `archive_plan` within the caller's transaction on `conn`.
    async fn archive_plan_with(
        &self,
        conn: &mut PgConn,
        actor: Actor,
        id: PlanId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()>;
    async fn unarchive_plan(&self, id: PlanId, auth_tenant_id: TenantId) -> StoreResult<()>;
    async fn unarchive_plan_with(
        &self,
        conn: &mut PgConn,
        id: PlanId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()>;

    /// Ranks `plan_ids` 1..n on the product family's self-serve ladder; every other plan of the
    /// family leaves it. With `expected`, refused with `Conflict` unless the ladder still is that.
    async fn set_self_serve_ladder(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        plan_ids: Vec<PlanId>,
        expected: Option<Vec<PlanId>>,
    ) -> StoreResult<()>;

    async fn list_self_service_plans(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        // None: any currency (a provisional subscription whose customer has none).
        currency: Option<&str>,
        exclude_plan_id: PlanId,
        // Staff reading upsells also see the plans only sold by contacting sales.
        with_sales_led: bool,
    ) -> StoreResult<Vec<SelfServicePlan>>;

    async fn list_published_versions_by_plan_ids(
        &self,
        plan_ids: Vec<PlanId>,
        auth_tenant_id: TenantId,
    ) -> StoreResult<Vec<PlanVersion>>;

    #[allow(clippy::too_many_arguments)]
    async fn replace_plan_version(
        &self,
        typed_actor: Actor,
        plan_id: PlanId,
        tenant_id: TenantId,
        name: String,
        description: Option<String>,
        version: PlanVersionNewInternal,
        price_components: Vec<meteroid_domain::price_components::PriceComponentNewInternal>,
        add_on_attachments: Vec<meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew>,
        publish: bool,
        minimum: Option<meteroid_domain::plan_minimums::ReplacePlanMinimumInput>,
    ) -> StoreResult<FullPlan>;

    async fn get_plan_minimum(
        &self,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<Option<meteroid_domain::plan_minimums::PlanMinimum>>;

    /// Set or replace the plan-level minimum for a draft plan version. Errors if the
    /// version is published or if any listed component does not belong to the version.
    async fn set_plan_minimum(
        &self,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
        amount_subunit: i64,
        scope: meteroid_domain::plan_minimums::MinimumScope,
    ) -> StoreResult<meteroid_domain::plan_minimums::PlanMinimum>;

    async fn clear_plan_minimum(
        &self,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()>;
}

impl Store {
    /// Whether `plan_version_id` bills nothing (ADR-0028, `bills_nothing`).
    pub async fn plan_version_bills_nothing(
        &self,
        plan_version_id: PlanVersionId,
        tenant_id: TenantId,
    ) -> StoreResult<bool> {
        let mut conn = self.get_conn().await?;
        version_bills_nothing_tx(&mut conn, plan_version_id, tenant_id).await
    }

    /// Turns a typed Free plan into a Standard one sold in `currency` (ADR-0028): the currency
    /// goes on its draft, drafted from its active version when it has none, where prices can
    /// then be added. Its published versions are kept: unpriced, they bill nothing.
    pub async fn make_plan_paid(
        &self,
        actor: Actor,
        plan_id: PlanId,
        tenant_id: TenantId,
        currency: String,
    ) -> StoreResult<PlanWithVersion> {
        let currency = currency.trim().to_ascii_uppercase();
        if Currencies::resolve_currency(&currency).is_none() {
            bail!(StoreError::InvalidArgument(format!(
                "unknown currency '{currency}'"
            )));
        }
        self.transaction(|conn| {
            let actor = &actor;
            let currency = currency.clone();
            async move {
                let tenant = TenantRow::find_by_id(conn, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                if !tenant
                    .available_currencies
                    .iter()
                    .flatten()
                    .any(|available| available.eq_ignore_ascii_case(&currency))
                {
                    bail!(StoreError::InvalidArgument(format!(
                        "Currency '{currency}' is not available for this tenant"
                    )));
                }
                let plan = PlanRow::lock_by_id(conn, plan_id, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                if plan.plan_type != diesel_models::enums::PlanTypeEnum::Free {
                    bail!(StoreError::InvalidArgument(
                        "Only a free plan is made paid: this plan is paid already".to_owned()
                    ));
                }
                if plan.archived_at.is_some() {
                    bail!(StoreError::InvalidArgument(
                        "The plan is archived: unarchive it to make it paid".to_owned()
                    ));
                }
                if PlanRow::make_paid(conn, plan_id, tenant_id).await? == 0 {
                    bail!(StoreError::InvalidArgument(
                        "Only a free plan is made paid: this plan is paid already".to_owned()
                    ));
                }
                let draft_id = match (plan.draft_version_id, plan.active_version_id) {
                    (Some(draft), _) => draft,
                    (None, Some(active)) => {
                        copy_version_to_draft_tx(conn, active, tenant_id).await?.id
                    }
                    (None, None) => bail!(StoreError::InvalidArgument(
                        "The plan has no version to make paid".to_owned()
                    )),
                };
                PlanVersionRowPatch {
                    id: draft_id,
                    tenant_id,
                    currency: Some(currency.clone()),
                    net_terms: None,
                    tax_inclusive: None,
                    credit_exhausted_rule: None,
                    credit_exhausted_caps: None,
                }
                .update_draft(conn)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

                let activity = Activity::new(
                    ActivityType::EntityUpdated,
                    EntityType::Plan,
                    plan_id.as_uuid(),
                )
                .with_metadata(serde_json::json!({
                    "changes": [
                        { "field": "plan_type", "from": "FREE", "to": "STANDARD" },
                        { "field": "currency", "to": currency },
                    ],
                }));
                self.internal
                    .record_audit_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                    .await?;

                let mut result: PlanWithVersion =
                    PlanRow::get_with_version(conn, draft_id, tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)
                        .map(Into::into)?;
                if let Some(version) = result.version.as_mut() {
                    load_options(conn, version).await?;
                }
                Ok(result)
            }
            .scope_boxed()
        })
        .await
    }

    /// What the plan's subscriptions are for: a resource type, or `None` for the customer.
    pub async fn set_plan_sold_for(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
        resource_type_id: Option<ResourceTypeId>,
    ) -> StoreResult<Plan> {
        let mut conn = self.get_conn().await?;
        set_sold_for(&mut conn, tenant_id, plan_id, resource_type_id).await
    }
}

/// Whether `plan_version_id` bills nothing (`bills_nothing`, R-211): by its content, whatever its
/// type, no positive price, no included credit and no minimum. Every currency rule reads it.
pub(crate) async fn version_bills_nothing_tx(
    conn: &mut PgConn,
    plan_version_id: PlanVersionId,
    tenant_id: TenantId,
) -> StoreResult<bool> {
    // The tenant's version, or not found: none of another tenant reads as billing nothing.
    PlanRow::get_with_version(conn, plan_version_id, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let components = crate::repositories::price_components::price_components_of(
        conn,
        plan_version_id,
        tenant_id,
    )
    .await?;
    let has_minimum = load_plan_minimum(conn, plan_version_id).await?.is_some();
    Ok(meteroid_domain::price_components::bills_nothing(
        &components,
        has_minimum,
    ))
}

/// Refuses a version of a typed Free plan holding a price, a minimum or an add-on (ADR-0028), as
/// written by the caller's transaction: every write path of a version's charges ends here.
pub(crate) async fn ensure_free_unpriced_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_version_id: PlanVersionId,
) -> StoreResult<()> {
    let plan = PlanRow::get_with_version(conn, plan_version_id, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    if plan.plan.plan_type != diesel_models::enums::PlanTypeEnum::Free {
        return Ok(());
    }
    let components = crate::repositories::price_components::price_components_of(
        conn,
        plan_version_id,
        tenant_id,
    )
    .await?;
    let has_minimum = load_plan_minimum(conn, plan_version_id).await?.is_some();
    let has_add_on =
        !diesel_models::plan_version_add_ons::PlanVersionAddOnRow::list_by_plan_version_id(
            conn,
            plan_version_id,
            tenant_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .is_empty();
    meteroid_domain::price_components::refuse_priced_on_free(&components, has_minimum, has_add_on)
        .map_err(Report::new)
}

/// A plan sold for a type is checked against the tenant's types and can't carry across-all
/// rows: customer-wide caps belong on customer-level plans and overrides (§3.5).
pub(crate) async fn set_sold_for(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_id: PlanId,
    resource_type_id: Option<ResourceTypeId>,
) -> StoreResult<Plan> {
    if let Some(type_id) = resource_type_id {
        diesel_models::resources::ResourceTypeRow::find_by_id(conn, tenant_id, type_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let across_all = PlanRow::count_open_customer_level_rows(conn, tenant_id, plan_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        if across_all > 0 {
            bail!(StoreError::InvalidArgument(
                "a plan sold for a resource type can't carry rows across all resources: move \
                 them to a customer-level plan or an override"
                    .to_string()
            ));
        }
    }
    PlanRow::set_sold_for_resource_type(conn, tenant_id, plan_id, resource_type_id)
        .await
        .map(Into::into)
        .map_err(Into::into)
}

/// Convert a FullPlanRow into a FullPlan with prices and products loaded.
async fn convert_full_plan_row(
    conn: &mut PgConn,
    row: FullPlanRow,
    tenant_id: TenantId,
) -> StoreResult<FullPlan> {
    let plan: Plan = row.plan.into();
    let version: PlanVersion = row.version.into();
    let product_family: ProductFamilyOverview = row.product_family.into();

    let mut price_components: Vec<PriceComponent> = row
        .price_components
        .into_iter()
        .map(|v| v.try_into())
        .collect::<StoreResult<Vec<_>>>()?;

    attach_prices(conn, tenant_id, &mut price_components).await?;

    // Extract legacy pricing for v1 components
    let has_v1 = price_components
        .iter()
        .any(|c| c.prices.is_empty() && c.product_id.is_none());

    // For legacy components, we need to read legacy_fee from the raw rows
    // Since FullPlanRow gave us PriceComponentRows that we already converted,
    // we re-read legacy data from the DB for v1 components
    let mut legacy_by_component: HashMap<PriceComponentId, LegacyPricingData> = HashMap::new();
    if has_v1 {
        let v1_ids: Vec<PriceComponentId> = price_components
            .iter()
            .filter(|c| c.prices.is_empty() && c.product_id.is_none())
            .map(|c| c.id)
            .collect();

        if !v1_ids.is_empty() {
            let raw_rows = PriceComponentRow::list_by_plan_version_id(conn, tenant_id, version.id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

            for raw_row in &raw_rows {
                if v1_ids.contains(&raw_row.id)
                    && let Some(legacy_json) = &raw_row.legacy_fee
                {
                    let legacy = extract_legacy_pricing(legacy_json, version.currency.clone())?;
                    legacy_by_component.insert(raw_row.id, legacy);
                }
            }
        }
    }

    // Attach legacy data
    for comp in &mut price_components {
        if let Some(legacy) = legacy_by_component.remove(&comp.id) {
            comp.legacy_pricing = Some(legacy);
        }
    }

    // Load products referenced by components
    let product_ids: Vec<ProductId> = price_components
        .iter()
        .filter_map(|c| c.product_id)
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();

    let products: HashMap<ProductId, Product> = if product_ids.is_empty() {
        HashMap::new()
    } else {
        ProductRow::list_by_ids(conn, &product_ids, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|r| Product::try_from(r).map(|p| (p.id, p)))
            .collect::<Result<HashMap<_, _>, _>>()?
    };

    let entitlement_rows = EntitlementRow::list_by_entity(
        conn,
        tenant_id,
        EntitlementEntityId::PlanVersion(version.id),
    )
    .await
    .map_err(Into::<Report<StoreError>>::into)?;

    let entitlements: Vec<Entitlement> = entitlement_rows
        .into_iter()
        .map(TryInto::try_into)
        .collect::<Result<Vec<_>, _>>()?;

    let mut version = version;
    version.entitlements = entitlements;
    version.minimum = load_plan_minimum(conn, version.id).await?;
    load_options(conn, &mut version).await?;

    Ok(FullPlan {
        plan,
        version,
        price_components,
        product_family,
        products,
    })
}

/// Copies the components of a version into `dst_id` with new ids: the copy of each, by its id.
async fn clone_components(
    conn: &mut PgConn,
    src_components: &[PriceComponentRow],
    dst_id: PlanVersionId,
) -> StoreResult<HashMap<PriceComponentId, PriceComponentId>> {
    let copies: Vec<diesel_models::price_components::PriceComponentRowNew> = src_components
        .iter()
        .map(|c| diesel_models::price_components::PriceComponentRowNew {
            id: PriceComponentId::new(),
            name: c.name.clone(),
            legacy_fee: c.legacy_fee.clone(),
            plan_version_id: dst_id,
            product_id: c.product_id,
            billable_metric_id: c.billable_metric_id,
            fee_structure: c.fee_structure.clone(),
        })
        .collect();
    let copied = src_components
        .iter()
        .zip(&copies)
        .map(|(src, dst)| (src.id, dst.id))
        .collect();
    if !copies.is_empty() {
        PriceComponentRow::insert_batch(conn, copies)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    }
    Ok(copied)
}

/// A version's phase template (R-154) and default term, read before a draft replaces it, with
/// the product and name of each of its charges.
pub(crate) struct CarriedContract {
    phases: Vec<diesel_models::trial_offers::PlanVersionPhaseRow>,
    term: Option<diesel_models::trial_offers::PlanVersionTermRow>,
    charges: Vec<(PriceComponentId, Option<ProductId>, String)>,
    /// Its options by alias, which a draft written again keeps.
    options: Vec<(PlanOptionId, String)>,
}

impl CarriedContract {
    pub(crate) async fn read_tx(
        conn: &mut PgConn,
        tenant_id: TenantId,
        src_id: PlanVersionId,
    ) -> StoreResult<Self> {
        use diesel_models::trial_offers::{PlanVersionPhaseRow, PlanVersionTermRow};
        let phases = PlanVersionPhaseRow::list_for_version(conn, &tenant_id, src_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let term = PlanVersionTermRow::find(conn, tenant_id, src_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let charges = if phases.is_empty() {
            Vec::new()
        } else {
            PriceComponentRow::list_by_plan_version_id(conn, tenant_id, src_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into_iter()
                .map(|row| (row.id, row.product_id, row.name))
                .collect()
        };
        let options = if phases.is_empty() {
            Vec::new()
        } else {
            options_by_version(conn, tenant_id, &[src_id])
                .await?
                .remove(&src_id)
                .unwrap_or_default()
                .into_iter()
                .map(|option| (option.id, option.alias))
                .collect()
        };
        Ok(Self {
            phases,
            term,
            charges,
            options,
        })
    }

    /// Written for the draft `dst_id`: each charge the template names is the draft's of the same
    /// product, told apart by name where the draft bills a product twice; one the draft does not
    /// bill is left out, as a copy leaves it.
    pub(crate) async fn write_tx(
        self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        dst_id: PlanVersionId,
    ) -> StoreResult<()> {
        use diesel_models::trial_offers::PlanVersionTermRow;
        if !self.phases.is_empty() {
            let drafted = PriceComponentRow::list_by_plan_version_id(conn, tenant_id, dst_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
            let mut copied = HashMap::new();
            for (id, product_id, name) in &self.charges {
                let same_product: Vec<&PriceComponentRow> = drafted
                    .iter()
                    .filter(|row| row.product_id.is_some() && row.product_id == *product_id)
                    .collect();
                let found = match same_product.as_slice() {
                    [only] => Some(*only),
                    several => {
                        let named: Vec<_> =
                            several.iter().filter(|row| row.name == *name).collect();
                        match named.as_slice() {
                            [only] => Some(**only),
                            _ => None,
                        }
                    }
                };
                if let Some(row) = found {
                    copied.insert(*id, row.id);
                }
            }
            let drafted_options = options_by_version(conn, tenant_id, &[dst_id])
                .await?
                .remove(&dst_id)
                .unwrap_or_default();
            let options: HashMap<PlanOptionId, PlanOptionId> = self
                .options
                .iter()
                .filter_map(|(id, alias)| {
                    drafted_options
                        .iter()
                        .find(|option| option.alias == *alias)
                        .map(|option| (*id, option.id))
                })
                .collect();
            write_phase_copies(conn, tenant_id, self.phases, dst_id, &copied, &options).await?;
        }
        if let Some(row) = self.term {
            let copy = PlanVersionTermRow {
                plan_version_id: dst_id,
                updated_at: common_clock::now().naive_utc(),
                ..row
            };
            PlanVersionTermRow::replace(conn, tenant_id, dst_id, Some(&copy))
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
        }
        Ok(())
    }
}

/// Copy the phase template (R-154) of `src_id` to `dst_id`, its fees naming the copied components.
async fn clone_plan_phases(
    conn: &mut PgConn,
    tenant_id: TenantId,
    src_id: PlanVersionId,
    dst_id: PlanVersionId,
    copied: &HashMap<PriceComponentId, PriceComponentId>,
    options: &HashMap<PlanOptionId, PlanOptionId>,
) -> StoreResult<()> {
    use diesel_models::trial_offers::PlanVersionPhaseRow;

    let rows = PlanVersionPhaseRow::list_for_version(conn, &tenant_id, src_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    write_phase_copies(conn, tenant_id, rows, dst_id, copied, options).await
}

/// `rows` written as `dst_id`'s template, each fee naming the component `copied` maps its own to
/// and each price by option the option `options` maps its own to; one either maps to none is left
/// out (a price then missing is refused when the version is published).
async fn write_phase_copies(
    conn: &mut PgConn,
    tenant_id: TenantId,
    rows: Vec<diesel_models::trial_offers::PlanVersionPhaseRow>,
    dst_id: PlanVersionId,
    copied: &HashMap<PriceComponentId, PriceComponentId>,
    options: &HashMap<PlanOptionId, PlanOptionId>,
) -> StoreResult<()> {
    use diesel_models::trial_offers::PlanVersionPhaseRow;
    use meteroid_domain::subscription_phases::PhaseTerms;

    if rows.is_empty() {
        return Ok(());
    }
    let serde = |error| StoreError::SerdeError("phase terms".into(), error);
    let now = common_clock::now().naive_utc();
    let mut copies = Vec::with_capacity(rows.len());
    for row in rows {
        let mut terms: PhaseTerms = serde_json::from_value(row.terms).map_err(serde)?;
        terms.components.retain_mut(|component| {
            let Some(plan_component) = component.plan_component else {
                return true;
            };
            component.plan_component = copied.get(&plan_component).copied();
            component
                .cells
                .retain_mut(|cell| match options.get(&cell.option) {
                    Some(option) => {
                        cell.option = *option;
                        true
                    }
                    None => false,
                });
            component.plan_component.is_some()
        });
        copies.push(PlanVersionPhaseRow {
            id: uuid::Uuid::now_v7(),
            tenant_id,
            plan_version_id: dst_id,
            seq: row.seq,
            offset_months: row.offset_months,
            label: row.label,
            terms: serde_json::to_value(&terms).map_err(serde)?,
            created_at: now,
        });
    }
    PlanVersionPhaseRow::replace_for_version(conn, &tenant_id, dst_id, &copies)
        .await
        .map_err(Into::<Report<StoreError>>::into)
}

async fn clone_plan_term(
    conn: &mut PgConn,
    tenant_id: TenantId,
    src_id: PlanVersionId,
    dst_id: PlanVersionId,
) -> StoreResult<()> {
    use diesel_models::trial_offers::PlanVersionTermRow;
    let Some(row) = PlanVersionTermRow::find(conn, tenant_id, src_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
    else {
        return Ok(());
    };
    let copy = PlanVersionTermRow {
        plan_version_id: dst_id,
        updated_at: common_clock::now().naive_utc(),
        ..row
    };
    PlanVersionTermRow::replace(conn, tenant_id, dst_id, Some(&copy))
        .await
        .map_err(Into::<Report<StoreError>>::into)
}

/// Copy `plan_version_minimum` (and its product scope) from `src_id` to `dst_id`. The scope is
/// keyed by product, and products are shared across plan versions, so the product ids carry over
/// unchanged — we just keep the scoped products the destination version still has a component for.
/// If that leaves the scope empty, the minimum is upgraded to `AllComponents` rather than written
/// with an empty list (which would mean "nothing counts"), and a warning is logged for review.
pub(crate) async fn clone_plan_minimum(
    conn: &mut PgConn,
    src_id: PlanVersionId,
    dst_id: PlanVersionId,
    components: &[diesel_models::price_components::PriceComponentRow],
) -> StoreResult<()> {
    use diesel_models::plan_version_adjustments::{
        PlanVersionAdjustmentComponentRow, PlanVersionAdjustmentComponentRowNew,
        PlanVersionAdjustmentRowNew,
    };

    let Some(src_min) = load_plan_minimum(conn, src_id).await? else {
        return Ok(());
    };

    let (includes_all_components, dst_product_ids) = match &src_min.scope {
        meteroid_domain::plan_minimums::MinimumScope::AllComponents => (true, vec![]),
        meteroid_domain::plan_minimums::MinimumScope::Products(ids) => {
            // Keep the scoped products the destination version still has a component for.
            let dst_products: std::collections::HashSet<_> =
                components.iter().filter_map(|c| c.product_id).collect();
            let mapped: Vec<_> = ids
                .iter()
                .copied()
                .filter(|pid| dst_products.contains(pid))
                .collect();
            let dropped = ids.len() - mapped.len();

            if mapped.is_empty() {
                tracing::warn!(
                    src_plan_version_id = %src_id,
                    dst_plan_version_id = %dst_id,
                    dropped,
                    "All scoped products dropped during plan-version clone; \
                     widening minimum scope to AllComponents",
                );
                (true, vec![])
            } else {
                if dropped > 0 {
                    tracing::warn!(
                        src_plan_version_id = %src_id,
                        dst_plan_version_id = %dst_id,
                        dropped,
                        "Some scoped products dropped during plan-version clone",
                    );
                }
                (false, mapped)
            }
        }
    };

    PlanVersionAdjustmentRowNew {
        plan_version_id: dst_id,
        kind: diesel_models::enums::AdjustmentKindEnum::Minimum,
        amount_subunit: src_min.amount_subunit,
        includes_all_components,
    }
    .upsert(conn)
    .await
    .map_err(Into::<Report<StoreError>>::into)?;

    if !includes_all_components {
        let rows: Vec<PlanVersionAdjustmentComponentRowNew> = dst_product_ids
            .into_iter()
            .map(|product_id| PlanVersionAdjustmentComponentRowNew {
                plan_version_id: dst_id,
                kind: diesel_models::enums::AdjustmentKindEnum::Minimum,
                product_id,
            })
            .collect();
        PlanVersionAdjustmentComponentRow::insert_batch(conn, &rows)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    }

    Ok(())
}

impl Store {
    /// Pausing usage once the credit runs out, or invoicing it up to a cap, is enforced live by
    /// the usage controls: without them the API refuses such a rule. Stored rules still bill, and
    /// internal seeding may still write them.
    pub fn ensure_credit_rule_enforceable(
        &self,
        rule: Option<&CreditExhaustedRule>,
    ) -> StoreResult<()> {
        match rule {
            Some(CreditExhaustedRule::Pause | CreditExhaustedRule::InvoiceUpTo { .. })
                if !self.hooks.credit.available() =>
            {
                Err(Report::new(StoreError::InvalidArgument(format!(
                    "{USAGE_CONTROLS_UNAVAILABLE}: usage beyond the credit can only be invoiced"
                ))))
            }
            _ => Ok(()),
        }
    }
}

/// Credits beyond the balance are invoiced at the price's overage price, else at the unit's value
/// in its currency: a price with neither, the version's or an add-on's sold in its currencies, is
/// refused unless its unit pauses at zero under the rule in effect for it (ADR 0011 §3.15).
pub(crate) async fn ensure_rated_beyond_credit(
    conn: &mut PgConn,
    version: &PlanVersionRow,
) -> StoreResult<()> {
    // The units' locks order this read against a feature write or a value change on them.
    diesel_models::query::credit_rules::lock_units_priced_by_version(
        conn,
        version.tenant_id,
        version.id,
    )
    .await?;
    let unpriced = diesel_models::query::credit_rules::UnpricedOverageRow::of_version(
        conn,
        version.tenant_id,
        version.id,
    )
    .await?;
    match unpriced.first() {
        Some(first) => Err(crate::repositories::credit_overage::unpriced_overage(first)),
        None => Ok(()),
    }
}

/// Refuses a version whose pack pays for a product none of its usage charges, nor its add-ons',
/// bills: credit pays usage only, so that credit could never be spent.
pub(crate) async fn ensure_packs_pay_billed_products(
    conn: &mut PgConn,
    version: &PlanVersionRow,
) -> StoreResult<()> {
    use meteroid_domain::prices::{FeeStructure, Pricing};
    use std::collections::HashSet;
    let components = crate::repositories::price_components::price_components_of(
        conn,
        version.id,
        version.tenant_id,
    )
    .await?;
    let named: Vec<(String, common_domain::ids::ProductId)> = components
        .iter()
        .flat_map(|component| {
            component
                .prices
                .iter()
                .flat_map(move |price| match &price.pricing {
                    Pricing::Credit { pays_for, .. } => pays_for
                        .iter()
                        .map(|id| (component.name.clone(), *id))
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                })
        })
        .collect();
    if named.is_empty() {
        return Ok(());
    }
    let metered = |structure: Option<&FeeStructure>| {
        matches!(
            structure,
            Some(FeeStructure::Usage { .. } | FeeStructure::Capacity { .. })
        )
    };
    let mut billed: HashSet<common_domain::ids::ProductId> = components
        .iter()
        .filter(|component| metered(component.structure()))
        .filter_map(|component| component.product_id)
        .collect();
    let offered: Vec<_> =
        diesel_models::plan_version_add_ons::PlanVersionAddOnRow::list_by_plan_version_id(
            conn,
            version.id,
            version.tenant_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .map(|row| row.add_on_id)
        .collect();
    let add_ons = diesel_models::add_ons::AddOnRow::list_by_ids(conn, &offered, &version.tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    for add_on in add_ons {
        let structure = serde_json::from_value::<FeeStructure>(add_on.fee_structure).ok();
        if metered(structure.as_ref()) {
            billed.insert(add_on.product_id);
        }
    }
    match named
        .into_iter()
        .find(|(_, product)| !billed.contains(product))
    {
        Some((pack, product)) => Err(Report::new(StoreError::InvalidArgument(format!(
            "'{pack}' pays for product {product}, which no usage charge of this plan or its \
             add-ons bills: its credit could never be spent"
        )))),
        None => Ok(()),
    }
}

pub(crate) async fn load_plan_minimum(
    conn: &mut PgConn,
    plan_version_id: PlanVersionId,
) -> StoreResult<Option<meteroid_domain::plan_minimums::PlanMinimum>> {
    use diesel_models::plan_version_adjustments::{
        PlanVersionAdjustmentComponentRow, PlanVersionAdjustmentRow,
    };

    let Some(row) = PlanVersionAdjustmentRow::find_by_plan_version_id(conn, &plan_version_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
    else {
        return Ok(None);
    };

    let components = if row.includes_all_components {
        vec![]
    } else {
        PlanVersionAdjustmentComponentRow::list_by_plan_version_id(conn, &plan_version_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
    };

    Ok(Some(
        meteroid_domain::plan_minimums::PlanMinimum::from_rows(row, components),
    ))
}

#[async_trait::async_trait]
impl PlansInterface for Store {
    async fn insert_plan(&self, actor: Actor, full_plan: FullPlanNew) -> StoreResult<FullPlan> {
        let mut conn = self.get_conn().await?;
        let plan = self
            .insert_plan_with(&mut conn, actor.clone(), full_plan)
            .await?;
        self.announce_plan_created(actor, &plan).await;
        Ok(plan)
    }

    async fn announce_plan_created(&self, actor: Actor, plan: &FullPlan) {
        let _ = self
            .eventbus
            .publish(Event::plan_created_draft(
                actor,
                plan.version.id,
                plan.plan.tenant_id,
            ))
            .await;
    }

    async fn insert_plan_with(
        &self,
        conn: &mut PgConn,
        actor: Actor,
        full_plan: FullPlanNew,
    ) -> StoreResult<FullPlan> {
        let FullPlanNew {
            plan,
            version,
            price_components,
        } = full_plan;
        let version_entitlements = version.entitlements.clone();
        let trial = version.trial.clone();
        let sold_for = plan.sold_for_resource_type_id;

        let product_family_row =
            ProductFamilyRow::find_by_id(conn, plan.product_family_id, plan.tenant_id)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?;
        crate::repositories::product_families::ensure_family_live(&product_family_row)?;
        let product_family: ProductFamilyOverview = product_family_row.into();

        let tenant = TenantRow::find_by_id(conn, plan.tenant_id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;

        let res = self
            .transaction_with(conn, |conn| {
                let actor = &actor;
                async move {
                    let plan_to_insert: PlanRowNew = plan.into_raw(product_family.id);
                    let inserted: Plan = plan_to_insert
                        .insert(conn)
                        .await
                        .map(Into::into)
                        .map_err(Into::<Report<StoreError>>::into)?;
                    if sold_for.is_some() {
                        set_sold_for(conn, inserted.tenant_id, inserted.id, sold_for).await?;
                    }
                    if let Some(Some(terms)) = trial {
                        crate::services::trials::catalog::set_plan_trial_tx(
                            &self.internal,
                            conn,
                            actor,
                            inserted.tenant_id,
                            inserted.id,
                            Some(terms),
                        )
                        .await?;
                    }

                    let plan_version_to_insert: PlanVersionRowNew = PlanVersionNew {
                        tenant_id: inserted.tenant_id,
                        internal: version,
                        plan_id: inserted.id,
                        version: 1,
                    }
                    // TODO parameter
                    .into_raw(tenant.reporting_currency);

                    let mut inserted_plan_version_new: PlanVersion = plan_version_to_insert
                        .insert(conn)
                        .await
                        .map(Into::into)
                        .map_err(Into::<Report<StoreError>>::into)?;

                    let (active_version_id, draft_version_id) =
                        if inserted_plan_version_new.is_draft_version {
                            (None, Some(Some(inserted_plan_version_new.id)))
                        } else {
                            (Some(Some(inserted_plan_version_new.id)), None)
                        };

                    let updated: Plan = PlanRowPatch {
                        id: inserted.id,
                        tenant_id: inserted.tenant_id,
                        name: None,
                        description: None,
                        active_version_id,
                        draft_version_id,
                        self_service_rank: None,
                        issues_license: None,
                    }
                    .update(conn)
                    .await
                    .map(Into::into)
                    .map_err(Into::<Report<StoreError>>::into)?;

                    // Insert price components via resolve_component_internal
                    let mut all_inserted_components = Vec::new();
                    let mut linked = Vec::new();

                    for p in &price_components {
                        let charge = resolve_component_internal(
                            conn,
                            p,
                            inserted.tenant_id,
                            product_family.id,
                            &inserted_plan_version_new.currency,
                            true,
                        )
                        .await?;
                        let price_ids = charge.price_ids;

                        let row_new: diesel_models::price_components::PriceComponentRowNew =
                            PriceComponentNew {
                                plan_version_id: inserted_plan_version_new.id,
                                name: p.name.clone(),
                                product_id: Some(charge.product_id),
                                fee_structure: charge.fee_structure,
                            }
                            .try_into()?;

                        let inserted_row = PriceComponentRow::insert(conn, row_new)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;

                        linked.push((inserted_row.id, price_ids));

                        let comp: meteroid_domain::PriceComponent = inserted_row.try_into()?;
                        all_inserted_components.push(comp);
                    }
                    let options = insert_options_and_links(
                        conn,
                        inserted.tenant_id,
                        inserted_plan_version_new.id,
                        &linked,
                    )
                    .await?;
                    inserted_plan_version_new.options = options.clone();
                    ensure_free_unpriced_tx(conn, inserted.tenant_id, inserted_plan_version_new.id)
                        .await?;

                    let inserted_price_components = all_inserted_components;
                    if !inserted_plan_version_new.is_draft_version {
                        PlanVersionRow::settle_credit_exhausted_rule(
                            conn,
                            inserted.tenant_id,
                            inserted_plan_version_new.id,
                            self.hooks.credit.available(),
                        )
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                        let row = PlanVersionRow::find_by_id_and_tenant_id(
                            conn,
                            inserted_plan_version_new.id,
                            inserted.tenant_id,
                        )
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                        ensure_rated_beyond_credit(conn, &row).await?;
                        ensure_packs_pay_billed_products(conn, &row).await?;
                        crate::services::plan_phases::ensure_template_fits_prices_tx(
                            conn,
                            row.tenant_id,
                            row.id,
                        )
                        .await?;
                        inserted_plan_version_new = row.into();
                        inserted_plan_version_new.options = options;
                    }

                    if !version_entitlements.is_empty() {
                        inserted_plan_version_new.entitlements = insert_entitlement_specs(
                            conn,
                            version_entitlements,
                            common_domain::ids::EntitlementEntityId::PlanVersion(
                                inserted_plan_version_new.id,
                            ),
                            inserted.tenant_id,
                        )
                        .await?;
                    }

                    // Emit outbox event for webhooks
                    let plan_event = meteroid_domain::outbox_event::PlanEvent::new(
                        updated.id,
                        inserted_plan_version_new.id,
                        updated.tenant_id,
                        updated.name.clone(),
                        updated.description.clone(),
                        updated.plan_type.clone(),
                        updated.status.clone(),
                        inserted_plan_version_new.currency.clone(),
                        inserted_plan_version_new.version,
                        updated.created_at,
                    );
                    self.internal
                        .record_outbox_batch_tx(
                            conn,
                            updated.tenant_id,
                            actor,
                            vec![meteroid_domain::outbox_event::OutboxEvent::plan_created(
                                plan_event,
                            )],
                        )
                        .await?;

                    Ok(FullPlan {
                        price_components: inserted_price_components,
                        plan: updated,
                        version: inserted_plan_version_new,
                        product_family,
                        products: HashMap::new(),
                    })
                }
                .scope_boxed()
            })
            .await?;

        Ok(res)
    }

    async fn get_plan(
        &self,
        id: PlanId,
        auth_tenant_id: TenantId,
        version_filter: PlanVersionFilter,
    ) -> StoreResult<PlanWithVersion> {
        let mut conn = self.get_conn().await?;

        let mut plan: PlanWithVersion =
            PlanRow::get_with_version_by_id(&mut conn, id, auth_tenant_id, version_filter.into())
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into();

        if let Some(version) = plan.version.as_mut() {
            version.minimum = load_plan_minimum(&mut conn, version.id).await?;
            load_options(&mut conn, version).await?;
        }

        Ok(plan)
    }

    async fn get_plan_by_version_id_with_conn(
        &self,
        conn: &mut PgConn,
        id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanWithVersion> {
        let mut plan: PlanWithVersion =
            PlanRow::get_with_version_by_version_id(conn, id, auth_tenant_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into();

        if let Some(version) = plan.version.as_mut() {
            version.minimum = load_plan_minimum(conn, version.id).await?;
            load_options(conn, version).await?;
        }

        Ok(plan)
    }

    async fn plan_trial(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
    ) -> StoreResult<Option<meteroid_domain::trials::PlanTrial>> {
        let mut conn = self.get_conn().await?;
        Ok(
            crate::services::trials::catalog::plan_trials_tx(&mut conn, tenant_id, &[plan_id])
                .await?
                .remove(&plan_id),
        )
    }

    async fn get_plan_overview(
        &self,
        id: PlanId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanOverview> {
        let mut conn = self.get_conn().await?;

        let mut overview: PlanOverview = PlanRow::get_overview_by_id(&mut conn, id, auth_tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into();
        let plans = std::slice::from_mut(&mut overview);
        fill_offers(&mut conn, auth_tenant_id, plans).await?;
        fill_subscription_counts(&mut conn, auth_tenant_id, plans).await?;
        Ok(overview)
    }

    async fn get_full_plan(
        &self,
        id: PlanId,
        auth_tenant_id: TenantId,
        version_filter: PlanVersionFilter,
    ) -> StoreResult<FullPlan> {
        let mut conn = self.get_conn().await?;

        let row = FullPlanRow::get_by_id(&mut conn, id, auth_tenant_id, version_filter.into())
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        convert_full_plan_row(&mut conn, row, auth_tenant_id).await
    }

    async fn list_plans_after(
        &self,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        status: Option<Vec<PlanStatusEnum>>,
        after: Option<PlanId>,
        newest_first: bool,
        limit: usize,
    ) -> StoreResult<Vec<PlanOverview>> {
        let mut conn = self.get_conn().await?;
        Ok(PlanRowOverview::list_page(
            &mut conn,
            tenant_id,
            product_family_id,
            status.map(|statuses| statuses.into_iter().map(Into::into).collect()),
            after,
            newest_first,
            i64::try_from(limit).unwrap_or(i64::MAX),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .map(Into::into)
        .collect())
    }

    async fn list_plans(
        &self,
        auth_tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        filters: PlanFilters,
        pagination: PaginationRequest,
        order_by: Option<String>,
    ) -> StoreResult<PaginatedVec<PlanOverview>> {
        let mut conn = self.get_conn().await?;
        // A plan billing nothing is sold in every currency (R-211).
        let free_versions = if filters.filter_currency.is_some() {
            crate::repositories::pricing_pages::free_active_versions_tx(&mut conn, auth_tenant_id)
                .await?
        } else {
            vec![]
        };

        let rows = PlanRowOverview::list(
            &mut conn,
            auth_tenant_id,
            product_family_id,
            filters.into(),
            pagination.into(),
            order_by.as_deref(),
            &free_versions,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        let mut items: Vec<PlanOverview> = rows.items.into_iter().map(Into::into).collect();
        fill_offers(&mut conn, auth_tenant_id, &mut items).await?;
        fill_subscription_counts(&mut conn, auth_tenant_id, &mut items).await?;
        fill_mrr(self, &mut conn, auth_tenant_id, &mut items).await?;

        Ok(PaginatedVec {
            items,
            total_pages: rows.total_pages,
            total_results: rows.total_results,
            total_is_lower_bound: rows.total_is_lower_bound,
        })
    }

    async fn list_full_plans(
        &self,
        auth_tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        filters: PlanFilters,
        pagination: PaginationRequest,
        order_by: Option<String>,
    ) -> StoreResult<PaginatedVec<FullPlan>> {
        let mut conn = self.get_conn().await?;
        // A plan billing nothing is sold in every currency (R-211).
        let free_versions = if filters.filter_currency.is_some() {
            crate::repositories::pricing_pages::free_active_versions_tx(&mut conn, auth_tenant_id)
                .await?
        } else {
            vec![]
        };

        let rows = FullPlanRow::list(
            &mut conn,
            auth_tenant_id,
            product_family_id,
            filters.into(),
            pagination.into(),
            order_by.as_deref(),
            &free_versions,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        let mut items = Vec::new();
        for row in rows.items {
            items.push(convert_full_plan_row(&mut conn, row, auth_tenant_id).await?);
        }

        Ok(PaginatedVec {
            items,
            total_pages: rows.total_pages,
            total_results: rows.total_results,
            total_is_lower_bound: rows.total_is_lower_bound,
        })
    }

    async fn get_plan_version_by_id(
        &self,
        id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanVersion> {
        let mut conn = self.get_conn().await?;
        let mut version: PlanVersion =
            PlanVersionRow::find_by_id_and_tenant_id(&mut conn, id, auth_tenant_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into();
        load_options(&mut conn, &mut version).await?;
        Ok(version)
    }

    async fn resolve_published_version_id(
        &self,
        plan_id: PlanId,
        plan_version: Option<i32>,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanVersionId> {
        let mut conn = self.get_conn().await?;
        PlanVersionRow::resolve_published_version_id(
            &mut conn,
            plan_id,
            plan_version,
            auth_tenant_id,
        )
        .await
        .map_err(Into::into)
    }

    async fn list_plan_versions(
        &self,
        plan_id: PlanId,
        auth_tenant_id: TenantId,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<PlanVersion>> {
        let mut conn = self.get_conn().await?;

        let rows = PlanVersionRow::list_by_plan_id_and_tenant_id(
            &mut conn,
            plan_id,
            auth_tenant_id,
            pagination.into(),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        let res: PaginatedVec<PlanVersion> = PaginatedVec {
            items: rows.items.into_iter().map(Into::into).collect(),
            total_pages: rows.total_pages,
            total_results: rows.total_results,
            total_is_lower_bound: rows.total_is_lower_bound,
        };

        Ok(res)
    }

    async fn copy_plan_version_to_draft(
        &self,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanVersion> {
        self.transaction(|conn| {
            async move { copy_version_to_draft_tx(conn, plan_version_id, auth_tenant_id).await }
                .scope_boxed()
        })
        .await
    }

    async fn publish_plan_version(
        &self,
        actor: Actor,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<PlanVersion> {
        let res: PlanVersion = self
            .transaction_bumping_tenant(auth_tenant_id, |conn| {
                let actor = &actor;
                async move {
                    // TODO validations
                    // - all components on committed must have values for all periods
                    PlanVersionRow::settle_credit_exhausted_rule(
                        conn,
                        auth_tenant_id,
                        plan_version_id,
                        self.hooks.credit.available(),
                    )
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                    let published = PlanVersionRow::publish(conn, plan_version_id, auth_tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    ensure_free_unpriced_tx(conn, auth_tenant_id, published.id).await?;
                    ensure_rated_beyond_credit(conn, &published).await?;
                    ensure_packs_pay_billed_products(conn, &published).await?;
                    crate::services::plan_phases::ensure_template_fits_prices_tx(
                        conn,
                        published.tenant_id,
                        published.id,
                    )
                    .await?;

                    PlanRow::activate(conn, published.plan_id, auth_tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;

                    let plan: Plan = PlanRowPatch {
                        id: published.plan_id,
                        tenant_id: published.tenant_id,
                        name: None,
                        description: None,
                        active_version_id: Some(Some(published.id)),
                        draft_version_id: Some(None),
                        self_service_rank: None,
                        issues_license: None,
                    }
                    .update(conn)
                    .await
                    .map(Into::into)
                    .map_err(Into::<Report<StoreError>>::into)?;

                    let mut version: PlanVersion = published.into();
                    load_options(conn, &mut version).await?;

                    // Emit plan.published webhook inside transaction
                    let plan_event = meteroid_domain::outbox_event::PlanEvent::new(
                        plan.id,
                        version.id,
                        auth_tenant_id,
                        plan.name.clone(),
                        plan.description.clone(),
                        plan.plan_type.clone(),
                        PlanStatusEnum::Active,
                        version.currency.clone(),
                        version.version,
                        plan.created_at,
                    );
                    self.internal
                        .record_outbox_batch_tx(
                            conn,
                            auth_tenant_id,
                            actor,
                            vec![meteroid_domain::outbox_event::OutboxEvent::plan_published(
                                plan_event,
                            )],
                        )
                        .await?;

                    Ok(version)
                }
                .scope_boxed()
            })
            .await?;

        let _ = self
            .eventbus
            .publish(Event::plan_published_version(
                actor,
                plan_version_id,
                auth_tenant_id,
            ))
            .await;

        Ok(res)
    }

    async fn discard_draft_plan_version(
        &self,
        actor: Actor,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()> {
        self.transaction(|conn| {
            let actor = &actor;
            async move {
                let original =
                    PlanVersionRow::find_by_id_and_tenant_id(conn, plan_version_id, auth_tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;

                let plan_id = original.plan_id;

                PlanRowPatch {
                    id: plan_id,
                    tenant_id: original.tenant_id,
                    name: None,
                    description: None,
                    active_version_id: None,
                    draft_version_id: Some(None),
                    self_service_rank: None,
                    issues_license: None,
                }
                .update(conn)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

                // The add-ons it offers do not cascade (price components do); a published
                // version's are never touched.
                if original.is_draft_version {
                    diesel_models::plan_version_add_ons::PlanVersionAddOnRow::delete_all_of_version(
                        conn,
                        plan_version_id,
                        auth_tenant_id,
                    )
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                }
                // Rows name their owner without a key: a draft's go with it.
                if original.is_draft_version {
                    EntitlementRow::delete_all_of_owner(
                        conn,
                        auth_tenant_id,
                        EntitlementEntityId::PlanVersion(plan_version_id),
                    )
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                }

                PlanVersionRow::delete_draft(conn, plan_version_id, auth_tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

                // only deletes if no versions left
                let plan_deleted = PlanRow::delete(conn, plan_id, auth_tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                if plan_deleted > 0 {
                    EntitlementRow::delete_all_of_owner(
                        conn,
                        auth_tenant_id,
                        EntitlementEntityId::Plan(plan_id),
                    )
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                }

                let activity = Activity::new(
                    ActivityType::PlanDraftDiscarded,
                    EntityType::Plan,
                    plan_id.as_uuid(),
                )
                .with_metadata(serde_json::json!({
                    "plan_version_id": plan_version_id.to_string(),
                }));
                self.internal
                    .record_audit_tx(conn, auth_tenant_id, actor, AuditInput::Activity(activity))
                    .await
            }
            .scope_boxed()
        })
        .await?;

        let _ = self
            .eventbus
            .publish(Event::plan_discarded_version(
                actor,
                plan_version_id,
                auth_tenant_id,
            ))
            .await;

        Ok(())
    }

    async fn patch_published_plan(
        &self,
        actor: Actor,
        patch: PlanPatch,
    ) -> StoreResult<PlanOverview> {
        let patch: PlanRowPatch = patch.into();

        self.transaction(|conn| {
            let actor = &actor;
            let patch = &patch;
            async move {
                // Snapshot before the update so the entity.updated audit row records only
                // fields whose value actually changes — the plan form submits every field.
                let before: PlanOverview =
                    PlanRow::get_overview_by_id(conn, patch.id, patch.tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)
                        .map(Into::into)?;

                let plan = patch
                    .update(conn)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

                let mut overview: PlanOverview =
                    PlanRow::get_overview_by_id(conn, plan.id, plan.tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)
                        .map(Into::into)?;
                let plans = std::slice::from_mut(&mut overview);
                fill_offers(conn, plan.tenant_id, plans).await?;
                fill_subscription_counts(conn, plan.tenant_id, plans).await?;

                let mut changed: Vec<&'static str> = Vec::new();
                if before.name != overview.name {
                    changed.push("name");
                }
                if before.description != overview.description {
                    changed.push("description");
                }
                if before.self_service_rank != overview.self_service_rank {
                    changed.push("self_service_rank");
                }
                if before.issues_license != overview.issues_license {
                    changed.push("issues_license");
                }

                if !changed.is_empty() {
                    let activity = Activity::new(
                        ActivityType::EntityUpdated,
                        EntityType::Plan,
                        plan.id.as_uuid(),
                    )
                    .with_metadata(serde_json::json!({
                        "changes": changed
                            .iter()
                            .map(|f| serde_json::json!({ "field": f }))
                            .collect::<Vec<_>>(),
                    }));
                    self.internal
                        .record_audit_tx(
                            conn,
                            plan.tenant_id,
                            actor,
                            AuditInput::Activity(activity),
                        )
                        .await?;
                }

                Ok(overview)
            }
            .scope_boxed()
        })
        .await
    }

    async fn patch_draft_plan(
        &self,
        actor: Actor,
        patch: PlanAndVersionPatch,
    ) -> StoreResult<PlanWithVersion> {
        let tenant_for_audit = patch.version.tenant_id;

        self.transaction(|conn| {
            let actor = &actor;
            async move {
                let mut patch_version: PlanVersionRowPatch = patch.version.into();
                // A free plan has no currency (ADR-0028): its column keeps the one it was given.
                if PlanRow::get_with_version(conn, patch_version.id, patch_version.tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?
                    .plan
                    .plan_type
                    == diesel_models::enums::PlanTypeEnum::Free
                {
                    patch_version.currency = None;
                }

                let patched_version = patch_version
                    .update_draft(conn)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

                let patch_plan: PlanRowPatch = PlanPatch {
                    id: patched_version.plan_id,
                    tenant_id: patched_version.tenant_id,
                    name: patch.name,
                    description: patch.description,
                    active_version_id: None,
                    self_service_rank: None,
                    issues_license: None,
                }
                .into();

                patch_plan
                    .update(conn)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

                let mut result: PlanWithVersion =
                    PlanRow::get_with_version(conn, patched_version.id, patched_version.tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)
                        .map(Into::into)?;
                if let Some(version) = result.version.as_mut() {
                    load_options(conn, version).await?;
                }

                let activity = Activity::new(
                    ActivityType::EntityUpdated,
                    EntityType::Plan,
                    patched_version.plan_id.as_uuid(),
                );
                self.internal
                    .record_audit_tx(
                        conn,
                        tenant_for_audit,
                        actor,
                        AuditInput::Activity(activity),
                    )
                    .await?;

                Ok(result)
            }
            .scope_boxed()
        })
        .await
    }

    async fn archive_plan(
        &self,
        actor: Actor,
        id: PlanId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        self.archive_plan_with(&mut conn, actor, id, auth_tenant_id)
            .await
    }

    async fn archive_plan_with(
        &self,
        conn: &mut PgConn,
        actor: Actor,
        id: PlanId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()> {
        // Fetch plan overview BEFORE archiving to get full data
        let plan_overview: PlanOverview = PlanRow::get_overview_by_id(conn, id, auth_tenant_id)
            .await
            .map(Into::into)
            .map_err(Into::<Report<StoreError>>::into)?;

        // Resolve the best available version (active preferred, then draft)
        let version_info: Option<PlanVersion> = if let Some(ref v) = plan_overview.active_version {
            let pv = PlanVersionRow::find_by_id_and_tenant_id(conn, v.id, auth_tenant_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
            Some(pv.into())
        } else if plan_overview.has_draft_version {
            PlanRow::get_with_version_by_id(
                conn,
                id,
                auth_tenant_id,
                diesel_models::plan_versions::PlanVersionFilter::Draft,
            )
            .await
            .ok()
            .and_then(|pw| {
                let pwv: PlanWithVersion = pw.into();
                pwv.version
            })
        } else {
            None
        };

        self.transaction_with(conn, |conn| {
            let actor = &actor;
            async move {
                PlanRow::archive(conn, id, auth_tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

                // Only emit webhook if we have complete version data
                if let Some(version) = version_info {
                    let plan_event = meteroid_domain::outbox_event::PlanEvent::new(
                        id,
                        version.id,
                        auth_tenant_id,
                        plan_overview.name.clone(),
                        plan_overview.description.clone(),
                        plan_overview.plan_type.clone(),
                        PlanStatusEnum::Archived,
                        version.currency,
                        version.version,
                        plan_overview.created_at,
                    );
                    self.internal
                        .record_outbox_batch_tx(
                            conn,
                            auth_tenant_id,
                            actor,
                            vec![meteroid_domain::outbox_event::OutboxEvent::plan_archived(
                                plan_event,
                            )],
                        )
                        .await?;
                } else {
                    log::warn!(
                        "Plan {} archived without webhook: no version data available",
                        id
                    );
                }

                Ok(())
            }
            .scope_boxed()
        })
        .await
    }

    async fn unarchive_plan(&self, id: PlanId, auth_tenant_id: TenantId) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        self.unarchive_plan_with(&mut conn, id, auth_tenant_id)
            .await
    }

    async fn unarchive_plan_with(
        &self,
        conn: &mut PgConn,
        id: PlanId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()> {
        PlanRow::unarchive(conn, id, auth_tenant_id)
            .await
            .map_err(Into::into)
    }

    async fn set_self_serve_ladder(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        plan_ids: Vec<PlanId>,
        expected: Option<Vec<PlanId>>,
    ) -> StoreResult<()> {
        let mut seen = std::collections::HashSet::new();
        if let Some(duplicate) = plan_ids.iter().find(|id| !seen.insert(**id)) {
            return Err(Report::new(StoreError::InvalidArgument(format!(
                "Plan {duplicate} is listed twice on the ladder"
            ))));
        }

        self.transaction(|conn| {
            let actor = &actor;
            let plan_ids = &plan_ids;
            let expected = &expected;
            async move {
                let family = PlanRow::lock_by_product_family(conn, product_family_id, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

                if let Some(expected) = expected
                    && current_ladder(&family) != *expected
                {
                    return Err(Report::new(StoreError::Conflict(
                        "The storefront changed meanwhile: review it and try again".to_string(),
                    )));
                }

                for plan_id in plan_ids {
                    let Some(plan) = family.iter().find(|p| p.id == *plan_id) else {
                        return Err(Report::new(StoreError::InvalidArgument(format!(
                            "Plan {plan_id} is not in this product line"
                        ))));
                    };
                    if matches!(plan.status, diesel_models::enums::PlanStatusEnum::Archived) {
                        return Err(Report::new(StoreError::InvalidArgument(format!(
                            "{} is archived and cannot be on the ladder",
                            plan.name
                        ))));
                    }
                    // The portal never offers custom plans: a rank on one would be invisible.
                    if matches!(plan.plan_type, diesel_models::enums::PlanTypeEnum::Custom) {
                        return Err(Report::new(StoreError::InvalidArgument(format!(
                            "{} is a custom plan and cannot be on the ladder",
                            plan.name
                        ))));
                    }
                }

                PlanRow::set_self_service_ranks(conn, product_family_id, tenant_id, plan_ids)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

                for plan in &family {
                    let rank = plan_ids
                        .iter()
                        .position(|id| *id == plan.id)
                        .map(|index| index as i32 + 1);
                    if rank == plan.self_service_rank {
                        continue;
                    }
                    let activity = Activity::new(
                        ActivityType::EntityUpdated,
                        EntityType::Plan,
                        plan.id.as_uuid(),
                    )
                    .with_metadata(serde_json::json!({
                        "changes": [{ "field": "self_service_rank" }],
                    }));
                    self.internal
                        .record_audit_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                        .await?;
                }

                Ok(())
            }
            .scope_boxed()
        })
        .await
    }

    async fn list_self_service_plans(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        currency: Option<&str>,
        exclude_plan_id: PlanId,
        with_sales_led: bool,
    ) -> StoreResult<Vec<SelfServicePlan>> {
        let mut conn = self.get_conn().await?;
        let free_versions = if currency.is_some() {
            crate::repositories::pricing_pages::free_active_versions_tx(&mut conn, tenant_id)
                .await?
        } else {
            vec![]
        };

        let rows = SelfServicePlanRow::list_self_service_plans(
            &mut conn,
            tenant_id,
            product_family_id,
            currency,
            exclude_plan_id,
            with_sales_led,
            &free_versions,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        Ok(rows
            .into_iter()
            .map(|r| SelfServicePlan {
                plan_id: r.plan_id,
                plan_name: r.plan_name,
                description: r.description,
                plan_version_id: r.plan_version_id,
                self_service_rank: r.self_service_rank,
            })
            .collect())
    }

    async fn list_published_versions_by_plan_ids(
        &self,
        plan_ids: Vec<PlanId>,
        auth_tenant_id: TenantId,
    ) -> StoreResult<Vec<PlanVersion>> {
        let mut conn = self.get_conn().await?;
        PlanVersionRow::list_published_by_plan_ids(&mut conn, &plan_ids, auth_tenant_id)
            .await
            .map(|rows| rows.into_iter().map(Into::into).collect())
            .map_err(Into::into)
    }

    #[allow(clippy::too_many_arguments)]
    async fn replace_plan_version(
        &self,
        typed_actor: Actor,
        plan_id: PlanId,
        tenant_id: TenantId,
        name: String,
        description: Option<String>,
        version: meteroid_domain::PlanVersionNewInternal,
        price_components: Vec<meteroid_domain::price_components::PriceComponentNewInternal>,
        add_on_attachments: Vec<meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew>,
        publish: bool,
        minimum: Option<meteroid_domain::plan_minimums::ReplacePlanMinimumInput>,
    ) -> StoreResult<FullPlan> {
        let mut conn = self.get_conn().await?;
        let version_entitlements = version.entitlements.clone();
        let trial = version.trial.clone();

        // Load plan metadata (version-agnostic) to get draft_version_id and product_family_id
        let plan_overview: PlanOverview =
            PlanRow::get_overview_by_id(&mut conn, plan_id, tenant_id)
                .await
                .map(Into::into)
                .map_err(Into::<Report<StoreError>>::into)?;

        let existing_draft_version_id = if plan_overview.has_draft_version {
            // We need the actual draft version ID. The overview doesn't expose it directly,
            // so fetch the plan with draft filter to get it.

            PlanRow::get_with_version_by_id(
                &mut conn,
                plan_id,
                tenant_id,
                diesel_models::plan_versions::PlanVersionFilter::Draft,
            )
            .await
            .ok()
            .and_then(|pw| {
                let pwv: PlanWithVersion = pw.into();
                pwv.version.map(|v| v.id)
            })
        } else {
            None
        };

        let product_family_id = plan_overview.product_family_id;

        let product_family: ProductFamilyOverview =
            ProductFamilyRow::find_by_id(&mut conn, product_family_id, tenant_id)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?
                .into();

        let tenant = TenantRow::find_by_id(&mut conn, tenant_id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;

        drop(conn);

        let res = self
            .transaction_bumping_tenants(|conn| {
                let typed_actor = &typed_actor;
                async move {
                    if let Some(terms) = trial {
                        crate::services::trials::catalog::set_plan_trial_tx(
                            &self.internal,
                            conn,
                            typed_actor,
                            tenant_id,
                            plan_id,
                            terms,
                        )
                        .await?;
                    }
                    // Update plan name/description
                    PlanRowPatch {
                        id: plan_id,
                        tenant_id,
                        name: Some(name),
                        description: Some(description),
                        active_version_id: None,
                        draft_version_id: None,
                        self_service_rank: None,
                        issues_license: None,
                    }
                    .update(conn)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

                    // Discard existing draft if any
                    if let Some(draft_id) = existing_draft_version_id {
                        PlanRowPatch {
                            id: plan_id,
                            tenant_id,
                            name: None,
                            description: None,
                            active_version_id: None,
                            draft_version_id: Some(None),
                            self_service_rank: None,
                            issues_license: None,
                        }
                        .update(conn)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;

                        EntitlementRow::delete_all_of_owner(
                            conn,
                            tenant_id,
                            EntitlementEntityId::PlanVersion(draft_id),
                        )
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                        PlanVersionRow::delete_draft(conn, draft_id, tenant_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                    }

                    // Determine next version number
                    let next_version =
                        PlanVersionRow::next_version_number(conn, plan_id, tenant_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;

                    let new_version = PlanVersionNew {
                        plan_id,
                        version: next_version,
                        tenant_id,
                        internal: version,
                    }
                    .into_raw(tenant.reporting_currency);

                    let inserted_version: PlanVersion = new_version
                        .insert(conn)
                        .await
                        .map(Into::into)
                        .map_err(Into::<Report<StoreError>>::into)?;

                    // Insert price components, capturing name → id mapping for the minimum.
                    // name -> product_id: the minimum scope is keyed by product, and component
                    // names are unique within a plan version, so this also serves the dup check.
                    let mut inserted_components_by_name: std::collections::HashMap<
                        String,
                        common_domain::ids::ProductId,
                    > = std::collections::HashMap::new();
                    let mut linked = Vec::new();
                    for p in &price_components {
                        let charge = resolve_component_internal(
                            conn,
                            p,
                            tenant_id,
                            product_family.id,
                            &inserted_version.currency,
                            true,
                        )
                        .await?;
                        let (product_id, price_ids) = (charge.product_id, charge.price_ids);

                        let row_new: diesel_models::price_components::PriceComponentRowNew =
                            PriceComponentNew {
                                plan_version_id: inserted_version.id,
                                name: p.name.clone(),
                                product_id: Some(product_id),
                                fee_structure: charge.fee_structure,
                            }
                            .try_into()?;

                        let inserted_row = PriceComponentRow::insert(conn, row_new)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;

                        if inserted_components_by_name
                            .insert(p.name.clone(), product_id)
                            .is_some()
                        {
                            return Err(Report::new(StoreError::InvalidArgument(format!(
                                "Duplicate price component name '{}' — names must be unique \
                                 within a plan version",
                                p.name
                            ))));
                        }

                        linked.push((inserted_row.id, price_ids));
                    }

                    insert_options_and_links(conn, tenant_id, inserted_version.id, &linked).await?;

                    // Persist plan-level minimum commitment if requested.
                    if let Some(min_input) = minimum.as_ref() {
                        use meteroid_domain::plan_minimums::{
                            PlanMinimumNew, ReplacePlanMinimumScope,
                        };

                        if min_input.amount_subunit <= 0 {
                            return Err(Report::new(StoreError::InvalidArgument(
                                "minimum_commitment.amount_subunit must be > 0".to_string(),
                            )));
                        }

                        let scope = match &min_input.scope {
                            ReplacePlanMinimumScope::AllComponents => {
                                meteroid_domain::plan_minimums::MinimumScope::AllComponents
                            }
                            ReplacePlanMinimumScope::Products(names) => {
                                if names.is_empty() {
                                    return Err(Report::new(StoreError::InvalidArgument(
                                        "Scope=Components requires at least one component name"
                                            .to_string(),
                                    )));
                                }
                                let mut ids = Vec::with_capacity(names.len());
                                for n in names {
                                    let id = inserted_components_by_name.get(n).ok_or_else(|| {
                                        Report::new(StoreError::InvalidArgument(format!(
                                            "minimum_commitment.scope references unknown \
                                             component '{}'",
                                            n
                                        )))
                                    })?;
                                    ids.push(*id);
                                }
                                meteroid_domain::plan_minimums::MinimumScope::Products(ids)
                            }
                        };

                        let new = PlanMinimumNew {
                            plan_version_id: inserted_version.id,
                            amount_subunit: min_input.amount_subunit,
                            scope,
                        };
                        new.to_row()
                            .upsert(conn)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                        let comp_rows = new.component_rows();
                        if !comp_rows.is_empty() {
                            use diesel_models::plan_version_adjustments::PlanVersionAdjustmentComponentRow;
                            PlanVersionAdjustmentComponentRow::insert_batch(conn, &comp_rows)
                                .await
                                .map_err(Into::<Report<StoreError>>::into)?;
                        }
                    }

                    // Attach add-ons
                    for add_on in &add_on_attachments {
                        let row_new: diesel_models::plan_version_add_ons::PlanVersionAddOnRowNew =
                            meteroid_domain::plan_version_add_ons::PlanVersionAddOnNew {
                                plan_version_id: inserted_version.id,
                                add_on_id: add_on.add_on_id,
                                price_id: add_on.price_id,
                                self_serviceable: add_on.self_serviceable,
                                max_instances_per_subscription: add_on
                                    .max_instances_per_subscription,
                                tenant_id,
                            }
                            .into();

                        row_new
                            .insert(conn)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                    }
                    ensure_free_unpriced_tx(conn, tenant_id, inserted_version.id).await?;

                    // Entitlements belong to a version, so a replacement that mints one has to
                    // carry them over or the new version silently grants nothing.
                    if !version_entitlements.is_empty() {
                        insert_entitlement_specs(
                            conn,
                            version_entitlements.clone(),
                            common_domain::ids::EntitlementEntityId::PlanVersion(
                                inserted_version.id,
                            ),
                            tenant_id,
                        )
                        .await?;
                    }

                    // Publish or set as draft
                    if publish {
                        PlanVersionRow::settle_credit_exhausted_rule(
                            conn,
                            tenant_id,
                            inserted_version.id,
                            self.hooks.credit.available(),
                        )
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                        let published =
                            PlanVersionRow::publish(conn, inserted_version.id, tenant_id)
                                .await
                                .map_err(Into::<Report<StoreError>>::into)?;
                        ensure_rated_beyond_credit(conn, &published).await?;
                        ensure_packs_pay_billed_products(conn, &published).await?;
                        crate::services::plan_phases::ensure_template_fits_prices_tx(
                            conn,
                            published.tenant_id,
                            published.id,
                        )
                        .await?;

                        PlanRow::activate(conn, plan_id, tenant_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;

                        let updated_plan: Plan = PlanRowPatch {
                            id: plan_id,
                            tenant_id,
                            name: None,
                            description: None,
                            active_version_id: Some(Some(inserted_version.id)),
                            draft_version_id: Some(None),
                            self_service_rank: None,
                            issues_license: None,
                        }
                        .update(conn)
                        .await
                        .map(Into::into)
                        .map_err(Into::<Report<StoreError>>::into)?;

                        // Emit plan.published webhook inside transaction
                        let plan_event = meteroid_domain::outbox_event::PlanEvent::new(
                            plan_id,
                            inserted_version.id,
                            tenant_id,
                            updated_plan.name,
                            updated_plan.description,
                            updated_plan.plan_type,
                            PlanStatusEnum::Active,
                            inserted_version.currency.clone(),
                            inserted_version.version,
                            updated_plan.created_at,
                        );
                        self.internal
                            .record_outbox_batch_tx(
                                conn,
                                tenant_id,
                                typed_actor,
                                vec![meteroid_domain::outbox_event::OutboxEvent::plan_published(
                                    plan_event,
                                )],
                            )
                            .await?;
                    } else {
                        PlanRowPatch {
                            id: plan_id,
                            tenant_id,
                            name: None,
                            description: None,
                            active_version_id: None,
                            draft_version_id: Some(Some(inserted_version.id)),
                            self_service_rank: None,
                            issues_license: None,
                        }
                        .update(conn)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    }

                    // A published version is the active one trialing subscriptions read.
                    Ok((inserted_version, publish.then_some(tenant_id).into_iter().collect()))
                }
                .scope_boxed()
            })
            .await?;

        if publish {
            let _ = self
                .eventbus
                .publish(Event::plan_published_version(
                    typed_actor.clone(),
                    res.id,
                    tenant_id,
                ))
                .await;
        } else {
            let _ = self
                .eventbus
                .publish(Event::plan_created_draft(typed_actor, res.id, tenant_id))
                .await;
        }

        // Re-fetch full plan to get all resolved data
        let full = self
            .get_full_plan(
                plan_id,
                tenant_id,
                if publish {
                    PlanVersionFilter::Active
                } else {
                    PlanVersionFilter::Draft
                },
            )
            .await?;

        Ok(full)
    }

    async fn get_plan_minimum(
        &self,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<Option<meteroid_domain::plan_minimums::PlanMinimum>> {
        let mut conn = self.get_conn().await?;
        ensure_plan_version_in_tenant(&mut conn, plan_version_id, auth_tenant_id).await?;
        load_plan_minimum(&mut conn, plan_version_id).await
    }

    async fn set_plan_minimum(
        &self,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
        amount_subunit: i64,
        scope: meteroid_domain::plan_minimums::MinimumScope,
    ) -> StoreResult<meteroid_domain::plan_minimums::PlanMinimum> {
        use diesel_models::plan_version_adjustments::PlanVersionAdjustmentComponentRow;
        use diesel_models::plan_versions::PlanVersionRow;
        use meteroid_domain::plan_minimums::{MinimumScope, PlanMinimumNew};

        // Pre-validate without DB roundtrip; deeper checks happen inside the transaction
        // under a row lock so we don't race a concurrent publish.
        if amount_subunit <= 0 {
            return Err(error_stack::Report::new(StoreError::InvalidArgument(
                "Minimum amount must be > 0".to_string(),
            )));
        }
        if let MinimumScope::Products(ids) = &scope
            && ids.is_empty()
        {
            return Err(error_stack::Report::new(StoreError::InvalidArgument(
                "Scope=Products requires at least one product id (use AllComponents \
                     to include all)."
                    .to_string(),
            )));
        }

        let new = PlanMinimumNew {
            plan_version_id,
            amount_subunit,
            scope: scope.clone(),
        };

        self.transaction(|conn| {
            let new = new.clone();
            let scope = scope.clone();
            async move {
                // Lock the plan_version row for the duration of the transaction to prevent
                // a concurrent `publish_plan_version` from flipping is_draft_version under us.
                let version = PlanVersionRow::select_for_update_by_id_and_tenant(
                    conn,
                    plan_version_id,
                    auth_tenant_id,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

                if !version.is_draft_version {
                    return Err(Report::new(StoreError::InvalidArgument(
                        "Cannot edit minimum commitment on a published plan version. Create a \
                         draft version instead."
                            .to_string(),
                    )));
                }

                // Validate product scope inside the transaction, after the lock.
                if let MinimumScope::Products(ids) = &scope {
                    let rows = PriceComponentRow::list_by_plan_version_id(
                        conn,
                        auth_tenant_id,
                        plan_version_id,
                    )
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                    let valid: std::collections::HashSet<common_domain::ids::ProductId> =
                        rows.iter().filter_map(|r| r.product_id).collect();
                    for id in ids {
                        if !valid.contains(id) {
                            return Err(Report::new(StoreError::InvalidArgument(format!(
                                "Product {} is not used by any component of this plan version",
                                id
                            ))));
                        }
                    }
                }

                let row = new.to_row().upsert(conn).await?;
                ensure_free_unpriced_tx(conn, auth_tenant_id, plan_version_id).await?;
                PlanVersionAdjustmentComponentRow::delete_by_plan_version_id(
                    conn,
                    &plan_version_id,
                )
                .await?;
                let comp_rows = new.component_rows();
                if !comp_rows.is_empty() {
                    PlanVersionAdjustmentComponentRow::insert_batch(conn, &comp_rows).await?;
                }
                let components = if row.includes_all_components {
                    vec![]
                } else {
                    PlanVersionAdjustmentComponentRow::list_by_plan_version_id(
                        conn,
                        &plan_version_id,
                    )
                    .await?
                };
                Ok(meteroid_domain::plan_minimums::PlanMinimum::from_rows(
                    row, components,
                ))
            }
            .scope_boxed()
        })
        .await
    }

    async fn clear_plan_minimum(
        &self,
        plan_version_id: PlanVersionId,
        auth_tenant_id: TenantId,
    ) -> StoreResult<()> {
        use diesel_models::plan_version_adjustments::PlanVersionAdjustmentRow;
        use diesel_models::plan_versions::PlanVersionRow;

        self.transaction(|conn| {
            async move {
                let version = PlanVersionRow::select_for_update_by_id_and_tenant(
                    conn,
                    plan_version_id,
                    auth_tenant_id,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

                if !version.is_draft_version {
                    return Err(Report::new(StoreError::InvalidArgument(
                        "Cannot remove minimum commitment from a published plan version"
                            .to_string(),
                    )));
                }

                PlanVersionAdjustmentRow::delete_by_plan_version_id(conn, &plan_version_id).await?;
                Ok(())
            }
            .scope_boxed()
        })
        .await
    }
}

/// The plan's new draft, a copy of `plan_version_id` (other drafts discarded), on the caller's
/// transaction.
async fn copy_version_to_draft_tx(
    conn: &mut PgConn,
    plan_version_id: PlanVersionId,
    auth_tenant_id: TenantId,
) -> StoreResult<PlanVersion> {
    // Locked: the start-up v1 upgrade converts it under the same lock, never midway
    // through the copy.
    let original =
        PlanVersionRow::select_for_update_by_id_and_tenant(conn, plan_version_id, auth_tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

    // Clear draft_version_id before deleting old drafts to avoid FK violation
    PlanRowPatch {
        id: original.plan_id,
        tenant_id: original.tenant_id,
        name: None,
        description: None,
        active_version_id: None,
        draft_version_id: Some(None),
        self_service_rank: None,
        issues_license: None,
    }
    .update(conn)
    .await
    .map_err(Into::<Report<StoreError>>::into)?;

    PlanVersionRow::delete_others_draft(conn, original.id, original.plan_id, original.tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

    let original_currency = original.currency.clone();
    let original_uses_product_pricing = original.uses_product_pricing;

    let new = PlanVersionRowNew {
        id: PlanVersionId::new(),
        is_draft_version: true,
        plan_id: original.plan_id,
        version: original.version + 1,
        tenant_id: original.tenant_id,
        period_start_day: original.period_start_day,
        net_terms: original.net_terms,
        currency: original.currency,
        billing_cycles: original.billing_cycles,
        uses_product_pricing: true,
        tax_inclusive: original.tax_inclusive,
        credit_exhausted_rule: original.credit_exhausted_rule,
        credit_exhausted_caps: original.credit_exhausted_caps,
    }
    .insert(conn)
    .await
    .map_err(Into::<Report<StoreError>>::into)?;

    let src_components =
        PriceComponentRow::list_by_plan_version_id(conn, auth_tenant_id, original.id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    let copied = clone_components(conn, &src_components, new.id).await?;

    // The options keep their name, alias and position: plan + alias stays valid.
    let option_copies = copy_options(conn, auth_tenant_id, original.id, new.id).await?;

    let src_component_ids: Vec<_> = src_components.iter().map(|c| c.id).collect();
    let new_pcp_rows: Vec<PlanComponentPriceRowNew> =
        PlanComponentPriceRow::list_by_component_ids(conn, &src_component_ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .iter()
            .filter_map(|pcp| {
                Some(PlanComponentPriceRowNew {
                    plan_component_id: *copied.get(&pcp.plan_component_id)?,
                    price_id: pcp.price_id,
                    option_id: *option_copies.get(&pcp.option_id)?,
                })
            })
            .collect();
    if !new_pcp_rows.is_empty() {
        PlanComponentPriceRowNew::insert_batch(conn, &new_pcp_rows)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    }

    if !original_uses_product_pricing {
        let product_family_id = PlanRow::get_with_version(conn, original.id, auth_tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .plan
            .product_family_id;
        let legacy = legacy_components(conn, auth_tenant_id, new.id).await?;
        upgrade_legacy_components(
            conn,
            auth_tenant_id,
            new.id,
            &original_currency,
            product_family_id,
            legacy,
            &[],
        )
        .await?;
    }

    diesel_models::plan_version_add_ons::PlanVersionAddOnRow::clone_all(conn, original.id, new.id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

    EntitlementRow::clone_all_for_plan_version(conn, original.id, new.id, auth_tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

    // Carry invoice annex bindings forward to the new draft version.
    diesel_models::invoice_annex_templates::PlanVersionAnnexTemplateRowNew::clone_all(
        conn,
        original.id,
        new.id,
    )
    .await
    .map_err(Into::<Report<StoreError>>::into)?;

    // The copies carry the same products as their sources.
    clone_plan_minimum(conn, original.id, new.id, &src_components).await?;
    clone_plan_phases(
        conn,
        auth_tenant_id,
        original.id,
        new.id,
        &copied,
        &option_copies,
    )
    .await?;
    clone_plan_term(conn, auth_tenant_id, original.id, new.id).await?;

    PlanRowPatch {
        id: original.plan_id,
        tenant_id: original.tenant_id,
        name: None,
        description: None,
        active_version_id: None,
        draft_version_id: Some(Some(new.id)),
        self_service_rank: None,
        issues_license: None,
    }
    .update(conn)
    .await
    .map_err(Into::<Report<StoreError>>::into)?;

    let mut version: PlanVersion = new.into();
    load_options(conn, &mut version).await?;
    Ok(version)
}

async fn ensure_plan_version_in_tenant(
    conn: &mut PgConn,
    plan_version_id: PlanVersionId,
    auth_tenant_id: TenantId,
) -> StoreResult<meteroid_domain::PlanVersion> {
    use diesel_models::plan_versions::PlanVersionRow;
    let row = PlanVersionRow::find_by_id_and_tenant_id(conn, plan_version_id, auth_tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    Ok(row.into())
}

/// Loads the options of `version`.
async fn load_options(conn: &mut PgConn, version: &mut PlanVersion) -> StoreResult<()> {
    version.options = options_by_version(conn, version.tenant_id, &[version.id])
        .await?
        .remove(&version.id)
        .unwrap_or_default();
    Ok(())
}

/// The options of each plan's active version, and the `(currency, option)` each is sold in with
/// its headline price, read in a few bulk queries.
/// Each plan's MRR, its subscriptions' currencies converted at today's rates; a currency
/// without a rate is left out of the sum.
async fn fill_mrr(
    store: &Store,
    conn: &mut PgConn,
    tenant_id: TenantId,
    plans: &mut [PlanOverview],
) -> StoreResult<()> {
    if plans.is_empty() {
        return Ok(());
    }
    let ids: Vec<PlanId> = plans.iter().map(|plan| plan.id).collect();
    let rows = diesel_models::plans::PlanMrrRow::list_by_plan_ids(conn, tenant_id, &ids)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let today = common_domain::timezone::Timezone::UTC.day_of(common_clock::now());
    let fx = crate::services::fx::reporting_fx(store, tenant_id, today).await?;
    let precision = Currencies::resolve_currency_precision(fx.target()).unwrap_or(2);
    let mut cents: HashMap<PlanId, i64> = HashMap::new();
    for row in rows {
        let converted = fx.convert(row.mrr_cents, &row.currency);
        if converted.is_none() {
            log::warn!(
                "no FX rate from {} to {}: MRR of plan {} left out",
                row.currency,
                fx.target(),
                row.plan_id
            );
        }
        *cents.entry(row.plan_id).or_default() += converted.unwrap_or(0);
    }
    for plan in plans {
        let total = cents.get(&plan.id).copied().unwrap_or(0);
        plan.mrr = Some(Decimal::new(total, u32::from(precision)));
    }
    Ok(())
}

/// A v1 charge (no price, its fee in `legacy_fee`) read as the prices its fee stands for, in
/// its version's currency and every option, so a headline prices it. Never stored.
async fn read_legacy_cells(
    conn: &mut PgConn,
    tenant_id: TenantId,
    components: &mut [PriceComponent],
    version_of: &[PlanVersionId],
    legacy_fees: Vec<Option<serde_json::Value>>,
    options: &HashMap<PlanVersionId, Vec<meteroid_domain::plan_options::PlanOption>>,
) -> StoreResult<()> {
    let legacy: Vec<_> = components
        .iter_mut()
        .zip(version_of)
        .zip(legacy_fees)
        .filter_map(|((component, version), fee)| {
            (component.prices.is_empty())
                .then_some(())
                .and(fee)
                .map(|fee| (component, *version, fee))
        })
        .collect();
    if legacy.is_empty() {
        return Ok(());
    }
    let versions: Vec<_> = legacy.iter().map(|(_, version, _)| *version).collect();
    let currencies: HashMap<PlanVersionId, String> =
        PlanVersionRow::list_by_ids_and_tenant_id(conn, &versions, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|version| (version.id, version.currency))
            .collect();
    for (component, version, fee) in legacy {
        let Some(currency) = currencies.get(&version) else {
            continue;
        };
        match extract_legacy_pricing(&fee, currency.clone()) {
            Ok(pricing) => component.read_legacy_as_prices(
                &pricing,
                options.get(&version).map(Vec::as_slice).unwrap_or_default(),
                tenant_id,
            ),
            Err(e) => log::warn!("legacy fee of {} unreadable: {e:?}", component.id),
        }
    }
    Ok(())
}

async fn fill_subscription_counts(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plans: &mut [PlanOverview],
) -> StoreResult<()> {
    let ids: Vec<PlanId> = plans.iter().map(|plan| plan.id).collect();
    let mut counts: HashMap<PlanId, i64> = HashMap::new();
    let mut by_version: HashMap<PlanVersionId, i64> = HashMap::new();
    for (plan_id, version_id, count) in
        PlanRowOverview::count_active_subscriptions(conn, tenant_id, &ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
    {
        *counts.entry(plan_id).or_default() += count;
        by_version.insert(version_id, count);
    }
    for plan in plans {
        plan.subscription_count = Some(counts.get(&plan.id).copied().unwrap_or(0));
        plan.active_version_subscription_count = plan
            .active_version
            .as_ref()
            .map(|v| by_version.get(&v.id).copied().unwrap_or(0));
    }
    Ok(())
}

async fn fill_offers(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plans: &mut [PlanOverview],
) -> StoreResult<()> {
    let plan_ids: Vec<PlanId> = plans.iter().map(|plan| plan.id).collect();
    let mut trials =
        crate::services::trials::catalog::plan_trials_tx(conn, tenant_id, &plan_ids).await?;
    for plan in plans.iter_mut() {
        plan.trial = trials.remove(&plan.id);
    }
    let versions: Vec<PlanVersionId> = plans
        .iter()
        .filter_map(|plan| plan.active_version.as_ref().map(|v| v.id))
        .collect();
    if versions.is_empty() {
        return Ok(());
    }
    let mut options = options_by_version(conn, tenant_id, &versions).await?;
    let with_minimum: std::collections::HashSet<PlanVersionId> =
        diesel_models::plan_version_adjustments::PlanVersionAdjustmentRow::list_by_plan_version_ids(
            conn, &versions,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .map(|row| row.plan_version_id)
        .collect();
    let rows = PriceComponentRow::get_by_plan_version_ids(conn, &versions, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    let mut version_of: Vec<PlanVersionId> = Vec::new();
    let mut legacy_fees: Vec<Option<serde_json::Value>> = Vec::new();
    let mut components: Vec<PriceComponent> = Vec::new();
    for (version, version_rows) in rows {
        for row in version_rows {
            version_of.push(version);
            legacy_fees.push(row.legacy_fee.clone());
            components.push(row.try_into()?);
        }
    }
    attach_prices(conn, tenant_id, &mut components).await?;
    read_legacy_cells(
        conn,
        tenant_id,
        &mut components,
        &version_of,
        legacy_fees,
        &options,
    )
    .await?;
    for plan in plans {
        let Some(version) = plan.active_version.as_ref().map(|v| v.id) else {
            continue;
        };
        let own: Vec<PriceComponent> = version_of
            .iter()
            .zip(&components)
            .filter(|(v, _)| **v == version)
            .map(|(_, component)| component.clone())
            .collect();
        plan.options = options.remove(&version).unwrap_or_default();
        plan.priced_options = meteroid_domain::price_headline::headline_prices(&plan.options, &own);
        plan.free =
            meteroid_domain::price_components::bills_nothing(&own, with_minimum.contains(&version));
        plan.unpriced = meteroid_domain::price_components::unpriced(&own);
    }
    Ok(())
}

/// The ladder as the storefront shows it: ranked plans that may hold a rank, tied ranks as
/// `PlanRow::list_ladder` reads them.
fn current_ladder(family: &[PlanRow]) -> Vec<PlanId> {
    let mut ranked: Vec<&PlanRow> = family
        .iter()
        .filter(|plan| {
            plan.self_service_rank.is_some()
                && !matches!(plan.status, diesel_models::enums::PlanStatusEnum::Archived)
                && !matches!(plan.plan_type, diesel_models::enums::PlanTypeEnum::Custom)
        })
        .collect();
    ranked.sort_by_key(|plan| (plan.self_service_rank, plan.created_at, plan.id));
    ranked.into_iter().map(|plan| plan.id).collect()
}
