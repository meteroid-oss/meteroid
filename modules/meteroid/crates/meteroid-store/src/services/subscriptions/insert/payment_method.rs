use meteroid_domain::enums::PlanTypeEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::subscriptions::OnlineMethodsConfig;
use meteroid_domain::subscriptions::PaymentSetupResult;
use meteroid_domain::{
    InvoicingEntityProviderSensitive, PaymentMethodsConfig, SubscriptionActivationCondition,
    needs_no_payment_method,
};

use super::context::SubscriptionCreationContext;
use super::process::DetailedSubscription;
use crate::services::Services;
use error_stack::Report;
use meteroid_domain::StoreResult;

impl Services {
    /// Validates payment configuration and determines if checkout is needed.
    /// Connection creation happens on-demand at checkout time.
    pub(crate) fn setup_payment_provider(
        &self,
        detailed: &DetailedSubscription,
        context: &SubscriptionCreationContext,
    ) -> StoreResult<PaymentSetupResult> {
        let (subscription, customer) = (&detailed.subscription, &detailed.customer);
        if self.bills_nothing(detailed, context)? {
            if checks_out_nothing(detailed) {
                return Err(Report::new(StoreError::InvalidArgument(
                    "A free subscription has nothing to pay at checkout: it starts on its start date or manually".to_string(),
                )));
            }
            return Ok(PaymentSetupResult::external());
        }

        let invoicing_entity_providers = context
            .get_invoicing_entity_providers_for_customer(customer)
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(
                    "No invoicing entity found for customer".to_string(),
                ))
            })?;

        let config = subscription
            .payment_methods_config
            .clone()
            .unwrap_or_else(PaymentMethodsConfig::online);

        let has_online_capability = match &config {
            PaymentMethodsConfig::Online { config } => {
                self.has_online_capability(invoicing_entity_providers, config.as_ref())
            }
            PaymentMethodsConfig::BankTransfer { .. } | PaymentMethodsConfig::External => false,
        };

        if matches!(
            subscription.activation_condition,
            SubscriptionActivationCondition::OnCheckout
        ) && !has_online_capability
        {
            return Err(Report::new(StoreError::InvalidArgument(
                "OnCheckout activation requires card or direct debit to be enabled. Configure a payment provider on the invoicing entity and ensure the subscription uses Online payment config.".to_string(),
            )));
        }

        if subscription.charge_automatically && !has_online_capability {
            return Err(Report::new(StoreError::InvalidArgument(
                "Automatic charging requires card or direct debit to be enabled. Configure a payment provider or set charge_automatically to false.".to_string(),
            )));
        }

        match &config {
            PaymentMethodsConfig::Online { config } => self.setup_online_payment(
                invoicing_entity_providers,
                config.as_ref(),
                subscription.activation_condition.clone(),
            ),
            PaymentMethodsConfig::BankTransfer { account_id } => {
                self.setup_bank_transfer_payment(invoicing_entity_providers, *account_id)
            }
            PaymentMethodsConfig::External => Ok(PaymentSetupResult::external()),
        }
    }

    /// Needs no payment method (`needs_no_payment_method`), unless the subscription adds a
    /// charge. A version without components (or a quote, which loads none) has no entry.
    pub(crate) fn bills_nothing(
        &self,
        detailed: &DetailedSubscription,
        context: &SubscriptionCreationContext,
    ) -> StoreResult<bool> {
        let version = detailed.subscription.plan_version_id;
        let plan = context
            .plans
            .iter()
            .find(|p| p.version_id == version)
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(
                    "No plan found for subscription".to_string(),
                ))
            })?;
        let plan_components = context
            .price_components_by_plan_version
            .get(&version)
            .map_or(&[][..], Vec::as_slice);
        let plan_minimum = context.minimums_by_plan_version.contains_key(&version);
        Ok(needs_no_payment_method(
            plan.plan_type == PlanTypeEnum::Free,
            plan_components,
            detailed.charges(plan_minimum),
        ))
    }

    fn has_online_capability(
        &self,
        invoicing_entity_providers: &InvoicingEntityProviderSensitive,
        online_config: Option<&OnlineMethodsConfig>,
    ) -> bool {
        let card_enabled = online_config
            .and_then(|c| c.card.as_ref())
            .map(|m| m.enabled)
            .unwrap_or(true);

        let direct_debit_enabled = online_config
            .and_then(|c| c.direct_debit.as_ref())
            .map(|m| m.enabled)
            .unwrap_or(true);

        (card_enabled && invoicing_entity_providers.card_provider.is_some())
            || (direct_debit_enabled && invoicing_entity_providers.direct_debit_provider.is_some())
    }

    fn setup_online_payment(
        &self,
        invoicing_entity_providers: &InvoicingEntityProviderSensitive,
        online_config: Option<&OnlineMethodsConfig>,
        condition: SubscriptionActivationCondition,
    ) -> StoreResult<PaymentSetupResult> {
        let checkout = matches!(condition, SubscriptionActivationCondition::OnCheckout);

        if self.has_online_capability(invoicing_entity_providers, online_config) {
            return Ok(PaymentSetupResult { checkout });
        }

        Ok(PaymentSetupResult::external())
    }

    fn setup_bank_transfer_payment(
        &self,
        invoicing_entity_providers: &InvoicingEntityProviderSensitive,
        account_id_override: Option<common_domain::ids::BankAccountId>,
    ) -> StoreResult<PaymentSetupResult> {
        let has_bank_account =
            account_id_override.is_some() || invoicing_entity_providers.bank_account.is_some();

        if has_bank_account {
            return Ok(PaymentSetupResult { checkout: false });
        }

        Ok(PaymentSetupResult::external())
    }
}

/// Started at a checkout of its own, with no trial: a free subscription would wait there for
/// nothing (a checkout's own subscription skips it).
pub(crate) fn checks_out_nothing(detailed: &DetailedSubscription) -> bool {
    detailed.subscription.activation_condition == SubscriptionActivationCondition::OnCheckout
        && !detailed.subscription.skip_checkout_session
        && detailed.trial.is_none()
}
