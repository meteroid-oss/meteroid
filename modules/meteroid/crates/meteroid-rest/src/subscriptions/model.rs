use crate::currencies::model::Currency;
use crate::entitlements::model::Entitlement;
use chrono::NaiveDate;
use common_domain::ids::{
    AddOnId, AliasOr, AppliedCouponId, BankAccountId, BillableMetricId, CouponId, CreditUnitId,
    CustomerId, PlanVersionId, PriceComponentId, PriceId, ProductId, ResourceId, ScheduledEventId,
    SubscriptionAddOnId,
};
use common_domain::ids::{PlanId, PlanOptionId, string_serde_opt, string_serde_vec_opt};
use common_domain::ids::{SubscriptionId, string_serde};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_rest_common::model::{BillingPeriodEnum, PaginatedRequest, PaginationResponse};
use o2o::o2o;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use validator::Validate;

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct OnlinePaymentMethodConfig {
    /// If None, inherits all online providers from invoicing entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<OnlineMethodsConfig>,
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct BankTransferPaymentMethodConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<BankAccountId>,
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct ExternalPaymentMethodConfig {}

/// Online (card/direct debit), BankTransfer, or External.
#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PaymentMethodsConfig {
    Online(OnlinePaymentMethodConfig),
    BankTransfer(BankTransferPaymentMethodConfig),
    External(ExternalPaymentMethodConfig),
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug, Default)]
pub struct OnlineMethodsConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<OnlineMethodConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_debit: Option<OnlineMethodConfig>,
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct OnlineMethodConfig {
    pub enabled: bool,
}

impl From<PaymentMethodsConfig> for meteroid_domain::subscriptions::PaymentMethodsConfig {
    fn from(config: PaymentMethodsConfig) -> Self {
        match config {
            PaymentMethodsConfig::Online(c) => {
                meteroid_domain::subscriptions::PaymentMethodsConfig::Online {
                    config: c.config.map(|c| c.into()),
                }
            }
            PaymentMethodsConfig::BankTransfer(c) => {
                meteroid_domain::subscriptions::PaymentMethodsConfig::BankTransfer {
                    account_id: c.account_id,
                }
            }
            PaymentMethodsConfig::External(_) => {
                meteroid_domain::subscriptions::PaymentMethodsConfig::External
            }
        }
    }
}

impl From<meteroid_domain::subscriptions::PaymentMethodsConfig> for PaymentMethodsConfig {
    fn from(config: meteroid_domain::subscriptions::PaymentMethodsConfig) -> Self {
        match config {
            meteroid_domain::subscriptions::PaymentMethodsConfig::Online { config } => {
                PaymentMethodsConfig::Online(OnlinePaymentMethodConfig {
                    config: config.map(|c| c.into()),
                })
            }
            meteroid_domain::subscriptions::PaymentMethodsConfig::BankTransfer { account_id } => {
                PaymentMethodsConfig::BankTransfer(BankTransferPaymentMethodConfig { account_id })
            }
            meteroid_domain::subscriptions::PaymentMethodsConfig::External => {
                PaymentMethodsConfig::External(ExternalPaymentMethodConfig {})
            }
        }
    }
}

impl From<OnlineMethodsConfig> for meteroid_domain::subscriptions::OnlineMethodsConfig {
    fn from(config: OnlineMethodsConfig) -> Self {
        meteroid_domain::subscriptions::OnlineMethodsConfig {
            card: config.card.map(|c| c.into()),
            direct_debit: config.direct_debit.map(|c| c.into()),
        }
    }
}

impl From<meteroid_domain::subscriptions::OnlineMethodsConfig> for OnlineMethodsConfig {
    fn from(config: meteroid_domain::subscriptions::OnlineMethodsConfig) -> Self {
        OnlineMethodsConfig {
            card: config.card.map(|c| c.into()),
            direct_debit: config.direct_debit.map(|c| c.into()),
        }
    }
}

impl From<OnlineMethodConfig> for meteroid_domain::subscriptions::OnlineMethodConfig {
    fn from(config: OnlineMethodConfig) -> Self {
        meteroid_domain::subscriptions::OnlineMethodConfig {
            enabled: config.enabled,
        }
    }
}

impl From<meteroid_domain::subscriptions::OnlineMethodConfig> for OnlineMethodConfig {
    fn from(config: meteroid_domain::subscriptions::OnlineMethodConfig) -> Self {
        OnlineMethodConfig {
            enabled: config.enabled,
        }
    }
}

#[derive(ToSchema, IntoParams, Serialize, Deserialize, Validate)]
#[into_params(parameter_in = Query)]
pub struct SubscriptionRequest {
    #[serde(flatten)]
    #[validate(nested)]
    pub pagination: PaginatedRequest,
    /// Filter by customer ID or alias
    #[param(value_type = String, required = false)]
    pub customer_id: Option<AliasOr<CustomerId>>,
    #[serde(default, with = "string_serde_opt")]
    pub plan_id: Option<PlanId>,
    #[param(inline)]
    pub statuses: Option<Vec<SubscriptionStatusEnum>>,
    /// Sort order. Format: `column.direction`. Allowed columns: `customer_name`, `plan_name`, `mrr_cents`, `billing_start_date`, `end_date`, `status`, `created_at`. Direction: `asc` or `desc`. Default: `created_at.desc`.
    pub order_by: Option<String>,
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct Subscription {
    #[serde(with = "string_serde")]
    pub id: SubscriptionId,
    #[serde(with = "string_serde")]
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub customer_alias: Option<String>,
    pub billing_day_anchor: i16,
    /// A subscription billing nothing follows its customer's currency until it bills
    /// (`currency_provisional`).
    pub currency: Currency,
    /// Its currency follows its customer's: it bills nothing yet, and the first money it bills
    /// fixes it (ADR-0028).
    pub currency_provisional: bool,
    #[serde(with = "string_serde")]
    pub plan_id: PlanId,
    pub plan_name: String,
    pub plan_description: Option<String>,
    #[serde(with = "string_serde")]
    pub plan_version_id: PlanVersionId,
    pub plan_version: u32,
    /// The plan option it bought; absent for a subscription made before plan options.
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        with = "string_serde_opt"
    )]
    pub plan_option_id: Option<PlanOptionId>,
    pub status: SubscriptionStatusEnum,
    /// When the subscription contract starts (benefits apply from this date)
    pub start_date: NaiveDate,
    /// When the subscription ends (if set)
    pub end_date: Option<NaiveDate>,
    /// When billing started (after any trial period)
    pub billing_start_date: Option<NaiveDate>,
    /// Current billing period start date
    pub current_period_start: NaiveDate,
    /// Current billing period end date
    pub current_period_end: Option<NaiveDate>,
    /// Trial duration in days
    pub trial_duration: Option<u32>,
    /// Payment terms in days (0 = due on issue)
    pub net_terms: u32,
    /// Default memo for invoices
    pub invoice_memo: Option<String>,
    /// Monthly recurring revenue in cents
    pub mrr_cents: u64,
    /// Billing period (monthly, annual, etc.)
    pub period: BillingPeriodEnum,
    /// When the subscription was created
    pub created_at: ApiDateTime,
    /// When the subscription was activated (first payment or activation condition met)
    pub activated_at: Option<ApiDateTime>,
    pub purchase_order: Option<String>,
    /// The subscription's prices are quoted tax-included (snapshotted from its plan version).
    pub tax_inclusive: bool,
    /// If false, invoices will stay in Draft until manually reviewed and finalized. Default to true.
    pub auto_advance_invoices: bool,
    /// Automatically try to charge the customer's configured payment method on finalize.
    pub charge_automatically: bool,
    /// Payment methods configuration (Online, BankTransfer, or External)
    pub payment_methods_config: Option<PaymentMethodsConfig>,
    /// User-defined custom property values, keyed by definition `key`.
    #[schema(value_type = serde_json::Value)]
    pub custom_properties: serde_json::Value,
    /// The stored resource it is for, fixed once active; absent for the whole customer.
    #[serde(
        with = "string_serde_opt",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub resource_id: Option<ResourceId>,
    /// Deprecated, use `resource_id`: the resource as a filter, when its type has a single key
    /// (the key as `property`, its key value as `value`).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[schema(deprecated)]
    pub usage_filter: Option<UsageFilter>,
    /// Deprecated: with `usage_filter`, the start date.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[schema(deprecated)]
    pub usage_filter_effective_from: Option<ApiDateTime>,
}

/// Deprecated: usage filters are replaced by resources. A subscription for a resource
/// (`resource_id`) bills the events of the metrics attributed to its type that carry its key.
#[derive(Clone, ToSchema, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct UsageFilter {
    /// Event property name, e.g. `api_key`.
    #[schema(examples("api_key"))]
    pub property: String,
    /// Value the property must have.
    #[schema(examples("key-A"))]
    pub value: String,
}

/// Coupon as embedded in subscription details — a subset of the `Coupon` resource
/// returned by the coupons API.
#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
#[schema(as = SubscriptionCoupon)]
pub struct Coupon {
    #[serde(with = "string_serde")]
    pub id: CouponId,
    pub code: String,
    pub description: String,
    pub discount: crate::coupons::model::CouponDiscount,
    pub expires_at: Option<ApiDateTime>,
    pub redemption_limit: Option<i32>,
    pub recurring_value: Option<i32>,
    /// Applies to billing periods starting within this many months of the first paid period, as
    /// redeemed; neither this nor `recurring_value`: forever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_months: Option<i32>,
    pub reusable: bool,
    pub disabled: bool,
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct AppliedCoupon {
    #[serde(with = "string_serde")]
    pub id: AppliedCouponId,
    #[serde(with = "string_serde")]
    pub coupon_id: CouponId,
    pub is_active: bool,
    #[schema(value_type = Option<String>, format = "decimal")]
    pub applied_amount: Option<rust_decimal::Decimal>,
    pub applied_count: Option<i32>,
    pub last_applied_at: Option<ApiDateTime>,
    pub created_at: ApiDateTime,
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct AppliedCouponDetailed {
    pub coupon: Coupon,
    pub applied_coupon: AppliedCoupon,
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct SubscriptionDetails {
    #[serde(with = "string_serde")]
    pub id: SubscriptionId,
    #[serde(with = "string_serde")]
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub customer_alias: Option<String>,
    pub billing_day_anchor: i16,
    /// A subscription billing nothing follows its customer's currency until it bills
    /// (`currency_provisional`).
    pub currency: Currency,
    /// Its currency follows its customer's: it bills nothing yet, and the first money it bills
    /// fixes it (ADR-0028).
    pub currency_provisional: bool,
    #[serde(with = "string_serde")]
    pub plan_id: PlanId,
    pub plan_name: String,
    #[serde(with = "string_serde")]
    pub plan_version_id: PlanVersionId,
    pub plan_version: u32,
    pub status: SubscriptionStatusEnum,
    /// When the subscription contract starts (benefits apply from this date)
    pub start_date: NaiveDate,
    /// When the subscription ends (if set)
    pub end_date: Option<NaiveDate>,
    /// When billing started (after any trial period)
    pub billing_start_date: Option<NaiveDate>,
    /// Current billing period start date
    pub current_period_start: NaiveDate,
    /// Current billing period end date
    pub current_period_end: Option<NaiveDate>,
    /// Trial duration in days
    pub trial_duration: Option<u32>,
    /// Payment terms in days (0 = due on issue)
    pub net_terms: u32,
    /// Default memo for invoices
    pub invoice_memo: Option<String>,
    /// Monthly recurring revenue in cents
    pub mrr_cents: u64,
    /// Billing period (monthly, annual, etc.)
    pub period: BillingPeriodEnum,
    /// When the subscription was created
    pub created_at: ApiDateTime,
    /// When the subscription was activated (first payment or activation condition met)
    pub activated_at: Option<ApiDateTime>,
    pub purchase_order: Option<String>,
    /// The subscription's prices are quoted tax-included (snapshotted from its plan version).
    pub tax_inclusive: bool,
    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub payment_methods_config: Option<PaymentMethodsConfig>,
    pub components: Vec<SubscriptionComponent>,
    pub add_ons: Vec<SubscriptionAddOn>,
    pub applied_coupons: Vec<AppliedCouponDetailed>,
    pub checkout_url: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub entitlements: Vec<Entitlement>,
    /// Materialized minimum-commitment floor on this subscription (plan snapshot or operator
    /// override). Read-only here — set it at creation, or change it via a subscription amendment.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub minimum_commitment: Option<crate::plans::model::MinimumCommitment>,
    /// User-defined custom property values, keyed by definition `key`.
    #[schema(value_type = serde_json::Value)]
    pub custom_properties: serde_json::Value,
    /// The stored resource it is for: it bills the metrics attributed to that resource's type,
    /// for the events carrying its key value. Absent for the whole customer.
    #[serde(
        with = "string_serde_opt",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub resource_id: Option<ResourceId>,
    /// Deprecated, use `resource_id`: the resource as a filter, when its type has a single key
    /// (the key as `property`, its key value as `value`).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[schema(deprecated)]
    pub usage_filter: Option<UsageFilter>,
    /// Deprecated: with `usage_filter`, the start date.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    #[schema(deprecated)]
    pub usage_filter_effective_from: Option<ApiDateTime>,
    /// What it is sold with as it stands, worth showing: `plan_sold_for_mismatch` (the plan is
    /// sold for another target), `metric_not_attributed` (its resource never bills some metrics
    /// it prices, listed in `metrics_not_attributed`).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub warnings: Vec<String>,
    /// With `metric_not_attributed`: the codes of the metrics it prices that are not attributed
    /// to its resource's type, so it bills none of their usage.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub metrics_not_attributed: Vec<String>,
    /// Changes scheduled to apply later: cancellation, plan change or amendment.
    #[serde(default)]
    pub pending_events: Vec<PendingScheduledEvent>,
    /// Date the subscription ends at the start of, when a cancellation is scheduled: its first
    /// day without service. `end_date` is not affected by a scheduled cancellation.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub scheduled_cancellation_date: Option<NaiveDate>,
    /// The plan option it bought; absent for a subscription made before plan options.
    #[serde(
        skip_serializing_if = "Option::is_none",
        default,
        with = "string_serde_opt"
    )]
    pub plan_option_id: Option<PlanOptionId>,
}

#[derive(Clone, Copy, ToSchema, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScheduledEventType {
    PlanChange,
    Cancel,
    Amendment,
}

#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
pub struct PendingScheduledEvent {
    #[serde(with = "string_serde")]
    pub id: ScheduledEventId,
    pub event_type: ScheduledEventType,
    /// Date the event takes effect at the start of
    pub scheduled_date: NaiveDate,
    pub cancel_reason: Option<String>,
    pub customer_initiated: bool,
    pub new_plan_name: Option<String>,
    #[serde(default, with = "string_serde_opt")]
    pub new_plan_version_id: Option<PlanVersionId>,
}

#[derive(ToSchema, Serialize, Deserialize, Validate, Debug)]
pub struct SubscriptionCreateRequest {
    #[serde(with = "string_serde")]
    pub plan_id: PlanId,
    #[schema(nullable = false)]
    pub version: Option<i32>,
    #[schema(format = "CustomerId or customer alias")]
    pub customer_id_or_alias: String,
    #[schema(nullable = false)]
    pub trial_days: Option<u32>,
    #[schema(examples("2024-11-01"))]
    pub start_date: NaiveDate,
    #[schema(examples("2025-11-01"))]
    #[schema(nullable = false)]
    pub end_date: Option<NaiveDate>,
    #[validate(range(min = 1, max = 32767))]
    #[schema(minimum = 1, maximum = 32767)]
    pub billing_day_anchor: Option<u16>,
    #[schema(nullable = false)]
    pub net_terms: Option<u32>,
    #[schema(nullable = false)]
    pub invoice_memo: Option<String>,

    /// Codes of the coupons to apply. A code matches whatever the case of its ASCII letters; when
    /// several coupons differ from it only in that case, the one with exactly that code applies. A
    /// code that names no live coupon, or several differing only in case, refuses the request with
    /// 400 listing the codes (unknown codes used to be ignored silently).
    #[schema(nullable = false)]
    #[validate(length(max = 20))]
    pub coupon_codes: Option<Vec<String>>,
    #[schema(nullable = false)]
    pub activation_condition: SubscriptionActivationConditionEnum,
    #[schema(nullable = false)]
    #[validate(nested)]
    pub price_components: Option<CreateSubscriptionComponents>,
    #[schema(nullable = false)]
    #[validate(length(max = 100))]
    pub add_ons: Option<Vec<CreateSubscriptionAddOn>>,
    pub purchase_order: Option<String>,
    #[schema(nullable = false)]
    pub auto_advance_invoices: Option<bool>,
    #[schema(nullable = false)]
    pub charge_automatically: Option<bool>,
    /// Payment methods configuration. If not specified, inherits from the invoicing entity.
    #[schema(nullable = false)]
    pub payment_methods_config: Option<PaymentMethodsConfig>,
    /// Migration mode: when true with a past start_date, skip creating invoices for past cycles.
    /// The subscription will be set to the current billing period with correct cycle_index.
    #[schema(nullable = false)]
    pub skip_past_invoices: Option<bool>,
    /// Historical import mode: when true, invoices finalized for this subscription keep their
    /// billing-period date as the invoice date instead of being stamped with the emission date.
    #[schema(nullable = false)]
    pub backdate_invoices: Option<bool>,
    /// User-defined custom property values, keyed by definition `key`. Validated against the
    /// tenant's subscription definitions.
    #[schema(nullable = false, value_type = Option<serde_json::Value>)]
    pub custom_properties: Option<serde_json::Value>,
    /// A stored resource of the customer to subscribe for. Omit for the whole customer.
    #[schema(nullable = false)]
    #[serde(default, with = "string_serde_opt")]
    pub resource_id: Option<ResourceId>,
    /// Deprecated, use `resource_id`: the customer's resource of the type keyed by `property`
    /// alone, with `value` as its key value, created when missing. Refused (400) when a usage
    /// metric the plan prices is not attributed to that type.
    #[schema(nullable = false, deprecated)]
    pub usage_filter: Option<UsageFilter>,
    /// The plan option bought, by its alias (e.g. `annual`, as the plan names it) or id; one sold
    /// in the customer's currency. Omitted: the plan's default option sold in that currency, or
    /// the option whose prices bill on the `billing_period`s given in `price_components`.
    #[schema(nullable = false)]
    pub option: Option<String>,
}

#[derive(o2o, Clone, ToSchema, Serialize, Deserialize, Debug)]
#[map_owned(meteroid_domain::enums::SubscriptionActivationCondition)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubscriptionActivationConditionEnum {
    OnStart,
    OnCheckout,
    Manual,
}

#[derive(o2o, Clone, ToSchema, Serialize, Deserialize, Debug)]
#[map_owned(meteroid_domain::enums::SubscriptionFeeBillingPeriod)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubscriptionFeeBillingPeriodEnum {
    OneTime,
    Monthly,
    Quarterly,
    Semiannual,
    Annual,
}

/// `PendingCharge`, `Paused`, `Suspended`, `Superseded` and `Errored` stay in the published
/// schema; no subscription holds them any more, and a filter on them lists none.
#[derive(Clone, ToSchema, Serialize, Deserialize, Debug)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schema(title = "SubscriptionStatus")]
pub enum SubscriptionStatusEnum {
    PendingActivation,
    PendingCharge,
    TrialActive,
    Active,
    TrialExpired,
    Paused,
    Suspended,
    Cancelled,
    Aborted,
    Completed,
    Superseded,
    Errored,
}

impl From<meteroid_domain::enums::SubscriptionStatusEnum> for SubscriptionStatusEnum {
    fn from(status: meteroid_domain::enums::SubscriptionStatusEnum) -> Self {
        use meteroid_domain::enums::SubscriptionStatusEnum as Domain;
        match status {
            Domain::PendingActivation => Self::PendingActivation,
            Domain::TrialActive => Self::TrialActive,
            Domain::Active => Self::Active,
            Domain::TrialExpired => Self::TrialExpired,
            Domain::Cancelled => Self::Cancelled,
            Domain::Aborted => Self::Aborted,
            Domain::Completed => Self::Completed,
        }
    }
}

impl SubscriptionStatusEnum {
    /// The stored status it names, none for those no subscription holds.
    pub fn held(self) -> Option<meteroid_domain::enums::SubscriptionStatusEnum> {
        use meteroid_domain::enums::SubscriptionStatusEnum as Domain;
        match self {
            Self::PendingActivation => Some(Domain::PendingActivation),
            Self::TrialActive => Some(Domain::TrialActive),
            Self::Active => Some(Domain::Active),
            Self::TrialExpired => Some(Domain::TrialExpired),
            Self::Cancelled => Some(Domain::Cancelled),
            Self::Aborted => Some(Domain::Aborted),
            Self::Completed => Some(Domain::Completed),
            Self::PendingCharge
            | Self::Paused
            | Self::Suspended
            | Self::Superseded
            | Self::Errored => None,
        }
    }
}

#[derive(ToSchema, Serialize, Deserialize, Validate, Clone, Debug)]
pub struct CreateSubscriptionComponents {
    #[validate(length(max = 100))]
    pub parameterized_components: Option<Vec<ComponentParameterization>>,
    #[validate(length(max = 100))]
    pub overridden_components: Option<Vec<ComponentOverride>>,
    #[validate(length(max = 100))]
    pub extra_components: Option<Vec<ExtraComponent>>,
    #[serde(default, with = "string_serde_vec_opt")]
    #[validate(length(max = 100))]
    pub remove_components: Option<Vec<PriceComponentId>>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct RateFee {
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct OneTimeFee {
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
    pub quantity: u32,
    /// Tiered, volume or package pricing of the quantity; `rate` per unit when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<UsagePricingModel>,
}

/// A credit pack: charged like a fixed fee, it grants `credit_amount` × `quantity` of credit once
/// paid, in the subscription currency or in `credit_unit`. A zero `unit_price` makes it credit
/// included with the plan (promotional). A currency pack priced below its credit grants the price
/// paid as paid credit and the difference as promotional bonus credit, which applies before tax.
#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct CreditFee {
    /// Price of one pack, in major units of the subscription currency.
    #[schema(value_type = String, format = "decimal")]
    pub unit_price: rust_decimal::Decimal,
    /// Packs billed and granted each time.
    pub quantity: u32,
    /// Credit granted per pack, in major units of the subscription currency, or a number of
    /// credits of `credit_unit` when set.
    #[schema(value_type = String, format = "decimal")]
    pub credit_amount: rust_decimal::Decimal,
    /// How long the granted credit stays spendable; absent never expires. DAY and MONTH run from
    /// payment; BILLING_PERIOD ends with the invoiced period.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry: Option<crate::plans::model::CreditPackExpiry>,
    /// When true, billed and granted once, on the subscription's first invoice, instead of every
    /// period.
    #[serde(default)]
    pub once: bool,
    /// The credit unit the pack grants; absent grants the subscription currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_unit: Option<CreditPackUnit>,
    /// Included packs only: unspent credit carried once into a new grant when it expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollover: Option<crate::plans::model::CreditPackRollover>,
}

/// The credit unit a credit pack grants.
#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct CreditPackUnit {
    /// The credit unit's id (`cun_…`).
    #[serde(with = "string_serde")]
    #[schema(value_type = String)]
    pub credit_unit_id: CreditUnitId,
    /// The credit unit's code, e.g. `CREDITS`.
    pub code: String,
    /// Decimal places of the unit: credit balances and ledger amounts in it are integers of
    /// 10^-precision credit.
    pub precision: u8,
}

impl From<meteroid_domain::credit_units::CreditUnitRef> for CreditPackUnit {
    fn from(unit: meteroid_domain::credit_units::CreditUnitRef) -> Self {
        Self {
            credit_unit_id: unit.unit_id,
            code: unit.code,
            precision: unit.precision,
        }
    }
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct RecurringFee {
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
    pub quantity: u32,
    pub billing_type: BillingTypeEnum,
    /// Tiered, volume or package pricing of the quantity; `rate` per unit when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<UsagePricingModel>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct CapacityFee {
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
    pub included: u64,
    #[schema(value_type = String, format = "decimal")]
    pub overage_rate: rust_decimal::Decimal,
    #[serde(with = "string_serde")]
    pub metric_id: BillableMetricId,
    /// Set when the overage is priced in a credit unit: `overage_rate` is then a number of
    /// credits, drawn from the customer's balance in that unit before anything is billed in
    /// money. Taken from the plan; read-only here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(read_only)]
    pub credit_unit: Option<FeeCreditUnit>,
}

/// The credit unit a usage fee's amounts are expressed in, with its value in the subscription
/// currency.
#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct FeeCreditUnit {
    /// The credit unit's id (`cun_…`).
    #[serde(with = "string_serde")]
    #[schema(value_type = String)]
    pub credit_unit_id: CreditUnitId,
    /// The credit unit's code, e.g. `CREDITS`.
    pub code: String,
    /// Decimal places of the unit: credit balances and ledger amounts in it are integers of
    /// 10^-precision credit.
    pub precision: u8,
    /// Subscription-currency major units per credit: the money billed, before tax, for each
    /// credit the customer's balance in the unit does not cover.
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
}

impl From<meteroid_domain::credit_units::FeeCreditUnit> for FeeCreditUnit {
    fn from(unit: meteroid_domain::credit_units::FeeCreditUnit) -> Self {
        Self {
            credit_unit_id: unit.unit_id,
            code: unit.code,
            precision: unit.precision,
            rate: unit.rate,
        }
    }
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct SlotFee {
    pub unit: String,
    /// The price of each seat, or of the first tier or package when `model` prices the count.
    #[schema(value_type = String, format = "decimal")]
    pub unit_rate: rust_decimal::Decimal,
    pub min_slots: Option<u32>,
    pub max_slots: Option<u32>,
    pub initial_slots: u32,
    /// Tiered, volume or package pricing of the seat count; per seat at `unit_rate` when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<UsagePricingModel>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct UsageFee {
    #[serde(with = "string_serde")]
    pub metric_id: BillableMetricId,
    pub model: UsagePricingModel,
    /// Set when the usage is priced in a credit unit: the model's amounts are then numbers of
    /// credits, drawn from the customer's balance in that unit before anything is billed in
    /// money. Taken from the plan; read-only here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(read_only)]
    pub credit_unit: Option<FeeCreditUnit>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubscriptionFee {
    #[serde(rename = "RATE")]
    Rate(RateFee),
    #[serde(rename = "ONE_TIME")]
    OneTime(OneTimeFee),
    #[serde(rename = "RECURRING")]
    Recurring(RecurringFee),
    #[serde(rename = "CAPACITY")]
    Capacity(CapacityFee),
    #[serde(rename = "SLOT")]
    Slot(SlotFee),
    #[serde(rename = "USAGE")]
    Usage(UsageFee),
    #[serde(rename = "CREDIT")]
    Credit(CreditFee),
}

impl From<meteroid_domain::subscription_components::SubscriptionFee> for SubscriptionFee {
    fn from(fee: meteroid_domain::subscription_components::SubscriptionFee) -> Self {
        use meteroid_domain::subscription_components::SubscriptionFee as DomainFee;
        match fee {
            DomainFee::Rate { rate } => SubscriptionFee::Rate(RateFee { rate }),
            DomainFee::OneTime {
                rate,
                quantity,
                model,
            } => SubscriptionFee::OneTime(OneTimeFee {
                rate,
                quantity,
                model: model.map(|model| model.as_usage_model().into()),
            }),
            DomainFee::Recurring {
                rate,
                quantity,
                billing_type,
                model,
            } => SubscriptionFee::Recurring(RecurringFee {
                rate,
                quantity,
                billing_type: billing_type.into(),
                model: model.map(|model| model.as_usage_model().into()),
            }),
            DomainFee::Capacity {
                rate,
                included,
                overage_rate,
                metric_id,
                credit_unit,
            } => SubscriptionFee::Capacity(CapacityFee {
                rate,
                included,
                overage_rate,
                metric_id,
                credit_unit: credit_unit.map(Into::into),
            }),
            DomainFee::Slot {
                unit,
                model,
                min_slots,
                max_slots,
                initial_slots,
                ..
            } => SubscriptionFee::Slot(SlotFee {
                unit,
                unit_rate: model.headline_rate(),
                model: model
                    .per_unit_rate()
                    .is_none()
                    .then(|| model.as_usage_model().into()),
                min_slots,
                max_slots,
                initial_slots,
            }),
            DomainFee::Usage {
                metric_id,
                model,
                credit_unit,
            } => SubscriptionFee::Usage(UsageFee {
                metric_id,
                model: model.into(),
                credit_unit: credit_unit.map(Into::into),
            }),
            DomainFee::Credit {
                rate,
                quantity,
                credit_amount,
                expiry,
                once,
                credit_unit,
                rollover,
                ..
            } => SubscriptionFee::Credit(CreditFee {
                unit_price: rate,
                quantity,
                credit_amount,
                expiry: crate::plans::mapping::credit_expiry_to_rest(expiry),
                once,
                credit_unit: credit_unit.map(Into::into),
                rollover: rollover
                    .as_ref()
                    .map(crate::plans::mapping::credit_rollover_to_rest),
            }),
        }
    }
}

/// A model a count can be priced by; any other is a 400, never billed per unit instead.
fn fixed_quantity_model_from_rest(
    model: Option<UsagePricingModel>,
) -> Result<
    Option<meteroid_domain::price_components::RatingModel>,
    meteroid_app::errors::RestApiError,
> {
    model
        .map(|model| crate::plans::mapping::rating_model_from_rest(model.into()))
        .transpose()
}

impl TryFrom<SubscriptionFee> for meteroid_domain::subscription_components::SubscriptionFee {
    type Error = meteroid_app::errors::RestApiError;

    fn try_from(fee: SubscriptionFee) -> Result<Self, Self::Error> {
        use meteroid_domain::subscription_components::SubscriptionFee as DomainFee;
        Ok(match fee {
            SubscriptionFee::Rate(f) => DomainFee::Rate { rate: f.rate },
            SubscriptionFee::OneTime(f) => DomainFee::OneTime {
                rate: f.rate,
                quantity: f.quantity,
                model: fixed_quantity_model_from_rest(f.model)?,
            },
            SubscriptionFee::Recurring(f) => DomainFee::Recurring {
                rate: f.rate,
                quantity: f.quantity,
                billing_type: f.billing_type.into(),
                model: fixed_quantity_model_from_rest(f.model)?,
            },
            SubscriptionFee::Capacity(f) => DomainFee::Capacity {
                rate: f.rate,
                included: f.included,
                overage_rate: f.overage_rate,
                metric_id: f.metric_id,
                credit_unit: None,
            },
            // Counts the quantity coded as its unit (REST v1 names no quantity).
            SubscriptionFee::Slot(f) => DomainFee::Slot {
                unit: f.unit,
                quantity_id: None,
                model: fixed_quantity_model_from_rest(f.model)?.unwrap_or(
                    meteroid_domain::price_components::RatingModel::PerUnit { rate: f.unit_rate },
                ),
                min_slots: f.min_slots,
                max_slots: f.max_slots,
                initial_slots: f.initial_slots,
            },
            SubscriptionFee::Usage(f) => DomainFee::Usage {
                metric_id: f.metric_id,
                model: f.model.into(),
                credit_unit: None,
            },
            // The store refuses an unusable pack (zero expiry, fractional credit) on creation.
            SubscriptionFee::Credit(f) => DomainFee::Credit {
                rate: f.unit_price,
                quantity: f.quantity,
                credit_amount: f.credit_amount,
                expiry: f.expiry.map(|expiry| {
                    use crate::plans::model::CreditExpiryUnit;
                    use meteroid_domain::price_components::CreditExpiry;
                    match expiry.unit {
                        CreditExpiryUnit::Day => CreditExpiry::Day(expiry.value),
                        CreditExpiryUnit::Month => CreditExpiry::Month(expiry.value),
                        CreditExpiryUnit::BillingPeriod => CreditExpiry::BillingPeriod,
                    }
                }),
                credit_unit: None,
                rollover: None,
                once: f.once,
                pays_for: Vec::new(),
            },
        })
    }
}

// Pricing row types are shared with the plans API — re-exported so both surfaces emit a single
// `TierRow` / `MatrixRow` / `MatrixDimension` / `DimensionRatesPlanPricing` OpenAPI schema
// instead of colliding definitions.
pub use crate::plans::model::{DimensionRatesPlanPricing, MatrixRow, TierRow};

#[derive(o2o, Clone, ToSchema, Serialize, Deserialize, Debug)]
#[map_owned(meteroid_domain::enums::BillingType)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BillingTypeEnum {
    Advance,
    Arrears,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct PerUnitPricing {
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct TieredPricing {
    pub tiers: Vec<TierRow>,
    pub block_size: Option<u64>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct VolumePricing {
    pub tiers: Vec<TierRow>,
    pub block_size: Option<u64>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct PackagePricing {
    pub block_size: u64,
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
}

/// Rates by dimension a matrix can hold: per unit, one or two dimensions, each key of exact
/// values, `*` only as the second for a cell of one dimension. Returned for such rates, as before
/// DIMENSION_RATES; other rates are returned as DIMENSION_RATES. Deprecated as input: read as
/// DIMENSION_RATES of exact values.
#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct MatrixPricing {
    pub rates: Vec<MatrixRow>,
}

/// Usage rated by a rate card's entries in force each day, each rate scaled by `multiplier`.
#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct RateCardPricing {
    #[serde(with = "string_serde")]
    #[schema(value_type = String)]
    pub rate_card_id: common_domain::ids::RateCardId,
    #[schema(value_type = Option<String>, format = "decimal")]
    pub multiplier: Option<rust_decimal::Decimal>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum UsagePricingModel {
    #[serde(rename = "PER_UNIT")]
    PerUnit(PerUnitPricing),
    #[serde(rename = "TIERED")]
    Tiered(TieredPricing),
    #[serde(rename = "VOLUME")]
    Volume(VolumePricing),
    #[serde(rename = "PACKAGE")]
    Package(PackagePricing),
    #[serde(rename = "MATRIX")]
    Matrix(MatrixPricing),
    #[serde(rename = "RATE_CARD")]
    RateCard(RateCardPricing),
    #[serde(rename = "DIMENSION_RATES")]
    DimensionRates(DimensionRatesPlanPricing),
    #[serde(rename = "PERCENTAGE")]
    Percentage(crate::plans::model::PercentagePricing),
    /// The amount the metric sums, in major units of the price currency (12.34, not 1234), billed
    /// as is: each event carries its own price.
    #[serde(rename = "DYNAMIC")]
    Dynamic,
}

impl From<meteroid_domain::price_components::UsagePricingModel> for UsagePricingModel {
    fn from(model: meteroid_domain::price_components::UsagePricingModel) -> Self {
        use meteroid_domain::price_components::UsagePricingModel as DomainModel;
        match model {
            DomainModel::PerUnit { rate } => UsagePricingModel::PerUnit(PerUnitPricing { rate }),
            DomainModel::Tiered { tiers, block_size } => UsagePricingModel::Tiered(TieredPricing {
                tiers: tiers.into_iter().map(|t| t.into()).collect(),
                block_size,
            }),
            DomainModel::Volume { tiers, block_size } => UsagePricingModel::Volume(VolumePricing {
                tiers: tiers.into_iter().map(|t| t.into()).collect(),
                block_size,
            }),
            DomainModel::Package { block_size, rate } => {
                UsagePricingModel::Package(PackagePricing { block_size, rate })
            }
            // Rates a matrix can hold are returned as one, as before rates by dimension.
            DomainModel::DimensionRates(rates) => {
                match crate::plans::model::MatrixPlanPricing::from_domain(&rates) {
                    Some(matrix) => UsagePricingModel::Matrix(MatrixPricing {
                        rates: matrix.rates,
                    }),
                    None => UsagePricingModel::DimensionRates(rates.into()),
                }
            }
            DomainModel::RateCard {
                rate_card_id,
                multiplier,
                ..
            } => UsagePricingModel::RateCard(RateCardPricing {
                rate_card_id,
                multiplier,
            }),
            DomainModel::Percentage { percent } => {
                UsagePricingModel::Percentage(crate::plans::model::PercentagePricing { percent })
            }
            DomainModel::Dynamic => UsagePricingModel::Dynamic,
        }
    }
}

impl From<UsagePricingModel> for meteroid_domain::price_components::UsagePricingModel {
    fn from(model: UsagePricingModel) -> Self {
        use meteroid_domain::price_components::UsagePricingModel as DomainModel;
        match model {
            UsagePricingModel::PerUnit(p) => DomainModel::PerUnit { rate: p.rate },
            UsagePricingModel::Tiered(p) => DomainModel::Tiered {
                tiers: p.tiers.into_iter().map(|t| t.into()).collect(),
                block_size: p.block_size,
            },
            UsagePricingModel::Volume(p) => DomainModel::Volume {
                tiers: p.tiers.into_iter().map(|t| t.into()).collect(),
                block_size: p.block_size,
            },
            UsagePricingModel::Package(p) => DomainModel::Package {
                block_size: p.block_size,
                rate: p.rate,
            },
            UsagePricingModel::Matrix(p) => DomainModel::DimensionRates(
                crate::plans::model::MatrixPlanPricing { rates: p.rates }.to_domain(),
            ),
            UsagePricingModel::DimensionRates(p) => DomainModel::DimensionRates(p.into()),
            UsagePricingModel::RateCard(p) => DomainModel::RateCard {
                rate_card_id: p.rate_card_id,
                multiplier: p.multiplier,
                overrides: Vec::new(),
            },
            UsagePricingModel::Percentage(p) => DomainModel::Percentage { percent: p.percent },
            UsagePricingModel::Dynamic => DomainModel::Dynamic,
        }
    }
}

// Read-only: components are written through plans, overrides and amendments.
#[derive(o2o, ToSchema, Serialize, Deserialize, Clone, Debug)]
#[from_owned(meteroid_domain::subscription_components::SubscriptionComponent)]
pub struct SubscriptionComponent {
    #[serde(default, with = "string_serde_opt")]
    pub price_component_id: Option<PriceComponentId>,
    #[serde(default, with = "string_serde_opt")]
    pub product_id: Option<ProductId>,
    pub name: String,
    #[map(~.into())]
    pub period: SubscriptionFeeBillingPeriodEnum,
    #[map(~.into())]
    pub fee: SubscriptionFee,
}

#[derive(o2o, ToSchema, Serialize, Deserialize, Clone, Debug)]
#[map_owned(meteroid_domain::subscription_components::ComponentParameterization)]
pub struct ComponentParameterization {
    #[serde(with = "string_serde")]
    pub component_id: PriceComponentId,
    #[map(~.into())]
    pub parameters: ComponentParameters,
}

#[derive(o2o, ToSchema, Serialize, Deserialize, Clone, Debug)]
#[map_owned(meteroid_domain::subscription_components::ComponentParameters)]
pub struct ComponentParameters {
    pub initial_slot_count: Option<u32>,
    #[map(~.map(| x | x.into()))]
    pub billing_period: Option<BillingPeriodEnum>,
    pub committed_capacity: Option<u64>,
}

// ── PriceEntry / ProductRef types ───────────────────────────────

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PriceEntry {
    #[serde(rename = "EXISTING")]
    Existing(ExistingPriceRef),
    #[serde(rename = "NEW")]
    New(PriceInput),
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct ExistingPriceRef {
    #[serde(with = "string_serde")]
    pub id: PriceId,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct PriceInput {
    pub cadence: BillingPeriodEnum,
    pub currency: String,
    pub pricing: Pricing,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Pricing {
    #[serde(rename = "RATE")]
    Rate(RatePricing),
    #[serde(rename = "SLOT")]
    Slot(SlotPricing),
    #[serde(rename = "CAPACITY")]
    Capacity(CapacityPricing),
    #[serde(rename = "USAGE")]
    Usage(UsagePricing),
    #[serde(rename = "EXTRA_RECURRING")]
    ExtraRecurring(ExtraRecurringPricing),
    #[serde(rename = "ONE_TIME")]
    OneTime(OneTimePricing),
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct RatePricing {
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct SlotPricing {
    #[schema(value_type = String, format = "decimal")]
    pub unit_rate: rust_decimal::Decimal,
    pub min_slots: Option<u32>,
    pub max_slots: Option<u32>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct CapacityPricing {
    #[schema(value_type = String, format = "decimal")]
    pub rate: rust_decimal::Decimal,
    pub included: u64,
    #[schema(value_type = String, format = "decimal")]
    pub overage_rate: rust_decimal::Decimal,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct UsagePricing {
    pub model: UsagePricingModel,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct ExtraRecurringPricing {
    #[schema(value_type = String, format = "decimal")]
    pub unit_price: rust_decimal::Decimal,
    pub quantity: u32,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct OneTimePricing {
    #[schema(value_type = String, format = "decimal")]
    pub unit_price: rust_decimal::Decimal,
    pub quantity: u32,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProductRef {
    #[serde(rename = "EXISTING")]
    Existing(ExistingProductRef),
    #[serde(rename = "NEW")]
    New(NewProductRef),
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct ExistingProductRef {
    #[serde(with = "string_serde")]
    pub id: ProductId,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct NewProductRef {
    pub name: String,
    pub fee_type: crate::products::model::ProductFeeTypeEnum,
    pub fee_structure: crate::products::model::ProductFeeStructure,
}

// ── PriceEntry / ProductRef From conversions ───────────────────

impl From<PriceEntry> for meteroid_domain::price_components::PriceEntry {
    fn from(val: PriceEntry) -> Self {
        match val {
            PriceEntry::Existing(e) => {
                meteroid_domain::price_components::PriceEntry::Existing(e.id)
            }
            PriceEntry::New(input) => {
                meteroid_domain::price_components::PriceEntry::New(input.into())
            }
        }
    }
}

impl From<PriceInput> for meteroid_domain::price_components::PriceInput {
    fn from(val: PriceInput) -> Self {
        Self {
            cadence: val.cadence.into(),
            currency: val.currency,
            pricing: val.pricing.into(),
            credit_unit: None,
        }
    }
}

impl From<Pricing> for meteroid_domain::prices::Pricing {
    fn from(val: Pricing) -> Self {
        match val {
            Pricing::Rate(r) => meteroid_domain::prices::Pricing::Rate { rate: r.rate },
            Pricing::Slot(s) => meteroid_domain::prices::Pricing::Slot {
                model: meteroid_domain::price_components::RatingModel::PerUnit {
                    rate: s.unit_rate,
                },
                min_slots: s.min_slots,
                max_slots: s.max_slots,
            },
            Pricing::Capacity(c) => meteroid_domain::prices::Pricing::Capacity {
                rate: c.rate,
                included: c.included,
                overage_rate: c.overage_rate,
            },
            Pricing::Usage(u) => meteroid_domain::prices::Pricing::Usage(u.model.into()),
            Pricing::ExtraRecurring(e) => meteroid_domain::prices::Pricing::ExtraRecurring {
                unit_price: e.unit_price,
                quantity: e.quantity,
                model: None,
            },
            Pricing::OneTime(o) => meteroid_domain::prices::Pricing::OneTime {
                unit_price: o.unit_price,
                quantity: o.quantity,
                model: None,
            },
        }
    }
}

impl From<ProductRef> for meteroid_domain::price_components::ProductRef {
    fn from(val: ProductRef) -> Self {
        match val {
            ProductRef::Existing(e) => {
                meteroid_domain::price_components::ProductRef::Existing(e.id)
            }
            ProductRef::New(n) => meteroid_domain::price_components::ProductRef::New {
                name: n.name,
                fee_type: n.fee_type.into(),
                fee_structure: n.fee_structure.into(),
            },
        }
    }
}

// ── End PriceEntry / ProductRef ────────────────────────────────

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct ComponentOverride {
    #[serde(with = "string_serde")]
    pub component_id: PriceComponentId,
    pub name: String,
    pub price_entry: PriceEntry,
}

impl From<ComponentOverride> for meteroid_domain::subscription_components::ComponentOverride {
    fn from(val: ComponentOverride) -> Self {
        Self {
            component_id: val.component_id,
            name: val.name,
            price_entry: val.price_entry.into(),
        }
    }
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct ExtraComponent {
    pub name: String,
    pub product_ref: ProductRef,
    pub price_entry: PriceEntry,
}

impl From<ExtraComponent> for meteroid_domain::subscription_components::ExtraComponent {
    fn from(val: ExtraComponent) -> Self {
        Self {
            name: val.name,
            product_ref: val.product_ref.into(),
            price_entry: val.price_entry.into(),
            // A new product's structure is the charge's; an existing price's charge gives one.
            fee_structure: None,
        }
    }
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct SubscriptionAddOnPriceOverride {
    pub name: Option<String>,
    pub price_entry: PriceEntry,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct SubscriptionAddOn {
    #[serde(default, with = "string_serde")]
    pub id: SubscriptionAddOnId,
    #[serde(default, with = "string_serde")]
    pub add_on_id: AddOnId,
    pub name: String,
    pub period: SubscriptionFeeBillingPeriodEnum,
    pub fee: SubscriptionFee,
    pub quantity: u32,
}

impl From<meteroid_domain::subscription_add_ons::SubscriptionAddOn> for SubscriptionAddOn {
    fn from(val: meteroid_domain::subscription_add_ons::SubscriptionAddOn) -> Self {
        SubscriptionAddOn {
            id: val.id,
            add_on_id: val.add_on_id,
            name: val.name,
            period: val.period.into(),
            fee: val.fee.into(),
            quantity: val.quantity.max(0) as u32,
        }
    }
}

#[derive(o2o, ToSchema, Serialize, Deserialize, Clone, Debug)]
#[map_owned(meteroid_domain::subscription_add_ons::SubscriptionAddOnParameterization)]
pub struct SubscriptionAddOnParameterization {
    pub initial_slot_count: Option<u32>,
    #[map(~.map(| x | x.into()))]
    pub billing_period: Option<BillingPeriodEnum>,
    pub committed_capacity: Option<u64>,
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SubscriptionAddOnCustomization {
    PriceOverride(SubscriptionAddOnPriceOverride),
    Parameterization(SubscriptionAddOnParameterization),
}

#[derive(ToSchema, Serialize, Deserialize, Clone, Debug)]
pub struct CreateSubscriptionAddOn {
    #[serde(with = "string_serde")]
    pub add_on_id: AddOnId,
    pub customization: Option<SubscriptionAddOnCustomization>,
    #[serde(default = "default_quantity")]
    pub quantity: u32,
}

fn default_quantity() -> u32 {
    1
}

#[derive(ToSchema, Serialize, Deserialize, Validate, Debug)]
pub struct CancelSubscriptionRequest {
    /// If not provided, the cancellation will be effective at the end of the current billing or committed period.
    pub effective_date: Option<NaiveDate>,
    pub reason: Option<String>,
}

#[derive(ToSchema, Serialize, Deserialize)]
pub struct CancelSubscriptionResponse {
    pub subscription: Subscription,
    /// Changes still scheduled after this request, including the cancellation.
    pub pending_events: Vec<PendingScheduledEvent>,
    /// Date the subscription ends at the start of: its first day without service. Empty when the
    /// cancellation applied immediately.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub scheduled_cancellation_date: Option<NaiveDate>,
}

#[derive(ToSchema, Serialize, Deserialize)]
pub struct SubscriptionListResponse {
    pub data: Vec<Subscription>,
    pub pagination_meta: PaginationResponse,
}

#[derive(ToSchema, Serialize, Deserialize, Validate, Debug)]
pub struct SubscriptionUpdateRequest {
    /// Automatically try to charge the customer's configured payment method on finalize.
    pub charge_automatically: Option<bool>,
    /// If false, invoices will stay in Draft until manually reviewed and finalized.
    pub auto_advance_invoices: Option<bool>,
    /// Payment terms in days (0 = due on issue)
    pub net_terms: Option<u32>,
    /// Default memo for invoices
    pub invoice_memo: Option<String>,
    /// Purchase order number
    pub purchase_order: Option<String>,
    /// Payment methods configuration (Online, BankTransfer, or External)
    pub payment_methods_config: Option<PaymentMethodsConfig>,
    /// Partial update of custom property values (merge; send a key with `null` to remove it).
    /// Validated against the tenant's `SUBSCRIPTION` property definitions. Omit to leave unchanged.
    #[serde(default)]
    #[schema(value_type = Option<serde_json::Value>)]
    pub custom_properties: Option<serde_json::Value>,
    /// Omit to leave the resource unchanged; `null` subscribes for the whole customer. Only
    /// before the subscription is active.
    #[serde(
        default,
        with = "::serde_with::rust::double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub resource_id: Option<Option<ResourceId>>,
    /// Deprecated, use `resource_id`: the resource as a filter, as on create; `null` for the
    /// whole customer. Only changed before the subscription is active.
    #[serde(
        default,
        with = "::serde_with::rust::double_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<UsageFilter>, deprecated)]
    pub usage_filter: Option<Option<UsageFilter>>,
}

#[derive(ToSchema, Serialize, Deserialize)]
pub struct SubscriptionUpdateResponse {
    pub subscription: SubscriptionDetails,
}

#[cfg(test)]
mod fee_model_tests {
    use super::*;
    use meteroid_domain::subscription_components::SubscriptionFee as DomainFee;

    fn recurring(model: UsagePricingModel) -> SubscriptionFee {
        SubscriptionFee::Recurring(RecurringFee {
            rate: rust_decimal::Decimal::from(25),
            quantity: 25,
            billing_type: BillingTypeEnum::Advance,
            model: Some(model),
        })
    }

    #[test]
    fn a_model_a_count_cannot_take_is_refused_not_billed_per_unit() {
        let matrix = recurring(UsagePricingModel::Matrix(MatrixPricing { rates: vec![] }));
        assert!(DomainFee::try_from(matrix).is_err());
        let blocks = recurring(UsagePricingModel::Volume(VolumePricing {
            tiers: vec![],
            block_size: Some(10),
        }));
        assert!(DomainFee::try_from(blocks).is_err());
    }

    #[test]
    fn a_package_is_kept() {
        let package = recurring(UsagePricingModel::Package(PackagePricing {
            block_size: 10,
            rate: rust_decimal::Decimal::from(30),
        }));
        assert!(matches!(
            DomainFee::try_from(package),
            Ok(DomainFee::Recurring {
                model: Some(meteroid_domain::price_components::RatingModel::Package {
                    block_size: 10,
                    ..
                }),
                ..
            })
        ));
    }
}
