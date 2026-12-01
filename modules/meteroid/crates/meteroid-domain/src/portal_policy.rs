//! What a customer may do in the customer portal: the tenant's access per action, over it the
//! first audience rule admitting the customer, over both the customer's own override.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::eligibility::{CustomerFacts, Eligibility, check};
use crate::json_value_serde;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalAccess {
    #[default]
    Allowed,
    /// Shown, but the customer is sent to the merchant's team.
    AskTeam,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalAction {
    Upgrade,
    Downgrade,
    /// Another option of the plan they are on, e.g. monthly to annual.
    SwitchOption,
    AddSeats,
    RemoveSeats,
    /// Another level of a usage-levels charge.
    ChangeLevels,
    /// Buying an add-on, or more of one.
    BuyAddOns,
    /// Fewer of an add-on, or none.
    RemoveAddOns,
    Cancel,
    ManagePaymentMethods,
    EditBillingDetails,
}

impl PortalAction {
    pub const ALL: [PortalAction; 11] = [
        PortalAction::Upgrade,
        PortalAction::Downgrade,
        PortalAction::SwitchOption,
        PortalAction::AddSeats,
        PortalAction::RemoveSeats,
        PortalAction::ChangeLevels,
        PortalAction::BuyAddOns,
        PortalAction::RemoveAddOns,
        PortalAction::Cancel,
        PortalAction::ManagePaymentMethods,
        PortalAction::EditBillingDetails,
    ];

    /// What the customer does, as a refusal words it.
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
            PortalAction::ManagePaymentMethods => "change your payment methods",
            PortalAction::EditBillingDetails => "change your billing details",
        }
    }
}

/// The access set for some actions; the others take the access set before.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PortalActions(pub BTreeMap<PortalAction, PortalAccess>);

json_value_serde!(PortalActions);

impl PortalActions {
    pub fn get(&self, action: PortalAction) -> Option<PortalAccess> {
        self.0.get(&action).copied()
    }

    pub fn set(&mut self, action: PortalAction, access: Option<PortalAccess>) {
        match access {
            Some(access) => self.0.insert(action, access),
            None => self.0.remove(&action),
        };
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `self` set over `base`.
    fn over(&self, base: &PortalActions) -> PortalActions {
        let mut actions = base.clone();
        actions
            .0
            .extend(self.0.iter().map(|(a, access)| (*a, *access)));
        actions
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

/// The customers `audience` admits get `actions` over the tenant's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortalRule {
    pub name: String,
    pub audience: Eligibility,
    pub actions: PortalActions,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PortalRules(pub Vec<PortalRule>);

json_value_serde!(PortalRules);

/// A tenant's portal policy, as its team sets it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortalPolicySettings {
    pub actions: PortalActions,
    pub increase_payment: IncreasePayment,
    /// In order: the first that admits the customer applies.
    pub rules: Vec<PortalRule>,
}

/// What a customer may do in the portal, every action decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalPolicy {
    actions: PortalActions,
    pub increase_payment: IncreasePayment,
}

impl Default for PortalPolicy {
    fn default() -> Self {
        Self::resolve(
            &PortalPolicySettings::default(),
            &CustomerFacts::default(),
            &PortalActions::default(),
        )
    }
}

impl PortalPolicy {
    pub fn resolve(
        settings: &PortalPolicySettings,
        facts: &CustomerFacts,
        customer_override: &PortalActions,
    ) -> Self {
        let allowed = PortalActions(
            PortalAction::ALL
                .iter()
                .map(|a| (*a, PortalAccess::Allowed))
                .collect(),
        );
        let mut actions = settings.actions.over(&allowed);
        if let Some(rule) = settings
            .rules
            .iter()
            .find(|rule| check(&rule.audience, facts).is_ok())
        {
            actions = rule.actions.over(&actions);
        }
        Self {
            actions: customer_override.over(&actions),
            increase_payment: settings.increase_payment,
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
        match self.access(action) {
            PortalAccess::Allowed => Ok(()),
            access => Err(PortalRefusal { action, access }),
        }
    }
}

/// An action the policy does not let the customer take in the portal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortalRefusal {
    pub action: PortalAction,
    pub access: PortalAccess,
}

impl PortalRefusal {
    pub fn message(&self) -> String {
        match self.access {
            PortalAccess::AskTeam => {
                format!("Please contact us to {}.", self.action.wording())
            }
            _ => format!("You can't {} from the portal.", self.action.wording()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eligibility::PropertyMatch;

    fn actions(set: &[(PortalAction, PortalAccess)]) -> PortalActions {
        PortalActions(set.iter().copied().collect())
    }

    fn enterprise() -> Eligibility {
        Eligibility {
            countries: vec![],
            properties: vec![PropertyMatch {
                key: "tier".to_string(),
                values: vec!["enterprise".to_string()],
            }],
        }
    }

    fn facts(tier: Option<&str>) -> CustomerFacts {
        CustomerFacts {
            country: Some("FR".to_string()),
            properties: tier
                .map(|t| BTreeMap::from([("tier".to_string(), vec![t.to_string()])]))
                .unwrap_or_default(),
        }
    }

    #[test]
    fn nothing_set_allows_everything_paid_at_checkout() {
        let policy = PortalPolicy::default();
        assert!(PortalAction::ALL.iter().all(|a| policy.allows(*a)));
        assert_eq!(policy.increase_payment, IncreasePayment::Checkout);
    }

    #[test]
    fn the_first_admitting_rule_applies_over_the_tenant_and_the_override_over_both() {
        let settings = PortalPolicySettings {
            actions: actions(&[
                (PortalAction::Downgrade, PortalAccess::AskTeam),
                (PortalAction::RemoveSeats, PortalAccess::Hidden),
            ]),
            increase_payment: IncreasePayment::Invoice,
            rules: vec![
                PortalRule {
                    name: "Enterprise".to_string(),
                    audience: enterprise(),
                    actions: actions(&[(PortalAction::Cancel, PortalAccess::AskTeam)]),
                },
                PortalRule {
                    name: "Everyone".to_string(),
                    audience: Eligibility::default(),
                    actions: actions(&[(PortalAction::Cancel, PortalAccess::Hidden)]),
                },
            ],
        };

        let policy = PortalPolicy::resolve(&settings, &facts(Some("enterprise")), &actions(&[]));
        assert_eq!(policy.access(PortalAction::Cancel), PortalAccess::AskTeam);
        assert_eq!(
            policy.access(PortalAction::Downgrade),
            PortalAccess::AskTeam
        );
        assert_eq!(
            policy.access(PortalAction::RemoveSeats),
            PortalAccess::Hidden
        );
        assert_eq!(policy.access(PortalAction::Upgrade), PortalAccess::Allowed);
        assert_eq!(policy.increase_payment, IncreasePayment::Invoice);

        let policy = PortalPolicy::resolve(&settings, &facts(None), &actions(&[]));
        assert_eq!(policy.access(PortalAction::Cancel), PortalAccess::Hidden);

        let policy = PortalPolicy::resolve(
            &settings,
            &facts(Some("enterprise")),
            &actions(&[
                (PortalAction::Cancel, PortalAccess::Allowed),
                (PortalAction::Upgrade, PortalAccess::Hidden),
            ]),
        );
        assert_eq!(policy.access(PortalAction::Cancel), PortalAccess::Allowed);
        assert_eq!(policy.access(PortalAction::Upgrade), PortalAccess::Hidden);
        assert_eq!(
            policy.access(PortalAction::Downgrade),
            PortalAccess::AskTeam
        );
    }

    #[test]
    fn a_refusal_sends_to_the_team_or_says_it_is_not_offered() {
        let policy = PortalPolicy::resolve(
            &PortalPolicySettings {
                actions: actions(&[
                    (PortalAction::Cancel, PortalAccess::AskTeam),
                    (PortalAction::AddSeats, PortalAccess::Hidden),
                ]),
                ..Default::default()
            },
            &facts(None),
            &actions(&[]),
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
    fn stored_as_action_keyed_json() {
        let stored = serde_json::to_value(actions(&[(
            PortalAction::SwitchOption,
            PortalAccess::AskTeam,
        )]))
        .unwrap();
        assert_eq!(stored, serde_json::json!({ "switch_option": "ask_team" }));
        assert_eq!(
            PortalActions::try_from(stored)
                .unwrap()
                .get(PortalAction::SwitchOption),
            Some(PortalAccess::AskTeam)
        );
    }
}
