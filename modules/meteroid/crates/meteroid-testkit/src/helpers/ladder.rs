//! The plans a customer moves between in the portal: ranked on the self-serve ladder, priced per
//! currency and option, and the customer's portal session to reach them.
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, PlanId, PlanVersionId, PriceComponentId, PriceId, SubscriptionId,
};
use common_domain::timezone::Timezone;
use diesel_models::enums::BillingPeriodEnum as DieselBillingPeriodEnum;
use meteroid_domain::PlanPatch;
use meteroid_domain::portal_policy::{PortalAccess, PortalAction};
use meteroid_domain::prices::Pricing;
use meteroid_grpc::meteroid::portal::subscription::v1::portal_subscription_service_client::PortalSubscriptionServiceClient;
use meteroid_store::repositories::PlansInterface;
use rust_decimal::Decimal;

use crate::data::ids::{CUST_UBER_ID, PRODUCT_PLATFORM_FEE_ID, TENANT_ID, USER_ID};
use crate::data::plans::{PlanSeed, SeedComp, SeedPrice};
use crate::harness::{TestEnv, subscription};
use crate::helpers::portal::subscription_overrides;

/// The plan's place on the self-serve ladder; none takes it off.
pub async fn rank(env: &TestEnv, plan_id: PlanId, rank: Option<i32>) {
    env.store()
        .patch_published_plan(
            Actor::User { id: USER_ID },
            PlanPatch {
                id: plan_id,
                tenant_id: TENANT_ID,
                name: None,
                description: None,
                active_version_id: None,
                self_service_rank: Some(rank),
                issues_license: None,
            },
        )
        .await
        .expect("rank plan");
}

/// `message` sent from Uber's customer portal.
pub fn request<T>(env: &TestEnv, message: T) -> tonic::Request<T> {
    let token = meteroid_domain::jwt_claims::generate_portal_token(
        &env.setup.config.jwt_secret,
        TENANT_ID,
        meteroid_domain::jwt_claims::ResourceAccess::Customer(CUST_UBER_ID),
        None,
        None,
        false,
    )
    .expect("portal token");
    let mut request = tonic::Request::new(message);
    request
        .metadata_mut()
        .insert("x-portal-token", token.parse().expect("token header"));
    request
}

pub fn subscriptions(env: &TestEnv) -> PortalSubscriptionServiceClient<tonic::transport::Channel> {
    PortalSubscriptionServiceClient::new(env.setup.channel.clone())
}

pub fn rate(id: PriceId, cadence: DieselBillingPeriodEnum, rate: Decimal) -> SeedPrice {
    SeedPrice {
        id,
        cadence,
        pricing: Pricing::Rate { rate },
    }
}

/// A ranked plan of the product line, its platform fee priced in `currency` on each of `prices`:
/// several are sold as an option per cadence, named after it.
pub async fn plan(
    env: &TestEnv,
    name: &'static str,
    ladder_rank: i32,
    currency: &'static str,
    prices: Vec<SeedPrice>,
) -> PlanVersionId {
    let (plan_id, version) = (PlanId::new(), PlanVersionId::new());
    let mut platform = SeedComp::rate(
        PriceComponentId::new(),
        "Platform",
        PRODUCT_PLATFORM_FEE_ID,
        prices[0].id,
        prices[0].cadence.clone(),
        Decimal::ONE,
    );
    let options: Vec<(&'static str, DieselBillingPeriodEnum)> = if prices.len() > 1 {
        prices
            .iter()
            .map(|p| match p.cadence {
                DieselBillingPeriodEnum::Annual => ("Annual", p.cadence.clone()),
                _ => ("Monthly", p.cadence.clone()),
            })
            .collect()
    } else {
        vec![]
    };
    platform.prices = prices;
    PlanSeed::new(plan_id, name, version)
        .currency(currency)
        .options(&options)
        .components(vec![platform])
        .seed(&mut env.conn().await)
        .await
        .expect("plan");
    rank(env, plan_id, Some(ladder_rank)).await;
    version
}

/// The subscription's own portal choices: downgrades through the team, other options of its plan
/// offered only when `switch_option`.
pub async fn portal_choices(env: &TestEnv, sub: SubscriptionId, switch_option: bool) {
    let mut actions = vec![(PortalAction::Downgrade, PortalAccess::AskTeam)];
    if !switch_option {
        actions.push((PortalAction::SwitchOption, PortalAccess::Hidden));
    }
    subscription_overrides(env.store(), TENANT_ID, sub, &actions).await;
}

/// A subscription to `version`'s default option, started today.
pub async fn monthly_subscription(env: &TestEnv, version: PlanVersionId) -> SubscriptionId {
    let create = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(version)
        .start_date(Timezone::UTC.day_of(common_clock::now()))
        .on_start()
        .no_trial()
        .request();
    env.services()
        .insert_subscription(Actor::User { id: USER_ID }, create, TENANT_ID)
        .await
        .expect("a monthly subscription")
        .id
}
