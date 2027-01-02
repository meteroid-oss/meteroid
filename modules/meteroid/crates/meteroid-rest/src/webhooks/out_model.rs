use crate::coupons::model::CouponDiscount;
use crate::invoices::mapping::{
    map_decline_kind_to_rest, map_line_item_to_rest, map_payment_status_enum_to_rest,
    map_payment_type_to_rest, map_refund_mode_to_rest, map_reversal_kind_to_rest,
    map_tax_breakdown_to_rest,
};
use crate::invoices::model::{
    DeclineKind, EInvoicingStatus, InvoiceLineItem, InvoiceStatus, PaymentStatusEnum,
    PaymentTypeEnum, RefundMode, ReversalKind, TaxBreakdownItem,
};
use crate::metrics::model::{
    BillingMetricAggregateEnum, MetricSegmentationMatrix, UnitConversionRoundingEnum,
};
use crate::plans::model::{PlanStatusEnum as RestPlanStatusEnum, PlanTypeEnum as RestPlanTypeEnum};
use crate::products::model::ProductFeeTypeEnum;
use crate::subscriptions::model::SubscriptionStatusEnum;
use chrono::NaiveDate;
use common_domain::ids::{
    AddOnId, AlertId, BaseId, CheckoutSessionId, CouponId, EntitlementId, FeatureRequestId,
    OfferGrantId, OfferId, PlanVersionId, PriceId, UserId,
};
use common_domain::ids::{
    BillableMetricId, CreditGrantId, CreditNoteId, CustomerId, EventId, FeatureId, InvoiceId,
    LedgerEntryId, PaymentTransactionId, PlanId, ProductFamilyId, ProductId, QuoteId, ResourceId,
    RetentionSessionId, RolloutId, SpendLimitId, SqlQueryId, SqlQueryRunId, SqlQueryScheduleId,
    SubscriptionId, WorkflowId, WorkflowRunId, string_serde, string_serde_opt, string_serde_vec,
};
use meteroid_domain::activation_events::{
    CustomerActivatedEvent, CustomerActivationStalledEvent, CustomerMilestoneReachedEvent,
};
use meteroid_domain::alert_events::AlertTriggeredEvent;
use meteroid_domain::feature_requests::{
    FeatureRequestEvent, FeatureRequestSource, FeatureRequestStatus, RequestTarget,
};
use meteroid_domain::invoice_finalize_failures::{
    InvoiceFinalizeFailedEvent, InvoiceFinalizeFailureReason,
};
use meteroid_domain::outbox_event::{
    AddOnEvent, BillableMetricEvent, CheckoutPaymentKeptAsCreditEvent, CouponEvent,
    CreditGrantExpiredEvent, CreditGrantUpdatedEvent, CreditNoteEvent, CustomerEvent,
    EntitlementAlertEvent, InvoiceEvent, InvoicePdfGeneratedEvent, OfferAppliedEvent,
    OfferGrantEndedEvent, OverrideEndingEvent, PaymentTransactionEvent, PlanEvent,
    PriceChangeEvent, ProductEvent, QuoteAcceptedEvent, QuoteConvertedEvent, SpendLimitAlertEvent,
    SubscriptionEvent, TooManyGroupsEvent, TrialEndedEvent, TrialEndingEvent,
    WalletAutoTopUpCapReachedEvent, WalletAutoTopUpConsentChangedEvent, WalletAutoTopUpEvent,
    WalletBalanceLowEvent, WalletCreditRecoveredEvent, WalletCreditUnrecoveredEvent,
    WalletDebitedEvent, WalletDepletedEvent, WalletFundedEvent, WalletRecoveredEvent,
};
use meteroid_domain::renewals::{RenewalMode, RenewalSource, RenewalUpcomingEvent};
use meteroid_domain::retention_events::{
    RetentionContactRequestedEvent, RetentionOfferKind, RetentionOutcome, RetentionSessionEvent,
};
use meteroid_domain::rollouts::{LineChange, PriceLine};
use meteroid_domain::sql_query_events::SqlScheduledRunEvent;
use meteroid_domain::usage_alert_events::{AlertLevel, AlertResource, GrantEndReason};
use meteroid_domain::wallet_events::GrantLapseReason;
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_rest_common::model::BillingPeriodEnum;
use o2o::o2o;
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
use std::str::FromStr;
use strum::{Display, EnumIter, EnumString};

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, o2o, utoipa::ToSchema)]
#[schema(as = CustomerEventData)]
#[from_owned(CustomerEvent)]
pub struct WebhookOutCustomerEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    pub name: String,
    pub alias: Option<String>,
    pub billing_email: Option<String>,
    pub invoicing_emails: Vec<String>,
    pub phone: Option<String>,
    /// Absent until the customer's first subscription, invoice or wallet credit.
    pub currency: Option<String>,
    /// The IANA timezone the customer's billing days start in, at local midnight.
    #[from(~.to_string())]
    pub timezone: String,
    /// User-defined custom property values, keyed by definition key.
    #[schema(value_type = serde_json::Value)]
    pub custom_properties: serde_json::Value,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, o2o, utoipa::ToSchema)]
#[schema(as = InvoiceEventData)]
#[from_owned(InvoiceEvent)]
pub struct WebhookOutInvoiceEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub invoice_id: InvoiceId,
    /// Absent while the invoice is a draft — the number is assigned at finalization.
    pub invoice_number: Option<String>,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[from(~.into())]
    pub status: InvoiceStatus,
    pub currency: String,
    pub total: i64,
    pub tax_amount: i64,
    #[from(ApiDateTime::utc(~))]
    pub created_at: ApiDateTime,
    /// Set on `invoice.consolidated`: the parent invoice this one was merged into.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub consolidated_into_invoice_id: Option<InvoiceId>,
    /// Set on a corrective invoice: the cancelled invoice this one replaces
    /// ("cancels and replaces"). The original is credited in full by a credit note.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub parent_invoice_id: Option<InvoiceId>,
    /// User-defined custom property values, keyed by definition key.
    #[schema(value_type = serde_json::Value)]
    pub custom_properties: serde_json::Value,
    /// On `invoice.paid`: true when finalized credit notes, not a payment, settled the invoice's
    /// whole total. Nothing was collected, so it books no cash. False on every other event.
    pub settled_by_credit_notes: bool,
}

/// Identifies which mutation triggered a `subscription.updated` webhook.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = SubscriptionUpdateType)]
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
}

impl From<meteroid_domain::outbox_event::SubscriptionUpdateType> for SubscriptionUpdateType {
    fn from(value: meteroid_domain::outbox_event::SubscriptionUpdateType) -> Self {
        use meteroid_domain::outbox_event::SubscriptionUpdateType as Domain;
        match value {
            Domain::Activated => Self::Activated,
            Domain::TrialEnded => Self::TrialEnded,
            // v1's published values: a moved trial reads as a billing configuration change.
            Domain::BillingConfigurationUpdated | Domain::TrialChanged => {
                Self::BillingConfigurationUpdated
            }
            Domain::PlanChanged => Self::PlanChanged,
            Domain::Amended => Self::Amended,
            Domain::UnitsChanged => Self::UnitsChanged,
            Domain::Paused => Self::Paused,
            Domain::CancellationScheduled => Self::CancellationScheduled,
        }
    }
}

/// What created a subscription, on a `subscription.created` it was not asked for alone.
#[derive(Clone, Copy, Debug, Serialize, o2o, utoipa::ToSchema)]
#[from_owned(meteroid_domain::outbox_event::SubscriptionOrigin)]
#[schema(as = SubscriptionOrigin)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionOrigin {
    /// Customers with no plan, started in bulk on the product line's free sign-up plan: no
    /// customer asked for it, so skip any welcome flow.
    SignupPlanBackfill,
    /// A customer whose subscription was cancelled, returned to the product line's free sign-up
    /// plan: not a new customer, so skip any welcome flow.
    CancelledReturn,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, o2o, utoipa::ToSchema)]
#[schema(as = SubscriptionEventData)]
#[from_owned(SubscriptionEvent)]
pub struct WebhookOutSubscriptionEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    pub customer_alias: Option<String>,
    pub customer_name: String,
    pub billing_day_anchor: u16,
    pub currency: String,
    /// The subscription bills nothing and its currency follows the customer's until it bills.
    pub currency_provisional: bool,
    pub trial_duration: Option<u32>,
    pub start_date: NaiveDate,
    pub end_date: Option<NaiveDate>,
    pub billing_start_date: Option<NaiveDate>,
    pub plan_name: String,
    pub version: u32,
    #[from(ApiDateTime::utc(~))]
    pub created_at: ApiDateTime,
    pub net_terms: u32,
    pub invoice_memo: Option<String>,
    #[ghost({None})]
    #[schema(deprecated)]
    pub invoice_threshold: Option<rust_decimal::Decimal>,
    #[from(~.map(ApiDateTime::utc))]
    pub activated_at: Option<ApiDateTime>,
    pub mrr_cents: u64,
    #[from(~.into())]
    pub period: BillingPeriodEnum,
    #[from(~.into())]
    pub status: SubscriptionStatusEnum,
    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub purchase_order: Option<String>,
    /// Present on `subscription.updated`: which mutation fired the event.
    #[from(~.map(Into::into))]
    pub change_type: Option<SubscriptionUpdateType>,
    /// Present on `subscription.cancelled` when a reason was supplied.
    pub cancellation_reason: Option<String>,
    /// Present on `subscription.created` when no request for this subscription alone created it.
    #[from(~.map(Into::into))]
    pub origin: Option<SubscriptionOrigin>,
    /// User-defined custom property values, keyed by definition key.
    #[schema(value_type = serde_json::Value)]
    pub custom_properties: serde_json::Value,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, o2o, utoipa::ToSchema)]
#[schema(as = MetricEventData)]
#[from_owned(BillableMetricEvent)]
pub struct WebhookOutMetricEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub metric_id: BillableMetricId,
    pub name: String,
    pub description: Option<String>,
    pub code: String,
    #[from(~.into())]
    pub aggregation_type: BillingMetricAggregateEnum,
    pub aggregation_key: Option<String>,
    pub unit_conversion_factor: Option<i32>,
    #[from(~.map(Into::into))]
    pub unit_conversion_rounding: Option<UnitConversionRoundingEnum>,
    #[from(~.map(Into::into))]
    pub segmentation_matrix: Option<MetricSegmentationMatrix>,
    pub usage_group_key: Option<String>,
    pub usage_breakdown_key: Option<String>,
    /// What one unit of the metric is called, e.g. `token`.
    pub unit_singular: Option<String>,
    /// What several units of the metric are called, e.g. `tokens`.
    pub unit_plural: Option<String>,
    #[from(crate::metrics::measure::api_measure(@.measure).0)]
    pub measures: crate::metrics::measure::MetricMeasure,
    /// For a metric of money only.
    #[from(crate::metrics::measure::api_measure(@.measure).1)]
    pub amounts_in: Option<crate::metrics::measure::AmountsIn>,
    #[from(ApiDateTime::utc(~))]
    pub created_at: ApiDateTime,
    #[serde(serialize_with = "string_serde::serialize")]
    pub product_family_id: ProductFamilyId,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub product_id: Option<ProductId>,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = QuoteEventData)]
pub struct WebhookOutQuoteEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub quote_id: QuoteId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub subscription_id: Option<SubscriptionId>,
}

impl From<QuoteAcceptedEvent> for WebhookOutQuoteEventData {
    fn from(value: QuoteAcceptedEvent) -> Self {
        WebhookOutQuoteEventData {
            quote_id: value.quote_id,
            customer_id: value.customer_id,
            subscription_id: None,
        }
    }
}

impl From<meteroid_domain::outbox_event::QuoteStatusEvent> for WebhookOutQuoteEventData {
    fn from(value: meteroid_domain::outbox_event::QuoteStatusEvent) -> Self {
        WebhookOutQuoteEventData {
            quote_id: value.quote_id,
            customer_id: value.customer_id,
            subscription_id: None,
        }
    }
}

impl From<QuoteConvertedEvent> for WebhookOutQuoteEventData {
    fn from(value: QuoteConvertedEvent) -> Self {
        WebhookOutQuoteEventData {
            quote_id: value.quote_id,
            customer_id: value.customer_id,
            subscription_id: Some(value.subscription_id),
        }
    }
}

// Same variants as the credit notes API — re-exported so both emit a single
// `CreditNoteStatus` OpenAPI schema. The `From<domain::CreditNoteStatus>` impl comes from o2o.
pub use crate::creditnotes::model::CreditNoteStatus;

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, o2o, utoipa::ToSchema)]
#[schema(as = CreditNoteEventData)]
#[from_owned(CreditNoteEvent)]
pub struct WebhookOutCreditNoteEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub credit_note_id: CreditNoteId,
    /// Absent while the credit note is a draft — the number is assigned at finalization.
    pub credit_note_number: Option<String>,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub invoice_id: InvoiceId,
    /// Number of the invoice being credited.
    pub invoice_number: Option<String>,
    #[from(~.into())]
    pub status: CreditNoteStatus,
    pub currency: String,
    pub subtotal: i64,
    pub total: i64,
    pub tax_amount: i64,
    pub refunded_amount_cents: i64,
    pub credited_amount_cents: i64,
    /// Credited line items (negated amounts).
    #[from(~.into_iter().map(map_line_item_to_rest).collect())]
    pub line_items: Vec<InvoiceLineItem>,
    /// Per-rate tax (VAT) breakdown for the credited amount.
    #[from(~.into_iter().map(map_tax_breakdown_to_rest).collect())]
    pub tax_breakdown: Vec<TaxBreakdownItem>,
    pub reason: Option<String>,
    pub memo: Option<String>,
    /// User-defined custom property values, keyed by definition key.
    #[schema(value_type = serde_json::Value)]
    pub custom_properties: serde_json::Value,
    #[from(ApiDateTime::utc(~))]
    pub created_at: ApiDateTime,
}

/// A refund row, or the payment that failed or was clawed back — the same shape the REST invoice
/// exposes as a transaction. `reversal_reason` is deliberately absent: it is free provider text and is
/// not carried on the outbox event.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = RefundEventData)]
pub struct WebhookOutRefundEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub transaction_id: PaymentTransactionId,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub invoice_id: Option<InvoiceId>,
    pub provider_transaction_id: Option<String>,
    pub amount: i64,
    pub currency: String,
    pub status: PaymentStatusEnum,
    pub payment_type: PaymentTypeEnum,
    pub error: Option<String>,
    pub decline_kind: Option<DeclineKind>,
    pub processed_at: Option<ApiDateTime>,
    pub amount_refunded: i64,
    pub amount_reversed: i64,
    /// The part of `amount_reversed` lost to disputes or chargebacks: the invoice stays paid.
    #[serde(default)]
    pub amount_disputed: i64,
    /// What the provider withdrew above what the payment still held (refunded before); never
    /// applied to the invoice or credit. Contest it with the provider.
    #[serde(default)]
    pub amount_reversed_excess: i64,
    pub reversal_kind: Option<ReversalKind>,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub parent_transaction_id: Option<PaymentTransactionId>,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub credit_note_id: Option<CreditNoteId>,
    pub refund_mode: Option<RefundMode>,
}

impl From<PaymentTransactionEvent> for WebhookOutRefundEventData {
    fn from(event: PaymentTransactionEvent) -> Self {
        Self {
            transaction_id: event.payment_transaction_id,
            invoice_id: event.invoice_id,
            provider_transaction_id: event.provider_transaction_id,
            amount: event.amount,
            currency: event.currency,
            status: map_payment_status_enum_to_rest(event.status),
            payment_type: map_payment_type_to_rest(event.payment_type),
            error: event.error_type,
            decline_kind: event.decline_kind.map(map_decline_kind_to_rest),
            processed_at: event.processed_at.map(ApiDateTime::utc),
            amount_refunded: event.amount_refunded,
            amount_reversed: event.amount_reversed,
            amount_disputed: event.amount_disputed,
            amount_reversed_excess: event.amount_reversed_excess,
            reversal_kind: event.reversal_kind.map(map_reversal_kind_to_rest),
            parent_transaction_id: event.parent_transaction_id,
            credit_note_id: event.credit_note_id,
            refund_mode: event.refund_mode.map(map_refund_mode_to_rest),
        }
    }
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = PaymentEvent)]
pub struct WebhookOutPaymentEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutRefundEventData,
    pub timestamp: ApiDateTime,
}

pub type PlanTypeEnum = RestPlanTypeEnum;
pub type PlanStatusEnum = RestPlanStatusEnum;

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = PlanEventData)]
pub struct WebhookOutPlanEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub plan_id: PlanId,
    pub name: String,
    pub description: Option<String>,
    pub plan_type: PlanTypeEnum,
    pub status: PlanStatusEnum,
    pub currency: String,
    pub version: i32,
    pub created_at: ApiDateTime,
}

impl From<PlanEvent> for WebhookOutPlanEventData {
    fn from(e: PlanEvent) -> Self {
        Self {
            plan_id: e.plan_id,
            name: e.name,
            description: e.description,
            plan_type: e.plan_type.into(),
            status: e.status.into(),
            currency: e.currency,
            version: e.version,
            created_at: ApiDateTime::utc(e.created_at),
        }
    }
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, o2o, utoipa::ToSchema)]
#[schema(as = ProductEventData)]
#[from_owned(ProductEvent)]
pub struct WebhookOutProductEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub product_id: ProductId,
    pub name: String,
    pub description: Option<String>,
    /// As REST v1 shows the product: its charges' fee type when they bill it one way, else the
    /// one it kept; unset otherwise.
    #[from(~.map(Into::into))]
    pub fee_type: Option<ProductFeeTypeEnum>,
    #[serde(serialize_with = "string_serde::serialize")]
    pub product_family_id: ProductFamilyId,
    #[from(ApiDateTime::utc(~))]
    pub created_at: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CouponEventData)]
pub struct WebhookOutCouponEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub coupon_id: CouponId,
    pub code: String,
    pub description: String,
    pub discount: CouponDiscount,
    pub expires_at: Option<ApiDateTime>,
    pub redemption_limit: Option<i32>,
    /// Invoices it discounts on a subscription, for coupons made before `duration_months`.
    pub recurring_value: Option<i32>,
    /// Applies to billing periods starting within this many months of the first paid period;
    /// neither this nor `recurring_value`: forever.
    pub duration_months: Option<i32>,
    pub reusable: bool,
    pub disabled: bool,
    pub created_at: ApiDateTime,
}

impl WebhookOutCouponEventData {
    /// `None` for a code giving an offer: API v1 knows no coupon without a discount of its own.
    pub fn of(e: CouponEvent) -> Option<Self> {
        let discount = crate::coupons::mapping::coupon_discount_to_rest(e.discount.as_ref()?);
        Some(Self {
            coupon_id: e.coupon_id,
            code: e.code,
            description: e.description,
            discount,
            expires_at: e.expires_at.map(ApiDateTime::utc),
            redemption_limit: e.redemption_limit,
            recurring_value: e.recurring_value,
            duration_months: e.duration_months,
            reusable: e.reusable,
            disabled: e.disabled,
            created_at: ApiDateTime::utc(e.created_at),
        })
    }
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = AddOnEventData)]
pub struct WebhookOutAddOnEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub add_on_id: AddOnId,
    pub name: String,
    pub description: Option<String>,
    #[serde(serialize_with = "string_serde::serialize")]
    pub product_id: ProductId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub price_id: PriceId,
    pub fee_type: Option<ProductFeeTypeEnum>,
    pub self_serviceable: bool,
    pub max_instances_per_subscription: Option<i32>,
    pub created_at: ApiDateTime,
}

impl From<AddOnEvent> for WebhookOutAddOnEventData {
    fn from(e: AddOnEvent) -> Self {
        Self {
            add_on_id: e.add_on_id,
            name: e.name,
            description: e.description,
            product_id: e.product_id,
            price_id: e.price_id,
            fee_type: e.fee_type.map(Into::into),
            self_serviceable: e.self_serviceable,
            max_instances_per_subscription: e.max_instances_per_subscription,
            created_at: ApiDateTime::utc(e.created_at),
        }
    }
}

pub use crate::credits::model::{CreditGrantSource, CreditGrantType};

/// Who made a change.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, Deserialize, utoipa::ToSchema)]
#[schema(as = Actor)]
pub struct WebhookOutActor {
    /// USER, CUSTOMER, API_KEY, OAUTH_APP or SYSTEM.
    #[serde(rename = "type")]
    pub actor_type: WebhookOutActorType,
    /// The user's id (`usr_…`) for USER, the customer's (`cus_…`) for CUSTOMER, the API key's
    /// or app's for API_KEY and OAUTH_APP; absent for SYSTEM.
    pub id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = ActorType)]
pub enum WebhookOutActorType {
    /// A user of your Meteroid dashboard.
    User,
    /// The customer, from the customer portal.
    Customer,
    /// Meteroid on its own, one of your API keys where the change does not name it, or one of
    /// your workflows, then named by `id`.
    System,
    /// One of your API keys.
    ApiKey,
    /// An app you connected.
    OauthApp,
}

impl WebhookOutActor {
    fn user(id: UserId) -> Self {
        Self {
            actor_type: WebhookOutActorType::User,
            id: Some(id.as_base62()),
        }
    }

    fn system() -> Self {
        Self {
            actor_type: WebhookOutActorType::System,
            id: None,
        }
    }

    /// Reads the store's `user:<uuid>` / `customer:<id>` / `system` form.
    fn parse(actor: &str) -> Self {
        let parsed = match actor.split_once(':') {
            Some(("user", id)) => UserId::from_str(id).ok().map(Self::user),
            Some(("customer", id)) => CustomerId::from_str(id).ok().map(|id| Self {
                actor_type: WebhookOutActorType::Customer,
                id: Some(id.as_base62()),
            }),
            Some(("api_token", id)) => uuid::Uuid::parse_str(id).ok().map(|id| Self {
                actor_type: WebhookOutActorType::ApiKey,
                id: Some(common_domain::ids::ApiTokenId::from(id).as_base62()),
            }),
            Some(("oauth_app", id)) => uuid::Uuid::parse_str(id).ok().map(|id| Self {
                actor_type: WebhookOutActorType::OauthApp,
                id: Some(common_domain::ids::OAuthAppId::from(id).as_base62()),
            }),
            Some(("workflow", id)) => uuid::Uuid::parse_str(id).ok().map(|id| Self {
                actor_type: WebhookOutActorType::System,
                id: Some(common_domain::ids::WorkflowId::from(id).as_base62()),
            }),
            None if actor == "system" => Some(Self::system()),
            _ => None,
        };
        parsed.unwrap_or_else(|| {
            log::error!("Unrecognized wallet event actor {actor:?}");
            Self::system()
        })
    }
}

/// A wallet amount's code as `(currency, credit_unit)`: an event reports a unit's precision.
fn split_denomination(
    code: String,
    unit_precision: Option<u8>,
) -> (Option<String>, Option<String>) {
    match unit_precision {
        Some(_) => (None, Some(code)),
        None => (Some(code), None),
    }
}

/// Credit entered a customer's wallet.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = WalletFundedEventData)]
pub struct WebhookOutWalletFundedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// What the grant pays: ALL any charge, USAGE only usage charges.
    pub applies_to: crate::credits::model::CreditAppliesTo,
    /// The subscription the grant belongs to: it pays only that subscription's charges. Null when
    /// it pays any of the customer's subscriptions.
    #[serialize_always]
    #[serde(serialize_with = "string_serde_opt::serialize")]
    #[schema(value_type = Option<String>)]
    pub subscription_id: Option<SubscriptionId>,
    /// The products whose charges the grant pays; empty when it pays every product.
    #[serde(serialize_with = "string_serde_vec::serialize")]
    #[schema(value_type = Vec<String>)]
    pub applicable_product_ids: Vec<ProductId>,
    /// The credit ledger entry recording the movement.
    #[serde(serialize_with = "string_serde::serialize")]
    pub ledger_entry_id: LedgerEntryId,
    /// The grant the credit entered.
    #[serde(serialize_with = "string_serde::serialize")]
    pub credit_grant_id: CreditGrantId,
    /// The invoice that bought the credit, or whose void gave it back.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub invoice_id: Option<InvoiceId>,
    /// The credit note that gave the credit back.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub credit_note_id: Option<CreditNoteId>,
    /// In minor units of `currency` or `credit_unit`.
    pub amount: i64,
    /// Absent when the amounts are in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the amounts are in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    pub credit_unit_precision: Option<u8>,
    /// Where the credit came from.
    pub source: CreditGrantSource,
    /// PAID or PROMOTIONAL: whether the credit applies after or before tax.
    pub grant_type: CreditGrantType,
}

impl From<WalletFundedEvent> for WebhookOutWalletFundedEventData {
    fn from(event: WalletFundedEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            applies_to: event.application.into(),
            subscription_id: event.subscription_id,
            applicable_product_ids: event.product_ids,
            ledger_entry_id: event.ledger_entry_id,
            credit_grant_id: event.credit_grant_id,
            invoice_id: event.invoice_id,
            credit_note_id: event.credit_note_id,
            amount: event.amount_minor,
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
            source: event.source.into(),
            grant_type: event.classification.into(),
        }
    }
}

/// Credit left a customer's wallet.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = WalletDebitedEventData)]
pub struct WebhookOutWalletDebitedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// What the grant pays: ALL any charge, USAGE only usage charges.
    pub applies_to: crate::credits::model::CreditAppliesTo,
    /// The subscription the grant belongs to: it pays only that subscription's charges. Null when
    /// it pays any of the customer's subscriptions.
    #[serialize_always]
    #[serde(serialize_with = "string_serde_opt::serialize")]
    #[schema(value_type = Option<String>)]
    pub subscription_id: Option<SubscriptionId>,
    /// The products whose charges the grant pays; empty when it pays every product.
    #[serde(serialize_with = "string_serde_vec::serialize")]
    #[schema(value_type = Vec<String>)]
    pub applicable_product_ids: Vec<ProductId>,
    /// The credit ledger entry recording the movement.
    #[serde(serialize_with = "string_serde::serialize")]
    pub ledger_entry_id: LedgerEntryId,
    /// The grant the credit left.
    #[serde(serialize_with = "string_serde::serialize")]
    pub credit_grant_id: CreditGrantId,
    /// The invoice the credit was applied to.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub invoice_id: Option<InvoiceId>,
    /// The credit note that took the credit back.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub credit_note_id: Option<CreditNoteId>,
    /// In minor units of `currency` or `credit_unit`.
    pub amount: i64,
    /// Absent when the amounts are in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the amounts are in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    pub credit_unit_precision: Option<u8>,
    /// Why the credit moved, as shown on the ledger.
    pub reason: String,
    /// Who removed the credit by hand. Absent when an invoice, a credit note or a reversed
    /// payment moved it.
    pub actor: Option<WebhookOutActor>,
}

impl From<WalletDebitedEvent> for WebhookOutWalletDebitedEventData {
    fn from(event: WalletDebitedEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            applies_to: event.application.into(),
            subscription_id: event.subscription_id,
            applicable_product_ids: event.product_ids,
            ledger_entry_id: event.ledger_entry_id,
            credit_grant_id: event.credit_grant_id,
            invoice_id: event.invoice_id,
            credit_note_id: event.credit_note_id,
            amount: event.amount_minor,
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
            reason: event.reason,
            actor: event
                .actor_id
                .map(|id| WebhookOutActor::user(UserId::from(id))),
        }
    }
}

/// A credit grant expired, or the subscription it belongs to ended, with credit left, which
/// lapsed.
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CreditGrantExpiredEventData)]
pub struct WebhookOutCreditGrantExpiredEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// What the grant pays: ALL any charge, USAGE only usage charges.
    pub applies_to: crate::credits::model::CreditAppliesTo,
    /// The subscription the grant belongs to: it pays only that subscription's charges. Null when
    /// it pays any of the customer's subscriptions.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    #[schema(value_type = Option<String>)]
    pub subscription_id: Option<SubscriptionId>,
    /// The products whose charges the grant pays; empty when it pays every product.
    #[serde(serialize_with = "string_serde_vec::serialize")]
    #[schema(value_type = Vec<String>)]
    pub applicable_product_ids: Vec<ProductId>,
    /// The grant that expired.
    #[serde(serialize_with = "string_serde::serialize")]
    pub credit_grant_id: CreditGrantId,
    /// The credit ledger entry recording the expiry.
    #[serde(serialize_with = "string_serde::serialize")]
    pub ledger_entry_id: LedgerEntryId,
    /// Unspent credit that lapsed, in minor units of `currency` or `credit_unit`.
    pub expired_amount: i64,
    /// Absent when the amounts are in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the amounts are in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    pub credit_unit_precision: Option<u8>,
    /// When the grant expired, or its subscription ended.
    pub expired_at: ApiDateTime,
    /// SUBSCRIPTION_ENDED when the subscription the grant belongs to ended at or before the grant's
    /// expiry, EXPIRED otherwise.
    pub reason: CreditGrantLapseReason,
}

/// Why a credit grant's unspent credit lapsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreditGrantLapseReason {
    /// It reached its expiry.
    Expired,
    /// The subscription it belongs to ended at or before its expiry.
    SubscriptionEnded,
}

impl From<CreditGrantExpiredEvent> for WebhookOutCreditGrantExpiredEventData {
    fn from(event: CreditGrantExpiredEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            applies_to: event.application.into(),
            subscription_id: event.subscription_id,
            applicable_product_ids: event.product_ids,
            reason: match event.reason {
                GrantLapseReason::Expired => CreditGrantLapseReason::Expired,
                GrantLapseReason::SubscriptionEnded => CreditGrantLapseReason::SubscriptionEnded,
            },
            credit_grant_id: event.credit_grant_id,
            ledger_entry_id: event.ledger_entry_id,
            expired_amount: event.expired_minor,
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
            expired_at: ApiDateTime::utc(event.expired_at),
        }
    }
}

/// A credit grant not in effect yet was dated again (the trial its offer counts from moved): its
/// dates now. No credit moved.
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CreditGrantUpdatedEventData)]
pub struct WebhookOutCreditGrantUpdatedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// What the grant pays: ALL any charge, USAGE only usage charges.
    pub applies_to: crate::credits::model::CreditAppliesTo,
    /// The subscription the grant belongs to: it pays only that subscription's charges. Null when
    /// it pays any of the customer's subscriptions.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    #[schema(value_type = Option<String>)]
    pub subscription_id: Option<SubscriptionId>,
    /// The products whose charges the grant pays; empty when it pays every product.
    #[serde(serialize_with = "string_serde_vec::serialize")]
    #[schema(value_type = Vec<String>)]
    pub applicable_product_ids: Vec<ProductId>,
    #[serde(serialize_with = "string_serde::serialize")]
    pub credit_grant_id: CreditGrantId,
    /// Absent when the grant is in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the grant is in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`.
    pub credit_unit_precision: Option<u8>,
    /// When the grant's credit becomes usable.
    pub effective_at: ApiDateTime,
    /// When its credit expires; null when it never does.
    pub expires_at: Option<ApiDateTime>,
}

impl From<CreditGrantUpdatedEvent> for WebhookOutCreditGrantUpdatedEventData {
    fn from(event: CreditGrantUpdatedEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            applies_to: event.application.into(),
            subscription_id: event.subscription_id,
            applicable_product_ids: event.product_ids,
            credit_grant_id: event.credit_grant_id,
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
            effective_at: ApiDateTime::utc(event.effective_at),
            expires_at: event.expires_at.map(ApiDateTime::utc),
        }
    }
}

/// A wallet's balance fell below one of its low-balance thresholds.
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = WalletBalanceLowEventData)]
pub struct WebhookOutWalletBalanceLowEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// Absent when the amounts are in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the amounts are in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    pub credit_unit_precision: Option<u8>,
    /// The balance when it fell below `threshold`, in minor units: the wallet's `balance`, all
    /// its credit on account net of the unbilled usage it pays, including credit that belongs to
    /// a subscription or is limited to usage or products. Sent once per crossing, for the lowest
    /// threshold crossed; it re-arms once the balance is back at the threshold. Because that
    /// credit counts here and not in `wallet.depleted`, a wallet can be depleted without this
    /// event firing.
    pub balance: i64,
    /// The low-balance threshold crossed, in the same minor units.
    pub threshold: i64,
    /// The part of `balance` that pays any charge of any subscription: what automatic top-ups
    /// refill and `wallet.depleted` watches. Absent on events recorded before it was reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_balance: Option<i64>,
}

impl From<WalletBalanceLowEvent> for WebhookOutWalletBalanceLowEventData {
    fn from(event: WalletBalanceLowEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
            balance: event.available_minor,
            threshold: event.threshold_minor,
            shared_balance: event.shared_minor,
        }
    }
}

/// A wallet's balance (credit that pays any charge of any of the customer's subscriptions, net of
/// unbilled usage) reached zero; credit included with a subscription may remain.
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = WalletDepletedEventData)]
pub struct WebhookOutWalletDepletedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// Absent when the amounts are in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the amounts are in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    pub credit_unit_precision: Option<u8>,
}

impl From<WalletDepletedEvent> for WebhookOutWalletDepletedEventData {
    fn from(event: WalletDepletedEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
        }
    }
}

/// A wallet's balance (credit that pays any charge of any of the customer's subscriptions, net of
/// unbilled usage) came back above zero.
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = WalletRecoveredEventData)]
pub struct WebhookOutWalletRecoveredEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// Absent when the amounts are in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the amounts are in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    pub credit_unit_precision: Option<u8>,
    /// The balance (credit on account that pays any charge of any of the customer's subscriptions,
    /// net of unbilled usage) now that it is back above zero, in
    /// minor units.
    pub balance: i64,
}

impl From<WalletRecoveredEvent> for WebhookOutWalletRecoveredEventData {
    fn from(event: WalletRecoveredEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
            balance: event.available_minor,
        }
    }
}

/// Purchased credit was already spent when its money came back.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = WalletCreditUnrecoveredEventData)]
pub struct WebhookOutWalletCreditUnrecoveredEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// The invoice whose money bought the credit; absent for a payment no invoice took (a
    /// plan-change payment kept as credit).
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub invoice_id: Option<InvoiceId>,
    /// The payment whose reversal or reinstatement moved the loss; always set when `invoice_id`
    /// is absent.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub payment_id: Option<PaymentTransactionId>,
    /// The refund credit note that caused the loss; absent for a reversed payment.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub credit_note_id: Option<CreditNoteId>,
    /// `PAYMENT_DISPUTED` (lost to a dispute or chargeback), `PAYMENT_REVERSED` (a failed
    /// collection clawed back), `PAYMENT_REFUNDED` (a payment refunded without a credit note, at
    /// the provider or as an overpayment, after the credit it backed was spent) or
    /// `CREDIT_NOTE_REFUNDED`.
    pub cause: String,
    /// Absent when the amounts are in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the amounts are in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    pub credit_unit_precision: Option<u8>,
    /// Unspent credit taken back from the wallet at the same time, in minor units.
    pub credit_taken_back: i64,
    /// Spent credit this event adds to the loss, in minor units. A failed collection reopens its
    /// invoice, which collects it again; a dispute's loss stays unless the dispute is won.
    /// `wallet.credit_recovered` reports what comes back.
    pub credit_unrecovered: i64,
    /// The loss of this money flow (an invoice's payments, a credit note, or a payment) once
    /// this event applies.
    pub credit_unrecovered_total: i64,
}

impl From<WalletCreditUnrecoveredEvent> for WebhookOutWalletCreditUnrecoveredEventData {
    fn from(event: WalletCreditUnrecoveredEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            invoice_id: event.invoice_id,
            payment_id: event.payment_id,
            credit_note_id: event.credit_note_id,
            cause: event.cause.as_str().to_owned(),
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
            credit_taken_back: event.taken_back_minor,
            credit_unrecovered: event.unrecovered_minor,
            credit_unrecovered_total: event.unrecovered_total_minor,
        }
    }
}

/// Spent credit reported by `wallet.credit_unrecovered` is backed again.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = WalletCreditRecoveredEventData)]
pub struct WebhookOutWalletCreditRecoveredEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// The invoice whose money bought the credit; absent for a payment no invoice took.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub invoice_id: Option<InvoiceId>,
    /// The payment whose reinstatement recovered it, if one did; always set when `invoice_id`
    /// is absent.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub payment_id: Option<PaymentTransactionId>,
    /// The refund credit note behind the loss; absent for a reversed payment.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub credit_note_id: Option<CreditNoteId>,
    /// Cause of the loss this recovers: `PAYMENT_DISPUTED`, `PAYMENT_REVERSED`,
    /// `PAYMENT_REFUNDED` or `CREDIT_NOTE_REFUNDED`.
    pub cause: String,
    /// Absent when the amounts are in a credit unit.
    pub currency: Option<String>,
    /// The credit unit (its code) the amounts are in; absent for a currency.
    pub credit_unit: Option<String>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    pub credit_unit_precision: Option<u8>,
    /// Spent credit an earlier `wallet.credit_unrecovered` reported that is backed again, in
    /// minor units: the money came back, or the credit was returned and taken back.
    pub credit_recovered: i64,
    /// The loss of this money flow (an invoice's payments, a credit note, or a payment) once
    /// this event applies.
    pub credit_unrecovered_total: i64,
}

impl From<WalletCreditRecoveredEvent> for WebhookOutWalletCreditRecoveredEventData {
    fn from(event: WalletCreditRecoveredEvent) -> Self {
        let (currency, credit_unit) =
            split_denomination(event.currency, event.credit_unit_precision);
        Self {
            customer_id: event.customer_id,
            invoice_id: event.invoice_id,
            payment_id: event.payment_id,
            credit_note_id: event.credit_note_id,
            cause: event.cause.as_str().to_owned(),
            currency,
            credit_unit,
            credit_unit_precision: event.credit_unit_precision,
            credit_recovered: event.recovered_minor,
            credit_unrecovered_total: event.unrecovered_total_minor,
        }
    }
}

/// An automatic top-up charge failed, or the automatic top-up was suspended.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = AutoTopUpEventData)]
pub struct WebhookOutAutoTopUpEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// The currency charged (ISO 4217), or the credit unit code when the credits had no price.
    pub currency: String,
    /// The charge in minor units of `currency`: the credit it would have added, or for a credit
    /// unit wallet the price of those credits in the customer's currency. When the credits could
    /// not be priced (no selling price), the credits themselves, with `currency` the unit code. On
    /// a suspension after a top-up payment was refunded or disputed: that payment's top-up.
    pub amount: i64,
    /// Failed charges in a row, this one included.
    pub consecutive_failures: i32,
    /// Set on `wallet.auto_top_up_suspended`: when it was suspended.
    pub suspended_at: Option<ApiDateTime>,
    /// May carry payment provider detail.
    pub error: String,
}

impl From<WalletAutoTopUpEvent> for WebhookOutAutoTopUpEventData {
    fn from(event: WalletAutoTopUpEvent) -> Self {
        Self {
            customer_id: event.customer_id,
            currency: event.currency,
            amount: event.amount_minor,
            consecutive_failures: event.consecutive_failures,
            suspended_at: event.suspended_at.map(ApiDateTime::utc),
            error: event.error,
        }
    }
}

/// The authorization of a wallet's automatic top-up was given, changed or withdrawn.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = AutoTopUpConsentChangedEventData)]
pub struct WebhookOutAutoTopUpConsentChangedEventData {
    /// The wallet's currency (ISO 4217) or credit unit code.
    pub currency: String,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// Whether automatic top-up is authorized after this change.
    pub enabled: bool,
    /// Identifies the terms authorized before the change; absent when none were.
    pub previous_configuration_revision: Option<String>,
    /// Identifies the terms authorized now, without disclosing payment details; absent when
    /// withdrawn.
    pub configuration_revision: Option<String>,
    /// Who gave, changed or withdrew the authorization.
    pub actor: WebhookOutActor,
    /// When the authorization changed.
    pub changed_at: ApiDateTime,
    /// Terms set by you rather than confirmed by the customer: who attested that the customer
    /// agreed to automatic charges on them.
    pub consent_attested_by: Option<WebhookOutActor>,
    /// When that attestation was made.
    pub consent_attested_at: Option<ApiDateTime>,
}

impl From<WalletAutoTopUpConsentChangedEvent> for WebhookOutAutoTopUpConsentChangedEventData {
    fn from(event: WalletAutoTopUpConsentChangedEvent) -> Self {
        Self {
            currency: event.currency,
            customer_id: event.customer_id,
            enabled: event.enabled,
            previous_configuration_revision: event.previous_configuration_revision,
            configuration_revision: event.configuration_revision,
            actor: WebhookOutActor::parse(&event.actor),
            changed_at: ApiDateTime::utc(event.changed_at),
            consent_attested_by: event
                .consent_attested_by
                .as_deref()
                .map(WebhookOutActor::parse),
            consent_attested_at: event.consent_attested_at.map(ApiDateTime::utc),
        }
    }
}

/// A spending cap stopped an automatic top-up.
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = AutoTopUpCapReachedEventData)]
pub struct WebhookOutAutoTopUpCapReachedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// The currency the cap and the charge are in (ISO 4217).
    pub currency: String,
    /// `DAILY` (rolling day) or `MONTHLY` (calendar month, UTC).
    pub period: String,
    /// The cap, tax included, in minor units of `currency`.
    pub cap: i64,
    /// What the suppressed top-up would have charged, tax included once it was quoted (before
    /// tax when the cap stopped it before then). Caps are always money: for a credit unit wallet,
    /// `currency` is the customer's currency.
    pub attempted_amount: i64,
    /// Start of the capped period.
    pub period_start: ApiDateTime,
    /// End of the capped period.
    pub period_end: ApiDateTime,
}

impl From<WalletAutoTopUpCapReachedEvent> for WebhookOutAutoTopUpCapReachedEventData {
    fn from(event: WalletAutoTopUpCapReachedEvent) -> Self {
        Self {
            customer_id: event.customer_id,
            currency: event.currency,
            period: event.period.as_str().to_owned(),
            cap: event.cap_minor,
            attempted_amount: event.attempted_amount_minor,
            period_start: ApiDateTime::utc(event.period_start),
            period_end: ApiDateTime::utc(event.period_end),
        }
    }
}

/// The period an alert was measured over; `end` is absent for a period that never ends.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = AlertPeriod)]
pub struct WebhookOutAlertPeriod {
    pub start: ApiDateTime,
    pub end: Option<ApiDateTime>,
}

/// Where a limit's threshold was crossed: across the customer, or for one of its resources.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = EntitlementAlertLevel)]
pub enum WebhookOutEntitlementAlertLevel {
    Customer,
    ResourceType,
}

impl From<AlertLevel> for WebhookOutEntitlementAlertLevel {
    fn from(level: AlertLevel) -> Self {
        match level {
            AlertLevel::Customer => Self::Customer,
            AlertLevel::ResourceType => Self::ResourceType,
        }
    }
}

/// The resource whose limit the usage crossed.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = EntitlementAlertResource)]
pub struct WebhookOutEntitlementAlertResource {
    /// Absent for a resource the customer has not created, named by its events or checks only.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    #[schema(value_type = Option<String>)]
    pub id: Option<ResourceId>,
    /// The resource type's code.
    #[serde(rename = "type")]
    pub resource_type: String,
    /// The value of the type's key.
    pub key: String,
}

impl From<AlertResource> for WebhookOutEntitlementAlertResource {
    fn from(resource: AlertResource) -> Self {
        Self {
            id: resource.id,
            resource_type: resource.type_code,
            key: resource.key,
        }
    }
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = EntitlementAlertEventData)]
pub struct WebhookOutEntitlementAlertEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    pub customer_alias: Option<String>,
    #[serde(serialize_with = "string_serde::serialize")]
    pub feature_id: FeatureId,
    /// The feature's code. Absent, as `level` and `path`, on an alert recorded before
    /// entitlements v2.
    pub feature_code: Option<String>,
    /// Absent for a customer without an active subscription.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    #[schema(value_type = Option<String>)]
    pub subscription_id: Option<SubscriptionId>,
    /// The metric counting the usage; absent for a limit counted by your app.
    pub metric_code: Option<String>,
    pub level: Option<WebhookOutEntitlementAlertLevel>,
    /// Set at a resource type level.
    pub resource: Option<WebhookOutEntitlementAlertResource>,
    /// The level's path: `""` for the customer, else `<type code>=<key value>`, as checks name it.
    pub path: Option<String>,
    /// Deprecated: v1's dimension values of a grouped limit; at a resource type level, the
    /// property events name the resource by and its value. Read `resource`.
    #[schema(deprecated)]
    pub group: Option<std::collections::BTreeMap<String, String>>,
    /// Percentage of the limit the notification is for; 100 is the limit itself.
    /// Several levels crossed at once are sent in ascending order, but delivery order is not
    /// guaranteed (retries): rely on this field, not on arrival order.
    pub threshold_pct: u32,
    #[serde(with = "rust_decimal::serde::str")]
    #[schema(value_type = String, format = "decimal")]
    pub used: rust_decimal::Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schema(value_type = String, format = "decimal")]
    pub limit: rust_decimal::Decimal,
    pub period: WebhookOutAlertPeriod,
    pub as_of: ApiDateTime,
    /// Always false: usage is aggregated asynchronously and may lag the latest events.
    pub exact: bool,
}

impl From<EntitlementAlertEvent> for WebhookOutEntitlementAlertEventData {
    fn from(event: EntitlementAlertEvent) -> Self {
        Self {
            customer_id: event.customer_id,
            customer_alias: event.customer_alias,
            feature_id: event.feature_id,
            feature_code: event.feature_code,
            subscription_id: event.subscription_id,
            metric_code: event.metric_code,
            level: event.level.map(Into::into),
            resource: event.resource.map(Into::into),
            path: event.path,
            group: event.group,
            threshold_pct: event.threshold_pct,
            used: event.used,
            limit: event.limit,
            period: WebhookOutAlertPeriod {
                start: ApiDateTime::utc(event.window_start),
                end: event.window_end.map(ApiDateTime::utc),
            },
            as_of: ApiDateTime::utc(event.as_of),
            exact: false,
        }
    }
}

/// What a spend limit's owner wants once it is reached. Meteroid only reports it: your product
/// stops usage, or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebhookOutSpendLimitAction {
    Notify,
    Stop,
}

/// Who set a spend limit: you, or the customer from the portal (or you on their behalf).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WebhookOutSpendLimitSetBy {
    Tenant,
    Customer,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = SpendLimitAlertEventData)]
pub struct WebhookOutSpendLimitAlertEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    pub customer_alias: Option<String>,
    #[serde(serialize_with = "string_serde::serialize")]
    pub spend_limit_id: SpendLimitId,
    /// ISO 4217 code of the limit's currency.
    pub currency: String,
    /// Percentage of the limit the notification is for; 100 is the limit itself, and on
    /// `spend_limit.cleared` the limit the spend fell back under.
    pub threshold_pct: u32,
    /// Usage charges of the current billing periods, in minor units, including usage not
    /// invoiced yet.
    pub used: i64,
    /// The limit, in minor units of its currency.
    pub amount: i64,
    pub action: WebhookOutSpendLimitAction,
    pub set_by: WebhookOutSpendLimitSetBy,
    /// When the earliest current billing period ends, resetting part or all of the spend.
    pub resets_at: Option<NaiveDate>,
    pub as_of: ApiDateTime,
    /// Always false: spend is computed from usage aggregated asynchronously.
    pub exact: bool,
}

impl From<SpendLimitAlertEvent> for WebhookOutSpendLimitAlertEventData {
    fn from(event: SpendLimitAlertEvent) -> Self {
        use meteroid_domain::usage_alert_events::{SpendLimitAction, SpendLimitSetBy};
        Self {
            customer_id: event.customer_id,
            customer_alias: event.customer_alias,
            spend_limit_id: event.spend_limit_id,
            currency: event.currency,
            threshold_pct: event.threshold_pct,
            used: event.used_minor,
            amount: event.amount_minor,
            action: match event.action {
                SpendLimitAction::Notify => WebhookOutSpendLimitAction::Notify,
                SpendLimitAction::Stop => WebhookOutSpendLimitAction::Stop,
            },
            set_by: match event.set_by {
                SpendLimitSetBy::Tenant => WebhookOutSpendLimitSetBy::Tenant,
                SpendLimitSetBy::Customer => WebhookOutSpendLimitSetBy::Customer,
            },
            resets_at: event.resets_at,
            as_of: ApiDateTime::utc(event.as_of),
            exact: false,
        }
    }
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = TooManyGroupsEventData)]
pub struct WebhookOutTooManyGroupsEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    pub customer_alias: Option<String>,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub feature_id: Option<FeatureId>,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub subscription_id: Option<SubscriptionId>,
    pub metric_code: String,
    /// The property the limit is grouped by.
    pub group_by: String,
    /// How many groups the limit keeps; callers of any other group are refused
    /// (`TOO_MANY_GROUPS`) until the period ends or a group is retired.
    pub max_groups: u32,
    pub period: WebhookOutAlertPeriod,
    pub as_of: ApiDateTime,
}

impl From<TooManyGroupsEvent> for WebhookOutTooManyGroupsEventData {
    fn from(event: TooManyGroupsEvent) -> Self {
        Self {
            customer_id: event.customer_id,
            customer_alias: event.customer_alias,
            feature_id: event.feature_id,
            subscription_id: event.subscription_id,
            metric_code: event.metric_code,
            group_by: event.group_by,
            max_groups: event.max_groups,
            period: WebhookOutAlertPeriod {
                start: ApiDateTime::utc(event.window_start),
                end: event.window_end.map(ApiDateTime::utc),
            },
            as_of: ApiDateTime::utc(event.as_of),
        }
    }
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = SqlScheduledRunEventData)]
pub struct WebhookOutSqlScheduledRunEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub schedule_id: SqlQueryScheduleId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub saved_query_id: SqlQueryId,
    pub query_name: String,
    /// None when the run was refused before it started (a plan limit, an invalid query).
    /// `GET /api/v1/sql/query_runs/{run_id}` gives a fresh link to its CSV once `result_url` expired.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub run_id: Option<SqlQueryRunId>,
    pub succeeded: bool,
    /// Why the run produced no file.
    pub error: Option<String>,
    pub row_count: Option<u64>,
    /// More rows matched than the file holds (1,000,000).
    pub truncated: bool,
    /// The period `[start, end)` the run reports on, when the query takes `start` and `end`.
    pub period_start: Option<NaiveDate>,
    pub period_end: Option<NaiveDate>,
    pub ran_at: ApiDateTime,
    /// The CSV, behind a signed link valid for a day.
    pub result_url: Option<String>,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = AlertTriggeredEventData)]
pub struct WebhookOutAlertTriggeredEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub alert_id: AlertId,
    pub name: String,
    /// `monitor` (a metric crossing its condition) or `signal` (customers entering a segment).
    pub kind: String,
    /// `INFO`, `WARNING` or `CRITICAL`.
    pub severity: String,
    pub summary: String,
    pub metric_key: String,
    pub window_date: NaiveDate,
    /// The monitor's value; absent for a signal.
    pub value: Option<f64>,
    /// The customers a signal flagged, at most 100.
    #[serde(serialize_with = "string_serde_vec::serialize")]
    pub customer_ids: Vec<CustomerId>,
    pub triggered_at: ApiDateTime,
}

impl From<AlertTriggeredEvent> for WebhookOutAlertTriggeredEventData {
    fn from(event: AlertTriggeredEvent) -> Self {
        Self {
            alert_id: event.alert_id,
            name: event.name,
            kind: event.kind,
            severity: event.severity,
            summary: event.summary,
            metric_key: event.metric_key,
            window_date: event.window_date,
            value: event.value,
            customer_ids: event.customer_ids,
            triggered_at: ApiDateTime::utc(event.triggered_at),
        }
    }
}

impl From<SqlScheduledRunEvent> for WebhookOutSqlScheduledRunEventData {
    fn from(event: SqlScheduledRunEvent) -> Self {
        Self {
            schedule_id: event.schedule_id,
            saved_query_id: event.saved_query_id,
            query_name: event.query_name,
            run_id: event.run_id,
            succeeded: event.succeeded,
            error: event.error,
            row_count: event.row_count,
            truncated: event.truncated,
            period_start: event.period_start,
            period_end: event.period_end,
            ran_at: ApiDateTime::utc(event.ran_at),
            result_url: event.result_url,
        }
    }
}

/// A customer's way to its first payment: a milestone reached, the Activated step, or a stall.
/// Fields are set per event: `code` for `customer.milestone_reached`, `step` for
/// `customer.activated`, `reason` for `customer.activation_stalled`.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CustomerActivationEventData)]
pub struct WebhookOutCustomerActivationEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// The milestone reached: a built-in (`FIRST_INVOICE_PAID`) or one of yours by its code.
    pub code: Option<String>,
    pub name: Option<String>,
    /// `BUILT_IN`, `USAGE` or `REPORTED`.
    pub kind: Option<String>,
    pub occurred_at: Option<ApiDateTime>,
    /// The step your activation definition calls Activated.
    pub step: Option<String>,
    pub activated_at: Option<ApiDateTime>,
    pub definition_version: Option<i32>,
    /// `PAYMENT_FAILED`, `INVOICE_OVERDUE`, `CHECKOUT_ABANDONED`, `SIGNED_NOT_BILLING`,
    /// `QUOTE_IDLE`, `NO_USAGE` or `NO_PROGRESS`.
    pub reason: Option<String>,
    /// The step the customer has not reached.
    pub next_step: Option<String>,
    pub stalled_since: Option<ApiDateTime>,
    /// Contracted MRR of its live subscriptions, in minor units of `currency`.
    pub mrr_cents: Option<i64>,
    pub currency: Option<String>,
}

impl WebhookOutCustomerActivationEventData {
    fn empty(customer_id: CustomerId) -> Self {
        Self {
            customer_id,
            code: None,
            name: None,
            kind: None,
            occurred_at: None,
            step: None,
            activated_at: None,
            definition_version: None,
            reason: None,
            next_step: None,
            stalled_since: None,
            mrr_cents: None,
            currency: None,
        }
    }
}

impl From<CustomerMilestoneReachedEvent> for WebhookOutCustomerActivationEventData {
    fn from(e: CustomerMilestoneReachedEvent) -> Self {
        Self {
            code: Some(e.code),
            name: Some(e.name),
            kind: Some(e.kind),
            occurred_at: Some(ApiDateTime::utc(e.occurred_at)),
            ..Self::empty(e.customer_id)
        }
    }
}

impl From<CustomerActivatedEvent> for WebhookOutCustomerActivationEventData {
    fn from(e: CustomerActivatedEvent) -> Self {
        Self {
            step: Some(e.step),
            activated_at: Some(ApiDateTime::utc(e.activated_at)),
            definition_version: Some(e.definition_version),
            ..Self::empty(e.customer_id)
        }
    }
}

impl From<CustomerActivationStalledEvent> for WebhookOutCustomerActivationEventData {
    fn from(e: CustomerActivationStalledEvent) -> Self {
        Self {
            reason: Some(e.reason),
            next_step: e.next_step,
            stalled_since: Some(ApiDateTime::utc(e.stalled_since)),
            mrr_cents: Some(e.mrr_cents),
            currency: Some(e.currency),
            ..Self::empty(e.customer_id)
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = RetentionOutcome)]
pub enum WebhookOutRetentionOutcome {
    /// An offer kept the subscription.
    Saved,
    /// The customer asked to be contacted; the subscription is kept.
    ContactRequested,
    /// The customer cancelled, at the end of the period.
    Cancelled,
}

#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = RetentionOfferKind)]
pub enum WebhookOutRetentionOfferKind {
    Coupon,
    PlanChange,
    Contact,
    CatalogOffer,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = RetentionSessionEventData)]
pub struct WebhookOutRetentionSessionEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub session_id: RetentionSessionId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    pub outcome: WebhookOutRetentionOutcome,
    /// The reason the customer picked.
    pub reason: Option<String>,
    pub comment: Option<String>,
    /// The offer accepted, or the one declined before cancelling.
    pub offer_kind: Option<WebhookOutRetentionOfferKind>,
    pub offer_title: Option<String>,
    /// When the accepted offer or the cancellation takes effect.
    pub effective_date: Option<NaiveDate>,
    pub completed_at: ApiDateTime,
}

/// A workflow run starting or ending.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = WorkflowRunEventData)]
pub struct WebhookOutWorkflowRunEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub run_id: WorkflowRunId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub workflow_id: WorkflowId,
    /// STARTED, SUCCEEDED or FAILED.
    pub status: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    /// The id of the step the run failed at.
    pub failed_step: Option<String>,
    pub started_at: ApiDateTime,
    pub finished_at: Option<ApiDateTime>,
}

impl From<meteroid_domain::workflow_events::WorkflowRunEvent> for WebhookOutWorkflowRunEventData {
    fn from(event: meteroid_domain::workflow_events::WorkflowRunEvent) -> Self {
        Self {
            run_id: event.run_id,
            workflow_id: event.workflow_id,
            status: serde_json::to_value(event.transition)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
            error_code: event.error_code,
            error_message: event.error_message,
            failed_step: event.failed_step,
            started_at: ApiDateTime::utc(event.started_at),
            finished_at: event.finished_at.map(ApiDateTime::utc),
        }
    }
}

/// A customer's built-in signal raised, escalated or resolved.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CustomerSignalEventData)]
pub struct WebhookOutCustomerSignalEventData {
    /// The signal: one per customer and window, raised then resolved.
    pub signal_id: String,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    pub customer_name: Option<String>,
    /// The built-in signal, e.g. `payment_failing` or `usage_collapse`.
    pub code: String,
    pub name: String,
    /// expansion, risk, contracts or billing.
    pub category: String,
    /// info, warning or critical.
    pub severity: String,
    /// The highest severity the signal reached.
    pub peak_severity: Option<String>,
    /// The revenue at stake, signed, in `impact_currency`'s minor units.
    pub impact_cents: Option<i64>,
    pub impact_currency: Option<String>,
    pub window_date: NaiveDate,
    pub fired_at: ApiDateTime,
    /// When it was raised, escalated or resolved.
    pub occurred_at: ApiDateTime,
    /// What the signal measured, by signal.
    #[schema(value_type = Option<Object>)]
    pub evidence: Option<serde_json::Value>,
}

impl From<meteroid_domain::customer_signal_events::CustomerSignalEvent>
    for WebhookOutCustomerSignalEventData
{
    fn from(event: meteroid_domain::customer_signal_events::CustomerSignalEvent) -> Self {
        let text = |value: serde_json::Value| value.as_str().map(str::to_owned);
        Self {
            signal_id: event.signal_id.to_string(),
            customer_id: event.customer_id,
            customer_name: event.customer_name,
            code: event.code,
            name: event.name,
            category: event.category,
            severity: serde_json::to_value(event.severity)
                .ok()
                .and_then(text)
                .unwrap_or_default(),
            peak_severity: event
                .peak_severity
                .and_then(|s| serde_json::to_value(s).ok())
                .and_then(text),
            impact_cents: event.impact_cents,
            impact_currency: event.impact_currency,
            window_date: event.window_date,
            fired_at: ApiDateTime::utc(event.fired_at),
            occurred_at: ApiDateTime::utc(event.occurred_at),
            evidence: event.evidence,
        }
    }
}

impl From<RetentionSessionEvent> for WebhookOutRetentionSessionEventData {
    fn from(event: RetentionSessionEvent) -> Self {
        Self {
            session_id: event.session_id,
            customer_id: event.customer_id,
            subscription_id: event.subscription_id,
            outcome: match event.outcome {
                RetentionOutcome::Saved => WebhookOutRetentionOutcome::Saved,
                RetentionOutcome::ContactRequested => WebhookOutRetentionOutcome::ContactRequested,
                RetentionOutcome::Cancelled => WebhookOutRetentionOutcome::Cancelled,
            },
            reason: event.reason,
            comment: event.comment,
            offer_kind: event.offer_kind.map(|kind| match kind {
                RetentionOfferKind::Coupon => WebhookOutRetentionOfferKind::Coupon,
                RetentionOfferKind::PlanChange => WebhookOutRetentionOfferKind::PlanChange,
                RetentionOfferKind::Contact => WebhookOutRetentionOfferKind::Contact,
                RetentionOfferKind::CatalogOffer => WebhookOutRetentionOfferKind::CatalogOffer,
            }),
            offer_title: event.offer_title,
            effective_date: event.effective_date,
            completed_at: ApiDateTime::utc(event.completed_at),
        }
    }
}

/// A customer took the cancel flow's contact offer: the subscription is kept, your team is to
/// reach out.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = RetentionContactRequestEventData)]
pub struct WebhookOutRetentionContactRequestEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub session_id: RetentionSessionId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    /// The reason the customer picked.
    pub reason: Option<String>,
    pub comment: Option<String>,
    /// The contact offer's title, as the customer was shown it.
    pub offer_title: Option<String>,
    /// The subscription's MRR when the contact was requested, in minor units of `currency`.
    pub mrr_cents: i64,
    pub currency: String,
    pub requested_at: ApiDateTime,
}

impl From<RetentionContactRequestedEvent> for WebhookOutRetentionContactRequestEventData {
    fn from(event: RetentionContactRequestedEvent) -> Self {
        Self {
            session_id: event.session_id,
            customer_id: event.customer_id,
            subscription_id: event.subscription_id,
            reason: event.reason,
            comment: event.comment,
            offer_title: event.offer_title,
            mrr_cents: event.mrr_cents,
            currency: event.currency,
            requested_at: ApiDateTime::utc(event.requested_at),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = FeatureRequestStatus)]
pub enum WebhookOutFeatureRequestStatus {
    Open,
    Accepted,
    Declined,
}

/// Where a feature request was made: the dashboard, the API, your app through the client API,
/// the customer portal, or a licensed self-hosted installation.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = FeatureRequestSource)]
pub enum WebhookOutFeatureRequestSource {
    Dashboard,
    Api,
    Client,
    Portal,
    License,
}

impl From<FeatureRequestStatus> for WebhookOutFeatureRequestStatus {
    fn from(status: FeatureRequestStatus) -> Self {
        match status {
            FeatureRequestStatus::Open => Self::Open,
            FeatureRequestStatus::Accepted => Self::Accepted,
            FeatureRequestStatus::Declined => Self::Declined,
        }
    }
}

impl From<FeatureRequestSource> for WebhookOutFeatureRequestSource {
    fn from(source: FeatureRequestSource) -> Self {
        match source {
            FeatureRequestSource::Dashboard => Self::Dashboard,
            FeatureRequestSource::Api => Self::Api,
            FeatureRequestSource::Client => Self::Client,
            FeatureRequestSource::Portal => Self::Portal,
            FeatureRequestSource::License => Self::License,
        }
    }
}

/// One thing a request asks for: a feature (with the value asked for: a limit, `unlimited` or a
/// value; none asks for access), a plan, an add-on or a product; once accepted, the customer
/// override granted for a feature.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = FeatureRequestEventItem)]
pub struct WebhookOutFeatureRequestItem {
    pub kind: WebhookOutFeatureRequestItemKind,
    /// The feature's, plan's, add-on's or product's id.
    pub target_id: String,
    pub code: String,
    pub name: String,
    pub requested_value: Option<String>,
    pub trial_days: Option<i32>,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    #[schema(value_type = Option<String>)]
    pub entitlement_id: Option<EntitlementId>,
}

/// What an item asks for.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = FeatureRequestItemKind)]
pub enum WebhookOutFeatureRequestItemKind {
    Feature,
    Plan,
    AddOn,
    Product,
}

impl From<RequestTarget> for WebhookOutFeatureRequestItemKind {
    fn from(target: RequestTarget) -> Self {
        match target {
            RequestTarget::Feature(_) => Self::Feature,
            RequestTarget::Plan(_) => Self::Plan,
            RequestTarget::AddOn(_) => Self::AddOn,
            RequestTarget::Product(_) => Self::Product,
        }
    }
}

/// A customer asked for features, or the request was accepted or declined.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = FeatureRequestEventData)]
pub struct WebhookOutFeatureRequestEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub feature_request_id: FeatureRequestId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    #[schema(value_type = Option<String>)]
    pub subscription_id: Option<SubscriptionId>,
    pub source: WebhookOutFeatureRequestSource,
    pub status: WebhookOutFeatureRequestStatus,
    pub message: String,
    pub requested_by: Option<String>,
    pub items: Vec<WebhookOutFeatureRequestItem>,
    pub resolution_note: Option<String>,
    pub occurred_at: ApiDateTime,
}

impl From<FeatureRequestEvent> for WebhookOutFeatureRequestEventData {
    fn from(event: FeatureRequestEvent) -> Self {
        Self {
            feature_request_id: event.feature_request_id,
            customer_id: event.customer_id,
            subscription_id: event.subscription_id,
            source: event.source.into(),
            status: event.status.into(),
            message: event.message,
            requested_by: event.requested_by,
            items: event
                .items
                .into_iter()
                .map(|item| WebhookOutFeatureRequestItem {
                    kind: item.target.into(),
                    target_id: item.target.id_string(),
                    code: item.code,
                    name: item.name,
                    requested_value: item.requested_value,
                    trial_days: item.trial_days,
                    entitlement_id: item.entitlement_id,
                })
                .collect(),
            resolution_note: event.resolution_note,
            occurred_at: ApiDateTime::utc(event.occurred_at),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = RenewalMode)]
pub enum WebhookOutRenewalMode {
    /// The subscription renews on the date: its term auto-renews, or an annual or semiannual
    /// period ends.
    Renewing,
    /// The subscription ends on the date: a term not renewing, or an end date.
    Ending,
    /// The subscription is set to cancel on the date.
    Cancelling,
}

/// What dates the renewal: the contract term, an annual or semiannual period, an end date, or a
/// scheduled cancellation.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = RenewalSource)]
pub enum WebhookOutRenewalSource {
    Term,
    Period,
    EndDate,
    Cancellation,
}

impl From<RenewalSource> for WebhookOutRenewalSource {
    fn from(source: RenewalSource) -> Self {
        match source {
            RenewalSource::Term => WebhookOutRenewalSource::Term,
            RenewalSource::Period => WebhookOutRenewalSource::Period,
            RenewalSource::EndDate => WebhookOutRenewalSource::EndDate,
            RenewalSource::Cancellation => WebhookOutRenewalSource::Cancellation,
        }
    }
}

/// Why a draft could not be issued.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = InvoiceFinalizeFailureReason)]
pub enum WebhookOutInvoiceFinalizeFailureReason {
    /// Usage could not be read or priced.
    Usage,
    Tax,
    /// Credit could not be settled against the invoice.
    Credit,
    /// Usage no rate of its rate card prices: issued once rated, or when a user finalizes it.
    Unrated,
    Other,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = InvoiceFinalizeFailedEventData)]
pub struct WebhookOutInvoiceFinalizeFailedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub invoice_id: InvoiceId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub subscription_id: Option<SubscriptionId>,
    pub reason: WebhookOutInvoiceFinalizeFailureReason,
    /// What to fix, fit to show a user.
    pub error: String,
    pub failed_at: ApiDateTime,
}

impl From<InvoiceFinalizeFailedEvent> for WebhookOutInvoiceFinalizeFailedEventData {
    fn from(event: InvoiceFinalizeFailedEvent) -> Self {
        use WebhookOutInvoiceFinalizeFailureReason as Out;
        Self {
            invoice_id: event.invoice_id,
            customer_id: event.customer_id,
            subscription_id: event.subscription_id,
            reason: match event.reason {
                InvoiceFinalizeFailureReason::Usage => Out::Usage,
                InvoiceFinalizeFailureReason::Tax => Out::Tax,
                InvoiceFinalizeFailureReason::Credit => Out::Credit,
                InvoiceFinalizeFailureReason::Unrated => Out::Unrated,
                InvoiceFinalizeFailureReason::Other => Out::Other,
            },
            error: event.error,
            failed_at: ApiDateTime::utc(event.failed_at),
        }
    }
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = RenewalUpcomingEventData)]
pub struct WebhookOutRenewalUpcomingEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    /// The day the subscription renews, ends or cancels.
    pub renewal_date: NaiveDate,
    pub mode: WebhookOutRenewalMode,
    pub source: WebhookOutRenewalSource,
    /// The checkpoint reached: how many days before the opt-out deadline, else the date.
    pub days_before: u32,
    /// The last day the renewal can be opted out of, for a term renewing with notice.
    pub opt_out_deadline: Option<NaiveDate>,
    /// The term's renewal, for a subscription under a contract term.
    pub auto_renew: Option<bool>,
    pub renewal_months: Option<u32>,
    /// Percent added at the renewal to each fee priced by one amount, as a decimal string.
    pub uplift_percent: Option<String>,
    pub notice_days: Option<u32>,
    pub plan_name: String,
    pub currency: String,
    pub mrr_cents: i64,
}

impl From<RenewalUpcomingEvent> for WebhookOutRenewalUpcomingEventData {
    fn from(event: RenewalUpcomingEvent) -> Self {
        let term = event.term.as_ref();
        Self {
            customer_id: event.customer_id,
            subscription_id: event.subscription_id,
            renewal_date: event.renewal_date,
            mode: match event.mode {
                RenewalMode::Renewing => WebhookOutRenewalMode::Renewing,
                RenewalMode::Ending => WebhookOutRenewalMode::Ending,
                RenewalMode::Cancelling => WebhookOutRenewalMode::Cancelling,
            },
            source: event.source.into(),
            days_before: event.days_before,
            opt_out_deadline: event.opt_out_deadline,
            auto_renew: term.map(|t| t.auto_renew),
            renewal_months: term.map(|t| t.renewal_months),
            uplift_percent: term
                .and_then(|t| t.uplift_percent)
                .map(|percent| percent.normalize().to_string()),
            notice_days: term.map(|t| t.notice_days),
            plan_name: event.plan_name,
            currency: event.currency,
            mrr_cents: event.mrr_cents,
        }
    }
}

/// A checkout was paid but its subscription or plan change did not go through: the payment is
/// kept as the customer's credit, and the checkout is cancelled unless it had already expired.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CheckoutPaymentKeptAsCreditEventData)]
pub struct WebhookOutCheckoutPaymentKeptAsCreditEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub checkout_session_id: CheckoutSessionId,
    /// The payment kept as credit.
    #[serde(serialize_with = "string_serde::serialize")]
    pub payment_id: PaymentTransactionId,
    /// The plan version the checkout sold.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub plan_version_id: Option<PlanVersionId>,
    /// The resource the subscription was for; absent for the whole customer.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub resource_id: Option<ResourceId>,
    /// Credited to the customer, in the currency's minor units.
    pub amount: i64,
    pub currency: String,
    /// Why the subscription or the plan change did not go through.
    pub reason: String,
}

impl From<CheckoutPaymentKeptAsCreditEvent> for WebhookOutCheckoutPaymentKeptAsCreditEventData {
    fn from(event: CheckoutPaymentKeptAsCreditEvent) -> Self {
        Self {
            customer_id: event.customer_id,
            checkout_session_id: event.checkout_session_id,
            payment_id: event.payment_transaction_id,
            plan_version_id: event.plan_version_id,
            resource_id: event.resource_id,
            amount: event.amount,
            currency: event.currency,
            reason: event.reason,
        }
    }
}

/// A customer or resource override with an end ends soon, or has ended: the feature then resolves
/// as the customer's plans and add-ons give it.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = OverrideEndingEventData)]
pub struct WebhookOutOverrideEndingEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub feature_id: FeatureId,
    pub feature_code: String,
    /// The override, as `/customers/{id}/entitlement-overrides/{id}` names it.
    pub override_id: String,
    /// Set on a resource override.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub resource_id: Option<ResourceId>,
    /// Its value, as the override carries it.
    #[schema(value_type = Object)]
    pub value: serde_json::Value,
    /// `set_to`, `raise_to` or `cap_at`.
    pub effect: String,
    pub valid_until: ApiDateTime,
    pub reason: Option<String>,
}

impl From<OverrideEndingEvent> for WebhookOutOverrideEndingEventData {
    fn from(event: OverrideEndingEvent) -> Self {
        Self {
            customer_id: event.customer_id,
            feature_id: event.feature_id,
            feature_code: event.feature_code,
            override_id: event.override_id.to_string(),
            resource_id: event.resource_id,
            value: event.value,
            effect: event.effect,
            valid_until: ApiDateTime::utc(event.valid_until),
            reason: event.reason,
        }
    }
}

/// A subscription's trial ends soon.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = TrialEndingEventData)]
pub struct WebhookOutTrialEndingEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// The trial's end, exclusive.
    pub trial_end: chrono::NaiveDate,
    /// Whether the trial billed nothing: always for a trial started now.
    pub free: bool,
    /// The trial offer it was redeemed from.
    pub trial_offer_id: Option<String>,
    /// When billing starts, the trial converting at its end; absent when its end cancels the
    /// subscription or waits for a decision.
    pub billing_starts_on: Option<chrono::NaiveDate>,
    /// Whether the subscription has a payment method it is charged or invoiced with.
    pub has_payment_method: Option<bool>,
}

impl From<TrialEndingEvent> for WebhookOutTrialEndingEventData {
    fn from(event: TrialEndingEvent) -> Self {
        Self {
            subscription_id: event.subscription_id,
            customer_id: event.customer_id,
            trial_end: event.trial_end,
            free: event.free,
            trial_offer_id: event.trial_offer_id.map(|id| id.to_string()),
            billing_starts_on: event.billing_starts_on,
            has_payment_method: event.has_payment_method,
        }
    }
}

/// How a trial ended.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = TrialEndOutcome)]
pub enum WebhookOutTrialOutcome {
    Converted,
    Cancelled,
    Switched,
    /// Converted without a payment method: billing waits for the opening invoice's payment.
    AwaitingPayment,
    /// A manual end: nothing is billed until it is decided.
    AwaitingDecision,
}

impl From<meteroid_domain::trials::TrialOutcome> for WebhookOutTrialOutcome {
    fn from(outcome: meteroid_domain::trials::TrialOutcome) -> Self {
        use meteroid_domain::trials::TrialOutcome as Domain;
        match outcome {
            Domain::Converted => Self::Converted,
            Domain::Cancelled => Self::Cancelled,
            Domain::Switched => Self::Switched,
            Domain::AwaitingPayment => Self::AwaitingPayment,
            Domain::AwaitingDecision => Self::AwaitingDecision,
        }
    }
}

/// A subscription's trial ended, and how; sent again when an outcome awaiting a payment or a
/// decision resolves.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = TrialEndedEventData)]
pub struct WebhookOutTrialEndedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    /// The trial's end, exclusive.
    pub trial_end: chrono::NaiveDate,
    pub outcome: WebhookOutTrialOutcome,
    pub ended_at: ApiDateTime,
    /// The trial offer it was redeemed from.
    pub trial_offer_id: Option<String>,
}

impl From<TrialEndedEvent> for WebhookOutTrialEndedEventData {
    fn from(event: TrialEndedEvent) -> Self {
        Self {
            subscription_id: event.subscription_id,
            customer_id: event.customer_id,
            trial_end: event.trial_end,
            outcome: event.outcome.into(),
            ended_at: ApiDateTime::utc(event.ended_at),
            trial_offer_id: event.trial_offer_id.map(|id| id.to_string()),
        }
    }
}

/// How an offer came to a subscription.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = OfferApplicationSource)]
pub enum WebhookOutOfferSource {
    /// The plan's start offer.
    Plan,
    /// A catalog offer named by the tenant, in the app or through the API.
    Catalog,
    /// A coupon's code.
    Coupon,
    /// The portal cancel flow.
    Retention,
    /// A signed quote.
    Quote,
}

impl WebhookOutOfferSource {
    fn named(raw: &str) -> Option<Self> {
        use meteroid_domain::offers::OfferSource as Domain;
        [
            (Domain::Plan, Self::Plan),
            (Domain::Operator, Self::Catalog),
            (Domain::Api, Self::Catalog),
            (Domain::Coupon, Self::Coupon),
            (Domain::Retention, Self::Retention),
            (Domain::Quote, Self::Quote),
        ]
        .into_iter()
        .find(|(source, _)| source.as_str() == raw)
        .map(|(_, source)| source)
    }
}

/// An offer was applied to a subscription: at its creation, from a coupon, or later.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = OfferAppliedEventData)]
pub struct WebhookOutOfferAppliedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub offer_id: OfferId,
    /// The coupon whose code gave it.
    #[serde(serialize_with = "string_serde_opt::serialize")]
    pub coupon_id: Option<CouponId>,
    /// Absent for a source this version does not know.
    pub source: Option<WebhookOutOfferSource>,
    /// The grants it gives.
    #[serde(serialize_with = "string_serde_vec::serialize")]
    pub grant_ids: Vec<OfferGrantId>,
    pub applied_at: ApiDateTime,
}

impl From<OfferAppliedEvent> for WebhookOutOfferAppliedEventData {
    fn from(event: OfferAppliedEvent) -> Self {
        Self {
            subscription_id: event.subscription_id,
            customer_id: event.customer_id,
            offer_id: event.offer_id,
            coupon_id: event.coupon_id,
            source: WebhookOutOfferSource::named(&event.source),
            grant_ids: event.grant_ids,
            applied_at: ApiDateTime::utc(event.applied_at),
        }
    }
}

/// What a grant gives.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = OfferGrantType)]
pub enum WebhookOutGrantKind {
    Discount,
    Credit,
    Entitlement,
    AddOn,
}

impl WebhookOutGrantKind {
    fn named(raw: &str) -> Option<Self> {
        use meteroid_domain::offers::GrantKind as Domain;
        [
            (Domain::Discount, Self::Discount),
            (Domain::Credit, Self::Credit),
            (Domain::Entitlement, Self::Entitlement),
            (Domain::AddOn, Self::AddOn),
        ]
        .into_iter()
        .find(|(kind, _)| kind.as_str() == raw)
        .map(|(_, kind)| kind)
    }
}

/// Why a grant ended.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = OfferGrantEndReason)]
pub enum WebhookOutOfferGrantEndReason {
    /// Its subscription never started.
    Withdrawn,
    /// Its subscription ended.
    SubscriptionEnded,
    /// Its window ended.
    WindowEnded,
    /// Ended early on request.
    Revoked,
    /// Its subscription moved off the plans its coupon is restricted to.
    PlanChanged,
}

impl From<GrantEndReason> for WebhookOutOfferGrantEndReason {
    fn from(reason: GrantEndReason) -> Self {
        match reason {
            GrantEndReason::Withdrawn => Self::Withdrawn,
            GrantEndReason::SubscriptionEnded => Self::SubscriptionEnded,
            GrantEndReason::WindowEnded => Self::WindowEnded,
            GrantEndReason::Revoked => Self::Revoked,
            GrantEndReason::PlanChanged => Self::PlanChanged,
        }
    }
}

/// A grant of an offer applied to a subscription ended: its window over, or before it.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = OfferGrantEndedEventData)]
pub struct WebhookOutOfferGrantEndedEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub offer_id: OfferId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub grant_id: OfferGrantId,
    /// What it gave; absent for a kind this version does not know.
    pub kind: Option<WebhookOutGrantKind>,
    pub reason: WebhookOutOfferGrantEndReason,
    pub ended_at: ApiDateTime,
}

impl From<OfferGrantEndedEvent> for WebhookOutOfferGrantEndedEventData {
    fn from(event: OfferGrantEndedEvent) -> Self {
        Self {
            subscription_id: event.subscription_id,
            customer_id: event.customer_id,
            offer_id: event.offer_id,
            grant_id: event.grant_id,
            kind: WebhookOutGrantKind::named(&event.kind),
            reason: event.reason.into(),
            ended_at: ApiDateTime::utc(event.ended_at),
        }
    }
}

/// What a rollout does to one of a subscription's prices.
#[derive(Clone, Copy, Debug, Serialize, utoipa::ToSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(as = PriceLineChange)]
pub enum WebhookOutPriceLineChange {
    Repriced,
    Kept,
    /// A charge of the target the subscription did not have.
    Added,
    /// A charge the target does not have: it ends with the move.
    Removed,
}

impl From<LineChange> for WebhookOutPriceLineChange {
    fn from(change: LineChange) -> Self {
        match change {
            LineChange::Repriced => Self::Repriced,
            LineChange::Kept => Self::Kept,
            LineChange::Added => Self::Added,
            LineChange::Removed => Self::Removed,
        }
    }
}

/// One of a subscription's prices, before and after a rollout's change.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = PriceChangeLine)]
pub struct WebhookOutPriceChangeLine {
    pub name: String,
    /// The one amount it is priced by, in the currency's major unit; absent for tiers or packages,
    /// for a price added (`current`) or removed (`new`).
    #[serde(with = "rust_decimal::serde::str_option")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub current: Option<rust_decimal::Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub new: Option<rust_decimal::Decimal>,
    /// Billed by usage: its rate changes, the period amounts do not show it.
    pub usage: bool,
    pub change: WebhookOutPriceLineChange,
}

impl From<PriceLine> for WebhookOutPriceChangeLine {
    fn from(line: PriceLine) -> Self {
        Self {
            current: line.current.filter(|_| line.change != LineChange::Added),
            new: line.new.filter(|_| line.change != LineChange::Removed),
            name: line.name,
            usage: line.usage,
            change: line.change.into(),
        }
    }
}

/// A rollout's price change on a subscription: written on it to apply on `effective_date`
/// (`.scheduled`), in force (`.applied`), or withdrawn before its date (`.withdrawn`).
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = PriceChangeEventData)]
pub struct WebhookOutPriceChangeEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub subscription_id: SubscriptionId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub rollout_id: RolloutId,
    /// When the whole change is in force: a renewal, or a contract's term end.
    pub effective_date: NaiveDate,
    /// A ramp's first step, half of each price change, before `effective_date`.
    pub ramp_from: Option<NaiveDate>,
    pub currency: String,
    /// A billing period's recurring amount before the change, in minor units, coupons taken off
    /// and usage aside; absent when the date is past what can be projected.
    pub before_amount: Option<i64>,
    /// The same after the change.
    pub after_amount: Option<i64>,
    /// The same at a ramp's first step.
    pub first_step_amount: Option<i64>,
    /// Months in the billing period the amounts are of.
    pub period_months: u32,
    pub lines: Vec<WebhookOutPriceChangeLine>,
    pub occurred_at: ApiDateTime,
}

impl From<PriceChangeEvent> for WebhookOutPriceChangeEventData {
    fn from(event: PriceChangeEvent) -> Self {
        Self {
            subscription_id: event.subscription_id,
            customer_id: event.customer_id,
            rollout_id: event.rollout_id,
            effective_date: event.effective_date,
            ramp_from: event.ramp_from,
            currency: event.currency,
            before_amount: event.before,
            after_amount: event.after,
            first_step_amount: event.after_first_step,
            period_months: event.period_months,
            lines: event.lines.into_iter().map(Into::into).collect(),
            occurred_at: ApiDateTime::utc(event.occurred_at),
        }
    }
}

macro_rules! wallet_webhook_event {
    ($($event:ident($data:ty) as $schema:ident),+ $(,)?) => {$(
        #[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
        #[schema(as = $schema)]
        pub struct $event {
            #[serde(serialize_with = "string_serde::serialize")]
            pub id: EventId,
            #[serde(rename = "type")]
            pub event_type: WebhookOutEventTypeEnum,
            #[serde(flatten)]
            pub data: $data,
            pub timestamp: ApiDateTime,
        }

    )+};
}

wallet_webhook_event!(
    WebhookOutWalletFundedEvent(WebhookOutWalletFundedEventData) as WalletFundedEvent,
    WebhookOutWalletDebitedEvent(WebhookOutWalletDebitedEventData) as WalletDebitedEvent,
    WebhookOutCreditGrantExpiredEvent(WebhookOutCreditGrantExpiredEventData)
        as CreditGrantExpiredEvent,
    WebhookOutCreditGrantUpdatedEvent(WebhookOutCreditGrantUpdatedEventData)
        as CreditGrantUpdatedEvent,
    WebhookOutWalletBalanceLowEvent(WebhookOutWalletBalanceLowEventData) as WalletBalanceLowEvent,
    WebhookOutWalletDepletedEvent(WebhookOutWalletDepletedEventData) as WalletDepletedEvent,
    WebhookOutWalletRecoveredEvent(WebhookOutWalletRecoveredEventData) as WalletRecoveredEvent,
    WebhookOutWalletCreditUnrecoveredEvent(WebhookOutWalletCreditUnrecoveredEventData)
        as WalletCreditUnrecoveredEvent,
    WebhookOutWalletCreditRecoveredEvent(WebhookOutWalletCreditRecoveredEventData)
        as WalletCreditRecoveredEvent,
    WebhookOutAutoTopUpEvent(WebhookOutAutoTopUpEventData) as AutoTopUpEvent,
    WebhookOutAutoTopUpConsentChangedEvent(WebhookOutAutoTopUpConsentChangedEventData)
        as AutoTopUpConsentChangedEvent,
    WebhookOutAutoTopUpCapReachedEvent(WebhookOutAutoTopUpCapReachedEventData)
        as AutoTopUpCapReachedEvent,
    WebhookOutEntitlementAlertEvent(WebhookOutEntitlementAlertEventData)
        as EntitlementAlertWebhookEvent,
    WebhookOutSpendLimitAlertEvent(WebhookOutSpendLimitAlertEventData)
        as SpendLimitAlertWebhookEvent,
    WebhookOutTooManyGroupsEvent(WebhookOutTooManyGroupsEventData) as TooManyGroupsWebhookEvent,
    WebhookOutCheckoutPaymentKeptAsCreditEvent(WebhookOutCheckoutPaymentKeptAsCreditEventData)
        as CheckoutPaymentKeptAsCreditEvent,
    WebhookOutRetentionSessionEvent(WebhookOutRetentionSessionEventData)
        as RetentionSessionWebhookEvent,
    WebhookOutRetentionContactRequestEvent(WebhookOutRetentionContactRequestEventData)
        as RetentionContactRequestWebhookEvent,
    WebhookOutFeatureRequestEvent(WebhookOutFeatureRequestEventData) as FeatureRequestWebhookEvent,
    WebhookOutSqlScheduledRunEvent(WebhookOutSqlScheduledRunEventData)
        as SqlScheduledRunWebhookEvent,
    WebhookOutAlertTriggeredEvent(WebhookOutAlertTriggeredEventData) as AlertTriggeredWebhookEvent,
    WebhookOutCustomerActivationEvent(WebhookOutCustomerActivationEventData)
        as CustomerActivationWebhookEvent,
    WebhookOutRenewalUpcomingEvent(WebhookOutRenewalUpcomingEventData)
        as RenewalUpcomingWebhookEvent,
    WebhookOutInvoiceFinalizeFailedEvent(WebhookOutInvoiceFinalizeFailedEventData)
        as InvoiceFinalizeFailedWebhookEvent,
    WebhookOutWorkflowRunEvent(WebhookOutWorkflowRunEventData) as WorkflowRunWebhookEvent,
    WebhookOutCustomerSignalEvent(WebhookOutCustomerSignalEventData) as CustomerSignalWebhookEvent,
    WebhookOutOverrideEndingEvent(WebhookOutOverrideEndingEventData) as OverrideEndingWebhookEvent,
    WebhookOutTrialEndingEvent(WebhookOutTrialEndingEventData) as TrialEndingWebhookEvent,
    WebhookOutTrialEndedEvent(WebhookOutTrialEndedEventData) as TrialEndedWebhookEvent,
    WebhookOutOfferAppliedEvent(WebhookOutOfferAppliedEventData) as OfferAppliedWebhookEvent,
    WebhookOutOfferGrantEndedEvent(WebhookOutOfferGrantEndedEventData)
        as OfferGrantEndedWebhookEvent,
    WebhookOutPriceChangeEvent(WebhookOutPriceChangeEventData) as PriceChangeWebhookEvent,
);

/// Event-specific webhook schemas for type-safe webhook payloads

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CustomerEvent)]
pub struct WebhookOutCustomerEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutCustomerEventData,
    pub timestamp: ApiDateTime,
}

/// One rule the document did not satisfy, in the standard's own vocabulary.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = EInvoicingFinding)]
pub struct WebhookOutEInvoicingFinding {
    /// The rule identifier — "BR-11", "PEPPOL-EN16931-R003".
    pub rule: String,
    /// The business term path it is about — "BG-8/BT-55".
    pub term: String,
    pub message: String,
    pub hint: Option<String>,
}

/// Emitted once the accounting PDF is stored. This is also the moment the e-invoicing
/// outcome is known: the structured document is produced with the PDF, not at finalization.
#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = InvoiceDocumentsEventData)]
pub struct WebhookOutInvoiceDocumentsEventData {
    #[serde(serialize_with = "string_serde::serialize")]
    pub invoice_id: InvoiceId,
    #[serde(serialize_with = "string_serde::serialize")]
    pub customer_id: CustomerId,
    pub pdf_document_id: String,
    /// The structured e-invoice stored beside the PDF, when one was produced.
    pub xml_document_id: Option<String>,
    /// Absent when the invoicing entity had not opted in.
    pub einvoicing_status: Option<EInvoicingStatus>,
    /// The profile the document was checked against, e.g. "EN 16931".
    pub einvoicing_profile: Option<String>,
    /// Empty unless the status is `failed`.
    pub einvoicing_findings: Vec<WebhookOutEInvoicingFinding>,
    /// Set when generation failed for a reason that is not a business rule.
    pub einvoicing_error: Option<String>,
}

impl From<InvoicePdfGeneratedEvent> for WebhookOutInvoiceDocumentsEventData {
    fn from(event: InvoicePdfGeneratedEvent) -> Self {
        let report = event.einvoicing_report;
        WebhookOutInvoiceDocumentsEventData {
            invoice_id: event.invoice_id,
            customer_id: event.customer_id,
            pdf_document_id: event.pdf_id.to_string(),
            xml_document_id: event.xml_id.map(|id| id.to_string()),
            einvoicing_status: event.einvoicing_status.map(Into::into),
            einvoicing_profile: report.as_ref().map(|r| r.profile.clone()),
            einvoicing_findings: report
                .as_ref()
                .map(|r| {
                    r.findings
                        .iter()
                        .map(|f| WebhookOutEInvoicingFinding {
                            rule: f.rule.clone(),
                            term: f.term.clone(),
                            message: f.message.clone(),
                            hint: f.hint.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            einvoicing_error: report.and_then(|r| r.error),
        }
    }
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = InvoiceDocumentsEvent)]
pub struct WebhookOutInvoiceDocumentsEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutInvoiceDocumentsEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = InvoiceEvent)]
pub struct WebhookOutInvoiceEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutInvoiceEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = SubscriptionEvent)]
pub struct WebhookOutSubscriptionEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutSubscriptionEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = MetricEvent)]
pub struct WebhookOutMetricEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutMetricEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = QuoteEvent)]
pub struct WebhookOutQuoteEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutQuoteEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CreditNoteEvent)]
pub struct WebhookOutCreditNoteEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutCreditNoteEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = PlanEvent)]
pub struct WebhookOutPlanEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutPlanEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = ProductEvent)]
pub struct WebhookOutProductEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutProductEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = CouponEvent)]
pub struct WebhookOutCouponEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutCouponEventData,
    pub timestamp: ApiDateTime,
}

#[skip_serializing_none]
#[derive(Clone, Debug, Serialize, utoipa::ToSchema)]
#[schema(as = AddOnEvent)]
pub struct WebhookOutAddOnEvent {
    #[serde(serialize_with = "string_serde::serialize")]
    pub id: EventId,
    #[serde(rename = "type")]
    pub event_type: WebhookOutEventTypeEnum,
    #[serde(flatten)]
    pub data: WebhookOutAddOnEventData,
    pub timestamp: ApiDateTime,
}

#[derive(
    Debug,
    Copy,
    Clone,
    Eq,
    PartialEq,
    Hash,
    Display,
    EnumIter,
    EnumString,
    Serialize,
    utoipa::ToSchema,
)]
/// An event type, as a payload's `type` names it: the resource and what happened to it
/// (`invoice.paid`).
#[schema(as = EventType)]
pub enum WebhookOutEventTypeEnum {
    #[strum(serialize = "metric.created")]
    #[serde(rename = "metric.created")]
    BillableMetricCreated,
    #[strum(serialize = "customer.created")]
    #[serde(rename = "customer.created")]
    CustomerCreated,
    #[strum(serialize = "customer.updated")]
    #[serde(rename = "customer.updated")]
    CustomerUpdated,
    #[strum(serialize = "subscription.created")]
    #[serde(rename = "subscription.created")]
    SubscriptionCreated,
    #[strum(serialize = "subscription.updated")]
    #[serde(rename = "subscription.updated")]
    SubscriptionUpdated,
    #[strum(serialize = "subscription.cancelled")]
    #[serde(rename = "subscription.cancelled")]
    SubscriptionCancelled,
    #[strum(serialize = "subscription.ended")]
    #[serde(rename = "subscription.ended")]
    SubscriptionEnded,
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
    #[strum(serialize = "invoice.marked_uncollectible")]
    #[serde(rename = "invoice.marked_uncollectible")]
    InvoiceMarkedUncollectible,
    #[strum(serialize = "invoice.consolidated")]
    #[serde(rename = "invoice.consolidated")]
    InvoiceConsolidated,
    #[strum(serialize = "invoice.deleted")]
    #[serde(rename = "invoice.deleted")]
    InvoiceDeleted,
    #[strum(serialize = "invoice.accounting_pdf_generated")]
    #[serde(rename = "invoice.accounting_pdf_generated")]
    InvoiceAccountingPdfGenerated,
    #[strum(serialize = "quote.accepted")]
    #[serde(rename = "quote.accepted")]
    QuoteAccepted,
    #[strum(serialize = "quote.converted")]
    #[serde(rename = "quote.converted")]
    QuoteConverted,
    #[strum(serialize = "quote.sent")]
    #[serde(rename = "quote.sent")]
    QuoteSent,
    #[strum(serialize = "quote.declined")]
    #[serde(rename = "quote.declined")]
    QuoteDeclined,
    #[strum(serialize = "quote.cancelled")]
    #[serde(rename = "quote.cancelled")]
    QuoteCancelled,
    #[strum(serialize = "quote.expired")]
    #[serde(rename = "quote.expired")]
    QuoteExpired,
    #[strum(serialize = "quote.conversion_failed")]
    #[serde(rename = "quote.conversion_failed")]
    QuoteConversionFailed,
    #[strum(serialize = "credit_note.created")]
    #[serde(rename = "credit_note.created")]
    CreditNoteCreated,
    #[strum(serialize = "credit_note.finalized")]
    #[serde(rename = "credit_note.finalized")]
    CreditNoteFinalized,
    #[strum(serialize = "credit_note.voided")]
    #[serde(rename = "credit_note.voided")]
    CreditNoteVoided,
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
    #[strum(serialize = "metric.updated")]
    #[serde(rename = "metric.updated")]
    BillableMetricUpdated,
    #[strum(serialize = "metric.archived")]
    #[serde(rename = "metric.archived")]
    BillableMetricArchived,
    #[strum(serialize = "coupon.created")]
    #[serde(rename = "coupon.created")]
    CouponCreated,
    #[strum(serialize = "coupon.updated")]
    #[serde(rename = "coupon.updated")]
    CouponUpdated,
    #[strum(serialize = "coupon.archived")]
    #[serde(rename = "coupon.archived")]
    CouponArchived,
    #[strum(serialize = "addon.created")]
    #[serde(rename = "addon.created")]
    AddOnCreated,
    #[strum(serialize = "addon.updated")]
    #[serde(rename = "addon.updated")]
    AddOnUpdated,
    #[strum(serialize = "addon.archived")]
    #[serde(rename = "addon.archived")]
    AddOnArchived,
    #[strum(serialize = "refund.issued")]
    #[serde(rename = "refund.issued")]
    RefundIssued,
    #[strum(serialize = "refund.settled")]
    #[serde(rename = "refund.settled")]
    RefundSettled,
    #[strum(serialize = "refund.failed")]
    #[serde(rename = "refund.failed")]
    RefundFailed,
    #[strum(serialize = "payment.reversed")]
    #[serde(rename = "payment.reversed")]
    PaymentReversed,
    #[strum(serialize = "payment.reinstated")]
    #[serde(rename = "payment.reinstated")]
    PaymentReinstated,
    #[strum(serialize = "payment.failed")]
    #[serde(rename = "payment.failed")]
    PaymentFailed,
    #[strum(serialize = "payment.succeeded")]
    #[serde(rename = "payment.succeeded")]
    PaymentSucceeded,
    #[strum(serialize = "wallet.funded")]
    #[serde(rename = "wallet.funded")]
    WalletFunded,
    #[strum(serialize = "wallet.debited")]
    #[serde(rename = "wallet.debited")]
    WalletDebited,
    #[strum(serialize = "wallet.balance_low")]
    #[serde(rename = "wallet.balance_low")]
    WalletBalanceLow,
    #[strum(serialize = "wallet.credit_unrecovered")]
    #[serde(rename = "wallet.credit_unrecovered")]
    WalletCreditUnrecovered,
    #[strum(serialize = "wallet.credit_recovered")]
    #[serde(rename = "wallet.credit_recovered")]
    WalletCreditRecovered,
    #[strum(serialize = "wallet.auto_top_up_failed")]
    #[serde(rename = "wallet.auto_top_up_failed")]
    AutoTopUpFailed,
    #[strum(serialize = "wallet.auto_top_up_suspended")]
    #[serde(rename = "wallet.auto_top_up_suspended")]
    AutoTopUpSuspended,
    #[strum(serialize = "wallet.auto_top_up_consent_changed")]
    #[serde(rename = "wallet.auto_top_up_consent_changed")]
    AutoTopUpConsentChanged,
    #[strum(serialize = "wallet.depleted")]
    #[serde(rename = "wallet.depleted")]
    WalletDepleted,
    #[strum(serialize = "wallet.recovered")]
    #[serde(rename = "wallet.recovered")]
    WalletRecovered,
    #[strum(serialize = "wallet.auto_top_up_cap_reached")]
    #[serde(rename = "wallet.auto_top_up_cap_reached")]
    AutoTopUpCapReached,
    #[strum(serialize = "credit_grant.expired")]
    #[serde(rename = "credit_grant.expired")]
    CreditGrantExpired,
    #[strum(serialize = "credit_grant.updated")]
    #[serde(rename = "credit_grant.updated")]
    CreditGrantUpdated,
    #[strum(serialize = "entitlement.usage_threshold_reached")]
    #[serde(rename = "entitlement.usage_threshold_reached")]
    EntitlementUsageThresholdReached,
    #[strum(serialize = "entitlement.limit_reached")]
    #[serde(rename = "entitlement.limit_reached")]
    EntitlementLimitReached,
    #[strum(serialize = "spend_limit.threshold_reached")]
    #[serde(rename = "spend_limit.threshold_reached")]
    SpendLimitThresholdReached,
    #[strum(serialize = "spend_limit.reached")]
    #[serde(rename = "spend_limit.reached")]
    SpendLimitReached,
    #[strum(serialize = "spend_limit.cleared")]
    #[serde(rename = "spend_limit.cleared")]
    SpendLimitCleared,
    #[strum(serialize = "entitlement.too_many_groups")]
    #[serde(rename = "entitlement.too_many_groups")]
    EntitlementTooManyGroups,
    #[strum(serialize = "checkout_session.payment_kept_as_credit")]
    #[serde(rename = "checkout_session.payment_kept_as_credit")]
    CheckoutPaymentKeptAsCredit,
    #[strum(serialize = "retention.session_completed")]
    #[serde(rename = "retention.session_completed")]
    RetentionSessionCompleted,
    #[strum(serialize = "retention.contact_requested")]
    #[serde(rename = "retention.contact_requested")]
    RetentionContactRequested,
    #[strum(serialize = "feature_request.created")]
    #[serde(rename = "feature_request.created")]
    FeatureRequestCreated,
    #[strum(serialize = "feature_request.resolved")]
    #[serde(rename = "feature_request.resolved")]
    FeatureRequestResolved,
    #[strum(serialize = "sql.scheduled_run.completed")]
    #[serde(rename = "sql.scheduled_run.completed")]
    SqlScheduledRunCompleted,
    #[strum(serialize = "alert.triggered")]
    #[serde(rename = "alert.triggered")]
    AlertTriggered,
    #[strum(serialize = "customer.milestone_reached")]
    #[serde(rename = "customer.milestone_reached")]
    CustomerMilestoneReached,
    #[strum(serialize = "customer.activated")]
    #[serde(rename = "customer.activated")]
    CustomerActivated,
    #[strum(serialize = "customer.activation_stalled")]
    #[serde(rename = "customer.activation_stalled")]
    CustomerActivationStalled,
    #[strum(serialize = "subscription.renewal_upcoming")]
    #[serde(rename = "subscription.renewal_upcoming")]
    SubscriptionRenewalUpcoming,
    #[strum(serialize = "invoice.finalize_failed")]
    #[serde(rename = "invoice.finalize_failed")]
    InvoiceFinalizeFailed,
    #[strum(serialize = "entitlement.override_ending_soon")]
    #[serde(rename = "entitlement.override_ending_soon")]
    EntitlementOverrideEndingSoon,
    #[strum(serialize = "entitlement.override_ended")]
    #[serde(rename = "entitlement.override_ended")]
    EntitlementOverrideEnded,
    #[strum(serialize = "subscription.trial_ending_soon")]
    #[serde(rename = "subscription.trial_ending_soon")]
    SubscriptionTrialEndingSoon,
    #[strum(serialize = "workflow_run.started")]
    #[serde(rename = "workflow_run.started")]
    WorkflowRunStarted,
    #[strum(serialize = "workflow_run.succeeded")]
    #[serde(rename = "workflow_run.succeeded")]
    WorkflowRunSucceeded,
    #[strum(serialize = "workflow_run.failed")]
    #[serde(rename = "workflow_run.failed")]
    WorkflowRunFailed,
    #[strum(serialize = "customer_signal.raised")]
    #[serde(rename = "customer_signal.raised")]
    CustomerSignalRaised,
    #[strum(serialize = "customer_signal.escalated")]
    #[serde(rename = "customer_signal.escalated")]
    CustomerSignalEscalated,
    #[strum(serialize = "customer_signal.resolved")]
    #[serde(rename = "customer_signal.resolved")]
    CustomerSignalResolved,
    #[strum(serialize = "subscription.trial_ended")]
    #[serde(rename = "subscription.trial_ended")]
    SubscriptionTrialEnded,
    #[strum(serialize = "offer.applied")]
    #[serde(rename = "offer.applied")]
    OfferApplied,
    #[strum(serialize = "offer.grant_ended")]
    #[serde(rename = "offer.grant_ended")]
    OfferGrantEnded,
    #[strum(serialize = "subscription.price_change.scheduled")]
    #[serde(rename = "subscription.price_change.scheduled")]
    SubscriptionPriceChangeScheduled,
    #[strum(serialize = "subscription.price_change.applied")]
    #[serde(rename = "subscription.price_change.applied")]
    SubscriptionPriceChangeApplied,
    #[strum(serialize = "subscription.price_change.withdrawn")]
    #[serde(rename = "subscription.price_change.withdrawn")]
    SubscriptionPriceChangeWithdrawn,
}

/// What an endpoint listing no event types receives while its payloads are API v1's: v2.3.3's
/// event types. One on an API v2 version receives every type.
pub const API_V1_EVENT_TYPES: [WebhookOutEventTypeEnum; 57] = [
    WebhookOutEventTypeEnum::BillableMetricCreated,
    WebhookOutEventTypeEnum::CustomerCreated,
    WebhookOutEventTypeEnum::SubscriptionCreated,
    WebhookOutEventTypeEnum::SubscriptionUpdated,
    WebhookOutEventTypeEnum::SubscriptionCancelled,
    WebhookOutEventTypeEnum::SubscriptionEnded,
    WebhookOutEventTypeEnum::InvoiceCreated,
    WebhookOutEventTypeEnum::InvoiceFinalized,
    WebhookOutEventTypeEnum::InvoicePaid,
    WebhookOutEventTypeEnum::InvoiceVoided,
    WebhookOutEventTypeEnum::InvoiceClosed,
    WebhookOutEventTypeEnum::InvoiceConsolidated,
    WebhookOutEventTypeEnum::InvoiceDeleted,
    WebhookOutEventTypeEnum::InvoiceAccountingPdfGenerated,
    WebhookOutEventTypeEnum::QuoteAccepted,
    WebhookOutEventTypeEnum::QuoteConverted,
    WebhookOutEventTypeEnum::CreditNoteCreated,
    WebhookOutEventTypeEnum::CreditNoteFinalized,
    WebhookOutEventTypeEnum::CreditNoteVoided,
    WebhookOutEventTypeEnum::PlanCreated,
    WebhookOutEventTypeEnum::PlanPublished,
    WebhookOutEventTypeEnum::PlanArchived,
    WebhookOutEventTypeEnum::ProductCreated,
    WebhookOutEventTypeEnum::ProductUpdated,
    WebhookOutEventTypeEnum::ProductArchived,
    WebhookOutEventTypeEnum::BillableMetricUpdated,
    WebhookOutEventTypeEnum::BillableMetricArchived,
    WebhookOutEventTypeEnum::CouponCreated,
    WebhookOutEventTypeEnum::CouponUpdated,
    WebhookOutEventTypeEnum::CouponArchived,
    WebhookOutEventTypeEnum::AddOnCreated,
    WebhookOutEventTypeEnum::AddOnUpdated,
    WebhookOutEventTypeEnum::AddOnArchived,
    WebhookOutEventTypeEnum::RefundIssued,
    WebhookOutEventTypeEnum::RefundSettled,
    WebhookOutEventTypeEnum::RefundFailed,
    WebhookOutEventTypeEnum::PaymentReversed,
    WebhookOutEventTypeEnum::PaymentReinstated,
    WebhookOutEventTypeEnum::PaymentFailed,
    WebhookOutEventTypeEnum::WalletFunded,
    WebhookOutEventTypeEnum::WalletDebited,
    WebhookOutEventTypeEnum::WalletBalanceLow,
    WebhookOutEventTypeEnum::WalletCreditUnrecovered,
    WebhookOutEventTypeEnum::WalletCreditRecovered,
    WebhookOutEventTypeEnum::AutoTopUpFailed,
    WebhookOutEventTypeEnum::AutoTopUpSuspended,
    WebhookOutEventTypeEnum::AutoTopUpConsentChanged,
    WebhookOutEventTypeEnum::WalletDepleted,
    WebhookOutEventTypeEnum::WalletRecovered,
    WebhookOutEventTypeEnum::AutoTopUpCapReached,
    WebhookOutEventTypeEnum::CreditGrantExpired,
    WebhookOutEventTypeEnum::EntitlementUsageThresholdReached,
    WebhookOutEventTypeEnum::EntitlementLimitReached,
    WebhookOutEventTypeEnum::SpendLimitThresholdReached,
    WebhookOutEventTypeEnum::SpendLimitReached,
    WebhookOutEventTypeEnum::SpendLimitCleared,
    WebhookOutEventTypeEnum::EntitlementTooManyGroups,
];

#[derive(Debug, Display, EnumIter, EnumString, Copy, Clone)]
pub enum WebhookOutEventGroupEnum {
    #[strum(serialize = "customer")]
    Customer,
    #[strum(serialize = "subscription")]
    Subscription,
    #[strum(serialize = "invoice")]
    Invoice,
    /// The accounting PDF and, when opted in, the e-invoice beside it.
    #[strum(serialize = "invoice_documents")]
    InvoiceDocuments,
    #[strum(serialize = "metric")]
    BillableMetric,
    #[strum(serialize = "quote")]
    Quote,
    #[strum(serialize = "credit_note")]
    CreditNote,
    #[strum(serialize = "plan")]
    Plan,
    #[strum(serialize = "product")]
    Product,
    #[strum(serialize = "coupon")]
    Coupon,
    #[strum(serialize = "addon")]
    AddOn,
    /// Money given back or clawed back on a settled payment.
    #[strum(serialize = "payment")]
    Payment,
    /// Credit entering or leaving a customer's wallet, and its automatic top-up.
    #[strum(serialize = "wallet")]
    Wallet,
    #[strum(serialize = "credit_grant")]
    CreditGrant,
    /// A feature entitlement's usage nearing or reaching its limit.
    #[strum(serialize = "entitlement")]
    Entitlement,
    /// A customer's usage charges nearing, reaching or falling back under a spend limit.
    #[strum(serialize = "spend_limit")]
    SpendLimit,
    /// A self-serve checkout's outcome beside its subscription.
    #[strum(serialize = "checkout")]
    Checkout,
    /// A customer finishing the portal cancel flow: saved by an offer, asking to be contacted, or
    /// cancelled.
    #[strum(serialize = "retention")]
    Retention,
    /// A customer asking for features, a trial or more of a limit, and the answer.
    #[strum(serialize = "feature_request")]
    FeatureRequest,
    /// A customer's activation: milestones reached, activated, stalled.
    #[strum(serialize = "customer_activation")]
    CustomerActivation,
    /// A scheduled SQL query's run: its CSV, or why it failed.
    #[strum(serialize = "sql")]
    Sql,
    /// A workflow run starting, succeeding or failing.
    #[strum(serialize = "workflow_run")]
    WorkflowRun,
    /// A customer's built-in signal raised, escalated or resolved.
    #[strum(serialize = "customer_signal")]
    CustomerSignal,
    /// A monitor or a signal of Intelligence fired.
    #[strum(serialize = "alert")]
    Alert,
}

impl WebhookOutEventGroupEnum {
    /// Delivered to the endpoints that subscribe, but not published in the spec while the
    /// endpoints of the same feature are beta.
    pub fn is_beta(&self) -> bool {
        matches!(self, WebhookOutEventGroupEnum::Entitlement)
    }

    pub fn schema_name(&self) -> &'static str {
        match self {
            WebhookOutEventGroupEnum::Customer => "CustomerEvent",
            WebhookOutEventGroupEnum::Subscription => "SubscriptionEvent",
            WebhookOutEventGroupEnum::Invoice => "InvoiceEvent",
            WebhookOutEventGroupEnum::InvoiceDocuments => "InvoiceDocumentsEvent",
            WebhookOutEventGroupEnum::BillableMetric => "MetricEvent",
            WebhookOutEventGroupEnum::Quote => "QuoteEvent",
            WebhookOutEventGroupEnum::CreditNote => "CreditNoteEvent",
            WebhookOutEventGroupEnum::Plan => "PlanEvent",
            WebhookOutEventGroupEnum::Product => "ProductEvent",
            WebhookOutEventGroupEnum::Coupon => "CouponEvent",
            WebhookOutEventGroupEnum::AddOn => "AddOnEvent",
            WebhookOutEventGroupEnum::Payment => "PaymentEvent",
            WebhookOutEventGroupEnum::Wallet => "WalletFundedEvent",
            WebhookOutEventGroupEnum::CreditGrant => "CreditGrantExpiredEvent",
            WebhookOutEventGroupEnum::Entitlement => "EntitlementAlertWebhookEvent",
            WebhookOutEventGroupEnum::SpendLimit => "SpendLimitAlertWebhookEvent",
            WebhookOutEventGroupEnum::Checkout => "CheckoutPaymentKeptAsCreditEvent",
            WebhookOutEventGroupEnum::Retention => "RetentionSessionWebhookEvent",
            WebhookOutEventGroupEnum::FeatureRequest => "FeatureRequestWebhookEvent",
            WebhookOutEventGroupEnum::Sql => "SqlScheduledRunWebhookEvent",
            WebhookOutEventGroupEnum::Alert => "AlertTriggeredWebhookEvent",
            WebhookOutEventGroupEnum::CustomerActivation => "CustomerActivationWebhookEvent",
            WebhookOutEventGroupEnum::WorkflowRun => "WorkflowRunWebhookEvent",
            WebhookOutEventGroupEnum::CustomerSignal => "CustomerSignalWebhookEvent",
        }
    }
}

impl WebhookOutEventTypeEnum {
    /// Emitted by what only a module runs (the live usage controls, feature requests…): published
    /// when the edition's modules emit it.
    pub fn needs_module(&self) -> bool {
        matches!(
            self,
            WebhookOutEventTypeEnum::WalletBalanceLow
                | WebhookOutEventTypeEnum::WalletDepleted
                | WebhookOutEventTypeEnum::WalletRecovered
                | WebhookOutEventTypeEnum::AutoTopUpFailed
                | WebhookOutEventTypeEnum::AutoTopUpSuspended
                | WebhookOutEventTypeEnum::AutoTopUpConsentChanged
                | WebhookOutEventTypeEnum::AutoTopUpCapReached
                | WebhookOutEventTypeEnum::EntitlementUsageThresholdReached
                | WebhookOutEventTypeEnum::EntitlementLimitReached
                | WebhookOutEventTypeEnum::EntitlementTooManyGroups
                | WebhookOutEventTypeEnum::SubscriptionRenewalUpcoming
                | WebhookOutEventTypeEnum::SpendLimitThresholdReached
                | WebhookOutEventTypeEnum::SpendLimitReached
                | WebhookOutEventTypeEnum::SpendLimitCleared
                | WebhookOutEventTypeEnum::RetentionSessionCompleted
                | WebhookOutEventTypeEnum::RetentionContactRequested
                | WebhookOutEventTypeEnum::FeatureRequestCreated
                | WebhookOutEventTypeEnum::FeatureRequestResolved
                | WebhookOutEventTypeEnum::SqlScheduledRunCompleted
                | WebhookOutEventTypeEnum::AlertTriggered
                | WebhookOutEventTypeEnum::CustomerMilestoneReached
                | WebhookOutEventTypeEnum::CustomerActivated
                | WebhookOutEventTypeEnum::CustomerActivationStalled
                | WebhookOutEventTypeEnum::WorkflowRunStarted
                | WebhookOutEventTypeEnum::WorkflowRunSucceeded
                | WebhookOutEventTypeEnum::WorkflowRunFailed
                | WebhookOutEventTypeEnum::CustomerSignalRaised
                | WebhookOutEventTypeEnum::CustomerSignalEscalated
                | WebhookOutEventTypeEnum::CustomerSignalResolved
                | WebhookOutEventTypeEnum::SubscriptionPriceChangeScheduled
                | WebhookOutEventTypeEnum::SubscriptionPriceChangeApplied
                | WebhookOutEventTypeEnum::SubscriptionPriceChangeWithdrawn
        )
    }

    pub fn group(&self) -> WebhookOutEventGroupEnum {
        match self {
            WebhookOutEventTypeEnum::CustomerCreated => WebhookOutEventGroupEnum::Customer,
            WebhookOutEventTypeEnum::CustomerUpdated => WebhookOutEventGroupEnum::Customer,
            WebhookOutEventTypeEnum::SubscriptionCreated => WebhookOutEventGroupEnum::Subscription,
            WebhookOutEventTypeEnum::SubscriptionUpdated => WebhookOutEventGroupEnum::Subscription,
            WebhookOutEventTypeEnum::SubscriptionCancelled => {
                WebhookOutEventGroupEnum::Subscription
            }
            WebhookOutEventTypeEnum::SubscriptionEnded
            | WebhookOutEventTypeEnum::SubscriptionRenewalUpcoming
            | WebhookOutEventTypeEnum::SubscriptionTrialEndingSoon
            | WebhookOutEventTypeEnum::SubscriptionTrialEnded
            | WebhookOutEventTypeEnum::OfferApplied
            | WebhookOutEventTypeEnum::OfferGrantEnded => WebhookOutEventGroupEnum::Subscription,
            WebhookOutEventTypeEnum::SubscriptionPriceChangeScheduled
            | WebhookOutEventTypeEnum::SubscriptionPriceChangeApplied
            | WebhookOutEventTypeEnum::SubscriptionPriceChangeWithdrawn => {
                WebhookOutEventGroupEnum::Subscription
            }
            WebhookOutEventTypeEnum::InvoiceCreated => WebhookOutEventGroupEnum::Invoice,
            WebhookOutEventTypeEnum::InvoiceFinalized => WebhookOutEventGroupEnum::Invoice,
            WebhookOutEventTypeEnum::InvoicePaid => WebhookOutEventGroupEnum::Invoice,
            WebhookOutEventTypeEnum::InvoiceVoided => WebhookOutEventGroupEnum::Invoice,
            WebhookOutEventTypeEnum::InvoiceClosed => WebhookOutEventGroupEnum::Invoice,
            WebhookOutEventTypeEnum::InvoiceMarkedUncollectible => {
                WebhookOutEventGroupEnum::Invoice
            }
            WebhookOutEventTypeEnum::InvoiceConsolidated => WebhookOutEventGroupEnum::Invoice,
            WebhookOutEventTypeEnum::InvoiceDeleted => WebhookOutEventGroupEnum::Invoice,
            WebhookOutEventTypeEnum::InvoiceFinalizeFailed => WebhookOutEventGroupEnum::Invoice,
            WebhookOutEventTypeEnum::InvoiceAccountingPdfGenerated => {
                WebhookOutEventGroupEnum::InvoiceDocuments
            }
            WebhookOutEventTypeEnum::BillableMetricCreated => {
                WebhookOutEventGroupEnum::BillableMetric
            }
            WebhookOutEventTypeEnum::QuoteAccepted => WebhookOutEventGroupEnum::Quote,
            WebhookOutEventTypeEnum::QuoteConverted => WebhookOutEventGroupEnum::Quote,
            WebhookOutEventTypeEnum::QuoteSent => WebhookOutEventGroupEnum::Quote,
            WebhookOutEventTypeEnum::QuoteDeclined => WebhookOutEventGroupEnum::Quote,
            WebhookOutEventTypeEnum::QuoteCancelled => WebhookOutEventGroupEnum::Quote,
            WebhookOutEventTypeEnum::QuoteExpired => WebhookOutEventGroupEnum::Quote,
            WebhookOutEventTypeEnum::QuoteConversionFailed => WebhookOutEventGroupEnum::Quote,
            WebhookOutEventTypeEnum::CreditNoteCreated => WebhookOutEventGroupEnum::CreditNote,
            WebhookOutEventTypeEnum::CreditNoteFinalized => WebhookOutEventGroupEnum::CreditNote,
            WebhookOutEventTypeEnum::CreditNoteVoided => WebhookOutEventGroupEnum::CreditNote,
            WebhookOutEventTypeEnum::PlanCreated => WebhookOutEventGroupEnum::Plan,
            WebhookOutEventTypeEnum::PlanPublished => WebhookOutEventGroupEnum::Plan,
            WebhookOutEventTypeEnum::PlanArchived => WebhookOutEventGroupEnum::Plan,
            WebhookOutEventTypeEnum::ProductCreated => WebhookOutEventGroupEnum::Product,
            WebhookOutEventTypeEnum::ProductUpdated => WebhookOutEventGroupEnum::Product,
            WebhookOutEventTypeEnum::ProductArchived => WebhookOutEventGroupEnum::Product,
            WebhookOutEventTypeEnum::BillableMetricUpdated => {
                WebhookOutEventGroupEnum::BillableMetric
            }
            WebhookOutEventTypeEnum::BillableMetricArchived => {
                WebhookOutEventGroupEnum::BillableMetric
            }
            WebhookOutEventTypeEnum::CouponCreated => WebhookOutEventGroupEnum::Coupon,
            WebhookOutEventTypeEnum::CouponUpdated => WebhookOutEventGroupEnum::Coupon,
            WebhookOutEventTypeEnum::CouponArchived => WebhookOutEventGroupEnum::Coupon,
            WebhookOutEventTypeEnum::AddOnCreated => WebhookOutEventGroupEnum::AddOn,
            WebhookOutEventTypeEnum::AddOnUpdated => WebhookOutEventGroupEnum::AddOn,
            WebhookOutEventTypeEnum::AddOnArchived => WebhookOutEventGroupEnum::AddOn,
            WebhookOutEventTypeEnum::RefundIssued => WebhookOutEventGroupEnum::Payment,
            WebhookOutEventTypeEnum::RefundSettled => WebhookOutEventGroupEnum::Payment,
            WebhookOutEventTypeEnum::RefundFailed => WebhookOutEventGroupEnum::Payment,
            WebhookOutEventTypeEnum::PaymentReversed => WebhookOutEventGroupEnum::Payment,
            WebhookOutEventTypeEnum::PaymentReinstated => WebhookOutEventGroupEnum::Payment,
            WebhookOutEventTypeEnum::PaymentFailed => WebhookOutEventGroupEnum::Payment,
            WebhookOutEventTypeEnum::PaymentSucceeded => WebhookOutEventGroupEnum::Payment,
            WebhookOutEventTypeEnum::WalletFunded
            | WebhookOutEventTypeEnum::WalletDebited
            | WebhookOutEventTypeEnum::WalletBalanceLow
            | WebhookOutEventTypeEnum::WalletCreditUnrecovered
            | WebhookOutEventTypeEnum::WalletCreditRecovered
            | WebhookOutEventTypeEnum::AutoTopUpFailed
            | WebhookOutEventTypeEnum::AutoTopUpSuspended
            | WebhookOutEventTypeEnum::AutoTopUpConsentChanged
            | WebhookOutEventTypeEnum::WalletDepleted
            | WebhookOutEventTypeEnum::WalletRecovered
            | WebhookOutEventTypeEnum::AutoTopUpCapReached => WebhookOutEventGroupEnum::Wallet,
            WebhookOutEventTypeEnum::CreditGrantExpired
            | WebhookOutEventTypeEnum::CreditGrantUpdated => WebhookOutEventGroupEnum::CreditGrant,
            WebhookOutEventTypeEnum::EntitlementUsageThresholdReached
            | WebhookOutEventTypeEnum::EntitlementLimitReached
            | WebhookOutEventTypeEnum::EntitlementTooManyGroups
            | WebhookOutEventTypeEnum::EntitlementOverrideEndingSoon
            | WebhookOutEventTypeEnum::EntitlementOverrideEnded => {
                WebhookOutEventGroupEnum::Entitlement
            }
            WebhookOutEventTypeEnum::SpendLimitThresholdReached
            | WebhookOutEventTypeEnum::SpendLimitReached
            | WebhookOutEventTypeEnum::SpendLimitCleared => WebhookOutEventGroupEnum::SpendLimit,
            WebhookOutEventTypeEnum::RetentionSessionCompleted
            | WebhookOutEventTypeEnum::RetentionContactRequested => {
                WebhookOutEventGroupEnum::Retention
            }
            WebhookOutEventTypeEnum::FeatureRequestCreated
            | WebhookOutEventTypeEnum::FeatureRequestResolved => {
                WebhookOutEventGroupEnum::FeatureRequest
            }
            WebhookOutEventTypeEnum::SqlScheduledRunCompleted => WebhookOutEventGroupEnum::Sql,
            WebhookOutEventTypeEnum::AlertTriggered => WebhookOutEventGroupEnum::Alert,
            WebhookOutEventTypeEnum::CustomerMilestoneReached
            | WebhookOutEventTypeEnum::CustomerActivated
            | WebhookOutEventTypeEnum::CustomerActivationStalled => {
                WebhookOutEventGroupEnum::CustomerActivation
            }
            WebhookOutEventTypeEnum::WorkflowRunStarted
            | WebhookOutEventTypeEnum::WorkflowRunSucceeded
            | WebhookOutEventTypeEnum::WorkflowRunFailed => WebhookOutEventGroupEnum::WorkflowRun,
            WebhookOutEventTypeEnum::CustomerSignalRaised
            | WebhookOutEventTypeEnum::CustomerSignalEscalated
            | WebhookOutEventTypeEnum::CustomerSignalResolved => {
                WebhookOutEventGroupEnum::CustomerSignal
            }
            WebhookOutEventTypeEnum::CheckoutPaymentKeptAsCredit => {
                WebhookOutEventGroupEnum::Checkout
            }
        }
    }

    /// Payload schema of this event: one per group, except wallet events, which differ per type, and
    /// the too-many-groups events, which share one.
    pub fn schema_name(&self) -> &'static str {
        match self {
            WebhookOutEventTypeEnum::WalletDebited => "WalletDebitedEvent",
            WebhookOutEventTypeEnum::WalletBalanceLow => "WalletBalanceLowEvent",
            WebhookOutEventTypeEnum::WalletDepleted => "WalletDepletedEvent",
            WebhookOutEventTypeEnum::WalletRecovered => "WalletRecoveredEvent",
            WebhookOutEventTypeEnum::WalletCreditUnrecovered => "WalletCreditUnrecoveredEvent",
            WebhookOutEventTypeEnum::WalletCreditRecovered => "WalletCreditRecoveredEvent",
            WebhookOutEventTypeEnum::AutoTopUpFailed
            | WebhookOutEventTypeEnum::AutoTopUpSuspended => "AutoTopUpEvent",
            WebhookOutEventTypeEnum::AutoTopUpConsentChanged => "AutoTopUpConsentChangedEvent",
            WebhookOutEventTypeEnum::AutoTopUpCapReached => "AutoTopUpCapReachedEvent",
            WebhookOutEventTypeEnum::EntitlementTooManyGroups => "TooManyGroupsWebhookEvent",
            WebhookOutEventTypeEnum::SubscriptionRenewalUpcoming => "RenewalUpcomingWebhookEvent",
            WebhookOutEventTypeEnum::InvoiceFinalizeFailed => "InvoiceFinalizeFailedWebhookEvent",
            WebhookOutEventTypeEnum::EntitlementOverrideEndingSoon
            | WebhookOutEventTypeEnum::EntitlementOverrideEnded => "OverrideEndingWebhookEvent",
            WebhookOutEventTypeEnum::SubscriptionTrialEndingSoon => "TrialEndingWebhookEvent",
            WebhookOutEventTypeEnum::SubscriptionTrialEnded => "TrialEndedWebhookEvent",
            WebhookOutEventTypeEnum::OfferApplied => "OfferAppliedWebhookEvent",
            WebhookOutEventTypeEnum::OfferGrantEnded => "OfferGrantEndedWebhookEvent",
            WebhookOutEventTypeEnum::SubscriptionPriceChangeScheduled
            | WebhookOutEventTypeEnum::SubscriptionPriceChangeApplied
            | WebhookOutEventTypeEnum::SubscriptionPriceChangeWithdrawn => {
                "PriceChangeWebhookEvent"
            }
            WebhookOutEventTypeEnum::CreditGrantUpdated => "CreditGrantUpdatedEvent",
            WebhookOutEventTypeEnum::RetentionContactRequested => {
                "RetentionContactRequestWebhookEvent"
            }
            other => other.group().schema_name(),
        }
    }

    pub fn description(&self) -> String {
        match self {
            WebhookOutEventTypeEnum::CustomerCreated => "A new customer was created".to_string(),
            WebhookOutEventTypeEnum::CustomerUpdated => {
                "A customer was updated (details, addresses, owner, custom properties, ...)"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionCreated => {
                "A new subscription was created".to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionUpdated => {
                "A subscription was updated (plan change, amendment, seats, billing configuration, ...)"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionCancelled => {
                "A subscription was cancelled (its cancellation took effect)".to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionEnded => {
                "A subscription ended by reaching its fixed end date".to_string()
            }
            WebhookOutEventTypeEnum::InvoiceCreated => "A new invoice was created".to_string(),
            WebhookOutEventTypeEnum::InvoiceFinalized => "An invoice was finalized".to_string(),
            WebhookOutEventTypeEnum::InvoiceAccountingPdfGenerated => {
                "The accounting PDF of a finalized invoice was stored, with the e-invoicing outcome when the invoicing entity opted in"
                    .to_string()
            }
            WebhookOutEventTypeEnum::InvoicePaid => {
                "An invoice was paid, or credit notes settled its balance".to_string()
            }
            WebhookOutEventTypeEnum::InvoiceVoided => "An invoice was voided".to_string(),
            WebhookOutEventTypeEnum::InvoiceMarkedUncollectible => {
                "An invoice was written off: nothing more is collected on it".to_string()
            }
            WebhookOutEventTypeEnum::InvoiceClosed => {
                // Terminal, non-revenue event: a recurring usage-only period settled with
                // nothing to bill (total 0, no number). The earlier `invoice.created` draft is
                // closed here and will never finalize or be paid.
                "An empty recurring invoice was closed with nothing to bill".to_string()
            }
            WebhookOutEventTypeEnum::InvoiceConsolidated => {
                // Compensating event: the referenced (child) draft invoice was already announced
                // via `invoice.created` and is now superseded by the consolidated parent
                // (`consolidated_into_invoice_id`). Integrators should treat the child as merged and
                // follow the parent for finalization, payment and PDF.
                "An invoice was merged into a consolidated invoice and is superseded by its \
                 parent. Sent only for invoicing entities that consolidate recurring invoices (a \
                 plan feature)"
                    .to_string()
            }
            WebhookOutEventTypeEnum::InvoiceDeleted => {
                // Only a draft can be deleted, so the referenced invoice was never issued;
                // integrators should drop it rather than expect any further event on it.
                "A draft invoice was deleted".to_string()
            }
            WebhookOutEventTypeEnum::BillableMetricCreated => {
                "A new billable metric was created".to_string()
            }
            WebhookOutEventTypeEnum::QuoteAccepted => "A quote was accepted".to_string(),
            WebhookOutEventTypeEnum::QuoteConverted => {
                "A quote was converted into subscription".to_string()
            }
            WebhookOutEventTypeEnum::QuoteSent => "A quote was sent for signature".to_string(),
            WebhookOutEventTypeEnum::QuoteDeclined => "A quote was declined".to_string(),
            WebhookOutEventTypeEnum::QuoteCancelled => "A quote was cancelled".to_string(),
            WebhookOutEventTypeEnum::QuoteExpired => "A quote expired before it was signed".to_string(),
            WebhookOutEventTypeEnum::QuoteConversionFailed => "An accepted quote could not be converted into a subscription".to_string(),
            WebhookOutEventTypeEnum::CreditNoteCreated => {
                "A new credit note was created".to_string()
            }
            WebhookOutEventTypeEnum::CreditNoteFinalized => {
                "A credit note was finalized".to_string()
            }
            WebhookOutEventTypeEnum::CreditNoteVoided => "A credit note was voided".to_string(),
            WebhookOutEventTypeEnum::PlanCreated => "A new plan was created".to_string(),
            WebhookOutEventTypeEnum::PlanPublished => "A plan version was published".to_string(),
            WebhookOutEventTypeEnum::PlanArchived => "A plan was archived".to_string(),
            WebhookOutEventTypeEnum::ProductCreated => "A new product was created".to_string(),
            WebhookOutEventTypeEnum::ProductUpdated => "A product was updated".to_string(),
            WebhookOutEventTypeEnum::ProductArchived => "A product was archived".to_string(),
            WebhookOutEventTypeEnum::BillableMetricUpdated => {
                "A billable metric was updated".to_string()
            }
            WebhookOutEventTypeEnum::BillableMetricArchived => {
                "A billable metric was archived".to_string()
            }
            WebhookOutEventTypeEnum::CouponCreated => "A new coupon was created".to_string(),
            WebhookOutEventTypeEnum::CouponUpdated => "A coupon was updated".to_string(),
            WebhookOutEventTypeEnum::CouponArchived => "A coupon was archived".to_string(),
            WebhookOutEventTypeEnum::AddOnCreated => "A new add-on was created".to_string(),
            WebhookOutEventTypeEnum::AddOnUpdated => "An add-on was updated".to_string(),
            WebhookOutEventTypeEnum::AddOnArchived => "An add-on was archived".to_string(),
            WebhookOutEventTypeEnum::RefundIssued => {
                "A refund was created and is on its way to the payment provider".to_string()
            }
            WebhookOutEventTypeEnum::RefundSettled => {
                // The invoice is untouched on purpose: the Refund credit note is what reduces it.
                "A refund was paid back to the customer; the invoice keeps its amount due"
                    .to_string()
            }
            WebhookOutEventTypeEnum::RefundFailed => {
                "The payment provider refused the refund; no money moved".to_string()
            }
            WebhookOutEventTypeEnum::PaymentReversed => {
                "A settled payment was clawed back: lost to a dispute or chargeback (the invoice stays paid) or a failed collection (the invoice reopens)"
                    .to_string()
            }
            WebhookOutEventTypeEnum::PaymentReinstated => {
                "Money clawed back from a payment came back (dispute won, chargeback cancelled)"
                    .to_string()
            }
            WebhookOutEventTypeEnum::PaymentFailed => {
                "A payment attempt was declined or failed; no money moved".to_string()
            }
            WebhookOutEventTypeEnum::PaymentSucceeded => {
                "A payment of an invoice or a top-up settled: the money was received, by the provider or recorded by hand"
                    .to_string()
            }
            WebhookOutEventTypeEnum::WalletFunded => {
                "Credit was added to a wallet (purchase, top-up, plan credit, coupon, credit note, manual grant, or credit a voided invoice gave back)"
                    .to_string()
            }
            WebhookOutEventTypeEnum::WalletDebited => {
                "Credit left a wallet: applied to an invoice, taken back by a credit note, or removed by hand"
                    .to_string()
            }
            WebhookOutEventTypeEnum::WalletBalanceLow => {
                "A wallet's balance (credit on account net of unbilled usage) fell below one of its low-balance thresholds"
                    .to_string()
            }
            WebhookOutEventTypeEnum::WalletDepleted => {
                "A wallet's balance reached zero: its credit is used up".to_string()
            }
            WebhookOutEventTypeEnum::WalletRecovered => {
                "A wallet's balance came back above zero".to_string()
            }
            WebhookOutEventTypeEnum::AutoTopUpCapReached => {
                "A spending cap suppressed an automatic top-up".to_string()
            }
            WebhookOutEventTypeEnum::WalletCreditUnrecovered => {
                "Purchased credit was already spent when its money came back (reversed payment or refund), so part of it could not be taken back from the wallet"
                    .to_string()
            }
            WebhookOutEventTypeEnum::WalletCreditRecovered => {
                "Spent purchased credit reported as unrecovered is backed again: its money came back, or the credit was returned and taken back"
                    .to_string()
            }
            WebhookOutEventTypeEnum::AutoTopUpFailed => {
                "An automatic top-up charge failed".to_string()
            }
            WebhookOutEventTypeEnum::AutoTopUpSuspended => {
                "Automatic top-up was suspended after repeated failures".to_string()
            }
            WebhookOutEventTypeEnum::AutoTopUpConsentChanged => {
                "Automatic top-up was authorized, changed or turned off".to_string()
            }
            WebhookOutEventTypeEnum::CreditGrantExpired => {
                "A credit grant expired with value left; that value left the wallet".to_string()
            }
            WebhookOutEventTypeEnum::CreditGrantUpdated => {
                "A credit grant not in effect yet was dated again, as the trial its offer counts from moved; no credit moved"
                    .to_string()
            }
            WebhookOutEventTypeEnum::EntitlementUsageThresholdReached => {
                "Usage of a feature entitlement reached one of its notification thresholds"
                    .to_string()
            }
            WebhookOutEventTypeEnum::EntitlementLimitReached => {
                "Usage of a feature entitlement reached its limit".to_string()
            }
            WebhookOutEventTypeEnum::SpendLimitThresholdReached => {
                "A customer's usage charges reached one of the notification thresholds of a spend limit"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SpendLimitReached => {
                "A customer's usage charges reached a spend limit".to_string()
            }
            WebhookOutEventTypeEnum::SpendLimitCleared => {
                "A customer's usage charges fell back under a spend limit they had reached: the period reset, the limit was raised or archived"
                    .to_string()
            }
            WebhookOutEventTypeEnum::EntitlementTooManyGroups => {
                "Deprecated, no longer sent: entitlements v2 limits do not refuse the groups they stop tracking. Still accepted in an endpoint's event types"
                    .to_string()
            }
            WebhookOutEventTypeEnum::CheckoutPaymentKeptAsCredit => {
                "A checkout was paid but its subscription or plan change did not go through; the payment was kept as the customer's credit"
                    .to_string()
            }
            WebhookOutEventTypeEnum::WorkflowRunStarted => "A workflow run started".to_string(),
            WebhookOutEventTypeEnum::WorkflowRunSucceeded => {
                "A workflow run finished every step it took".to_string()
            }
            WebhookOutEventTypeEnum::WorkflowRunFailed => {
                "A workflow run stopped at a step that failed".to_string()
            }
            WebhookOutEventTypeEnum::CustomerSignalRaised => {
                "A built-in signal was raised for a customer".to_string()
            }
            WebhookOutEventTypeEnum::CustomerSignalEscalated => {
                "A customer's signal grew more severe".to_string()
            }
            WebhookOutEventTypeEnum::CustomerSignalResolved => {
                "A customer's signal no longer holds".to_string()
            }
            WebhookOutEventTypeEnum::RetentionSessionCompleted => {
                "A customer finished the portal cancel flow: kept by an offer, asking to be contacted, or cancelled"
                    .to_string()
            }
            WebhookOutEventTypeEnum::RetentionContactRequested => {
                "A customer in the portal cancel flow asked to be contacted instead of cancelling: the subscription is kept"
                    .to_string()
            }
            WebhookOutEventTypeEnum::FeatureRequestCreated => {
                "A customer asked for features, a trial or more of a limit: from the dashboard, the API, your app, the portal or a self-hosted installation"
                    .to_string()
            }
            WebhookOutEventTypeEnum::FeatureRequestResolved => {
                "A feature request was accepted, with the customer overrides it granted, or declined"
                    .to_string()
            }
            WebhookOutEventTypeEnum::CustomerMilestoneReached => {
                "A customer reached an activation milestone for the first time".to_string()
            }
            WebhookOutEventTypeEnum::CustomerActivated => {
                "A customer reached the step your activation definition calls Activated".to_string()
            }
            WebhookOutEventTypeEnum::CustomerActivationStalled => {
                "A customer on its way to its first payment stalled, and why".to_string()
            }
            WebhookOutEventTypeEnum::SqlScheduledRunCompleted => {
                "A scheduled SQL query ran: a signed link to its CSV, or why it did not run"
                    .to_string()
            }
            WebhookOutEventTypeEnum::AlertTriggered => {
                "A monitor crossed its condition, or customers entered a signal's segment"
                    .to_string()
            }
            WebhookOutEventTypeEnum::InvoiceFinalizeFailed => {
                "A draft could not be issued automatically, e.g. usage no rate prices: sent once as it starts failing; it is retried, and issued once fixed"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionRenewalUpcoming => {
                "A subscription reached a notice checkpoint before it renews, its term ends or it cancels: counted to the opt-out deadline of a term with notice, else to the date"
                    .to_string()
            }
            WebhookOutEventTypeEnum::EntitlementOverrideEndingSoon => {
                "A customer or resource override with an end ends within a week: sent once per end"
                    .to_string()
            }
            WebhookOutEventTypeEnum::EntitlementOverrideEnded => {
                "A customer or resource override reached its end: the feature resolves as the plans and add-ons give it"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionTrialEndingSoon => {
                "A subscription's trial ends within 7 days: sent once per trial end, at its start when it is shorter"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionTrialEnded => {
                "A subscription's trial ended: converted, cancelled, switched plan, awaiting a payment or awaiting a decision; sent again when an awaiting outcome resolves"
                    .to_string()
            }
            WebhookOutEventTypeEnum::OfferApplied => {
                "An offer was applied to a subscription, with the grants it gives: its plan's start offer or a catalog offer at its creation, one a coupon's code, the cancel flow or a signed quote gives, or one applied to the running subscription"
                    .to_string()
            }
            WebhookOutEventTypeEnum::OfferGrantEnded => {
                "A grant of an offer ended: its window is over, its subscription never started or ended, or it was ended early on request"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionPriceChangeScheduled => {
                "A rollout wrote a price change on a subscription, from its renewal or its term's end: the prices before and after, and the period's amounts"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionPriceChangeApplied => {
                "A rollout's price change on a subscription reached its date and is in force"
                    .to_string()
            }
            WebhookOutEventTypeEnum::SubscriptionPriceChangeWithdrawn => {
                "A rollout's price change on a subscription was withdrawn before its date; a ramp withdrawn after its first step stays at that step's prices"
                    .to_string()
            }
        }
    }
}

#[cfg(test)]
mod wallet_payload_tests {
    use super::*;

    use common_domain::ids::{TenantId, WalletId};
    use meteroid_domain::credit::GrantScope;
    use meteroid_domain::wallet_events::{
        WalletAutoTopUpConsentChangedEvent, WalletBalanceLowEvent, WalletDebitedEvent,
        WalletRecoveredEvent,
    };

    fn consent_actor(actor: String) -> serde_json::Value {
        let event = WalletAutoTopUpConsentChangedEvent::new(
            TenantId::new(),
            CustomerId::new(),
            WalletId::new(),
            "EUR".to_owned(),
            None,
            Some("rev".to_owned()),
            actor,
            common_clock::now(),
        );
        serde_json::to_value(WebhookOutAutoTopUpConsentChangedEventData::from(event)).unwrap()
            ["actor"]
            .clone()
    }

    #[test]
    fn a_consent_change_names_the_api_key_that_attested_it() {
        let key = uuid::Uuid::now_v7();
        let at = common_clock::now();
        let event = WalletAutoTopUpConsentChangedEvent::new(
            TenantId::new(),
            CustomerId::new(),
            WalletId::new(),
            "EUR".to_owned(),
            None,
            Some("rev".to_owned()),
            format!("api_token:{key}"),
            at,
        )
        .attested(Some(format!("api_token:{key}")), Some(at));
        let payload =
            serde_json::to_value(WebhookOutAutoTopUpConsentChangedEventData::from(event)).unwrap();
        let api_key = serde_json::json!({
            "type": "API_KEY",
            "id": common_domain::ids::ApiTokenId::from(key).as_base62(),
        });
        assert_eq!(payload["actor"], api_key);
        assert_eq!(payload["consent_attested_by"], api_key);
        assert!(payload["consent_attested_at"].is_string(), "{payload}");
        assert!(consent_actor("system".to_owned()).get("id").is_none());
    }

    #[test]
    fn balance_events_report_the_balance_under_the_rest_name() {
        let low = serde_json::to_value(WebhookOutWalletBalanceLowEventData::from(
            WalletBalanceLowEvent::new(
                TenantId::new(),
                CustomerId::new(),
                WalletId::new(),
                "EUR".to_owned(),
                800,
                1_000,
            )
            .with_shared(300),
        ))
        .unwrap();
        assert_eq!(low["balance"], 800);
        assert_eq!(low["threshold"], 1_000);
        assert_eq!(low["shared_balance"], 300);
        assert!(low.get("available_balance").is_none());

        let recovered = serde_json::to_value(WebhookOutWalletRecoveredEventData::from(
            WalletRecoveredEvent::new(
                TenantId::new(),
                CustomerId::new(),
                WalletId::new(),
                "EUR".to_owned(),
                500,
            ),
        ))
        .unwrap();
        assert_eq!(recovered["balance"], 500);
        assert!(recovered.get("available_balance").is_none());
    }

    #[test]
    fn a_debit_by_hand_names_its_user_as_a_typed_actor() {
        let user = UserId::new();
        let debited = |actor_id: Option<uuid::Uuid>| {
            serde_json::to_value(WebhookOutWalletDebitedEventData::from(
                WalletDebitedEvent::new(
                    TenantId::new(),
                    CustomerId::new(),
                    WalletId::new(),
                    &GrantScope::customer_wide(),
                    LedgerEntryId::new(),
                    CreditGrantId::new(),
                    None,
                    None,
                    100,
                    "EUR".to_owned(),
                    "Removed".to_owned(),
                    actor_id,
                ),
            ))
            .unwrap()
        };
        let by_hand = debited(Some(user.as_uuid()));
        assert_eq!(
            by_hand["actor"],
            serde_json::json!({ "type": "USER", "id": user.as_base62() })
        );
        assert!(by_hand.get("actor_id").is_none());
        assert!(debited(None).get("actor").is_none());
    }

    #[test]
    fn consent_changes_name_who_made_them() {
        let customer = CustomerId::new();
        assert_eq!(
            consent_actor(format!("customer:{}", customer.as_base62())),
            serde_json::json!({ "type": "CUSTOMER", "id": customer.as_base62() })
        );
        let user = UserId::new();
        assert_eq!(
            consent_actor(format!("user:{}", user.as_uuid())),
            serde_json::json!({ "type": "USER", "id": user.as_base62() })
        );
        assert_eq!(
            consent_actor("system".to_owned()),
            serde_json::json!({ "type": "SYSTEM" })
        );
    }
}

/// Whether a saved payment is a collection that failed: what `payment.failed` announces.
pub fn is_failed_collection(
    event: &meteroid_domain::outbox_event::PaymentTransactionEvent,
) -> bool {
    event.payment_type.is_collection()
        && event.status == meteroid_domain::PaymentStatusEnum::Failed
        && event.refunded_at.is_none()
}

/// The save that settled a collection: `payment.succeeded`. A partial refund or reversal saves
/// the payment again, still `Settled`; that save is not a second success.
pub fn is_settled_collection(
    event: &meteroid_domain::outbox_event::PaymentTransactionEvent,
) -> bool {
    event.payment_type.is_collection()
        && event.status == meteroid_domain::PaymentStatusEnum::Settled
        && event.settled_now
}

/// The webhook an outbox event is announced as, `None` when it is announced as none. Its name
/// can differ from the outbox routing key (`add_on.*` is `addon.*`, `checkout.*` is
/// `checkout_session.*`, as the resource it is about).
pub fn webhook_event_type(
    event: &meteroid_domain::outbox_event::OutboxEvent,
) -> Option<WebhookOutEventTypeEnum> {
    use meteroid_domain::outbox_event::OutboxEvent;
    use std::str::FromStr;
    match event {
        OutboxEvent::PaymentTransactionSaved(e) if is_failed_collection(e) => {
            Some(WebhookOutEventTypeEnum::PaymentFailed)
        }
        OutboxEvent::PaymentTransactionSaved(e) => {
            is_settled_collection(e).then_some(WebhookOutEventTypeEnum::PaymentSucceeded)
        }
        _ => WebhookOutEventTypeEnum::from_str(&webhook_name(event.routing_key())).ok(),
    }
}

fn webhook_name(routing_key: &str) -> String {
    for (outbox, webhook) in [
        ("add_on.", "addon."),
        ("billable_metric.", "metric."),
        ("checkout.", "checkout_session."),
    ] {
        if let Some(rest) = routing_key.strip_prefix(outbox) {
            return format!("{webhook}{rest}");
        }
    }
    routing_key.to_owned()
}

#[cfg(test)]
mod webhook_event_type_tests {
    use super::*;
    use meteroid_domain::outbox_event::EventType;
    use std::str::FromStr;
    use strum::IntoEnumIterator;

    #[test]
    fn every_outbox_event_type_is_named_as_a_webhook() {
        let unannounced = ["payment.transaction_received"];
        for event_type in EventType::iter() {
            let key = event_type.routing_key();
            if unannounced.contains(&key) {
                continue;
            }
            assert!(
                WebhookOutEventTypeEnum::from_str(&webhook_name(key)).is_ok(),
                "{event_type:?} ({key}) has no webhook of its name"
            );
        }
    }
}
