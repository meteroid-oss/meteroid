//! The customer portal policy, as the API carries it.
use meteroid_domain::eligibility::{Eligibility, PropertyMatch};
use meteroid_domain::portal_policy::{
    IncreasePayment, PortalAccess, PortalAction, PortalActions, PortalPolicySettings, PortalRule,
};
use meteroid_grpc::meteroid::api::eligibility::v1 as eligibility;
use meteroid_grpc::meteroid::api::selfserve::v1 as server;

fn access_to_proto(access: Option<PortalAccess>) -> i32 {
    match access {
        None => server::PortalAccess::Unspecified,
        Some(PortalAccess::Allowed) => server::PortalAccess::Allowed,
        Some(PortalAccess::AskTeam) => server::PortalAccess::AskTeam,
        Some(PortalAccess::Hidden) => server::PortalAccess::Hidden,
    }
    .into()
}

fn access_from_proto(value: i32) -> Option<PortalAccess> {
    match server::PortalAccess::try_from(value).ok()? {
        server::PortalAccess::Unspecified => None,
        server::PortalAccess::Allowed => Some(PortalAccess::Allowed),
        server::PortalAccess::AskTeam => Some(PortalAccess::AskTeam),
        server::PortalAccess::Hidden => Some(PortalAccess::Hidden),
    }
}

pub fn actions_to_proto(actions: &PortalActions) -> server::PortalActions {
    let access = |action| access_to_proto(actions.get(action));
    server::PortalActions {
        upgrade: access(PortalAction::Upgrade),
        downgrade: access(PortalAction::Downgrade),
        switch_option: access(PortalAction::SwitchOption),
        add_seats: access(PortalAction::AddSeats),
        remove_seats: access(PortalAction::RemoveSeats),
        change_levels: access(PortalAction::ChangeLevels),
        buy_add_ons: access(PortalAction::BuyAddOns),
        remove_add_ons: access(PortalAction::RemoveAddOns),
        cancel: access(PortalAction::Cancel),
        manage_payment_methods: access(PortalAction::ManagePaymentMethods),
        edit_billing_details: access(PortalAction::EditBillingDetails),
    }
}

pub fn actions_from_proto(actions: Option<server::PortalActions>) -> PortalActions {
    let actions = actions.unwrap_or_default();
    let mut set = PortalActions::default();
    for (action, value) in [
        (PortalAction::Upgrade, actions.upgrade),
        (PortalAction::Downgrade, actions.downgrade),
        (PortalAction::SwitchOption, actions.switch_option),
        (PortalAction::AddSeats, actions.add_seats),
        (PortalAction::RemoveSeats, actions.remove_seats),
        (PortalAction::ChangeLevels, actions.change_levels),
        (PortalAction::BuyAddOns, actions.buy_add_ons),
        (PortalAction::RemoveAddOns, actions.remove_add_ons),
        (PortalAction::Cancel, actions.cancel),
        (
            PortalAction::ManagePaymentMethods,
            actions.manage_payment_methods,
        ),
        (
            PortalAction::EditBillingDetails,
            actions.edit_billing_details,
        ),
    ] {
        set.set(action, access_from_proto(value));
    }
    set
}

fn audience_to_proto(rule: Eligibility) -> eligibility::Eligibility {
    eligibility::Eligibility {
        countries: rule.countries,
        properties: rule
            .properties
            .into_iter()
            .map(|p| eligibility::PropertyMatch {
                key: p.key,
                values: p.values,
            })
            .collect(),
    }
}

fn audience_from_proto(rule: Option<eligibility::Eligibility>) -> Eligibility {
    let rule = rule.unwrap_or_default();
    Eligibility {
        countries: rule.countries,
        properties: rule
            .properties
            .into_iter()
            .map(|p| PropertyMatch {
                key: p.key,
                values: p.values,
            })
            .collect(),
    }
}

pub fn settings_to_proto(settings: PortalPolicySettings) -> server::PortalPolicy {
    server::PortalPolicy {
        actions: Some(actions_to_proto(&settings.actions)),
        increase_payment: match settings.increase_payment {
            IncreasePayment::Checkout => server::IncreasePayment::Checkout,
            IncreasePayment::Invoice => server::IncreasePayment::Invoice,
        }
        .into(),
        rules: settings
            .rules
            .into_iter()
            .map(|rule| server::PortalRule {
                name: rule.name,
                audience: Some(audience_to_proto(rule.audience)),
                actions: Some(actions_to_proto(&rule.actions)),
            })
            .collect(),
    }
}

/// The store normalizes and validates the audiences.
pub fn settings_from_proto(policy: Option<server::PortalPolicy>) -> PortalPolicySettings {
    let policy = policy.unwrap_or_default();
    PortalPolicySettings {
        actions: actions_from_proto(policy.actions),
        increase_payment: match server::IncreasePayment::try_from(policy.increase_payment) {
            Ok(server::IncreasePayment::Invoice) => IncreasePayment::Invoice,
            _ => IncreasePayment::Checkout,
        },
        rules: policy
            .rules
            .into_iter()
            .map(|rule| PortalRule {
                name: rule.name,
                audience: audience_from_proto(rule.audience),
                actions: actions_from_proto(rule.actions),
            })
            .collect(),
    }
}
