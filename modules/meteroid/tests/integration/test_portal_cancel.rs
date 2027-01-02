//! A customer cancels their subscription from the portal in every edition; changing it themselves
//! is not offered without a module deciding it.
use common_domain::actor::Actor;
use meteroid::module::Modules;
use meteroid_domain::jwt_claims::{PortalScope, ResourceAccess, generate_portal_token};
use meteroid_grpc::meteroid::portal::subscription::v1 as portal;
use meteroid_grpc::meteroid::portal::subscription::v1::portal_subscription_service_client::PortalSubscriptionServiceClient;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;

use crate::data::ids::{CUST_UBER_ID, PLAN_VERSION_STARTER_ID, TENANT_ID, USER_ID};
use crate::harness::subscription;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use common_domain::timezone::UtcDayOf;

fn portal_request<T>(token: &str, message: T) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request
        .metadata_mut()
        .insert("x-portal-token", token.parse().unwrap());
    request
}

#[tokio::test]
async fn oss_customers_cancel_their_subscription_from_the_portal() {
    crate::helpers::init::logging();
    let modules = Modules::core();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let instance = modules.edition.instance();
    let setup = meteroid_it::container::start_meteroid_with_modules(
        database,
        SeedLevel::PLANS,
        instance,
        modules,
    )
    .await;
    let create = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(PLAN_VERSION_STARTER_ID)
        .start_date(chrono::Utc::now().utc_day())
        .on_start()
        .no_trial()
        .request();
    let sub_id = setup
        .services
        .insert_subscription(Actor::User { id: USER_ID }, create, TENANT_ID)
        .await
        .expect("a subscription")
        .id;
    let token = generate_portal_token(
        &setup.config.jwt_secret,
        TENANT_ID,
        ResourceAccess::Customer(CUST_UBER_ID),
        Some(PortalScope::ALL.to_vec()),
        None,
        false,
    )
    .unwrap();
    let mut client = PortalSubscriptionServiceClient::new(setup.channel.clone());

    let details = client
        .get_subscription_details(portal_request(
            &token,
            portal::GetSubscriptionDetailsRequest {
                subscription_id: sub_id.to_string(),
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .subscription
        .unwrap();
    assert!(!details.can_change_plan);

    let cancelled = client
        .cancel_subscription(portal_request(
            &token,
            portal::CancelSubscriptionRequest {
                subscription_id: sub_id.to_string(),
                reason: Some("Too expensive".to_owned()),
                at_contract_end: false,
            },
        ))
        .await
        .expect("a customer cancels from the portal")
        .into_inner();
    let scheduled = cancelled
        .scheduled_event_id
        .expect("cancelled at the period's end");

    let details = setup
        .store
        .get_subscription_details(TENANT_ID, sub_id)
        .await
        .unwrap();
    assert!(
        details
            .pending_events
            .iter()
            .any(|event| event.id.to_string() == scheduled
                && event.cancel_reason.as_deref() == Some("Too expensive")),
        "{:?}",
        details.pending_events
    );
}
