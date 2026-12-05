//! What customers may do in the portal: the tenant's account settings, a plan's default policy
//! and a subscription's own changes over its policy.
use common_domain::actor::Actor;
use common_domain::ids::{PlanId, PortalPolicyId, SubscriptionId, TenantId};
use meteroid_domain::portal_policy::{
    AccessMap, AccountAction, IncreasePayment, PortalAccess, PortalAction, PortalAssignment,
    PortalPolicy,
};
use meteroid_store::Store;
use meteroid_store::repositories::portal_policies::PortalPoliciesInterface;

fn allowed_or_hidden(allowed: bool) -> PortalAccess {
    if allowed {
        PortalAccess::Allowed
    } else {
        PortalAccess::Hidden
    }
}

/// Each action Allowed (true) or Hidden (false); the tenant's other choices are kept.
pub async fn set_account_actions(
    store: &Store,
    tenant_id: TenantId,
    actions: &[(AccountAction, bool)],
) {
    let mut settings = store.portal_account_settings(tenant_id).await.unwrap();
    for (action, allowed) in actions {
        settings
            .actions
            .set(*action, Some(allowed_or_hidden(*allowed)));
    }
    store
        .save_portal_account_settings(tenant_id, settings)
        .await
        .unwrap();
}

/// Spend limits offered to customers, and whether they may ask a limit to stop their usage.
pub async fn set_spend_limits(store: &Store, tenant_id: TenantId, enabled: bool, stops: bool) {
    let mut settings = store.portal_account_settings(tenant_id).await.unwrap();
    settings
        .actions
        .set(AccountAction::SpendLimits, Some(allowed_or_hidden(enabled)));
    settings.spend_limit_stops = stops;
    store
        .save_portal_account_settings(tenant_id, settings)
        .await
        .unwrap();
}

/// A policy named `name` setting `actions` (the others allowed, increases paid at checkout),
/// made the default of `plan_id`'s subscriptions.
pub async fn plan_policy(
    store: &Store,
    tenant_id: TenantId,
    plan_id: PlanId,
    name: &str,
    actions: &[(PortalAction, PortalAccess)],
) -> PortalPolicyId {
    let policy = store
        .create_portal_policy(
            tenant_id,
            name.to_owned(),
            PortalPolicy::new(
                &AccessMap(actions.iter().copied().collect()),
                IncreasePayment::Checkout,
            ),
        )
        .await
        .unwrap();
    store
        .set_plan_portal_policy(tenant_id, plan_id, Some(policy.id))
        .await
        .unwrap();
    policy.id
}

/// The subscription follows its plan's policy with `actions` changed over it; none clears them.
pub async fn subscription_overrides(
    store: &Store,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    actions: &[(PortalAction, PortalAccess)],
) {
    store
        .save_subscription_portal(
            &Actor::System,
            tenant_id,
            subscription_id,
            PortalAssignment {
                policy_id: None,
                overrides: AccessMap(actions.iter().copied().collect()),
            },
        )
        .await
        .unwrap();
}
