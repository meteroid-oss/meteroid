//! Test-gateway cards without a browser, for tests and server-side integrations against a test
//! instance: a checkout paid as the hosted page pays it, and a card saved for a customer as the
//! portal saves one.
use crate::adapters::payment::initialize_payment_connector;
use crate::repositories::SubscriptionInterface;
use crate::repositories::checkout_sessions::CheckoutSessionsInterface;
use crate::repositories::connectors::ConnectorsInterface;
use crate::repositories::customer_connection::CustomerConnectionInterface;
use crate::repositories::customer_payment_methods::CustomerPaymentMethodsInterface;
use crate::repositories::customers::CustomersInterfaceAuto;
use crate::repositories::subscriptions::SubscriptionInterfaceAuto;
use crate::services::ServicesEdge;
use common_domain::ids::{
    BaseId, CheckoutSessionId, CustomerId, CustomerPaymentMethodId, TenantId,
};
use error_stack::{Report, ResultExt};
use meteroid_domain::StoreResult;
use meteroid_domain::checkout_sessions::CheckoutCompletionResult;
use meteroid_domain::customer_payment_methods::{CustomerPaymentMethod, CustomerPaymentMethodNew};
use meteroid_domain::customers::Customer;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::enums::PaymentProvider;
use meteroid_domain::errors::StoreError;
use meteroid_domain::{CheckoutSession, CheckoutSessionStatus, CheckoutType};

/// Why a checkout is not completed on the test gateway.
pub const NOT_ON_TEST_GATEWAY: &str = "Only a checkout whose customer pays by card on the test \
     gateway is completed through the API: on any other, the customer pays on the hosted page";
/// Why no test card is saved for a customer.
pub const CARD_NOT_ON_TEST_GATEWAY: &str = "Only a customer whose invoicing entity takes cards \
     on the test gateway is given a test card";

/// How the test gateway charges a test card: each is one card of its catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestCard {
    Succeeds,
    Declines,
    InsufficientFunds,
    AuthenticationRequired,
}

impl TestCard {
    /// `<behavior>_card_<brand>-<last4>` of `mock_pm_…`, which the mock adapter parses.
    fn scenario(self) -> &'static str {
        match self {
            Self::Succeeds => "ok_card_visa-4242",
            Self::Declines => "decline_card_visa-0002",
            Self::InsufficientFunds => "funds_card_visa-9995",
            Self::AuthenticationRequired => "auth_card_visa-3063",
        }
    }
}

impl ServicesEdge {
    /// Pays a checkout with a new test card that succeeds, for the amount the hosted page would
    /// show: a self-serve one, a subscription's activation, a plan change, an add-on purchase.
    pub async fn complete_checkout_on_test_gateway(
        &self,
        tenant_id: TenantId,
        checkout_session_id: CheckoutSessionId,
    ) -> StoreResult<CheckoutCompletionResult> {
        let store = &self.store;
        let session = store
            .get_checkout_session(tenant_id, checkout_session_id)
            .await?;
        if session.status != CheckoutSessionStatus::Created {
            return Err(Report::new(StoreError::FailedPrecondition(
                "Only a checkout waiting for the customer is completed".to_owned(),
            )));
        }
        if session.checkout_type == CheckoutType::TopUp {
            return Err(Report::new(StoreError::FailedPrecondition(
                "A top-up checkout is completed on its hosted page only".to_owned(),
            )));
        }
        let customer = store
            .find_customer_by_id(session.customer_id, tenant_id)
            .await?;
        let method = self
            .save_test_card(
                tenant_id,
                &customer,
                TestCard::Succeeds,
                NOT_ON_TEST_GATEWAY,
            )
            .await?;
        let (amount_due, currency) = self.hosted_page_amount(tenant_id, &session).await?;
        let amount = u64::try_from(amount_due).map_err(|_| {
            Report::new(StoreError::InvalidArgument(
                "the checkout's amount due is negative".to_owned(),
            ))
        })?;
        self.complete_checkout(
            tenant_id,
            checkout_session_id,
            method.id,
            amount,
            currency,
            None,
        )
        .await
    }

    /// What the checkout's hosted page asks the customer to pay, and in which currency.
    async fn hosted_page_amount(
        &self,
        tenant_id: TenantId,
        session: &CheckoutSession,
    ) -> StoreResult<(i64, String)> {
        let subscription_id = || {
            session.subscription_id.ok_or_else(|| {
                Report::new(StoreError::InvalidArgument(
                    "the checkout names no subscription".to_owned(),
                ))
            })
        };
        Ok(match session.checkout_type {
            CheckoutType::SelfServe => {
                let details = self
                    .build_preview_subscription_details(session, tenant_id, None)
                    .await?;
                let invoice = self.compute_new_subscription_invoice(&details).await?;
                (invoice.amount_due, details.subscription.currency)
            }
            CheckoutType::SubscriptionActivation => {
                let details = self
                    .store
                    .get_subscription_details(tenant_id, subscription_id()?)
                    .await?;
                let invoice = self
                    .compute_period_invoice(&details.subscription.current_period_start, &details)
                    .await?;
                (invoice.amount_due, details.subscription.currency)
            }
            CheckoutType::PlanChange => {
                let subscription_id = subscription_id()?;
                let change_date = session.change_date.ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(
                        "the plan change checkout has no change date".to_owned(),
                    ))
                })?;
                let invoice = self
                    .compute_plan_change_checkout_quote(
                        subscription_id,
                        tenant_id,
                        session.plan_target()?,
                        &session.component_params(),
                        change_date,
                        session.coupon_code.as_deref(),
                        Some(session.id),
                    )
                    .await?
                    .invoice;
                let subscription = self
                    .store
                    .get_subscription(tenant_id, subscription_id)
                    .await?;
                (invoice.amount_due, subscription.currency)
            }
            CheckoutType::AddonPurchase => {
                let subscription_id = subscription_id()?;
                let add_ons = session.add_ons.as_ref().ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(
                        "the add-on checkout names no add-on".to_owned(),
                    ))
                })?;
                let subscription = self
                    .store
                    .get_subscription(tenant_id, subscription_id)
                    .await?;
                // Priced on the day it completes, as its completion prices it.
                let (invoice, _) = self
                    .compute_addon_purchase_checkout_quote(
                        tenant_id,
                        subscription_id,
                        &add_ons.add_ons,
                        subscription.timezone_history.day_of(common_clock::now()),
                        session.coupon_code.as_deref(),
                        Some(session.id),
                    )
                    .await?;
                (invoice.amount_due, subscription.currency)
            }
            CheckoutType::TopUp => unreachable!("refused above"),
        })
    }

    /// Saves a new test card for the customer, on its invoicing entity's card connector, which
    /// must be the test gateway; the customer's default when `default`.
    pub async fn add_test_card(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        customer_id: CustomerId,
        card: TestCard,
        default: bool,
    ) -> StoreResult<CustomerPaymentMethod> {
        let customer = self
            .store
            .find_customer_by_id(customer_id, tenant_id)
            .await?;
        let method = self
            .save_test_card(tenant_id, &customer, card, CARD_NOT_ON_TEST_GATEWAY)
            .await?;
        if default {
            self.services
                .adopt_default_payment_method(
                    actor,
                    tenant_id,
                    customer.id,
                    method.id,
                    crate::services::DefaultMethodAdoption::Replace,
                )
                .await?;
        }
        Ok(method)
    }

    async fn save_test_card(
        &self,
        tenant_id: TenantId,
        customer: &Customer,
        card: TestCard,
        refusal: &'static str,
    ) -> StoreResult<CustomerPaymentMethod> {
        let store = &self.store;
        let (connection, _) = self
            .get_or_create_customer_connections(
                tenant_id,
                customer.id,
                customer.invoicing_entity_id,
            )
            .await?;
        let not_on_test_gateway =
            || Report::new(StoreError::FailedPrecondition(refusal.to_owned()));
        let connection = store
            .get_connection_by_id(&tenant_id, &connection.ok_or_else(not_on_test_gateway)?)
            .await?;
        let connector = store
            .get_connector_with_data(connection.connector_id, tenant_id)
            .await?;
        if connector.payment_provider() != Some(PaymentProvider::Mock) {
            return Err(not_on_test_gateway());
        }
        let external_payment_method_id = format!(
            "mock_pm_{}_{}",
            card.scenario(),
            CustomerPaymentMethodId::new().as_base62()
        );
        let snapshot = initialize_payment_connector(&connector)
            .change_context(StoreError::PaymentProviderError)?
            .fetch_payment_method(
                &external_payment_method_id,
                &connection.external_customer_id,
            )
            .await
            .change_context(StoreError::PaymentProviderError)?;
        store
            .insert_payment_method_if_not_exist(CustomerPaymentMethodNew {
                id: CustomerPaymentMethodId::new(),
                tenant_id,
                customer_id: customer.id,
                connection_id: connection.id,
                external_payment_method_id,
                payment_method_type: snapshot.payment_method_type,
                account_number_hint: snapshot.account_number_hint,
                card_brand: snapshot.card_brand,
                card_last4: snapshot.card_last4,
                card_exp_month: snapshot.card_exp_month,
                card_exp_year: snapshot.card_exp_year,
                fingerprint: snapshot.fingerprint,
                saved_for_payment: true,
            })
            .await
    }
}
