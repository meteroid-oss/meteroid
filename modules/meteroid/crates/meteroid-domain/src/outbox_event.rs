pub use crate::activation_events::{
    CustomerActivatedEvent, CustomerActivationStalledEvent, CustomerMilestoneReachedEvent,
};
pub use crate::alert_events::AlertTriggeredEvent;
use crate::connectors::ConnectionMeta;
use crate::coupons::CouponDiscount;
pub use crate::customer_signal_events::CustomerSignalEvent;
use crate::einvoicing::{EInvoicingReport, EInvoicingStatus};
use crate::enums::FeeTypeEnum;
use crate::enums::{BillingPeriodEnum, InvoiceStatusEnum, PlanStatusEnum, PlanTypeEnum};
use crate::enums::{CreditNoteStatus, DeclineKind};
use crate::errors::{StoreError, StoreErrorReport};
pub use crate::feature_requests::FeatureRequestEvent;
pub use crate::invoice_finalize_failures::InvoiceFinalizeFailedEvent;
use crate::invoice_lines::LineItem;
use crate::invoices::TaxBreakdownItem;
use crate::pgmq::{PgmqMessage, PgmqMessageNew};
pub use crate::price_change_events::PriceChangeEvent;
pub use crate::renewals::RenewalUpcomingEvent;
pub use crate::retention_events::{RetentionContactRequestedEvent, RetentionSessionEvent};
pub use crate::sql_query_events::SqlScheduledRunEvent;
use crate::usage_alert_events::is_limit_pct;
pub use crate::usage_alert_events::{
    EntitlementAlertEvent, OfferAppliedEvent, OfferGrantEndedEvent, OverrideEndingEvent,
    SpendLimitAlertEvent, TooManyGroupsEvent, TrialEndedEvent, TrialEndingEvent,
};
pub use crate::wallet_events::{
    CreditGrantExpiredEvent, CreditGrantUpdatedEvent, TopUpCapPeriod,
    WalletAutoTopUpCapReachedEvent, WalletAutoTopUpConsentChangedEvent, WalletAutoTopUpEvent,
    WalletAutoTopUpEventMeta, WalletBalanceLowEvent, WalletCreditRecoveredEvent,
    WalletCreditUnrecoveredEvent, WalletDebitedEvent, WalletDepletedEvent, WalletFundedEvent,
    WalletRecoveredEvent,
};
pub use crate::workflow_events::WorkflowRunEvent;
use crate::{
    Address, BillableMetric, BillingMetricAggregateEnum, CreditNote, Customer, Invoice,
    PaymentStatusEnum, PaymentTransaction, PaymentTypeEnum, Quote, RefundMode, ReversalKind,
    SegmentationMatrix, ShippingAddress, Subscription, SubscriptionStatusEnum,
    UnitConversionRoundingEnum,
};
use crate::{StoreResult, json_value_serde};
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{
    AddOnId, BaseId, BillableMetricId, CheckoutSessionId, ConnectorId, CouponId, CreditNoteId,
    CustomerId, CustomerPaymentMethodId, EventId, InvoiceId, PaymentTransactionId, PlanId,
    PlanVersionId, PriceId, ProductFamilyId, ProductId, QuoteId, ResourceId, StoredDocumentId,
    SubscriptionId, TenantId,
};
use diesel_models::outbox_event::OutboxEventRowNew;
use diesel_models::pgmq::PgmqMessageRowNew;
use error_stack::Report;
use o2o::o2o;
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use strum::Display;
use uuid::Uuid;

#[derive(Display, Debug, Clone, Serialize, Deserialize)]
pub enum OutboxEvent {
    CustomerCreated(Box<CustomerEvent>),
    CustomerUpdated(Box<CustomerEvent>),
    BillableMetricCreated(Box<BillableMetricEvent>),
    InvoiceCreated(Box<InvoiceEvent>),
    InvoiceFinalized(Box<InvoiceEvent>),
    InvoicePaid(Box<InvoiceEvent>),
    InvoiceVoided(Box<InvoiceEvent>),
    /// A recurring usage-only period settled with nothing to bill (total 0, no number):
    /// terminal, non-revenue counterpart to `invoice.created` for the closed draft.
    InvoiceClosed(Box<InvoiceEvent>),
    /// An issued invoice written off: nothing more is collected on it.
    InvoiceMarkedUncollectible(Box<InvoiceEvent>),
    /// A per-subscription draft was merged into a consolidated invoice (the child's
    /// standalone lifecycle ends here; the parent is finalized/charged/paid).
    InvoiceConsolidated(Box<InvoiceEvent>),
    /// A draft was deleted. The payload is the last snapshot of the row — the invoice
    /// no longer exists by the time consumers see this.
    InvoiceDeleted(Box<InvoiceEvent>),
    // only triggered at finalization. Other pdfs (other lang etc) do not trigger this.
    InvoiceAccountingPdfGenerated(Box<InvoicePdfGeneratedEvent>),
    CreditNoteCreated(Box<CreditNoteEvent>),
    CreditNoteFinalized(Box<CreditNoteEvent>),
    CreditNoteVoided(Box<CreditNoteEvent>),
    SubscriptionCreated(Box<SubscriptionEvent>),
    SubscriptionUpdated(Box<SubscriptionEvent>),
    SubscriptionCancelled(Box<SubscriptionEvent>),
    SubscriptionEnded(Box<SubscriptionEvent>),
    PaymentTransactionSaved(Box<PaymentTransactionEvent>),
    /// A refund row was created and is on its way to the provider.
    RefundIssued(Box<PaymentTransactionEvent>),
    RefundSettled(Box<PaymentTransactionEvent>),
    RefundFailed(Box<PaymentTransactionEvent>),
    /// A settled payment was involuntarily clawed back; carries the parent Payment row.
    PaymentReversed(Box<PaymentTransactionEvent>),
    /// Clawed-back money came back (dispute won, chargeback cancelled); carries the Payment row.
    PaymentReinstated(Box<PaymentTransactionEvent>),
    QuoteAccepted(Box<QuoteAcceptedEvent>),
    QuoteConverted(Box<QuoteConvertedEvent>),
    QuoteSent(Box<QuoteStatusEvent>),
    QuoteDeclined(Box<QuoteStatusEvent>),
    QuoteCancelled(Box<QuoteStatusEvent>),
    QuoteExpired(Box<QuoteStatusEvent>),
    QuoteConversionFailed(Box<QuoteStatusEvent>),
    PlanCreated(Box<PlanEvent>),
    PlanPublished(Box<PlanEvent>),
    PlanArchived(Box<PlanEvent>),
    ProductCreated(Box<ProductEvent>),
    ProductUpdated(Box<ProductEvent>),
    ProductArchived(Box<ProductEvent>),
    BillableMetricUpdated(Box<BillableMetricEvent>),
    BillableMetricArchived(Box<BillableMetricEvent>),
    CouponCreated(Box<CouponEvent>),
    CouponUpdated(Box<CouponEvent>),
    CouponArchived(Box<CouponEvent>),
    AddOnCreated(Box<AddOnEvent>),
    AddOnUpdated(Box<AddOnEvent>),
    AddOnArchived(Box<AddOnEvent>),
    WalletFunded(Box<WalletFundedEvent>),
    WalletDebited(Box<WalletDebitedEvent>),
    CreditGrantExpired(Box<CreditGrantExpiredEvent>),
    CreditGrantUpdated(Box<CreditGrantUpdatedEvent>),
    WalletBalanceLow(Box<WalletBalanceLowEvent>),
    WalletCreditUnrecovered(Box<WalletCreditUnrecoveredEvent>),
    WalletCreditRecovered(Box<WalletCreditRecoveredEvent>),
    WalletAutoTopUpFailed(Box<WalletAutoTopUpEvent>),
    WalletAutoTopUpSuspended(Box<WalletAutoTopUpEvent>),
    WalletAutoTopUpConsentChanged(Box<WalletAutoTopUpConsentChangedEvent>),
    WalletDepleted(Box<WalletDepletedEvent>),
    WalletRecovered(Box<WalletRecoveredEvent>),
    WalletAutoTopUpCapReached(Box<WalletAutoTopUpCapReachedEvent>),
    EntitlementUsageThresholdReached(Box<EntitlementAlertEvent>),
    EntitlementLimitReached(Box<EntitlementAlertEvent>),
    SpendLimitThresholdReached(Box<SpendLimitAlertEvent>),
    SpendLimitReached(Box<SpendLimitAlertEvent>),
    SpendLimitCleared(Box<SpendLimitAlertEvent>),
    EntitlementTooManyGroups(Box<TooManyGroupsEvent>),
    RetentionSessionCompleted(Box<RetentionSessionEvent>),
    RetentionContactRequested(Box<RetentionContactRequestedEvent>),
    FeatureRequestCreated(Box<FeatureRequestEvent>),
    FeatureRequestResolved(Box<FeatureRequestEvent>),
    SqlScheduledRunCompleted(Box<SqlScheduledRunEvent>),
    AlertTriggered(Box<AlertTriggeredEvent>),
    CustomerMilestoneReached(Box<CustomerMilestoneReachedEvent>),
    CustomerActivated(Box<CustomerActivatedEvent>),
    CustomerActivationStalled(Box<CustomerActivationStalledEvent>),
    WorkflowRunStarted(Box<WorkflowRunEvent>),
    WorkflowRunSucceeded(Box<WorkflowRunEvent>),
    WorkflowRunFailed(Box<WorkflowRunEvent>),
    CustomerSignalRaised(Box<CustomerSignalEvent>),
    CustomerSignalEscalated(Box<CustomerSignalEvent>),
    CustomerSignalResolved(Box<CustomerSignalEvent>),
    /// A paid checkout whose subscription or plan change did not go through: the payment was kept
    /// as customer credit.
    CheckoutPaymentKeptAsCredit(Box<CheckoutPaymentKeptAsCreditEvent>),
    /// Queued as `RetentionRenewalUpcoming` before renewals merged into one event.
    #[serde(alias = "RetentionRenewalUpcoming")]
    SubscriptionRenewalUpcoming(Box<RenewalUpcomingEvent>),
    /// A draft that could not be issued, as it starts failing.
    InvoiceFinalizeFailed(Box<InvoiceFinalizeFailedEvent>),
    EntitlementOverrideEndingSoon(Box<OverrideEndingEvent>),
    EntitlementOverrideEnded(Box<OverrideEndingEvent>),
    SubscriptionTrialEndingSoon(Box<TrialEndingEvent>),
    SubscriptionTrialEnded(Box<TrialEndedEvent>),
    OfferApplied(Box<OfferAppliedEvent>),
    /// Queued as `GrantEnded` by release 1 (`grant.ended`).
    #[serde(alias = "GrantEnded")]
    OfferGrantEnded(Box<OfferGrantEndedEvent>),
    SubscriptionPriceChangeScheduled(Box<PriceChangeEvent>),
    SubscriptionPriceChangeApplied(Box<PriceChangeEvent>),
    SubscriptionPriceChangeWithdrawn(Box<PriceChangeEvent>),
}

#[derive(Display, Debug, Serialize, Deserialize, PartialEq, Clone, Copy, strum::EnumIter)]
pub enum EventType {
    CustomerCreated,
    CustomerUpdated,
    BillableMetricCreated,
    InvoiceCreated,
    InvoiceFinalized,
    InvoicePaid,
    InvoiceVoided,
    InvoiceClosed,
    InvoiceMarkedUncollectible,
    InvoiceConsolidated,
    InvoiceDeleted,
    InvoiceAccountingPdfGenerated,
    CreditNoteCreated,
    CreditNoteFinalized,
    CreditNoteVoided,
    SubscriptionCreated,
    SubscriptionUpdated,
    SubscriptionCancelled,
    SubscriptionEnded,
    PaymentTransactionReceived,
    RefundIssued,
    RefundSettled,
    RefundFailed,
    PaymentReversed,
    PaymentReinstated,
    QuoteAccepted,
    QuoteConverted,
    QuoteSent,
    QuoteDeclined,
    QuoteCancelled,
    QuoteExpired,
    QuoteConversionFailed,
    PlanCreated,
    PlanPublished,
    PlanArchived,
    ProductCreated,
    ProductUpdated,
    ProductArchived,
    BillableMetricUpdated,
    BillableMetricArchived,
    CouponCreated,
    CouponUpdated,
    CouponArchived,
    AddOnCreated,
    AddOnUpdated,
    AddOnArchived,
    WalletFunded,
    WalletDebited,
    CreditGrantExpired,
    CreditGrantUpdated,
    WalletBalanceLow,
    WalletCreditUnrecovered,
    WalletCreditRecovered,
    WalletAutoTopUpFailed,
    WalletAutoTopUpSuspended,
    WalletAutoTopUpConsentChanged,
    WalletDepleted,
    WalletRecovered,
    WalletAutoTopUpCapReached,
    EntitlementUsageThresholdReached,
    EntitlementLimitReached,
    SpendLimitThresholdReached,
    SpendLimitReached,
    SpendLimitCleared,
    EntitlementTooManyGroups,
    RetentionSessionCompleted,
    RetentionContactRequested,
    FeatureRequestCreated,
    FeatureRequestResolved,
    SqlScheduledRunCompleted,
    AlertTriggered,
    CustomerMilestoneReached,
    CustomerActivated,
    CustomerActivationStalled,
    CheckoutPaymentKeptAsCredit,
    #[serde(alias = "RetentionRenewalUpcoming")]
    SubscriptionRenewalUpcoming,
    InvoiceFinalizeFailed,
    EntitlementOverrideEndingSoon,
    EntitlementOverrideEnded,
    SubscriptionTrialEndingSoon,
    WorkflowRunStarted,
    WorkflowRunSucceeded,
    WorkflowRunFailed,
    CustomerSignalRaised,
    CustomerSignalEscalated,
    CustomerSignalResolved,
    SubscriptionTrialEnded,
    OfferApplied,
    #[serde(alias = "GrantEnded")]
    OfferGrantEnded,
    SubscriptionPriceChangeScheduled,
    SubscriptionPriceChangeApplied,
    SubscriptionPriceChangeWithdrawn,
}

json_value_serde!(OutboxEvent);

impl OutboxEvent {
    pub fn event_id(&self) -> EventId {
        match self {
            OutboxEvent::CustomerCreated(event) => event.id,
            OutboxEvent::CustomerUpdated(event) => event.id,
            OutboxEvent::BillableMetricCreated(event) => event.id,
            OutboxEvent::InvoiceCreated(event) => event.id,
            OutboxEvent::InvoiceFinalized(event) => event.id,
            OutboxEvent::InvoicePaid(event) => event.id,
            OutboxEvent::InvoiceVoided(event) => event.id,
            OutboxEvent::InvoiceClosed(event) => event.id,
            OutboxEvent::InvoiceMarkedUncollectible(event) => event.id,
            OutboxEvent::InvoiceConsolidated(event) => event.id,
            OutboxEvent::InvoiceDeleted(event) => event.id,
            OutboxEvent::InvoiceAccountingPdfGenerated(event) => event.id,
            OutboxEvent::CreditNoteCreated(event) => event.id,
            OutboxEvent::CreditNoteFinalized(event) => event.id,
            OutboxEvent::CreditNoteVoided(event) => event.id,
            OutboxEvent::SubscriptionCreated(event) => event.id,
            OutboxEvent::SubscriptionUpdated(event) => event.id,
            OutboxEvent::SubscriptionCancelled(event) => event.id,
            OutboxEvent::SubscriptionEnded(event) => event.id,
            OutboxEvent::PaymentTransactionSaved(event) => event.id,
            OutboxEvent::RefundIssued(event) => event.id,
            OutboxEvent::RefundSettled(event) => event.id,
            OutboxEvent::RefundFailed(event) => event.id,
            OutboxEvent::PaymentReversed(event) => event.id,
            OutboxEvent::PaymentReinstated(event) => event.id,
            OutboxEvent::QuoteAccepted(event) => event.id,
            OutboxEvent::QuoteConverted(event) => event.id,
            OutboxEvent::QuoteSent(event) => event.id,
            OutboxEvent::QuoteDeclined(event) => event.id,
            OutboxEvent::QuoteCancelled(event) => event.id,
            OutboxEvent::QuoteExpired(event) => event.id,
            OutboxEvent::QuoteConversionFailed(event) => event.id,
            OutboxEvent::PlanCreated(event) => event.id,
            OutboxEvent::PlanPublished(event) => event.id,
            OutboxEvent::PlanArchived(event) => event.id,
            OutboxEvent::ProductCreated(event) => event.id,
            OutboxEvent::ProductUpdated(event) => event.id,
            OutboxEvent::ProductArchived(event) => event.id,
            OutboxEvent::BillableMetricUpdated(event) => event.id,
            OutboxEvent::BillableMetricArchived(event) => event.id,
            OutboxEvent::CouponCreated(event) => event.id,
            OutboxEvent::CouponUpdated(event) => event.id,
            OutboxEvent::CouponArchived(event) => event.id,
            OutboxEvent::AddOnCreated(event) => event.id,
            OutboxEvent::AddOnUpdated(event) => event.id,
            OutboxEvent::AddOnArchived(event) => event.id,
            OutboxEvent::WalletFunded(event) => event.id,
            OutboxEvent::WalletDebited(event) => event.id,
            OutboxEvent::CreditGrantExpired(event) => event.id,
            OutboxEvent::CreditGrantUpdated(event) => event.id,
            OutboxEvent::WalletBalanceLow(event) => event.id,
            OutboxEvent::WalletCreditUnrecovered(event) => event.id,
            OutboxEvent::WalletCreditRecovered(event) => event.id,
            OutboxEvent::WalletAutoTopUpFailed(event) => event.id,
            OutboxEvent::WalletAutoTopUpSuspended(event) => event.id,
            OutboxEvent::WalletAutoTopUpConsentChanged(event) => event.id,
            OutboxEvent::WalletDepleted(event) => event.id,
            OutboxEvent::WalletRecovered(event) => event.id,
            OutboxEvent::WalletAutoTopUpCapReached(event) => event.id,
            OutboxEvent::EntitlementUsageThresholdReached(event)
            | OutboxEvent::EntitlementLimitReached(event) => event.id,
            OutboxEvent::SpendLimitThresholdReached(event)
            | OutboxEvent::SpendLimitReached(event)
            | OutboxEvent::SpendLimitCleared(event) => event.id,
            OutboxEvent::EntitlementTooManyGroups(event) => event.id,
            OutboxEvent::RetentionSessionCompleted(event) => event.id,
            OutboxEvent::RetentionContactRequested(event) => event.id,
            OutboxEvent::FeatureRequestCreated(event)
            | OutboxEvent::FeatureRequestResolved(event) => event.id,
            OutboxEvent::SqlScheduledRunCompleted(event) => event.id,
            OutboxEvent::AlertTriggered(event) => event.id,
            OutboxEvent::CustomerMilestoneReached(event) => event.id,
            OutboxEvent::CustomerActivated(event) => event.id,
            OutboxEvent::CustomerActivationStalled(event) => event.id,
            OutboxEvent::WorkflowRunStarted(event)
            | OutboxEvent::WorkflowRunSucceeded(event)
            | OutboxEvent::WorkflowRunFailed(event) => event.id,
            OutboxEvent::CustomerSignalRaised(event)
            | OutboxEvent::CustomerSignalEscalated(event)
            | OutboxEvent::CustomerSignalResolved(event) => event.id,
            OutboxEvent::CheckoutPaymentKeptAsCredit(event) => event.id,
            OutboxEvent::SubscriptionRenewalUpcoming(event) => event.id,
            OutboxEvent::InvoiceFinalizeFailed(event) => event.id,
            OutboxEvent::EntitlementOverrideEndingSoon(event)
            | OutboxEvent::EntitlementOverrideEnded(event) => event.id,
            OutboxEvent::SubscriptionTrialEndingSoon(event) => event.id,
            OutboxEvent::SubscriptionTrialEnded(event) => event.id,
            OutboxEvent::OfferApplied(event) => event.id,
            OutboxEvent::OfferGrantEnded(event) => event.id,
            OutboxEvent::SubscriptionPriceChangeScheduled(event)
            | OutboxEvent::SubscriptionPriceChangeApplied(event)
            | OutboxEvent::SubscriptionPriceChangeWithdrawn(event) => event.id,
        }
    }

    pub fn tenant_id(&self) -> TenantId {
        match self {
            OutboxEvent::CustomerCreated(event) => event.tenant_id,
            OutboxEvent::CustomerUpdated(event) => event.tenant_id,
            OutboxEvent::BillableMetricCreated(event) => event.tenant_id,
            OutboxEvent::InvoiceCreated(event) => event.tenant_id,
            OutboxEvent::InvoiceFinalized(event) => event.tenant_id,
            OutboxEvent::InvoicePaid(event) => event.tenant_id,
            OutboxEvent::InvoiceVoided(event) => event.tenant_id,
            OutboxEvent::InvoiceClosed(event) => event.tenant_id,
            OutboxEvent::InvoiceMarkedUncollectible(event) => event.tenant_id,
            OutboxEvent::InvoiceConsolidated(event) => event.tenant_id,
            OutboxEvent::InvoiceDeleted(event) => event.tenant_id,
            OutboxEvent::InvoiceAccountingPdfGenerated(event) => event.tenant_id,
            OutboxEvent::CreditNoteCreated(event) => event.tenant_id,
            OutboxEvent::CreditNoteFinalized(event) => event.tenant_id,
            OutboxEvent::CreditNoteVoided(event) => event.tenant_id,
            OutboxEvent::SubscriptionCreated(event) => event.tenant_id,
            OutboxEvent::SubscriptionUpdated(event) => event.tenant_id,
            OutboxEvent::SubscriptionCancelled(event) => event.tenant_id,
            OutboxEvent::SubscriptionEnded(event) => event.tenant_id,
            OutboxEvent::PaymentTransactionSaved(event) => event.tenant_id,
            OutboxEvent::RefundIssued(event) => event.tenant_id,
            OutboxEvent::RefundSettled(event) => event.tenant_id,
            OutboxEvent::RefundFailed(event) => event.tenant_id,
            OutboxEvent::PaymentReversed(event) => event.tenant_id,
            OutboxEvent::PaymentReinstated(event) => event.tenant_id,
            OutboxEvent::QuoteAccepted(event) => event.tenant_id,
            OutboxEvent::QuoteConverted(event) => event.tenant_id,
            OutboxEvent::QuoteSent(event) => event.tenant_id,
            OutboxEvent::QuoteDeclined(event) => event.tenant_id,
            OutboxEvent::QuoteCancelled(event) => event.tenant_id,
            OutboxEvent::QuoteExpired(event) => event.tenant_id,
            OutboxEvent::QuoteConversionFailed(event) => event.tenant_id,
            OutboxEvent::PlanCreated(event) => event.tenant_id,
            OutboxEvent::PlanPublished(event) => event.tenant_id,
            OutboxEvent::PlanArchived(event) => event.tenant_id,
            OutboxEvent::ProductCreated(event) => event.tenant_id,
            OutboxEvent::ProductUpdated(event) => event.tenant_id,
            OutboxEvent::ProductArchived(event) => event.tenant_id,
            OutboxEvent::BillableMetricUpdated(event) => event.tenant_id,
            OutboxEvent::BillableMetricArchived(event) => event.tenant_id,
            OutboxEvent::CouponCreated(event) => event.tenant_id,
            OutboxEvent::CouponUpdated(event) => event.tenant_id,
            OutboxEvent::CouponArchived(event) => event.tenant_id,
            OutboxEvent::AddOnCreated(event) => event.tenant_id,
            OutboxEvent::AddOnUpdated(event) => event.tenant_id,
            OutboxEvent::AddOnArchived(event) => event.tenant_id,
            OutboxEvent::WalletFunded(event) => event.tenant_id,
            OutboxEvent::WalletDebited(event) => event.tenant_id,
            OutboxEvent::CreditGrantExpired(event) => event.tenant_id,
            OutboxEvent::CreditGrantUpdated(event) => event.tenant_id,
            OutboxEvent::WalletBalanceLow(event) => event.tenant_id,
            OutboxEvent::WalletCreditUnrecovered(event) => event.tenant_id,
            OutboxEvent::WalletCreditRecovered(event) => event.tenant_id,
            OutboxEvent::WalletAutoTopUpFailed(event) => event.tenant_id,
            OutboxEvent::WalletAutoTopUpSuspended(event) => event.tenant_id,
            OutboxEvent::WalletAutoTopUpConsentChanged(event) => event.tenant_id,
            OutboxEvent::WalletDepleted(event) => event.tenant_id,
            OutboxEvent::WalletRecovered(event) => event.tenant_id,
            OutboxEvent::WalletAutoTopUpCapReached(event) => event.tenant_id,
            OutboxEvent::EntitlementUsageThresholdReached(event)
            | OutboxEvent::EntitlementLimitReached(event) => event.tenant_id,
            OutboxEvent::SpendLimitThresholdReached(event)
            | OutboxEvent::SpendLimitReached(event)
            | OutboxEvent::SpendLimitCleared(event) => event.tenant_id,
            OutboxEvent::EntitlementTooManyGroups(event) => event.tenant_id,
            OutboxEvent::RetentionSessionCompleted(event) => event.tenant_id,
            OutboxEvent::RetentionContactRequested(event) => event.tenant_id,
            OutboxEvent::FeatureRequestCreated(event)
            | OutboxEvent::FeatureRequestResolved(event) => event.tenant_id,
            OutboxEvent::SqlScheduledRunCompleted(event) => event.tenant_id,
            OutboxEvent::AlertTriggered(event) => event.tenant_id,
            OutboxEvent::CustomerMilestoneReached(event) => event.tenant_id,
            OutboxEvent::CustomerActivated(event) => event.tenant_id,
            OutboxEvent::CustomerActivationStalled(event) => event.tenant_id,
            OutboxEvent::WorkflowRunStarted(event)
            | OutboxEvent::WorkflowRunSucceeded(event)
            | OutboxEvent::WorkflowRunFailed(event) => event.tenant_id,
            OutboxEvent::CustomerSignalRaised(event)
            | OutboxEvent::CustomerSignalEscalated(event)
            | OutboxEvent::CustomerSignalResolved(event) => event.tenant_id,
            OutboxEvent::CheckoutPaymentKeptAsCredit(event) => event.tenant_id,
            OutboxEvent::SubscriptionRenewalUpcoming(event) => event.tenant_id,
            OutboxEvent::InvoiceFinalizeFailed(event) => event.tenant_id,
            OutboxEvent::EntitlementOverrideEndingSoon(event)
            | OutboxEvent::EntitlementOverrideEnded(event) => event.tenant_id,
            OutboxEvent::SubscriptionTrialEndingSoon(event) => event.tenant_id,
            OutboxEvent::SubscriptionTrialEnded(event) => event.tenant_id,
            OutboxEvent::OfferApplied(event) => event.tenant_id,
            OutboxEvent::OfferGrantEnded(event) => event.tenant_id,
            OutboxEvent::SubscriptionPriceChangeScheduled(event)
            | OutboxEvent::SubscriptionPriceChangeApplied(event)
            | OutboxEvent::SubscriptionPriceChangeWithdrawn(event) => event.tenant_id,
        }
    }

    /// The customer whose credit the event can change; none for events that cannot (catalog,
    /// payment and quote events, whose effect on credit arrives with their invoice or subscription).
    pub fn customer_id(&self) -> Option<CustomerId> {
        match self {
            OutboxEvent::CustomerCreated(event) | OutboxEvent::CustomerUpdated(event) => {
                Some(event.customer_id)
            }
            OutboxEvent::InvoiceCreated(event)
            | OutboxEvent::InvoiceFinalized(event)
            | OutboxEvent::InvoicePaid(event)
            | OutboxEvent::InvoiceVoided(event)
            | OutboxEvent::InvoiceClosed(event)
            | OutboxEvent::InvoiceMarkedUncollectible(event)
            | OutboxEvent::InvoiceConsolidated(event)
            | OutboxEvent::InvoiceDeleted(event) => Some(event.customer_id),
            OutboxEvent::CreditNoteCreated(event)
            | OutboxEvent::CreditNoteFinalized(event)
            | OutboxEvent::CreditNoteVoided(event) => Some(event.customer_id),
            OutboxEvent::SubscriptionCreated(event)
            | OutboxEvent::SubscriptionUpdated(event)
            | OutboxEvent::SubscriptionCancelled(event)
            | OutboxEvent::SubscriptionEnded(event) => Some(event.customer_id),
            OutboxEvent::WalletFunded(event) => Some(event.customer_id),
            OutboxEvent::WalletDebited(event) => Some(event.customer_id),
            OutboxEvent::CreditGrantExpired(event) => Some(event.customer_id),
            OutboxEvent::CreditGrantUpdated(event) => Some(event.customer_id),
            OutboxEvent::WalletBalanceLow(event) => Some(event.customer_id),
            OutboxEvent::WalletCreditUnrecovered(event) => Some(event.customer_id),
            OutboxEvent::WalletCreditRecovered(event) => Some(event.customer_id),
            OutboxEvent::WalletAutoTopUpFailed(event)
            | OutboxEvent::WalletAutoTopUpSuspended(event) => Some(event.customer_id),
            OutboxEvent::WalletAutoTopUpConsentChanged(event) => Some(event.customer_id),
            OutboxEvent::WalletDepleted(event) => Some(event.customer_id),
            OutboxEvent::WalletRecovered(event) => Some(event.customer_id),
            OutboxEvent::WalletAutoTopUpCapReached(event) => Some(event.customer_id),
            OutboxEvent::BillableMetricCreated(_)
            | OutboxEvent::BillableMetricUpdated(_)
            | OutboxEvent::BillableMetricArchived(_)
            | OutboxEvent::InvoiceAccountingPdfGenerated(_)
            | OutboxEvent::PaymentTransactionSaved(_)
            | OutboxEvent::RefundIssued(_)
            | OutboxEvent::RefundSettled(_)
            | OutboxEvent::RefundFailed(_)
            | OutboxEvent::PaymentReversed(_)
            | OutboxEvent::PaymentReinstated(_)
            | OutboxEvent::QuoteAccepted(_)
            | OutboxEvent::QuoteConverted(_)
            | OutboxEvent::QuoteSent(_)
            | OutboxEvent::QuoteDeclined(_)
            | OutboxEvent::QuoteCancelled(_)
            | OutboxEvent::QuoteExpired(_)
            | OutboxEvent::QuoteConversionFailed(_)
            | OutboxEvent::PlanCreated(_)
            | OutboxEvent::PlanPublished(_)
            | OutboxEvent::PlanArchived(_)
            | OutboxEvent::ProductCreated(_)
            | OutboxEvent::ProductUpdated(_)
            | OutboxEvent::ProductArchived(_)
            | OutboxEvent::CouponCreated(_)
            | OutboxEvent::CouponUpdated(_)
            | OutboxEvent::CouponArchived(_)
            | OutboxEvent::AddOnCreated(_)
            | OutboxEvent::AddOnUpdated(_)
            | OutboxEvent::AddOnArchived(_)
            // Alerts follow the recompute that reports them; none of them changes credit.
            | OutboxEvent::EntitlementUsageThresholdReached(_)
            | OutboxEvent::EntitlementLimitReached(_)
            | OutboxEvent::SpendLimitThresholdReached(_)
            | OutboxEvent::SpendLimitReached(_)
            | OutboxEvent::SpendLimitCleared(_)
            | OutboxEvent::EntitlementTooManyGroups(_)
            // The subscription change an offer makes carries its own event.
            | OutboxEvent::RetentionSessionCompleted(_)
            | OutboxEvent::RetentionContactRequested(_)
            // The overrides an acceptance grants bump the customer's inputs themselves.
            | OutboxEvent::FeatureRequestCreated(_)
            | OutboxEvent::FeatureRequestResolved(_)
            | OutboxEvent::SqlScheduledRunCompleted(_)
            | OutboxEvent::AlertTriggered(_) => None,
            OutboxEvent::CustomerMilestoneReached(event) => Some(event.customer_id),
            OutboxEvent::CustomerActivated(event) => Some(event.customer_id),
            OutboxEvent::CustomerActivationStalled(event) => Some(event.customer_id),
            // What a run's actions change carries its own events.
            OutboxEvent::WorkflowRunStarted(_)
            | OutboxEvent::WorkflowRunSucceeded(_)
            | OutboxEvent::WorkflowRunFailed(_) => None,
            // A signal reads the customer's state; it changes nothing.
            OutboxEvent::CustomerSignalRaised(_)
            | OutboxEvent::CustomerSignalEscalated(_)
            | OutboxEvent::CustomerSignalResolved(_) => None,
            // Its credit is funded by the ledger, which reports it.
            | OutboxEvent::CheckoutPaymentKeptAsCredit(_)
            | OutboxEvent::SubscriptionRenewalUpcoming(_)
            | OutboxEvent::InvoiceFinalizeFailed(_)
            | OutboxEvent::EntitlementOverrideEndingSoon(_)
            | OutboxEvent::EntitlementOverrideEnded(_)
            | OutboxEvent::SubscriptionTrialEndingSoon(_)
            | OutboxEvent::SubscriptionTrialEnded(_)
            | OutboxEvent::OfferApplied(_)
            | OutboxEvent::OfferGrantEnded(_) => None,
            // The phases a rollout writes bump the customer's inputs themselves.
            OutboxEvent::SubscriptionPriceChangeScheduled(_)
            | OutboxEvent::SubscriptionPriceChangeApplied(_)
            | OutboxEvent::SubscriptionPriceChangeWithdrawn(_) => None,
        }
    }

    /// The subscription the event is about, for correlating its handling in logs and traces.
    pub fn subscription_id(&self) -> Option<SubscriptionId> {
        match self {
            OutboxEvent::InvoiceCreated(event)
            | OutboxEvent::InvoiceFinalized(event)
            | OutboxEvent::InvoicePaid(event)
            | OutboxEvent::InvoiceVoided(event)
            | OutboxEvent::InvoiceClosed(event)
            | OutboxEvent::InvoiceMarkedUncollectible(event)
            | OutboxEvent::InvoiceConsolidated(event)
            | OutboxEvent::InvoiceDeleted(event) => event.subscription_id,
            OutboxEvent::SubscriptionCreated(event)
            | OutboxEvent::SubscriptionUpdated(event)
            | OutboxEvent::SubscriptionCancelled(event)
            | OutboxEvent::SubscriptionEnded(event) => Some(event.subscription_id),
            OutboxEvent::SubscriptionRenewalUpcoming(event) => Some(event.subscription_id),
            OutboxEvent::InvoiceFinalizeFailed(event) => event.subscription_id,
            OutboxEvent::SubscriptionTrialEndingSoon(event) => Some(event.subscription_id),
            OutboxEvent::SubscriptionTrialEnded(event) => Some(event.subscription_id),
            OutboxEvent::OfferApplied(event) => Some(event.subscription_id),
            OutboxEvent::RetentionContactRequested(event) => Some(event.subscription_id),
            OutboxEvent::FeatureRequestCreated(event)
            | OutboxEvent::FeatureRequestResolved(event) => event.subscription_id,
            OutboxEvent::OfferGrantEnded(event) => Some(event.subscription_id),
            OutboxEvent::SubscriptionPriceChangeScheduled(event)
            | OutboxEvent::SubscriptionPriceChangeApplied(event)
            | OutboxEvent::SubscriptionPriceChangeWithdrawn(event) => Some(event.subscription_id),
            _ => None,
        }
    }

    /// The invoice the event is about, for correlating its handling in logs and traces.
    pub fn invoice_id(&self) -> Option<InvoiceId> {
        match self {
            OutboxEvent::InvoiceCreated(event)
            | OutboxEvent::InvoiceFinalized(event)
            | OutboxEvent::InvoicePaid(event)
            | OutboxEvent::InvoiceVoided(event)
            | OutboxEvent::InvoiceClosed(event)
            | OutboxEvent::InvoiceMarkedUncollectible(event)
            | OutboxEvent::InvoiceConsolidated(event)
            | OutboxEvent::InvoiceDeleted(event) => Some(event.invoice_id),
            OutboxEvent::InvoiceAccountingPdfGenerated(event) => Some(event.invoice_id),
            OutboxEvent::PaymentTransactionSaved(event)
            | OutboxEvent::RefundIssued(event)
            | OutboxEvent::RefundSettled(event)
            | OutboxEvent::RefundFailed(event)
            | OutboxEvent::PaymentReversed(event)
            | OutboxEvent::PaymentReinstated(event) => event.invoice_id,
            _ => None,
        }
    }

    pub fn aggregate_id(&self) -> Uuid {
        match self {
            OutboxEvent::CustomerCreated(event) => event.customer_id.as_uuid(),
            OutboxEvent::CustomerUpdated(event) => event.customer_id.as_uuid(),
            OutboxEvent::BillableMetricCreated(event) => event.metric_id.as_uuid(),
            OutboxEvent::InvoiceCreated(event) => event.invoice_id.as_uuid(),
            OutboxEvent::InvoiceFinalized(event) => event.invoice_id.as_uuid(),
            OutboxEvent::InvoicePaid(event) => event.invoice_id.as_uuid(),
            OutboxEvent::InvoiceVoided(event) => event.invoice_id.as_uuid(),
            OutboxEvent::InvoiceClosed(event) => event.invoice_id.as_uuid(),
            OutboxEvent::InvoiceMarkedUncollectible(event) => event.invoice_id.as_uuid(),
            OutboxEvent::InvoiceConsolidated(event) => event.invoice_id.as_uuid(),
            OutboxEvent::InvoiceDeleted(event) => event.invoice_id.as_uuid(),
            OutboxEvent::InvoiceAccountingPdfGenerated(event) => event.invoice_id.as_uuid(),
            OutboxEvent::CreditNoteCreated(event) => event.credit_note_id.as_uuid(),
            OutboxEvent::CreditNoteFinalized(event) => event.credit_note_id.as_uuid(),
            OutboxEvent::CreditNoteVoided(event) => event.credit_note_id.as_uuid(),
            OutboxEvent::SubscriptionCreated(event) => event.subscription_id.as_uuid(),
            OutboxEvent::SubscriptionUpdated(event) => event.subscription_id.as_uuid(),
            OutboxEvent::SubscriptionCancelled(event) => event.subscription_id.as_uuid(),
            OutboxEvent::SubscriptionEnded(event) => event.subscription_id.as_uuid(),
            OutboxEvent::PaymentTransactionSaved(event) => event.payment_transaction_id.as_uuid(),
            OutboxEvent::RefundIssued(event) => event.payment_transaction_id.as_uuid(),
            OutboxEvent::RefundSettled(event) => event.payment_transaction_id.as_uuid(),
            OutboxEvent::RefundFailed(event) => event.payment_transaction_id.as_uuid(),
            OutboxEvent::PaymentReversed(event) => event.payment_transaction_id.as_uuid(),
            OutboxEvent::PaymentReinstated(event) => event.payment_transaction_id.as_uuid(),
            OutboxEvent::QuoteAccepted(event) => event.quote_id.as_uuid(),
            OutboxEvent::QuoteConverted(event) => event.quote_id.as_uuid(),
            OutboxEvent::QuoteSent(event) => event.quote_id.as_uuid(),
            OutboxEvent::QuoteDeclined(event) => event.quote_id.as_uuid(),
            OutboxEvent::QuoteCancelled(event) => event.quote_id.as_uuid(),
            OutboxEvent::QuoteExpired(event) => event.quote_id.as_uuid(),
            OutboxEvent::QuoteConversionFailed(event) => event.quote_id.as_uuid(),
            OutboxEvent::PlanCreated(event) => event.plan_id.as_uuid(),
            OutboxEvent::PlanPublished(event) => event.plan_id.as_uuid(),
            OutboxEvent::PlanArchived(event) => event.plan_id.as_uuid(),
            OutboxEvent::ProductCreated(event) => event.product_id.as_uuid(),
            OutboxEvent::ProductUpdated(event) => event.product_id.as_uuid(),
            OutboxEvent::ProductArchived(event) => event.product_id.as_uuid(),
            OutboxEvent::BillableMetricUpdated(event) => event.metric_id.as_uuid(),
            OutboxEvent::BillableMetricArchived(event) => event.metric_id.as_uuid(),
            OutboxEvent::CouponCreated(event) => event.coupon_id.as_uuid(),
            OutboxEvent::CouponUpdated(event) => event.coupon_id.as_uuid(),
            OutboxEvent::CouponArchived(event) => event.coupon_id.as_uuid(),
            OutboxEvent::AddOnCreated(event) => event.add_on_id.as_uuid(),
            OutboxEvent::AddOnUpdated(event) => event.add_on_id.as_uuid(),
            OutboxEvent::AddOnArchived(event) => event.add_on_id.as_uuid(),
            OutboxEvent::WalletFunded(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletDebited(event) => event.wallet_id.as_uuid(),
            OutboxEvent::CreditGrantExpired(event) => event.credit_grant_id.as_uuid(),
            OutboxEvent::CreditGrantUpdated(event) => event.credit_grant_id.as_uuid(),
            OutboxEvent::WalletBalanceLow(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletCreditUnrecovered(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletCreditRecovered(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletAutoTopUpFailed(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletAutoTopUpSuspended(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletAutoTopUpConsentChanged(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletDepleted(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletRecovered(event) => event.wallet_id.as_uuid(),
            OutboxEvent::WalletAutoTopUpCapReached(event) => event.wallet_id.as_uuid(),
            OutboxEvent::EntitlementUsageThresholdReached(event)
            | OutboxEvent::EntitlementLimitReached(event) => event.feature_id.as_uuid(),
            OutboxEvent::SpendLimitThresholdReached(event)
            | OutboxEvent::SpendLimitReached(event)
            | OutboxEvent::SpendLimitCleared(event) => event.spend_limit_id.as_uuid(),
            OutboxEvent::EntitlementTooManyGroups(event) => event
                .feature_id
                .map_or_else(|| event.customer_id.as_uuid(), |id| id.as_uuid()),
            OutboxEvent::RetentionSessionCompleted(event) => event.session_id.as_uuid(),
            OutboxEvent::RetentionContactRequested(event) => event.session_id.as_uuid(),
            OutboxEvent::FeatureRequestCreated(event)
            | OutboxEvent::FeatureRequestResolved(event) => event.feature_request_id.as_uuid(),
            OutboxEvent::SqlScheduledRunCompleted(event) => event.saved_query_id.as_uuid(),
            OutboxEvent::AlertTriggered(event) => event.alert_id.as_uuid(),
            OutboxEvent::CustomerMilestoneReached(event) => event.customer_id.as_uuid(),
            OutboxEvent::CustomerActivated(event) => event.customer_id.as_uuid(),
            OutboxEvent::CustomerActivationStalled(event) => event.customer_id.as_uuid(),
            OutboxEvent::WorkflowRunStarted(event)
            | OutboxEvent::WorkflowRunSucceeded(event)
            | OutboxEvent::WorkflowRunFailed(event) => event.run_id.as_uuid(),
            OutboxEvent::CustomerSignalRaised(event)
            | OutboxEvent::CustomerSignalEscalated(event)
            | OutboxEvent::CustomerSignalResolved(event) => event.signal_id,
            OutboxEvent::CheckoutPaymentKeptAsCredit(event) => event.checkout_session_id.as_uuid(),
            OutboxEvent::SubscriptionRenewalUpcoming(event) => event.subscription_id.as_uuid(),
            OutboxEvent::InvoiceFinalizeFailed(event) => event.invoice_id.as_uuid(),
            OutboxEvent::EntitlementOverrideEndingSoon(event)
            | OutboxEvent::EntitlementOverrideEnded(event) => event.feature_id.as_uuid(),
            OutboxEvent::SubscriptionTrialEndingSoon(event) => event.subscription_id.as_uuid(),
            OutboxEvent::SubscriptionTrialEnded(event) => event.subscription_id.as_uuid(),
            OutboxEvent::OfferApplied(event) => event.subscription_id.as_uuid(),
            OutboxEvent::OfferGrantEnded(event) => event.subscription_id.as_uuid(),
            OutboxEvent::SubscriptionPriceChangeScheduled(event)
            | OutboxEvent::SubscriptionPriceChangeApplied(event)
            | OutboxEvent::SubscriptionPriceChangeWithdrawn(event) => {
                event.subscription_id.as_uuid()
            }
        }
    }

    pub fn aggregate_type(&self) -> String {
        match self {
            OutboxEvent::CustomerCreated(_) => "Customer".to_string(),
            OutboxEvent::CustomerUpdated(_) => "Customer".to_string(),
            OutboxEvent::BillableMetricCreated(_) => "BillableMetric".to_string(),
            OutboxEvent::InvoiceCreated(_) => "Invoice".to_string(),
            OutboxEvent::InvoiceFinalized(_) => "Invoice".to_string(),
            OutboxEvent::InvoicePaid(_) => "Invoice".to_string(),
            OutboxEvent::InvoiceVoided(_) => "Invoice".to_string(),
            OutboxEvent::InvoiceClosed(_) => "Invoice".to_string(),
            OutboxEvent::InvoiceMarkedUncollectible(_) => "Invoice".to_string(),
            OutboxEvent::InvoiceConsolidated(_) => "Invoice".to_string(),
            OutboxEvent::InvoiceDeleted(_) => "Invoice".to_string(),
            OutboxEvent::InvoiceAccountingPdfGenerated(_) => "Invoice".to_string(),
            OutboxEvent::CreditNoteCreated(_) => "CreditNote".to_string(),
            OutboxEvent::CreditNoteFinalized(_) => "CreditNote".to_string(),
            OutboxEvent::CreditNoteVoided(_) => "CreditNote".to_string(),
            OutboxEvent::SubscriptionCreated(_) => "Subscription".to_string(),
            OutboxEvent::SubscriptionUpdated(_) => "Subscription".to_string(),
            OutboxEvent::SubscriptionCancelled(_) => "Subscription".to_string(),
            OutboxEvent::SubscriptionEnded(_) => "Subscription".to_string(),
            OutboxEvent::PaymentTransactionSaved(_) => "PaymentTransaction".to_string(),
            OutboxEvent::RefundIssued(_) => "PaymentTransaction".to_string(),
            OutboxEvent::RefundSettled(_) => "PaymentTransaction".to_string(),
            OutboxEvent::RefundFailed(_) => "PaymentTransaction".to_string(),
            OutboxEvent::PaymentReversed(_) => "PaymentTransaction".to_string(),
            OutboxEvent::PaymentReinstated(_) => "PaymentTransaction".to_string(),
            OutboxEvent::QuoteAccepted(_) => "Quote".to_string(),
            OutboxEvent::QuoteConverted(_) => "Quote".to_string(),
            OutboxEvent::QuoteSent(_) => "Quote".to_string(),
            OutboxEvent::QuoteDeclined(_) => "Quote".to_string(),
            OutboxEvent::QuoteCancelled(_) => "Quote".to_string(),
            OutboxEvent::QuoteExpired(_) => "Quote".to_string(),
            OutboxEvent::QuoteConversionFailed(_) => "Quote".to_string(),
            OutboxEvent::PlanCreated(_) => "Plan".to_string(),
            OutboxEvent::PlanPublished(_) => "Plan".to_string(),
            OutboxEvent::PlanArchived(_) => "Plan".to_string(),
            OutboxEvent::ProductCreated(_) => "Product".to_string(),
            OutboxEvent::ProductUpdated(_) => "Product".to_string(),
            OutboxEvent::ProductArchived(_) => "Product".to_string(),
            OutboxEvent::BillableMetricUpdated(_) => "BillableMetric".to_string(),
            OutboxEvent::BillableMetricArchived(_) => "BillableMetric".to_string(),
            OutboxEvent::CouponCreated(_) => "Coupon".to_string(),
            OutboxEvent::CouponUpdated(_) => "Coupon".to_string(),
            OutboxEvent::CouponArchived(_) => "Coupon".to_string(),
            OutboxEvent::AddOnCreated(_) => "AddOn".to_string(),
            OutboxEvent::AddOnUpdated(_) => "AddOn".to_string(),
            OutboxEvent::AddOnArchived(_) => "AddOn".to_string(),
            OutboxEvent::WalletFunded(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletDebited(_) => "CreditWallet".to_string(),
            OutboxEvent::CreditGrantExpired(_) => "CreditGrant".to_string(),
            OutboxEvent::CreditGrantUpdated(_) => "CreditGrant".to_string(),
            OutboxEvent::WalletBalanceLow(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletCreditUnrecovered(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletCreditRecovered(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletAutoTopUpFailed(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletAutoTopUpSuspended(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletAutoTopUpConsentChanged(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletDepleted(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletRecovered(_) => "CreditWallet".to_string(),
            OutboxEvent::WalletAutoTopUpCapReached(_) => "CreditWallet".to_string(),
            OutboxEvent::EntitlementUsageThresholdReached(_)
            | OutboxEvent::EntitlementLimitReached(_) => "Feature".to_string(),
            OutboxEvent::SpendLimitThresholdReached(_)
            | OutboxEvent::SpendLimitReached(_)
            | OutboxEvent::SpendLimitCleared(_) => "SpendLimit".to_string(),
            OutboxEvent::EntitlementTooManyGroups(_) => "Feature".to_string(),
            OutboxEvent::RetentionSessionCompleted(_) => "RetentionSession".to_string(),
            OutboxEvent::RetentionContactRequested(_) => "RetentionSession".to_string(),
            OutboxEvent::FeatureRequestCreated(_) | OutboxEvent::FeatureRequestResolved(_) => {
                "FeatureRequest".to_string()
            }
            OutboxEvent::SqlScheduledRunCompleted(_) => "SqlSavedQuery".to_string(),
            OutboxEvent::AlertTriggered(_) => "AlertDefinition".to_string(),
            OutboxEvent::CustomerMilestoneReached(_) => "Customer".to_string(),
            OutboxEvent::CustomerActivated(_) => "Customer".to_string(),
            OutboxEvent::CustomerActivationStalled(_) => "Customer".to_string(),
            OutboxEvent::WorkflowRunStarted(_)
            | OutboxEvent::WorkflowRunSucceeded(_)
            | OutboxEvent::WorkflowRunFailed(_) => "WorkflowRun".to_string(),
            OutboxEvent::CustomerSignalRaised(_)
            | OutboxEvent::CustomerSignalEscalated(_)
            | OutboxEvent::CustomerSignalResolved(_) => "CustomerSignal".to_string(),
            OutboxEvent::CheckoutPaymentKeptAsCredit(_) => "CheckoutSession".to_string(),
            OutboxEvent::InvoiceFinalizeFailed(_) => "Invoice".to_string(),
            OutboxEvent::SubscriptionRenewalUpcoming(_)
            | OutboxEvent::SubscriptionTrialEndingSoon(_)
            | OutboxEvent::SubscriptionTrialEnded(_)
            | OutboxEvent::OfferApplied(_)
            | OutboxEvent::OfferGrantEnded(_) => "Subscription".to_string(),
            OutboxEvent::SubscriptionPriceChangeScheduled(_)
            | OutboxEvent::SubscriptionPriceChangeApplied(_)
            | OutboxEvent::SubscriptionPriceChangeWithdrawn(_) => "Subscription".to_string(),
            OutboxEvent::EntitlementOverrideEndingSoon(_)
            | OutboxEvent::EntitlementOverrideEnded(_) => "Feature".to_string(),
        }
    }

    pub fn event_type(&self) -> EventType {
        match self {
            OutboxEvent::CustomerCreated(_) => EventType::CustomerCreated,
            OutboxEvent::CustomerUpdated(_) => EventType::CustomerUpdated,
            OutboxEvent::BillableMetricCreated(_) => EventType::BillableMetricCreated,
            OutboxEvent::InvoiceCreated(_) => EventType::InvoiceCreated,
            OutboxEvent::InvoiceFinalized(_) => EventType::InvoiceFinalized,
            OutboxEvent::InvoicePaid(_) => EventType::InvoicePaid,
            OutboxEvent::InvoiceVoided(_) => EventType::InvoiceVoided,
            OutboxEvent::InvoiceClosed(_) => EventType::InvoiceClosed,
            OutboxEvent::InvoiceMarkedUncollectible(_) => EventType::InvoiceMarkedUncollectible,
            OutboxEvent::InvoiceConsolidated(_) => EventType::InvoiceConsolidated,
            OutboxEvent::InvoiceDeleted(_) => EventType::InvoiceDeleted,
            OutboxEvent::InvoiceAccountingPdfGenerated(_) => {
                EventType::InvoiceAccountingPdfGenerated
            }
            OutboxEvent::CreditNoteCreated(_) => EventType::CreditNoteCreated,
            OutboxEvent::CreditNoteFinalized(_) => EventType::CreditNoteFinalized,
            OutboxEvent::CreditNoteVoided(_) => EventType::CreditNoteVoided,
            OutboxEvent::SubscriptionCreated(_) => EventType::SubscriptionCreated,
            OutboxEvent::SubscriptionUpdated(_) => EventType::SubscriptionUpdated,
            OutboxEvent::SubscriptionCancelled(_) => EventType::SubscriptionCancelled,
            OutboxEvent::SubscriptionEnded(_) => EventType::SubscriptionEnded,
            OutboxEvent::PaymentTransactionSaved(_) => EventType::PaymentTransactionReceived,
            OutboxEvent::RefundIssued(_) => EventType::RefundIssued,
            OutboxEvent::RefundSettled(_) => EventType::RefundSettled,
            OutboxEvent::RefundFailed(_) => EventType::RefundFailed,
            OutboxEvent::PaymentReversed(_) => EventType::PaymentReversed,
            OutboxEvent::PaymentReinstated(_) => EventType::PaymentReinstated,
            OutboxEvent::QuoteAccepted(_) => EventType::QuoteAccepted,
            OutboxEvent::QuoteConverted(_) => EventType::QuoteConverted,
            OutboxEvent::QuoteSent(_) => EventType::QuoteSent,
            OutboxEvent::QuoteDeclined(_) => EventType::QuoteDeclined,
            OutboxEvent::QuoteCancelled(_) => EventType::QuoteCancelled,
            OutboxEvent::QuoteExpired(_) => EventType::QuoteExpired,
            OutboxEvent::QuoteConversionFailed(_) => EventType::QuoteConversionFailed,
            OutboxEvent::PlanCreated(_) => EventType::PlanCreated,
            OutboxEvent::PlanPublished(_) => EventType::PlanPublished,
            OutboxEvent::PlanArchived(_) => EventType::PlanArchived,
            OutboxEvent::ProductCreated(_) => EventType::ProductCreated,
            OutboxEvent::ProductUpdated(_) => EventType::ProductUpdated,
            OutboxEvent::ProductArchived(_) => EventType::ProductArchived,
            OutboxEvent::BillableMetricUpdated(_) => EventType::BillableMetricUpdated,
            OutboxEvent::BillableMetricArchived(_) => EventType::BillableMetricArchived,
            OutboxEvent::CouponCreated(_) => EventType::CouponCreated,
            OutboxEvent::CouponUpdated(_) => EventType::CouponUpdated,
            OutboxEvent::CouponArchived(_) => EventType::CouponArchived,
            OutboxEvent::AddOnCreated(_) => EventType::AddOnCreated,
            OutboxEvent::AddOnUpdated(_) => EventType::AddOnUpdated,
            OutboxEvent::AddOnArchived(_) => EventType::AddOnArchived,
            OutboxEvent::WalletFunded(_) => EventType::WalletFunded,
            OutboxEvent::WalletDebited(_) => EventType::WalletDebited,
            OutboxEvent::CreditGrantExpired(_) => EventType::CreditGrantExpired,
            OutboxEvent::CreditGrantUpdated(_) => EventType::CreditGrantUpdated,
            OutboxEvent::WalletBalanceLow(_) => EventType::WalletBalanceLow,
            OutboxEvent::WalletCreditUnrecovered(_) => EventType::WalletCreditUnrecovered,
            OutboxEvent::WalletCreditRecovered(_) => EventType::WalletCreditRecovered,
            OutboxEvent::WalletAutoTopUpFailed(_) => EventType::WalletAutoTopUpFailed,
            OutboxEvent::WalletAutoTopUpSuspended(_) => EventType::WalletAutoTopUpSuspended,
            OutboxEvent::WalletAutoTopUpConsentChanged(_) => {
                EventType::WalletAutoTopUpConsentChanged
            }
            OutboxEvent::WalletDepleted(_) => EventType::WalletDepleted,
            OutboxEvent::WalletRecovered(_) => EventType::WalletRecovered,
            OutboxEvent::WalletAutoTopUpCapReached(_) => EventType::WalletAutoTopUpCapReached,
            OutboxEvent::EntitlementUsageThresholdReached(_) => {
                EventType::EntitlementUsageThresholdReached
            }
            OutboxEvent::EntitlementLimitReached(_) => EventType::EntitlementLimitReached,
            OutboxEvent::SpendLimitThresholdReached(_) => EventType::SpendLimitThresholdReached,
            OutboxEvent::SpendLimitReached(_) => EventType::SpendLimitReached,
            OutboxEvent::SpendLimitCleared(_) => EventType::SpendLimitCleared,
            OutboxEvent::EntitlementTooManyGroups(_) => EventType::EntitlementTooManyGroups,
            OutboxEvent::RetentionSessionCompleted(_) => EventType::RetentionSessionCompleted,
            OutboxEvent::RetentionContactRequested(_) => EventType::RetentionContactRequested,
            OutboxEvent::FeatureRequestCreated(_) => EventType::FeatureRequestCreated,
            OutboxEvent::FeatureRequestResolved(_) => EventType::FeatureRequestResolved,
            OutboxEvent::SqlScheduledRunCompleted(_) => EventType::SqlScheduledRunCompleted,
            OutboxEvent::AlertTriggered(_) => EventType::AlertTriggered,
            OutboxEvent::CustomerMilestoneReached(_) => EventType::CustomerMilestoneReached,
            OutboxEvent::CustomerActivated(_) => EventType::CustomerActivated,
            OutboxEvent::CustomerActivationStalled(_) => EventType::CustomerActivationStalled,
            OutboxEvent::WorkflowRunStarted(_) => EventType::WorkflowRunStarted,
            OutboxEvent::WorkflowRunSucceeded(_) => EventType::WorkflowRunSucceeded,
            OutboxEvent::WorkflowRunFailed(_) => EventType::WorkflowRunFailed,
            OutboxEvent::CustomerSignalRaised(_) => EventType::CustomerSignalRaised,
            OutboxEvent::CustomerSignalEscalated(_) => EventType::CustomerSignalEscalated,
            OutboxEvent::CustomerSignalResolved(_) => EventType::CustomerSignalResolved,
            OutboxEvent::CheckoutPaymentKeptAsCredit(_) => EventType::CheckoutPaymentKeptAsCredit,
            OutboxEvent::SubscriptionRenewalUpcoming(_) => EventType::SubscriptionRenewalUpcoming,
            OutboxEvent::InvoiceFinalizeFailed(_) => EventType::InvoiceFinalizeFailed,
            OutboxEvent::EntitlementOverrideEndingSoon(_) => {
                EventType::EntitlementOverrideEndingSoon
            }
            OutboxEvent::EntitlementOverrideEnded(_) => EventType::EntitlementOverrideEnded,
            OutboxEvent::SubscriptionTrialEndingSoon(_) => EventType::SubscriptionTrialEndingSoon,
            OutboxEvent::SubscriptionTrialEnded(_) => EventType::SubscriptionTrialEnded,
            OutboxEvent::OfferApplied(_) => EventType::OfferApplied,
            OutboxEvent::OfferGrantEnded(_) => EventType::OfferGrantEnded,
            OutboxEvent::SubscriptionPriceChangeScheduled(_) => {
                EventType::SubscriptionPriceChangeScheduled
            }
            OutboxEvent::SubscriptionPriceChangeApplied(_) => {
                EventType::SubscriptionPriceChangeApplied
            }
            OutboxEvent::SubscriptionPriceChangeWithdrawn(_) => {
                EventType::SubscriptionPriceChangeWithdrawn
            }
        }
    }

    pub fn customer_created(event: CustomerEvent) -> OutboxEvent {
        OutboxEvent::CustomerCreated(Box::new(event))
    }

    pub fn customer_updated(event: CustomerEvent) -> OutboxEvent {
        OutboxEvent::CustomerUpdated(Box::new(event))
    }

    pub fn billable_metric_created(event: BillableMetricEvent) -> OutboxEvent {
        OutboxEvent::BillableMetricCreated(Box::new(event))
    }

    pub fn invoice_created(event: InvoiceEvent) -> OutboxEvent {
        OutboxEvent::InvoiceCreated(Box::new(event))
    }

    pub fn invoice_finalized(event: InvoiceEvent) -> OutboxEvent {
        OutboxEvent::InvoiceFinalized(Box::new(event))
    }

    pub fn invoice_paid(event: InvoiceEvent) -> OutboxEvent {
        OutboxEvent::InvoicePaid(Box::new(event))
    }

    pub fn invoice_consolidated(event: InvoiceEvent) -> OutboxEvent {
        OutboxEvent::InvoiceConsolidated(Box::new(event))
    }

    pub fn invoice_voided(event: InvoiceEvent) -> OutboxEvent {
        OutboxEvent::InvoiceVoided(Box::new(event))
    }

    pub fn invoice_closed(event: InvoiceEvent) -> OutboxEvent {
        OutboxEvent::InvoiceClosed(Box::new(event))
    }

    pub fn invoice_marked_uncollectible(event: InvoiceEvent) -> OutboxEvent {
        OutboxEvent::InvoiceMarkedUncollectible(Box::new(event))
    }

    pub fn invoice_deleted(event: InvoiceEvent) -> OutboxEvent {
        OutboxEvent::InvoiceDeleted(Box::new(event))
    }

    pub fn invoice_pdf_generated(event: InvoicePdfGeneratedEvent) -> OutboxEvent {
        OutboxEvent::InvoiceAccountingPdfGenerated(Box::new(event))
    }

    pub fn credit_note_created(event: CreditNoteEvent) -> OutboxEvent {
        OutboxEvent::CreditNoteCreated(Box::new(event))
    }

    pub fn credit_note_finalized(event: CreditNoteEvent) -> OutboxEvent {
        OutboxEvent::CreditNoteFinalized(Box::new(event))
    }

    pub fn credit_note_voided(event: CreditNoteEvent) -> OutboxEvent {
        OutboxEvent::CreditNoteVoided(Box::new(event))
    }

    pub fn subscription_created(event: SubscriptionEvent) -> OutboxEvent {
        OutboxEvent::SubscriptionCreated(Box::new(event))
    }

    pub fn subscription_updated(event: SubscriptionEvent) -> OutboxEvent {
        OutboxEvent::SubscriptionUpdated(Box::new(event))
    }

    pub fn subscription_cancelled(event: SubscriptionEvent) -> OutboxEvent {
        OutboxEvent::SubscriptionCancelled(Box::new(event))
    }

    pub fn subscription_ended(event: SubscriptionEvent) -> OutboxEvent {
        OutboxEvent::SubscriptionEnded(Box::new(event))
    }

    pub fn payment_transaction_saved(event: PaymentTransactionEvent) -> OutboxEvent {
        OutboxEvent::PaymentTransactionSaved(Box::new(event))
    }

    pub fn refund_issued(event: PaymentTransactionEvent) -> OutboxEvent {
        OutboxEvent::RefundIssued(Box::new(event))
    }

    pub fn refund_settled(event: PaymentTransactionEvent) -> OutboxEvent {
        OutboxEvent::RefundSettled(Box::new(event))
    }

    pub fn refund_failed(event: PaymentTransactionEvent) -> OutboxEvent {
        OutboxEvent::RefundFailed(Box::new(event))
    }

    pub fn payment_reversed(event: PaymentTransactionEvent) -> OutboxEvent {
        OutboxEvent::PaymentReversed(Box::new(event))
    }

    pub fn payment_reinstated(event: PaymentTransactionEvent) -> OutboxEvent {
        OutboxEvent::PaymentReinstated(Box::new(event))
    }

    pub fn quote_accepted(event: QuoteAcceptedEvent) -> OutboxEvent {
        OutboxEvent::QuoteAccepted(Box::new(event))
    }

    pub fn quote_converted(event: QuoteConvertedEvent) -> OutboxEvent {
        OutboxEvent::QuoteConverted(Box::new(event))
    }

    pub fn quote_sent(event: QuoteStatusEvent) -> OutboxEvent {
        OutboxEvent::QuoteSent(Box::new(event))
    }

    pub fn quote_declined(event: QuoteStatusEvent) -> OutboxEvent {
        OutboxEvent::QuoteDeclined(Box::new(event))
    }

    pub fn quote_cancelled(event: QuoteStatusEvent) -> OutboxEvent {
        OutboxEvent::QuoteCancelled(Box::new(event))
    }

    pub fn quote_expired(event: QuoteStatusEvent) -> OutboxEvent {
        OutboxEvent::QuoteExpired(Box::new(event))
    }

    pub fn quote_conversion_failed(event: QuoteStatusEvent) -> OutboxEvent {
        OutboxEvent::QuoteConversionFailed(Box::new(event))
    }

    pub fn plan_created(event: PlanEvent) -> OutboxEvent {
        OutboxEvent::PlanCreated(Box::new(event))
    }

    pub fn plan_published(event: PlanEvent) -> OutboxEvent {
        OutboxEvent::PlanPublished(Box::new(event))
    }

    pub fn plan_archived(event: PlanEvent) -> OutboxEvent {
        OutboxEvent::PlanArchived(Box::new(event))
    }

    pub fn product_created(event: ProductEvent) -> OutboxEvent {
        OutboxEvent::ProductCreated(Box::new(event))
    }

    pub fn product_updated(event: ProductEvent) -> OutboxEvent {
        OutboxEvent::ProductUpdated(Box::new(event))
    }

    pub fn product_archived(event: ProductEvent) -> OutboxEvent {
        OutboxEvent::ProductArchived(Box::new(event))
    }

    pub fn billable_metric_updated(event: BillableMetricEvent) -> OutboxEvent {
        OutboxEvent::BillableMetricUpdated(Box::new(event))
    }

    pub fn billable_metric_archived(event: BillableMetricEvent) -> OutboxEvent {
        OutboxEvent::BillableMetricArchived(Box::new(event))
    }

    pub fn coupon_created(event: CouponEvent) -> OutboxEvent {
        OutboxEvent::CouponCreated(Box::new(event))
    }

    pub fn coupon_updated(event: CouponEvent) -> OutboxEvent {
        OutboxEvent::CouponUpdated(Box::new(event))
    }

    pub fn coupon_archived(event: CouponEvent) -> OutboxEvent {
        OutboxEvent::CouponArchived(Box::new(event))
    }

    pub fn add_on_created(event: AddOnEvent) -> OutboxEvent {
        OutboxEvent::AddOnCreated(Box::new(event))
    }

    pub fn add_on_updated(event: AddOnEvent) -> OutboxEvent {
        OutboxEvent::AddOnUpdated(Box::new(event))
    }

    pub fn add_on_archived(event: AddOnEvent) -> OutboxEvent {
        OutboxEvent::AddOnArchived(Box::new(event))
    }

    pub fn wallet_funded(event: WalletFundedEvent) -> OutboxEvent {
        OutboxEvent::WalletFunded(Box::new(event))
    }

    pub fn wallet_debited(event: WalletDebitedEvent) -> OutboxEvent {
        OutboxEvent::WalletDebited(Box::new(event))
    }

    pub fn credit_grant_expired(event: CreditGrantExpiredEvent) -> OutboxEvent {
        OutboxEvent::CreditGrantExpired(Box::new(event))
    }

    pub fn credit_grant_updated(event: CreditGrantUpdatedEvent) -> OutboxEvent {
        OutboxEvent::CreditGrantUpdated(Box::new(event))
    }

    /// The limit reached, when the crossed level is the limit itself, else a threshold.
    pub fn entitlement_alert(event: EntitlementAlertEvent) -> OutboxEvent {
        if is_limit_pct(event.threshold_pct) {
            OutboxEvent::EntitlementLimitReached(Box::new(event))
        } else {
            OutboxEvent::EntitlementUsageThresholdReached(Box::new(event))
        }
    }

    pub fn spend_limit_alert(event: SpendLimitAlertEvent) -> OutboxEvent {
        if is_limit_pct(event.threshold_pct) {
            OutboxEvent::SpendLimitReached(Box::new(event))
        } else {
            OutboxEvent::SpendLimitThresholdReached(Box::new(event))
        }
    }

    pub fn workflow_run(event: WorkflowRunEvent) -> OutboxEvent {
        use crate::workflow_events::WorkflowRunTransition;
        match event.transition {
            WorkflowRunTransition::Started => OutboxEvent::WorkflowRunStarted(Box::new(event)),
            WorkflowRunTransition::Succeeded => OutboxEvent::WorkflowRunSucceeded(Box::new(event)),
            WorkflowRunTransition::Failed => OutboxEvent::WorkflowRunFailed(Box::new(event)),
        }
    }

    pub fn price_change(event: PriceChangeEvent) -> OutboxEvent {
        use crate::price_change_events::PriceChangeTransition;
        match event.transition {
            PriceChangeTransition::Scheduled => {
                OutboxEvent::SubscriptionPriceChangeScheduled(Box::new(event))
            }
            PriceChangeTransition::Applied => {
                OutboxEvent::SubscriptionPriceChangeApplied(Box::new(event))
            }
            PriceChangeTransition::Withdrawn => {
                OutboxEvent::SubscriptionPriceChangeWithdrawn(Box::new(event))
            }
        }
    }

    pub fn customer_signal(event: CustomerSignalEvent) -> OutboxEvent {
        use crate::customer_signal_events::CustomerSignalTransition;
        match event.transition {
            CustomerSignalTransition::Raised => OutboxEvent::CustomerSignalRaised(Box::new(event)),
            CustomerSignalTransition::Escalated => {
                OutboxEvent::CustomerSignalEscalated(Box::new(event))
            }
            CustomerSignalTransition::Resolved => {
                OutboxEvent::CustomerSignalResolved(Box::new(event))
            }
        }
    }

    pub fn retention_session_completed(event: RetentionSessionEvent) -> OutboxEvent {
        OutboxEvent::RetentionSessionCompleted(Box::new(event))
    }

    pub fn retention_contact_requested(event: RetentionContactRequestedEvent) -> OutboxEvent {
        OutboxEvent::RetentionContactRequested(Box::new(event))
    }

    pub fn feature_request_created(event: FeatureRequestEvent) -> OutboxEvent {
        OutboxEvent::FeatureRequestCreated(Box::new(event))
    }

    pub fn feature_request_resolved(event: FeatureRequestEvent) -> OutboxEvent {
        OutboxEvent::FeatureRequestResolved(Box::new(event))
    }

    pub fn sql_scheduled_run_completed(event: SqlScheduledRunEvent) -> OutboxEvent {
        OutboxEvent::SqlScheduledRunCompleted(Box::new(event))
    }

    pub fn alert_triggered(event: AlertTriggeredEvent) -> OutboxEvent {
        OutboxEvent::AlertTriggered(Box::new(event))
    }

    pub fn customer_milestone_reached(event: CustomerMilestoneReachedEvent) -> OutboxEvent {
        OutboxEvent::CustomerMilestoneReached(Box::new(event))
    }

    pub fn customer_activated(event: CustomerActivatedEvent) -> OutboxEvent {
        OutboxEvent::CustomerActivated(Box::new(event))
    }

    pub fn customer_activation_stalled(event: CustomerActivationStalledEvent) -> OutboxEvent {
        OutboxEvent::CustomerActivationStalled(Box::new(event))
    }

    pub fn renewal_upcoming(event: RenewalUpcomingEvent) -> OutboxEvent {
        OutboxEvent::SubscriptionRenewalUpcoming(Box::new(event))
    }

    pub fn invoice_finalize_failed(event: InvoiceFinalizeFailedEvent) -> OutboxEvent {
        OutboxEvent::InvoiceFinalizeFailed(Box::new(event))
    }

    pub fn entitlement_too_many_groups(event: TooManyGroupsEvent) -> OutboxEvent {
        OutboxEvent::EntitlementTooManyGroups(Box::new(event))
    }

    pub fn wallet_balance_low(event: WalletBalanceLowEvent) -> OutboxEvent {
        OutboxEvent::WalletBalanceLow(Box::new(event))
    }

    pub fn wallet_credit_unrecovered(event: WalletCreditUnrecoveredEvent) -> OutboxEvent {
        OutboxEvent::WalletCreditUnrecovered(Box::new(event))
    }

    pub fn wallet_credit_recovered(event: WalletCreditRecoveredEvent) -> OutboxEvent {
        OutboxEvent::WalletCreditRecovered(Box::new(event))
    }

    pub fn wallet_auto_top_up_failed(event: WalletAutoTopUpEvent) -> OutboxEvent {
        OutboxEvent::WalletAutoTopUpFailed(Box::new(event))
    }

    pub fn wallet_auto_top_up_suspended(event: WalletAutoTopUpEvent) -> OutboxEvent {
        OutboxEvent::WalletAutoTopUpSuspended(Box::new(event))
    }

    pub fn wallet_auto_top_up_consent_changed(
        event: WalletAutoTopUpConsentChangedEvent,
    ) -> OutboxEvent {
        OutboxEvent::WalletAutoTopUpConsentChanged(Box::new(event))
    }

    pub fn wallet_depleted(event: WalletDepletedEvent) -> OutboxEvent {
        OutboxEvent::WalletDepleted(Box::new(event))
    }

    pub fn wallet_recovered(event: WalletRecoveredEvent) -> OutboxEvent {
        OutboxEvent::WalletRecovered(Box::new(event))
    }

    pub fn wallet_auto_top_up_cap_reached(event: WalletAutoTopUpCapReachedEvent) -> OutboxEvent {
        OutboxEvent::WalletAutoTopUpCapReached(Box::new(event))
    }

    pub fn checkout_payment_kept_as_credit(event: CheckoutPaymentKeptAsCreditEvent) -> OutboxEvent {
        OutboxEvent::CheckoutPaymentKeptAsCredit(Box::new(event))
    }

    fn payload_json(&self) -> StoreResult<serde_json::Value> {
        serde_json::to_value(self).map_err(|e| {
            Report::from(StoreError::SerdeError(
                "Failed to serialize payload".to_string(),
                e,
            ))
        })
    }
}

impl TryInto<OutboxEventRowNew> for OutboxEvent {
    type Error = StoreErrorReport;
    fn try_into(self) -> Result<OutboxEventRowNew, Self::Error> {
        Ok(OutboxEventRowNew {
            id: self.event_id(),
            tenant_id: self.tenant_id(),
            aggregate_id: self.aggregate_id().to_string(),
            aggregate_type: self.aggregate_type(),
            event_type: self.event_type().to_string(),
            payload: self.payload_json()?,
        })
    }
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, o2o)]
#[from_owned(Customer)]
pub struct CustomerEvent {
    #[map(EventId::new())]
    pub id: EventId,
    #[map(id)]
    pub customer_id: CustomerId,
    pub tenant_id: TenantId,
    pub name: String,
    pub alias: Option<String>,
    pub billing_email: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invoicing_emails: Vec<String>,
    pub phone: Option<String>,
    pub currency: Option<String>,
    /// The zone the customer's billing days started in when the event happened; UTC in an event
    /// recorded before customers had one.
    #[serde(default)]
    #[from(timezone_history, ~.zone_at(common_clock::now()))]
    pub timezone: common_domain::timezone::Timezone,
    pub billing_address: Option<Address>,
    pub shipping_address: Option<ShippingAddress>,
    pub vat_number: Option<String>,
    pub conn_meta: Option<ConnectionMeta>,
    #[serde(default)]
    pub custom_properties: serde_json::Value,
    /// On `customer.updated`: the previous value of each custom property the change replaced.
    #[ghost({None})]
    pub previous_custom_properties: Option<serde_json::Map<String, serde_json::Value>>,
}

/// The previous value of each custom property that differs between `before` and `after`
/// (`null` where it was unset); `None` when none changed.
pub fn replaced_custom_properties(
    before: &serde_json::Value,
    after: &serde_json::Value,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let empty = serde_json::Map::new();
    let before = before.as_object().unwrap_or(&empty);
    let after = after.as_object().unwrap_or(&empty);
    let replaced: serde_json::Map<_, _> = before
        .keys()
        .chain(after.keys())
        .filter(|key| before.get(*key) != after.get(*key))
        .map(|key| {
            let previous = before.get(key).cloned().unwrap_or(serde_json::Value::Null);
            (key.clone(), previous)
        })
        .collect();
    (!replaced.is_empty()).then_some(replaced)
}

impl CustomerEvent {
    pub fn get_pennylane_id(&self, connector_id: ConnectorId) -> Option<i64> {
        self.conn_meta
            .as_ref()
            .and_then(|meta| meta.get_pennylane_id(connector_id))
    }
}

// TODO golden tests
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, o2o)]
#[map_owned(BillableMetric)]
#[ghosts(archived_at: None, updated_at: None, filters: None, usage_scope: {crate::UsageScope::default()}, rated_dimensions: {Vec::new()}, attributed_to_type_id: None, attribution_property: None)]
pub struct BillableMetricEvent {
    #[ghost(EventId::new())]
    pub id: EventId,
    #[map(id)]
    pub metric_id: BillableMetricId,
    pub tenant_id: TenantId,
    pub name: String,
    pub description: Option<String>,
    pub code: String,
    /// API v2's code of the metric; empty in an event recorded before metrics had one.
    #[serde(default)]
    pub catalog_code: String,
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    pub unit_conversion_rounding: Option<UnitConversionRoundingEnum>,
    pub segmentation_matrix: Option<SegmentationMatrix>,
    pub usage_group_key: Option<String>,
    pub usage_breakdown_key: Option<String>,
    pub unit_singular: Option<String>,
    pub unit_plural: Option<String>,
    #[serde(default)]
    pub measure: crate::billable_metrics::Measure,
    pub created_at: NaiveDateTime,
    pub product_family_id: ProductFamilyId,
    pub product_id: Option<ProductId>,
}

/// Discriminates what changed on a `subscription.updated` webhook so integrators can
/// route without diffing. Terminal cancellation/abort is a `subscription.cancelled`
/// event instead; `Paused`/`Completed` ride on `updated` with the matching `status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Display)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionUpdateType {
    Activated,
    TrialEnded,
    BillingConfigurationUpdated,
    PlanChanged,
    Amended,
    UnitsChanged,
    Paused,
    CancellationScheduled,
    /// Its running trial was extended or ended early (R-153).
    TrialChanged,
}

/// What created a subscription, set on `subscription.created` when it was not asked for it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionOrigin {
    /// Customers with no plan, started in bulk on their product line's free sign-up plan.
    SignupPlanBackfill,
    /// A customer whose subscription was cancelled, returned to the product line's free sign-up
    /// plan (its journey's `returns_cancelled`).
    CancelledReturn,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, o2o)]
#[from_owned(Subscription)]
pub struct SubscriptionEvent {
    #[map(EventId::new())]
    pub id: EventId,
    #[map(id)]
    pub subscription_id: SubscriptionId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub customer_alias: Option<String>,
    pub customer_name: String,
    pub billing_day_anchor: u16,
    pub currency: String,
    /// Absent from events written before ADR-0028.
    #[serde(default)]
    pub currency_provisional: bool,
    pub trial_duration: Option<u32>,
    pub start_date: NaiveDate,
    pub end_date: Option<NaiveDate>,
    pub billing_start_date: Option<NaiveDate>,
    pub plan_id: PlanId,
    pub plan_name: String,
    pub plan_version_id: PlanVersionId,
    pub version: u32,
    pub created_at: NaiveDateTime,
    pub net_terms: u32,
    pub invoice_memo: Option<String>,
    pub activated_at: Option<NaiveDateTime>,
    pub mrr_cents: u64,
    pub period: BillingPeriodEnum,
    pub status: SubscriptionStatusEnum,
    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub purchase_order: Option<String>,
    /// Set on `subscription.updated`; identifies which mutation fired the event.
    #[ghost({None})]
    pub change_type: Option<SubscriptionUpdateType>,
    /// Set on `subscription.cancelled` when a reason was supplied at cancellation.
    #[ghost({None})]
    pub cancellation_reason: Option<String>,
    #[ghost({None})]
    #[serde(default)]
    pub origin: Option<SubscriptionOrigin>,
    #[serde(default)]
    pub custom_properties: serde_json::Value,
    /// On `subscription.updated`: the previous value of each custom property the change replaced.
    #[ghost({None})]
    pub previous_custom_properties: Option<serde_json::Map<String, serde_json::Value>>,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, o2o)]
#[from_ref(Invoice)]
pub struct InvoiceEvent {
    #[map(EventId::new())]
    pub id: EventId,
    #[map(@.id)]
    pub invoice_id: InvoiceId,
    /// `None` while the invoice is a draft — the number is assigned at finalization.
    /// A Closed invoice (empty recurring period) is never numbered either, so it must
    /// also report `None` rather than the "draft" placeholder its row still carries.
    #[serde(default)]
    #[map(match @.status {
        InvoiceStatusEnum::Draft | InvoiceStatusEnum::Closed => None,
        _ => Some(@.invoice_number.clone()),
    })]
    pub invoice_number: Option<String>,
    #[map(@.status.clone())]
    pub status: InvoiceStatusEnum,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub subscription_id: Option<SubscriptionId>,
    pub plan_version_id: Option<PlanVersionId>,
    #[map(@.currency.clone())]
    pub currency: String,
    pub tax_amount: i64,
    pub total: i64,
    #[map(@.created_at.clone())]
    pub created_at: NaiveDateTime,
    #[map(@.conn_meta.clone())]
    pub conn_meta: Option<ConnectionMeta>,
    pub amount_due: i64,
    pub finalized_at: Option<NaiveDateTime>,
    pub parent_invoice_id: Option<InvoiceId>,
    /// Set on a child draft merged into a consolidated invoice; references that parent.
    pub consolidated_into_invoice_id: Option<InvoiceId>,
    #[serde(default)]
    #[map(@.custom_properties.clone())]
    pub custom_properties: serde_json::Value,
    /// Set on `invoice.paid` when credit notes, not a payment, settled it (see
    /// `Invoice::settled_by_credit_notes`).
    #[serde(default)]
    #[ghost({false})]
    pub settled_by_credit_notes: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoicePdfGeneratedEvent {
    pub id: EventId,
    pub invoice_id: InvoiceId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub pdf_id: StoredDocumentId,
    /// The structured e-invoice stored beside the PDF, when one was produced.
    #[serde(default)]
    pub xml_id: Option<StoredDocumentId>,
    /// `None` when the entity had not opted in; `Failed` carries its reasons in the report.
    #[serde(default)]
    pub einvoicing_status: Option<EInvoicingStatus>,
    #[serde(default)]
    pub einvoicing_report: Option<EInvoicingReport>,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, o2o)]
#[from_ref(CreditNote)]
pub struct CreditNoteEvent {
    #[map(EventId::new())]
    pub id: EventId,
    #[map(@.id)]
    pub credit_note_id: CreditNoteId,
    /// `None` while the credit note is a draft — the number is assigned at finalization.
    #[serde(default)]
    #[map(match @.status {
        CreditNoteStatus::Draft => None,
        _ => Some(@.credit_note_number.clone()),
    })]
    pub credit_note_number: Option<String>,
    #[map(@.status.clone())]
    pub status: CreditNoteStatus,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub invoice_id: InvoiceId,
    /// Number of the invoice being credited, snapshotted when the credit note was created.
    /// `None` only on messages queued before this field existed.
    #[serde(default)]
    #[map(Some(@.invoice_number.clone()))]
    pub invoice_number: Option<String>,
    pub subscription_id: Option<SubscriptionId>,
    pub plan_version_id: Option<PlanVersionId>,
    #[map(@.currency.clone())]
    pub currency: String,
    pub subtotal: i64,
    pub tax_amount: i64,
    pub total: i64,
    pub refunded_amount_cents: i64,
    pub credited_amount_cents: i64,
    #[serde(default)]
    #[map(@.line_items.clone())]
    pub line_items: Vec<LineItem>,
    #[serde(default)]
    #[map(@.tax_breakdown.clone())]
    pub tax_breakdown: Vec<TaxBreakdownItem>,
    #[serde(default)]
    #[map(@.reason.clone())]
    pub reason: Option<String>,
    #[serde(default)]
    #[map(@.memo.clone())]
    pub memo: Option<String>,
    #[map(@.created_at.clone())]
    pub created_at: NaiveDateTime,
    #[map(@.conn_meta.clone())]
    pub conn_meta: Option<ConnectionMeta>,
    #[serde(default)]
    #[map(@.custom_properties.clone())]
    pub custom_properties: serde_json::Value,
    pub finalized_at: Option<NaiveDateTime>,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, o2o)]
#[map_owned(PaymentTransaction)]
// next_action is transient and the pending hosted-intent marker is internal
// bookkeeping — neither is carried on the persisted event.
#[ghosts(next_action: {None}, pending_provider_intent_id: {None}, pending_connection_id: {None}, reversal_reason: {None})]
pub struct PaymentTransactionEvent {
    #[ghost(EventId::new())]
    pub id: EventId,
    #[map(id)]
    pub payment_transaction_id: PaymentTransactionId,
    pub tenant_id: TenantId,
    pub invoice_id: Option<InvoiceId>,
    pub checkout_session_id: Option<CheckoutSessionId>,
    pub provider_transaction_id: Option<String>,
    pub processed_at: Option<NaiveDateTime>,
    pub refunded_at: Option<NaiveDateTime>,
    pub amount: i64,
    pub currency: String,
    pub payment_method_id: Option<CustomerPaymentMethodId>,
    pub status: PaymentStatusEnum,
    pub payment_type: PaymentTypeEnum,
    pub error_type: Option<String>,
    pub receipt_pdf_id: Option<StoredDocumentId>,
    pub pending_plan_version_id: Option<PlanVersionId>,
    // Default so events serialized before this field existed still decode
    // (in-flight queue messages across a deploy).
    #[serde(default)]
    pub amount_refunded: i64,
    #[serde(default)]
    pub amount_reversed: i64,
    #[serde(default)]
    pub reversal_kind: Option<ReversalKind>,
    #[serde(default)]
    pub amount_disputed: i64,
    #[serde(default)]
    pub amount_reversed_excess: i64,
    #[serde(default)]
    pub parent_transaction_id: Option<PaymentTransactionId>,
    #[serde(default)]
    pub credit_note_id: Option<CreditNoteId>,
    #[serde(default)]
    pub refund_mode: Option<RefundMode>,
    #[serde(default)]
    pub decline_kind: Option<DeclineKind>,
    /// This save is the one that settled the payment. A later save of the settled payment (a
    /// partial refund or reversal) leaves it false.
    #[serde(default)]
    #[ghost({false})]
    pub settled_now: bool,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize, o2o)]
#[from_owned(Quote)]
pub struct QuoteAcceptedEvent {
    #[map(EventId::new())]
    pub id: EventId,
    #[map(id)]
    pub quote_id: QuoteId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub create_subscription_on_acceptance: bool,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckoutPaymentKeptAsCreditEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub checkout_session_id: CheckoutSessionId,
    pub payment_transaction_id: PaymentTransactionId,
    pub plan_version_id: Option<PlanVersionId>,
    pub resource_id: Option<ResourceId>,
    /// In the currency's minor units.
    pub amount: i64,
    pub currency: String,
    /// Why the subscription or the plan change did not go through.
    pub reason: String,
}

impl CheckoutPaymentKeptAsCreditEvent {
    pub const ROUTING_KEY: &'static str = "checkout.payment_kept_as_credit";
}

/// A quote sent, declined, cancelled, expired, or whose conversion failed; `reason`: the
/// decline's or cancellation's, or why the conversion failed.
#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteStatusEvent {
    pub id: EventId,
    pub quote_id: QuoteId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub reason: Option<String>,
}

impl QuoteStatusEvent {
    pub fn new(
        quote_id: QuoteId,
        tenant_id: TenantId,
        customer_id: CustomerId,
        reason: Option<String>,
    ) -> Self {
        Self {
            id: EventId::new(),
            quote_id,
            tenant_id,
            customer_id,
            reason,
        }
    }
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteConvertedEvent {
    pub id: EventId,
    pub quote_id: QuoteId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    /// What of the signed quote the conversion could not keep, as operators read it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adjustments: Vec<String>,
}

impl QuoteConvertedEvent {
    pub fn new(
        quote_id: QuoteId,
        tenant_id: TenantId,
        customer_id: CustomerId,
        subscription_id: SubscriptionId,
    ) -> Self {
        Self {
            id: EventId::new(),
            quote_id,
            tenant_id,
            customer_id,
            subscription_id,
            adjustments: vec![],
        }
    }

    pub fn with_adjustments(mut self, adjustments: Vec<String>) -> Self {
        self.adjustments = adjustments;
        self
    }
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanEvent {
    pub id: EventId,
    pub plan_id: PlanId,
    pub plan_version_id: PlanVersionId,
    pub tenant_id: TenantId,
    pub name: String,
    pub description: Option<String>,
    pub plan_type: PlanTypeEnum,
    pub status: PlanStatusEnum,
    pub currency: String,
    pub version: i32,
    pub created_at: NaiveDateTime,
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductEvent {
    pub id: EventId,
    pub product_id: ProductId,
    pub tenant_id: TenantId,
    pub name: String,
    pub description: Option<String>,
    /// As REST v1 shows the product: its charges' single fee type, else its retained one.
    #[serde(default)]
    pub fee_type: Option<FeeTypeEnum>,
    pub product_family_id: ProductFamilyId,
    pub created_at: NaiveDateTime,
}

impl ProductEvent {
    pub fn new(
        product_id: ProductId,
        tenant_id: TenantId,
        name: String,
        description: Option<String>,
        fee_type: Option<FeeTypeEnum>,
        product_family_id: ProductFamilyId,
        created_at: NaiveDateTime,
    ) -> Self {
        Self {
            id: EventId::new(),
            product_id,
            tenant_id,
            name,
            description,
            fee_type,
            product_family_id,
            created_at,
        }
    }
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CouponEvent {
    pub id: EventId,
    pub coupon_id: CouponId,
    pub tenant_id: TenantId,
    pub code: String,
    pub description: String,
    /// `None`: a code giving an offer, unknown to API v1 (sends it no event).
    #[serde(default)]
    pub discount: Option<CouponDiscount>,
    pub expires_at: Option<NaiveDateTime>,
    pub redemption_limit: Option<i32>,
    pub recurring_value: Option<i32>,
    /// Absent from events stored before coupons lasted months.
    #[serde(default)]
    pub duration_months: Option<i32>,
    pub reusable: bool,
    pub disabled: bool,
    pub created_at: NaiveDateTime,
}

impl From<crate::coupons::Coupon> for CouponEvent {
    fn from(c: crate::coupons::Coupon) -> Self {
        Self {
            id: EventId::new(),
            coupon_id: c.id,
            tenant_id: c.tenant_id,
            code: c.code,
            description: c.description,
            discount: c.discount,
            expires_at: c.expires_at,
            redemption_limit: c.redemption_limit,
            recurring_value: c.recurring_value,
            duration_months: c.duration_months,
            reusable: c.reusable,
            disabled: c.disabled,
            created_at: c.created_at,
        }
    }
}

#[skip_serializing_none]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddOnEvent {
    pub id: EventId,
    pub add_on_id: AddOnId,
    pub tenant_id: TenantId,
    pub name: String,
    pub description: Option<String>,
    pub product_id: ProductId,
    pub price_id: PriceId,
    pub fee_type: Option<FeeTypeEnum>,
    pub self_serviceable: bool,
    pub max_instances_per_subscription: Option<i32>,
    pub created_at: NaiveDateTime,
}

impl From<crate::add_ons::AddOn> for AddOnEvent {
    fn from(a: crate::add_ons::AddOn) -> Self {
        Self {
            id: EventId::new(),
            add_on_id: a.id,
            tenant_id: a.tenant_id,
            name: a.name,
            description: a.description,
            product_id: a.product_id,
            price_id: a.price_id,
            fee_type: a.fee_type,
            self_serviceable: a.self_serviceable,
            max_instances_per_subscription: a.max_instances_per_subscription,
            created_at: a.created_at,
        }
    }
}

impl PlanEvent {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        plan_id: PlanId,
        plan_version_id: PlanVersionId,
        tenant_id: TenantId,
        name: String,
        description: Option<String>,
        plan_type: PlanTypeEnum,
        status: PlanStatusEnum,
        currency: String,
        version: i32,
        created_at: NaiveDateTime,
    ) -> Self {
        Self {
            id: EventId::new(),
            plan_id,
            plan_version_id,
            tenant_id,
            name,
            description,
            plan_type,
            status,
            currency,
            version,
            created_at,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct OutboxPgmqHeaders {
    pub event_type: EventType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workflow_origin: Vec<crate::workflow_origin::OriginLink>,
}

json_value_serde!(OutboxPgmqHeaders);

impl TryInto<OutboxPgmqHeaders> for &common_domain::pgmq::Headers {
    type Error = StoreErrorReport;
    fn try_into(self) -> Result<OutboxPgmqHeaders, Self::Error> {
        let headers = &self.0;
        headers.try_into()
    }
}

impl TryInto<OutboxEvent> for PgmqMessage {
    type Error = StoreErrorReport;
    fn try_into(self) -> Result<OutboxEvent, Self::Error> {
        let payload = self
            .message
            .ok_or(StoreError::ValueNotFound("Pgmq message".to_string()))?
            .0;

        payload.try_into()
    }
}

impl TryInto<OutboxEvent> for &PgmqMessage {
    type Error = StoreErrorReport;
    fn try_into(self) -> Result<OutboxEvent, Self::Error> {
        let payload = &self
            .message
            .as_ref()
            .ok_or(StoreError::ValueNotFound("Pgmq message".to_string()))?
            .0;

        payload.try_into()
    }
}

impl TryInto<common_domain::pgmq::Headers> for OutboxEvent {
    type Error = StoreErrorReport;
    fn try_into(self) -> Result<common_domain::pgmq::Headers, Self::Error> {
        let headers = OutboxPgmqHeaders {
            event_type: self.event_type(),
            workflow_origin: crate::workflow_origin::current(),
        };

        Ok(common_domain::pgmq::Headers(headers.try_into()?))
    }
}

impl OutboxEvent {
    /// Topic routing key used when publishing this event via pgmq `send_topic`.
    pub fn routing_key(&self) -> &'static str {
        self.event_type().routing_key()
    }
}

impl OutboxEvent {
    /// Documents which events come from a writer of live-credit inputs. The bumps themselves are
    /// explicit calls at each writer (`credit_inputs::bump_customer`, `transaction_bumping_tenant`).
    pub fn affects_credit_inputs(&self) -> bool {
        self.event_type().affects_credit_inputs()
    }
}

impl EventType {
    pub fn affects_credit_inputs(&self) -> bool {
        match self {
            EventType::CustomerUpdated
            | EventType::InvoiceCreated
            | EventType::InvoiceFinalized
            | EventType::InvoiceVoided
            | EventType::InvoiceClosed
            | EventType::InvoiceConsolidated
            | EventType::InvoiceDeleted
            | EventType::CreditNoteFinalized
            | EventType::CreditNoteVoided
            | EventType::SubscriptionCreated
            | EventType::SubscriptionUpdated
            | EventType::SubscriptionCancelled
            | EventType::SubscriptionEnded
            | EventType::PlanPublished
            | EventType::ProductUpdated
            | EventType::BillableMetricUpdated
            | EventType::BillableMetricArchived
            | EventType::CouponUpdated
            | EventType::AddOnUpdated
            | EventType::WalletAutoTopUpConsentChanged => true,
            EventType::CustomerCreated
            | EventType::BillableMetricCreated
            | EventType::InvoicePaid
            | EventType::InvoiceMarkedUncollectible
            | EventType::InvoiceAccountingPdfGenerated
            | EventType::CreditNoteCreated
            | EventType::PaymentTransactionReceived
            | EventType::RefundIssued
            | EventType::RefundSettled
            | EventType::RefundFailed
            | EventType::PaymentReversed
            | EventType::PaymentReinstated
            | EventType::QuoteAccepted
            | EventType::QuoteConverted
            | EventType::QuoteSent
            | EventType::QuoteDeclined
            | EventType::QuoteCancelled
            | EventType::QuoteExpired
            | EventType::QuoteConversionFailed
            | EventType::PlanCreated
            | EventType::PlanArchived
            | EventType::ProductCreated
            | EventType::ProductArchived
            | EventType::CouponCreated
            | EventType::CouponArchived
            | EventType::AddOnCreated
            | EventType::AddOnArchived
            | EventType::WalletFunded
            | EventType::WalletDebited
            | EventType::CreditGrantExpired
            | EventType::CreditGrantUpdated
            | EventType::WalletBalanceLow
            | EventType::WalletCreditUnrecovered
            | EventType::WalletCreditRecovered
            | EventType::WalletAutoTopUpFailed
            | EventType::WalletAutoTopUpSuspended
            | EventType::WalletDepleted
            | EventType::WalletRecovered
            | EventType::WalletAutoTopUpCapReached
            | EventType::EntitlementUsageThresholdReached
            | EventType::EntitlementLimitReached
            | EventType::SpendLimitThresholdReached
            | EventType::SpendLimitReached
            | EventType::SpendLimitCleared
            | EventType::EntitlementTooManyGroups
            | EventType::RetentionSessionCompleted
            | EventType::RetentionContactRequested
            | EventType::FeatureRequestCreated
            | EventType::FeatureRequestResolved
            | EventType::SqlScheduledRunCompleted
            | EventType::AlertTriggered
            | EventType::CustomerMilestoneReached
            | EventType::CustomerActivated
            | EventType::CustomerActivationStalled
            | EventType::WorkflowRunStarted
            | EventType::WorkflowRunSucceeded
            | EventType::WorkflowRunFailed
            | EventType::CustomerSignalRaised
            | EventType::CustomerSignalEscalated
            | EventType::CustomerSignalResolved
            | EventType::SubscriptionRenewalUpcoming
            | EventType::InvoiceFinalizeFailed
            | EventType::EntitlementOverrideEndingSoon
            | EventType::EntitlementOverrideEnded
            | EventType::SubscriptionTrialEndingSoon
            | EventType::SubscriptionTrialEnded
            | EventType::OfferApplied
            | EventType::OfferGrantEnded => false,
            EventType::SubscriptionPriceChangeScheduled
            | EventType::SubscriptionPriceChangeApplied
            | EventType::SubscriptionPriceChangeWithdrawn => false,
            EventType::CheckoutPaymentKeptAsCredit => false,
        }
    }
}

impl EventType {
    /// Topic routing key for pgmq `send_topic`, `entity.event`. Exhaustive so a new
    /// event variant fails to compile until it declares one. Keys are a stable public
    /// contract (consumer bindings match on them) — rename with care.
    pub fn routing_key(&self) -> &'static str {
        match self {
            EventType::CustomerCreated => "customer.created",
            EventType::CustomerUpdated => "customer.updated",
            EventType::SubscriptionCreated => "subscription.created",
            EventType::SubscriptionUpdated => "subscription.updated",
            EventType::SubscriptionCancelled => "subscription.cancelled",
            EventType::SubscriptionEnded => "subscription.ended",
            EventType::InvoiceCreated => "invoice.created",
            EventType::InvoiceFinalized => "invoice.finalized",
            EventType::InvoicePaid => "invoice.paid",
            EventType::InvoiceVoided => "invoice.voided",
            EventType::InvoiceClosed => "invoice.closed",
            EventType::InvoiceMarkedUncollectible => "invoice.marked_uncollectible",
            EventType::InvoiceConsolidated => "invoice.consolidated",
            EventType::InvoiceDeleted => "invoice.deleted",
            EventType::InvoiceAccountingPdfGenerated => "invoice.accounting_pdf_generated",
            EventType::CreditNoteCreated => "credit_note.created",
            EventType::CreditNoteFinalized => "credit_note.finalized",
            EventType::CreditNoteVoided => "credit_note.voided",
            EventType::PaymentTransactionReceived => "payment.transaction_received",
            EventType::RefundIssued => "refund.issued",
            EventType::RefundSettled => "refund.settled",
            EventType::RefundFailed => "refund.failed",
            EventType::PaymentReversed => "payment.reversed",
            EventType::PaymentReinstated => "payment.reinstated",
            EventType::QuoteAccepted => "quote.accepted",
            EventType::QuoteConverted => "quote.converted",
            EventType::QuoteSent => "quote.sent",
            EventType::QuoteDeclined => "quote.declined",
            EventType::QuoteCancelled => "quote.cancelled",
            EventType::QuoteExpired => "quote.expired",
            EventType::QuoteConversionFailed => "quote.conversion_failed",
            EventType::PlanCreated => "plan.created",
            EventType::PlanPublished => "plan.published",
            EventType::PlanArchived => "plan.archived",
            EventType::ProductCreated => "product.created",
            EventType::ProductUpdated => "product.updated",
            EventType::ProductArchived => "product.archived",
            EventType::BillableMetricCreated => "billable_metric.created",
            EventType::BillableMetricUpdated => "billable_metric.updated",
            EventType::BillableMetricArchived => "billable_metric.archived",
            EventType::CouponCreated => "coupon.created",
            EventType::CouponUpdated => "coupon.updated",
            EventType::CouponArchived => "coupon.archived",
            EventType::AddOnCreated => "add_on.created",
            EventType::AddOnUpdated => "add_on.updated",
            EventType::AddOnArchived => "add_on.archived",
            EventType::WalletFunded => WalletFundedEvent::ROUTING_KEY,
            EventType::WalletDebited => WalletDebitedEvent::ROUTING_KEY,
            EventType::CreditGrantExpired => CreditGrantExpiredEvent::ROUTING_KEY,
            EventType::CreditGrantUpdated => CreditGrantUpdatedEvent::ROUTING_KEY,
            EventType::WalletBalanceLow => WalletBalanceLowEvent::ROUTING_KEY,
            EventType::WalletCreditUnrecovered => WalletCreditUnrecoveredEvent::ROUTING_KEY,
            EventType::WalletCreditRecovered => WalletCreditRecoveredEvent::ROUTING_KEY,
            EventType::WalletAutoTopUpFailed => WalletAutoTopUpEvent::FAILED_ROUTING_KEY,
            EventType::WalletAutoTopUpSuspended => WalletAutoTopUpEvent::SUSPENDED_ROUTING_KEY,
            EventType::WalletAutoTopUpConsentChanged => {
                WalletAutoTopUpConsentChangedEvent::ROUTING_KEY
            }
            EventType::WalletDepleted => WalletDepletedEvent::ROUTING_KEY,
            EventType::WalletRecovered => WalletRecoveredEvent::ROUTING_KEY,
            EventType::WalletAutoTopUpCapReached => WalletAutoTopUpCapReachedEvent::ROUTING_KEY,
            EventType::EntitlementUsageThresholdReached => {
                EntitlementAlertEvent::THRESHOLD_ROUTING_KEY
            }
            EventType::EntitlementLimitReached => EntitlementAlertEvent::LIMIT_ROUTING_KEY,
            EventType::SpendLimitThresholdReached => SpendLimitAlertEvent::THRESHOLD_ROUTING_KEY,
            EventType::SpendLimitReached => SpendLimitAlertEvent::REACHED_ROUTING_KEY,
            EventType::SpendLimitCleared => SpendLimitAlertEvent::CLEARED_ROUTING_KEY,
            EventType::EntitlementTooManyGroups => TooManyGroupsEvent::ENTITLEMENT_ROUTING_KEY,
            EventType::RetentionSessionCompleted => RetentionSessionEvent::ROUTING_KEY,
            EventType::RetentionContactRequested => RetentionContactRequestedEvent::ROUTING_KEY,
            EventType::FeatureRequestCreated => FeatureRequestEvent::CREATED_ROUTING_KEY,
            EventType::FeatureRequestResolved => FeatureRequestEvent::RESOLVED_ROUTING_KEY,
            EventType::SqlScheduledRunCompleted => SqlScheduledRunEvent::ROUTING_KEY,
            EventType::AlertTriggered => AlertTriggeredEvent::ROUTING_KEY,
            EventType::CustomerMilestoneReached => CustomerMilestoneReachedEvent::ROUTING_KEY,
            EventType::CustomerActivated => CustomerActivatedEvent::ROUTING_KEY,
            EventType::CustomerActivationStalled => CustomerActivationStalledEvent::ROUTING_KEY,
            EventType::WorkflowRunStarted => WorkflowRunEvent::STARTED_ROUTING_KEY,
            EventType::WorkflowRunSucceeded => WorkflowRunEvent::SUCCEEDED_ROUTING_KEY,
            EventType::WorkflowRunFailed => WorkflowRunEvent::FAILED_ROUTING_KEY,
            EventType::CustomerSignalRaised => CustomerSignalEvent::RAISED_ROUTING_KEY,
            EventType::CustomerSignalEscalated => CustomerSignalEvent::ESCALATED_ROUTING_KEY,
            EventType::CustomerSignalResolved => CustomerSignalEvent::RESOLVED_ROUTING_KEY,
            EventType::CheckoutPaymentKeptAsCredit => CheckoutPaymentKeptAsCreditEvent::ROUTING_KEY,
            EventType::SubscriptionRenewalUpcoming => RenewalUpcomingEvent::ROUTING_KEY,
            EventType::InvoiceFinalizeFailed => InvoiceFinalizeFailedEvent::ROUTING_KEY,
            EventType::EntitlementOverrideEndingSoon => {
                OverrideEndingEvent::ENDING_SOON_ROUTING_KEY
            }
            EventType::EntitlementOverrideEnded => OverrideEndingEvent::ENDED_ROUTING_KEY,
            EventType::SubscriptionTrialEndingSoon => TrialEndingEvent::ROUTING_KEY,
            EventType::SubscriptionTrialEnded => TrialEndedEvent::ROUTING_KEY,
            EventType::OfferApplied => OfferAppliedEvent::ROUTING_KEY,
            EventType::OfferGrantEnded => OfferGrantEndedEvent::ROUTING_KEY,
            EventType::SubscriptionPriceChangeScheduled => PriceChangeEvent::SCHEDULED_ROUTING_KEY,
            EventType::SubscriptionPriceChangeApplied => PriceChangeEvent::APPLIED_ROUTING_KEY,
            EventType::SubscriptionPriceChangeWithdrawn => PriceChangeEvent::WITHDRAWN_ROUTING_KEY,
        }
    }
}

impl TryInto<PgmqMessageRowNew> for OutboxEvent {
    type Error = StoreErrorReport;

    fn try_into(self) -> Result<PgmqMessageRowNew, Self::Error> {
        let message = Some(common_domain::pgmq::Message(self.payload_json()?));
        let headers = Some(self.try_into()?);
        Ok(PgmqMessageRowNew { message, headers })
    }
}

impl TryInto<PgmqMessageNew> for OutboxEvent {
    type Error = StoreErrorReport;

    fn try_into(self) -> Result<PgmqMessageNew, Self::Error> {
        let tenant_id = Some(self.tenant_id());
        let message = Some(common_domain::pgmq::Message(self.payload_json()?));
        let headers = Some(self.try_into()?);
        Ok(PgmqMessageNew {
            message,
            headers,
            tenant_id,
        })
    }
}

#[cfg(test)]
mod credit_inputs_tests {
    use super::EventType;
    use strum::IntoEnumIterator;

    // Every event, with whether its writer changes a live-credit input and why. A new event fails
    // here until it is decided.
    const DECISIONS: &[(EventType, bool, &str)] = &[
        (
            EventType::CustomerCreated,
            false,
            "a new customer has no cached inputs; its first input writer bumps",
        ),
        (
            EventType::CustomerUpdated,
            true,
            "billing, tax and currency data of the customer",
        ),
        (
            EventType::BillableMetricCreated,
            false,
            "unreferenced until a price uses it",
        ),
        (EventType::InvoiceCreated, true, "the draft set (rev 6 4.2)"),
        (
            EventType::InvoiceFinalized,
            true,
            "invoiced spend and the draft set",
        ),
        (
            EventType::InvoicePaid,
            false,
            "payment status prices nothing; a payment's side effects (activation, funding) bump or record ledger at their own writer",
        ),
        (EventType::InvoiceVoided, true, "invoiced spend"),
        (EventType::InvoiceClosed, true, "the draft set (rev 6 4.2)"),
        (
            EventType::InvoiceMarkedUncollectible,
            false,
            "an uncollectible invoice is still issued: its spend is unchanged",
        ),
        (EventType::InvoiceConsolidated, true, "the draft set"),
        (EventType::InvoiceDeleted, true, "the draft set"),
        (
            EventType::InvoiceAccountingPdfGenerated,
            false,
            "a document render",
        ),
        (
            EventType::CreditNoteCreated,
            false,
            "a draft note changes no spend",
        ),
        (EventType::CreditNoteFinalized, true, "invoiced spend"),
        (EventType::CreditNoteVoided, true, "invoiced spend"),
        (
            EventType::SubscriptionCreated,
            true,
            "plan, phases and components",
        ),
        (
            EventType::SubscriptionUpdated,
            true,
            "plan, phases and components",
        ),
        (
            EventType::SubscriptionCancelled,
            true,
            "phases and period end",
        ),
        (EventType::SubscriptionEnded, true, "phases and period end"),
        (
            EventType::PaymentTransactionReceived,
            false,
            "money movement: ledger effects write the ledger feed row",
        ),
        (EventType::RefundIssued, false, "money movement"),
        (EventType::RefundSettled, false, "money movement"),
        (EventType::RefundFailed, false, "money movement"),
        (EventType::PaymentReversed, false, "money movement"),
        (EventType::PaymentReinstated, false, "money movement"),
        (
            EventType::QuoteAccepted,
            false,
            "no subscription exists yet",
        ),
        (
            EventType::QuoteConverted,
            false,
            "the conversion's subscription insert bumps the customer, in the same transaction",
        ),
        (EventType::QuoteSent, false, "no subscription exists yet"),
        (
            EventType::QuoteDeclined,
            false,
            "no subscription exists yet",
        ),
        (
            EventType::QuoteCancelled,
            false,
            "no subscription exists yet",
        ),
        (EventType::QuoteExpired, false, "no subscription exists yet"),
        (
            EventType::QuoteConversionFailed,
            false,
            "no subscription was created",
        ),
        (EventType::PlanCreated, false, "no subscriber yet"),
        (
            EventType::PlanPublished,
            true,
            "the active version a trialing subscription's effective plan reads",
        ),
        (
            EventType::PlanArchived,
            false,
            "existing subscriptions keep their version",
        ),
        (
            EventType::ProductCreated,
            false,
            "unreferenced until a component uses it",
        ),
        (
            EventType::ProductUpdated,
            true,
            "fee structure and tax category of live components",
        ),
        (
            EventType::ProductArchived,
            false,
            "existing components keep pricing",
        ),
        (
            EventType::BillableMetricUpdated,
            true,
            "segmentation, filters and unit conversion",
        ),
        (
            EventType::BillableMetricArchived,
            true,
            "metric definition change (rev 6 14)",
        ),
        (
            EventType::CouponCreated,
            false,
            "unreferenced until applied",
        ),
        (
            EventType::CouponUpdated,
            true,
            "the discount of applied coupons",
        ),
        (
            EventType::CouponArchived,
            false,
            "only checked at redemption",
        ),
        (
            EventType::AddOnCreated,
            false,
            "unreferenced until attached",
        ),
        (
            EventType::AddOnUpdated,
            true,
            "max instances read by entitlement resolution",
        ),
        (
            EventType::AddOnArchived,
            false,
            "attached add-ons keep their snapshot",
        ),
        (EventType::WalletFunded, false, "ledger"),
        (EventType::WalletDebited, false, "ledger"),
        (EventType::CreditGrantExpired, false, "ledger"),
        (
            EventType::CreditGrantUpdated,
            false,
            "ledger: a pending grant dated again",
        ),
        (EventType::WalletBalanceLow, false, "evaluator reaction"),
        (EventType::WalletCreditUnrecovered, false, "ledger"),
        (EventType::WalletCreditRecovered, false, "ledger"),
        (
            EventType::WalletAutoTopUpFailed,
            false,
            "top-up runtime feed row",
        ),
        (
            EventType::WalletAutoTopUpSuspended,
            false,
            "top-up runtime feed row",
        ),
        (
            EventType::WalletAutoTopUpConsentChanged,
            true,
            "auto top-up configuration",
        ),
        (EventType::WalletDepleted, false, "evaluator reaction"),
        (EventType::WalletRecovered, false, "evaluator reaction"),
        (
            EventType::WalletAutoTopUpCapReached,
            false,
            "evaluator reaction",
        ),
        (
            EventType::EntitlementUsageThresholdReached,
            false,
            "evaluator reaction",
        ),
        (
            EventType::EntitlementLimitReached,
            false,
            "evaluator reaction",
        ),
        (
            EventType::SpendLimitThresholdReached,
            false,
            "evaluator reaction",
        ),
        (EventType::SpendLimitReached, false, "evaluator reaction"),
        (EventType::SpendLimitCleared, false, "evaluator reaction"),
        (
            EventType::EntitlementTooManyGroups,
            false,
            "evaluator reaction",
        ),
        (
            EventType::RetentionSessionCompleted,
            false,
            "the offer's own subscription event carries any change",
        ),
        (
            EventType::RetentionContactRequested,
            false,
            "a notice: the subscription is kept unchanged",
        ),
        (
            EventType::FeatureRequestCreated,
            false,
            "a notice: nothing is granted yet",
        ),
        (
            EventType::FeatureRequestResolved,
            false,
            "the overrides it grants bump the inputs themselves",
        ),
        (
            EventType::SqlScheduledRunCompleted,
            false,
            "a read of the billing data changes nothing",
        ),
        (
            EventType::AlertTriggered,
            false,
            "a reading of the billing data changes nothing",
        ),
        (
            EventType::CustomerMilestoneReached,
            false,
            "a reading of the billing data changes nothing",
        ),
        (
            EventType::CustomerActivated,
            false,
            "a reading of the billing data changes nothing",
        ),
        (
            EventType::CustomerActivationStalled,
            false,
            "a reading of the billing data changes nothing",
        ),
        (
            EventType::CheckoutPaymentKeptAsCredit,
            false,
            "money movement: the credit grant writes the ledger feed row",
        ),
        (
            EventType::SubscriptionRenewalUpcoming,
            false,
            "a notice, changing nothing",
        ),
        (
            EventType::InvoiceFinalizeFailed,
            false,
            "a notice: the draft is unchanged",
        ),
        (
            EventType::EntitlementOverrideEndingSoon,
            false,
            "override notice",
        ),
        (
            EventType::EntitlementOverrideEnded,
            false,
            "override notice",
        ),
        (
            EventType::SubscriptionTrialEndingSoon,
            false,
            "trial notice",
        ),
        (
            EventType::WorkflowRunStarted,
            false,
            "a notice: the run's actions carry their own events",
        ),
        (
            EventType::WorkflowRunSucceeded,
            false,
            "a notice: the run's actions carry their own events",
        ),
        (
            EventType::WorkflowRunFailed,
            false,
            "a notice: the run's actions carry their own events",
        ),
        (
            EventType::CustomerSignalRaised,
            false,
            "a notice: a signal reads the customer's state",
        ),
        (
            EventType::CustomerSignalEscalated,
            false,
            "a notice: a signal reads the customer's state",
        ),
        (
            EventType::CustomerSignalResolved,
            false,
            "a notice: a signal reads the customer's state",
        ),
        (
            EventType::SubscriptionTrialEnded,
            false,
            "trial notice: its outcome's facts are written with it",
        ),
        (
            EventType::OfferApplied,
            false,
            "a notice: the engine rows its grants write bump the inputs themselves",
        ),
        (
            EventType::OfferGrantEnded,
            false,
            "a notice: the rows ended bump the inputs themselves",
        ),
        (
            EventType::SubscriptionPriceChangeScheduled,
            false,
            "a notice: the rollout's write bumps the inputs itself",
        ),
        (
            EventType::SubscriptionPriceChangeApplied,
            false,
            "a notice: the rollout's write bumps the inputs itself",
        ),
        (
            EventType::SubscriptionPriceChangeWithdrawn,
            false,
            "a notice: the rollout's write bumps the inputs itself",
        ),
    ];

    #[test]
    fn every_event_is_classified() {
        for event in EventType::iter() {
            let decision = DECISIONS.iter().find(|(e, _, _)| *e == event);
            let Some((_, affects, reason)) = decision else {
                panic!("{event:?} has no credit input decision");
            };
            assert_eq!(
                event.affects_credit_inputs(),
                *affects,
                "{event:?}: {reason}"
            );
        }
        assert_eq!(DECISIONS.len(), EventType::iter().count());
    }
}

#[cfg(test)]
mod renamed_events_tests {
    use super::{EventType, OfferGrantEndedEvent, OutboxEvent};
    use crate::usage_alert_events::GrantEndReason;
    use common_domain::ids::{
        BaseId, CustomerId, OfferApplicationId, OfferGrantId, OfferId, SubscriptionId, TenantId,
    };

    /// A `grant.ended` message enqueued by release 1, under its old variant name, still decodes.
    #[test]
    fn an_outbox_grant_ended_message_still_decodes() {
        let application_id = OfferApplicationId::new();
        let grant_id = OfferGrantId::new();
        let event = OutboxEvent::OfferGrantEnded(Box::new(OfferGrantEndedEvent {
            id: OfferGrantEndedEvent::event_id(application_id, grant_id),
            tenant_id: TenantId::new(),
            customer_id: CustomerId::new(),
            subscription_id: SubscriptionId::new(),
            offer_id: OfferId::new(),
            application_id,
            grant_id,
            kind: "DISCOUNT".to_owned(),
            reason: GrantEndReason::WindowEnded,
            ended_at: chrono::NaiveDateTime::default(),
        }));
        let serde_json::Value::Object(current) = serde_json::to_value(&event).unwrap() else {
            panic!("an outbox event is a tagged object");
        };
        let body = current["OfferGrantEnded"].clone();
        let queued = serde_json::json!({ "GrantEnded": body });

        let decoded: OutboxEvent = serde_json::from_value(queued).expect("decodes");
        assert_eq!(decoded.event_type(), EventType::OfferGrantEnded);
        assert_eq!(
            serde_json::from_value::<EventType>(serde_json::json!("GrantEnded")).unwrap(),
            EventType::OfferGrantEnded
        );
        assert_eq!(OfferGrantEndedEvent::ROUTING_KEY, "offer.grant_ended");
        let OutboxEvent::OfferGrantEnded(decoded) = decoded else {
            panic!("an ended grant");
        };
        assert_eq!(decoded.grant_id, grant_id);
    }
}
