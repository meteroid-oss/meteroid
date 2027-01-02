use chrono::Days;
use meteroid_domain::enums::{
    PlanStatusEnum, SubscriptionActivationCondition, TenantEnvironmentEnum,
};
use meteroid_store::repositories::quote_signing::QuoteSigningInterface;
use std::collections::HashMap;
use std::sync::Arc;

use meteroid_domain as store_domain;
use meteroid_store::Services;
use meteroid_store::repositories::price_components::PriceComponentInterface;
use meteroid_store::repositories::{
    CustomersInterface, EligibilityInterface, PlanOptionInterface, PlansInterface,
    PricingPagesInterface, ProductFamilyInterface, QuotesInterface, RateCardsInterface,
    TenantInterface,
};

use meteroid_store::Store;

use chrono::Utc;

use crate::presets::scenarios;
use crate::presets::scenarios::domain::{
    FeatureKind, HighlightSpec, MinimumSpec, OfferSpec, PhasePrice, PhaseSpec, QuoteTemplateDraft,
    QuoteTemplateSpec, QuoteTemplateWriter, UsageProfile,
};
use crate::presets::scenarios::timeline::Clock;
use crate::presets::{
    account_credit, changes, credit_traffic, credits, preconditions, replay, usage_wait,
};
use crate::usage;
use crate::utils::slugify;
use chrono::{Datelike, NaiveDate};
use common_domain::actor::Actor;
use common_domain::ids::{
    AddOnId, BaseId, CouponId, CustomerId, FeatureId, OrganizationId, PlanVersionId,
    ProductFamilyId, ProductId, QuoteId, QuoteTemplateId, RateCardId, TenantId,
};
use common_domain::timezone::Timezone;
use common_utils::decimals::ToSubunit;
use metering_grpc::meteroid::metering::v1::Event;
use meteroid_domain::StoreResult;
use meteroid_domain::coupons::{CouponDiscount, CouponNew, CouponOptions};
use meteroid_domain::entitlement_fold::{GrantValue, LimitValue};
use meteroid_domain::entitlements::{
    EntitlementSpec, FeatureKind as Kind, FeatureNew, LimitCountedBy, ValueType,
};
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_minimums::CreateMinimumScope;
use meteroid_domain::plan_options::{PlanOption, PlanOptionRef};
use meteroid_domain::prices::Pricing;
use meteroid_domain::pricing_pages::{Highlight, PlanPricingPage};
use meteroid_domain::rate_cards::{
    RateCardDenomination, RateCardNew, RateCardPurpose, RateCardRateInput, RateCardRatesSet,
    RateCardUnmatched,
};
use meteroid_domain::subscription_coupons::{CreateSubscriptionCoupon, CreateSubscriptionCoupons};
use meteroid_domain::utils::periods::find_period_containing_date;
use meteroid_domain::{BillingPeriodEnum, FullPlan, Period, Tenant};
use meteroid_store::clients::usage::UsageClient;
use meteroid_store::hooks::{AnalyticsHook, SeededSandbox, no_analytics_hook};
use meteroid_store::repositories::CreditUnitsInterface;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use meteroid_store::repositories::coupons::CouponInterface;
use meteroid_store::repositories::entitlements::EntitlementsInterface;
use meteroid_store::repositories::invoicing_entities::{
    InvoicingEntityInterface, InvoicingEntityInterfaceAuto,
};
use meteroid_store::repositories::products::ProductInterface;
use meteroid_store::repositories::sandbox::SandboxInterface;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
pub async fn run_preset(
    store: &Store,
    services: &Services,
    scenario: scenarios::domain::Scenario,
    organization_id: OrganizationId,
    tenant_name: Option<String>,
    email_delivery_mode: Option<store_domain::enums::EmailDeliveryMode>,
    analytics: Arc<dyn AnalyticsHook>,
) -> StoreResult<Tenant> {
    // TODO tenant archiving. Make sure all apis & more important, processors, do not run

    let now = Utc::now().naive_utc();
    // Refused before the tenant exists, so a sandbox never starts seeding what it cannot finish.
    preconditions::check_scenario(&scenario, now)?;
    let (tenant, invoicing_entity) = create_sandbox_tenant(
        store,
        &scenario,
        organization_id,
        tenant_name,
        email_delivery_mode,
    )
    .await?;

    // Seed the catalog, customers, subscriptions, usage, quotes and demo extras in the
    // background so tenant creation returns immediately; the FE shows a loader driven
    // by the seeding-status signal until it completes.
    store
        .start_sandbox_seed(tenant.id, scenario.template)
        .await?;
    let store = store.clone();
    let services = services.clone();
    let seeded_tenant = tenant.clone();
    // Seeded history ends where the live worker's traffic starts.
    let as_of = credit_traffic::seed_cutoff(tenant.created_at);
    tokio::spawn(async move {
        let _ = seed_and_record(
            &store,
            &services,
            &seeded_tenant,
            invoicing_entity,
            scenario,
            Timezone::UTC.day_of(now.and_utc()),
            as_of,
            analytics.as_ref(),
        )
        .await;
    });

    Ok(tenant)
}

/// `run_preset` seeded in the caller's task, with its history ending at `as_of`, a past moment:
/// returns once seeding has finished, or with why it stopped.
pub async fn run_preset_at(
    store: &Store,
    services: &Services,
    scenario: scenarios::domain::Scenario,
    organization_id: OrganizationId,
    tenant_name: Option<String>,
    as_of: chrono::NaiveDateTime,
) -> StoreResult<Tenant> {
    preconditions::check_scenario(&scenario, as_of)?;
    let as_of = credit_traffic::seed_cutoff(as_of);
    let (tenant, invoicing_entity) =
        create_sandbox_tenant(store, &scenario, organization_id, tenant_name, None).await?;
    store
        .start_sandbox_seed(tenant.id, scenario.template)
        .await?;
    seed_and_record(
        store,
        services,
        &tenant,
        invoicing_entity,
        scenario,
        Timezone::UTC.day_of(as_of.and_utc()),
        as_of,
        no_analytics_hook().as_ref(),
    )
    .await?;
    Ok(tenant)
}

/// Creates the sandbox tenant of `scenario` and queues its seed, for the seed queue to run.
pub async fn enqueue_preset(
    store: &Store,
    scenario: &scenarios::domain::Scenario,
    organization_id: OrganizationId,
    tenant_name: Option<String>,
    email_delivery_mode: Option<store_domain::enums::EmailDeliveryMode>,
) -> StoreResult<Tenant> {
    preconditions::check_scenario(scenario, Utc::now().naive_utc())?;
    let (tenant, _) = create_sandbox_tenant(
        store,
        scenario,
        organization_id,
        tenant_name,
        email_delivery_mode,
    )
    .await?;
    store
        .queue_sandbox_seed(tenant.id, scenario.template)
        .await?;
    Ok(tenant)
}

/// Seeds a queued sandbox the caller claimed: its history ends where its live traffic starts, at
/// its creation.
pub async fn seed_queued(
    store: &Store,
    services: &Services,
    tenant_id: TenantId,
    scenario: scenarios::domain::Scenario,
    analytics: &dyn AnalyticsHook,
) -> StoreResult<()> {
    let tenant = store.find_tenant_by_id(tenant_id).await?.tenant;
    let invoicing_entity = store.get_invoicing_entity(tenant.id, None).await?;
    let as_of = credit_traffic::seed_cutoff(tenant.created_at);
    seed_and_record(
        store,
        services,
        &tenant,
        invoicing_entity,
        scenario,
        Timezone::UTC.day_of(Utc::now()),
        as_of,
        analytics,
    )
    .await
}

async fn create_sandbox_tenant(
    store: &Store,
    scenario: &scenarios::domain::Scenario,
    organization_id: OrganizationId,
    tenant_name: Option<String>,
    email_delivery_mode: Option<store_domain::enums::EmailDeliveryMode>,
) -> StoreResult<(Tenant, store_domain::InvoicingEntity)> {
    let tenant = store
        .insert_tenant(
            store_domain::TenantNew {
                name: tenant_name.unwrap_or_else(|| scenario.name.clone()),
                environment: TenantEnvironmentEnum::Sandbox,
                email_delivery_mode,
                invoicing_entity: None,
            },
            organization_id,
        )
        .await?;

    log::info!("Created tenant '{}'", &tenant.name);

    // Collect all unique currencies from plans and customers in the scenario
    let mut scenario_currencies: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for plan in &scenario.plans {
        scenario_currencies.insert(plan.currency.clone());
    }
    for customer in &scenario.customers {
        scenario_currencies.insert(customer.currency.clone());
    }
    for plan in &scenario.plans {
        for prices in &plan.currency_prices {
            scenario_currencies.insert(prices.currency.to_string());
        }
    }

    // Add scenario currencies to the tenant's available currencies
    let mut available_currencies: Vec<String> = tenant
        .available_currencies
        .iter()
        .filter_map(|c| c.clone())
        .collect();
    for currency in &scenario_currencies {
        if !available_currencies.contains(currency) {
            available_currencies.push(currency.clone());
        }
    }
    store
        .update_tenant_available_currencies(tenant.id, available_currencies)
        .await?;
    let tenant = match &scenario.reporting_currency {
        Some(currency) if *currency != tenant.reporting_currency => {
            store
                .update_tenant(
                    Actor::System,
                    store_domain::TenantUpdate {
                        reporting_currency: Some(currency.clone()),
                        ..Default::default()
                    },
                    organization_id,
                    tenant.id,
                )
                .await?
        }
        _ => tenant,
    };

    let mut invoicing_entity = store.get_invoicing_entity(tenant.id, None).await?;

    // Update invoicing entity with organization details if provided, if it was not configured
    if let Some(ref org) = scenario.organization
        && invoicing_entity.address_line1.is_none()
        && invoicing_entity.vat_number.is_none()
    {
        let patch = store_domain::InvoicingEntityPatch {
            id: invoicing_entity.id,
            vat_number: org.vat_number.clone(),
            address_line1: org.address_line1.clone(),
            city: org.city.clone(),
            zip_code: org.zip_code.clone(),
            invoice_footer_info: org.invoice_footer_info.clone(),
            invoice_footer_legal: org.invoice_footer_legal.clone(),
            invoicing_language: Some(org.invoicing_language.clone()),
            // Drops the FR statutory en-US translation seeded on create, which would
            // otherwise override the scenario's legal footer on English invoices.
            invoice_footer_translations: Some(Default::default()),
            country: org
                .country
                .and_then(common_domain::country::CountryCode::parse_as_opt),
            state: org.state.map(str::to_string),
            tax_resolver: org.tax_resolver.clone(),
            ..Default::default()
        };

        invoicing_entity = store
            .patch_invoicing_entity(Actor::System, patch, tenant.id)
            .await?;
        log::info!("Updated invoicing entity with organization details");
    }
    Ok((tenant, invoicing_entity))
}

/// Seeds the tenant and records how seeding ended; a failure shows the user what is missing while
/// its detail stays in the logs.
#[allow(clippy::too_many_arguments)]
async fn seed_and_record(
    store: &Store,
    services: &Services,
    tenant: &Tenant,
    invoicing_entity: store_domain::InvoicingEntity,
    scenario: scenarios::domain::Scenario,
    now: NaiveDate,
    as_of: chrono::NaiveDateTime,
    analytics: &dyn AnalyticsHook,
) -> StoreResult<()> {
    let mut stage = SeedStage::Catalog;
    let outcome = seed_sandbox_data(
        store,
        services,
        tenant,
        invoicing_entity,
        scenario,
        now,
        as_of,
        analytics,
        &mut stage,
    )
    .await;
    let failure = match &outcome {
        Ok(()) => None,
        Err(e) => {
            log::error!(
                "sandbox seeding failed for tenant {} while creating {stage:?}: {e:?}",
                tenant.id
            );
            Some(stage.failure_reason())
        }
    };
    if let Err(e) = store.finish_sandbox_seed(tenant.id, failure).await {
        log::error!(
            "sandbox seeding status not recorded for tenant {}: {e:?}",
            tenant.id
        );
    }
    outcome
}

/// Where seeding stands, so a failure tells the user what is missing.
#[derive(Clone, Copy, Debug)]
enum SeedStage {
    Catalog,
    Customers,
    Usage,
    BillingHistory,
    Subscriptions,
}

impl SeedStage {
    fn failure_reason(self) -> String {
        let what = match self {
            SeedStage::Catalog => "the sample products and plans",
            SeedStage::Customers => "the sample customers",
            SeedStage::Usage => "the sample usage",
            SeedStage::BillingHistory => "the sample billing history",
            SeedStage::Subscriptions => "the sample subscriptions",
        };
        format!("Seeding stopped while creating {what}. Create a new sandbox to try again.")
    }
}

/// Heavy sandbox seeding, run in the background: catalog, customers, subscriptions,
/// usage backfill, quotes and alerts.
#[allow(clippy::too_many_arguments)]
async fn seed_sandbox_data(
    store: &Store,
    services: &Services,
    tenant: &Tenant,
    invoicing_entity: store_domain::InvoicingEntity,
    mut scenario: scenarios::domain::Scenario,
    now: NaiveDate,
    as_of: chrono::NaiveDateTime,
    analytics: &dyn AnalyticsHook,
    stage: &mut SeedStage,
) -> StoreResult<()> {
    let product_family = store.find_default_product_family(tenant.id).await?;
    let staged = staged_usage(&scenario, now);

    let mut scenario_currencies: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for plan in &scenario.plans {
        scenario_currencies.insert(plan.currency.clone());
    }
    for customer in &scenario.customers {
        scenario_currencies.insert(customer.currency.clone());
    }

    let mut credit_units =
        credits::create_credit_units(store, tenant.id, &scenario.credit_units).await?;
    credits::sell_credit_units(
        store,
        tenant.id,
        product_family.id,
        &scenario.credit_units,
        &mut credit_units,
    )
    .await?;
    let unit_ids = credits::unit_ids(&credit_units);
    let mut created_metrics = vec![];

    for metric in scenario.metrics.clone() {
        let unit_label = store_domain::MetricUnitLabel::parse(
            metric.unit_label.as_ref().map(|label| label.singular),
            metric.unit_label.as_ref().map(|label| label.plural),
        )
        .map_err(StoreError::InvalidArgument)?;
        let created = store
            .insert_billable_metric(
                Actor::System,
                store_domain::BillableMetricNew {
                    attributed_to: None,
                    tenant_id: tenant.id,
                    name: metric.name,
                    code: metric.code,
                    catalog_code: None,
                    aggregation_type: metric.aggregation_type,
                    aggregation_key: metric.aggregation_key,
                    unit_conversion_factor: metric.unit_conversion_factor,
                    unit_conversion_rounding: metric.unit_conversion_rounding,
                    segmentation_matrix: metric.segmentation_matrix,
                    filters: None,
                    usage_group_key: metric.usage_group_key,
                    usage_breakdown_key: None,
                    unit_label,
                    description: None,
                    product_family_id: product_family.id,
                    product_id: None,
                    measure: metric.measure,
                },
            )
            .await?;

        log::info!("Created metric '{}'", &created.name);
        created_metrics.push(created);
    }

    let rate_card_ids = create_rate_cards(
        store,
        tenant.id,
        &scenario.rate_cards,
        &created_metrics,
        now,
    )
    .await?;
    for plan in &mut scenario.plans {
        plan.resolve_rate_cards(&rate_card_ids)?;
    }
    let mut product_by_name = create_feature_products(
        store,
        tenant.id,
        product_family.id,
        &scenario,
        &created_metrics,
        &unit_ids,
    )
    .await?;

    let mut feature_ids: HashMap<String, FeatureId> = HashMap::new();
    for feature in &scenario.features {
        let (kind, default) = match &feature.kind {
            FeatureKind::Metered {
                metric_code,
                unlimited_by_default,
            } => {
                let metric = created_metrics
                    .iter()
                    .find(|m| &m.code == metric_code)
                    .ok_or(StoreError::ValueNotFound(format!(
                        "Metric was not found {metric_code}"
                    )))?;
                (
                    Kind::Limit(LimitCountedBy::Events(metric.id)),
                    unlimited_by_default.then_some(GrantValue::Limit(LimitValue::Unlimited)),
                )
            }
            FeatureKind::Boolean { default_enabled } => {
                (Kind::Boolean, Some(GrantValue::Boolean(*default_enabled)))
            }
            FeatureKind::Number { default } => (
                Kind::Value(ValueType::Number {
                    higher_is_better: true,
                }),
                Some(GrantValue::Number(*default)),
            ),
        };
        let product_id = feature
            .product
            .map(|name| {
                product_by_name.get(name).copied().ok_or_else(|| {
                    StoreError::ValueNotFound(format!("Product was not found {name}"))
                })
            })
            .transpose()?;
        let created = store
            .create_feature(
                Actor::System,
                FeatureNew {
                    group: None,
                    tenant_id: tenant.id,
                    product_id,
                    name: feature.name.clone(),
                    code: feature.code.clone(),
                    description: None,
                    kind,
                    unit: None,
                    level_type_id: None,
                    policy: None,
                    default,
                    custom_properties: serde_json::Value::Null,
                },
            )
            .await?;
        feature_ids.insert(feature.code.clone(), created.id);
    }

    let mut created_plans = vec![];
    let mut revisions: Vec<PlanRevision> = vec![];

    for plan in scenario.plans.clone() {
        let currency = plan.currency.clone();
        let revision = plan.revision.clone();
        let net_terms = plan.payment.net_terms as i32;
        // A minimum, a default term, a price in another currency or an option is only set on a
        // draft, published right after.
        let draft = plan.minimum.is_some()
            || plan.default_term.is_some()
            || !plan.currency_prices.is_empty()
            || !plan.cadence_options.is_empty();
        let entitlements = plan
            .entitlements
            .iter()
            .map(|e| entitlement_spec(e, &feature_ids))
            .collect::<StoreResult<Vec<_>>>()?;

        let mut components: Vec<store_domain::PriceComponentNewInternal> = plan
            .components
            .iter()
            .map(|component| component.to_domain(&created_metrics, &currency, &unit_ids))
            .collect::<Result<Vec<_>, _>>()?;

        // Reuse existing products when a product with the same name was already created
        for comp in &mut components {
            if let store_domain::price_components::ProductRef::New { name, .. } = &comp.product_ref
                && let Some(&pid) = product_by_name.get(name)
            {
                comp.product_ref = store_domain::price_components::ProductRef::Existing(pid);
            }
        }

        let created = store
            .insert_plan(
                Actor::System,
                store_domain::FullPlanNew {
                    plan: store_domain::PlanNew {
                        sold_for_resource_type_id: None,
                        name: plan.name,
                        plan_type: plan.plan_type,
                        status: PlanStatusEnum::Active,
                        tenant_id: tenant.id,
                        product_family_id: product_family.id,
                        description: None,
                    },
                    version: store_domain::PlanVersionNewInternal {
                        is_draft_version: draft,
                        trial: None, // TODO
                        period_start_day: None,
                        net_terms,
                        currency: Some(plan.currency.clone()),
                        billing_cycles: None, // TODO drop
                        entitlements: entitlements.clone(),
                        tax_inclusive: false,
                        credit_exhausted_rule: plan.credit_exhausted_rule.clone(),
                    },
                    price_components: components,
                },
            )
            .await?;

        // Track products by name for reuse in subsequent plans. `insert_plan`
        // returns an empty `products` map, so derive the mapping from the created
        // components, which each carry their `product_id`.
        for comp in &created.price_components {
            if let Some(pid) = comp.product_id {
                product_by_name.entry(comp.name.clone()).or_insert(pid);
            }
        }

        if let Some(minimum) = plan.minimum {
            store
                .set_plan_minimum(
                    created.version.id,
                    tenant.id,
                    subunits(minimum, &currency)?,
                    store_domain::plan_minimums::MinimumScope::AllComponents,
                )
                .await?;
        }
        if let Some(term) = &plan.default_term {
            crate::schedules::write_plan_version_term(
                services,
                tenant.id,
                created.version.id,
                Some(quote_term(term)),
            )
            .await?;
        }
        let options = cadence_options(
            store,
            tenant.id,
            &created,
            &plan.cadence_options,
            &plan.components,
            &created_metrics,
            &unit_ids,
        )
        .await?;
        for prices in &plan.currency_prices {
            price_in_currency(
                store,
                tenant.id,
                &created,
                prices,
                &options,
                &created_metrics,
                &unit_ids,
            )
            .await?;
        }
        if draft {
            store
                .publish_plan_version(Actor::System, created.version.id, tenant.id)
                .await?;
        }
        if let Some(rule) = plan.eligibility.clone() {
            store
                .set_plan_eligibility(Actor::System, tenant.id, created.plan.id, rule)
                .await?;
        }
        if !plan.phases.is_empty() {
            crate::schedules::write_plan_version_phases(
                services,
                tenant.id,
                created.version.id,
                phase_templates(&plan.phases, &created, &feature_ids)?,
            )
            .await?;
        }

        if let Some(rank) = plan.self_service_rank {
            store
                .patch_published_plan(
                    Actor::System,
                    store_domain::PlanPatch {
                        id: created.plan.id,
                        tenant_id: tenant.id,
                        name: None,
                        description: None,
                        active_version_id: None,
                        self_service_rank: Some(Some(rank)),
                        issues_license: None,
                    },
                )
                .await?;
        }
        if let Some(page) = &plan.pricing_page {
            let highlights = page
                .highlights
                .iter()
                .map(|line| match line {
                    HighlightSpec::Text(text) => Ok(Highlight::Text(text.to_string())),
                    HighlightSpec::Feature(code) => feature_ids
                        .get(*code)
                        .map(|id| Highlight::Feature(*id))
                        .ok_or_else(|| {
                            StoreError::ValueNotFound(format!("Feature was not found {code}"))
                        }),
                })
                .collect::<Result<Vec<_>, _>>()?;
            store
                .update_plan_pricing_page(
                    tenant.id,
                    PlanPricingPage {
                        plan_id: created.plan.id,
                        tagline: Some(page.tagline.to_string()),
                        popular: page.popular,
                        cta_label: page.cta_label.map(str::to_string),
                        highlights,
                        sales_led: page.sales_led,
                        hide_price: page.hide_price,
                        unlisted: page.unlisted,
                        contact_url: page.contact_url.map(str::to_string),
                        product_order: vec![],
                        hidden_product_ids: vec![],
                        custom_prices: vec![],
                    },
                )
                .await?;
        }

        log::info!("Created plan '{}'", &created.plan.name);
        if let Some(revision) = revision {
            let mut components = revision
                .iter()
                .map(|component| component.to_domain(&created_metrics, &currency, &unit_ids))
                .collect::<Result<Vec<_>, _>>()?;
            for comp in &mut components {
                if let store_domain::price_components::ProductRef::New { name, .. } =
                    &comp.product_ref
                    && let Some(&pid) = product_by_name.get(name)
                {
                    comp.product_ref = store_domain::price_components::ProductRef::Existing(pid);
                }
            }
            revisions.push(PlanRevision {
                credit_exhausted_rule: created.version.credit_exhausted_rule.clone(),
                plan_id: created.plan.id,
                name: created.plan.name.clone(),
                first_version_id: created.version.id,
                currency: currency.clone(),
                net_terms,
                entitlements,
                components,
            });
        }
        created_plans.push(created);
    }

    let plan_map: HashMap<String, FullPlan> =
        HashMap::from_iter(created_plans.into_iter().map(|c| (c.plan.name.clone(), c)));

    // Add-on catalog: one entry per (add-on, currency) so a subscription can attach
    // an add-on priced in its own currency.
    let mut add_on_ids: HashMap<(String, String), AddOnId> = HashMap::new();
    if !scenario.add_ons.is_empty() {
        let currencies: Vec<String> = scenario_currencies.iter().cloned().collect();
        for add_on in &scenario.add_ons {
            for currency in &currencies {
                let created = store
                    .create_add_on_from_ref(
                        add_on.name.clone(),
                        store_domain::price_components::ProductRef::New {
                            name: add_on.name.clone(),
                            fee_type: store_domain::enums::FeeTypeEnum::Rate,
                            fee_structure: store_domain::prices::FeeStructure::Rate {},
                        },
                        store_domain::price_components::PriceEntry::New(
                            store_domain::price_components::PriceInput {
                                cadence: add_on.cadence,
                                currency: currency.clone(),
                                pricing: store_domain::prices::Pricing::Rate { rate: add_on.price },
                                credit_unit: None,
                            },
                        ),
                        None,
                        false,
                        None,
                        tenant.id,
                        product_family.id,
                        vec![],
                    )
                    .await?;
                add_on_ids.insert((add_on.name.clone(), currency.clone()), created.id);
            }
        }
        log::info!("Created {} add-on catalog entries", add_on_ids.len());
    }
    let coupon_ids = create_coupons(store, tenant.id, &scenario.coupons, &plan_map).await?;
    create_offers(services, tenant.id, &scenario.offers).await?;

    *stage = SeedStage::Customers;
    define_customer_properties(store, tenant.id, &scenario.customer_properties).await?;
    let mut customers_to_create = vec![];

    let mut signed_up: HashMap<String, NaiveDate> = HashMap::new();
    for customer in scenario.customers.clone() {
        let earliest_start = match &customer.history {
            Some(history) => {
                let clock = Clock::new(as_of, history.cycle_age_days);
                history
                    .events
                    .iter()
                    .map(|e| Timezone::UTC.day_of(clock.resolve(e.at).and_utc()))
                    .min()
                    .unwrap_or(now)
            }
            None => customer
                .subscriptions
                .iter()
                .map(|s| s.start_date)
                .chain(
                    scenario
                        .quotes
                        .iter()
                        .filter(|q| q.customer == customer.name)
                        .filter_map(|q| q.starts_on),
                )
                .min()
                .unwrap_or(now),
        };
        let created_at = customer_signed_up(earliest_start, now);
        signed_up.insert(customer.name.clone(), created_at);
        let custom_taxes = if customer.tax_rates.is_empty() {
            country_vat_taxes(&customer.billing_address)
        } else {
            customer.tax_rates.clone()
        };

        customers_to_create.push(store_domain::CustomerNew {
            timezone: None,
            invoicing_entity_id: Some(invoicing_entity.id),
            billing_email: Some(customer.email.clone()),
            invoicing_emails: customer.invoicing_emails.clone(),
            phone: customer.phone.clone(),
            currency: Some(customer.currency),
            billing_address: customer.billing_address.clone(),
            force_created_date: Some(Timezone::UTC.start_of(created_at).naive_utc()),
            vat_number: customer.vat_number.clone(),
            legal_number: None,
            buyer_reference: None,
            electronic_address: None,
            alias: customer
                .alias
                .clone()
                .or_else(|| Some(slugify(&customer.name))),
            name: customer.name,
            customer_type: store_domain::enums::CustomerType::Company,
            first_name: None,
            last_name: None,
            shipping_address: customer.shipping_address.clone(),
            custom_taxes,
            tax_status: meteroid_domain::CustomerTaxStatus::Taxable,
            exemption_reason: None,
            connected_account_id: None,
            custom_properties: customer.custom_properties.clone(),
            preferred_locales: Vec::new(),
        });
    }

    let created_customers = store
        .insert_customer_batch(Actor::System, customers_to_create, tenant.id)
        .await?;

    let customer_map: HashMap<String, CustomerId> = HashMap::from_iter(
        created_customers
            .into_iter()
            .map(|c| (c.name.clone(), c.id)),
    );
    record_arrivals(
        store,
        tenant.id,
        &scenario.customers,
        &customer_map,
        &signed_up,
    )
    .await?;
    // Capture each customer's active window before `scenario.customers` is consumed below. A
    // customer starting later has no usage yet.
    let mut customer_windows: HashMap<String, (NaiveDate, NaiveDate)> = scenario
        .customers
        .iter()
        .map(|c| (c.name.clone(), customer_active_window(c, now)))
        .filter(|(_, (start, _))| *start <= now)
        .collect();

    let quote_specs = scenario.quotes.clone();
    // A converted quote's subscription is used from its start, like any other.
    for spec in quote_specs.iter().filter(|q| q.convert) {
        let Some(start) = spec.starts_on.filter(|start| *start <= now) else {
            continue;
        };
        customer_windows
            .entry(spec.customer.clone())
            .and_modify(|(from, to)| {
                *from = (*from).min(start);
                *to = now;
            })
            .or_insert((start, now));
    }

    *stage = SeedStage::Usage;
    // Ingest synthetic usage BEFORE creating subscriptions: the backdated
    // subscriptions' catch-up bills arrears usage from a live ClickHouse query, so
    // the events must already be materialized or every historical usage line
    // computes to zero. Awaited (with a bounded wait), not spawned.
    if let Some(program) = &scenario.credits {
        let metric = created_metrics
            .iter()
            .find(|m| m.code == program.usage_metric_code)
            .ok_or(StoreError::ValueNotFound(format!(
                "Metric was not found {}",
                program.usage_metric_code
            )))?;
        let connector_id = credits::connect_gateway(store, tenant.id, &invoicing_entity).await?;
        credits::connect_bank_account(store, tenant.id, &invoicing_entity, &scenario.plans).await?;
        let usage = credits::history_usage(
            &scenario.customers,
            &scenario.plans,
            &scenario.credit_units,
            &customer_map,
            as_of,
        )?;
        credits::ingest_history_usage(services, tenant, metric, &usage).await?;
        *stage = SeedStage::BillingHistory;
        replay::replay_history(replay::HistoryReplay {
            store,
            services,
            tenant_id: tenant.id,
            scenario: &scenario,
            plans: &plan_map,
            credit_units: &credit_units,
            connector_id,
            customers: &customer_map,
            usage: &usage,
        })
        .await?;
    } else {
        let samples: HashMap<String, scenarios::domain::UsageSample> = scenario
            .metrics
            .iter()
            .filter_map(|m| m.usage.clone().map(|sample| (m.code.clone(), sample)))
            .collect();
        backfill_usage(
            services,
            tenant,
            &created_metrics,
            &samples,
            &customer_map,
            &customer_windows,
            &staged,
            now,
        )
        .await;
    }

    *stage = SeedStage::Subscriptions;
    let mut subscriptions_to_create = vec![];
    // Each subscription's spec, for what happens to it once created: its changes, then its
    // churn. One that churns is created open-ended and then cancelled with a backdated effective
    // date, so it emits a real Churn MRR movement; a plain `end_date` only completes it.
    let mut planned: HashMap<
        (CustomerId, PlanVersionId, NaiveDate),
        (
            &scenarios::domain::Customer,
            &scenarios::domain::Subscription,
        ),
    > = HashMap::new();

    for customer in &scenario.customers {
        let customer_id = customer_map
            .get(&customer.name)
            .ok_or(StoreError::ValueNotFound(format!(
                "Customer was not found : {}",
                &customer.name
            )))?;

        for sub in &customer.subscriptions {
            let plan = plan_map
                .get(&sub.plan_name)
                .ok_or(StoreError::ValueNotFound(format!(
                    "Plan was not found : {}",
                    &sub.plan_name
                )))?;

            if sub.end_date.is_some() || !sub.changes.is_empty() {
                planned.insert(
                    (*customer_id, plan.version.id, sub.start_date),
                    (customer, sub),
                );
            }

            let subscription = store_domain::SubscriptionNew {
                customer_id: *customer_id,
                activation_condition: SubscriptionActivationCondition::OnStart,
                offer: Default::default(),
                trial: meteroid_domain::trials::TrialRequest::from_days(sub.trial_days, None),
                billing_day_anchor: None,
                plan_version_id: plan.version.id,
                net_terms: None,
                invoice_memo: None,
                start_date: sub.start_date,
                end_date: None,
                payment_methods_config: None,
                billing_start_date: None,
                auto_advance_invoices: true,
                charge_automatically: false,
                purchase_order: None,
                backdate_invoices: true,
                skip_checkout_session: false,
                skip_past_invoices: false,
                resource_id: None,
                custom_properties: serde_json::Value::Null,
                external_id: None,
            };

            let parameterized_components = sub
                .seats
                .and_then(|seats| {
                    plan.price_components
                        .iter()
                        .find(|c| c.name.eq_ignore_ascii_case("Seats"))
                        .map(
                            |c| store_domain::subscription_components::ComponentParameterization {
                                component_id: c.id,
                                parameters:
                                    store_domain::subscription_components::ComponentParameters {
                                        initial_slot_count: Some(seats),
                                        billing_period: None,
                                        committed_capacity: None,
                                    },
                            },
                        )
                })
                .into_iter()
                .collect::<Vec<_>>();
            let overridden_components = sub
                .overrides
                .iter()
                .map(|component| {
                    component_override(
                        component,
                        plan,
                        &created_metrics,
                        &customer.currency,
                        &unit_ids,
                    )
                })
                .collect::<StoreResult<Vec<_>>>()?;
            let price_components = (!parameterized_components.is_empty()
                || !overridden_components.is_empty())
            .then_some(
                store_domain::subscription_components::CreateSubscriptionComponents {
                    parameterized_components,
                    overridden_components,
                    extra_components: vec![],
                    remove_components: vec![],
                },
            );

            let add_ons = {
                let items: Vec<store_domain::subscription_add_ons::CreateSubscriptionAddOn> = sub
                    .add_ons
                    .iter()
                    .filter_map(|r| {
                        add_on_ids
                            .get(&(r.name.clone(), customer.currency.clone()))
                            .map(|id| store_domain::subscription_add_ons::CreateSubscriptionAddOn {
                                add_on_id: *id,
                                customization:
                                    store_domain::subscription_add_ons::SubscriptionAddOnCustomization::None,
                                quantity: r.quantity as i32,
                            })
                    })
                    .collect();
                (!items.is_empty()).then_some(
                    store_domain::subscription_add_ons::CreateSubscriptionAddOns { add_ons: items },
                )
            };

            let minimum_override = sub
                .minimum
                .as_ref()
                .map(|m| minimum_override(m, &customer.currency, &product_by_name))
                .transpose()?;

            let coupons = sub
                .coupons
                .iter()
                .map(|code| {
                    coupon_ids
                        .get(code)
                        .map(|id| CreateSubscriptionCoupon { coupon_id: *id })
                })
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| {
                    StoreError::ValueNotFound(format!("{} names an unknown coupon", customer.name))
                })?;

            subscriptions_to_create.push(store_domain::CreateSubscription {
                currency: None,
                portal: None,
                subscription,
                option: sub
                    .option
                    .map(|alias| PlanOptionRef::Alias(alias.to_owned())),
                price_components,
                add_ons,
                coupons: (!coupons.is_empty()).then_some(CreateSubscriptionCoupons { coupons }),
                entitlements: vec![],
                minimum_override,
                drop_minimum: false,
                phases: None,
                term: sub.term.as_ref().map(creation_term).unwrap_or_default(),
            });
        }
    }

    let created_subs = services
        .insert_subscription_batch(Actor::System, subscriptions_to_create, tenant.id)
        .await?;

    // After the subscriptions, whose first invoice would otherwise count on credit dated after it.
    if let Err(e) = account_credit::seed_account_credit(&account_credit::AccountCredit {
        store,
        services,
        tenant_id: tenant.id,
        scenario: &scenario,
        credit_units: &credit_units,
        customers: &customer_map,
        as_of,
    })
    .await
    {
        log::warn!(
            "sandbox seed: customer credit failed for tenant {}: {e:?}",
            tenant.id
        );
    }
    // What each customer changed, then its churn, in time order: a past change is made once its
    // subscription is billed up to it, and drawing the credit granted by then.
    let changes = changes::Changes {
        store,
        services,
        tenant_id: tenant.id,
        plans: &plan_map,
        metrics: &created_metrics,
        credit_units: &unit_ids,
        today: now,
    };
    let seeded: Vec<_> = created_subs
        .iter()
        .filter_map(|cs| {
            planned
                .get(&(cs.customer_id, cs.plan_version_id, cs.start_date))
                .map(|(customer, sub)| (cs, *customer, *sub))
        })
        .collect();
    // One time order across subscriptions, so the documents they issue follow business time.
    let mut timeline: Vec<_> = seeded
        .iter()
        .flat_map(|(cs, customer, sub)| {
            sub.timed_changes()
                .into_iter()
                .map(move |(change, timing)| (change.on, cs.id, *customer, *sub, change, timing))
        })
        .collect();
    timeline.sort_by_key(|(on, ..)| *on);
    for (_, subscription_id, customer, sub, change, timing) in timeline {
        changes
            .make(customer, sub, subscription_id, change, timing)
            .await?;
    }
    for (cs, _, sub) in &seeded {
        // Cancelled on its end date: a backdated one emits a real Churn MRR movement, a future one
        // stays a pending scheduled cancellation.
        let Some(end) = sub.end_date else {
            continue;
        };
        let last_change = sub.changes.last().map(|change| change.on);
        let reason = Some(
            sub.end_reason
                .unwrap_or("Churned (sandbox seed)")
                .to_string(),
        );
        let effective_at = CancellationEffectiveAt::Date(end);
        if end <= now {
            let requested = churn_requested_at(last_change.unwrap_or(cs.start_date), end);
            services
                .cancel_subscription_at(
                    Actor::System,
                    cs.id,
                    tenant.id,
                    reason,
                    effective_at,
                    requested,
                )
                .await?;
        } else {
            services
                .cancel_subscription(Actor::System, cs.id, tenant.id, reason, effective_at)
                .await?;
        }
    }
    // Signed ahead of their start and cancelled with notice, as a real book reads: a target's
    // past days then show what billing knew before it happened.
    if let Err(e) = store.backdate_sandbox_signatures(tenant.id).await {
        log::warn!(
            "sandbox seed: backdating signatures failed for tenant {}: {e:?}",
            tenant.id
        );
    }

    // Quotes and the edition's demo extras are best effort: a failure must not fail
    // tenant creation.
    let template_ids = match &scenario.quote_template_writer {
        Some(writer) => {
            seed_quote_templates(
                store,
                writer.as_ref(),
                tenant.id,
                &scenario.quote_templates,
                &plan_map,
            )
            .await
        }
        None => HashMap::new(),
    };
    // The edition writing quote templates is the one recording revisions (CPQ).
    let quote_revisions = scenario.quote_template_writer.is_some();
    seed_quotes(
        store,
        services,
        tenant.id,
        &quote_specs,
        &scenario.quote_templates,
        &template_ids,
        &scenario.customers,
        &customer_map,
        &plan_map,
        quote_revisions,
    )
    .await;
    analytics
        .sandbox_seeded(
            store,
            &SeededSandbox {
                tenant_id: tenant.id,
                template: scenario.template,
                plans: &plan_map,
                metrics: &created_metrics,
                signal_plans: &scenario.signal_plans,
            },
        )
        .await;
    // Revisions come last, so the subscriptions and quotes keep the version they were made on.
    if let Err(e) = publish_revisions(store, tenant.id, revisions, &add_on_ids).await {
        log::warn!(
            "sandbox seed: plan revisions failed for tenant {}: {e:?}",
            tenant.id
        );
    }

    // The seeded history is back-dated, so analytics catch up on it now rather than never.
    // `from` is clamped so the re-derive never rewinds more than ~366 days.
    let earliest = customer_windows
        .values()
        .map(|(start, _)| *start)
        .min()
        .unwrap_or(now);
    let floor = now.checked_sub_days(Days::new(366)).unwrap_or(now);
    analytics
        .tenant_history_written(store, tenant.id, earliest.max(floor))
        .await;

    // Targets are seeded by the sandbox warmup, once analytics has the tenant's history: they are
    // set against the actuals of past months.

    // Past invoices are generated and settled asynchronously by the billing and
    // sandbox-maintenance workers, not here.

    Ok(())
}

/// The day a customer signed up: the day before it signed its first subscription, which a
/// seeded sandbox dates a week ahead of the start (`backdate_sandbox_signatures`); never after
/// today, so a customer starting later already exists.
fn customer_signed_up(earliest_start: NaiveDate, today: NaiveDate) -> NaiveDate {
    let signed = earliest_start
        .checked_sub_days(Days::new(SIGNED_DAYS_AHEAD))
        .unwrap_or(earliest_start)
        .min(today);
    signed.checked_sub_days(Days::new(1)).unwrap_or(signed)
}

/// How far ahead of its start a seeded subscription is signed.
const SIGNED_DAYS_AHEAD: u64 = 7;

/// When a past churn ending on `end` was requested: with notice, never before `start` (its
/// subscription's or last change's) nor at seed time. Requested after its day, it would bill as a
/// backdated cancellation (R-016), its credit note issued at seed time instead of at its ending.
fn churn_requested_at(start: NaiveDate, end: NaiveDate) -> chrono::DateTime<Utc> {
    let requested_on = end
        .checked_sub_days(Days::new(CHURN_NOTICE_DAYS))
        .unwrap_or(end)
        .max(start)
        .min(end);
    Timezone::UTC.start_of(requested_on)
}

const CHURN_NOTICE_DAYS: u64 = 12;

fn creation_term(term: &scenarios::domain::TermSpec) -> store_domain::CreationTerm {
    store_domain::CreationTerm::Own(quote_term(term))
}

fn quote_term(term: &scenarios::domain::TermSpec) -> store_domain::subscription_phases::QuoteTerm {
    store_domain::subscription_phases::QuoteTerm {
        term_months: term.months,
        auto_renew: term.auto_renew,
        renewal_months: term.renewal_months,
        notice_days: term.notice_days,
        uplift_percent: term.uplift_percent,
        cancellation: Default::default(),
    }
}

/// Each customer's arrival as its acquisition: the channel, the first touch before it signed
/// up, and the motion or partner where they were told.
async fn record_arrivals(
    store: &Store,
    tenant_id: TenantId,
    customers: &[scenarios::domain::Customer],
    ids: &HashMap<String, CustomerId>,
    signed_up: &HashMap<String, NaiveDate>,
) -> StoreResult<()> {
    use meteroid_domain::customer_acquisition::{AcquisitionInput, Arrival, FirstTouch};
    use meteroid_store::repositories::customer_acquisition::CustomerAcquisitionInterface;
    for customer in customers {
        let Some(spec) = &customer.acquisition else {
            continue;
        };
        let customer_id = *ids.get(&customer.name).ok_or_else(|| {
            StoreError::ValueNotFound(format!("Customer was not found {}", customer.name))
        })?;
        let touched_at = signed_up
            .get(&customer.name)
            .and_then(|day| day.checked_sub_days(Days::new(u64::from(spec.touched_days_before))))
            .map(|day| Timezone::UTC.start_of(day).naive_utc() + chrono::Duration::hours(10));
        let text = |value: Option<&'static str>| value.map(str::to_string);
        store
            .record_customer_arrival(
                tenant_id,
                customer_id,
                Arrival {
                    via: spec.via,
                    acquisition: AcquisitionInput {
                        touch: FirstTouch {
                            source: text(spec.source),
                            medium: text(spec.medium),
                            campaign: text(spec.campaign),
                            content: text(spec.content),
                            term: text(spec.term),
                            landing_page: text(spec.landing_page),
                            referrer: text(spec.referrer),
                            touched_at,
                        },
                        motion: spec.motion,
                        partner: text(spec.partner),
                    },
                },
            )
            .await?;
    }
    Ok(())
}

/// Creates the scenario's rate cards with their rates: the price cards by code.
async fn create_rate_cards(
    store: &Store,
    tenant_id: TenantId,
    cards: &[scenarios::domain::RateCardSpec],
    metrics: &[store_domain::BillableMetric],
    today: NaiveDate,
) -> StoreResult<HashMap<String, RateCardId>> {
    let mut ids = HashMap::new();
    for card in cards {
        let metric = metrics.iter().find(|m| m.code == card.metric_code).ok_or(
            StoreError::ValueNotFound(format!("Metric was not found {}", card.metric_code)),
        )?;
        let created = store
            .create_rate_card(
                Actor::System,
                RateCardNew {
                    tenant_id,
                    code: card.code.to_string(),
                    name: card.name.to_string(),
                    metric_id: metric.id,
                    dimensions: card.dimensions.iter().map(|d| d.to_string()).collect(),
                    denomination: RateCardDenomination::Money,
                    unit_size: card.unit_size,
                    // Usage a price card cannot rate is held; a cost card leaves it uncosted.
                    on_unmatched: match card.purpose {
                        RateCardPurpose::Price => RateCardUnmatched::Hold,
                        RateCardPurpose::Cost => RateCardUnmatched::Ignore,
                    },
                    purpose: card.purpose,
                },
            )
            .await?;
        let rates = card
            .rates
            .iter()
            .flat_map(|row| {
                row.rates
                    .iter()
                    .map(move |(currency, rate)| RateCardRateInput {
                        key: row.key.iter().map(|p| p.to_string()).collect(),
                        currency: Some(currency.to_string()),
                        rate: *rate,
                        label: row.label.map(str::to_string),
                    })
            })
            .collect();
        // From a day before the subscriptions, which would otherwise hold their usage unrated.
        store
            .set_rate_card_rates(
                Actor::System,
                tenant_id,
                created.id,
                RateCardRatesSet {
                    effective_from: Some(card.effective_from),
                    rates,
                    remove: vec![],
                },
                today,
            )
            .await?;
        log::info!("Created rate card '{}'", card.name);
        if card.purpose == RateCardPurpose::Price {
            ids.insert(card.code.to_string(), created.id);
        }
    }
    Ok(ids)
}

/// The products features belong to, by name, created ahead of the plans so a plan's
/// entitlements can name those features; the plans then sell the same products.
async fn create_feature_products(
    store: &Store,
    tenant_id: TenantId,
    product_family_id: ProductFamilyId,
    scenario: &scenarios::domain::Scenario,
    metrics: &[store_domain::BillableMetric],
    credit_units: &HashMap<String, common_domain::ids::CreditUnitId>,
) -> StoreResult<HashMap<String, ProductId>> {
    let mut products = HashMap::new();
    for wanted in scenario.features.iter().filter_map(|f| f.product) {
        if products.contains_key(wanted) {
            continue;
        }
        let (plan, component) = scenario
            .plans
            .iter()
            .find_map(|plan| {
                plan.components
                    .iter()
                    .find(|c| c.name == wanted)
                    .map(|c| (plan, c))
            })
            .ok_or_else(|| StoreError::ValueNotFound(format!("No plan sells {wanted}")))?;
        let store_domain::price_components::ProductRef::New { name, .. } = component
            .to_domain(metrics, &plan.currency, credit_units)?
            .product_ref
        else {
            continue;
        };
        let product = store
            .create_product(
                Actor::System,
                store_domain::ProductNew {
                    name: name.clone(),
                    description: None,
                    tenant_id,
                    family_id: product_family_id,
                    catalog: true,
                    tax_category_id: None,
                    icon: None,
                    color: None,
                },
            )
            .await?;
        products.insert(name, product.id);
    }
    Ok(products)
}

/// Defines the customer custom properties the scenario's customers hold, so they show and keep
/// on an edit: one with options picks among them.
async fn define_customer_properties(
    store: &Store,
    tenant_id: TenantId,
    properties: &[scenarios::domain::CustomerPropertySpec],
) -> StoreResult<()> {
    use meteroid_domain::custom_property_definitions::{
        CustomPropertyDefinitionNew, PropertyConfig, SelectOption,
    };
    use meteroid_domain::enums::{CustomPropertyEntityType, CustomPropertyType};
    for (order, property) in properties.iter().enumerate() {
        let options: Vec<SelectOption> = property
            .options
            .iter()
            .map(|value| SelectOption {
                value: (*value).to_string(),
                label: None,
            })
            .collect();
        store
            .insert_custom_property_definition(CustomPropertyDefinitionNew {
                tenant_id,
                entity_type: CustomPropertyEntityType::Customer,
                key: property.key.to_string(),
                name: property.name.to_string(),
                description: None,
                property_type: if options.is_empty() {
                    CustomPropertyType::Text
                } else {
                    CustomPropertyType::SingleSelect
                },
                config: PropertyConfig {
                    options: (!options.is_empty()).then_some(options),
                    ..Default::default()
                },
                required: false,
                default_value: None,
                display_order: order as i32,
            })
            .await?;
        log::info!("Defined customer property '{}'", property.key);
    }
    Ok(())
}

/// Creates the scenario's coupons on its plans, by code.
async fn create_coupons(
    store: &Store,
    tenant_id: TenantId,
    coupons: &[scenarios::domain::CouponSpec],
    plans: &HashMap<String, FullPlan>,
) -> StoreResult<HashMap<&'static str, CouponId>> {
    let mut ids = HashMap::new();
    for coupon in coupons {
        let plan_ids = coupon
            .plans
            .iter()
            .map(|name| {
                plans.get(*name).map(|p| p.plan.id).ok_or_else(|| {
                    StoreError::ValueNotFound(format!("Plan was not found : {name}"))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let created = store
            .create_coupon_with_terms(
                Actor::System,
                CouponNew {
                    code: coupon.code.to_string(),
                    description: coupon.name.to_string(),
                    tenant_id,
                    terms: CouponDiscount::Percentage(coupon.percent_off).into(),
                    expires_at: coupon
                        .expires_on
                        .map(|day| Timezone::UTC.start_of(day).naive_utc()),
                    redemption_limit: coupon.redemption_limit.map(|n| n as i32),
                    recurring_value: None,
                    reusable: false,
                    plan_ids,
                },
                CouponOptions {
                    add_on_ids: vec![],
                    eligibility: coupon.eligibility.clone(),
                    valid_from: coupon
                        .valid_from
                        .map(|day| Timezone::UTC.start_of(day).naive_utc()),
                    fixed_amounts: Default::default(),
                    duration_months: coupon.months.map(|n| n as i32),
                    charges: Default::default(),
                },
            )
            .await?;
        log::info!("Created coupon '{}'", coupon.name);
        ids.insert(coupon.code, created.id);
    }
    Ok(ids)
}

/// Fills the cells of `prices.currency` of a draft plan's components, matched by name.
/// Whether `pricing` bills on a cadence of its own, as options by cadence split it.
async fn create_offers(
    services: &Services,
    tenant_id: TenantId,
    offers: &[OfferSpec],
) -> StoreResult<()> {
    use meteroid_domain::offers::{
        GrantAnchor, GrantCredit, GrantDefinition, GrantDiscount, GrantDuration, GrantWindow,
        OfferGrantNew, OfferNew, OfferTrial,
    };
    use meteroid_domain::trials::{TrialEligibility, TrialEndAction, TrialWithoutCard};
    for offer in offers {
        let window = |duration| GrantWindow {
            anchor: GrantAnchor::BillingStart,
            duration,
        };
        let discount = offer.percent_off.map(|(percent, months)| OfferGrantNew {
            window: window(GrantDuration::Months(months)),
            definition: GrantDefinition::Discount(GrantDiscount {
                discount: CouponDiscount::Percentage(percent),
                fixed_amounts: Default::default(),
                add_on_ids: vec![],
            }),
        });
        let credit = offer.credit.map(|(currency, amount)| OfferGrantNew {
            window: window(GrantDuration::Forever),
            definition: GrantDefinition::Credit(GrantCredit {
                currency: currency.to_string(),
                amount,
                scope: Default::default(),
                amounts: Default::default(),
            }),
        });
        services
            .create_offer(
                tenant_id,
                OfferNew {
                    name: offer.name.to_string(),
                    description: Some(offer.description.to_string()),
                    trial: offer.trial_days.map(|days| OfferTrial {
                        days,
                        free: true,
                        trial_plan_id: None,
                        card_required: false,
                        end_action: TrialEndAction::Convert,
                        without_card: TrialWithoutCard::default(),
                    }),
                    grants: discount.into_iter().chain(credit).collect(),
                    eligibility: TrialEligibility::Offer,
                },
            )
            .await?;
        log::info!("Created offer '{}'", offer.name);
    }
    Ok(())
}

fn has_cadence(pricing: &Pricing) -> bool {
    !matches!(pricing, Pricing::Usage(_) | Pricing::OneTime { .. })
}

/// A plan's options by cadence, and its charges priced on several cadences, by name.
#[derive(Default)]
struct CadenceOptions {
    options: Vec<(BillingPeriodEnum, PlanOption)>,
    switching: Vec<String>,
}

/// An option of each of `cadences` on the draft `plan`: its default renamed after the first, a
/// copy of it for each other; a charge of `components` priced on several cadences keeps in each
/// option the prices of its cadence only. None for a plan of one option.
async fn cadence_options(
    store: &Store,
    tenant_id: TenantId,
    plan: &FullPlan,
    cadences: &[BillingPeriodEnum],
    components: &[scenarios::domain::PriceComponent],
    metrics: &[store_domain::BillableMetric],
    credit_units: &HashMap<String, common_domain::ids::CreditUnitId>,
) -> StoreResult<CadenceOptions> {
    let Some((first, others)) = cadences.split_first() else {
        return Ok(CadenceOptions::default());
    };
    let name = |cadence: &BillingPeriodEnum| format!("{cadence:?}");
    let alias = |cadence: &BillingPeriodEnum| name(cadence).to_ascii_lowercase();
    // Creating the plan may already have derived these options from its cadences.
    let existing = store.list_plan_options(tenant_id, plan.version.id).await?;
    let default = existing
        .first()
        .cloned()
        .ok_or_else(|| StoreError::ValueNotFound(format!("{} has no option", plan.plan.name)))?;
    let named = |cadence: &BillingPeriodEnum| {
        existing
            .iter()
            .find(|option| option.alias == alias(cadence))
            .cloned()
    };
    let first_option = match named(first) {
        Some(option) => option,
        None => {
            store
                .update_plan_option(
                    tenant_id,
                    default.id,
                    Some(name(first)),
                    Some(alias(first)),
                    None,
                )
                .await?
        }
    };
    let mut options = vec![(*first, first_option)];
    for cadence in others {
        let option = match named(cadence) {
            Some(option) => option,
            None => {
                store
                    .create_plan_option(
                        tenant_id,
                        plan.version.id,
                        name(cadence),
                        Some(alias(cadence)),
                        None,
                    )
                    .await?
            }
        };
        options.push((*cadence, option));
    }
    let mut switching = vec![];
    for component in components {
        let prices: Vec<store_domain::price_components::PriceInput> = component
            .to_domain(metrics, &plan.version.currency, credit_units)?
            .prices
            .into_iter()
            .filter_map(|entry| match entry {
                store_domain::price_components::PriceEntry::New(price) => Some(price),
                store_domain::price_components::PriceEntry::Existing(_) => None,
            })
            .collect();
        if !switches(&prices) {
            continue;
        }
        switching.push(component.name.clone());
        let target = plan
            .price_components
            .iter()
            .find(|c| c.name == component.name)
            .ok_or_else(|| {
                StoreError::ValueNotFound(format!(
                    "Plan {} has no component {}",
                    plan.plan.name, component.name
                ))
            })?;
        for (cadence, option) in &options {
            store
                .clear_component_price(
                    tenant_id,
                    target.id,
                    vec![option.id],
                    plan.version.currency.clone(),
                )
                .await?;
            for price in prices.iter().filter(|p| p.cadence == *cadence) {
                store
                    .set_component_price(tenant_id, target.id, vec![option.id], price.clone())
                    .await?;
            }
        }
    }
    Ok(CadenceOptions { options, switching })
}

/// Whether a charge's `prices` bill on several cadences, one per option.
fn switches(prices: &[store_domain::price_components::PriceInput]) -> bool {
    let mut cadences: Vec<BillingPeriodEnum> = prices
        .iter()
        .filter(|p| has_cadence(&p.pricing))
        .map(|p| p.cadence)
        .collect();
    cadences.sort();
    cadences.dedup();
    cadences.len() > 1
}

/// `prices` set on `plan`'s charges: in every option, but a charge priced on several cadences
/// in the option of each price's cadence.
async fn price_in_currency(
    store: &Store,
    tenant_id: TenantId,
    plan: &FullPlan,
    prices: &scenarios::domain::CurrencyPrices,
    options: &CadenceOptions,
    metrics: &[store_domain::BillableMetric],
    credit_units: &HashMap<String, common_domain::ids::CreditUnitId>,
) -> StoreResult<()> {
    for component in &prices.components {
        let target = plan
            .price_components
            .iter()
            .find(|c| c.name == component.name)
            .ok_or_else(|| {
                StoreError::ValueNotFound(format!(
                    "Plan {} has no component {}",
                    plan.plan.name, component.name
                ))
            })?;
        let own: Vec<store_domain::price_components::PriceInput> = component
            .to_domain(metrics, prices.currency, credit_units)?
            .prices
            .into_iter()
            .filter_map(|entry| match entry {
                store_domain::price_components::PriceEntry::New(price) => Some(price),
                store_domain::price_components::PriceEntry::Existing(_) => None,
            })
            .collect();
        let per_option = options.switching.contains(&component.name);
        for price in own {
            let targets: Vec<_> = if per_option {
                options
                    .options
                    .iter()
                    .filter(|(cadence, _)| *cadence == price.cadence)
                    .map(|(_, option)| option.id)
                    .collect()
            } else {
                vec![]
            };
            if per_option && targets.is_empty() {
                continue;
            }
            store
                .set_component_price(tenant_id, target.id, targets, price)
                .await?;
        }
    }
    Ok(())
}

/// The plan component named like `component`, priced as `component` for one subscription.
fn component_override(
    component: &scenarios::domain::PriceComponent,
    plan: &FullPlan,
    metrics: &[store_domain::BillableMetric],
    currency: &str,
    credit_units: &HashMap<String, common_domain::ids::CreditUnitId>,
) -> StoreResult<store_domain::subscription_components::ComponentOverride> {
    let replaced = plan
        .price_components
        .iter()
        .find(|c| c.name == component.name)
        .ok_or_else(|| {
            StoreError::ValueNotFound(format!(
                "Plan {} has no component {}",
                plan.plan.name, component.name
            ))
        })?;
    let price_entry = component
        .to_domain(metrics, currency, credit_units)?
        .prices
        .into_iter()
        .next()
        .ok_or_else(|| {
            StoreError::InvalidArgument(format!("{} override has no price", component.name))
        })?;
    Ok(store_domain::subscription_components::ComponentOverride {
        component_id: replaced.id,
        name: component.name.clone(),
        price_entry,
    })
}

/// A destination-country VAT line for a customer, applied via the default Manual
/// tax resolver. Returns empty (no tax) for non-VAT countries like the US.
fn country_vat_taxes(
    billing_address: &Option<store_domain::Address>,
) -> Vec<store_domain::CustomerTaxRate> {
    let Some(country) = billing_address.as_ref().and_then(|a| a.country.as_ref()) else {
        return vec![];
    };
    let rate = match country.to_string().as_str() {
        "FR" => dec!(0.20),
        "DE" => dec!(0.19),
        "GB" => dec!(0.20),
        "ES" => dec!(0.21),
        "IT" => dec!(0.22),
        "NL" => dec!(0.21),
        "BE" => dec!(0.21),
        "IE" => dec!(0.23),
        "AT" => dec!(0.20),
        "SE" => dec!(0.25),
        "FI" => dec!(0.24),
        "DK" => dec!(0.25),
        "PL" => dec!(0.23),
        "PT" => dec!(0.23),
        _ => return vec![],
    };
    vec![store_domain::CustomerTaxRate {
        tax_code: "VAT".to_string(),
        name: "VAT".to_string(),
        rate,
    }]
}

/// A customer's usage window: earliest subscription start to the latest end
/// (capped at today), or today if any subscription is still open-ended.
fn customer_active_window(
    customer: &scenarios::domain::Customer,
    today: NaiveDate,
) -> (NaiveDate, NaiveDate) {
    let start = customer
        .subscriptions
        .iter()
        .map(|s| s.start_date)
        .min()
        .unwrap_or(today);
    let end = if customer.subscriptions.iter().any(|s| s.end_date.is_none()) {
        today
    } else {
        customer
            .subscriptions
            .iter()
            .filter_map(|s| s.end_date)
            .max()
            .unwrap_or(today)
            .min(today)
    };
    (start, end.max(start))
}

/// Synthetic usage backfill. Generation is synchronous and fast; ingestion is
/// awaited (not spawned) and followed by a bounded wait for the events to become
/// queryable in ClickHouse. The subscriptions created next bill their backdated
/// arrears usage from a live query, so if the events aren't materialized yet every
/// historical usage line silently computes to zero. Degrades gracefully: if the
/// metering pipeline is unavailable we give up after the cap and let usage stay
/// empty rather than blocking tenant creation indefinitely.
#[allow(clippy::too_many_arguments)]
async fn backfill_usage(
    services: &Services,
    tenant: &Tenant,
    metrics: &[store_domain::BillableMetric],
    samples: &HashMap<String, scenarios::domain::UsageSample>,
    customer_map: &HashMap<String, CustomerId>,
    windows: &HashMap<String, (NaiveDate, NaiveDate)>,
    staged: &HashMap<String, StagedUsage>,
    today: NaiveDate,
) {
    use store_domain::BillingMetricAggregateEnum as Agg;
    let tenant_id = tenant.id;

    let mut events: Vec<Contribution> = Vec::new();
    for metric in metrics {
        let value_key = metric
            .aggregation_key
            .clone()
            .unwrap_or_else(|| "value".to_string());
        let is_gauge = matches!(
            metric.aggregation_type,
            Agg::Max | Agg::Min | Agg::Mean | Agg::Latest
        );
        let stream = usage::stream_for(&metric.code, &value_key, is_gauge, 18);
        let stream = match samples.get(&metric.code) {
            Some(sample) => sampled(stream, sample),
            None => stream,
        };
        for (name, id) in customer_map {
            let Some((start, end)) = windows.get(name) else {
                continue;
            };
            let customer = usage::UsageCustomer {
                customer_id: *id,
                scale: usage::scale_for(*id),
                start: *start,
                end: (*end).min(today),
                seed: usage::seed_for(*id, &stream.metric_code),
            };
            events.extend(
                customer_events(&stream, &customer, staged.get(name), today)
                    .into_iter()
                    .map(|e| Contribution {
                        customer_id: e.customer_id,
                        day: Timezone::UTC.day_of(e.timestamp.and_utc()),
                        value: match metric.aggregation_type {
                            Agg::Count => Decimal::ONE,
                            _ => e
                                .properties
                                .iter()
                                .find(|(k, _)| *k == value_key)
                                .and_then(|(_, v)| v.parse().ok())
                                .unwrap_or_default(),
                        },
                        event: usage::to_ingest_event(e),
                    }),
            );
        }
    }

    if events.is_empty() {
        return;
    }

    let client = services.usage_clients();
    log::info!(
        "sandbox usage backfill: generated {} events for tenant {tenant_id}",
        events.len()
    );
    let ingested: Vec<Event> = events.iter().map(|c| c.event.clone()).collect();
    usage::ingest_all(client.clone(), tenant_id, tenant.keep_last_events, ingested).await;
    // Best-effort, as the backfill is: a missing metering pipeline must not block the tenant.
    if let Err(short) = await_usage_materialized(
        client.as_ref(),
        tenant_id,
        &expected_totals(metrics, &events, today),
        usage_wait::DEMO_USAGE_WAIT,
    )
    .await
    {
        log::warn!(
            "sandbox usage backfill: usage not fully queryable for tenant {tenant_id}; \
             historical usage lines may be short: {}",
            short.join("; ")
        );
    }
}

/// `stream` generating the events `sample` describes.
fn sampled(
    stream: usage::UsageStream,
    sample: &scenarios::domain::UsageSample,
) -> usage::UsageStream {
    let dimensions = sample
        .properties
        .iter()
        .map(|property| usage::Dimension {
            key: property.key.to_string(),
            values: property.values.iter().map(|(v, _)| v.to_string()).collect(),
            weights: property.values.iter().map(|(_, w)| *w).collect(),
        })
        .collect();
    stream.with_events(sample.min, sample.max, dimensions)
}

/// A generated event with what it adds to its metric's total.
struct Contribution {
    customer_id: CustomerId,
    day: NaiveDate,
    value: Decimal,
    event: Event,
}

/// Per customer and summable metric, what its generated events add up to.
fn expected_totals(
    metrics: &[store_domain::BillableMetric],
    events: &[Contribution],
    today: NaiveDate,
) -> Vec<ExpectedUsage> {
    use store_domain::BillingMetricAggregateEnum as Agg;

    let mut totals: HashMap<(CustomerId, String), (Decimal, NaiveDate)> = HashMap::new();
    for c in events {
        let entry = totals
            .entry((c.customer_id, c.event.code.clone()))
            .or_insert((Decimal::ZERO, c.day));
        entry.0 += c.value;
        entry.1 = entry.1.min(c.day);
    }
    totals
        .into_iter()
        .filter_map(|((customer_id, code), (total, first))| {
            let metric = metrics.iter().find(|m| {
                m.code == code
                    && m.segmentation_matrix.is_none()
                    && m.filters.is_none()
                    && matches!(m.aggregation_type, Agg::Sum | Agg::Count)
            })?;
            Some(ExpectedUsage {
                customer_id,
                metric: metric.clone(),
                period: store_domain::UsagePeriod {
                    start: Timezone::UTC.start_of(first).naive_utc(),
                    end: Timezone::UTC.start_of(today + Days::new(1)).naive_utc(),
                },
                total,
            })
        })
        .collect()
}

/// A staged customer's usage, resolved against its current billing cycle.
#[derive(Clone, Debug, PartialEq)]
enum StagedUsage {
    None,
    /// Generated `metric_code` events stop at the cycle start; the cycle carries `target` units.
    Target {
        metric_code: String,
        cycle: Period,
        target: Decimal,
    },
    /// Keeps every `keep_every`-th generated event inside the cycle.
    Collapse {
        cycle: Period,
        keep_every: usize,
    },
}

fn staged_usage(
    scenario: &scenarios::domain::Scenario,
    today: NaiveDate,
) -> HashMap<String, StagedUsage> {
    scenario
        .customers
        .iter()
        .filter(|c| c.has_staged_usage())
        .filter_map(|c| {
            let resolved = resolve_staged_usage(scenario, c, today);
            if resolved.is_none() {
                log::warn!(
                    "sandbox seed: staged usage of '{}' does not resolve; generating it instead",
                    c.name
                );
            }
            resolved.map(|r| (c.name.clone(), r))
        })
        .collect()
}

fn resolve_staged_usage(
    scenario: &scenarios::domain::Scenario,
    customer: &scenarios::domain::Customer,
    today: NaiveDate,
) -> Option<StagedUsage> {
    let current_cycle = || {
        let sub = customer.current_subscription(today)?;
        Some(find_period_containing_date(
            sub.start_date,
            today,
            &BillingPeriodEnum::Monthly,
            sub.start_date.day(),
        ))
    };
    match &customer.usage {
        UsageProfile::Generated => None,
        UsageProfile::None => Some(StagedUsage::None),
        UsageProfile::CycleUsage {
            metric_code,
            pct_of_limit,
        } => {
            let plan_name = customer.current_subscription(today)?.plan_on(today);
            let plan = scenario.plans.iter().find(|p| p.name == plan_name)?;
            let limit = scenario
                .features
                .iter()
                .filter(|f| f.metric_code() == Some(metric_code.as_str()))
                .find_map(|f| plan.entitlement(&f.code))?
                .limit()?;
            Some(StagedUsage::Target {
                metric_code: metric_code.clone(),
                cycle: current_cycle()?,
                target: limit * Decimal::from(*pct_of_limit) / Decimal::ONE_HUNDRED,
            })
        }
        UsageProfile::Collapse { keep_ratio } => Some(StagedUsage::Collapse {
            cycle: current_cycle()?,
            keep_every: (1.0 / keep_ratio).round().max(1.0) as usize,
        }),
    }
}

/// One customer's events for a metric stream, reshaped by its staged usage.
fn customer_events(
    stream: &usage::UsageStream,
    customer: &usage::UsageCustomer,
    staged: Option<&StagedUsage>,
    today: NaiveDate,
) -> Vec<usage::GeneratedEvent> {
    let generated = || usage::generate_stream(stream, std::slice::from_ref(customer));
    match staged {
        None => generated(),
        Some(StagedUsage::None) => vec![],
        Some(StagedUsage::Target {
            metric_code,
            cycle,
            target,
        }) if *metric_code == stream.metric_code => {
            let mut events: Vec<_> = generated()
                .into_iter()
                .filter(|e| Timezone::UTC.day_of(e.timestamp.and_utc()) < cycle.start)
                .collect();
            events.extend(cycle_target_events(
                stream,
                customer,
                cycle.start,
                *target,
                today,
            ));
            events
        }
        Some(StagedUsage::Target { .. }) => generated(),
        Some(StagedUsage::Collapse { cycle, keep_every }) => {
            let mut in_cycle = 0usize;
            generated()
                .into_iter()
                .filter(|e| {
                    if Timezone::UTC.day_of(e.timestamp.and_utc()) < cycle.start {
                        return true;
                    }
                    in_cycle += 1;
                    (in_cycle - 1).is_multiple_of(*keep_every)
                })
                .collect()
        }
    }
}

/// One midday event per elapsed day of the cycle, summing exactly to `target`; a cycle
/// starting today gets a single event at midnight so it is already counted.
fn cycle_target_events(
    stream: &usage::UsageStream,
    customer: &usage::UsageCustomer,
    cycle_start: NaiveDate,
    target: Decimal,
    today: NaiveDate,
) -> Vec<usage::GeneratedEvent> {
    let elapsed: Vec<NaiveDate> = cycle_start.iter_days().take_while(|d| *d < today).collect();
    let (days, time_of_day) = if elapsed.is_empty() {
        (vec![cycle_start], chrono::Duration::zero())
    } else {
        (elapsed, chrono::Duration::hours(12))
    };
    let per_day = (target / Decimal::from(days.len())).floor();
    let last = days.len() - 1;
    days.into_iter()
        .enumerate()
        .map(|(i, day)| {
            let value = if i == last {
                target - per_day * Decimal::from(last)
            } else {
                per_day
            };
            usage::GeneratedEvent {
                id: format!(
                    "sbx-{}-{:016x}-cycle-{i}",
                    stream.metric_code, customer.seed
                ),
                code: stream.metric_code.clone(),
                customer_id: customer.customer_id,
                timestamp: Timezone::UTC.start_of(day).naive_utc() + time_of_day,
                properties: vec![(
                    stream.value_key().to_string(),
                    value.normalize().to_string(),
                )],
            }
        })
        .collect()
}

fn entitlement_spec(
    entitlement: &scenarios::domain::PlanEntitlementSpec,
    feature_ids: &HashMap<String, FeatureId>,
) -> StoreResult<EntitlementSpec> {
    use scenarios::domain::PlanEntitlementSpec;

    let feature_id =
        feature_ids
            .get(entitlement.feature_code())
            .copied()
            .ok_or(StoreError::ValueNotFound(format!(
                "Feature was not found {}",
                entitlement.feature_code()
            )))?;
    Ok(match entitlement {
        PlanEntitlementSpec::Metered {
            limit,
            warning_pct,
            block,
            ..
        } => replay::limit_row(feature_id, *limit, *block, vec![*warning_pct]),
        PlanEntitlementSpec::Boolean { enabled, .. } => {
            EntitlementSpec::new(feature_id, GrantValue::Boolean(*enabled))
        }
    })
}

fn subunits(amount: Decimal, currency: &str) -> StoreResult<i64> {
    let precision = meteroid_money::iso::find(currency)
        .map(|c| c.exponent as u8)
        .ok_or(StoreError::InvalidArgument(format!(
            "unknown currency {currency}"
        )))?;
    amount
        .to_subunit_opt(precision)
        .ok_or(StoreError::InvalidDecimal.into())
}

/// Scoped to the named product when the catalog has it, else to every component.
fn minimum_override(
    minimum: &MinimumSpec,
    currency: &str,
    product_by_name: &HashMap<String, ProductId>,
) -> StoreResult<(i64, CreateMinimumScope)> {
    let precision = meteroid_money::iso::find(currency)
        .map(|c| c.exponent as u8)
        .unwrap_or(2);
    let amount = minimum
        .amount
        .to_subunit_opt(precision)
        .ok_or(StoreError::InvalidDecimal)?;
    let scope = match minimum
        .product_name
        .as_ref()
        .and_then(|name| product_by_name.get(name))
    {
        Some(product_id) => CreateMinimumScope::Products {
            product_ids: vec![*product_id],
            extra_product_names: vec![],
        },
        None => CreateMinimumScope::AllComponents,
    };
    Ok((amount, scope))
}

/// What a customer's ingested usage of a metric must add up to over a period.
pub(super) struct ExpectedUsage {
    pub customer_id: CustomerId,
    pub metric: store_domain::BillableMetric,
    pub period: store_domain::UsagePeriod,
    pub total: Decimal,
}

/// Waits, at most `within`, until every expected total is queryable, so the billing that
/// follows reads all of the ingested usage. Returns what is still short.
pub(super) async fn await_usage_materialized(
    client: &dyn UsageClient,
    tenant_id: TenantId,
    expected: &[ExpectedUsage],
    within: std::time::Duration,
) -> Result<(), Vec<String>> {
    usage_wait::await_totals(
        expected,
        within,
        |want| want.total,
        |want| format!("{} {}", want.customer_id, want.metric.code),
        |want| {
            client.fetch_total_usage(
                &tenant_id,
                &want.customer_id,
                &want.metric,
                want.period.clone(),
            )
        },
    )
    .await
}

/// A plan version published after the scenario's subscriptions.
struct PlanRevision {
    credit_exhausted_rule: Option<meteroid_domain::credit_exhausted::CreditExhaustedRule>,
    plan_id: common_domain::ids::PlanId,
    name: String,
    first_version_id: PlanVersionId,
    currency: String,
    net_terms: i32,
    entitlements: Vec<meteroid_domain::entitlements::EntitlementSpec>,
    components: Vec<store_domain::PriceComponentNewInternal>,
}

/// Publishes each revision as its plan's active version; add-ons of its currency stay attachable.
async fn publish_revisions(
    store: &Store,
    tenant_id: TenantId,
    revisions: Vec<PlanRevision>,
    add_on_ids: &HashMap<(String, String), AddOnId>,
) -> StoreResult<()> {
    for revision in revisions {
        let attachments = add_on_ids
            .iter()
            .filter(|((_, currency), _)| *currency == revision.currency)
            .map(
                |(_, add_on_id)| store_domain::plan_version_add_ons::PlanVersionAddOnNew {
                    plan_version_id: revision.first_version_id,
                    add_on_id: *add_on_id,
                    price_id: None,
                    self_serviceable: None,
                    max_instances_per_subscription: None,
                    tenant_id,
                },
            )
            .collect();
        store
            .replace_plan_version(
                Actor::System,
                revision.plan_id,
                tenant_id,
                revision.name.clone(),
                None,
                store_domain::PlanVersionNewInternal {
                    is_draft_version: false,
                    trial: None,
                    period_start_day: None,
                    net_terms: revision.net_terms,
                    currency: Some(revision.currency),
                    billing_cycles: None,
                    entitlements: revision.entitlements,
                    tax_inclusive: false,
                    credit_exhausted_rule: revision.credit_exhausted_rule,
                },
                revision.components,
                attachments,
                true,
                None,
            )
            .await?;
        log::info!("Published a new version of plan '{}'", revision.name);
    }
    Ok(())
}

/// Seeds the scenario's quotes, each on its own: one that fails is logged and left out.
#[allow(clippy::too_many_arguments)]
async fn seed_quotes(
    store: &Store,
    services: &Services,
    tenant_id: TenantId,
    quotes: &[scenarios::domain::QuoteSpec],
    templates: &[QuoteTemplateSpec],
    template_ids: &HashMap<&'static str, QuoteTemplateId>,
    customers: &[scenarios::domain::Customer],
    customer_map: &HashMap<String, CustomerId>,
    plan_map: &HashMap<String, FullPlan>,
    quote_revisions: bool,
) {
    for (i, spec) in quotes.iter().enumerate() {
        let seeded = seed_quote(
            store,
            services,
            tenant_id,
            format!("Q-SEED-{:04}", i + 1),
            spec,
            templates,
            template_ids,
            customers,
            customer_map,
            plan_map,
            quote_revisions,
        )
        .await;
        if let Err(e) = seeded {
            log::warn!(
                "sandbox seed: the quote to {} failed for tenant {tenant_id}: {e:?}",
                spec.customer
            );
        }
    }
}

/// Someone signing a seeded quote for its customer.
struct QuoteSigner {
    name: String,
    email: String,
    title: Option<String>,
}

/// A quote written and published as the quote editor does; one to `convert` is then signed
/// through the portal and the app, and converted into its subscription. The plan is re-fetched
/// fully hydrated because `insert_plan` returns an empty products map, which fees resolve from.
#[allow(clippy::too_many_arguments)]
async fn seed_quote(
    store: &Store,
    services: &Services,
    tenant_id: TenantId,
    quote_number: String,
    spec: &scenarios::domain::QuoteSpec,
    templates: &[QuoteTemplateSpec],
    template_ids: &HashMap<&'static str, QuoteTemplateId>,
    customers: &[scenarios::domain::Customer],
    customer_map: &HashMap<String, CustomerId>,
    plan_map: &HashMap<String, FullPlan>,
    quote_revisions: bool,
) -> StoreResult<()> {
    use meteroid_domain::enums::QuoteSignatureLevelEnum;
    use meteroid_domain::quote_signing::SignatureCodeChannel;
    use meteroid_domain::quotes::{
        QuoteCountersigner, QuoteNew, QuotePriceComponentNew, QuoteSchedule, RecipientDetails,
    };

    let unknown = |what: &str, name: &str| {
        StoreError::ValueNotFound(format!("the quote names an unknown {what} {name}"))
    };
    let customer_id = *customer_map
        .get(&spec.customer)
        .ok_or_else(|| unknown("customer", &spec.customer))?;
    let customer = customers
        .iter()
        .find(|c| c.name == spec.customer)
        .ok_or_else(|| unknown("customer", &spec.customer))?;
    let plan = plan_map
        .get(&spec.plan_name)
        .ok_or_else(|| unknown("plan", &spec.plan_name))?;

    let full = store
        .get_full_plan(
            plan.plan.id,
            tenant_id,
            store_domain::plans::PlanVersionFilter::Active,
        )
        .await?;

    // Addressed to its signers, else to the customer, so it reads as a sendable document.
    let signers: Vec<QuoteSigner> = if spec.signers.is_empty() {
        vec![QuoteSigner {
            name: customer.name.clone(),
            email: customer.email.clone(),
            title: None,
        }]
    } else {
        spec.signers
            .iter()
            .map(|signer| QuoteSigner {
                name: signer.name.to_string(),
                email: signer.email(&customer.email),
                title: Some(signer.title.to_string()),
            })
            .collect()
    };
    let recipients = signers
        .iter()
        .map(|signer| RecipientDetails {
            name: signer.name.clone(),
            email: signer.email.clone(),
        })
        .collect();

    // A seeded signer's code is only ever shown by a test-mode workspace, never emailed.
    let codes_shown = spec.verified
        && store
            .signature_code_channels(
                tenant_id,
                &signers.iter().map(|s| s.email.clone()).collect::<Vec<_>>(),
            )
            .await?
            .iter()
            .all(|channel| *channel == SignatureCodeChannel::TestModeDisplay);
    if spec.verified && !codes_shown {
        log::warn!(
            "sandbox seed: tenant {tenant_id} would email signature codes, the quote to {} is \
             signed without one",
            spec.customer
        );
    }
    let signature_level = if codes_shown {
        QuoteSignatureLevelEnum::Verified
    } else {
        QuoteSignatureLevelEnum::Simple
    };

    let units = store
        .get_credit_units_by_ids(
            tenant_id,
            full.price_components
                .iter()
                .flat_map(|pc| pc.credit_unit_ids())
                .collect(),
        )
        .await?;
    let template = spec
        .template
        .and_then(|name| templates.iter().find(|t| t.name == name));
    let quote_id = QuoteId::new();
    let components: Vec<QuotePriceComponentNew> = full
        .price_components
        .iter()
        .filter_map(|pc| {
            let seats = spec
                .seats
                .filter(|_| pc.name.eq_ignore_ascii_case("Seats"))
                .map(
                    |seats| store_domain::subscription_components::ComponentParameters {
                        initial_slot_count: Some(seats),
                        billing_period: None,
                        committed_capacity: None,
                    },
                );
            let resolved = pc.resolve_subscription_fee(&units, seats.as_ref()).ok()?;
            Some(QuotePriceComponentNew {
                name: pc.name.clone(),
                quote_id,
                price_component_id: Some(pc.id),
                product_id: pc.product_id,
                period: resolved.period,
                fee: resolved.fee,
                is_override: false,
                price_id: resolved.price_id,
                example_usage_quantity: None,
                description: None,
                sort_order: 0,
                discount_percent: None,
                list_fee: None,
            })
        })
        .collect();
    let minimum = spec
        .minimum
        .map(|amount| {
            subunits(amount, &full.version.currency)
                .map(|subunit| (subunit, CreateMinimumScope::AllComponents))
        })
        .transpose()?;
    let schedule = spec.term.as_ref().map(|term| QuoteSchedule {
        phases: vec![],
        term: Some(quote_term(term)),
    });

    let quote = QuoteNew {
        id: quote_id,
        status: store_domain::enums::QuoteStatusEnum::Draft,
        tenant_id,
        customer_id,
        plan_version_id: full.version.id,
        currency: full.version.currency.clone(),
        quote_number,
        trial_duration_days: None,
        trial_free: None,
        trial_plan_id: None,
        trial_end_action: Default::default(),
        billing_start_date: spec.starts_on,
        billing_end_date: None,
        billing_day_anchor: None,
        activation_condition: SubscriptionActivationCondition::OnStart,
        valid_until: None,
        expires_at: template.and_then(|t| {
            // Demo customers bill on UTC days.
            Timezone::UTC
                .day_of(Utc::now())
                .checked_add_days(Days::new(u64::from(t.expires_after_days)))
                .map(store_domain::quotes::QuoteExpiry::Day)
        }),
        internal_notes: None,
        cover_image: None,
        overview: None,
        terms_and_services: None,
        net_terms: template.map_or(30, |t| t.net_terms as i32),
        attachments: vec![],
        pdf_document_id: None,
        sharing_key: Some(uuid::Uuid::new_v4().to_string()),
        recipients,
        auto_advance_invoices: true,
        charge_automatically: false,
        invoice_memo: None,
        create_subscription_on_acceptance: false,
        payment_methods_config: None,
        custom_properties: serde_json::Value::Null,
        resource_id: None,
        entitlements: vec![],
        owner_id: None,
        template_id: template.and_then(|t| template_ids.get(t.name).copied()),
        display_options: Default::default(),
        sections: template.map(quote_sections).unwrap_or_default(),
        signature_level,
        consent_text: None,
        countersigners: spec
            .countersigners
            .iter()
            .map(|c| QuoteCountersigner {
                name: c.name.to_string(),
                email: c.email.to_string(),
                title: Some(c.title.to_string()),
                automatic: false,
            })
            .collect(),
        hubspot_deal_id: None,
        max_discount_percent: None,
        allow_questions: true,
        allow_change_requests: true,
        allow_decline: true,
        plan_option: None,
        offer: None,
    };

    store
        .insert_quote_with_details(
            quote,
            components,
            vec![],
            vec![],
            vec![],
            minimum,
            schedule,
            Actor::System,
        )
        .await?;
    services.after_quote_write(tenant_id, quote_id).await?;
    store
        .publish_quote(Actor::System, quote_id, tenant_id)
        .await?;
    services
        .after_quote_publish(tenant_id, quote_id, quote_revisions, &Actor::System)
        .await?;

    if spec.convert {
        sign_seeded_quote(
            store,
            services,
            tenant_id,
            quote_id,
            &signers,
            &spec.countersigners,
        )
        .await?;
        let converted = services
            .convert_quote_to_subscription(Actor::System, tenant_id, quote_id)
            .await?;
        if spec.starts_on.is_some() {
            store
                .backdate_seeded_invoices(tenant_id, converted.subscription.id)
                .await?;
        }
    }
    Ok(())
}

/// The acceptance statement the portal shows a quote without its own.
const PORTAL_CONSENT: &str = "I have read this quote and accept it, with its terms and pricing, on behalf of my organization.";
const SIGNER_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Where a seeded signature comes from: an address of a documentation range (RFC 5737), the
/// customer's or the seller's, and a desktop browser.
fn signer_origin(network: &str, index: usize) -> store_domain::quote_signing::RequestOrigin {
    store_domain::quote_signing::RequestOrigin {
        ip_address: Some(format!("{network}.{}", 10 + index)),
        user_agent: Some(SIGNER_USER_AGENT.to_string()),
    }
}

/// Signs a published quote as its signers do: each customer signer opens it in the portal,
/// confirms the code a verified quote asks for, and signs; each countersigner then signs from
/// the app, the last signature accepting it.
async fn sign_seeded_quote(
    store: &Store,
    services: &Services,
    tenant_id: TenantId,
    quote_id: QuoteId,
    signers: &[QuoteSigner],
    countersigners: &[scenarios::domain::CountersignerSpec],
) -> StoreResult<()> {
    use meteroid_domain::enums::{QuoteSignatureLevelEnum, QuoteSignerRoleEnum};
    use meteroid_store::repositories::quote_signing::SignQuoteInput;

    let quote = store.get_quote_by_id(tenant_id, quote_id).await?;
    let consent_text = Some(
        quote
            .consent_text
            .clone()
            .unwrap_or_else(|| PORTAL_CONSENT.to_string()),
    );
    let mut accepted = false;
    for (i, signer) in signers.iter().enumerate() {
        let origin = signer_origin("203.0.113", i);
        store
            .record_quote_view(tenant_id, quote_id, signer.email.clone(), origin.clone())
            .await?;
        if quote.signature_level == QuoteSignatureLevelEnum::Verified {
            let code = store
                .send_quote_signature_code(
                    tenant_id,
                    quote_id,
                    signer.email.clone(),
                    origin.clone(),
                )
                .await?
                .ok_or_else(|| {
                    StoreError::InvalidArgument(format!(
                        "the signature code of {} was emailed, not shown",
                        signer.email
                    ))
                })?;
            let confirmed = store
                .verify_quote_signature_code(
                    tenant_id,
                    quote_id,
                    signer.email.clone(),
                    code,
                    origin.clone(),
                )
                .await?;
            if !confirmed {
                return Err(StoreError::InvalidArgument(format!(
                    "the signature code of {} was refused",
                    signer.email
                ))
                .into());
            }
        }
        accepted = store
            .sign_quote(
                tenant_id,
                SignQuoteInput {
                    quote_id,
                    role: QuoteSignerRoleEnum::Customer,
                    signed_by_name: signer.name.clone(),
                    signed_by_email: signer.email.clone(),
                    signed_by_title: signer.title.clone(),
                    signature_data: None,
                    signature_method: "typed".to_string(),
                    document_hash: quote.document_hash.clone(),
                    consent_text: consent_text.clone(),
                    authenticated: false,
                    origin,
                    actor: Actor::QuoteRecipient {
                        email: signer.email.clone(),
                    },
                },
            )
            .await?
            .accepted;
    }
    for (i, countersigner) in countersigners.iter().enumerate() {
        accepted = store
            .sign_quote(
                tenant_id,
                SignQuoteInput {
                    quote_id,
                    role: QuoteSignerRoleEnum::Countersigner,
                    signed_by_name: countersigner.name.to_string(),
                    signed_by_email: countersigner.email.to_string(),
                    signed_by_title: Some(countersigner.title.to_string()),
                    signature_data: None,
                    signature_method: "countersignature".to_string(),
                    document_hash: quote.document_hash.clone(),
                    consent_text: consent_text.clone(),
                    authenticated: true,
                    origin: signer_origin("198.51.100", i),
                    actor: Actor::System,
                },
            )
            .await?
            .accepted;
    }
    if !accepted {
        return Err(StoreError::InvalidArgument(
            "the quote is signed by all, yet not accepted".to_string(),
        )
        .into());
    }
    // Accepted, it is valued from the day it starts on.
    if let Err(error) = services
        .refresh_quote_contract_value(tenant_id, quote_id)
        .await
    {
        log::warn!("sandbox seed: quote {quote_id:?} accepted, not revalued: {error:?}");
    }
    Ok(())
}

/// The plan's phases as a template of its version, each price set on the component it names and
/// each feature switched on by a promotion over the phase.
fn phase_templates(
    phases: &[PhaseSpec],
    plan: &FullPlan,
    feature_ids: &HashMap<String, FeatureId>,
) -> StoreResult<Vec<store_domain::trial_offers::PlanPhaseTemplate>> {
    use store_domain::offers::{GrantDefinition, GrantEntitlement};
    use store_domain::subscription_phases::{PhaseComponent, PhasePromotion, PhaseTerms};
    phases
        .iter()
        .map(|phase| {
            let components = phase
                .prices
                .iter()
                .map(|(name, price)| {
                    let component = plan
                        .price_components
                        .iter()
                        .find(|c| c.name == *name)
                        .ok_or_else(|| {
                            StoreError::ValueNotFound(format!(
                                "Phase {} prices an unknown component {name}",
                                phase.label
                            ))
                        })?;
                    let (price, list_rate) = match price {
                        PhasePrice::Amount(amount) => (Some(*amount), None),
                        PhasePrice::Share(share) => (None, Some(*share)),
                    };
                    Ok(PhaseComponent {
                        plan_component: Some(component.id),
                        price,
                        list_rate,
                        ..Default::default()
                    })
                })
                .collect::<StoreResult<Vec<_>>>()?;
            let promotions = phase
                .features
                .iter()
                .map(|(code, months)| {
                    let feature_id = feature_ids.get(*code).copied().ok_or_else(|| {
                        StoreError::ValueNotFound(format!(
                            "Phase {} grants an unknown feature {code}",
                            phase.label
                        ))
                    })?;
                    Ok(PhasePromotion {
                        definition: GrantDefinition::Entitlement(GrantEntitlement {
                            feature_id,
                            value: GrantValue::Boolean(true),
                            effect: None,
                        }),
                        months: *months,
                    })
                })
                .collect::<StoreResult<Vec<_>>>()?;
            Ok(store_domain::trial_offers::PlanPhaseTemplate {
                offset_months: phase.offset_months,
                label: Some(phase.label.to_string()),
                terms: PhaseTerms {
                    components,
                    promotions,
                    ..Default::default()
                },
            })
        })
        .collect()
}

fn quote_sections(template: &QuoteTemplateSpec) -> Vec<store_domain::quotes::QuoteSection> {
    use store_domain::quotes::{QuoteSection, QuoteSectionPlacement};
    template
        .sections
        .iter()
        .enumerate()
        .map(|(i, (title, body))| QuoteSection {
            title: title.to_string(),
            body: body.to_string(),
            placement: if i == 0 {
                QuoteSectionPlacement::BeforePricing
            } else {
                QuoteSectionPlacement::AfterPricing
            },
        })
        .collect()
}

/// The editor state a template restores, as the quote editor saves it: its plan, terms and
/// sections (placements as their proto numbers), never one deal's customer or dates.
fn quote_template_payload(template: &QuoteTemplateSpec, plan: &FullPlan) -> serde_json::Value {
    let sections: Vec<serde_json::Value> = quote_sections(template)
        .into_iter()
        .map(|section| {
            serde_json::json!({
                "title": section.title,
                "body": section.body,
                "placement": match section.placement {
                    store_domain::quotes::QuoteSectionPlacement::BeforePricing => 0,
                    store_domain::quotes::QuoteSectionPlacement::AfterPricing => 1,
                },
            })
        })
        .collect();
    serde_json::json!({
        "values": {
            "plan_version_id": plan.version.id.as_base62(),
            "net_terms": template.net_terms,
            "activation_condition": "ON_START",
            "payment_methods_type": "bankTransfer",
            "auto_advance_invoices": true,
            "charge_automatically": false,
            "create_subscription_on_acceptance": true,
            "offer": "plan",
        },
        "v2": { "sections": sections },
    })
}

/// Best effort, as quotes are: a template that fails is left out, and its quotes made without it.
async fn seed_quote_templates(
    store: &Store,
    writer: &dyn QuoteTemplateWriter,
    tenant_id: TenantId,
    templates: &[QuoteTemplateSpec],
    plan_map: &HashMap<String, FullPlan>,
) -> HashMap<&'static str, QuoteTemplateId> {
    let mut ids = HashMap::new();
    for template in templates {
        let Some(plan) = plan_map.get(template.plan_name) else {
            log::warn!(
                "sandbox seed: quote template {} names an unknown plan",
                template.name
            );
            continue;
        };
        let draft = QuoteTemplateDraft {
            name: template.name.to_string(),
            description: Some(template.description.to_string()),
            payload: quote_template_payload(template, plan),
            expires_after_days: Some(template.expires_after_days as i32),
        };
        match writer.insert(store, tenant_id, draft).await {
            Ok(id) => {
                ids.insert(template.name, id);
            }
            Err(e) => log::warn!(
                "sandbox seed: quote template {} failed for tenant {tenant_id}: {e:?}",
                template.name
            ),
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::scenarios::pulse::pulse_scenario;
    use chrono::{NaiveDateTime, NaiveTime};
    use common_domain::timezone::{UtcDay, UtcDayOf};
    use meteroid_domain::customer_summary::usage_pct;
    use meteroid_domain::utils::datetime::elapsed_fraction;
    use rust_decimal::prelude::ToPrimitive;
    use rust_decimal_macros::dec;

    const TODAY: (i32, u32, u32) = (2026, 9, 23);

    #[test]
    fn a_past_churn_is_requested_by_its_ending_so_its_documents_carry_its_dates() {
        let end = date((2026, 8, 27));
        for start in [date((2026, 3, 15)), date((2026, 8, 20)), end] {
            let requested = churn_requested_at(start, end);
            assert!(requested.utc_day() <= end, "never a backdated cancellation");
            assert!(
                requested.utc_day() >= start,
                "never before the subscription"
            );
        }
        assert_eq!(
            churn_requested_at(date((2026, 3, 15)), end).utc_day(),
            date((2026, 8, 15))
        );
    }

    fn date(ymd: (i32, u32, u32)) -> NaiveDate {
        NaiveDate::from_ymd_opt(ymd.0, ymd.1, ymd.2).unwrap()
    }

    /// A customer signs up the day before its first subscription is signed, a week ahead of its
    /// start; one starting later already exists today.
    #[test]
    fn a_customer_signs_up_before_it_signs_and_never_after_today() {
        let today = date((2026, 12, 1));
        assert_eq!(
            customer_signed_up(date((2026, 6, 10)), today),
            date((2026, 6, 2))
        );
        assert_eq!(
            customer_signed_up(date((2026, 12, 3)), today),
            date((2026, 11, 25))
        );
        assert_eq!(
            customer_signed_up(date((2026, 12, 20)), today),
            date((2026, 11, 30))
        );
    }

    fn customer_id(name: &str) -> CustomerId {
        let hash = name
            .bytes()
            .fold(0u128, |h, b| h.wrapping_mul(31).wrapping_add(u128::from(b)));
        CustomerId::from_const(uuid::Uuid::from_u128(hash))
    }

    struct Staged {
        staged: StagedUsage,
        generated: Vec<usage::GeneratedEvent>,
        events: Vec<usage::GeneratedEvent>,
        start: NaiveDate,
    }

    fn staged_customer(name: &str, today: NaiveDate) -> Staged {
        let scenario = pulse_scenario(today);
        let staged = staged_usage(&scenario, today);
        let customer = scenario.customers.iter().find(|c| c.name == name).unwrap();
        let (start, end) = customer_active_window(customer, today);
        let id = customer_id(name);
        let stream = usage::stream_for("ai_actions", "value", false, 18);
        let usage_customer = usage::UsageCustomer {
            customer_id: id,
            scale: usage::scale_for(id),
            start,
            end,
            seed: usage::seed_for(id, &stream.metric_code),
        };
        Staged {
            staged: staged.get(name).cloned().unwrap(),
            generated: usage::generate_stream(&stream, std::slice::from_ref(&usage_customer)),
            events: customer_events(&stream, &usage_customer, staged.get(name), today),
            start,
        }
    }

    fn total(events: &[usage::GeneratedEvent], from: NaiveDate, to: NaiveDateTime) -> Decimal {
        events
            .iter()
            .filter(|e| e.timestamp.utc_day() >= from && e.timestamp < to)
            .map(|e| e.properties[0].1.parse::<Decimal>().unwrap())
            .sum()
    }

    fn cycle(staged: &StagedUsage) -> Period {
        match staged {
            StagedUsage::Target { cycle, .. } | StagedUsage::Collapse { cycle, .. } => {
                cycle.clone()
            }
            StagedUsage::None => panic!("no cycle"),
        }
    }

    /// LLM events carry a model and a token class, all of the card's rows used; tracked events
    /// keep the default sample.
    #[test]
    fn sampled_llm_events_carry_the_rate_cards_dimensions() {
        use crate::presets::scenarios::currencies::currencies_scenario;
        let scenario = currencies_scenario(date(TODAY));
        let sample_of = |code: &str| {
            scenario
                .metrics
                .iter()
                .find(|m| m.code == code)
                .and_then(|m| m.usage.clone())
        };
        assert!(sample_of("tracked_events").is_none());
        let sample = sample_of("llm_tokens").expect("an LLM sample");
        let stream = sampled(
            usage::stream_for("llm_tokens", "tokens", false, 18),
            &sample,
        );
        let id = customer_id("Northbeam Retail");
        let customer = usage::UsageCustomer {
            customer_id: id,
            scale: 1.0,
            start: date((2026, 8, 1)),
            end: date((2026, 8, 31)),
            seed: usage::seed_for(id, "llm_tokens"),
        };
        let events = usage::generate_stream(&stream, std::slice::from_ref(&customer));
        assert!(events.len() > 100);
        let property = |event: &usage::GeneratedEvent, key: &str| {
            event
                .properties
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| panic!("{key} on every event"))
        };
        let mut models = std::collections::BTreeSet::new();
        let mut token_classes = std::collections::BTreeSet::new();
        let mut total = 0u64;
        for event in &events {
            let tokens: u64 = property(event, "tokens").parse().expect("whole tokens");
            assert!((1_000..=20_000).contains(&tokens), "{tokens}");
            total += tokens;
            models.insert(property(event, "model"));
            token_classes.insert(property(event, "token_class"));
            assert!(event.properties.iter().all(|(k, _)| k != "region"));
        }
        assert_eq!(
            models.into_iter().collect::<Vec<_>>(),
            vec!["claude-sonnet", "gpt-4o", "gpt-4o-mini", "llama-3-70b"]
        );
        assert_eq!(
            token_classes.into_iter().collect::<Vec<_>>(),
            vec!["input", "output"]
        );
        assert!(
            total > 1_000_000,
            "a month bills millions of tokens, got {total}"
        );
    }

    #[test]
    fn cycle_usage_events_hit_target() {
        for today in [date(TODAY), date((2026, 3, 1)), date((2026, 12, 31))] {
            for (name, pct) in [("Cedar Foundry", 92), ("Batchline GmbH", 118)] {
                let s = staged_customer(name, today);
                let StagedUsage::Target { cycle, target, .. } = &s.staged else {
                    panic!("{name} is not a cycle target");
                };
                assert_eq!(*target, dec!(20000) * Decimal::from(pct) / dec!(100));
                assert!(cycle.start <= today && today < cycle.end, "{name} {today}");

                let (before, inside): (Vec<_>, Vec<_>) = s
                    .events
                    .iter()
                    .cloned()
                    .partition(|e| e.timestamp.utc_day() < cycle.start);
                assert!(!inside.is_empty());
                assert!(inside.iter().all(|e| e.timestamp.utc_day() <= today));
                let end_of_today = today.succ_opt().unwrap().utc_and_time(NaiveTime::MIN);
                assert_eq!(total(&inside, cycle.start, end_of_today), *target);
                let generated_before: Vec<_> = s
                    .generated
                    .iter()
                    .filter(|e| e.timestamp.utc_day() < cycle.start)
                    .cloned()
                    .collect();
                assert_eq!(
                    before, generated_before,
                    "{name}: history kept as generated"
                );
                assert!(before.iter().all(|e| e.timestamp.utc_day() >= s.start));
            }
        }
    }

    #[test]
    fn usage_collapse_keeps_one_in_five() {
        let s = staged_customer("Pinewood Interactive", date(TODAY));
        let StagedUsage::Collapse { cycle, keep_every } = &s.staged else {
            panic!("Pinewood is not a collapse");
        };
        assert_eq!(*keep_every, 5);
        let in_cycle = |events: &[usage::GeneratedEvent]| {
            events
                .iter()
                .filter(|e| e.timestamp.utc_day() >= cycle.start)
                .count()
        };
        let generated = in_cycle(&s.generated);
        assert!(generated >= 50);
        assert_eq!(in_cycle(&s.events), generated.div_ceil(5));
        assert_eq!(
            s.events.len() - in_cycle(&s.events),
            s.generated.len() - generated
        );
    }

    #[test]
    fn staged_usage_classifies_as_intended() {
        let today = date(TODAY);
        let now = today.utc_and_time(NaiveTime::MIN);
        let limit = dec!(20000);

        // The limit_burndown signal warns from 80% of the limit by default.
        let consumed_pct = |name: &str| {
            let s = staged_customer(name, today);
            usage_pct(total(&s.events, cycle(&s.staged).start, now), limit).unwrap()
        };
        let cedar = consumed_pct("Cedar Foundry");
        assert!((80.0..100.0).contains(&cedar), "approaching, got {cedar}");
        let batchline = consumed_pct("Batchline GmbH");
        assert!(batchline >= 100.0, "over, got {batchline}");

        // usage_collapse by default: past 25% of the cycle, below half the previous cycle's pace.
        let s = staged_customer("Pinewood Interactive", today);
        let current = cycle(&s.staged);
        let previous = find_period_containing_date(
            s.start,
            current.start.pred_opt().unwrap(),
            &BillingPeriodEnum::Monthly,
            s.start.day(),
        );
        assert!(previous.end == current.start && previous.start >= s.start);
        let daily_rate = |from: NaiveDate, to: NaiveDateTime| {
            let days = (to - from.utc_and_time(NaiveTime::MIN)).num_seconds() as f64 / 86_400.0;
            total(&s.events, from, to).to_f64().unwrap() / days
        };
        let previous_rate = daily_rate(previous.start, previous.end.utc_and_time(NaiveTime::MIN));
        let ratio = daily_rate(current.start, now) / previous_rate;
        assert!(previous_rate >= 1.0, "previous rate {previous_rate}");
        assert!(ratio < 0.5, "ratio {ratio}");
        assert!(
            elapsed_fraction(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                current.start,
                current.end,
                now,
            ) >= 0.25
        );
    }
}
