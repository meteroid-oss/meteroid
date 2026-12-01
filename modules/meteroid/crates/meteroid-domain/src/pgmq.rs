use crate::customer_emails::{EmailContext, EmailKind};
use crate::errors::{StoreError, StoreErrorReport};
use crate::json_value_serde;
use crate::outbox_event::{CustomerEvent, QuoteAcceptedEvent, SubscriptionEvent};
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{
    AlertId, CreditNoteId, CustomerId, CustomerPaymentMethodId, EntityActivityId, InvoiceId,
    InvoicingEntityId, QuoteId, SqlQueryId, StoredDocumentId, SubscriptionId, TenantId,
};
use common_domain::pgmq::{Headers, Message, MessageId, ReadCt};
use diesel_models::pgmq::{PgmqMessageRow, PgmqMessageRowNew};
use o2o::o2o;
use serde::{Deserialize, Serialize};
use std::str::FromStr;
use strum::{Display, EnumIter};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display, EnumIter)]
pub enum PgmqQueue {
    OutboxEvent,
    InvoicePdfRequest,
    CreditNotePdfRequest,
    WebhookOut,
    HubspotSync,
    PennylaneSync,
    InvoiceOrchestration,
    PaymentRequest,
    SendEmailRequest,
    QuoteConversion,
    DogfoodingSync,
    WebhookIn,
    VatValidation,
    CreditRecompute,
    WorkflowEngine,
}

/// Who reads a queue. Messages bound to a queue nobody reads pile up for good, so the workers
/// drain the queues of an absent integration or module, and refuse to start when a core queue
/// has no consumer: draining it would drop work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueConsumer {
    Core,
    /// Read only when its integration is configured.
    Integration,
    /// Read by a module, in the editions that include it.
    Module,
}

impl PgmqQueue {
    /// `None` for a queue the migrations dropped.
    pub fn consumer(self) -> Option<QueueConsumer> {
        match self {
            PgmqQueue::OutboxEvent => None,
            PgmqQueue::InvoicePdfRequest
            | PgmqQueue::CreditNotePdfRequest
            | PgmqQueue::WebhookOut
            | PgmqQueue::InvoiceOrchestration
            | PgmqQueue::PaymentRequest
            | PgmqQueue::SendEmailRequest
            | PgmqQueue::QuoteConversion
            | PgmqQueue::WebhookIn
            | PgmqQueue::VatValidation => Some(QueueConsumer::Core),
            PgmqQueue::HubspotSync | PgmqQueue::PennylaneSync => Some(QueueConsumer::Integration),
            PgmqQueue::DogfoodingSync | PgmqQueue::CreditRecompute | PgmqQueue::WorkflowEngine => {
                Some(QueueConsumer::Module)
            }
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            PgmqQueue::OutboxEvent => "outbox_event",
            PgmqQueue::InvoicePdfRequest => "invoice_pdf_request",
            PgmqQueue::CreditNotePdfRequest => "credit_note_pdf_request",
            PgmqQueue::WebhookOut => "webhook_out",
            PgmqQueue::HubspotSync => "hubspot_sync",
            PgmqQueue::PennylaneSync => "pennylane_sync",
            PgmqQueue::InvoiceOrchestration => "invoice_orchestration",
            PgmqQueue::PaymentRequest => "payment_request",
            PgmqQueue::SendEmailRequest => "send_email_request",
            PgmqQueue::QuoteConversion => "quote_conversion",
            PgmqQueue::DogfoodingSync => "dogfooding_sync",
            PgmqQueue::WebhookIn => "webhook_in",
            PgmqQueue::VatValidation => "vat_validation",
            PgmqQueue::CreditRecompute => "credit_recompute",
            PgmqQueue::WorkflowEngine => "workflow_engine",
        }
    }
}

impl std::str::FromStr for PgmqQueue {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "outbox_event" => Ok(PgmqQueue::OutboxEvent),
            "invoice_pdf_request" => Ok(PgmqQueue::InvoicePdfRequest),
            "credit_note_pdf_request" => Ok(PgmqQueue::CreditNotePdfRequest),
            "webhook_out" => Ok(PgmqQueue::WebhookOut),
            "hubspot_sync" => Ok(PgmqQueue::HubspotSync),
            "pennylane_sync" => Ok(PgmqQueue::PennylaneSync),
            "invoice_orchestration" => Ok(PgmqQueue::InvoiceOrchestration),
            "payment_request" => Ok(PgmqQueue::PaymentRequest),
            "send_email_request" => Ok(PgmqQueue::SendEmailRequest),
            "quote_conversion" => Ok(PgmqQueue::QuoteConversion),
            "dogfooding_sync" => Ok(PgmqQueue::DogfoodingSync),
            "webhook_in" => Ok(PgmqQueue::WebhookIn),
            "vat_validation" => Ok(PgmqQueue::VatValidation),
            "credit_recompute" => Ok(PgmqQueue::CreditRecompute),
            "workflow_engine" => Ok(PgmqQueue::WorkflowEngine),
            _ => Err(format!("Unknown queue: {s}")),
        }
    }
}

#[derive(Debug, Clone, o2o)]
#[from_owned(PgmqMessageRow)]
pub struct PgmqMessage {
    pub msg_id: MessageId,
    pub message: Option<Message>,
    pub headers: Option<Headers>,
    pub read_ct: ReadCt,
    pub enqueued_at: NaiveDateTime,
}

#[derive(Debug, Clone)]
pub struct PgmqMessageNew {
    pub message: Option<Message>,
    pub headers: Option<Headers>,
    pub tenant_id: Option<TenantId>,
}

impl From<PgmqMessageNew> for PgmqMessageRowNew {
    fn from(val: PgmqMessageNew) -> PgmqMessageRowNew {
        let headers = merge_tenant_into_headers(val.headers, val.tenant_id);
        PgmqMessageRowNew {
            message: val.message,
            headers,
        }
    }
}

fn merge_tenant_into_headers(
    existing: Option<Headers>,
    tenant_id: Option<TenantId>,
) -> Option<Headers> {
    let tid = match tenant_id {
        Some(tid) => tid,
        None => return existing,
    };

    let mut obj = match existing {
        Some(Headers(serde_json::Value::Object(map))) => map,
        Some(Headers(val)) => {
            let mut map = serde_json::Map::new();
            map.insert("_original".to_string(), val);
            map
        }
        None => serde_json::Map::new(),
    };

    obj.insert(
        "tenant_id".to_string(),
        serde_json::Value::String(tid.to_string()),
    );

    Some(Headers(serde_json::Value::Object(obj)))
}

/// Extract tenant_id from PGMQ message headers (set at enqueue time).
pub fn extract_tenant_id_from_headers(headers: &Option<serde_json::Value>) -> Option<TenantId> {
    let s = headers.as_ref()?.get("tenant_id")?.as_str()?;
    TenantId::from_str(s).ok()
}

/// Macro to implement conversions for a pgmq message type.
/// Use `derive_pgmq_message!(Type, tenant_id)` when `.tenant_id()` returns `TenantId`.
/// Use `derive_pgmq_message!(Type, opt_tenant_id)` when `.tenant_id()` returns `Option<TenantId>`.
/// Use `derive_pgmq_message!(Type)` when there's no tenant_id.
macro_rules! derive_pgmq_message {
    ($type:ty, tenant_id) => {
        impl TryInto<PgmqMessageNew> for $type {
            type Error = StoreErrorReport;
            fn try_into(self) -> Result<PgmqMessageNew, Self::Error> {
                let tenant_id = Some(self.tenant_id());
                Ok(PgmqMessageNew {
                    message: Some(Message(self.try_into()?)),
                    headers: crate::workflow_origin::headers(),
                    tenant_id,
                })
            }
        }

        impl TryInto<$type> for &PgmqMessage {
            type Error = StoreErrorReport;
            fn try_into(self) -> Result<$type, Self::Error> {
                let payload = &self
                    .message
                    .as_ref()
                    .ok_or(StoreError::ValueNotFound("Pgmq message".to_string()))?
                    .0;
                payload.try_into()
            }
        }
    };
    ($type:ty, opt_tenant_id) => {
        impl TryInto<PgmqMessageNew> for $type {
            type Error = StoreErrorReport;
            fn try_into(self) -> Result<PgmqMessageNew, Self::Error> {
                let tenant_id = self.tenant_id();
                Ok(PgmqMessageNew {
                    message: Some(Message(self.try_into()?)),
                    headers: crate::workflow_origin::headers(),
                    tenant_id,
                })
            }
        }

        impl TryInto<$type> for &PgmqMessage {
            type Error = StoreErrorReport;
            fn try_into(self) -> Result<$type, Self::Error> {
                let payload = &self
                    .message
                    .as_ref()
                    .ok_or(StoreError::ValueNotFound("Pgmq message".to_string()))?
                    .0;
                payload.try_into()
            }
        }
    };
    ($type:ty) => {
        impl TryInto<PgmqMessageNew> for $type {
            type Error = StoreErrorReport;
            fn try_into(self) -> Result<PgmqMessageNew, Self::Error> {
                Ok(PgmqMessageNew {
                    message: Some(Message(self.try_into()?)),
                    headers: crate::workflow_origin::headers(),
                    tenant_id: None,
                })
            }
        }

        impl TryInto<$type> for &PgmqMessage {
            type Error = StoreErrorReport;
            fn try_into(self) -> Result<$type, Self::Error> {
                let payload = &self
                    .message
                    .as_ref()
                    .ok_or(StoreError::ValueNotFound("Pgmq message".to_string()))?
                    .0;
                payload.try_into()
            }
        }
    };
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentRequestEvent {
    pub tenant_id: TenantId,
    pub invoice_id: InvoiceId,
    pub payment_method_id: CustomerPaymentMethodId,
    /// Provider-idempotency seed carried on the payload: a redelivery after a rolled-back
    /// charge reuses it so the provider dedupes instead of double-charging, while a fresh
    /// seed per enqueue keeps dunning rungs distinct (a per-invoice seed would dedupe rung 2
    /// onto rung 1). `serde(default)` lets pre-seed messages decode to `None`.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

impl PaymentRequestEvent {
    pub fn new(
        tenant_id: TenantId,
        invoice_id: InvoiceId,
        payment_method_id: CustomerPaymentMethodId,
    ) -> Self {
        Self {
            tenant_id,
            invoice_id,
            payment_method_id,
            idempotency_key: Some(Uuid::now_v7().to_string()),
        }
    }

    pub fn tenant_id(&self) -> TenantId {
        self.tenant_id
    }
}
json_value_serde!(PaymentRequestEvent);
derive_pgmq_message!(PaymentRequestEvent, tenant_id);

/// Inbound webhook event ready for async processing. The payload is not carried
/// here — it lives in object storage and is re-read by the worker via the
/// `webhook_in_event` row.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookInProcessEvent {
    /// Primary key of the `webhook_in_event` row (also the object-store uid).
    pub webhook_in_event_id: Uuid,
    pub tenant_id: TenantId,
}

impl WebhookInProcessEvent {
    pub fn new(webhook_in_event_id: Uuid, tenant_id: TenantId) -> Self {
        Self {
            webhook_in_event_id,
            tenant_id,
        }
    }

    pub fn tenant_id(&self) -> TenantId {
        self.tenant_id
    }
}
json_value_serde!(WebhookInProcessEvent);
derive_pgmq_message!(WebhookInProcessEvent, tenant_id);

/// Request to externally (VIES) verify a customer's VAT number. Enqueued from the
/// customer outbox on create/update, re-enqueued with a growing delay while VIES
/// is unreachable, and sent by the periodic revalidation worker. The worker
/// re-reads the customer as the source of truth and drops stale jobs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VatValidationRequestEvent {
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub vat_number: String,
    /// Failed attempts so far; indexes into the worker's retry-delay schedule.
    #[serde(default)]
    pub attempt: u32,
    /// Re-check of a number that may already hold a definitive VALID/INVALID
    /// status (periodic freshness pass). A VIES outage never downgrades those.
    #[serde(default)]
    pub revalidate: bool,
}

impl VatValidationRequestEvent {
    pub fn tenant_id(&self) -> TenantId {
        self.tenant_id
    }
}
json_value_serde!(VatValidationRequestEvent);
derive_pgmq_message!(VatValidationRequestEvent, tenant_id);

/// Retries of one `CustomerEmail` job, one budget per reason so a long wait for one
/// (a pending payment) never eats into another (the transport).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EmailSendAttempts {
    pub transport: u32,
    pub in_flight: u32,
    pub payment_pending: u32,
    pub pdf_missing: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SendEmailRequest {
    InvoiceReady {
        tenant_id: TenantId,
        invoicing_entity_id: InvoicingEntityId,
        invoice_id: InvoiceId,
        invoice_number: String,
        invoice_date: NaiveDate,
        invoice_due_date: NaiveDate,
        label: String,
        amount_due: i64,
        currency: String,
        company_name: String,
        logo_attachment_id: Option<StoredDocumentId>,
        invoicing_emails: Vec<String>,
        invoice_pdf_id: StoredDocumentId,
        // Audit rollup hints — the worker uses these to record an `email_sent`
        // activity on the invoice that also surfaces on the owning
        // customer/subscription timelines. `#[serde(default)]` so messages
        // enqueued before these fields existed still deserialize.
        #[serde(default)]
        agg_customer_id: Option<CustomerId>,
        #[serde(default)]
        agg_subscription_id: Option<SubscriptionId>,
    },

    InvoicePaid {
        tenant_id: TenantId,
        invoice_id: InvoiceId,
        invoicing_entity_id: InvoicingEntityId,
        invoice_number: String,
        invoice_date: NaiveDate,
        invoice_due_date: NaiveDate,
        label: String,
        amount_paid: i64,
        currency: String,
        company_name: String,
        logo_attachment_id: Option<StoredDocumentId>,
        invoicing_emails: Vec<String>,
        invoice_pdf_id: StoredDocumentId,
        receipt_pdf_id: Option<StoredDocumentId>,
        #[serde(default)]
        agg_customer_id: Option<CustomerId>,
        #[serde(default)]
        agg_subscription_id: Option<SubscriptionId>,
        // lines : Vec<InvoiceLine>, TODO
    },

    /// Slim on purpose: the worker reloads invoice/customer/entity/settings and re-checks
    /// state at send time. Replaces the fat per-kind variants, which stay one release.
    CustomerEmail {
        tenant_id: TenantId,
        kind: EmailKind,
        context: EmailContext,
        dedupe_key: String,
        #[serde(default)]
        resent_from: Option<EntityActivityId>,
        /// Operator-initiated without a `resent_from` row (a delivery-unknown resend).
        #[serde(default)]
        manual: bool,
        /// Replaces the shared `attempt` counter, which older messages still carry and serde
        /// ignores: those restart every budget from zero.
        #[serde(default)]
        attempts: EmailSendAttempts,
        /// Narrows the send to this one of the usual recipients (expired-link recovery).
        #[serde(default)]
        recipient: Option<String>,
    },

    /// Quote sent to recipient for signature
    QuoteReady {
        tenant_id: TenantId,
        quote_id: QuoteId,
        invoicing_entity_id: InvoicingEntityId,
        quote_number: String,
        expires_at: Option<NaiveDate>,
        company_name: String,
        logo_attachment_id: Option<StoredDocumentId>,
        /// Recipients to send the quote to
        recipient_emails: Vec<String>,
        /// Portal URL for signing the quote
        portal_url: String,
        /// Optional custom message from sender
        custom_message: Option<String>,
        /// Currency of the quote
        currency: String,
    },
    /// The one-time code a signer enters before signing a quote with a verified signature.
    QuoteSignatureCode {
        tenant_id: TenantId,
        quote_id: QuoteId,
        invoicing_entity_id: InvoicingEntityId,
        quote_number: String,
        company_name: String,
        recipient_email: String,
        code: String,
        expires_in_minutes: u32,
    },

    /// To one customer recipient once every party signed, with their own portal link.
    QuoteAccepted {
        tenant_id: TenantId,
        quote_id: QuoteId,
        invoicing_entity_id: InvoicingEntityId,
        quote_number: String,
        accepted_on: NaiveDate,
        recipient_email: String,
        portal_url: String,
    },

    /// To the quote's owner: the customer accepted it, or declined it (`reason` when given).
    QuoteOutcome {
        tenant_id: TenantId,
        quote_id: QuoteId,
        invoicing_entity_id: InvoicingEntityId,
        quote_number: String,
        customer_name: String,
        accepted: bool,
        reason: Option<String>,
        recipient_email: String,
    },

    /// To an account owner: a scheduled rollout waits for their decision on their accounts.
    RolloutReview {
        tenant_id: TenantId,
        rollout_id: common_domain::ids::RolloutId,
        invoicing_entity_id: InvoicingEntityId,
        rollout_name: String,
        accounts: u32,
        recipient_email: String,
        /// Past it, the review default decides; `accepts`: they move as proposed.
        #[serde(default)]
        due_on: Option<chrono::NaiveDate>,
        #[serde(default)]
        accepts: bool,
        #[serde(default)]
        reminder: bool,
    },

    /// A message in a quote's discussion, to the team (no portal link) or to a recipient.
    QuoteMessage {
        tenant_id: TenantId,
        quote_id: QuoteId,
        invoicing_entity_id: InvoicingEntityId,
        quote_number: String,
        company_name: String,
        customer_name: String,
        author_name: String,
        body: String,
        change_request: bool,
        recipient_email: String,
        portal_url: Option<String>,
    },

    /// Analytics alert fired — a concise notification mirroring the Slack/Discord
    /// summary that deep-links back to the in-app alerts feed. The full detail
    /// lives in `alert_event`; this carries only what the email needs so the
    /// worker never has to re-query.
    AlertTriggered {
        tenant_id: TenantId,
        alert_definition_id: AlertId,
        alert_name: String,
        metric_key: String,
        /// Display severity label: "INFO" / "WARNING" / "CRITICAL".
        severity: String,
        /// One-line human summary (same text the webhook channels post).
        summary: String,
        window_date: NaiveDate,
        /// Destination mailbox configured on the alert's email channel.
        recipient: String,
    },
    /// A scheduled SQL query ran: its CSV, or why it failed, for one of the schedule's recipients.
    SqlQueryResultReady {
        tenant_id: TenantId,
        saved_query_id: SqlQueryId,
        query_name: String,
        row_count: u64,
        truncated: bool,
        ran_at: chrono::NaiveDateTime,
        download_url: String,
        available_until: NaiveDate,
        recipient: String,
        /// Why the run produced no file; the email then says so instead of linking one.
        #[serde(default)]
        error: Option<String>,
    },
}
impl SendEmailRequest {
    pub fn tenant_id(&self) -> TenantId {
        match self {
            SendEmailRequest::InvoiceReady { tenant_id, .. }
            | SendEmailRequest::InvoicePaid { tenant_id, .. }
            | SendEmailRequest::CustomerEmail { tenant_id, .. }
            | SendEmailRequest::QuoteReady { tenant_id, .. }
            | SendEmailRequest::QuoteSignatureCode { tenant_id, .. }
            | SendEmailRequest::QuoteMessage { tenant_id, .. }
            | SendEmailRequest::QuoteAccepted { tenant_id, .. }
            | SendEmailRequest::QuoteOutcome { tenant_id, .. }
            | SendEmailRequest::RolloutReview { tenant_id, .. }
            | SendEmailRequest::AlertTriggered { tenant_id, .. }
            | SendEmailRequest::SqlQueryResultReady { tenant_id, .. } => *tenant_id,
        }
    }
}
json_value_serde!(SendEmailRequest);
derive_pgmq_message!(SendEmailRequest, tenant_id);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvoicePdfRequestEvent {
    #[serde(default)]
    pub tenant_id: Option<TenantId>,
    pub invoice_id: InvoiceId,
    pub is_accounting: bool,
}

impl InvoicePdfRequestEvent {
    pub fn new(tenant_id: TenantId, invoice_id: InvoiceId, is_accounting: bool) -> Self {
        Self {
            tenant_id: Some(tenant_id),
            invoice_id,
            is_accounting,
        }
    }

    pub fn tenant_id(&self) -> Option<TenantId> {
        self.tenant_id
    }
}
json_value_serde!(InvoicePdfRequestEvent);
derive_pgmq_message!(InvoicePdfRequestEvent, opt_tenant_id);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreditNotePdfRequestEvent {
    #[serde(default)]
    pub tenant_id: Option<TenantId>,
    pub credit_note_id: CreditNoteId,
}

impl CreditNotePdfRequestEvent {
    pub fn new(tenant_id: TenantId, credit_note_id: CreditNoteId) -> Self {
        Self {
            tenant_id: Some(tenant_id),
            credit_note_id,
        }
    }

    pub fn tenant_id(&self) -> Option<TenantId> {
        self.tenant_id
    }
}
json_value_serde!(CreditNotePdfRequestEvent);
derive_pgmq_message!(CreditNotePdfRequestEvent, opt_tenant_id);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum HubspotSyncRequestEvent {
    /// sync customer and everything related to it
    CustomerDomain(Box<HubspotSyncCustomerDomain>),
    /// sync subscription
    Subscription(Box<HubspotSyncSubscription>),
    /// sync event generated by an outbox event
    CustomerOutbox(Box<CustomerEvent>),
    /// sync event generated by an outbox event
    SubscriptionOutbox(Box<SubscriptionEvent>),
    /// sync custom properties
    CustomProperties(TenantId),
    /// push a quote's state to the deal it is linked to
    Quote(Box<HubspotSyncQuote>),
    /// push a customer's activation onto its company
    CustomerActivation(Box<HubspotSyncCustomerActivation>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubspotSyncCustomerActivation {
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub name: String,
    pub status: String,
    pub stage: Option<String>,
    pub activated_at: Option<chrono::NaiveDate>,
    pub first_paid_at: Option<chrono::NaiveDate>,
    pub stall_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubspotSyncQuote {
    pub id: QuoteId,
    pub tenant_id: TenantId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubspotSyncCustomerDomain {
    pub id: CustomerId,
    pub tenant_id: TenantId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HubspotSyncSubscription {
    pub id: SubscriptionId,
    pub tenant_id: TenantId,
}

impl HubspotSyncRequestEvent {
    pub fn tenant_id(&self) -> TenantId {
        match self {
            HubspotSyncRequestEvent::CustomerDomain(data) => data.tenant_id,
            HubspotSyncRequestEvent::Subscription(data) => data.tenant_id,
            HubspotSyncRequestEvent::CustomerOutbox(event) => event.tenant_id,
            HubspotSyncRequestEvent::SubscriptionOutbox(event) => event.tenant_id,
            HubspotSyncRequestEvent::CustomProperties(tenant_id) => *tenant_id,
            HubspotSyncRequestEvent::Quote(data) => data.tenant_id,
            HubspotSyncRequestEvent::CustomerActivation(data) => data.tenant_id,
        }
    }
}
json_value_serde!(HubspotSyncRequestEvent);
derive_pgmq_message!(HubspotSyncRequestEvent, tenant_id);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PennylaneSyncRequestEvent {
    /// sync customer
    Customer(Box<PennylaneSyncCustomer>),
    /// sync invoice
    Invoice(Box<PennylaneSyncInvoice>),
    /// sync credit note
    CreditNote(Box<PennylaneSyncCreditNote>),
    /// sync event generated by an outbox event
    CustomerOutbox(Box<CustomerEvent>),
}

impl PennylaneSyncRequestEvent {
    pub fn tenant_id(&self) -> TenantId {
        match self {
            PennylaneSyncRequestEvent::CustomerOutbox(event) => event.tenant_id,
            PennylaneSyncRequestEvent::Customer(event) => event.tenant_id,
            PennylaneSyncRequestEvent::Invoice(event) => event.tenant_id,
            PennylaneSyncRequestEvent::CreditNote(event) => event.tenant_id,
        }
    }
}
json_value_serde!(PennylaneSyncRequestEvent);
derive_pgmq_message!(PennylaneSyncRequestEvent, tenant_id);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PennylaneSyncCustomer {
    pub id: CustomerId,
    pub tenant_id: TenantId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PennylaneSyncInvoice {
    pub id: InvoiceId,
    pub tenant_id: TenantId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PennylaneSyncCreditNote {
    pub id: CreditNoteId,
    pub tenant_id: TenantId,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum QuoteConversionRequestEvent {
    QuoteAccepted(Box<QuoteAcceptedEvent>),
}

impl QuoteConversionRequestEvent {
    pub fn tenant_id(&self) -> TenantId {
        match self {
            QuoteConversionRequestEvent::QuoteAccepted(event) => event.tenant_id,
        }
    }
}
json_value_serde!(QuoteConversionRequestEvent);
derive_pgmq_message!(QuoteConversionRequestEvent, tenant_id);

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::pgmq::{MessageId, ReadCt};

    fn epoch() -> NaiveDateTime {
        chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc()
    }

    #[test]
    fn webhook_in_process_event_pgmq_roundtrip() {
        let webhook_in_event_id = Uuid::from_u128(0x1234);
        let tenant_id = TenantId::from(Uuid::from_u128(0x5678));
        let event = WebhookInProcessEvent::new(webhook_in_event_id, tenant_id);

        // Encode to a pgmq message. tenant_id is surfaced for header routing.
        let msg_new: PgmqMessageNew = event.try_into().expect("encode to PgmqMessageNew");
        assert_eq!(msg_new.tenant_id, Some(tenant_id));

        // Decode back from the message the worker would read off the queue.
        let pgmq_msg = PgmqMessage {
            msg_id: MessageId(1),
            message: msg_new.message,
            headers: msg_new.headers,
            read_ct: ReadCt(0),
            enqueued_at: epoch(),
        };

        let decoded: WebhookInProcessEvent =
            (&pgmq_msg).try_into().expect("decode from PgmqMessage");
        assert_eq!(decoded.webhook_in_event_id, webhook_in_event_id);
        assert_eq!(decoded.tenant_id, tenant_id);
    }

    #[test]
    fn webhook_in_process_event_decode_fails_on_empty_message() {
        let pgmq_msg = PgmqMessage {
            msg_id: MessageId(1),
            message: None,
            headers: None,
            read_ct: ReadCt(0),
            enqueued_at: epoch(),
        };

        let decoded: Result<WebhookInProcessEvent, _> = (&pgmq_msg).try_into();
        assert!(decoded.is_err());
    }

    fn payment_request_event() -> PaymentRequestEvent {
        use common_domain::ids::BaseId;
        PaymentRequestEvent::new(
            TenantId::new(),
            InvoiceId::new(),
            CustomerPaymentMethodId::new(),
        )
    }

    /// The seed exists and survives the pgmq encode/decode a redelivery goes through.
    /// This is the double-charge guard: the redelivered attempt reuses the same seed,
    /// so the provider idempotency key is identical and the charge is deduped, not repeated.
    #[test]
    fn payment_request_event_pgmq_roundtrip_preserves_idempotency_key() {
        let event = payment_request_event();
        let seed = event.idempotency_key.clone();
        assert!(seed.is_some(), "new() must mint an idempotency seed");

        let msg_new: PgmqMessageNew = event.try_into().expect("encode to PgmqMessageNew");
        let pgmq_msg = PgmqMessage {
            msg_id: MessageId(1),
            message: msg_new.message,
            headers: msg_new.headers,
            read_ct: ReadCt(0),
            enqueued_at: epoch(),
        };

        let decoded: PaymentRequestEvent = (&pgmq_msg).try_into().expect("decode from PgmqMessage");
        assert_eq!(decoded.idempotency_key, seed);
    }

    /// Each enqueue mints a fresh seed, so successive dunning rungs get distinct provider
    /// keys — a per-invoice seed would make rung 2 dedupe onto rung 1's failure and never
    /// re-present.
    #[test]
    fn payment_request_event_new_mints_a_distinct_seed_each_time() {
        assert_ne!(
            payment_request_event().idempotency_key,
            payment_request_event().idempotency_key
        );
    }

    /// A message enqueued before the seed field existed (its payload omits `idempotency_key`)
    /// still decodes — to `None`, which falls back to the per-transaction key. Without the
    /// `serde(default)` this would fail to deserialize and dead-letter in-flight messages.
    #[test]
    fn payment_request_event_decodes_legacy_payload_without_seed() {
        let mut value: serde_json::Value =
            (&payment_request_event()).try_into().expect("serialize");
        value
            .as_object_mut()
            .unwrap()
            .remove("idempotency_key")
            .expect("seed was present before removal");

        let decoded: PaymentRequestEvent = (&value).try_into().expect("decode legacy payload");
        assert_eq!(decoded.idempotency_key, None);
    }

    /// A `CustomerEmail` enqueued with the old shared `attempt` counter still decodes.
    #[test]
    fn customer_email_decodes_legacy_attempt_counter() {
        use common_domain::ids::BaseId;
        let event = SendEmailRequest::CustomerEmail {
            tenant_id: TenantId::new(),
            kind: EmailKind::InvoiceReady,
            context: EmailContext::Invoice {
                invoice_id: InvoiceId::new(),
            },
            dedupe_key: "invoice_ready:x".to_string(),
            resent_from: None,
            manual: false,
            attempts: EmailSendAttempts {
                transport: 2,
                ..Default::default()
            },
            recipient: None,
        };
        let mut value: serde_json::Value = (&event).try_into().expect("serialize");
        let fields = value["CustomerEmail"].as_object_mut().unwrap();
        fields.remove("attempts").expect("attempts serialized");
        fields.insert("attempt".to_string(), serde_json::json!(7));

        let decoded: SendEmailRequest = (&value).try_into().expect("decode legacy payload");
        let SendEmailRequest::CustomerEmail { attempts, .. } = decoded else {
            panic!("wrong variant");
        };
        assert_eq!(attempts, EmailSendAttempts::default());
    }
}
