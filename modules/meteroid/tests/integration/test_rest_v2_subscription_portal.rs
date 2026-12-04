//! A subscription created through API v2 with its own portal policy and actions set over it:
//! saved as the dashboard saves it, read back on the subscription; an unknown policy refused at
//! its field before anything is created.
use crate::data::ids::TENANT_ID;
use crate::helpers::rest_v2::{Answer, Fixture, fixture, seed};
use common_domain::ids::{BaseId, PortalPolicyId, SubscriptionId};
use meteroid_domain::portal_policy::{
    IncreasePayment, PortalAccess, PortalAction, PortalActions, PortalPolicy,
};
use meteroid_store::repositories::PortalPoliciesInterface;
use reqwest::StatusCode;
use serde_json::{Value, json};

async fn create(f: &Fixture, key: &str, portal: Option<Value>) -> Answer {
    let mut body = json!({
        "customer": "spotify",
        "plan": "studio",
        "option": "monthly",
        "external_id": key,
        "quantities": {"users": "1"},
        "invoicing": {"charge_automatically": false}
    });
    if let Some(portal) = portal {
        body["portal"] = portal;
    }
    f.post_once("/api/v2/subscriptions", key, body).await
}

#[tokio::test]
async fn test_rest_v2_subscription_created_with_portal_policy() {
    let f = fixture().await;
    seed(&f).await;
    let policy = f
        .setup
        .store
        .create_portal_policy(
            TENANT_ID,
            "Enterprise accounts".to_owned(),
            PortalPolicy::new(&PortalActions::default(), IncreasePayment::Invoice),
        )
        .await
        .unwrap();

    let created = create(
        &f,
        "portal-own",
        Some(json!({
            "policy_id": policy.id.to_string(),
            "actions": {"cancel": "hidden", "upgrade": "ask_team"}
        })),
    )
    .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let expected = json!({
        "policy_id": policy.id.to_string(),
        "actions": {"upgrade": "ask_team", "cancel": "hidden"}
    });
    assert_eq!(created.body["portal"], expected);

    let id: SubscriptionId = created.body["id"].as_str().unwrap().parse().unwrap();
    let choice = f
        .setup
        .store
        .subscription_portal(TENANT_ID, id)
        .await
        .unwrap();
    assert_eq!(choice.assignment.policy_id, Some(policy.id));
    let mut overrides = PortalActions::default();
    overrides.set(PortalAction::Cancel, Some(PortalAccess::Hidden));
    overrides.set(PortalAction::Upgrade, Some(PortalAccess::AskTeam));
    assert_eq!(choice.assignment.overrides, overrides);
    assert_eq!(
        choice.effective.access(PortalAction::Cancel),
        PortalAccess::Hidden
    );
    assert_eq!(
        choice.effective.access(PortalAction::Upgrade),
        PortalAccess::AskTeam
    );
    assert_eq!(
        choice.effective.access(PortalAction::AddSeats),
        PortalAccess::Allowed
    );
    assert_eq!(choice.effective.increase_payment, IncreasePayment::Invoice);

    let read = f.get(&format!("/api/v2/subscriptions/{id}")).await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    assert_eq!(read.body["portal"], expected);
    let summary = f.get(&format!("/api/v2/subscriptions/{id}/summary")).await;
    assert!(summary.body.get("portal").is_none(), "{:#}", summary.body);
}

#[tokio::test]
async fn test_rest_v2_subscription_unknown_portal_policy_refused() {
    let f = fixture().await;
    seed(&f).await;
    let unknown = PortalPolicyId::new().to_string();

    let refused = create(
        &f,
        "portal-unknown",
        Some(json!({"policy_id": unknown, "actions": {"cancel": "hidden"}})),
    )
    .await;
    assert_eq!(
        refused.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        refused.body
    );
    assert_eq!(refused.body["errors"][0]["path"], "/portal/policy_id");
    assert_eq!(refused.body["errors"][0]["code"], "not_found");
    let missing = f.get("/api/v2/subscriptions/portal-unknown").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{:#}", missing.body);

    // Without a portal it follows its plan's default, with no actions of its own.
    let plain = create(&f, "portal-plain", None).await;
    assert_eq!(plain.status, StatusCode::CREATED, "{:#}", plain.body);
    assert_eq!(
        plain.body["portal"],
        json!({"policy_id": null, "actions": {}})
    );
}
