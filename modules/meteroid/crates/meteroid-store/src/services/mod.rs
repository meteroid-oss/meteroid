//! Large async fns here wrap their body in `Box::pin(async move { .. }).await`. A caller then
//! embeds a pointer instead of the whole state machine, and its debug-build poll frame stops
//! carrying one stack slot per awaited future; the lifecycle chain otherwise nears 2MB in tests.
use crate::Store;
use crate::services::clients::usage::UsageClient;
use chrono::NaiveDateTime;
use common_domain::ids::{CouponId, CustomerId, InvoiceId, SubscriptionId, TenantId};
use meteroid_domain::StoreResult;
use meteroid_domain::entitlements::EffectiveEntitlement;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::errors::OfferRefusal;
use meteroid_domain::{CheckoutSession, Coupon};
use rust_decimal::Decimal;
use std::sync::Arc;

pub mod payment_reminders;
pub mod utils;

mod annexes;
mod checkout_completion;
pub use checkout_completion::{MAX_DECLINED_CHECKOUT_ATTEMPTS, is_payment_method_unusable};
mod checkout_preview;
pub mod clients;
pub mod contract_milestones;
pub(crate) mod credit;
mod credit_paid_features;
pub mod customer_emails;
pub mod customer_locale;
mod customer_summary;
mod edge;
pub mod entitlements;
pub mod evaluate;
pub mod facts;
pub mod fx;
pub mod grant_notices;
pub mod home_outlook;
pub(crate) mod intelligence_support;
pub mod invoice_lines;
pub(crate) mod invoices;
mod lifecycle;
pub mod minimum_progress;
pub(crate) mod offers;
pub(crate) mod orchestration;
pub mod override_notices;
mod payment;
mod test_gateway_checkout;
pub use payment::reconcile::SettlementFee;
pub(crate) mod phase_offers;
pub mod plan_change_settings;
pub(crate) mod plan_phases;
pub(crate) mod portal_credit;
mod prices;
pub mod promo_code_attempts;
pub mod quote_lines;
pub mod quote_totals;
pub mod quote_value;
pub(crate) mod quote_volume_agreements;
pub(crate) mod quotes;
pub mod renewals;
pub mod rollouts;
pub mod sandbox_replay;
pub(crate) mod schedule_support;
pub(crate) mod served_usage;
pub mod signup;
pub mod signup_backfill;
mod signup_return;
#[cfg(all(feature = "test-faults", debug_assertions))]
pub mod step_faults;
pub mod subscription_receivables;
pub(crate) mod subscriptions;
pub mod timeline;
pub(crate) mod timezone_change;
mod timezone_recompute;
pub mod trial_notices;
pub(crate) mod trials;
pub(crate) use subscriptions::effective_plan::effective_plan_versions;
mod unattributed_usage;
mod usage_attribution;
pub(crate) mod usage_controls_support;
pub(crate) mod usage_grouping;
pub mod volume_agreements;
pub mod wallet_daily_usage;
pub mod webhooks;

use crate::store::PgConn;
pub use credit::coupon_grant::{
    CODE_ALREADY_REDEEMED, CODE_NOT_REDEEMABLE, NO_ACTIVE_SUBSCRIPTION, SUBSCRIPTION_REQUIRED,
};
pub use credit::purchase::{SellCustomerCredit, SoldCustomerCredit};
pub use credit::top_up_support::customer_safe_decline_reason;
pub use credit::unit_wallets::{CreditSaleQuote, UnitPriceSource, UnitSale};
pub use credit::wallet_purchase::{ReplayedTopUp, TopUpWalletReceipt};
pub use credit_paid_features::{CreditPaidFeature, CreditPayer};
pub use customer_emails::PaymentMethodRequest;
pub use edge::{CheckoutPaymentOutcome, PlanChangeCheckoutQuote};
pub use invoices::{
    InvoiceBillingMode, InvoiceDelivery, IssueAt, ManualInvoice, ManualInvoiceCustomer,
    ManualInvoiceLine,
};
use meteroid_domain::{PaymentTransaction, Subscription};
pub use meteroid_domain::{SlotUpgradeBillingMode, UpdateSlotsResult};
pub use offers::codes::{CheckedCode, CodeAsk, CodeContext, CodeRefusal, CodeUse, Redeemed};
pub use payment::hosted_payment_sweep::{HostedPaymentSweepOutcome, PendingHostedPaymentRef};
pub use payment::hosted_return::HostedReturnOutcome;
pub use payment::hosted_setup::DefaultMethodAdoption;
pub use payment::hosted_setup::HostedSetupOutcome;
pub use payment::manual::{ManualInvoicePayment, ManualInvoicePaymentKind};
pub use payment::refund::{OfflineRefundCommand, RefundCommand, ReverseManualPaymentCommand};
pub use payment::webhook_backed_setup::WebhookBackedSetupOutcome;
pub use quotes::{QuoteConversion, QuoteConversionResult};
pub use subscriptions::payment_resolution;
pub use subscriptions::proration;
pub use subscriptions::utils::PendingMaterialization;
pub use subscriptions::utils::validate_charge_automatically_with_provider_ids;
pub use test_gateway_checkout::TestCard;

// INTERNAL. Share connections
#[derive(Clone)]
struct Services {
    store: Arc<Store>,
    usage_client: Arc<dyn UsageClient>,
    /// Set while work runs on metering read before its row locks (`served_usage`).
    served: Option<Arc<served_usage::ServedUsage>>,
    /// Per-entity keyset where the last reminder enrolment scan hit its cap (sweep.rs).
    reminder_scan_resume: Arc<
        std::sync::Mutex<
            std::collections::HashMap<
                common_domain::ids::InvoicingEntityId,
                diesel_models::query::payment_reminders::ScanCursor,
            >,
        >,
    >,
}

// EXTERNAL. Flat api, to be used in apis and workers.
#[derive(Clone)]
pub struct ServicesEdge {
    store: Arc<Store>,
    services: Services,
}

impl ServicesEdge {
    pub fn new(store: Arc<Store>, usage_client: Arc<dyn UsageClient>) -> Self {
        Self {
            services: Services {
                store: store.clone(),
                usage_client,
                served: None,
                reminder_scan_resume: Arc::default(),
            },
            store,
        }
    }

    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    pub fn usage_clients(&self) -> Arc<dyn UsageClient> {
        self.services.usage_client.clone()
    }

    pub async fn get_effective_entitlements(
        &self,
        customer_id: CustomerId,
        tenant_id: TenantId,
    ) -> StoreResult<Vec<EffectiveEntitlement>> {
        self.services
            .get_effective_entitlements(customer_id, tenant_id)
            .await
    }

    pub async fn get_effective_entitlement_for_feature(
        &self,
        customer_id: CustomerId,
        tenant_id: TenantId,
        feature_id: common_domain::ids::FeatureId,
    ) -> StoreResult<Option<EffectiveEntitlement>> {
        self.services
            .get_effective_entitlement_for_feature(customer_id, tenant_id, feature_id)
            .await
    }

    pub async fn get_effective_entitlements_for_subscription(
        &self,
        subscription_id: SubscriptionId,
        tenant_id: TenantId,
    ) -> StoreResult<Vec<EffectiveEntitlement>> {
        self.services
            .get_effective_entitlements_for_subscription(subscription_id, tenant_id)
            .await
    }

    pub async fn list_credit_paid_features(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<Vec<CreditPaidFeature>> {
        self.services
            .list_credit_paid_features(tenant_id, customer_id)
            .await
    }

    pub async fn update_subscription_slots(
        &self,
        tenant_id: common_domain::ids::TenantId,
        subscription_id: common_domain::ids::SubscriptionId,
        charge: impl Into<meteroid_domain::slot_transactions::SeatCharge>,
        change: impl Into<meteroid_domain::managed_quantities::SeatChange>,
        billing_mode: SlotUpgradeBillingMode,
        actor: Actor,
    ) -> StoreResult<UpdateSlotsResult> {
        self.services
            .update_subscription_slots(
                tenant_id,
                subscription_id,
                charge.into(),
                change.into(),
                billing_mode,
                actor,
                None,
            )
            .await
    }

    pub async fn activate_pending_slot_transactions(
        &self,
        tenant_id: common_domain::ids::TenantId,
        invoice_id: common_domain::ids::InvoiceId,
        effective_at: Option<NaiveDateTime>,
    ) -> StoreResult<Vec<(common_domain::ids::SubscriptionId, i32)>> {
        self.services
            .activate_pending_slot_transactions(tenant_id, invoice_id, effective_at)
            .await
    }

    /// What a seat change would bill, nothing written: by a number of seats (an `i32`) or to a
    /// count, counted from the seats held as `update_subscription_slots` counts them.
    pub async fn preview_slot_update(
        &self,
        tenant_id: common_domain::ids::TenantId,
        subscription_id: common_domain::ids::SubscriptionId,
        charge: impl Into<meteroid_domain::slot_transactions::SeatCharge>,
        change: impl Into<meteroid_domain::managed_quantities::SeatChange>,
    ) -> StoreResult<meteroid_domain::slot_transactions::SlotUpdatePreview> {
        self.services
            .preview_seat_change(tenant_id, subscription_id, charge.into(), change.into())
            .await
    }

    pub async fn complete_slot_upgrade_checkout(
        &self,
        tenant_id: common_domain::ids::TenantId,
        subscription_id: common_domain::ids::SubscriptionId,
        charge: impl Into<meteroid_domain::slot_transactions::SeatCharge>,
        delta: i32,
        payment_method_id: common_domain::ids::CustomerPaymentMethodId,
        at_ts: Option<chrono::NaiveDateTime>,
    ) -> StoreResult<(
        meteroid_domain::PaymentTransaction,
        i32,
        Option<meteroid_domain::payment_transactions::PaymentNextAction>,
    )> {
        self.services
            .complete_slot_upgrade_checkout(
                tenant_id,
                subscription_id,
                charge.into(),
                delta,
                payment_method_id,
                at_ts,
            )
            .await
    }

    pub async fn mark_invoice_as_paid(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
        total_amount: Decimal,
        payment_date: chrono::DateTime<chrono::FixedOffset>,
        reference: Option<String>,
    ) -> StoreResult<meteroid_domain::DetailedInvoice> {
        self.services
            .mark_invoice_as_paid(
                actor,
                tenant_id,
                invoice_id,
                total_amount,
                payment_date,
                reference,
            )
            .await
    }

    pub async fn add_manual_payment_transaction(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
        amount: Decimal,
        payment_date: chrono::DateTime<chrono::FixedOffset>,
        reference: Option<String>,
    ) -> StoreResult<PaymentTransaction> {
        self.services
            .add_manual_payment_transaction(
                actor,
                tenant_id,
                invoice_id,
                amount,
                payment_date,
                reference,
            )
            .await
    }

    /// Refund a settled online payment through its provider. The invoice keeps its balance;
    /// the linked Refund credit note is what reduces it.
    pub async fn refund_transaction(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        command: RefundCommand,
    ) -> StoreResult<PaymentTransaction> {
        self.services
            .refund_transaction(actor, tenant_id, command)
            .await
    }

    /// Record a refund that moved outside Meteroid (wire, cheque, cash).
    pub async fn record_offline_refund(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        command: OfflineRefundCommand,
    ) -> StoreResult<PaymentTransaction> {
        self.services
            .record_offline_refund(actor, tenant_id, command)
            .await
    }

    /// Claw back a manually recorded payment in full; the invoice reopens.
    pub async fn reverse_manual_payment(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        command: ReverseManualPaymentCommand,
    ) -> StoreResult<PaymentTransaction> {
        self.services
            .reverse_manual_payment(actor, tenant_id, command)
            .await
    }

    pub async fn reverse_invoice_payment(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
        command: ReverseManualPaymentCommand,
        identity: &meteroid_domain::credit::ApiIdempotency,
    ) -> StoreResult<PaymentTransaction> {
        self.services
            .reverse_invoice_payment(actor, tenant_id, invoice_id, command, identity)
            .await
    }

    pub async fn activate_subscription_manual(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Subscription> {
        self.services
            .activate_subscription_manual(tenant_id, subscription_id)
            .await
    }

    /// The subscription activated, with the invoice its first period issued.
    pub async fn activate_subscription_manual_billed(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<(Subscription, Option<common_domain::ids::InvoiceId>)> {
        self.services
            .activate_subscription_manual_billed(tenant_id, subscription_id)
            .await
    }

    /// Set or replace a subscription-level minimum commitment as an operator override
    /// (`is_override = true`, kept across plan changes), restating the MRR it floors.
    pub async fn set_subscription_minimum(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        amount_subunit: i64,
        scope: meteroid_domain::plan_minimums::MinimumScope,
    ) -> StoreResult<meteroid_domain::SubscriptionMinimum> {
        self.services
            .set_subscription_minimum(tenant_id, subscription_id, amount_subunit, scope)
            .await
    }

    /// Remove the subscription-level minimum (no floor until the next plan change re-snapshots
    /// the plan's), restating the MRR.
    pub async fn clear_subscription_minimum(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<()> {
        self.services
            .clear_subscription_minimum(tenant_id, subscription_id)
            .await
    }

    /// Resolves the effective plan for a subscription based on its trial status.
    ///
    /// During an active trial giving another plan, that plan's active version; else its own.
    pub async fn get_subscription_effective_plan(
        &self,
        conn: &mut crate::store::PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<meteroid_domain::EffectivePlanInfo> {
        self.services
            .get_subscription_effective_plan(conn, tenant_id, subscription_id)
            .await
    }

    /// Builds a virtual SubscriptionDetails from a checkout session for invoice preview.
    ///
    /// This is used in the self-serve checkout flow where there's no subscription yet.
    /// The returned SubscriptionDetails can be used with compute_new_subscription_invoice() to
    /// preview the invoice that would be generated when the checkout is completed.
    pub async fn build_preview_subscription_details(
        &self,
        session: &meteroid_domain::CheckoutSession,
        tenant_id: TenantId,
        coupon_code: Option<&str>,
    ) -> StoreResult<meteroid_domain::SubscriptionDetails> {
        let mut conn = self.store.get_conn().await?;
        self.services
            .build_preview_subscription_details(&mut conn, session, tenant_id, coupon_code)
            .await
    }
}

impl ServicesEdge {
    #[doc(hidden)]
    pub async fn update_subscription_slots_for_test(
        &self,
        tenant_id: common_domain::ids::TenantId,
        subscription_id: common_domain::ids::SubscriptionId,
        charge: impl Into<meteroid_domain::slot_transactions::SeatCharge>,
        change: impl Into<meteroid_domain::managed_quantities::SeatChange>,
        billing_mode: SlotUpgradeBillingMode,
        at_ts: Option<chrono::NaiveDateTime>,
    ) -> StoreResult<UpdateSlotsResult> {
        self.services
            .update_subscription_slots(
                tenant_id,
                subscription_id,
                charge.into(),
                change.into(),
                billing_mode,
                Actor::System,
                at_ts,
            )
            .await
    }
}

impl Services {
    /// The coupons a checkout is about to charge with: the session's `coupon_ids`, else the coupon
    /// its code names (`coupon_code_override`, else the session's), resolved as `CodeMatch` does.
    /// A code naming no live coupon, or several, is refused before any charge.
    pub(crate) async fn resolve_coupon_ids_for_checkout_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        session: &CheckoutSession,
        coupon_code_override: Option<String>,
    ) -> StoreResult<Vec<CouponId>> {
        if !session.coupon_ids.is_empty() {
            return Ok(session.coupon_ids.clone());
        }
        match checkout_coupon_code(session, coupon_code_override) {
            Some(code) => Ok(vec![
                self.checkout_coupon_by_code_tx(conn, tenant_id, &code)
                    .await?
                    .id,
            ]),
            None => Ok(vec![]),
        }
    }

    /// The live coupon a code typed or set on a checkout names (`codes::resolve_tx`); refused in
    /// the checkout's words when it names none or several.
    pub(crate) async fn checkout_coupon_by_code_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        code: &str,
    ) -> StoreResult<Coupon> {
        let ask = offers::codes::CodeAsk::Code(code);
        match offers::codes::resolve_tx(conn, tenant_id, &[ask]).await?.pop() {
            Some(Ok(coupon)) => Ok(coupon),
            Some(Err(OfferRefusal::CodeAmbiguous)) => Err(OfferRefusal::CodeAmbiguous.report(
                format!(
                    "Coupon code '{}' matches several coupons, enter it exactly as you were given it",
                    code.trim()
                ),
            )),
            _ => Err(OfferRefusal::CodeUnknown
                .report(format!("Coupon code '{}' is not valid", code.trim()))),
        }
    }

    /// The coupons of a checkout whose payment already moved: those persisted on the session
    /// when it was charged. A session charged by an older version keeps only its code: the coupon
    /// it names now, else none (the payment stands), logged.
    pub(crate) async fn paid_checkout_coupon_ids_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        session: &CheckoutSession,
    ) -> StoreResult<Vec<CouponId>> {
        if !session.coupon_ids.is_empty() {
            return Ok(session.coupon_ids.clone());
        }
        let Some(code) = checkout_coupon_code(session, None) else {
            return Ok(vec![]);
        };
        let ask = offers::codes::CodeAsk::Code(&code);
        match offers::codes::resolve_tx(conn, tenant_id, &[ask])
            .await?
            .pop()
        {
            Some(Ok(coupon)) => Ok(vec![coupon.id]),
            refused => {
                log::warn!(
                    "checkout session {} was paid with the code '{code}', which names no live coupon now ({:?}): settled without it",
                    session.id,
                    refused.and_then(Result::err)
                );
                Ok(vec![])
            }
        }
    }

    /// The coupons a checkout charges with, checked (R-181, `CodeUse::Checkout`) under their
    /// lock, in id order, until the transaction ends: a checkout awaiting payment holds them
    /// from then (`set_payment_coupons`), the asking one aside. Nothing is redeemed here.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn lock_and_validate_coupons_for_checkout(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        coupon_ids: &[CouponId],
        subscription_currency: &str,
        plan_version_id: Option<common_domain::ids::PlanVersionId>,
        subscription_id: Option<SubscriptionId>,
        checkout_session_id: Option<common_domain::ids::CheckoutSessionId>,
    ) -> StoreResult<Vec<Coupon>> {
        if coupon_ids.is_empty() {
            return Ok(vec![]);
        }
        let plan_id = match plan_version_id {
            Some(version_id) => {
                diesel_models::plan_versions::PlanVersionRow::get_plan_ids_by_version_ids(
                    conn,
                    &[version_id],
                )
                .await?
                .remove(&version_id)
            }
            None => None,
        };
        let add_on_ids =
            checkout_add_on_ids(conn, tenant_id, subscription_id, checkout_session_id).await?;
        let asks: Vec<offers::codes::CodeAsk<'_>> = coupon_ids
            .iter()
            .map(|id| offers::codes::CodeAsk::Id(*id))
            .collect();
        let ctx = offers::codes::CodeContext {
            tenant_id,
            customer: Some(customer_id),
            plan: plan_id.zip(plan_version_id),
            add_on_ids: &add_on_ids,
            currency: Some(subscription_currency),
            at: common_clock::now(),
            use_: offers::codes::CodeUse::Checkout {
                session: checkout_session_id,
                subscription: subscription_id,
            },
        };
        Ok(offers::codes::check_or_refuse_tx(conn, &ctx, &asks, true)
            .await?
            .into_iter()
            .map(|checked| checked.coupon)
            .collect())
    }
}

pub(crate) fn checkout_coupon_code(
    session: &CheckoutSession,
    coupon_code_override: Option<String>,
) -> Option<String> {
    coupon_code_override
        .or_else(|| session.coupon_code.clone())
        .filter(|code| !code.trim().is_empty())
}

/// The add-ons a checkout subscribes to: the subscription's when it exists, else the session's.
async fn checkout_add_on_ids(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: Option<SubscriptionId>,
    checkout_session_id: Option<common_domain::ids::CheckoutSessionId>,
) -> StoreResult<Vec<common_domain::ids::AddOnId>> {
    use diesel_models::checkout_sessions::CheckoutSessionRow;
    use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
    if let Some(subscription_id) = subscription_id {
        let rows =
            SubscriptionAddOnRow::list_all_by_subscriptions(conn, tenant_id, &[subscription_id])
                .await?;
        return Ok(rows.into_iter().map(|row| row.add_on_id).collect());
    }
    let Some(session_id) = checkout_session_id else {
        return Ok(vec![]);
    };
    let add_ons = CheckoutSessionRow::find_by_id(conn, tenant_id, session_id)
        .await?
        .and_then(|session| session.add_ons)
        .and_then(|value| {
            serde_json::from_value::<meteroid_domain::CreateSubscriptionAddOns>(value).ok()
        });
    Ok(add_ons
        .map(|add_ons| add_ons.add_ons.into_iter().map(|a| a.add_on_id).collect())
        .unwrap_or_default())
}
