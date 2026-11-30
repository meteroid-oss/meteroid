use super::model::RemoteRefundStatus;
use chrono::{DateTime, Utc};
use meteroid_domain::{DeclineKind, ObservedRefundStatus, PaymentMethodTypeEnum, ReversalKind};

/// Provider-agnostic webhook event the core reacts to. Adapters parse their
/// wire format and emit one of these (or `None` for ignored events).
#[derive(Debug, Clone)]
pub struct NormalizedWebhookEvent {
    pub provider_event_id: String,
    pub provider_event_type: String,
    pub occurred_at: DateTime<Utc>,
    pub kind: NormalizedEventKind,
    /// base62 `TenantId` from the event's `meteroid.tenant_id` metadata, when the
    /// provider echoes it. Lets the dispatcher drop an event delivered to the
    /// wrong tenant's endpoint (one provider account shared by two tenants).
    pub owner_tenant_id: Option<String>,
}

#[derive(Debug, Clone)]
pub enum NormalizedEventKind {
    // ── payment lifecycle ─────────────────────────────────────────────
    PaymentSucceeded(PaymentSucceededEvent),
    PaymentFailed(PaymentFailedEvent),
    PaymentPending(PaymentPendingEvent),
    PaymentRequiresAction(PaymentRequiresActionEvent),
    PaymentRefunded(PaymentRefundedEvent),
    /// A settled payment fully clawed back by the bank (GoCardless `charged_back`, a dispute, or
    /// `late_failure_settled`, a failed collection). Full-amount, no partial.
    PaymentReversed(PaymentReversedEvent),
    /// Inverse of [`Self::PaymentReversed`]: the bank cancelled the chargeback
    /// and returned the funds (GoCardless `chargeback_cancelled`). Full-amount.
    PaymentReinstated(PaymentReinstatedEvent),
    /// A provider-side refund observed via webhook that carries no amounts on
    /// the wire (GoCardless `refunds.*` events only link the refund id). The
    /// handler resolves the parent payment and its cumulative refunded total
    /// through the connector (`RefundOps::fetch_refund`).
    RefundObserved {
        external_refund_id: String,
    },
    /// A refund we issued changed state at the provider (Stripe `refund.updated` /
    /// `charge.refund.updated`). Settles or fails the REFUND row it names.
    RefundStatusChanged(RefundStatusChangedEvent),

    // ── mandate / payment-method lifecycle ────────────────────────────
    /// Stripe: `setup_intent.succeeded`. GoCardless: `mandates.active`.
    PaymentMethodAttached(PaymentMethodAttachedEvent),
    /// A hosted mandate-setup intent finished and must be finalized by fetching
    /// it from the provider (GoCardless `billing_requests.fulfilled`): the
    /// handler calls `complete_mandate_setup(provider_intent_id)` to recover the
    /// mandate + our metadata, attach the method, and charge any named invoice.
    /// `provider_intent_id` is the GoCardless Billing Request id.
    MandateSetupCompleted {
        provider_intent_id: String,
    },
    /// Provider auto-updated card details (network update / replacement).
    PaymentMethodUpdated(PaymentMethodUpdatedEvent),
    PaymentMethodDetached(PaymentMethodDetachedEvent),
    PaymentMethodExpiring(PaymentMethodExpiringEvent),

    // ── disputes / chargebacks ────────────────────────────────────────
    DisputeOpened(DisputeEvent),
    DisputeFundsWithdrawn(DisputeEvent),
    DisputeWon(DisputeEvent),
    DisputeLost(DisputeEvent),
    DisputeFundsReinstated(DisputeEvent),

    /// Recognized but not acted on; kept so we can log it for forensics.
    Acknowledged {
        reason: &'static str,
    },

    /// Notification without a payload (Mollie "payment `tr_…` changed"); expanded by
    /// [`super::connector::WebhookOps::resolve_resource_change`].
    ResourceChanged {
        resource_ref: String,
    },
}

/// Coarse kinds for configuring webhook subscriptions; the adapter maps each to
/// the concrete provider event names it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormalizedEventSubscription {
    Payments,
    Mandates,
    Refunds,
    Disputes,
}

// ── event payloads ────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct PaymentSucceededEvent {
    pub external_transaction_id: String,
    /// `None` when the provider's event carries no amount (GoCardless).
    pub received: Option<ReceivedAmount>,
    pub meteroid_transaction_id: Option<String>,
}

/// What the provider reports it captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivedAmount {
    pub amount_minor: i64,
    pub currency: String,
}

#[derive(Debug, Clone)]
pub struct PaymentFailedEvent {
    pub external_transaction_id: String,
    pub code: Option<String>,
    pub message: String,
    pub retryable: bool,
    pub decline_kind: DeclineKind,
    pub meteroid_transaction_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PaymentPendingEvent {
    pub external_transaction_id: String,
    pub meteroid_transaction_id: Option<String>,
    /// The customer may still have to act; false once the provider alone processes it.
    pub awaiting_customer: bool,
}

#[derive(Debug, Clone)]
pub struct PaymentRequiresActionEvent {
    pub external_transaction_id: String,
    pub action_url: Option<String>,
    pub client_secret: Option<String>,
    pub meteroid_transaction_id: Option<String>,
}

/// A voluntary refund observed at the provider. `amount_refunded_minor` is the parent payment's
/// CUMULATIVE refunded total (what providers report on the charge), not this refund's amount;
/// `refunds` lists the individual refunds the event carried, so the handler can match the ones
/// it already knows and only record the delta.
#[derive(Debug, Clone)]
pub struct PaymentRefundedEvent {
    pub external_transaction_id: String,
    pub external_refund_id: String,
    pub amount_refunded_minor: i64,
    pub currency: String,
    pub refunds: Vec<ObservedRefundOnWire>,
}

/// One refund as it appeared on the wire (Stripe `refunds.data[]`). `amount_minor` is `None`
/// for providers that only name the refund.
#[derive(Debug, Clone)]
pub struct ObservedRefundOnWire {
    pub external_refund_id: String,
    pub amount_minor: Option<i64>,
    pub status: ObservedRefundStatus,
}

#[derive(Debug, Clone)]
pub struct RefundStatusChangedEvent {
    pub external_refund_id: String,
    pub external_transaction_id: Option<String>,
    pub status: RemoteRefundStatus,
    pub amount_minor: Option<i64>,
}

/// A settled payment fully reversed by the bank. Full-amount by nature (GC
/// chargebacks/late failures reclaim the whole payment); no partial figure.
#[derive(Debug, Clone)]
pub struct PaymentReversedEvent {
    pub external_transaction_id: String,
    pub meteroid_transaction_id: Option<String>,
    pub reason: String,
    pub kind: ReversalKind,
    /// A claim by the payer (the invoice stays paid); otherwise a failed collection (it reopens).
    pub disputed: bool,
    /// The provider's own cause code behind `kind`, kept verbatim for support.
    pub cause: Option<String>,
}

/// Inverse of [`PaymentReversedEvent`]: the previously clawed-back funds were
/// handed back to the merchant. Full-amount by nature.
#[derive(Debug, Clone)]
pub struct PaymentReinstatedEvent {
    pub external_transaction_id: String,
    pub meteroid_transaction_id: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct PaymentMethodAttachedEvent {
    pub external_customer_id: String,
    pub external_payment_method_id: String,
    pub payment_method_type: PaymentMethodTypeEnum,
    pub meteroid_connection_id: Option<String>,
    pub meteroid_customer_id: Option<String>,
    /// `None` for a setup intent created before its purpose was recorded.
    pub purpose: Option<super::model::SetupPurpose>,
}

#[derive(Debug, Clone)]
pub struct PaymentMethodUpdatedEvent {
    pub external_payment_method_id: String,
    pub card_brand: Option<String>,
    pub card_last4: Option<String>,
    pub card_exp_month: Option<i32>,
    pub card_exp_year: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct PaymentMethodDetachedEvent {
    pub external_payment_method_id: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PaymentMethodExpiringEvent {
    pub external_payment_method_id: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct DisputeEvent {
    pub external_dispute_id: String,
    pub external_transaction_id: String,
    pub amount_minor: i64,
    pub currency: String,
    pub reason: Option<String>,
    /// Set when the provider's reason says the debit failed (a bank return reported as a
    /// dispute): the invoice reopens like a late failure, with this kind. `None`: a dispute.
    pub failure: Option<ReversalKind>,
}
