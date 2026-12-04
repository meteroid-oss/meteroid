//! What a customer may do in the customer portal. With a subscription: its named policy (its own,
//! else its plan's, else the built-in matching how the plan is sold) and the subscription's own
//! changes over it. On the account: the tenant's choices and the customer's own over them.
use std::collections::BTreeMap;
use std::str::FromStr;

use common_domain::ids::PortalPolicyId;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalAccess {
    #[default]
    Allowed,
    /// Shown, but the customer is sent to the merchant's team.
    AskTeam,
    Hidden,
}

/// What a customer does with a subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalAction {
    Upgrade,
    Downgrade,
    /// Another option of the plan they are on, e.g. monthly to annual.
    SwitchOption,
    AddSeats,
    RemoveSeats,
    /// Another level of a usage-levels charge; a lower one is a downgrade too.
    ChangeLevels,
    /// Buying an add-on, or more of one.
    BuyAddOns,
    /// Fewer of an add-on, or none.
    RemoveAddOns,
    Cancel,
}

/// What a customer does on their account, whatever their subscriptions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountAction {
    ManagePaymentMethods,
    EditBillingDetails,
    /// Buying credit, paid by card.
    TopUp,
    /// Credit bought automatically when the balance runs low.
    AutoTopUp,
    /// Their own spend limits on usage charges.
    SpendLimits,
}

pub trait Action: Copy + Ord + Serialize + FromStr + 'static {
    const ALL: &'static [Self];
    /// What the customer does, as a refusal words it.
    fn wording(self) -> &'static str;
}

impl FromStr for PortalAction {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        serde_json::from_value(serde_json::Value::String(s.to_string())).map_err(|_| ())
    }
}

impl FromStr for AccountAction {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, ()> {
        serde_json::from_value(serde_json::Value::String(s.to_string())).map_err(|_| ())
    }
}

impl Action for PortalAction {
    const ALL: &'static [Self] = &[
        PortalAction::Upgrade,
        PortalAction::Downgrade,
        PortalAction::SwitchOption,
        PortalAction::AddSeats,
        PortalAction::RemoveSeats,
        PortalAction::ChangeLevels,
        PortalAction::BuyAddOns,
        PortalAction::RemoveAddOns,
        PortalAction::Cancel,
    ];

    fn wording(self) -> &'static str {
        match self {
            PortalAction::Upgrade => "upgrade your plan",
            PortalAction::Downgrade => "downgrade your plan",
            PortalAction::SwitchOption => "switch your billing option",
            PortalAction::AddSeats => "add seats",
            PortalAction::RemoveSeats => "remove seats",
            PortalAction::ChangeLevels => "change your level",
            PortalAction::BuyAddOns => "add add-ons",
            PortalAction::RemoveAddOns => "remove add-ons",
            PortalAction::Cancel => "cancel your subscription",
        }
    }
}

impl Action for AccountAction {
    const ALL: &'static [Self] = &[
        AccountAction::ManagePaymentMethods,
        AccountAction::EditBillingDetails,
        AccountAction::TopUp,
        AccountAction::AutoTopUp,
        AccountAction::SpendLimits,
    ];

    fn wording(self) -> &'static str {
        match self {
            AccountAction::ManagePaymentMethods => "change your payment methods",
            AccountAction::EditBillingDetails => "change your billing details",
            AccountAction::TopUp => "buy credit",
            AccountAction::AutoTopUp => "set up automatic top-ups",
            AccountAction::SpendLimits => "set spend limits",
        }
    }
}

impl AccountAction {
    /// Before the tenant chooses: payment methods and billing details allowed, credit off.
    pub fn default_access(self) -> PortalAccess {
        match self {
            AccountAction::ManagePaymentMethods | AccountAction::EditBillingDetails => {
                PortalAccess::Allowed
            }
            AccountAction::TopUp | AccountAction::AutoTopUp | AccountAction::SpendLimits => {
                PortalAccess::Hidden
            }
        }
    }
}

/// The access set for some actions; the others take the access set before. Stored as JSON keyed
/// by action; keys of another kind of action are ignored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct AccessMap<A: Action>(pub BTreeMap<A, PortalAccess>);

pub type PortalActions = AccessMap<PortalAction>;
pub type AccountActions = AccessMap<AccountAction>;

impl<A: Action> Default for AccessMap<A> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<'de, A: Action> Deserialize<'de> for AccessMap<A> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = BTreeMap::<String, PortalAccess>::deserialize(deserializer)?;
        Ok(Self(
            raw.into_iter()
                .filter_map(|(key, access)| Some((A::from_str(&key).ok()?, access)))
                .collect(),
        ))
    }
}

impl<A: Action> TryFrom<serde_json::Value> for AccessMap<A> {
    type Error = error_stack::Report<crate::errors::StoreError>;

    fn try_from(value: serde_json::Value) -> Result<Self, Self::Error> {
        serde_json::from_value(value).map_err(|e| {
            error_stack::Report::new(crate::errors::StoreError::SerdeError(
                "Failed to deserialize portal actions".to_string(),
                e,
            ))
        })
    }
}

impl<A: Action> AccessMap<A> {
    pub fn all(access: impl Fn(A) -> PortalAccess) -> Self {
        Self(A::ALL.iter().map(|a| (*a, access(*a))).collect())
    }

    pub fn get(&self, action: A) -> Option<PortalAccess> {
        self.0.get(&action).copied()
    }

    pub fn set(&mut self, action: A, access: Option<PortalAccess>) {
        match access {
            Some(access) => self.0.insert(action, access),
            None => self.0.remove(&action),
        };
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `self` set over `base`.
    pub fn over(&self, base: &Self) -> Self {
        let mut actions = base.clone();
        actions
            .0
            .extend(self.0.iter().map(|(a, access)| (*a, *access)));
        actions
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// How an increase made in the portal (an upgrade, an add-on bought) is paid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncreasePayment {
    /// At checkout before it applies, when the payment can be taken online; else as `Invoice`.
    #[default]
    Checkout,
    /// Applied at once and billed on an invoice, charged to the payment method on file if any.
    Invoice,
}

impl IncreasePayment {
    pub fn as_str(self) -> &'static str {
        match self {
            IncreasePayment::Checkout => "checkout",
            IncreasePayment::Invoice => "invoice",
        }
    }

    pub fn parse(stored: &str) -> Self {
        match stored {
            "invoice" => IncreasePayment::Invoice,
            _ => IncreasePayment::Checkout,
        }
    }
}

/// The two policies every tenant has; editable, never deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltInPortalPolicy {
    /// The default of a plan sold self-serve: everything allowed, increases paid at checkout.
    SelfServe,
    /// The default of a plan that contacts sales: everything through the team, invoiced.
    SalesLed,
}

impl BuiltInPortalPolicy {
    pub const ALL: [BuiltInPortalPolicy; 2] = [
        BuiltInPortalPolicy::SelfServe,
        BuiltInPortalPolicy::SalesLed,
    ];

    pub fn of_plan(sales_led: bool) -> Self {
        if sales_led {
            BuiltInPortalPolicy::SalesLed
        } else {
            BuiltInPortalPolicy::SelfServe
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BuiltInPortalPolicy::SelfServe => "Self-serve",
            BuiltInPortalPolicy::SalesLed => "Sales-led",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            BuiltInPortalPolicy::SelfServe => "self_serve",
            BuiltInPortalPolicy::SalesLed => "sales_led",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            "self_serve" => Some(BuiltInPortalPolicy::SelfServe),
            "sales_led" => Some(BuiltInPortalPolicy::SalesLed),
            _ => None,
        }
    }

    /// Its choices until the tenant edits it.
    pub fn defaults(self) -> PortalPolicy {
        match self {
            BuiltInPortalPolicy::SelfServe => PortalPolicy {
                actions: PortalActions::all(|_| PortalAccess::Allowed),
                increase_payment: IncreasePayment::Checkout,
            },
            BuiltInPortalPolicy::SalesLed => PortalPolicy {
                actions: PortalActions::all(|_| PortalAccess::AskTeam),
                increase_payment: IncreasePayment::Invoice,
            },
        }
    }
}

/// A tenant's named set of choices for subscription actions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedPortalPolicy {
    pub id: PortalPolicyId,
    pub name: String,
    pub built_in: Option<BuiltInPortalPolicy>,
    /// Every subscription action decided.
    pub policy: PortalPolicy,
}

/// A subscription's own policy (none: its plan's) and the actions it changes over it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortalAssignment {
    pub policy_id: Option<PortalPolicyId>,
    pub overrides: PortalActions,
}

/// A named policy, with how many plans default to it and how many live subscriptions follow it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalPolicyUse {
    pub policy: NamedPortalPolicy,
    pub plans: u32,
    pub subscriptions: u32,
}

/// A subscription's (or quote's) choice, the policy it follows without one, and the outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalChoice {
    pub assignment: PortalAssignment,
    pub default_policy: NamedPortalPolicy,
    pub effective: PortalPolicy,
}

/// What a customer may do with a subscription, every action decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalPolicy {
    actions: PortalActions,
    pub increase_payment: IncreasePayment,
}

impl Default for PortalPolicy {
    fn default() -> Self {
        BuiltInPortalPolicy::SelfServe.defaults()
    }
}

impl PortalPolicy {
    /// `actions` over all allowed, so every action is decided.
    pub fn new(actions: &PortalActions, increase_payment: IncreasePayment) -> Self {
        Self {
            actions: actions.over(&PortalActions::all(|_| PortalAccess::Allowed)),
            increase_payment,
        }
    }

    /// The subscription's `overrides` over this policy.
    pub fn with_overrides(&self, overrides: &PortalActions) -> Self {
        Self {
            actions: overrides.over(&self.actions),
            increase_payment: self.increase_payment,
        }
    }

    pub fn access(&self, action: PortalAction) -> PortalAccess {
        self.actions.get(action).unwrap_or_default()
    }

    pub fn allows(&self, action: PortalAction) -> bool {
        self.access(action) == PortalAccess::Allowed
    }

    /// Every action, each with its access.
    pub fn actions(&self) -> &PortalActions {
        &self.actions
    }

    pub fn ensure(&self, action: PortalAction) -> Result<(), PortalRefusal> {
        refuse_unless_allowed(action, self.access(action))
    }
}

/// The tenant's account choices for the portal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortalAccountSettings {
    pub actions: AccountActions,
    /// The merchant's product stops usage at a customer's spend limit, so customers may ask for it.
    pub spend_limit_stops: bool,
}

/// What a customer may do on their account, every action decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalAccount {
    actions: AccountActions,
    pub spend_limit_stops: bool,
}

impl Default for PortalAccount {
    fn default() -> Self {
        Self::resolve(
            &PortalAccountSettings::default(),
            &AccountActions::default(),
        )
    }
}

impl PortalAccount {
    pub fn resolve(settings: &PortalAccountSettings, customer_override: &AccountActions) -> Self {
        let defaults = AccountActions::all(AccountAction::default_access);
        Self {
            actions: customer_override.over(&settings.actions.over(&defaults)),
            spend_limit_stops: settings.spend_limit_stops,
        }
    }

    pub fn access(&self, action: AccountAction) -> PortalAccess {
        self.actions
            .get(action)
            .unwrap_or_else(|| action.default_access())
    }

    pub fn allows(&self, action: AccountAction) -> bool {
        self.access(action) == PortalAccess::Allowed
    }

    pub fn actions(&self) -> &AccountActions {
        &self.actions
    }

    pub fn ensure(&self, action: AccountAction) -> Result<(), PortalRefusal> {
        refuse_unless_allowed(action, self.access(action))
    }
}

fn refuse_unless_allowed<A: Action>(action: A, access: PortalAccess) -> Result<(), PortalRefusal> {
    match access {
        PortalAccess::Allowed => Ok(()),
        access => Err(PortalRefusal {
            wording: action.wording(),
            access,
        }),
    }
}

/// An action the customer may not take in the portal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortalRefusal {
    wording: &'static str,
    pub access: PortalAccess,
}

impl PortalRefusal {
    pub fn message(&self) -> String {
        match self.access {
            PortalAccess::AskTeam => format!("Please contact us to {}.", self.wording),
            _ => format!("You can't {} from the portal.", self.wording),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actions(set: &[(PortalAction, PortalAccess)]) -> PortalActions {
        AccessMap(set.iter().copied().collect())
    }

    #[test]
    fn self_serve_allows_everything_paid_at_checkout_and_sales_led_sends_to_the_team() {
        let policy = PortalPolicy::default();
        assert!(PortalAction::ALL.iter().all(|a| policy.allows(*a)));
        assert_eq!(policy.increase_payment, IncreasePayment::Checkout);

        let sales = BuiltInPortalPolicy::SalesLed.defaults();
        assert!(
            PortalAction::ALL
                .iter()
                .all(|a| sales.access(*a) == PortalAccess::AskTeam)
        );
        assert_eq!(sales.increase_payment, IncreasePayment::Invoice);
    }

    #[test]
    fn a_subscription_override_changes_only_its_actions() {
        let policy = BuiltInPortalPolicy::SalesLed
            .defaults()
            .with_overrides(&actions(&[(
                PortalAction::BuyAddOns,
                PortalAccess::Allowed,
            )]));
        assert!(policy.allows(PortalAction::BuyAddOns));
        assert_eq!(policy.access(PortalAction::Cancel), PortalAccess::AskTeam);
        assert_eq!(policy.increase_payment, IncreasePayment::Invoice);
    }

    #[test]
    fn account_credit_is_off_until_turned_on_and_the_customer_override_wins() {
        let account = PortalAccount::default();
        assert!(account.allows(AccountAction::ManagePaymentMethods));
        assert_eq!(account.access(AccountAction::TopUp), PortalAccess::Hidden);

        let settings = PortalAccountSettings {
            actions: AccessMap([(AccountAction::TopUp, PortalAccess::Allowed)].into()),
            spend_limit_stops: false,
        };
        let own = AccessMap([(AccountAction::TopUp, PortalAccess::AskTeam)].into());
        assert!(
            PortalAccount::resolve(&settings, &AccountActions::default())
                .allows(AccountAction::TopUp)
        );
        assert_eq!(
            PortalAccount::resolve(&settings, &own).access(AccountAction::TopUp),
            PortalAccess::AskTeam
        );
    }

    #[test]
    fn a_refusal_sends_to_the_team_or_says_it_is_not_offered() {
        let policy = PortalPolicy::new(
            &actions(&[
                (PortalAction::Cancel, PortalAccess::AskTeam),
                (PortalAction::AddSeats, PortalAccess::Hidden),
            ]),
            IncreasePayment::Checkout,
        );
        assert_eq!(
            policy.ensure(PortalAction::Cancel).unwrap_err().message(),
            "Please contact us to cancel your subscription."
        );
        assert_eq!(
            policy.ensure(PortalAction::AddSeats).unwrap_err().message(),
            "You can't add seats from the portal."
        );
        assert!(policy.ensure(PortalAction::Upgrade).is_ok());
    }

    #[test]
    fn stored_as_action_keyed_json_ignoring_the_other_kind() {
        let stored = serde_json::json!({ "switch_option": "ask_team", "top_up": "allowed" });
        let subscription = PortalActions::try_from(stored.clone()).unwrap();
        assert_eq!(
            subscription.get(PortalAction::SwitchOption),
            Some(PortalAccess::AskTeam)
        );
        assert_eq!(subscription.0.len(), 1);
        let account = AccountActions::try_from(stored).unwrap();
        assert_eq!(
            account.get(AccountAction::TopUp),
            Some(PortalAccess::Allowed)
        );
        assert_eq!(account.0.len(), 1);
        assert_eq!(
            subscription.to_json(),
            serde_json::json!({ "switch_option": "ask_team" })
        );
    }
}
