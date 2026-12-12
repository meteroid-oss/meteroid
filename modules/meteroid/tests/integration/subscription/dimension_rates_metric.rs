//! Rates by dimension price a metric that adds up, as a rate card does: on a distinct count they
//! are refused wherever a price meets its metric, an add-on's as a subscription's own (R-136).
//! A percentage or a price from events bills an amount the metric sums: on a count they are
//! refused the same way.
use common_domain::actor::Actor;
use common_domain::ids::BillableMetricId;
use meteroid_domain::StoreResult;
use meteroid_domain::enums::{BillingMetricAggregateEnum, BillingPeriodEnum, FeeTypeEnum};
use meteroid_domain::errors::StoreError;
use meteroid_domain::price_components::{
    DimensionRate, DimensionRates, PriceEntry, PriceInput, ProductRef, UsagePricingModel,
};
use meteroid_domain::prices::{FeeStructure, Pricing, UsageModel};
use meteroid_domain::rate_cards::RateCardUnmatched;
use meteroid_domain::{AmountsIn, BillableMetricNew, BillableMetricUpdate, Measure};
use meteroid_domain::{CreateSubscriptionComponents, add_ons::AddOn};
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use rust_decimal::Decimal;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};
use crate::helpers::credit_recompute::metric_component;

async fn metric(
    env: &TestEnv,
    code: &str,
    aggregation_type: BillingMetricAggregateEnum,
) -> BillableMetricId {
    metric_of(env, code, aggregation_type, Measure::Quantity, None).await
}

async fn money_metric(env: &TestEnv, code: &str, amounts_in: AmountsIn) -> BillableMetricId {
    let money = Measure::Money(amounts_in);
    metric_of(env, code, BillingMetricAggregateEnum::Sum, money, None).await
}

async fn metric_of(
    env: &TestEnv,
    code: &str,
    aggregation_type: BillingMetricAggregateEnum,
    measure: Measure,
    unit_conversion_factor: Option<i32>,
) -> BillableMetricId {
    env.store()
        .insert_billable_metric(
            Actor::System,
            BillableMetricNew {
                attributed_to: None,
                name: code.to_owned(),
                description: None,
                code: code.to_owned(),
                catalog_code: None,
                aggregation_type,
                aggregation_key: Some("user_id".to_owned()),
                unit_conversion_factor,
                unit_conversion_rounding: None,
                segmentation_matrix: None,
                filters: None,
                usage_group_key: None,
                usage_breakdown_key: None,
                unit_label: None,
                tenant_id: TENANT_ID,
                product_family_id: PRODUCT_FAMILY_ID,
                product_id: None,
                measure,
            },
        )
        .await
        .expect("metric")
        .id
}

/// 2.00 per user of a lite model, 12.00 of a standard one.
fn by_model() -> UsagePricingModel {
    let rate = |model: &str, rate: i64| DimensionRate {
        key: vec![model.to_owned()],
        rate: Decimal::from(rate),
        label: None,
    };
    UsagePricingModel::DimensionRates(DimensionRates {
        dimensions: vec!["model".to_owned()],
        rates: vec![rate("lite", 2), rate("standard", 12)],
        unit_size: Decimal::ONE,
        on_unmatched: RateCardUnmatched::Ignore,
    })
}

async fn add_on(
    env: &TestEnv,
    metric_id: BillableMetricId,
    model: UsagePricingModel,
) -> StoreResult<AddOn> {
    env.store()
        .create_add_on_from_ref(
            "Seats by model".to_owned(),
            ProductRef::New {
                name: "Seats by model".to_owned(),
                fee_type: FeeTypeEnum::Usage,
                fee_structure: FeeStructure::Usage {
                    metric_id,
                    model: UsageModel::from(&model),
                },
            },
            PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_owned(),
                pricing: Pricing::Usage(model),
                credit_unit: None,
            }),
            None,
            true,
            None,
            TENANT_ID,
            PRODUCT_FAMILY_ID,
            vec![],
        )
        .await
}

fn refused_as_not_adding_up(err: &error_stack::Report<StoreError>) -> bool {
    format!("{err:?}").contains("rates by dimension price a metric that adds up")
}

/// An add-on rating active users by model is refused on a distinct count, which would bill the sum
/// of each model's distinct users; on a sum it is created.
#[tokio::test]
async fn an_add_on_rates_by_dimension_only_a_metric_that_adds_up() {
    let env = test_env().await;
    let distinct = metric(
        &env,
        "active_users",
        BillingMetricAggregateEnum::CountDistinct,
    )
    .await;
    let summed = metric(&env, "user_minutes", BillingMetricAggregateEnum::Sum).await;

    let err = add_on(&env, distinct, by_model())
        .await
        .expect_err("a distinct count is refused");
    assert!(refused_as_not_adding_up(&err), "{err:?}");
    add_on(&env, summed, by_model())
        .await
        .expect("a sum is rated by dimension");
}

/// A subscription's own price rating by dimension is refused on a distinct count, allowed on a
/// sum.
#[tokio::test]
async fn a_subscriptions_own_price_rates_by_dimension_only_a_metric_that_adds_up() {
    let env = test_env().await;
    let distinct = metric(
        &env,
        "active_users",
        BillingMetricAggregateEnum::CountDistinct,
    )
    .await;
    let summed = metric(&env, "user_minutes", BillingMetricAggregateEnum::Sum).await;
    let subscribe = |metric_id| {
        let model = by_model();
        let mut request = subscription()
            .plan_version(PLAN_VERSION_STARTER_ID)
            .on_start()
            .no_trial()
            .request();
        request.price_components = Some(CreateSubscriptionComponents {
            parameterized_components: vec![],
            overridden_components: vec![],
            extra_components: vec![metric_component("Users by model", metric_id, model)],
            remove_components: vec![],
        });
        env.services()
            .insert_subscription(Actor::System, request, TENANT_ID)
    };

    let err = subscribe(distinct)
        .await
        .expect_err("a distinct count is refused");
    assert!(refused_as_not_adding_up(&err), "{err:?}");
    subscribe(summed)
        .await
        .expect("a sum is rated by dimension");
}

fn on_an_amount() -> [UsagePricingModel; 2] {
    [
        UsagePricingModel::Percentage {
            percent: Decimal::new(29, 1),
        },
        UsagePricingModel::Dynamic,
    ]
}

fn refused_as_not_an_amount(err: &error_stack::Report<StoreError>) -> bool {
    format!("{err:?}").contains("bills an amount the metric sums")
}

/// A percentage or a price from events on a count would bill events as money: an add-on is
/// refused on one (a count adds up, so only this rule refuses it), created on a sum.
#[tokio::test]
async fn an_add_on_priced_on_an_amount_needs_a_summed_metric() {
    let env = test_env().await;
    let payments = metric(&env, "payments", BillingMetricAggregateEnum::Count).await;
    let volume = money_metric(&env, "payment_volume", AmountsIn::WholeUnits).await;
    for model in on_an_amount() {
        let err = add_on(&env, payments, model.clone())
            .await
            .expect_err("a count is refused");
        assert!(refused_as_not_an_amount(&err), "{model:?}: {err:?}");
        add_on(&env, volume, model.clone())
            .await
            .unwrap_or_else(|err| panic!("{model:?} on a sum: {err:?}"));
    }
}

/// A subscription's own price on an amount is refused on a count, allowed on a sum.
#[tokio::test]
async fn a_subscriptions_own_price_on_an_amount_needs_a_summed_metric() {
    let env = test_env().await;
    let payments = metric(&env, "payments", BillingMetricAggregateEnum::Count).await;
    let volume = money_metric(&env, "payment_volume", AmountsIn::WholeUnits).await;
    for model in on_an_amount() {
        let subscribe = |metric_id| {
            let mut request = subscription()
                .plan_version(PLAN_VERSION_STARTER_ID)
                .on_start()
                .no_trial()
                .request();
            request.price_components = Some(CreateSubscriptionComponents {
                parameterized_components: vec![],
                overridden_components: vec![],
                extra_components: vec![metric_component("Processing", metric_id, model.clone())],
                remove_components: vec![],
            });
            env.services()
                .insert_subscription(Actor::System, request, TENANT_ID)
        };
        let err = subscribe(payments).await.expect_err("a count is refused");
        assert!(refused_as_not_an_amount(&err), "{model:?}: {err:?}");
        subscribe(volume)
            .await
            .unwrap_or_else(|err| panic!("{model:?} on a sum: {err:?}"));
    }
}

/// A percentage or a price from events reads what a metric sums as an amount, whether or not the
/// metric says it counts money.
#[tokio::test]
async fn an_amount_is_priced_on_any_summed_metric() {
    let env = test_env().await;
    let volume = metric(&env, "volume", BillingMetricAggregateEnum::Sum).await;
    let minor = money_metric(&env, "volume_minor", AmountsIn::MinorUnits).await;
    for model in on_an_amount() {
        add_on(&env, volume, model.clone())
            .await
            .unwrap_or_else(|err| panic!("{model:?} on a sum not marked as money: {err:?}"));
        add_on(&env, minor, model.clone())
            .await
            .unwrap_or_else(|err| panic!("{model:?} on minor units: {err:?}"));
    }
}

/// What a metric counts changes freely; money carries no conversion factor of its own.
#[tokio::test]
async fn a_metric_priced_on_an_amount_changes_what_it_counts() {
    let env = test_env().await;
    let volume = money_metric(&env, "payment_volume", AmountsIn::WholeUnits).await;
    add_on(&env, volume, on_an_amount()[0].clone())
        .await
        .expect("a percentage of a volume");
    let update = |measure: Option<Measure>, factor: Option<Option<i32>>| BillableMetricUpdate {
        name: None,
        description: None,
        unit_conversion_factor: factor,
        unit_conversion_rounding: None,
        segmentation_matrix: None,
        filters: None,
        unit_label: None,
        usage_breakdown_key: None,
        attributed_to: None,
        measure,
    };
    let services = env.services();
    services
        .update_billable_metric(
            Actor::System,
            volume,
            TENANT_ID,
            update(Some(Measure::Quantity), None),
        )
        .await
        .expect("a percentage bills the sum, money or not");
    let minor = Measure::Money(AmountsIn::MinorUnits);
    services
        .update_billable_metric(Actor::System, volume, TENANT_ID, update(Some(minor), None))
        .await
        .expect("back to money, in minor units");
    let err = services
        .update_billable_metric(
            Actor::System,
            volume,
            TENANT_ID,
            update(None, Some(Some(100))),
        )
        .await
        .expect_err("money is read without a factor");
    assert!(
        format!("{err:?}").contains("not with a conversion factor"),
        "{err:?}"
    );
}
