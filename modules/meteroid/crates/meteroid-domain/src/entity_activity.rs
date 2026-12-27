use chrono::NaiveDateTime;
use common_domain::ids::{BaseId, CustomerId, EntityActivityId, SubscriptionId, TenantId};
use diesel_models::entity_activity::{EntityActivityRow, EntityActivityRowNew};
use o2o::o2o;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};
use uuid::Uuid;

pub use common_domain::actor::{Actor, ActorType};

use crate::outbox_event::OutboxEvent;

#[derive(Debug, Clone, Copy, Display, EnumString, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[strum(serialize_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum EntityType {
    AddOn,
    BillableMetric,
    Coupon,
    ApiToken,
    Connector,
    CreditNote,
    Customer,
    Feature,
    Invoice,
    InvoicingEntity,
    PaymentReminderSequence,
    PaymentTransaction,
    Plan,
    Product,
    Quote,
    RateCard,
    Subscription,
    Tenant,
    User,
    WebhookEndpoint,
}

impl EntityType {
    pub fn id_as_proto(&self, raw: uuid::Uuid) -> String {
        use common_domain::ids::*;
        match self {
            Self::AddOn => AddOnId::from(raw).as_base62(),
            Self::BillableMetric => BillableMetricId::from(raw).as_base62(),
            Self::Connector => ConnectorId::from(raw).as_base62(),
            Self::Coupon => CouponId::from(raw).as_base62(),
            Self::CreditNote => CreditNoteId::from(raw).as_base62(),
            Self::Customer => CustomerId::from(raw).as_base62(),
            Self::Feature => FeatureId::from(raw).as_base62(),
            Self::Invoice => InvoiceId::from(raw).as_base62(),
            Self::InvoicingEntity => InvoicingEntityId::from(raw).as_base62(),
            Self::PaymentReminderSequence => PaymentReminderSequenceId::from(raw).as_base62(),
            Self::PaymentTransaction => PaymentTransactionId::from(raw).as_base62(),
            Self::Plan => PlanId::from(raw).as_base62(),
            Self::Product => ProductId::from(raw).as_base62(),
            Self::Quote => QuoteId::from(raw).as_base62(),
            Self::RateCard => RateCardId::from(raw).as_base62(),
            Self::Subscription => SubscriptionId::from(raw).as_base62(),
            Self::Tenant => TenantId::from(raw).as_base62(),
            Self::ApiToken => common_domain::ids::ApiTokenId::from(raw).as_base62(),
            Self::User => common_domain::ids::UserId::from(raw).as_base62(),
            Self::WebhookEndpoint => raw.to_string(),
        }
    }

    /// Whether `resolve_entity_names` can look this type up. Types outside this set
    /// have no name to resolve, so a missing name says nothing about their existence.
    pub fn resolves_display_name(&self) -> bool {
        matches!(
            self,
            Self::AddOn
                | Self::BillableMetric
                | Self::Coupon
                | Self::CreditNote
                | Self::Customer
                | Self::Invoice
                | Self::Plan
                | Self::Product
                | Self::Quote
                | Self::RateCard
                | Self::Subscription
        )
    }

    pub fn parse_id_proto(&self, raw: &str) -> Result<uuid::Uuid, String> {
        use common_domain::ids::*;
        use std::str::FromStr;
        match self {
            Self::AddOn => AddOnId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::BillableMetric => BillableMetricId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Connector => ConnectorId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Coupon => CouponId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::CreditNote => CreditNoteId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Customer => CustomerId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Invoice => InvoiceId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::InvoicingEntity => InvoicingEntityId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::PaymentReminderSequence => PaymentReminderSequenceId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::PaymentTransaction => PaymentTransactionId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Plan => PlanId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Feature => FeatureId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Product => ProductId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Quote => QuoteId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::RateCard => RateCardId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Subscription => SubscriptionId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::Tenant => TenantId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::ApiToken => common_domain::ids::ApiTokenId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::User => common_domain::ids::UserId::from_str(raw)
                .map(|i| i.as_uuid())
                .map_err(|e| e.to_string()),
            Self::WebhookEndpoint => uuid::Uuid::parse_str(raw).map_err(|e| e.to_string()),
        }
    }
}

/// Builds the client-facing actor id string from the stored columns: UUID-keyed
/// actors become their prefixed base62 id, `QuoteRecipient` surfaces its alias,
/// `System` has none.
pub fn actor_id_as_proto(
    actor_type: ActorType,
    actor_uuid: Option<Uuid>,
    actor_alias: Option<&str>,
) -> Option<String> {
    use common_domain::ids::*;
    match actor_type {
        ActorType::User => actor_uuid.map(|u| UserId::from(u).as_base62()),
        ActorType::ApiToken => actor_uuid.map(|u| ApiTokenId::from(u).as_base62()),
        ActorType::Customer => actor_uuid.map(|u| CustomerId::from(u).as_base62()),
        ActorType::OAuthApp => actor_uuid.map(|u| OAuthAppId::from(u).as_base62()),
        ActorType::Workflow => actor_uuid.map(|u| WorkflowId::from(u).as_base62()),
        ActorType::QuoteRecipient => actor_alias.map(|s| s.to_string()),
        ActorType::System => None,
    }
}

/// Stable strings — renames are a breaking API change. Format: <entity>.<verb>.
#[derive(Debug, Clone, Copy, Display, EnumString, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ActivityType {
    #[strum(serialize = "customer.created")]
    #[serde(rename = "customer.created")]
    CustomerCreated,
    #[strum(serialize = "customer.updated")]
    #[serde(rename = "customer.updated")]
    CustomerUpdated,
    #[strum(serialize = "customer.archived")]
    #[serde(rename = "customer.archived")]
    CustomerArchived,
    #[strum(serialize = "customer.unarchived")]
    #[serde(rename = "customer.unarchived")]
    CustomerUnarchived,

    #[strum(serialize = "billable_metric.created")]
    #[serde(rename = "billable_metric.created")]
    BillableMetricCreated,
    #[strum(serialize = "billable_metric.updated")]
    #[serde(rename = "billable_metric.updated")]
    BillableMetricUpdated,
    #[strum(serialize = "billable_metric.archived")]
    #[serde(rename = "billable_metric.archived")]
    BillableMetricArchived,

    #[strum(serialize = "invoice.created")]
    #[serde(rename = "invoice.created")]
    InvoiceCreated,
    #[strum(serialize = "invoice.finalized")]
    #[serde(rename = "invoice.finalized")]
    InvoiceFinalized,
    #[strum(serialize = "invoice.paid")]
    #[serde(rename = "invoice.paid")]
    InvoicePaid,
    #[strum(serialize = "invoice.voided")]
    #[serde(rename = "invoice.voided")]
    InvoiceVoided,
    #[strum(serialize = "invoice.closed")]
    #[serde(rename = "invoice.closed")]
    InvoiceClosed,
    /// An issued invoice written off: nothing more is collected on it.
    #[strum(serialize = "invoice.marked_uncollectible")]
    #[serde(rename = "invoice.marked_uncollectible")]
    InvoiceMarkedUncollectible,
    #[strum(serialize = "invoice.consolidated")]
    #[serde(rename = "invoice.consolidated")]
    InvoiceConsolidated,
    #[strum(serialize = "invoice.deleted")]
    #[serde(rename = "invoice.deleted")]
    InvoiceDeleted,
    /// A customer's own change left its invoice a draft for the team to review (R-166).
    #[strum(serialize = "invoice.awaiting_review")]
    #[serde(rename = "invoice.awaiting_review")]
    InvoiceAwaitingReview,
    /// A payment paid a written-off invoice in full: the write-off is reversed (R-216).
    #[strum(serialize = "invoice.write_off_reversed")]
    #[serde(rename = "invoice.write_off_reversed")]
    InvoiceWriteOffReversed,

    #[strum(serialize = "credit_note.created")]
    #[serde(rename = "credit_note.created")]
    CreditNoteCreated,
    #[strum(serialize = "credit_note.finalized")]
    #[serde(rename = "credit_note.finalized")]
    CreditNoteFinalized,
    #[strum(serialize = "credit_note.voided")]
    #[serde(rename = "credit_note.voided")]
    CreditNoteVoided,

    #[strum(serialize = "subscription.created")]
    #[serde(rename = "subscription.created")]
    SubscriptionCreated,

    #[strum(serialize = "quote.created")]
    #[serde(rename = "quote.created")]
    QuoteCreated,
    #[strum(serialize = "quote.updated")]
    #[serde(rename = "quote.updated")]
    QuoteUpdated,
    #[strum(serialize = "quote.accepted")]
    #[serde(rename = "quote.accepted")]
    QuoteAccepted,
    #[strum(serialize = "quote.converted")]
    #[serde(rename = "quote.converted")]
    QuoteConverted,

    #[strum(serialize = "plan.created")]
    #[serde(rename = "plan.created")]
    PlanCreated,
    #[strum(serialize = "plan.published")]
    #[serde(rename = "plan.published")]
    PlanPublished,
    #[strum(serialize = "plan.archived")]
    #[serde(rename = "plan.archived")]
    PlanArchived,

    #[strum(serialize = "product.created")]
    #[serde(rename = "product.created")]
    ProductCreated,
    #[strum(serialize = "product.updated")]
    #[serde(rename = "product.updated")]
    ProductUpdated,
    #[strum(serialize = "product.archived")]
    #[serde(rename = "product.archived")]
    ProductArchived,

    #[strum(serialize = "feature.created")]
    #[serde(rename = "feature.created")]
    FeatureCreated,
    #[strum(serialize = "feature.enabled")]
    #[serde(rename = "feature.enabled")]
    FeatureEnabled,
    #[strum(serialize = "feature.disabled")]
    #[serde(rename = "feature.disabled")]
    FeatureDisabled,
    #[strum(serialize = "feature.archived")]
    #[serde(rename = "feature.archived")]
    FeatureArchived,
    #[strum(serialize = "feature.unarchived")]
    #[serde(rename = "feature.unarchived")]
    FeatureUnarchived,

    #[strum(serialize = "coupon.created")]
    #[serde(rename = "coupon.created")]
    CouponCreated,
    #[strum(serialize = "coupon.updated")]
    #[serde(rename = "coupon.updated")]
    CouponUpdated,
    #[strum(serialize = "coupon.archived")]
    #[serde(rename = "coupon.archived")]
    CouponArchived,

    #[strum(serialize = "rate_card.created")]
    #[serde(rename = "rate_card.created")]
    RateCardCreated,
    /// A batch of rates and removals: `metadata` is a
    /// [`crate::rate_cards::RateCardRatesChanged`].
    #[strum(serialize = "rate_card.rates_changed")]
    #[serde(rename = "rate_card.rates_changed")]
    RateCardRatesChanged,
    /// A price card's pending changes from its price source, approved: `metadata` is a
    /// [`crate::rate_card_sync::SourceChangesApproved`].
    #[strum(serialize = "rate_card.source_changes_approved")]
    #[serde(rename = "rate_card.source_changes_approved")]
    RateCardSourceChangesApproved,

    #[strum(serialize = "add_on.created")]
    #[serde(rename = "add_on.created")]
    AddOnCreated,
    #[strum(serialize = "add_on.updated")]
    #[serde(rename = "add_on.updated")]
    AddOnUpdated,
    #[strum(serialize = "add_on.archived")]
    #[serde(rename = "add_on.archived")]
    AddOnArchived,

    #[strum(serialize = "customer.logged_in")]
    #[serde(rename = "customer.logged_in")]
    CustomerPortalLoggedIn,

    /// On the customer: `metadata` is `{ "feature_request_id", "source", "status", "features" }`.
    #[strum(serialize = "feature_request.created")]
    #[serde(rename = "feature_request.created")]
    FeatureRequestCreated,
    /// On the customer: as created, with `note` and the overrides granted (`granted`).
    #[strum(serialize = "feature_request.resolved")]
    #[serde(rename = "feature_request.resolved")]
    FeatureRequestResolved,

    #[strum(serialize = "quote.published")]
    #[serde(rename = "quote.published")]
    QuotePublished,
    #[strum(serialize = "quote.declined")]
    #[serde(rename = "quote.declined")]
    QuoteDeclined,
    #[strum(serialize = "quote.viewed")]
    #[serde(rename = "quote.viewed")]
    QuoteViewed,
    #[strum(serialize = "quote.signature_added")]
    #[serde(rename = "quote.signature_added")]
    QuoteSignatureAdded,
    #[strum(serialize = "quote.cancelled")]
    #[serde(rename = "quote.cancelled")]
    QuoteCancelled,
    #[strum(serialize = "quote.expired")]
    #[serde(rename = "quote.expired")]
    QuoteExpired,
    #[strum(serialize = "quote.sent")]
    #[serde(rename = "quote.sent")]
    QuoteSent,
    #[strum(serialize = "quote.revised")]
    #[serde(rename = "quote.revised")]
    QuoteRevised,
    #[strum(serialize = "quote.countersigned")]
    #[serde(rename = "quote.countersigned")]
    QuoteCountersigned,
    #[strum(serialize = "quote.approval_requested")]
    #[serde(rename = "quote.approval_requested")]
    QuoteApprovalRequested,
    #[strum(serialize = "quote.approved")]
    #[serde(rename = "quote.approved")]
    QuoteApproved,
    #[strum(serialize = "quote.approval_rejected")]
    #[serde(rename = "quote.approval_rejected")]
    QuoteApprovalRejected,

    #[strum(serialize = "subscription.paused")]
    #[serde(rename = "subscription.paused")]
    SubscriptionPaused,
    #[strum(serialize = "subscription.cancellation_scheduled")]
    #[serde(rename = "subscription.cancellation_scheduled")]
    SubscriptionCancellationScheduled,
    #[strum(serialize = "subscription.cancelled")]
    #[serde(rename = "subscription.cancelled")]
    SubscriptionCancelled,
    #[strum(serialize = "subscription.cancellation_undone")]
    #[serde(rename = "subscription.cancellation_undone")]
    SubscriptionCancellationUndone,
    #[strum(serialize = "subscription.coupon_applied")]
    #[serde(rename = "subscription.coupon_applied")]
    SubscriptionCouponApplied,
    #[strum(serialize = "subscription.offer_applied")]
    #[serde(rename = "subscription.offer_applied")]
    SubscriptionOfferApplied,
    #[strum(serialize = "subscription.grant_ended")]
    #[serde(rename = "subscription.grant_ended")]
    SubscriptionGrantEnded,
    #[strum(serialize = "subscription.plan_change_scheduled")]
    #[serde(rename = "subscription.plan_change_scheduled")]
    SubscriptionPlanChangeScheduled,
    #[strum(serialize = "subscription.plan_change_cancelled")]
    #[serde(rename = "subscription.plan_change_cancelled")]
    SubscriptionPlanChangeCancelled,
    #[strum(serialize = "subscription.plan_changed")]
    #[serde(rename = "subscription.plan_changed")]
    SubscriptionPlanChanged,
    #[strum(serialize = "subscription.amendment_scheduled")]
    #[serde(rename = "subscription.amendment_scheduled")]
    SubscriptionAmendmentScheduled,
    #[strum(serialize = "subscription.amendment_cancelled")]
    #[serde(rename = "subscription.amendment_cancelled")]
    SubscriptionAmendmentCancelled,
    #[strum(serialize = "subscription.amended")]
    #[serde(rename = "subscription.amended")]
    SubscriptionAmended,
    #[strum(serialize = "subscription.slots_changed")]
    #[serde(rename = "subscription.slots_changed")]
    SubscriptionSlotsChanged,
    /// A seat change waiting for the period's end: `subscription.slots_changed` follows once it
    /// applies.
    #[strum(serialize = "subscription.slots_change_scheduled")]
    #[serde(rename = "subscription.slots_change_scheduled")]
    SubscriptionSlotsChangeScheduled,
    #[strum(serialize = "subscription.slots_change_cancelled")]
    #[serde(rename = "subscription.slots_change_cancelled")]
    SubscriptionSlotsChangeCancelled,
    /// A trial ending without a payment method could not cancel or switch as set: it was left
    /// awaiting payment.
    #[strum(serialize = "subscription.trial_end_action_failed")]
    #[serde(rename = "subscription.trial_end_action_failed")]
    SubscriptionTrialEndActionFailed,

    #[strum(serialize = "plan.draft_discarded")]
    #[serde(rename = "plan.draft_discarded")]
    PlanDraftDiscarded,

    #[strum(serialize = "api_token.created")]
    #[serde(rename = "api_token.created")]
    ApiTokenCreated,
    #[strum(serialize = "api_token.revoked")]
    #[serde(rename = "api_token.revoked")]
    ApiTokenRevoked,
    /// The key may now run SQL over the REST API (EE intelligence module).
    #[strum(serialize = "api_token.sql_access_granted")]
    #[serde(rename = "api_token.sql_access_granted")]
    ApiTokenSqlAccessGranted,
    #[strum(serialize = "api_token.sql_access_revoked")]
    #[serde(rename = "api_token.sql_access_revoked")]
    ApiTokenSqlAccessRevoked,

    #[strum(serialize = "connector.connected")]
    #[serde(rename = "connector.connected")]
    ConnectorConnected,
    /// Hard delete, before soft deletion existed. Kept for old audit rows.
    #[strum(serialize = "connector.disconnected")]
    #[serde(rename = "connector.disconnected")]
    ConnectorDisconnected,
    #[strum(serialize = "connector.disabled")]
    #[serde(rename = "connector.disabled")]
    ConnectorDisabled,
    #[strum(serialize = "connector.enabled")]
    #[serde(rename = "connector.enabled")]
    ConnectorEnabled,
    #[strum(serialize = "connector.deleted")]
    #[serde(rename = "connector.deleted")]
    ConnectorDeleted,
    /// `metadata`: `{ "provider", "alias", "from_key_hint", "to_key_hint" }`.
    #[strum(serialize = "connector.credentials_updated")]
    #[serde(rename = "connector.credentials_updated")]
    ConnectorCredentialsUpdated,

    /// `metadata`: `{ "field", "from", "to" }`.
    #[strum(serialize = "entity.field_changed")]
    #[serde(rename = "entity.field_changed")]
    FieldChanged,

    /// `metadata`: `{ "changes": [{"field", "from", "to"}, ...] }`.
    #[strum(serialize = "entity.updated")]
    #[serde(rename = "entity.updated")]
    EntityUpdated,

    /// `metadata`: `{ "kind", "recipients", "subject", "preview" }`.
    #[strum(serialize = "entity.email_sent")]
    #[serde(rename = "entity.email_sent")]
    EmailSent,
    #[strum(serialize = "entity.email_resent")]
    #[serde(rename = "entity.email_resent")]
    EmailResent,
    #[strum(serialize = "entity.email_delivery_unknown")]
    #[serde(rename = "entity.email_delivery_unknown")]
    EmailDeliveryUnknown,
    /// `metadata`: `{ "kind", "reason" }`.
    #[strum(serialize = "entity.email_skipped")]
    #[serde(rename = "entity.email_skipped")]
    EmailSkipped,

    #[strum(serialize = "reminder_sequence.created")]
    #[serde(rename = "reminder_sequence.created")]
    ReminderSequenceCreated,
    #[strum(serialize = "reminder_sequence.updated")]
    #[serde(rename = "reminder_sequence.updated")]
    ReminderSequenceUpdated,
    #[strum(serialize = "reminder_sequence.archived")]
    #[serde(rename = "reminder_sequence.archived")]
    ReminderSequenceArchived,
    /// Usage events voided together from the web app; the tenant is the entity.
    #[strum(serialize = "usage_events.voided")]
    #[serde(rename = "usage_events.voided")]
    UsageEventsVoided,
    /// One usage event voided or amended through the API; the tenant is the entity.
    #[strum(serialize = "usage_event.voided")]
    #[serde(rename = "usage_event.voided")]
    UsageEventVoided,
    #[strum(serialize = "usage_event.amended")]
    #[serde(rename = "usage_event.amended")]
    UsageEventAmended,
    /// A module turned on or off for the tenant, the tenant being the entity; `metadata` names
    /// the module.
    #[strum(serialize = "tenant.module_enabled")]
    #[serde(rename = "tenant.module_enabled")]
    TenantModuleEnabled,
    #[strum(serialize = "tenant.module_disabled")]
    #[serde(rename = "tenant.module_disabled")]
    TenantModuleDisabled,

    #[strum(serialize = "payment_reminder.enrolled")]
    #[serde(rename = "payment_reminder.enrolled")]
    PaymentReminderEnrolled,
    #[strum(serialize = "payment_reminder.not_enrolled")]
    #[serde(rename = "payment_reminder.not_enrolled")]
    PaymentReminderNotEnrolled,
    #[strum(serialize = "payment_reminder.step_executed")]
    #[serde(rename = "payment_reminder.step_executed")]
    PaymentReminderStepExecuted,
    /// `metadata`: `{ "reason" }`.
    #[strum(serialize = "payment_reminder.skipped")]
    #[serde(rename = "payment_reminder.skipped")]
    PaymentReminderSkipped,
    #[strum(serialize = "payment_reminder.completed")]
    #[serde(rename = "payment_reminder.completed")]
    PaymentReminderCompleted,
    #[strum(serialize = "payment_reminder.paused")]
    #[serde(rename = "payment_reminder.paused")]
    PaymentReminderPaused,
    #[strum(serialize = "payment_reminder.resumed")]
    #[serde(rename = "payment_reminder.resumed")]
    PaymentReminderResumed,
    #[strum(serialize = "payment_reminder.stopped")]
    #[serde(rename = "payment_reminder.stopped")]
    PaymentReminderStopped,
    #[strum(serialize = "payment_reminder.restarted")]
    #[serde(rename = "payment_reminder.restarted")]
    PaymentReminderRestarted,

    /// `metadata`: `{ "amount", "currency", "reason", "checkout_session_id" }`.
    #[strum(serialize = "checkout.payment_kept_as_credit")]
    #[serde(rename = "checkout.payment_kept_as_credit")]
    CheckoutPaymentKeptAsCredit,
}

#[derive(Debug, Clone)]
pub struct Activity {
    pub activity_type: ActivityType,
    pub entity_type: EntityType,
    pub entity_id: Uuid,
    pub metadata: Option<serde_json::Value>,
    /// Denormalized rollup refs so child events (invoice, credit_note, ...) surface
    /// on the customer/subscription timeline. CHECK constraint forbids setting these
    /// when the entity itself is the customer/subscription.
    pub agg_customer_id: Option<common_domain::ids::CustomerId>,
    pub agg_subscription_id: Option<common_domain::ids::SubscriptionId>,
}

impl Activity {
    pub fn new(activity_type: ActivityType, entity_type: EntityType, entity_id: Uuid) -> Self {
        Self {
            activity_type,
            entity_type,
            entity_id,
            metadata: None,
            agg_customer_id: None,
            agg_subscription_id: None,
        }
    }

    pub fn with_metadata(mut self, metadata: serde_json::Value) -> Self {
        self.metadata = Some(metadata);
        self
    }

    pub fn agg_customer(mut self, id: common_domain::ids::CustomerId) -> Self {
        self.agg_customer_id = Some(id);
        self
    }

    pub fn agg_subscription(mut self, id: common_domain::ids::SubscriptionId) -> Self {
        self.agg_subscription_id = Some(id);
        self
    }
}

/// `Outbox` writes the outbox row plus (if mappable) the derived audit row.
/// `Activity` writes the audit row only.
pub enum AuditInput {
    Outbox(OutboxEvent),
    Activity(Activity),
}

impl From<OutboxEvent> for AuditInput {
    fn from(e: OutboxEvent) -> Self {
        Self::Outbox(e)
    }
}

impl From<Activity> for AuditInput {
    fn from(a: Activity) -> Self {
        Self::Activity(a)
    }
}

/// Registry of which outbox events surface in the user-facing audit feed.
/// Returns None for internal pipeline events.
impl From<&OutboxEvent> for Option<Activity> {
    fn from(event: &OutboxEvent) -> Self {
        let activity = match event {
            OutboxEvent::CustomerCreated(e) => Activity::new(
                ActivityType::CustomerCreated,
                EntityType::Customer,
                e.customer_id.as_uuid(),
            ),
            OutboxEvent::CustomerUpdated(e) => Activity::new(
                ActivityType::CustomerUpdated,
                EntityType::Customer,
                e.customer_id.as_uuid(),
            ),
            OutboxEvent::BillableMetricCreated(e) => Activity::new(
                ActivityType::BillableMetricCreated,
                EntityType::BillableMetric,
                e.metric_id.as_uuid(),
            ),
            OutboxEvent::BillableMetricUpdated(e) => Activity::new(
                ActivityType::BillableMetricUpdated,
                EntityType::BillableMetric,
                e.metric_id.as_uuid(),
            ),
            OutboxEvent::BillableMetricArchived(e) => Activity::new(
                ActivityType::BillableMetricArchived,
                EntityType::BillableMetric,
                e.metric_id.as_uuid(),
            ),
            OutboxEvent::InvoiceCreated(e) => {
                let mut a = Activity::new(
                    ActivityType::InvoiceCreated,
                    EntityType::Invoice,
                    e.invoice_id.as_uuid(),
                )
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::InvoiceFinalized(e) => {
                let mut a = Activity::new(
                    ActivityType::InvoiceFinalized,
                    EntityType::Invoice,
                    e.invoice_id.as_uuid(),
                )
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::InvoicePaid(e) => {
                let mut a = Activity::new(
                    ActivityType::InvoicePaid,
                    EntityType::Invoice,
                    e.invoice_id.as_uuid(),
                )
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::InvoiceVoided(e) => {
                let mut a = Activity::new(
                    ActivityType::InvoiceVoided,
                    EntityType::Invoice,
                    e.invoice_id.as_uuid(),
                )
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::InvoiceClosed(e) => {
                // A waived draft forgives what it held: the amount stays on record (R-124).
                let mut a = Activity::new(
                    ActivityType::InvoiceClosed,
                    EntityType::Invoice,
                    e.invoice_id.as_uuid(),
                )
                .with_metadata(serde_json::json!({ "total": e.total, "currency": e.currency }))
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::InvoiceMarkedUncollectible(e) => {
                let mut a = Activity::new(
                    ActivityType::InvoiceMarkedUncollectible,
                    EntityType::Invoice,
                    e.invoice_id.as_uuid(),
                )
                .with_metadata(serde_json::json!({ "total": e.total, "currency": e.currency }))
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::CreditNoteCreated(e) => {
                let mut a = Activity::new(
                    ActivityType::CreditNoteCreated,
                    EntityType::CreditNote,
                    e.credit_note_id.as_uuid(),
                )
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::CreditNoteFinalized(e) => {
                let mut a = Activity::new(
                    ActivityType::CreditNoteFinalized,
                    EntityType::CreditNote,
                    e.credit_note_id.as_uuid(),
                )
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::CreditNoteVoided(e) => {
                let mut a = Activity::new(
                    ActivityType::CreditNoteVoided,
                    EntityType::CreditNote,
                    e.credit_note_id.as_uuid(),
                )
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            OutboxEvent::SubscriptionCreated(e) => Activity::new(
                ActivityType::SubscriptionCreated,
                EntityType::Subscription,
                e.subscription_id.as_uuid(),
            )
            .agg_customer(e.customer_id),
            OutboxEvent::QuoteAccepted(e) => Activity::new(
                ActivityType::QuoteAccepted,
                EntityType::Quote,
                e.quote_id.as_uuid(),
            )
            .agg_customer(e.customer_id),
            OutboxEvent::QuoteConverted(e) => {
                let activity = Activity::new(
                    ActivityType::QuoteConverted,
                    EntityType::Quote,
                    e.quote_id.as_uuid(),
                )
                .agg_customer(e.customer_id)
                .agg_subscription(e.subscription_id);
                if e.adjustments.is_empty() {
                    activity
                } else {
                    activity.with_metadata(serde_json::json!({ "adjustments": e.adjustments }))
                }
            }
            OutboxEvent::PlanCreated(e) => Activity::new(
                ActivityType::PlanCreated,
                EntityType::Plan,
                e.plan_id.as_uuid(),
            ),
            OutboxEvent::PlanPublished(e) => Activity::new(
                ActivityType::PlanPublished,
                EntityType::Plan,
                e.plan_id.as_uuid(),
            ),
            OutboxEvent::PlanArchived(e) => Activity::new(
                ActivityType::PlanArchived,
                EntityType::Plan,
                e.plan_id.as_uuid(),
            ),
            OutboxEvent::ProductCreated(e) => Activity::new(
                ActivityType::ProductCreated,
                EntityType::Product,
                e.product_id.as_uuid(),
            ),
            OutboxEvent::ProductUpdated(e) => Activity::new(
                ActivityType::ProductUpdated,
                EntityType::Product,
                e.product_id.as_uuid(),
            ),
            OutboxEvent::ProductArchived(e) => Activity::new(
                ActivityType::ProductArchived,
                EntityType::Product,
                e.product_id.as_uuid(),
            ),
            OutboxEvent::CouponCreated(e) => Activity::new(
                ActivityType::CouponCreated,
                EntityType::Coupon,
                e.coupon_id.as_uuid(),
            ),
            OutboxEvent::CouponUpdated(e) => Activity::new(
                ActivityType::CouponUpdated,
                EntityType::Coupon,
                e.coupon_id.as_uuid(),
            ),
            OutboxEvent::CouponArchived(e) => Activity::new(
                ActivityType::CouponArchived,
                EntityType::Coupon,
                e.coupon_id.as_uuid(),
            ),
            OutboxEvent::AddOnCreated(e) => Activity::new(
                ActivityType::AddOnCreated,
                EntityType::AddOn,
                e.add_on_id.as_uuid(),
            ),
            OutboxEvent::AddOnUpdated(e) => Activity::new(
                ActivityType::AddOnUpdated,
                EntityType::AddOn,
                e.add_on_id.as_uuid(),
            ),
            OutboxEvent::AddOnArchived(e) => Activity::new(
                ActivityType::AddOnArchived,
                EntityType::AddOn,
                e.add_on_id.as_uuid(),
            ),
            OutboxEvent::InvoiceConsolidated(e) => {
                let mut a = Activity::new(
                    ActivityType::InvoiceConsolidated,
                    EntityType::Invoice,
                    e.invoice_id.as_uuid(),
                )
                .agg_customer(e.customer_id);
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                // Reference the consolidated parent so the timeline can render/link "Merged into …".
                if let Some(parent) = e.consolidated_into_invoice_id {
                    a = a.with_metadata(serde_json::json!({
                        "consolidated_into_invoice_id": parent.as_uuid().to_string(),
                    }));
                }
                a
            }
            OutboxEvent::InvoiceDeleted(e) => {
                let mut a = Activity::new(
                    ActivityType::InvoiceDeleted,
                    EntityType::Invoice,
                    e.invoice_id.as_uuid(),
                )
                .agg_customer(e.customer_id)
                // The row is gone, so nothing about it can be resolved back later.
                .with_metadata(serde_json::json!({
                    "total": e.total,
                    "currency": e.currency,
                }));
                if let Some(sub) = e.subscription_id {
                    a = a.agg_subscription(sub);
                }
                a
            }
            // The customer paid and got neither the subscription nor the plan change: on its
            // timeline, beside the credit.
            OutboxEvent::CheckoutPaymentKeptAsCredit(e) => Activity::new(
                ActivityType::CheckoutPaymentKeptAsCredit,
                EntityType::PaymentTransaction,
                e.payment_transaction_id.as_uuid(),
            )
            .agg_customer(e.customer_id)
            .with_metadata(serde_json::json!({
                "amount": e.amount,
                "currency": e.currency,
                "reason": e.reason,
                "checkout_session_id": e.checkout_session_id.as_base62(),
            })),
            // Webhook-only events: the mutation sites already write their own audit
            // activities, so promoting these to the outbox must not duplicate them.
            OutboxEvent::SubscriptionUpdated(_)
            | OutboxEvent::SubscriptionCancelled(_)
            | OutboxEvent::SubscriptionEnded(_)
            | OutboxEvent::InvoiceAccountingPdfGenerated(_)
            | OutboxEvent::PaymentTransactionSaved(_)
            | OutboxEvent::RefundIssued(_)
            | OutboxEvent::RefundSettled(_)
            | OutboxEvent::RefundFailed(_)
            | OutboxEvent::PaymentReversed(_)
            | OutboxEvent::PaymentReinstated(_)
            // Published straight to their topics; the wallet statement is their audit trail.
            | OutboxEvent::WalletFunded(_)
            | OutboxEvent::WalletDebited(_)
            | OutboxEvent::CreditGrantExpired(_)
            | OutboxEvent::CreditGrantUpdated(_)
            | OutboxEvent::WalletBalanceLow(_)
            | OutboxEvent::WalletCreditUnrecovered(_)
            | OutboxEvent::WalletCreditRecovered(_)
            | OutboxEvent::WalletAutoTopUpFailed(_)
            | OutboxEvent::WalletAutoTopUpSuspended(_)
            | OutboxEvent::WalletAutoTopUpConsentChanged(_)
            | OutboxEvent::WalletDepleted(_)
            | OutboxEvent::WalletRecovered(_)
            | OutboxEvent::WalletAutoTopUpCapReached(_)
            | OutboxEvent::EntitlementUsageThresholdReached(_)
            | OutboxEvent::EntitlementLimitReached(_)
            | OutboxEvent::SpendLimitThresholdReached(_)
            | OutboxEvent::SpendLimitReached(_)
            | OutboxEvent::SpendLimitCleared(_)
            | OutboxEvent::EntitlementTooManyGroups(_)
            | OutboxEvent::SubscriptionRenewalUpcoming(_)
            | OutboxEvent::InvoiceFinalizeFailed(_)
            | OutboxEvent::EntitlementOverrideEndingSoon(_)
            | OutboxEvent::EntitlementOverrideEnded(_)
            | OutboxEvent::SubscriptionTrialEndingSoon(_)
            | OutboxEvent::SubscriptionTrialEnded(_)
            | OutboxEvent::OfferApplied(_)
            | OutboxEvent::OfferGrantEnded(_)
            | OutboxEvent::SubscriptionPriceChangeScheduled(_)
            | OutboxEvent::SubscriptionPriceChangeApplied(_)
            | OutboxEvent::SubscriptionPriceChangeWithdrawn(_)
            | OutboxEvent::RetentionSessionCompleted(_)
            | OutboxEvent::RetentionContactRequested(_)
            | OutboxEvent::SqlScheduledRunCompleted(_)
            | OutboxEvent::AlertTriggered(_)
            | OutboxEvent::CustomerMilestoneReached(_)
            | OutboxEvent::CustomerActivated(_)
            | OutboxEvent::CustomerActivationStalled(_)
            | OutboxEvent::WorkflowRunStarted(_)
            | OutboxEvent::WorkflowRunSucceeded(_)
            | OutboxEvent::QuoteSent(_)
            | OutboxEvent::QuoteDeclined(_)
            | OutboxEvent::QuoteCancelled(_)
            | OutboxEvent::QuoteExpired(_)
            | OutboxEvent::QuoteConversionFailed(_)
            | OutboxEvent::WorkflowRunFailed(_)
            | OutboxEvent::CustomerSignalRaised(_)
            | OutboxEvent::CustomerSignalEscalated(_)
            | OutboxEvent::CustomerSignalResolved(_) => return None,
            OutboxEvent::FeatureRequestCreated(e) => feature_request_activity(
                ActivityType::FeatureRequestCreated,
                e,
            ),
            OutboxEvent::FeatureRequestResolved(e) => feature_request_activity(
                ActivityType::FeatureRequestResolved,
                e,
            ),
        };
        Some(activity)
    }
}

fn feature_request_activity(
    activity_type: ActivityType,
    event: &crate::feature_requests::FeatureRequestEvent,
) -> Activity {
    let names: Vec<&str> = event.items.iter().map(|item| item.name.as_str()).collect();
    let granted = event
        .items
        .iter()
        .filter(|item| item.entitlement_id.is_some())
        .count();
    Activity::new(
        activity_type,
        EntityType::Customer,
        event.customer_id.as_uuid(),
    )
    .with_metadata(serde_json::json!({
        "feature_request_id": event.feature_request_id.as_base62(),
        "source": event.source,
        "status": event.status,
        "items": names,
        "note": event.resolution_note,
        "granted": granted,
    }))
}

#[derive(Debug, Clone, o2o)]
#[from_owned(EntityActivityRow)]
pub struct EntityActivity {
    pub id: EntityActivityId,
    pub tenant_id: TenantId,
    pub entity_type: String,
    pub entity_id: Uuid,
    pub activity_type: String,
    #[map(@.actor_type.into())]
    pub actor_type: ActorType,
    pub actor_uuid: Option<Uuid>,
    pub actor_alias: Option<String>,
    pub metadata: Option<serde_json::Value>,
    pub occurred_at: NaiveDateTime,
    pub agg_customer_id: Option<CustomerId>,
    pub agg_subscription_id: Option<SubscriptionId>,
}

pub fn build_row_new(
    tenant_id: TenantId,
    actor: &Actor,
    activity: Activity,
) -> EntityActivityRowNew {
    // Mirror of the CHECK constraint — strip rollup ids when entity_id IS the customer/sub,
    // so the insert fails cleanly rather than as an opaque DB error.
    let agg_customer_id = match activity.entity_type {
        EntityType::Customer => None,
        _ => activity.agg_customer_id,
    };
    let agg_subscription_id = match activity.entity_type {
        EntityType::Subscription => None,
        _ => activity.agg_subscription_id,
    };

    EntityActivityRowNew {
        id: EntityActivityId::new(),
        tenant_id,
        entity_type: activity.entity_type.to_string(),
        entity_id: activity.entity_id,
        activity_type: activity.activity_type.to_string(),
        actor_type: actor.actor_type().into(),
        actor_uuid: actor.as_uuid(),
        actor_alias: actor.actor_alias(),
        metadata: activity.metadata,
        agg_customer_id,
        agg_subscription_id,
    }
}
