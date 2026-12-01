//! Entitlements in API v2 (ADR-0013 §25): the rows a feature's defaults, a plan version, an
//! add-on, a product (its features' defaults) and a subscription hold, each list written whole
//! with its owner as `EntitlementInput`s and read back canonical: by feature code, level,
//! resource type, resource and condition, then validity. A row reads at its resolved level.
use crate::AppState;
use crate::v2::Reader;
use crate::v2::bounds;
use crate::v2::problem::Problem;
use chrono::{DateTime, Utc};
use common_domain::ids::EntitlementEntityId;
use common_domain::ids::{BaseId, FeatureId, ProductId, TenantId};
use meteroid_domain::entitlement_fold::{Condition, Tier};
use meteroid_domain::entitlements::{
    DefaultSpec, Entitlement as DomainEntitlement, EntitlementSpec, Feature,
};
use meteroid_domain::enums::FeatureStatusEnum;
use meteroid_domain::resources::ResourceType;
use meteroid_store::repositories::ResourcesInterface;
use meteroid_store::repositories::entitlements::{EntitlementsInterface, FeaturePageFilter};
use model::FeatureKey;
use std::collections::{BTreeMap, HashMap, HashSet};

pub mod model;
pub(crate) mod rows;

pub use model::{
    BillingCycleReset, CalendarReset, Codes, DefaultReach, Entitlement, EntitlementInput,
    FixedWindowReset, NeverReset, Reset, SlidingWindowReset, Unit,
};
pub use rows::routes;

type SortKey<'a> = (
    &'a str,
    u8,
    Option<&'a str>,
    Option<(&'a str, &'a str)>,
    Option<&'a BTreeMap<String, Vec<String>>>,
    bool,
);

fn sort_key(row: &Entitlement) -> SortKey<'_> {
    (
        row.feature.as_str(),
        row.level as u8,
        row.resource_type.as_deref(),
        row.resource
            .as_ref()
            .map(|r| (r.resource_type.as_str(), r.key.as_str())),
        row.condition.as_ref(),
        row.reach == Some(DefaultReach::Everyone),
    )
}

/// `rows` as v2 reads them, canonical; rows of features `codes` does not name (archived) are
/// left out, as the store hides them.
pub fn canonical(codes: &Codes, rows: Vec<DomainEntitlement>) -> Vec<Entitlement> {
    let mut keyed: Vec<(Option<DateTime<Utc>>, Entitlement)> = rows
        .into_iter()
        .filter(|row| codes.features.contains_key(&row.feature_id))
        .map(|row| (row.valid_from, codes.entitlement(row)))
        .collect();
    keyed.sort_by(|(from_a, a), (from_b, b)| {
        sort_key(a)
            .cmp(&sort_key(b))
            .then_with(|| from_a.cmp(from_b))
    });
    keyed.into_iter().map(|(_, row)| row).collect()
}

/// The codes owner lists are read with: their live features' and the tenant's resource types'.
/// Owner lists name no stored resource (only a customer's overrides do).
async fn owner_codes(
    state: &impl Reader,
    tenant_id: TenantId,
    rows: &[&DomainEntitlement],
) -> Result<Codes, Problem> {
    let mut codes = Codes::types(state, tenant_id).await?;
    let ids: Vec<FeatureId> = rows
        .iter()
        .map(|row| row.feature_id)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if !ids.is_empty() {
        codes.features = state
            .store()
            .list_features_by_ids(&ids, tenant_id)
            .await?
            .into_iter()
            .filter(|feature| feature.status != FeatureStatusEnum::Archived)
            .map(|feature| (feature.id, FeatureKey::from(&feature)))
            .collect();
    }
    Ok(codes)
}

/// The credits each plan version and add-on among `rows`' owners grants of its rows' limits
/// counted from credits, read from its credit charges (ADR 0011 §3.15).
async fn load_credits(
    state: &impl Reader,
    tenant_id: TenantId,
    codes: &mut Codes,
    rows: &[&DomainEntitlement],
) -> Result<(), Problem> {
    let mut owners: Vec<EntitlementEntityId> = rows
        .iter()
        .filter(|row| {
            matches!(
                row.entity,
                EntitlementEntityId::PlanVersion(_) | EntitlementEntityId::AddOn(_)
            ) && codes
                .features
                .get(&row.feature_id)
                .is_some_and(|feature| feature.counted_from_credits)
        })
        .map(|row| row.entity)
        .collect();
    owners.sort_by_key(|owner| owner.as_uuid());
    owners.dedup();
    let grants = state
        .store()
        .credit_grants_of_owners(tenant_id, &owners)
        .await?;
    for (owner, owner_grants) in grants {
        for grant in owner_grants {
            codes
                .credits
                .insert((owner, grant.feature_id), (&grant).into());
        }
    }
    Ok(())
}

/// One owner's rows, canonical.
pub async fn render(
    state: &impl Reader,
    tenant_id: TenantId,
    rows: Vec<DomainEntitlement>,
) -> Result<Vec<Entitlement>, Problem> {
    let all: Vec<&DomainEntitlement> = rows.iter().collect();
    let mut codes = owner_codes(state, tenant_id, &all).await?;
    load_credits(state, tenant_id, &mut codes, &all).await?;
    Ok(canonical(&codes, rows))
}

/// Several owners' rows (a page of add-ons), their features read once.
pub async fn render_each(
    state: &impl Reader,
    tenant_id: TenantId,
    owners: Vec<Vec<DomainEntitlement>>,
) -> Result<Vec<Vec<Entitlement>>, Problem> {
    let all: Vec<&DomainEntitlement> = owners.iter().flatten().collect();
    let mut codes = owner_codes(state, tenant_id, &all).await?;
    load_credits(state, tenant_id, &mut codes, &all).await?;
    Ok(owners
        .into_iter()
        .map(|rows| canonical(&codes, rows))
        .collect())
}

/// Whether two rows' validities meet; an undated start is the earliest, an undated end never
/// comes.
fn validities_meet(a: &EntitlementSpec, b: &EntitlementSpec) -> bool {
    let starts_before_end =
        |from: Option<DateTime<Utc>>, until: Option<DateTime<Utc>>| match (from, until) {
            (_, None) | (None, _) => true,
            (Some(from), Some(until)) => from < until,
        };
    starts_before_end(a.valid_from, b.valid_until) && starts_before_end(b.valid_from, a.valid_until)
}

fn same_key(a: &EntitlementSpec, b: &EntitlementSpec) -> bool {
    let hash = |condition: &Option<Condition>| Condition::hash_of(condition.as_ref());
    a.feature_id == b.feature_id && a.level == b.level && hash(&a.condition) == hash(&b.condition)
}

/// A row's tier: a default's as its `reach` asks, else the owner's.
fn row_tier(input: &EntitlementInput, tier: Tier) -> Tier {
    match tier {
        Tier::Default => input.default_reach().tier(),
        tier => tier,
    }
}

/// One row asked, checked against `feature` and its `tier` at `at` (the row's pointer);
/// `earlier` are the rows before it in its list, of which none of its tier may share its key
/// over the same dates.
fn checked(
    input: &EntitlementInput,
    feature: &Feature,
    types: &[ResourceType],
    tier: Tier,
    at: &str,
    earlier: &[(Tier, &EntitlementSpec)],
) -> Result<EntitlementSpec, Problem> {
    if feature.kind.credit_unit_id().is_some() {
        if input.policy.is_some() {
            return Err(Problem::field(
                format!("{at}/policy"),
                "invalid",
                "A limit counted from credits takes no policy of its own: set it on the feature",
            ));
        }
        if input.level == Some(model::LevelKind::ResourceType) {
            return Err(Problem::field(
                format!("{at}/level"),
                "invalid",
                "A limit counted from credits applies to the whole customer: the balance is \
                 customer-wide",
            ));
        }
    }
    // The store gives an add-on its default effect: it knows how the add-on is bought.
    let spec = model::spec_of(input, feature, types, tier, true, at)?;
    if let Some(first) = earlier.iter().position(|(other_tier, other)| {
        *other_tier == tier && same_key(other, &spec) && validities_meet(other, &spec)
    }) {
        return Err(Problem::field(
            format!("{at}/feature"),
            "duplicate",
            format!("Row {first} has the same feature, level and condition over the same dates"),
        ));
    }
    Ok(spec)
}

/// The rows asked, each resolved and checked against its feature and the owner's `tier` at
/// `{path}/{index}`, before anything is written: an unknown or archived feature, a value, an
/// effect, a level or a policy the row cannot take, two rows of one key whose validities meet.
/// The store checks conditions against their resource types.
pub async fn resolve(
    state: &AppState,
    tenant_id: TenantId,
    inputs: &[EntitlementInput],
    tier: Tier,
    path: &str,
) -> Result<Vec<(Feature, EntitlementSpec)>, Problem> {
    bounds::count(inputs.len(), bounds::MAX_ENTITLEMENTS, path, "entitlements")?;
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let types = state.store.list_resource_types(tenant_id, true).await?;
    let mut features: HashMap<String, Feature> = HashMap::new();
    let mut resolved: Vec<(Feature, EntitlementSpec)> = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let at = format!("{path}/{index}");
        let raw = input.feature.trim().to_owned();
        let feature = match features.get(&raw) {
            Some(feature) => feature.clone(),
            None => {
                let feature =
                    model::granted_feature(state, tenant_id, &raw, &format!("{at}/feature"))
                        .await?;
                features.insert(raw, feature.clone());
                feature
            }
        };
        let earlier: Vec<(Tier, &EntitlementSpec)> = resolved
            .iter()
            .zip(inputs)
            .map(|((_, spec), other)| (row_tier(other, tier), spec))
            .collect();
        let spec = checked(
            input,
            &feature,
            &types,
            row_tier(input, tier),
            &at,
            &earlier,
        )?;
        resolved.push((feature, spec));
    }
    Ok(resolved)
}

/// A feature's default rows, checked against `feature` (as it will be once written: a feature
/// being created, or as its patch leaves it) at `{path}/{index}`; each names the feature itself.
pub async fn own_defaults(
    state: &AppState,
    tenant_id: TenantId,
    feature: &Feature,
    inputs: &[EntitlementInput],
    path: &str,
) -> Result<Vec<DefaultSpec>, Problem> {
    let specs = own_rows(state, tenant_id, feature, inputs, path).await?;
    Ok(with_reach(inputs, specs))
}

/// Each default spec with the reach its input asks.
fn with_reach(inputs: &[EntitlementInput], specs: Vec<EntitlementSpec>) -> Vec<DefaultSpec> {
    inputs
        .iter()
        .zip(specs)
        .map(|(input, spec)| DefaultSpec {
            reach: input.default_reach(),
            spec,
        })
        .collect()
}

/// A feature's default rows, each naming the feature.
async fn own_rows(
    state: &AppState,
    tenant_id: TenantId,
    feature: &Feature,
    inputs: &[EntitlementInput],
    path: &str,
) -> Result<Vec<EntitlementSpec>, Problem> {
    bounds::count(inputs.len(), bounds::MAX_ENTITLEMENTS, path, "entitlements")?;
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let types = state.store.list_resource_types(tenant_id, true).await?;
    let mut specs: Vec<(Tier, EntitlementSpec)> = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let at = format!("{path}/{index}");
        let raw = input.feature.trim();
        let names_it = raw == feature.code
            || raw == feature.id.to_string()
            || raw == feature.id.as_uuid().to_string();
        if !names_it {
            return Err(Problem::field(
                format!("{at}/feature"),
                "invalid",
                format!("A row of '{}' names that feature", feature.code),
            ));
        }
        let row = row_tier(input, Tier::Default);
        let earlier: Vec<(Tier, &EntitlementSpec)> = specs.iter().map(|(t, s)| (*t, s)).collect();
        let spec = checked(input, feature, &types, row, &at, &earlier)?;
        specs.push((row, spec));
    }
    Ok(specs.into_iter().map(|(_, spec)| spec).collect())
}

/// [`resolve`]'s specs.
pub async fn specs(
    state: &AppState,
    tenant_id: TenantId,
    inputs: &[EntitlementInput],
    tier: Tier,
    path: &str,
) -> Result<Vec<EntitlementSpec>, Problem> {
    Ok(resolve(state, tenant_id, inputs, tier, path)
        .await?
        .into_iter()
        .map(|(_, spec)| spec)
        .collect())
}

/// The defaults `inputs` sets on the product's features, each checked to be one of its own:
/// written by `update_product_with_feature_defaults` with the product's fields.
pub async fn product_specs(
    state: &AppState,
    tenant_id: TenantId,
    product_id: ProductId,
    inputs: &[EntitlementInput],
    path: &str,
) -> Result<Vec<DefaultSpec>, Problem> {
    let resolved = resolve(state, tenant_id, inputs, Tier::Default, path).await?;
    for (index, (feature, _)) in resolved.iter().enumerate() {
        if feature.product.as_ref().map(|product| product.id) != Some(product_id) {
            return Err(Problem::field(
                format!("{path}/{index}/feature"),
                "invalid",
                format!(
                    "The feature '{}' is not the product's: a product holds the defaults of its \
                     own features",
                    feature.code
                ),
            ));
        }
    }
    let specs = resolved.into_iter().map(|(_, spec)| spec).collect();
    Ok(with_reach(inputs, specs))
}

/// What each of `products` holds: the defaults of its live features, canonical, all read once.
pub async fn of_products(
    state: &impl Reader,
    tenant_id: TenantId,
    products: &[ProductId],
) -> Result<HashMap<ProductId, Vec<Entitlement>>, Problem> {
    if products.is_empty() {
        return Ok(HashMap::new());
    }
    let filter = |product_id| FeaturePageFilter {
        statuses: Some(vec![FeatureStatusEnum::Active, FeatureStatusEnum::Disabled]),
        product_id,
        ..FeaturePageFilter::default()
    };
    let features = match products {
        [one] => {
            state
                .store()
                .list_features_after(tenant_id, filter(Some(*one)), None, usize::MAX)
                .await?
        }
        _ => {
            state
                .store()
                .list_features_after(tenant_id, filter(None), None, usize::MAX)
                .await?
        }
    };
    let mut codes = Codes::types(state, tenant_id).await?;
    let mut rows: HashMap<ProductId, Vec<DomainEntitlement>> = HashMap::new();
    for feature in features {
        let Some(product) = feature.product.as_ref().map(|p| p.id) else {
            continue;
        };
        if !products.contains(&product) {
            continue;
        }
        codes
            .features
            .insert(feature.id, FeatureKey::from(&feature));
        rows.entry(product).or_default().extend(feature.defaults);
    }
    Ok(rows
        .into_iter()
        .map(|(product, rows)| (product, canonical(&codes, rows)))
        .collect())
}
