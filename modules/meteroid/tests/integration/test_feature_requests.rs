//! Feature requests: a customer asking for features lands on the customer; accepting grants the
//! overrides asked in the same transaction, and the customer is emailed only when the operator
//! writes a message.
use crate::data::ids::{CUST_SPOTIFY_ID, CUST_UBER_ID, TENANT_ID};
use crate::harness::{TestEnv, test_env};
use chrono::{Duration, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, EntitlementEntityId};
use diesel_models::entity_activity::EntityActivityRow;
use meteroid_domain::StoreResult;
use meteroid_domain::entitlement_fold::{GrantValue, LimitValue};
use meteroid_domain::entitlements::{Feature, FeatureKind, FeatureNew, LimitCountedBy};
use meteroid_domain::errors::StoreError;
use meteroid_domain::feature_requests::{
    CustomerNotice, FeatureRequest, FeatureRequestDecision, FeatureRequestGrant,
    FeatureRequestItemNew, FeatureRequestListFilter, FeatureRequestNew, FeatureRequestSource,
    FeatureRequestStatus, GrantEnd, RequestTarget, ResolveFeatureRequest,
};
use meteroid_store::repositories::FeatureRequestsInterface;
use meteroid_store::repositories::entitlements::EntitlementsInterface;
use rstest::rstest;
use rust_decimal::Decimal;

async fn feature(env: &TestEnv, code: &str, kind: FeatureKind) -> Feature {
    env.store()
        .create_feature(
            Actor::System,
            FeatureNew {
                group: None,
                tenant_id: TENANT_ID,
                product_id: None,
                name: code.into(),
                code: code.into(),
                description: None,
                kind,
                unit: None,
                level_type_id: None,
                policy: None,
                default: None,
                custom_properties: serde_json::Value::Null,
            },
        )
        .await
        .expect("a feature")
}

fn item(feature: &Feature, value: Option<&str>, trial_days: Option<i32>) -> FeatureRequestItemNew {
    FeatureRequestItemNew {
        target: RequestTarget::Feature(feature.id),
        requested_value: value.map(str::to_owned),
        trial_days,
    }
}

fn request(
    customer: common_domain::ids::CustomerId,
    items: Vec<FeatureRequestItemNew>,
) -> FeatureRequestNew {
    FeatureRequestNew {
        customer_id: customer,
        subscription_id: None,
        resource_id: None,
        license_id: None,
        source: FeatureRequestSource::Portal,
        message: "  We are onboarding a new team  ".to_owned(),
        requested_by: Some("ops@uber.test".to_owned()),
        items,
    }
}

fn invalid<T: std::fmt::Debug>(result: StoreResult<T>) -> String {
    match result.expect_err("refused").current_context() {
        StoreError::InvalidArgument(message) => message.clone(),
        other => panic!("expected a 400, got {other:?}"),
    }
}

async fn emails_queued(env: &TestEnv) -> Vec<serde_json::Value> {
    use diesel_models::run::RunQueryDsl;

    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = diesel::sql_types::Jsonb)]
        message: serde_json::Value,
    }
    diesel::sql_query("SELECT message FROM pgmq.q_send_email_request ORDER BY msg_id")
        .load::<Row>(&mut env.conn().await)
        .await
        .expect("the email queue")
        .into_iter()
        .map(|row| row.message)
        .collect()
}

async fn customer_activity(env: &TestEnv) -> Vec<EntityActivityRow> {
    EntityActivityRow::list_by_entity(
        &mut env.conn().await,
        TENANT_ID,
        "customer",
        CUST_UBER_ID.as_uuid(),
        None,
        50,
    )
    .await
    .expect("the customer's activity")
}

async fn open_request(env: &TestEnv, sso: &Feature, seats: &Feature) -> FeatureRequest {
    env.store()
        .create_feature_request(
            &Actor::Customer { id: CUST_UBER_ID },
            TENANT_ID,
            request(
                CUST_UBER_ID,
                vec![item(sso, None, Some(14)), item(seats, Some("50"), None)],
            ),
        )
        .await
        .expect("a request")
}

#[rstest]
#[tokio::test]
async fn a_request_checks_each_value_against_its_feature(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let actor = Actor::System;
    let sso = feature(&env, "sso", FeatureKind::Boolean).await;
    let seats = feature(&env, "seats", FeatureKind::Limit(LimitCountedBy::App)).await;

    let created = open_request(&env, &sso, &seats).await;
    assert_eq!(created.status, FeatureRequestStatus::Open);
    assert_eq!(created.message, "We are onboarding a new team");
    assert_eq!(created.items.len(), 2);
    assert_eq!(created.items[1].requested_value.as_deref(), Some("50"));

    let message = invalid(
        store
            .create_feature_request(
                &actor,
                TENANT_ID,
                request(CUST_UBER_ID, vec![item(&seats, Some("a lot"), None)]),
            )
            .await,
    );
    assert!(message.contains("seats"), "{message}");
    invalid(
        store
            .create_feature_request(
                &actor,
                TENANT_ID,
                request(CUST_UBER_ID, vec![item(&sso, Some("yes"), None)]),
            )
            .await,
    );
    invalid(
        store
            .create_feature_request(
                &actor,
                TENANT_ID,
                request(
                    CUST_UBER_ID,
                    vec![item(&sso, None, None), item(&sso, None, None)],
                ),
            )
            .await,
    );
    invalid(
        store
            .create_feature_request(&actor, TENANT_ID, request(CUST_UBER_ID, vec![]))
            .await,
    );
    invalid(
        store
            .create_feature_request(
                &actor,
                TENANT_ID,
                request(CUST_UBER_ID, vec![item(&sso, None, Some(0))]),
            )
            .await,
    );

    let activity = customer_activity(&env).await;
    let created_activity = activity
        .iter()
        .find(|row| row.activity_type == "feature_request.created")
        .expect("the request on the customer's timeline");
    let metadata = created_activity.metadata.clone().unwrap_or_default();
    assert_eq!(metadata["source"], "portal");
    assert_eq!(metadata["items"], serde_json::json!(["sso", "seats"]));
}

#[rstest]
#[tokio::test]
async fn accepting_grants_the_overrides_asked_and_emails_only_when_told(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let store = env.store();
    let actor = Actor::System;
    let sso = feature(&env, "sso", FeatureKind::Boolean).await;
    let seats = feature(&env, "seats", FeatureKind::Limit(LimitCountedBy::App)).await;
    let created = open_request(&env, &sso, &seats).await;
    let seats_item = created.items[1].clone();

    let until = Utc::now() + Duration::days(30);
    let accepted = store
        .resolve_feature_request(
            &actor,
            TENANT_ID,
            created.id,
            ResolveFeatureRequest {
                decision: FeatureRequestDecision::Accept {
                    grants: vec![
                        FeatureRequestGrant::as_requested(&created.items[0]),
                        FeatureRequestGrant {
                            item_id: seats_item.id,
                            value: Some("40".to_owned()),
                            ends: GrantEnd::At(until),
                        },
                    ],
                },
                note: Some("40 until the renewal call".to_owned()),
                notify_customer: None,
            },
        )
        .await
        .expect("accepted");
    assert_eq!(accepted.status, FeatureRequestStatus::Accepted);
    assert!(accepted.resolved_at.is_some());
    assert!(accepted.customer_message.is_none());
    assert!(accepted.items.iter().all(|i| i.entitlement_id.is_some()));
    assert!(
        emails_queued(&env).await.is_empty(),
        "no email unless written"
    );

    let rows = store
        .list_open_entitlements_after(
            TENANT_ID,
            EntitlementEntityId::Customer(CUST_UBER_ID),
            None,
            None,
            true,
            10,
        )
        .await
        .expect("the customer's overrides");
    let seats_row = rows
        .iter()
        .find(|row| row.feature_id == seats.id)
        .expect("a seats override");
    assert_eq!(
        seats_row.value,
        GrantValue::Limit(LimitValue::Amount(Decimal::from(40)))
    );
    assert!(seats_row.valid_until.is_some());
    let sso_row = rows
        .iter()
        .find(|row| row.feature_id == sso.id)
        .expect("an sso override");
    let trial_end = sso_row.valid_until.expect("the trial ends");
    assert!(trial_end > Utc::now() + Duration::days(13));
    assert!(trial_end < Utc::now() + Duration::days(15));

    let again = store
        .resolve_feature_request(
            &actor,
            TENANT_ID,
            created.id,
            ResolveFeatureRequest {
                decision: FeatureRequestDecision::Decline,
                note: None,
                notify_customer: None,
            },
        )
        .await
        .expect_err("already resolved");
    assert!(matches!(again.current_context(), StoreError::Conflict(_)));

    let activity = customer_activity(&env).await;
    let resolved = activity
        .iter()
        .find(|row| row.activity_type == "feature_request.resolved")
        .expect("the answer on the customer's timeline");
    let metadata = resolved.metadata.clone().unwrap_or_default();
    assert_eq!(metadata["status"], "accepted");
    assert_eq!(metadata["granted"], 2);
}

#[rstest]
#[tokio::test]
async fn declining_with_a_message_queues_the_customers_email(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let actor = Actor::System;
    let sso = feature(&env, "sso", FeatureKind::Boolean).await;
    let seats = feature(&env, "seats", FeatureKind::Limit(LimitCountedBy::App)).await;
    let created = open_request(&env, &sso, &seats).await;

    invalid(
        store
            .resolve_feature_request(
                &actor,
                TENANT_ID,
                created.id,
                ResolveFeatureRequest {
                    decision: FeatureRequestDecision::Decline,
                    note: None,
                    notify_customer: Some(CustomerNotice {
                        message: "   ".to_owned(),
                    }),
                },
            )
            .await,
    );

    let declined = store
        .resolve_feature_request(
            &actor,
            TENANT_ID,
            created.id,
            ResolveFeatureRequest {
                decision: FeatureRequestDecision::Decline,
                note: Some("Enterprise only".to_owned()),
                notify_customer: Some(CustomerNotice {
                    message: "SSO comes with the Enterprise plan.".to_owned(),
                }),
            },
        )
        .await
        .expect("declined");
    assert_eq!(declined.status, FeatureRequestStatus::Declined);
    assert_eq!(
        declined.customer_message.as_deref(),
        Some("SSO comes with the Enterprise plan.")
    );
    assert!(declined.customer_notified_at.is_some());
    assert!(declined.items.iter().all(|i| i.entitlement_id.is_none()));

    let queued = emails_queued(&env).await;
    assert_eq!(queued.len(), 1, "{queued:?}");
    let email = &queued[0]["CustomerEmail"];
    assert_eq!(email["kind"], "feature_request_resolved");
    assert_eq!(
        email["context"]["feature_request_id"],
        created.id.as_uuid().to_string()
    );
}

#[rstest]
#[tokio::test]
async fn requests_list_by_status_customer_and_feature(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let store = env.store();
    let sso = feature(&env, "sso", FeatureKind::Boolean).await;
    let seats = feature(&env, "seats", FeatureKind::Limit(LimitCountedBy::App)).await;
    let first = open_request(&env, &sso, &seats).await;
    let second = store
        .create_feature_request(
            &Actor::System,
            TENANT_ID,
            request(CUST_SPOTIFY_ID, vec![item(&seats, Some("unlimited"), None)]),
        )
        .await
        .expect("a second request");

    let list = |filter: FeatureRequestListFilter| async move {
        store
            .list_feature_requests(TENANT_ID, filter, 10)
            .await
            .expect("a list")
            .into_iter()
            .map(|r| r.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        list(FeatureRequestListFilter::default()).await,
        vec![second.id, first.id]
    );
    assert_eq!(
        list(FeatureRequestListFilter {
            oldest_first: true,
            ..Default::default()
        })
        .await,
        vec![first.id, second.id]
    );
    assert_eq!(
        list(FeatureRequestListFilter {
            after: Some(second.id),
            ..Default::default()
        })
        .await,
        vec![first.id]
    );
    assert_eq!(
        list(FeatureRequestListFilter {
            customer_id: Some(CUST_UBER_ID),
            ..Default::default()
        })
        .await,
        vec![first.id]
    );
    assert_eq!(
        list(FeatureRequestListFilter {
            target: Some(RequestTarget::Feature(sso.id)),
            ..Default::default()
        })
        .await,
        vec![first.id]
    );

    store
        .resolve_feature_request(
            &Actor::System,
            TENANT_ID,
            first.id,
            ResolveFeatureRequest {
                decision: FeatureRequestDecision::Accept { grants: vec![] },
                note: None,
                notify_customer: None,
            },
        )
        .await
        .expect("accepted with no grant");
    assert_eq!(
        list(FeatureRequestListFilter {
            statuses: vec![FeatureRequestStatus::Open],
            ..Default::default()
        })
        .await,
        vec![second.id]
    );
    assert_eq!(
        store
            .count_open_feature_requests(TENANT_ID)
            .await
            .expect("a count"),
        1
    );

    let demand = store
        .feature_request_demand(TENANT_ID, 10)
        .await
        .expect("the demand");
    let seats_demand = demand
        .iter()
        .find(|d| d.target == RequestTarget::Feature(seats.id))
        .expect("seats asked for");
    assert_eq!(
        (
            seats_demand.open,
            seats_demand.total,
            seats_demand.customers
        ),
        (1, 2, 2)
    );
    assert_eq!(
        demand[0].target,
        RequestTarget::Feature(seats.id),
        "most open first"
    );
}
