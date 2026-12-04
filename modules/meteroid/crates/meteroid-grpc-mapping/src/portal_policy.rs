//! Portal policies and account choices, as the API carries them.
use common_domain::ids::PortalPolicyId;
use meteroid_domain::portal_policy::{
    AccountAction, AccountActions, BuiltInPortalPolicy, IncreasePayment, NamedPortalPolicy,
    PortalAccess, PortalAccountSettings, PortalAction, PortalActions, PortalAssignment,
    PortalChoice, PortalPolicy,
};
use meteroid_grpc::meteroid::api::selfserve::v1 as server;
use tonic::Status;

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
    ] {
        set.set(action, access_from_proto(value));
    }
    set
}

pub fn account_actions_to_proto(actions: &AccountActions) -> server::AccountActions {
    let access = |action| access_to_proto(actions.get(action));
    server::AccountActions {
        manage_payment_methods: access(AccountAction::ManagePaymentMethods),
        edit_billing_details: access(AccountAction::EditBillingDetails),
        top_up: access(AccountAction::TopUp),
        auto_top_up: access(AccountAction::AutoTopUp),
        spend_limits: access(AccountAction::SpendLimits),
    }
}

pub fn account_actions_from_proto(actions: Option<server::AccountActions>) -> AccountActions {
    let actions = actions.unwrap_or_default();
    let mut set = AccountActions::default();
    for (action, value) in [
        (
            AccountAction::ManagePaymentMethods,
            actions.manage_payment_methods,
        ),
        (
            AccountAction::EditBillingDetails,
            actions.edit_billing_details,
        ),
        (AccountAction::TopUp, actions.top_up),
        (AccountAction::AutoTopUp, actions.auto_top_up),
        (AccountAction::SpendLimits, actions.spend_limits),
    ] {
        set.set(action, access_from_proto(value));
    }
    set
}

pub fn increase_payment_to_proto(payment: IncreasePayment) -> i32 {
    match payment {
        IncreasePayment::Checkout => server::IncreasePayment::Checkout,
        IncreasePayment::Invoice => server::IncreasePayment::Invoice,
    }
    .into()
}

pub fn increase_payment_from_proto(value: i32) -> IncreasePayment {
    match server::IncreasePayment::try_from(value) {
        Ok(server::IncreasePayment::Invoice) => IncreasePayment::Invoice,
        _ => IncreasePayment::Checkout,
    }
}

/// Every action decided: those left unspecified are allowed.
pub fn policy_from_proto(
    actions: Option<server::PortalActions>,
    increase_payment: i32,
) -> PortalPolicy {
    PortalPolicy::new(
        &actions_from_proto(actions),
        increase_payment_from_proto(increase_payment),
    )
}

pub fn named_policy_to_proto(
    policy: &NamedPortalPolicy,
    plans: u32,
    subscriptions: u32,
) -> server::PortalPolicy {
    server::PortalPolicy {
        id: policy.id.as_proto(),
        name: policy.name.clone(),
        built_in: match policy.built_in {
            None => server::BuiltInPortalPolicy::None,
            Some(BuiltInPortalPolicy::SelfServe) => server::BuiltInPortalPolicy::SelfServe,
            Some(BuiltInPortalPolicy::SalesLed) => server::BuiltInPortalPolicy::SalesLed,
        }
        .into(),
        actions: Some(actions_to_proto(policy.policy.actions())),
        increase_payment: increase_payment_to_proto(policy.policy.increase_payment),
        plans,
        subscriptions,
    }
}

pub fn assignment_from_proto(
    assignment: Option<server::PortalAssignment>,
) -> Result<PortalAssignment, Status> {
    let assignment = assignment.unwrap_or_default();
    Ok(PortalAssignment {
        policy_id: assignment
            .portal_policy_id
            .filter(|id| !id.is_empty())
            .map(|id| PortalPolicyId::from_proto(&id))
            .transpose()?,
        overrides: actions_from_proto(assignment.overrides),
    })
}

pub fn choice_to_proto(choice: &PortalChoice) -> server::PortalChoice {
    server::PortalChoice {
        assignment: Some(server::PortalAssignment {
            portal_policy_id: choice.assignment.policy_id.map(|id| id.as_proto()),
            overrides: Some(actions_to_proto(&choice.assignment.overrides)),
        }),
        default_policy: Some(named_policy_to_proto(&choice.default_policy, 0, 0)),
        effective: Some(actions_to_proto(choice.effective.actions())),
        effective_increase_payment: increase_payment_to_proto(choice.effective.increase_payment),
    }
}

pub fn account_to_proto(settings: &PortalAccountSettings) -> server::PortalAccount {
    server::PortalAccount {
        actions: Some(account_actions_to_proto(&settings.actions)),
        spend_limit_stops: settings.spend_limit_stops,
    }
}

pub fn account_from_proto(account: Option<server::PortalAccount>) -> PortalAccountSettings {
    let account = account.unwrap_or_default();
    PortalAccountSettings {
        actions: account_actions_from_proto(account.actions),
        spend_limit_stops: account.spend_limit_stops,
    }
}
