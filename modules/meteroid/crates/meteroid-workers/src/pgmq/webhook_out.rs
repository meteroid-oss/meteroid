use crate::pgmq::PgmqResult;
use crate::pgmq::error::PgmqError;
use crate::pgmq::outbox::to_outbox_events;
use crate::pgmq::processor::{HandleResult, PgmqHandler};
use chrono::NaiveDateTime;
use common_domain::ids::{EventId, TenantId};
use common_domain::pgmq::MessageId;
use error_stack::{Report, ResultExt};
use meteroid_app::features::{Entitlements, gates};
use meteroid_domain::outbox_event::{OutboxEvent, PaymentTransactionEvent};
use meteroid_domain::pgmq::PgmqMessage;
use meteroid_domain::webhooks_out::{
    WebhookEndpoint, WebhookOutMessageNew, WebhookOutMessageVersion, WebhookOutTarget,
};
use meteroid_rest::v2::webhook_payloads::{self, Renderer};
use meteroid_rest::webhooks::out_model::{
    API_V1_EVENT_TYPES, WebhookOutAddOnEvent, WebhookOutAddOnEventData, WebhookOutCouponEvent,
    WebhookOutCouponEventData, WebhookOutCreditNoteEvent, WebhookOutCreditNoteEventData,
    WebhookOutCustomerEvent, WebhookOutCustomerEventData, WebhookOutEventTypeEnum,
    WebhookOutInvoiceDocumentsEvent, WebhookOutInvoiceDocumentsEventData, WebhookOutInvoiceEvent,
    WebhookOutInvoiceEventData, WebhookOutMetricEvent, WebhookOutMetricEventData,
    WebhookOutPaymentEvent, WebhookOutPlanEvent, WebhookOutPlanEventData, WebhookOutProductEvent,
    WebhookOutProductEventData, WebhookOutQuoteEvent, WebhookOutQuoteEventData,
    WebhookOutRefundEventData, WebhookOutSubscriptionEvent, WebhookOutSubscriptionEventData,
};
use meteroid_rest::webhooks::out_model::{
    WebhookOutAlertTriggeredEvent, WebhookOutAutoTopUpCapReachedEvent,
    WebhookOutAutoTopUpConsentChangedEvent, WebhookOutAutoTopUpEvent,
    WebhookOutCheckoutPaymentKeptAsCreditEvent, WebhookOutCreditGrantExpiredEvent,
    WebhookOutCreditGrantUpdatedEvent, WebhookOutCustomerActivationEvent,
    WebhookOutCustomerSignalEvent, WebhookOutEntitlementAlertEvent, WebhookOutFeatureRequestEvent,
    WebhookOutInvoiceFinalizeFailedEvent, WebhookOutOfferAppliedEvent,
    WebhookOutOfferGrantEndedEvent, WebhookOutOverrideEndingEvent, WebhookOutPriceChangeEvent,
    WebhookOutRenewalUpcomingEvent, WebhookOutRetentionContactRequestEvent,
    WebhookOutRetentionSessionEvent, WebhookOutSpendLimitAlertEvent,
    WebhookOutSqlScheduledRunEvent, WebhookOutTooManyGroupsEvent, WebhookOutTrialEndedEvent,
    WebhookOutTrialEndingEvent, WebhookOutWalletBalanceLowEvent,
    WebhookOutWalletCreditRecoveredEvent, WebhookOutWalletCreditUnrecoveredEvent,
    WebhookOutWalletDebitedEvent, WebhookOutWalletDepletedEvent, WebhookOutWalletFundedEvent,
    WebhookOutWalletRecoveredEvent, WebhookOutWorkflowRunEvent,
};
use meteroid_rest_common::api_versions::{self, receives_v2_payloads};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::WebhookOutInterface;
use meteroid_store::repositories::tenants::TenantInterface;
use meteroid_store::{Services, Store};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;

fn envelope_message<T: Serialize>(
    id: EventId,
    tenant_id: TenantId,
    event_type: WebhookOutEventTypeEnum,
    envelope: T,
) -> Result<WebhookOutMessageNew, serde_json::Error> {
    Ok(WebhookOutMessageNew {
        id,
        tenant_id,
        event_type: event_type.to_string(),
        payload: serde_json::to_value(&envelope)?,
    })
}

/// The webhook envelope for one outbox event. `None` means the event is not
/// webhook-enabled.
pub(crate) fn to_webhook_message(
    evt: OutboxEvent,
) -> Option<Result<WebhookOutMessageNew, serde_json::Error>> {
    let id = evt.event_id();
    let tenant_id = evt.tenant_id();
    let timestamp = ApiDateTime::now();

    macro_rules! envelope {
        ($kind:ident, $wrapper:ident, $data:ident, $event:expr) => {
            Some(envelope_message(
                id,
                tenant_id,
                WebhookOutEventTypeEnum::$kind,
                $wrapper {
                    id,
                    event_type: WebhookOutEventTypeEnum::$kind,
                    data: $data::from(*$event),
                    timestamp,
                },
            ))
        };
    }

    macro_rules! typed {
        ($kind:ident, $wrapper:ident, $event:expr) => {
            Some(envelope_message(
                id,
                tenant_id,
                WebhookOutEventTypeEnum::$kind,
                $wrapper {
                    id,
                    event_type: WebhookOutEventTypeEnum::$kind,
                    data: (*$event).into(),
                    timestamp,
                },
            ))
        };
    }

    macro_rules! coupon {
        ($kind:ident, $event:expr) => {
            WebhookOutCouponEventData::of(*$event).map(|data| {
                envelope_message(
                    id,
                    tenant_id,
                    WebhookOutEventTypeEnum::$kind,
                    WebhookOutCouponEvent {
                        id,
                        event_type: WebhookOutEventTypeEnum::$kind,
                        data,
                        timestamp,
                    },
                )
            })
        };
    }

    match evt {
        OutboxEvent::CustomerCreated(e) => envelope!(
            CustomerCreated,
            WebhookOutCustomerEvent,
            WebhookOutCustomerEventData,
            e
        ),
        OutboxEvent::BillableMetricCreated(e) => envelope!(
            BillableMetricCreated,
            WebhookOutMetricEvent,
            WebhookOutMetricEventData,
            e
        ),
        OutboxEvent::BillableMetricUpdated(e) => envelope!(
            BillableMetricUpdated,
            WebhookOutMetricEvent,
            WebhookOutMetricEventData,
            e
        ),
        OutboxEvent::BillableMetricArchived(e) => envelope!(
            BillableMetricArchived,
            WebhookOutMetricEvent,
            WebhookOutMetricEventData,
            e
        ),
        OutboxEvent::InvoiceCreated(e) => envelope!(
            InvoiceCreated,
            WebhookOutInvoiceEvent,
            WebhookOutInvoiceEventData,
            e
        ),
        OutboxEvent::InvoiceFinalized(e) => envelope!(
            InvoiceFinalized,
            WebhookOutInvoiceEvent,
            WebhookOutInvoiceEventData,
            e
        ),
        OutboxEvent::InvoicePaid(e) => envelope!(
            InvoicePaid,
            WebhookOutInvoiceEvent,
            WebhookOutInvoiceEventData,
            e
        ),
        OutboxEvent::InvoiceVoided(e) => envelope!(
            InvoiceVoided,
            WebhookOutInvoiceEvent,
            WebhookOutInvoiceEventData,
            e
        ),
        OutboxEvent::InvoiceClosed(e) => envelope!(
            InvoiceClosed,
            WebhookOutInvoiceEvent,
            WebhookOutInvoiceEventData,
            e
        ),
        OutboxEvent::InvoiceMarkedUncollectible(e) => envelope!(
            InvoiceMarkedUncollectible,
            WebhookOutInvoiceEvent,
            WebhookOutInvoiceEventData,
            e
        ),
        OutboxEvent::InvoiceConsolidated(e) => envelope!(
            InvoiceConsolidated,
            WebhookOutInvoiceEvent,
            WebhookOutInvoiceEventData,
            e
        ),
        OutboxEvent::InvoiceDeleted(e) => envelope!(
            InvoiceDeleted,
            WebhookOutInvoiceEvent,
            WebhookOutInvoiceEventData,
            e
        ),
        OutboxEvent::InvoiceAccountingPdfGenerated(e) => envelope!(
            InvoiceAccountingPdfGenerated,
            WebhookOutInvoiceDocumentsEvent,
            WebhookOutInvoiceDocumentsEventData,
            e
        ),
        OutboxEvent::SubscriptionCreated(e) => envelope!(
            SubscriptionCreated,
            WebhookOutSubscriptionEvent,
            WebhookOutSubscriptionEventData,
            e
        ),
        OutboxEvent::SubscriptionUpdated(e) => envelope!(
            SubscriptionUpdated,
            WebhookOutSubscriptionEvent,
            WebhookOutSubscriptionEventData,
            e
        ),
        OutboxEvent::SubscriptionCancelled(e) => envelope!(
            SubscriptionCancelled,
            WebhookOutSubscriptionEvent,
            WebhookOutSubscriptionEventData,
            e
        ),
        OutboxEvent::SubscriptionEnded(e) => envelope!(
            SubscriptionEnded,
            WebhookOutSubscriptionEvent,
            WebhookOutSubscriptionEventData,
            e
        ),
        OutboxEvent::QuoteAccepted(e) => envelope!(
            QuoteAccepted,
            WebhookOutQuoteEvent,
            WebhookOutQuoteEventData,
            e
        ),
        OutboxEvent::QuoteConverted(e) => envelope!(
            QuoteConverted,
            WebhookOutQuoteEvent,
            WebhookOutQuoteEventData,
            e
        ),
        OutboxEvent::QuoteSent(e) => {
            envelope!(QuoteSent, WebhookOutQuoteEvent, WebhookOutQuoteEventData, e)
        }
        OutboxEvent::QuoteDeclined(e) => envelope!(
            QuoteDeclined,
            WebhookOutQuoteEvent,
            WebhookOutQuoteEventData,
            e
        ),
        OutboxEvent::QuoteCancelled(e) => envelope!(
            QuoteCancelled,
            WebhookOutQuoteEvent,
            WebhookOutQuoteEventData,
            e
        ),
        OutboxEvent::QuoteExpired(e) => envelope!(
            QuoteExpired,
            WebhookOutQuoteEvent,
            WebhookOutQuoteEventData,
            e
        ),
        OutboxEvent::QuoteConversionFailed(e) => envelope!(
            QuoteConversionFailed,
            WebhookOutQuoteEvent,
            WebhookOutQuoteEventData,
            e
        ),
        OutboxEvent::CreditNoteCreated(e) => envelope!(
            CreditNoteCreated,
            WebhookOutCreditNoteEvent,
            WebhookOutCreditNoteEventData,
            e
        ),
        OutboxEvent::CreditNoteFinalized(e) => envelope!(
            CreditNoteFinalized,
            WebhookOutCreditNoteEvent,
            WebhookOutCreditNoteEventData,
            e
        ),
        OutboxEvent::CreditNoteVoided(e) => envelope!(
            CreditNoteVoided,
            WebhookOutCreditNoteEvent,
            WebhookOutCreditNoteEventData,
            e
        ),
        OutboxEvent::PlanCreated(e) => {
            envelope!(PlanCreated, WebhookOutPlanEvent, WebhookOutPlanEventData, e)
        }
        OutboxEvent::PlanPublished(e) => envelope!(
            PlanPublished,
            WebhookOutPlanEvent,
            WebhookOutPlanEventData,
            e
        ),
        OutboxEvent::PlanArchived(e) => envelope!(
            PlanArchived,
            WebhookOutPlanEvent,
            WebhookOutPlanEventData,
            e
        ),
        OutboxEvent::ProductCreated(e) => envelope!(
            ProductCreated,
            WebhookOutProductEvent,
            WebhookOutProductEventData,
            e
        ),
        OutboxEvent::ProductUpdated(e) => envelope!(
            ProductUpdated,
            WebhookOutProductEvent,
            WebhookOutProductEventData,
            e
        ),
        OutboxEvent::ProductArchived(e) => envelope!(
            ProductArchived,
            WebhookOutProductEvent,
            WebhookOutProductEventData,
            e
        ),
        OutboxEvent::CouponCreated(e) => coupon!(CouponCreated, e),
        OutboxEvent::CouponUpdated(e) => coupon!(CouponUpdated, e),
        OutboxEvent::CouponArchived(e) => coupon!(CouponArchived, e),
        OutboxEvent::AddOnCreated(e) => envelope!(
            AddOnCreated,
            WebhookOutAddOnEvent,
            WebhookOutAddOnEventData,
            e
        ),
        OutboxEvent::AddOnUpdated(e) => envelope!(
            AddOnUpdated,
            WebhookOutAddOnEvent,
            WebhookOutAddOnEventData,
            e
        ),
        OutboxEvent::AddOnArchived(e) => envelope!(
            AddOnArchived,
            WebhookOutAddOnEvent,
            WebhookOutAddOnEventData,
            e
        ),
        OutboxEvent::RefundIssued(e) => Some(payment_message(
            id,
            tenant_id,
            WebhookOutEventTypeEnum::RefundIssued,
            *e,
            timestamp,
        )),
        OutboxEvent::RefundSettled(e) => Some(payment_message(
            id,
            tenant_id,
            WebhookOutEventTypeEnum::RefundSettled,
            *e,
            timestamp,
        )),
        OutboxEvent::RefundFailed(e) => Some(payment_message(
            id,
            tenant_id,
            WebhookOutEventTypeEnum::RefundFailed,
            *e,
            timestamp,
        )),
        OutboxEvent::PaymentReversed(e) => Some(payment_message(
            id,
            tenant_id,
            WebhookOutEventTypeEnum::PaymentReversed,
            *e,
            timestamp,
        )),
        OutboxEvent::PaymentReinstated(e) => Some(payment_message(
            id,
            tenant_id,
            WebhookOutEventTypeEnum::PaymentReinstated,
            *e,
            timestamp,
        )),
        OutboxEvent::PaymentTransactionSaved(e)
            if meteroid_rest::webhooks::out_model::is_failed_collection(&e) =>
        {
            Some(payment_message(
                id,
                tenant_id,
                WebhookOutEventTypeEnum::PaymentFailed,
                *e,
                timestamp,
            ))
        }
        OutboxEvent::PaymentTransactionSaved(e)
            if meteroid_rest::webhooks::out_model::is_settled_collection(&e) =>
        {
            Some(payment_message(
                id,
                tenant_id,
                WebhookOutEventTypeEnum::PaymentSucceeded,
                *e,
                timestamp,
            ))
        }
        OutboxEvent::WalletFunded(e) => typed!(WalletFunded, WebhookOutWalletFundedEvent, e),
        OutboxEvent::WalletDebited(e) => typed!(WalletDebited, WebhookOutWalletDebitedEvent, e),
        OutboxEvent::CreditGrantExpired(e) => {
            typed!(CreditGrantExpired, WebhookOutCreditGrantExpiredEvent, e)
        }
        OutboxEvent::CreditGrantUpdated(e) => {
            typed!(CreditGrantUpdated, WebhookOutCreditGrantUpdatedEvent, e)
        }
        OutboxEvent::EntitlementUsageThresholdReached(e) => typed!(
            EntitlementUsageThresholdReached,
            WebhookOutEntitlementAlertEvent,
            e
        ),
        OutboxEvent::EntitlementLimitReached(e) => {
            typed!(EntitlementLimitReached, WebhookOutEntitlementAlertEvent, e)
        }
        OutboxEvent::SpendLimitThresholdReached(e) => {
            typed!(
                SpendLimitThresholdReached,
                WebhookOutSpendLimitAlertEvent,
                e
            )
        }
        OutboxEvent::SpendLimitReached(e) => {
            typed!(SpendLimitReached, WebhookOutSpendLimitAlertEvent, e)
        }
        OutboxEvent::SpendLimitCleared(e) => {
            typed!(SpendLimitCleared, WebhookOutSpendLimitAlertEvent, e)
        }
        OutboxEvent::EntitlementTooManyGroups(e) => {
            typed!(EntitlementTooManyGroups, WebhookOutTooManyGroupsEvent, e)
        }
        OutboxEvent::RetentionSessionCompleted(e) => typed!(
            RetentionSessionCompleted,
            WebhookOutRetentionSessionEvent,
            e
        ),
        OutboxEvent::RetentionContactRequested(e) => typed!(
            RetentionContactRequested,
            WebhookOutRetentionContactRequestEvent,
            e
        ),
        OutboxEvent::FeatureRequestCreated(e) => {
            typed!(FeatureRequestCreated, WebhookOutFeatureRequestEvent, e)
        }
        OutboxEvent::FeatureRequestResolved(e) => {
            typed!(FeatureRequestResolved, WebhookOutFeatureRequestEvent, e)
        }
        OutboxEvent::SqlScheduledRunCompleted(e) => {
            typed!(SqlScheduledRunCompleted, WebhookOutSqlScheduledRunEvent, e)
        }
        OutboxEvent::AlertTriggered(e) => typed!(AlertTriggered, WebhookOutAlertTriggeredEvent, e),
        OutboxEvent::CustomerMilestoneReached(e) => typed!(
            CustomerMilestoneReached,
            WebhookOutCustomerActivationEvent,
            e
        ),
        OutboxEvent::CustomerActivated(e) => {
            typed!(CustomerActivated, WebhookOutCustomerActivationEvent, e)
        }
        OutboxEvent::CustomerActivationStalled(e) => typed!(
            CustomerActivationStalled,
            WebhookOutCustomerActivationEvent,
            e
        ),
        OutboxEvent::SubscriptionRenewalUpcoming(e) => {
            typed!(
                SubscriptionRenewalUpcoming,
                WebhookOutRenewalUpcomingEvent,
                e
            )
        }
        OutboxEvent::InvoiceFinalizeFailed(e) => typed!(
            InvoiceFinalizeFailed,
            WebhookOutInvoiceFinalizeFailedEvent,
            e
        ),
        OutboxEvent::EntitlementOverrideEndingSoon(e) => typed!(
            EntitlementOverrideEndingSoon,
            WebhookOutOverrideEndingEvent,
            e
        ),
        OutboxEvent::EntitlementOverrideEnded(e) => {
            typed!(EntitlementOverrideEnded, WebhookOutOverrideEndingEvent, e)
        }
        OutboxEvent::SubscriptionTrialEndingSoon(e) => {
            typed!(SubscriptionTrialEndingSoon, WebhookOutTrialEndingEvent, e)
        }
        OutboxEvent::WorkflowRunStarted(e) => {
            typed!(WorkflowRunStarted, WebhookOutWorkflowRunEvent, e)
        }
        OutboxEvent::WorkflowRunSucceeded(e) => {
            typed!(WorkflowRunSucceeded, WebhookOutWorkflowRunEvent, e)
        }
        OutboxEvent::WorkflowRunFailed(e) => {
            typed!(WorkflowRunFailed, WebhookOutWorkflowRunEvent, e)
        }
        OutboxEvent::CustomerSignalRaised(e) => {
            typed!(CustomerSignalRaised, WebhookOutCustomerSignalEvent, e)
        }
        OutboxEvent::CustomerSignalEscalated(e) => {
            typed!(CustomerSignalEscalated, WebhookOutCustomerSignalEvent, e)
        }
        OutboxEvent::CustomerSignalResolved(e) => {
            typed!(CustomerSignalResolved, WebhookOutCustomerSignalEvent, e)
        }
        OutboxEvent::SubscriptionTrialEnded(e) => {
            typed!(SubscriptionTrialEnded, WebhookOutTrialEndedEvent, e)
        }
        OutboxEvent::OfferApplied(e) => typed!(OfferApplied, WebhookOutOfferAppliedEvent, e),
        OutboxEvent::OfferGrantEnded(e) => {
            typed!(OfferGrantEnded, WebhookOutOfferGrantEndedEvent, e)
        }
        OutboxEvent::SubscriptionPriceChangeScheduled(e) => typed!(
            SubscriptionPriceChangeScheduled,
            WebhookOutPriceChangeEvent,
            e
        ),
        OutboxEvent::SubscriptionPriceChangeApplied(e) => {
            typed!(
                SubscriptionPriceChangeApplied,
                WebhookOutPriceChangeEvent,
                e
            )
        }
        OutboxEvent::SubscriptionPriceChangeWithdrawn(e) => typed!(
            SubscriptionPriceChangeWithdrawn,
            WebhookOutPriceChangeEvent,
            e
        ),
        OutboxEvent::WalletBalanceLow(e) => {
            typed!(WalletBalanceLow, WebhookOutWalletBalanceLowEvent, e)
        }
        OutboxEvent::WalletCreditUnrecovered(e) => typed!(
            WalletCreditUnrecovered,
            WebhookOutWalletCreditUnrecoveredEvent,
            e
        ),
        OutboxEvent::WalletCreditRecovered(e) => typed!(
            WalletCreditRecovered,
            WebhookOutWalletCreditRecoveredEvent,
            e
        ),
        OutboxEvent::WalletAutoTopUpFailed(e) => {
            typed!(AutoTopUpFailed, WebhookOutAutoTopUpEvent, e)
        }
        OutboxEvent::WalletAutoTopUpSuspended(e) => {
            typed!(AutoTopUpSuspended, WebhookOutAutoTopUpEvent, e)
        }
        OutboxEvent::WalletAutoTopUpConsentChanged(e) => typed!(
            AutoTopUpConsentChanged,
            WebhookOutAutoTopUpConsentChangedEvent,
            e
        ),
        OutboxEvent::WalletDepleted(e) => typed!(WalletDepleted, WebhookOutWalletDepletedEvent, e),
        OutboxEvent::WalletRecovered(e) => {
            typed!(WalletRecovered, WebhookOutWalletRecoveredEvent, e)
        }
        OutboxEvent::WalletAutoTopUpCapReached(e) => {
            typed!(AutoTopUpCapReached, WebhookOutAutoTopUpCapReachedEvent, e)
        }
        OutboxEvent::CheckoutPaymentKeptAsCredit(e) => typed!(
            CheckoutPaymentKeptAsCredit,
            WebhookOutCheckoutPaymentKeptAsCreditEvent,
            e
        ),
        OutboxEvent::CustomerUpdated(e) => envelope!(
            CustomerUpdated,
            WebhookOutCustomerEvent,
            WebhookOutCustomerEventData,
            e
        ),
        // Any other save: refunds and reversals are announced as their own events.
        OutboxEvent::PaymentTransactionSaved(_) => None,
    }
}

fn payment_message(
    id: EventId,
    tenant_id: TenantId,
    event_type: WebhookOutEventTypeEnum,
    event: PaymentTransactionEvent,
    timestamp: ApiDateTime,
) -> Result<WebhookOutMessageNew, serde_json::Error> {
    envelope_message(
        id,
        tenant_id,
        event_type,
        WebhookOutPaymentEvent {
            id,
            event_type,
            data: WebhookOutRefundEventData::from(event),
            timestamp,
        },
    )
}

/// Turns each outbox event into a stored `webhook_out_message` plus one
/// PENDING delivery per matching endpoint, which the delivery worker then picks up. An endpoint
/// holding an API version with payloads of its own (ADR-0013 §15) is sent the event rendered at
/// it: the event's v2 `data` is read once, its envelope written once per version the targets
/// hold, and both stored with the message.
pub(crate) struct WebhookOut {
    store: Arc<Store>,
    renderer: Renderer,
    entitlements: Arc<dyn Entitlements>,
}

impl WebhookOut {
    pub fn new(
        store: Arc<Store>,
        services: Arc<Services>,
        entitlements: Arc<dyn Entitlements>,
    ) -> Self {
        let renderer = Renderer {
            store: (*store).clone(),
            services: (*services).clone(),
        };
        Self {
            store,
            renderer,
            entitlements,
        }
    }

    /// Whether each tenant's Customer Signals gate is open. A tenant missing from the answer could
    /// not be told (lookup failure, entitlement outage): its signal events are retried.
    async fn customer_signals_open(&self, tenant_ids: &[TenantId]) -> HashMap<TenantId, bool> {
        if tenant_ids.is_empty() {
            return HashMap::new();
        }
        let tenants = match self.store.find_tenants_by_ids(tenant_ids).await {
            Ok(tenants) => tenants,
            Err(e) => {
                log::warn!("webhook_out: tenant lookup for the signals gate failed: {e:?}");
                return HashMap::new();
            }
        };
        let mut open = HashMap::with_capacity(tenants.len());
        for row in tenants {
            let resolved = self
                .entitlements
                .resolve_tenant(row.tenant.organization_id, row.tenant.id)
                .await;
            if !resolved.is_outage() {
                open.insert(row.tenant.id, resolved.is_enabled(gates::CUSTOMER_SIGNALS));
            }
        }
        open
    }

    #[tracing::instrument(skip_all, fields(
        tenant_id = %event.tenant_id(),
        customer_id = event.customer_id().map(tracing::field::display),
        subscription_id = event.subscription_id().map(tracing::field::display),
        invoice_id = event.invoice_id().map(tracing::field::display),
        event_type = %event.event_type(),
    ))]
    async fn publish_webhook_event(
        &self,
        msg_id: MessageId,
        event: OutboxEvent,
        recorded_at: NaiveDateTime,
        endpoints: &[WebhookEndpoint],
    ) -> Result<(), (MessageId, String)> {
        let event_type = event.event_type();
        // Kept for v2's payloads only when an endpoint of the tenant may need them.
        let for_v2 = endpoints
            .iter()
            .any(|endpoint| receives_v2_payloads(endpoint.api_version.as_deref()))
            .then(|| event.clone());
        let v2_only = v2_only_event_type(&event);
        let message = match v2_only {
            Some(kind) => Ok(WebhookOutMessageNew {
                id: event.event_id(),
                tenant_id: event.tenant_id(),
                event_type: kind.to_string(),
                payload: serde_json::Value::Null,
            }),
            None => match to_webhook_message(event) {
                Some(message) => message,
                None => return Ok(()),
            },
        };
        let mut message = message.map_err(|e| {
            log::error!(
                "Failed to build webhook_out {event_type} message with msg_id={}: {e:?}",
                msg_id.0
            );
            HandleResult::fail(msg_id, &e)
        })?;

        let beta = is_beta_event_type(&message.event_type);
        let targets: Vec<&WebhookEndpoint> = endpoints
            .iter()
            .filter(|e| receives(e, &message.event_type, beta))
            .filter(|e| v2_only.is_none() || receives_v2_payloads(e.api_version.as_deref()))
            .collect();
        let versions: BTreeSet<&str> = targets
            .iter()
            .filter_map(|e| e.api_version.as_deref())
            .filter(|version| receives_v2_payloads(Some(version)))
            .collect();

        let mut rendered = Vec::new();
        let mut refused = None;
        if let (false, Some(event)) = (versions.is_empty(), for_v2) {
            match webhook_payloads::data(&self.renderer, &event).await {
                Ok(data) => {
                    rendered = versions
                        .iter()
                        .map(|version| WebhookOutMessageVersion {
                            api_version: (*version).to_owned(),
                            payload: webhook_payloads::with_previous_attributes(
                                webhook_payloads::envelope(
                                    message.id,
                                    &message.event_type,
                                    ApiDateTime::utc(recorded_at),
                                    match api_versions::resolved(version) {
                                        Some(published) => published,
                                        None => version,
                                    },
                                    &data,
                                ),
                                &event,
                            ),
                        })
                        .collect();
                }
                Err(problem) => refused = Some(problem),
            }
        }
        // No v1 payload: the message reads as its first v2 envelope.
        if v2_only.is_some()
            && let Some(first) = rendered.first()
        {
            message.payload = first.payload.clone();
        }

        // An endpoint on v2's payloads gets no delivery until they are rendered: the message is
        // retried for them, its v1 deliveries kept (a fan-out again adds what is missing).
        let targets: Vec<WebhookOutTarget> = targets
            .iter()
            .filter_map(|endpoint| {
                let version = endpoint
                    .api_version
                    .as_deref()
                    .filter(|version| receives_v2_payloads(Some(version)));
                match version {
                    Some(_) if refused.is_some() => None,
                    version => Some(WebhookOutTarget {
                        endpoint_id: endpoint.id,
                        api_version: version.map(str::to_owned),
                    }),
                }
            })
            .collect();

        self.fan_out(message, rendered, &targets)
            .await
            .map_err(|e| {
                tracing::warn!(
                    "Failed to fan out webhook_out {event_type} event with msg_id={}: {e:?}",
                    msg_id.0
                );
                HandleResult::fail(msg_id, &e)
            })?;

        match refused {
            None => Ok(()),
            Some(problem) => {
                log::error!(
                    "Failed to render the v2 payload of webhook_out {event_type} with msg_id={}: {problem:?}",
                    msg_id.0
                );
                Err(HandleResult::fail(msg_id, &problem))
            }
        }
    }

    async fn fan_out(
        &self,
        message: WebhookOutMessageNew,
        versions: Vec<WebhookOutMessageVersion>,
        targets: &[WebhookOutTarget],
    ) -> Result<(), Report<PgmqError>> {
        if targets.is_empty() {
            return Ok(());
        }

        self.store
            .insert_webhook_message_with_deliveries(message, versions, targets)
            .await
            .change_context(PgmqError::HandleMessages)
    }
}

/// The type of an event API v1 has no payload for: a coupon giving an offer (v1 knows coupons
/// with a discount of their own only), sent to endpoints on v2's payloads alone.
fn v2_only_event_type(event: &OutboxEvent) -> Option<WebhookOutEventTypeEnum> {
    match event {
        OutboxEvent::CouponCreated(e) if e.discount.is_none() => {
            Some(WebhookOutEventTypeEnum::CouponCreated)
        }
        OutboxEvent::CouponUpdated(e) if e.discount.is_none() => {
            Some(WebhookOutEventTypeEnum::CouponUpdated)
        }
        OutboxEvent::CouponArchived(e) if e.discount.is_none() => {
            Some(WebhookOutEventTypeEnum::CouponArchived)
        }
        _ => None,
    }
}

fn is_customer_signal(event: &OutboxEvent) -> bool {
    matches!(
        event,
        OutboxEvent::CustomerSignalRaised(_)
            | OutboxEvent::CustomerSignalEscalated(_)
            | OutboxEvent::CustomerSignalResolved(_)
    )
}

pub(crate) fn is_beta_event_type(event_type: &str) -> bool {
    WebhookOutEventTypeEnum::from_str(event_type).is_ok_and(|event| event.group().is_beta())
}

/// An endpoint listing no event types receives those of its payloads' version: API v1's on v1
/// payloads, every type on v2's. Beta event types are not in the published spec, so such an
/// endpoint never chose them: they reach only the endpoints that list them.
fn receives(endpoint: &WebhookEndpoint, event_type: &str, beta: bool) -> bool {
    if !endpoint.event_types.is_empty() {
        endpoint.event_types.iter().any(|t| t == event_type)
    } else if beta {
        false
    } else if receives_v2_payloads(endpoint.api_version.as_deref()) {
        true
    } else {
        WebhookOutEventTypeEnum::from_str(event_type)
            .is_ok_and(|event| API_V1_EVENT_TYPES.contains(&event))
    }
}

#[async_trait::async_trait]
impl PgmqHandler for WebhookOut {
    async fn handle(&self, msgs: &[PgmqMessage]) -> PgmqResult<HandleResult> {
        let decoded = to_outbox_events(msgs);
        let msg_id_to_out_evt = decoded.events;
        let recorded_at: HashMap<i64, NaiveDateTime> = msgs
            .iter()
            .map(|msg| (msg.msg_id.0, msg.enqueued_at))
            .collect();

        let tenant_ids: Vec<TenantId> = msg_id_to_out_evt
            .iter()
            .map(|(_, e)| e.tenant_id())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let mut by_tenant: HashMap<TenantId, Vec<WebhookEndpoint>> = HashMap::new();
        for endpoint in self
            .store
            .list_active_webhook_endpoints_for_tenants(&tenant_ids)
            .await
            .change_context(PgmqError::HandleMessages)?
        {
            by_tenant
                .entry(endpoint.tenant_id)
                .or_default()
                .push(endpoint);
        }

        let signal_tenants: Vec<TenantId> = msg_id_to_out_evt
            .iter()
            .filter(|(_, e)| is_customer_signal(e) && by_tenant.contains_key(&e.tenant_id()))
            .map(|(_, e)| e.tenant_id())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let signals_open = self.customer_signals_open(&signal_tenants).await;

        let mut succeeded = Vec::new();
        let mut failed = decoded.failed;

        for (msg_id, event) in msg_id_to_out_evt {
            let endpoints = by_tenant
                .get(&event.tenant_id())
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            // A signal leaves only under Customer Signals: while it is closed the event is dropped.
            if is_customer_signal(&event) && !endpoints.is_empty() {
                match signals_open.get(&event.tenant_id()) {
                    Some(true) => {}
                    Some(false) => {
                        succeeded.push(msg_id);
                        continue;
                    }
                    None => {
                        failed.push((msg_id, "customer signals gate unresolved".to_owned()));
                        continue;
                    }
                }
            }
            let recorded_at = recorded_at
                .get(&msg_id.0)
                .copied()
                .unwrap_or_else(|| common_clock::wall().naive_utc());
            match self
                .publish_webhook_event(msg_id, event, recorded_at, endpoints)
                .await
            {
                Ok(()) => succeeded.push(msg_id),
                Err(failure) => failed.push(failure),
            }
        }

        Ok(HandleResult { succeeded, failed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::{BaseId, InvoiceId, PaymentTransactionId};
    use common_domain::timezone::UtcDay;
    use meteroid_domain::enums::DeclineKind;
    use meteroid_domain::{PaymentStatusEnum, PaymentTypeEnum};

    fn transaction(status: PaymentStatusEnum, payment_type: PaymentTypeEnum) -> OutboxEvent {
        let settled_now = status == PaymentStatusEnum::Settled;
        OutboxEvent::payment_transaction_saved(PaymentTransactionEvent {
            id: EventId::new(),
            payment_transaction_id: PaymentTransactionId::new(),
            tenant_id: TenantId::new(),
            invoice_id: Some(InvoiceId::new()),
            checkout_session_id: None,
            provider_transaction_id: Some("pi_1".to_string()),
            processed_at: None,
            refunded_at: None,
            amount: 2500,
            currency: "EUR".to_string(),
            payment_method_id: None,
            status,
            payment_type,
            error_type: Some("Your card has expired.".to_string()),
            receipt_pdf_id: None,
            pending_plan_version_id: None,
            amount_refunded: 0,
            amount_reversed: 0,
            amount_disputed: 0,
            amount_reversed_excess: 0,
            reversal_kind: None,
            parent_transaction_id: None,
            credit_note_id: None,
            refund_mode: None,
            decline_kind: Some(DeclineKind::CardExpired),
            settled_now,
        })
    }

    #[test]
    fn a_failed_payment_emits_payment_failed() {
        let message = to_webhook_message(transaction(
            PaymentStatusEnum::Failed,
            PaymentTypeEnum::Payment,
        ))
        .expect("webhook-enabled")
        .expect("serializes");

        assert_eq!(message.event_type, "payment.failed");
        assert_eq!(message.payload["decline_kind"], "CARD_EXPIRED");
        assert_eq!(message.payload["error"], "Your card has expired.");
    }

    #[test]
    fn a_failed_top_up_emits_payment_failed() {
        for payment_type in [PaymentTypeEnum::TopUp, PaymentTypeEnum::AutoTopup] {
            let message = to_webhook_message(transaction(PaymentStatusEnum::Failed, payment_type))
                .expect("webhook-enabled")
                .expect("serializes");

            assert_eq!(message.event_type, "payment.failed");
            assert_eq!(message.payload["payment_type"], "PAYMENT");
        }
    }

    #[test]
    fn a_settled_collection_emits_payment_succeeded() {
        let settled = transaction(PaymentStatusEnum::Settled, PaymentTypeEnum::Payment);
        let message = to_webhook_message(settled.clone())
            .expect("webhook-enabled")
            .expect("serializes");
        assert_eq!(message.event_type, "payment.succeeded");
        assert_eq!(
            meteroid_rest::webhooks::out_model::webhook_event_type(&settled).map(|t| t.to_string()),
            Some(message.event_type)
        );
    }

    #[test]
    fn usage_alert_payload_snapshots() {
        use chrono::TimeZone;
        use common_domain::ids::ResourceId;
        use common_domain::ids::{CustomerId, FeatureId, SpendLimitId, SubscriptionId};
        use meteroid_domain::usage_alert_events::{
            AlertLevel, AlertReading, AlertResource, AlertTarget, EntitlementAlertEvent,
            SpendLimitAction, SpendLimitAlertEvent, SpendLimitSetBy,
        };
        use rust_decimal::Decimal;
        use std::collections::BTreeMap;

        // `timestamp` is stamped at send time, so it is checked for presence only.
        fn deliver(event: OutboxEvent) -> WebhookOutMessageNew {
            let mut message = to_webhook_message(event)
                .expect("webhook-enabled")
                .expect("serializes");
            let payload = message.payload.as_object_mut().expect("object payload");
            assert!(payload.remove("timestamp").is_some());
            message
        }

        let start = chrono::NaiveDate::from_ymd_opt(2026, 3, 1)
            .unwrap()
            .utc_and_time(chrono::NaiveTime::MIN);
        let end = start + chrono::Duration::days(1);
        let as_of = chrono::Utc.with_ymd_and_hms(2026, 3, 1, 10, 30, 0).unwrap();
        let reading = |pct: u32, used: i64, limit: i64, group: Option<(&str, &str)>| AlertReading {
            customer_alias: Some("acme".to_owned()),
            metric_code: Some("api_calls".to_owned()),
            group: group.map(|(k, v)| BTreeMap::from([(k.to_owned(), v.to_owned())])),
            threshold_pct: pct,
            used: Decimal::from(used),
            limit: Decimal::from(limit),
            window_start: start,
            window_end: Some(end),
            as_of,
        };
        let tenant_id = TenantId::new();
        let customer = CustomerId::new();
        let event_id = EventId::new();

        let entitlement = EntitlementAlertEvent::new(
            event_id,
            tenant_id,
            customer,
            FeatureId::new(),
            Some(SubscriptionId::new()),
            reading(80, 800, 1_000, Some(("region", "eu"))),
        );
        let feature_id = entitlement.feature_id.to_string();
        let subscription_id = entitlement.subscription_id.unwrap().to_string();
        let message = deliver(OutboxEvent::EntitlementUsageThresholdReached(Box::new(
            entitlement,
        )));
        assert_eq!(message.id, event_id);
        assert_eq!(message.event_type, "entitlement.usage_threshold_reached");
        assert_eq!(
            message.payload,
            serde_json::json!({
                "id": event_id.to_string(),
                "type": "entitlement.usage_threshold_reached",
                "customer_id": customer.to_string(),
                "customer_alias": "acme",
                "feature_id": feature_id,
                "subscription_id": subscription_id,
                "metric_code": "api_calls",
                "group": {"region": "eu"},
                "threshold_pct": 80,
                "used": "800",
                "limit": "1000",
                "period": {"start": "2026-03-01T00:00:00.000Z", "end": "2026-03-02T00:00:00.000Z"},
                "as_of": "2026-03-01T10:30:00.000Z",
                "exact": false,
            })
        );

        let limit = EntitlementAlertEvent::new(
            event_id,
            tenant_id,
            customer,
            FeatureId::new(),
            Some(SubscriptionId::new()),
            reading(100, 1_000, 1_000, None),
        );
        let feature_id = limit.feature_id.to_string();
        let subscription_id = limit.subscription_id.unwrap().to_string();
        let message = deliver(OutboxEvent::EntitlementLimitReached(Box::new(limit)));
        assert_eq!(message.event_type, "entitlement.limit_reached");
        assert_eq!(
            message.payload,
            serde_json::json!({
                "id": event_id.to_string(),
                "type": "entitlement.limit_reached",
                "customer_id": customer.to_string(),
                "customer_alias": "acme",
                "feature_id": feature_id,
                "subscription_id": subscription_id,
                "metric_code": "api_calls",
                "threshold_pct": 100,
                "used": "1000",
                "limit": "1000",
                "period": {"start": "2026-03-01T00:00:00.000Z", "end": "2026-03-02T00:00:00.000Z"},
                "as_of": "2026-03-01T10:30:00.000Z",
                "exact": false,
            })
        );

        let limit = SpendLimitAlertEvent {
            id: event_id,
            tenant_id,
            customer_id: customer,
            customer_alias: Some("acme".to_owned()),
            spend_limit_id: SpendLimitId::new(),
            currency: "EUR".to_owned(),
            threshold_pct: 100,
            used_minor: 10_850,
            amount_minor: 10_000,
            action: SpendLimitAction::Stop,
            set_by: SpendLimitSetBy::Customer,
            resets_at: chrono::NaiveDate::from_ymd_opt(2026, 4, 1),
            as_of: reading(100, 10_850, 10_000, None).as_of,
        };
        let spend_limit_id = limit.spend_limit_id.to_string();
        let message = deliver(OutboxEvent::SpendLimitReached(Box::new(limit)));
        assert_eq!(message.event_type, "spend_limit.reached");
        assert_eq!(
            message.payload,
            serde_json::json!({
                "id": event_id.to_string(),
                "type": "spend_limit.reached",
                "customer_id": customer.to_string(),
                "customer_alias": "acme",
                "spend_limit_id": spend_limit_id,
                "currency": "EUR",
                "threshold_pct": 100,
                "used": 10_850,
                "amount": 10_000,
                "action": "stop",
                "set_by": "customer",
                "resets_at": "2026-04-01",
                "as_of": "2026-03-01T10:30:00.000Z",
                "exact": false,
            })
        );

        // A limit counted by the app, on a site: no metric, the v2 target.
        let site = ResourceId::new();
        let app_counted = EntitlementAlertEvent::new(
            event_id,
            tenant_id,
            customer,
            FeatureId::new(),
            None,
            AlertReading {
                metric_code: None,
                ..reading(80, 8, 10, Some(("site", "s1")))
            },
        )
        .with_target(AlertTarget {
            feature_code: "projects".to_owned(),
            level: AlertLevel::ResourceType,
            resource: Some(AlertResource {
                id: Some(site),
                type_code: "site".to_owned(),
                key: "s1".to_owned(),
            }),
            path: "site=s1".to_owned(),
        });
        let feature_id = app_counted.feature_id.to_string();
        let message = deliver(OutboxEvent::EntitlementUsageThresholdReached(Box::new(
            app_counted,
        )));
        assert_eq!(
            message.payload,
            serde_json::json!({
                "id": event_id.to_string(),
                "type": "entitlement.usage_threshold_reached",
                "customer_id": customer.to_string(),
                "customer_alias": "acme",
                "feature_id": feature_id,
                "feature_code": "projects",
                "level": "resource_type",
                "resource": {"id": site.to_string(), "type": "site", "key": "s1"},
                "path": "site=s1",
                "group": {"site": "s1"},
                "threshold_pct": 80,
                "used": "8",
                "limit": "10",
                "period": {"start": "2026-03-01T00:00:00.000Z", "end": "2026-03-02T00:00:00.000Z"},
                "as_of": "2026-03-01T10:30:00.000Z",
                "exact": false,
            })
        );
    }

    /// The release before reads `metric_code` as a string: an app-counted alert writes `""`,
    /// read back as none.
    #[test]
    fn an_alert_without_a_metric_reads_across_releases() {
        use common_domain::ids::{CustomerId, FeatureId};
        use meteroid_domain::usage_alert_events::{AlertReading, EntitlementAlertEvent};
        let event = EntitlementAlertEvent::new(
            EventId::new(),
            TenantId::new(),
            CustomerId::new(),
            FeatureId::new(),
            None,
            AlertReading {
                customer_alias: None,
                metric_code: None,
                group: None,
                threshold_pct: 80,
                used: rust_decimal::Decimal::from(8),
                limit: rust_decimal::Decimal::from(10),
                window_start: chrono::NaiveDateTime::default(),
                window_end: None,
                as_of: chrono::DateTime::default(),
            },
        );
        let written = serde_json::to_value(&event).expect("writes");
        assert_eq!(written["metric_code"], "");
        assert!(written.get("level").is_none());
        let read: EntitlementAlertEvent = serde_json::from_value(written).expect("reads");
        assert_eq!(read.metric_code, None);
    }

    #[test]
    fn a_partly_reversed_payment_is_not_a_second_success() {
        let OutboxEvent::PaymentTransactionSaved(mut reversed) =
            transaction(PaymentStatusEnum::Settled, PaymentTypeEnum::Payment)
        else {
            unreachable!()
        };
        reversed.amount = 10000;
        reversed.amount_reversed = 4000;
        reversed.refunded_at = Some(common_clock::now().naive_utc());
        reversed.settled_now = false;
        let saved = OutboxEvent::PaymentTransactionSaved(reversed);
        assert_eq!(
            meteroid_rest::webhooks::out_model::webhook_event_type(&saved),
            None
        );
        assert!(to_webhook_message(saved).is_none());
    }

    #[test]
    fn other_transaction_saves_emit_nothing() {
        for (status, payment_type) in [
            (PaymentStatusEnum::Settled, PaymentTypeEnum::Refund),
            (PaymentStatusEnum::Pending, PaymentTypeEnum::Payment),
            (PaymentStatusEnum::Failed, PaymentTypeEnum::Refund),
        ] {
            let saved = transaction(status, payment_type);
            assert_eq!(
                meteroid_rest::webhooks::out_model::webhook_event_type(&saved),
                None
            );
            assert!(to_webhook_message(saved).is_none());
        }
    }

    #[test]
    fn workflows_see_a_failed_collection_as_its_webhook() {
        use meteroid_rest::webhooks::out_model::webhook_event_type;
        let failed = transaction(PaymentStatusEnum::Failed, PaymentTypeEnum::Payment);
        let message = to_webhook_message(failed.clone())
            .expect("announced")
            .expect("serialized");
        assert_eq!(
            webhook_event_type(&failed).map(|t| t.to_string()),
            Some(message.event_type)
        );
    }

    #[test]
    fn a_payment_kept_as_credit_is_sent_as_its_own_event() {
        use common_domain::ids::{CheckoutSessionId, CustomerId, ResourceId};
        use meteroid_domain::outbox_event::CheckoutPaymentKeptAsCreditEvent;
        let customer_id = CustomerId::new();
        let checkout_session_id = CheckoutSessionId::new();
        let payment_transaction_id = PaymentTransactionId::new();
        let resource_id = ResourceId::new();
        let message = to_webhook_message(OutboxEvent::checkout_payment_kept_as_credit(
            CheckoutPaymentKeptAsCreditEvent {
                id: EventId::new(),
                tenant_id: TenantId::new(),
                customer_id,
                checkout_session_id,
                payment_transaction_id,
                plan_version_id: None,
                resource_id: Some(resource_id),
                amount: 3500,
                currency: "EUR".to_owned(),
                reason: "resource is archived".to_owned(),
            },
        ))
        .expect("webhook-enabled")
        .expect("serialized");
        assert_eq!(
            message.event_type,
            "checkout_session.payment_kept_as_credit"
        );
        let payload = message.payload;
        assert_eq!(payload["type"], "checkout_session.payment_kept_as_credit");
        assert_eq!(payload["customer_id"], customer_id.to_string());
        assert_eq!(
            payload["checkout_session_id"],
            checkout_session_id.to_string()
        );
        assert_eq!(payload["payment_id"], payment_transaction_id.to_string());
        assert_eq!(payload["resource_id"], resource_id.to_string());
        assert_eq!(payload["amount"], 3500);
        assert_eq!(payload["currency"], "EUR");
        assert_eq!(payload["reason"], "resource is archived");
        assert!(payload.get("plan_version_id").is_none(), "{payload}");
    }

    #[test]
    fn a_contact_request_is_sent_as_its_own_event() {
        use common_domain::ids::{CustomerId, RetentionSessionId, SubscriptionId};
        use meteroid_domain::outbox_event::RetentionContactRequestedEvent;
        use meteroid_rest::webhooks::out_model::webhook_event_type;
        let session_id = RetentionSessionId::new();
        let customer_id = CustomerId::new();
        let subscription_id = SubscriptionId::new();
        let event = OutboxEvent::retention_contact_requested(RetentionContactRequestedEvent {
            id: RetentionContactRequestedEvent::event_id(session_id),
            tenant_id: TenantId::new(),
            session_id,
            customer_id,
            subscription_id,
            reason: Some("Too expensive".to_owned()),
            comment: None,
            offer_title: Some("Talk to us".to_owned()),
            mrr_cents: 4_900,
            currency: "EUR".to_owned(),
            requested_at: chrono::DateTime::<chrono::Utc>::default(),
        });
        assert_eq!(
            webhook_event_type(&event).map(|t| t.to_string()),
            Some("retention.contact_requested".to_owned())
        );
        let message = to_webhook_message(event)
            .expect("webhook-enabled")
            .expect("serialized");
        assert_eq!(message.event_type, "retention.contact_requested");
        let payload = message.payload;
        assert_eq!(payload["type"], "retention.contact_requested");
        assert_eq!(payload["session_id"], session_id.to_string());
        assert_eq!(payload["customer_id"], customer_id.to_string());
        assert_eq!(payload["subscription_id"], subscription_id.to_string());
        assert_eq!(payload["reason"], "Too expensive");
        assert_eq!(payload["offer_title"], "Talk to us");
        assert_eq!(payload["mrr_cents"], 4_900);
        assert_eq!(payload["currency"], "EUR");
        assert!(payload["requested_at"].is_string());
        assert!(payload.get("comment").is_none(), "{payload}");
    }

    #[test]
    fn a_resolved_feature_request_carries_the_granted_overrides() {
        use common_domain::ids::{
            BaseId, CustomerId, EntitlementId, FeatureId, FeatureRequestId, PlanId,
        };
        use meteroid_domain::feature_requests::{
            FeatureRequestEvent, FeatureRequestEventItem, FeatureRequestSource,
            FeatureRequestStatus, RequestTarget,
        };
        let feature_request_id = FeatureRequestId::new();
        let customer_id = CustomerId::new();
        let entitlement_id = EntitlementId::new();
        let plan_id = PlanId::new();
        let event = OutboxEvent::feature_request_resolved(FeatureRequestEvent {
            id: FeatureRequestEvent::event_id(feature_request_id, true),
            tenant_id: TenantId::new(),
            feature_request_id,
            customer_id,
            subscription_id: None,
            source: FeatureRequestSource::Portal,
            status: FeatureRequestStatus::Accepted,
            message: "We need more seats".to_owned(),
            requested_by: Some("ops@acme.test".to_owned()),
            items: vec![
                FeatureRequestEventItem {
                    target: RequestTarget::Feature(FeatureId::new()),
                    code: "seats".to_owned(),
                    name: "Seats".to_owned(),
                    requested_value: Some("50".to_owned()),
                    trial_days: Some(14),
                    entitlement_id: Some(entitlement_id),
                },
                FeatureRequestEventItem {
                    target: RequestTarget::Plan(plan_id),
                    code: "pro".to_owned(),
                    name: "Pro".to_owned(),
                    requested_value: None,
                    trial_days: None,
                    entitlement_id: None,
                },
            ],
            resolution_note: None,
            occurred_at: chrono::DateTime::<chrono::Utc>::default(),
        });
        let message = to_webhook_message(event)
            .expect("webhook-enabled")
            .expect("serialized");
        assert_eq!(message.event_type, "feature_request.resolved");
        let payload = message.payload;
        assert_eq!(
            payload["feature_request_id"],
            feature_request_id.to_string()
        );
        assert_eq!(payload["customer_id"], customer_id.to_string());
        assert_eq!(payload["source"], "portal");
        assert_eq!(payload["status"], "accepted");
        assert_eq!(payload["items"][0]["kind"], "feature");
        assert_eq!(payload["items"][0]["code"], "seats");
        assert_eq!(payload["items"][1]["kind"], "plan");
        assert_eq!(payload["items"][1]["target_id"], plan_id.as_base62());
        assert_eq!(payload["items"][0]["requested_value"], "50");
        assert_eq!(
            payload["items"][0]["entitlement_id"],
            entitlement_id.to_string()
        );
        assert!(payload.get("subscription_id").is_none(), "{payload}");
    }
}

#[cfg(test)]
mod fan_out_tests {
    use super::*;
    use common_domain::ids::{BaseId, WebhookEndpointId};
    use strum::IntoEnumIterator;

    fn endpoint(event_types: &[&str]) -> WebhookEndpoint {
        WebhookEndpoint {
            id: WebhookEndpointId::new(),
            tenant_id: TenantId::new(),
            url: "https://example.com/hook".to_owned(),
            description: None,
            event_types: event_types.iter().map(|t| (*t).to_owned()).collect(),
            disabled: false,
            disabled_reason: None,
            disabled_at: None,
            consecutive_failures: 0,
            last_success_at: None,
            last_failure_at: None,
            created_at: common_clock::wall().naive_utc(),
            updated_at: None,
            archived_at: None,
            max_in_flight: 10,
            headers: vec![],
            legacy_svix_headers: false,
            failing_since: None,
            unreachable_streak: 0,
            paused_until: None,
            rate_limit_per_sec: None,
            api_version: None,
        }
    }

    fn on_v2(mut endpoint: WebhookEndpoint) -> WebhookEndpoint {
        endpoint.api_version = Some(api_versions::latest().to_owned());
        endpoint
    }

    #[test]
    fn an_all_events_endpoint_receives_the_event_types_of_its_version() {
        let v1 = endpoint(&[]);
        let v2 = on_v2(endpoint(&[]));
        for event in WebhookOutEventTypeEnum::iter() {
            let name = event.to_string();
            let beta = is_beta_event_type(&name);
            assert_eq!(
                receives(&v1, &name, beta),
                !beta && API_V1_EVENT_TYPES.contains(&event),
                "{name} on v1"
            );
            assert_eq!(receives(&v2, &name, beta), !beta, "{name} on v2");
        }
        assert!(!receives(&v1, "payment.succeeded", false));
        assert!(!receives(&v1, "customer.updated", false));
        assert!(receives(&v1, "invoice.paid", false));
        assert!(receives(&v2, "payment.succeeded", false));
    }

    #[test]
    fn an_explicit_list_receives_exactly_its_list_on_any_version() {
        let listed = [
            "payment.succeeded",
            "invoice.paid",
            "entitlement.limit_reached",
        ];
        for endpoint in [endpoint(&listed), on_v2(endpoint(&listed))] {
            for event in WebhookOutEventTypeEnum::iter() {
                let name = event.to_string();
                assert_eq!(
                    receives(&endpoint, &name, is_beta_event_type(&name)),
                    listed.contains(&name.as_str()),
                    "{name} on {:?}",
                    endpoint.api_version
                );
            }
        }
    }

    #[test]
    fn api_v1_event_types_are_distinct() {
        let distinct: HashSet<_> = API_V1_EVENT_TYPES.iter().collect();
        assert_eq!(distinct.len(), API_V1_EVENT_TYPES.len());
    }

    #[test]
    fn beta_events_reach_only_endpoints_that_list_them() {
        let all = on_v2(endpoint(&[]));
        for event in WebhookOutEventTypeEnum::iter() {
            let name = event.to_string();
            let beta = is_beta_event_type(&name);
            assert_eq!(beta, event.group().is_beta(), "{name}");
            assert_eq!(
                receives(&all, &name, beta),
                !beta,
                "{name} on an all-events endpoint"
            );
            assert!(
                receives(&endpoint(&[&name]), &name, beta),
                "{name} when listed"
            );
            assert!(
                !receives(&endpoint(&["invoice.finalized"]), &name, beta)
                    || name == "invoice.finalized",
                "{name} when not listed"
            );
        }
    }
}
