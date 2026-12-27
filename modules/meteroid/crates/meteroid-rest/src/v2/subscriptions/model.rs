//! The subscription resources of API v2 (ADR-0013 §10): what a subscription reads as, what
//! creating one and changing one take, and what a change previews and answers.
use crate::v2::charges::{Cadence, Charge, PriceModel};
use crate::v2::documents::{DocumentCoupon, DocumentLine, DocumentTax};
use crate::v2::entitlements::model::{Entitlement, EntitlementInput};
use crate::v2::phase_terms::{
    PhaseAddOn, PhaseCharge, PhaseMinimum, PhasePlan, PhasePromotionInput, PhaseSeatFloor,
};
use crate::v2::plans::Minimum;
pub use crate::v2::refs::{AddOnRef, CouponRef, CreditNoteRef, CustomerRef, InvoiceRef, PlanRef};
use chrono::NaiveDate;
use common_domain::ids::{
    AppliedCouponId, BankAccountId, CheckoutSessionId, PortalPolicyId, PriceComponentId,
    ScheduledEventId, SubscriptionId, SubscriptionPriceComponentId,
};
use meteroid_domain::SubscriptionStatusEnum;
use meteroid_domain::enums::SubscriptionActivationCondition;
use meteroid_domain::portal_policy::{self, PortalAction, PortalAssignment};
use meteroid_domain::subscription_changes::ChangeDirection;
use meteroid_domain::subscriptions::{
    OnlineMethodConfig, OnlineMethodsConfig, PaymentMethodsConfig,
};
use meteroid_rest_common::datetime::ApiDateTime;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use utoipa::{IntoParams, ToSchema};

// ── Reading ─────────────────────────────────────────────────────────

/// Where the subscription is in its life: `pending_activation` before its start, or waiting for
/// its checkout or a manual activation; `trial_active` in its trial; `active` billing;
/// `trial_expired` a free trial ended without the checkout that starts billing; `cancelled`
/// ended by a cancellation; `aborted` cancelled before it was ever active; `completed` ended on
/// its end date.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionStatus {
    /// Before its start, or waiting for its checkout or a manual activation.
    PendingActivation,
    TrialActive,
    Active,
    /// A free trial ended without the checkout that starts billing.
    TrialExpired,
    Cancelled,
    /// Cancelled before it was ever active.
    Aborted,
    /// Ended on its end date.
    Completed,
}

impl From<SubscriptionStatusEnum> for SubscriptionStatus {
    fn from(status: SubscriptionStatusEnum) -> Self {
        match status {
            SubscriptionStatusEnum::PendingActivation => SubscriptionStatus::PendingActivation,
            SubscriptionStatusEnum::TrialActive => SubscriptionStatus::TrialActive,
            SubscriptionStatusEnum::Active => SubscriptionStatus::Active,
            SubscriptionStatusEnum::TrialExpired => SubscriptionStatus::TrialExpired,
            SubscriptionStatusEnum::Cancelled => SubscriptionStatus::Cancelled,
            SubscriptionStatusEnum::Aborted => SubscriptionStatus::Aborted,
            SubscriptionStatusEnum::Completed => SubscriptionStatus::Completed,
        }
    }
}

impl From<SubscriptionStatus> for SubscriptionStatusEnum {
    fn from(status: SubscriptionStatus) -> Self {
        match status {
            SubscriptionStatus::PendingActivation => SubscriptionStatusEnum::PendingActivation,
            SubscriptionStatus::TrialActive => SubscriptionStatusEnum::TrialActive,
            SubscriptionStatus::Active => SubscriptionStatusEnum::Active,
            SubscriptionStatus::TrialExpired => SubscriptionStatusEnum::TrialExpired,
            SubscriptionStatus::Cancelled => SubscriptionStatusEnum::Cancelled,
            SubscriptionStatus::Aborted => SubscriptionStatusEnum::Aborted,
            SubscriptionStatus::Completed => SubscriptionStatusEnum::Completed,
        }
    }
}

/// What starts the subscription: `on_start` its start date; `on_checkout` the customer's
/// checkout; `manual` an operator, from the dashboard or `POST /subscriptions/{id}/activate`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    /// Its start date.
    #[default]
    OnStart,
    /// The customer's checkout.
    OnCheckout,
    /// An operator, from the dashboard or `POST /subscriptions/{id}/activate`.
    Manual,
}

impl From<Activation> for SubscriptionActivationCondition {
    fn from(activation: Activation) -> Self {
        match activation {
            Activation::OnStart => SubscriptionActivationCondition::OnStart,
            Activation::OnCheckout => SubscriptionActivationCondition::OnCheckout,
            Activation::Manual => SubscriptionActivationCondition::Manual,
        }
    }
}

impl From<SubscriptionActivationCondition> for Activation {
    fn from(condition: SubscriptionActivationCondition) -> Self {
        match condition {
            SubscriptionActivationCondition::OnStart => Activation::OnStart,
            SubscriptionActivationCondition::OnCheckout => Activation::OnCheckout,
            SubscriptionActivationCondition::Manual => Activation::Manual,
        }
    }
}

/// The subscription's dates. Days are ISO 8601 dates, moments RFC 3339.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct Dates {
    /// When its benefits start, a trial included: the `start_date` it was created with, a UTC
    /// day.
    #[serde(rename = "start_date")]
    pub start: NaiveDate,
    /// When it ends, the `end_date` it holds; none: until cancelled.
    #[serde(rename = "end_date", skip_serializing_if = "Option::is_none")]
    pub end: Option<NaiveDate>,
    /// When it is billed from: its start, after a free trial.
    #[serde(rename = "billing_start_date", skip_serializing_if = "Option::is_none")]
    pub billing_start: Option<NaiveDate>,
    /// When it was first activated (its start, its checkout or a manual activation); absent
    /// before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activated_at: Option<ApiDateTime>,
    /// When it ended (cancelled, completed).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<ApiDateTime>,
}

/// The billing period the subscription is in.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CurrentPeriod {
    /// Its first day.
    pub start: NaiveDate,
    /// Exclusive; none for a subscription not billed by period yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<NaiveDate>,
}

/// The subscription's trial, the free period before it is billed, as recorded at its start;
/// absent when it has none. Lists carry its `status`, `days` and dates; the rest is read on a
/// single subscription.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscriptionTrial {
    /// Where it stands.
    pub status: crate::v2::trials::TrialStatus,
    /// Its length in days, from its start.
    pub days: u32,
    /// Its first day.
    pub start_date: NaiveDate,
    /// Exclusive: the day after its last.
    pub end_date: NaiveDate,
    /// The day billing starts when the subscription converts: its end.
    pub billing_start_date: NaiveDate,
    /// When it ended; absent while it runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<ApiDateTime>,
    /// What its end does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_end: Option<crate::v2::trials::TrialAtEnd>,
    /// What a converting end does if the subscription is charged automatically and has no
    /// payment method then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing_payment_method: Option<crate::v2::trials::TrialMissingPaymentMethod>,
    /// The plan whose entitlements it gives over the subscription's own; none: its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entitlements_from: Option<PlanRef>,
    /// The offer it came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offer: Option<crate::v2::offers::OfferRef>,
    /// Whether the subscription has a payment method it is charged or invoiced with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_payment_method: Option<bool>,
    /// What its end is estimated to charge first, while it runs and converts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_charge_estimate: Option<crate::v2::trials::FirstChargeEstimate>,
}

/// A trial of its own terms: `days` or an `end_date` (exclusive), one of them. It bills nothing;
/// what it does at its end and without a payment method is the chosen offer's unless given.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CustomTrial {
    /// 1 to 3,650.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 3650)]
    pub days: Option<u32>,
    /// After the billing start, 3,650 days at most.
    #[serde(default)]
    pub end_date: Option<NaiveDate>,
    /// The plan whose entitlements it gives, by code or id; the chosen offer's trial's when left
    /// out.
    #[serde(default)]
    pub entitlements_from: Option<String>,
    /// What its end does; the chosen offer's trial's when left out, else `convert`.
    #[serde(default)]
    pub at_end: Option<crate::v2::trials::TrialAtEndInput>,
    /// What a converting end does without a payment method; the chosen offer's trial's when left
    /// out, else `await_payment`.
    #[serde(default)]
    pub missing_payment_method: Option<crate::v2::trials::TrialMissingPaymentMethodInput>,
}

/// No trial, whatever the chosen offer gives.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct NoTrial {}

/// The trial a new subscription starts with in place of the chosen offer's: none, or one of its
/// own terms. The offer's grants are given either way. A trial is free.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
#[schema(as = SubscriptionTrialInput)]
pub enum TrialInput {
    None(NoTrial),
    Custom(CustomTrial),
}

/// A trial's new end, later than its current one: a day, or days added to its end. One of the two.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ExtendTrial {
    /// The new end, exclusive.
    #[serde(default)]
    pub end_date: Option<NaiveDate>,
    /// Days added to the current end, at least one.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 3650)]
    pub days: Option<u32>,
}

/// What ending a trial today would do, nothing written.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct TrialEndPreview {
    /// The day it would end: today.
    pub effective_date: NaiveDate,
    /// Where it would stand: its end action applied today (one awaiting a decision converts).
    pub status: crate::v2::trials::TrialStatus,
    /// What it would issue today: the opening invoice of a conversion, or what a switch of plan
    /// issues.
    pub documents: Vec<Document>,
    /// True when a part of the preview could not be priced and is left out (`missing` names it).
    pub incomplete: bool,
    /// What is left out, when `incomplete`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<PreviewPart>,
    /// The subscription as it would read once its trial ended.
    pub subscription_after: Subscription,
}

/// A count to come: a decrease waiting for the period's end, an increase waiting for its payment
/// or for the next period.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct PendingQuantity {
    /// The count once it applies.
    #[schema(value_type = String, format = "decimal", example = "10")]
    pub value: Decimal,
    /// When it applies; possibly past for an increase waiting for its payment.
    pub effective_at: ApiDateTime,
}

/// A managed quantity the subscription holds (seats).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct QuantityState {
    /// The count in force now, as a decimal string.
    #[schema(value_type = String, format = "decimal", example = "12")]
    pub held: Decimal,
    /// The counts to come, soonest first, each the count once it applies.
    pub pending: Vec<PendingQuantity>,
}

/// Where a charge of the subscription comes from: `plan` a charge of its plan, its price the
/// plan's or overridden for this subscription; `add_on` one of its add-ons; `amendment` added to
/// this subscription beside its plan, at its creation or by an amendment.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChargeOrigin {
    /// A charge of its plan, its price the plan's or overridden for this subscription.
    Plan,
    /// One of its add-ons.
    AddOn,
    /// Added to this subscription beside its plan, at its creation or by an amendment.
    Amendment,
}

/// A charge the subscription bills, as a plan's charge reads: its one price is the one this
/// subscription is billed (`*`, in its currency and cadence).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscriptionCharge {
    /// The subscription's charge, `sub_price_…`, the same across its price changes: what a
    /// timeline edit names by `charge` (a phase pricing it, a dated discount). Absent on an
    /// add-on's charge.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "common_domain::ids::string_serde_opt::serialize"
    )]
    #[schema(value_type = Option<SubscriptionPriceComponentId>)]
    pub id: Option<SubscriptionPriceComponentId>,
    /// The plan charge it bills, `price_…`: what a phase names by `plan_charge`. Absent on a
    /// charge added beside the plan and on an add-on's.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "common_domain::ids::string_serde_opt::serialize"
    )]
    #[schema(value_type = Option<PriceComponentId>)]
    pub plan_charge: Option<PriceComponentId>,
    /// Where the charge comes from.
    pub origin: ChargeOrigin,
    /// The add-on of a charge from an add-on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_on: Option<AddOnRef>,
    #[serde(flatten)]
    pub charge: Charge,
}

/// An add-on the subscription holds.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscribedAddOn {
    /// The add-on held.
    pub add_on: AddOnRef,
    /// Its name on invoices.
    pub name: String,
    /// Instances held, a whole number: the one count v2 reads as an integer.
    pub quantity: i32,
}

/// Where a code's redemption stands: `active` it discounts, or the grants of its offer run or
/// are to come; `ended` its discount is over or was ended, or every grant of its offer ended;
/// `withdrawn` its subscription never started.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppliedCouponStatus {
    Active,
    Ended,
    Withdrawn,
}

/// A code redeemed on the subscription. A code with its own discount carries the discount as it
/// was redeemed (`id`, `duration`, its dates and `applied_count`); a code giving a catalog offer
/// names the offer, its grants carrying what it gives (`grants`).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct AppliedCoupon {
    /// The coupon whose code was redeemed.
    pub coupon: CouponRef,
    /// The catalog offer the code gives; absent for a code with its own discount.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offer: Option<crate::v2::offers::OfferRef>,
    /// Where the redemption stands.
    pub status: AppliedCouponStatus,
    /// When the code was redeemed.
    pub redeemed_at: ApiDateTime,
    /// The redemption of a code with its own discount, as a grant's `applied_coupon` names
    /// one; absent for a code giving a catalog offer.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "common_domain::ids::string_serde_opt::serialize"
    )]
    #[schema(value_type = Option<AppliedCouponId>)]
    pub id: Option<AppliedCouponId>,
    /// How long it discounts, as redeemed (an edit of the coupon reaches later redemptions
    /// only); absent for credit and for a code giving an offer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<crate::v2::vocab::TermDuration>,
    /// The first day of the first period it discounts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_date: Option<NaiveDate>,
    /// Exclusive: the day it stops discounting, for one lasting months.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_date: Option<NaiveDate>,
    /// Invoices it discounted; absent before the first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_count: Option<i32>,
}

/// What a scheduled change does: `plan_change` moves the subscription to another plan, option
/// or version; `cancellation` ends it; `amendment` adds or removes charges and add-ons.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScheduledChangeType {
    PlanChange,
    Cancellation,
    Amendment,
    /// A phase's start (Enterprise): its terms apply from that day.
    Phase,
}

/// The names of what a scheduled amendment adds and removes.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Default)]
pub struct AmendmentSummary {
    /// The names of the charges it adds.
    pub added_charges: Vec<String>,
    /// The names of the charges it removes.
    pub removed_charges: Vec<String>,
    /// The names of the add-ons it adds.
    pub added_add_ons: Vec<String>,
    /// The names of the add-ons it removes.
    pub removed_add_ons: Vec<String>,
}

/// A change waiting for its date.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct ScheduledChange {
    /// The scheduled change's id, as a change made answers it in `scheduled_change`.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: ScheduledEventId,
    /// What it does.
    #[serde(rename = "type")]
    pub kind: ScheduledChangeType,
    /// The day it takes effect.
    pub effective_date: NaiveDate,
    /// The plan a plan change moves to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanRef>,
    /// A cancellation's reason.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Asked by the customer, from the portal, rather than by the tenant.
    pub initiated_by_customer: bool,
    /// What an amendment adds and removes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amendment: Option<AmendmentSummary>,
}

/// The changes of a subscription waiting for their date, soonest first: not paged.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct ScheduledChangeList {
    pub data: Vec<ScheduledChange>,
}

/// [`ScheduledChangeList`] as the deprecated `GET …/schedule` answers it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Schedule {
    pub changes: Vec<ScheduledChange>,
}

/// A cancellation waiting for its date: revoke it with `POST …/cancel/revoke` (or `DELETE
/// …/scheduled-changes/{id}`, the same).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct Cancellation {
    /// The day the subscription ends.
    pub effective_date: NaiveDate,
    /// The reason sent with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Asked by the customer, from the portal, rather than by the tenant.
    pub initiated_by_customer: bool,
}

/// What a contract bills once: `termination_fee` ending its term early, `milestone` a milestone
/// of its payment schedule.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContractChargeType {
    TerminationFee,
    Milestone,
}

/// An amount the subscription's contract bills once, on `date`.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct ContractCharge {
    #[serde(rename = "type")]
    pub kind: ContractChargeType,
    /// Its name on the invoice.
    pub name: String,
    /// The day it is billed: an early-termination fee on the subscription's last day.
    pub date: NaiveDate,
    pub amount: Money,
}

/// An amount in minor units of its currency.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct Money {
    /// In minor units: `4900` is 49.00.
    pub amount: i64,
    /// ISO 4217.
    pub currency: String,
}

/// How the subscription is invoiced.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct Invoicing {
    /// Days an invoice is due after it is issued.
    pub net_terms: u32,
    /// The customer's purchase order number, printed on every invoice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purchase_order: Option<String>,
    /// Printed on every invoice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// Invoices are finalized and sent without a review.
    pub auto_finalize: bool,
    /// Invoices are charged to the customer's payment method.
    pub charge_automatically: bool,
}

pub use crate::v2::customers::resources::{ResourceName, ResourceRef};

/// How the subscription's invoices are paid: `online`, by card or direct debit through the
/// invoicing entity's providers; `bank_transfer`, to a bank account; `external`, collected
/// outside Meteroid.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PaymentMethods {
    Online(OnlinePaymentMethods),
    BankTransfer(BankTransferPayment),
    External(ExternalPayment),
}

/// Card and direct debit through the invoicing entity's providers.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct OnlinePaymentMethods {
    /// Whether a card pays; as the invoicing entity offers when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<bool>,
    /// Whether a direct debit pays; as the invoicing entity offers when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_debit: Option<bool>,
}

/// Paid by bank transfer.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct BankTransferPayment {
    /// The bank account printed on its invoices; the invoicing entity's when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(with = "common_domain::ids::string_serde_opt")]
    #[schema(value_type = Option<String>)]
    pub bank_account: Option<BankAccountId>,
}

/// Collected outside Meteroid: its invoices offer no way to pay.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct ExternalPayment {}

impl From<PaymentMethodsConfig> for PaymentMethods {
    fn from(config: PaymentMethodsConfig) -> Self {
        match config {
            PaymentMethodsConfig::Online { config } => {
                let config = config.unwrap_or_default();
                PaymentMethods::Online(OnlinePaymentMethods {
                    card: config.card.map(|method| method.enabled),
                    direct_debit: config.direct_debit.map(|method| method.enabled),
                })
            }
            PaymentMethodsConfig::BankTransfer { account_id } => {
                PaymentMethods::BankTransfer(BankTransferPayment {
                    bank_account: account_id,
                })
            }
            PaymentMethodsConfig::External => PaymentMethods::External(ExternalPayment {}),
        }
    }
}

impl From<PaymentMethods> for PaymentMethodsConfig {
    fn from(methods: PaymentMethods) -> Self {
        let method = |enabled: Option<bool>| enabled.map(|enabled| OnlineMethodConfig { enabled });
        match methods {
            PaymentMethods::Online(online) if online == OnlinePaymentMethods::default() => {
                PaymentMethodsConfig::Online { config: None }
            }
            PaymentMethods::Online(online) => PaymentMethodsConfig::Online {
                config: Some(OnlineMethodsConfig {
                    card: method(online.card),
                    direct_debit: method(online.direct_debit),
                }),
            },
            PaymentMethods::BankTransfer(transfer) => PaymentMethodsConfig::BankTransfer {
                account_id: transfer.bank_account,
            },
            PaymentMethods::External(_) => PaymentMethodsConfig::External,
        }
    }
}

/// The checkout session a subscription created to activate on checkout waits on.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscriptionCheckout {
    /// The session's id: `GET /checkout-sessions/{id}` reads it, and
    /// `GET /checkout-sessions?subscription=` lists it.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: CheckoutSessionId,
    /// The hosted page the customer pays on, while they can.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// What a customer may do with a subscription in the customer portal: `allowed`; `ask_team`,
/// shown, the customer is sent to your team; `hidden`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PortalAccess {
    Allowed,
    AskTeam,
    Hidden,
}

impl From<portal_policy::PortalAccess> for PortalAccess {
    fn from(access: portal_policy::PortalAccess) -> Self {
        match access {
            portal_policy::PortalAccess::Allowed => PortalAccess::Allowed,
            portal_policy::PortalAccess::AskTeam => PortalAccess::AskTeam,
            portal_policy::PortalAccess::Hidden => PortalAccess::Hidden,
        }
    }
}

impl From<PortalAccess> for portal_policy::PortalAccess {
    fn from(access: PortalAccess) -> Self {
        match access {
            PortalAccess::Allowed => portal_policy::PortalAccess::Allowed,
            PortalAccess::AskTeam => portal_policy::PortalAccess::AskTeam,
            PortalAccess::Hidden => portal_policy::PortalAccess::Hidden,
        }
    }
}

/// What the customer may do with the subscription in the customer portal, by action; an action
/// left out is as the portal policy sets it.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct PortalActions {
    /// Changing to a higher plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<PortalAccess>,
    /// Changing to a lower plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downgrade: Option<PortalAccess>,
    /// Changing to another option of its plan, e.g. monthly to annual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_option: Option<PortalAccess>,
    /// Adding seats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_seats: Option<PortalAccess>,
    /// Removing seats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_seats: Option<PortalAccess>,
    /// Changing the level of a usage-levels charge; a lower level is a downgrade too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_levels: Option<PortalAccess>,
    /// Buying an add-on, or more of one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buy_add_ons: Option<PortalAccess>,
    /// Removing an add-on, or some of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remove_add_ons: Option<PortalAccess>,
    /// Cancelling the subscription.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel: Option<PortalAccess>,
}

impl PortalActions {
    fn by_action(&self) -> [(PortalAction, Option<PortalAccess>); 9] {
        [
            (PortalAction::Upgrade, self.upgrade),
            (PortalAction::Downgrade, self.downgrade),
            (PortalAction::SwitchOption, self.switch_option),
            (PortalAction::AddSeats, self.add_seats),
            (PortalAction::RemoveSeats, self.remove_seats),
            (PortalAction::ChangeLevels, self.change_levels),
            (PortalAction::BuyAddOns, self.buy_add_ons),
            (PortalAction::RemoveAddOns, self.remove_add_ons),
            (PortalAction::Cancel, self.cancel),
        ]
    }

    pub fn to_domain(&self) -> portal_policy::PortalActions {
        let mut actions = portal_policy::PortalActions::default();
        for (action, access) in self.by_action() {
            actions.set(action, access.map(Into::into));
        }
        actions
    }

    pub fn of(actions: &portal_policy::PortalActions) -> Self {
        let access = |action| actions.get(action).map(PortalAccess::from);
        Self {
            upgrade: access(PortalAction::Upgrade),
            downgrade: access(PortalAction::Downgrade),
            switch_option: access(PortalAction::SwitchOption),
            add_seats: access(PortalAction::AddSeats),
            remove_seats: access(PortalAction::RemoveSeats),
            change_levels: access(PortalAction::ChangeLevels),
            buy_add_ons: access(PortalAction::BuyAddOns),
            remove_add_ons: access(PortalAction::RemoveAddOns),
            cancel: access(PortalAction::Cancel),
        }
    }
}

/// How the customer portal treats the subscription: its own portal policy, if any, and the
/// actions it sets over the policy it follows.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SubscriptionPortal {
    /// Its own portal policy, `ppol_…`; null when it follows its plan's default.
    #[serde(serialize_with = "common_domain::ids::string_serde_opt::serialize")]
    #[schema(required)]
    pub policy_id: Option<PortalPolicyId>,
    /// The actions it sets over the policy; the others are as the policy sets them.
    pub actions: PortalActions,
    /// What the customer may do in the portal, every action: its policy with `actions` over it.
    /// Answered by the single read (`GET /subscriptions/{id_or_external_id}`) only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access: Option<PortalActions>,
}

impl SubscriptionPortal {
    pub fn of(assignment: &PortalAssignment) -> Self {
        Self {
            policy_id: assignment.policy_id,
            actions: PortalActions::of(&assignment.overrides),
            access: None,
        }
    }
}

/// A subscription as lists read it: what the subscription itself holds. A single read adds
/// its charges, levels, quantities, add-ons, coupons, schedule, cancellation, minimum and portal
/// (`Subscription`).
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct SubscriptionSummary {
    /// The subscription's id, `sub_…`.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: SubscriptionId,
    /// The integrator's own id, unique per tenant; paths take it in place of the id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_id: Option<String>,
    /// The customer billed.
    pub customer: CustomerRef,
    /// The plan, with the version and option it is on.
    pub plan: PlanRef,
    /// Where it is in its life.
    pub status: SubscriptionStatus,
    /// What it is billed in (ISO 4217). A subscription billing nothing follows its customer's
    /// currency until it bills (`currency_provisional`).
    pub currency: String,
    /// Its currency follows its customer's: it bills nothing yet, and the first money it bills
    /// fixes it (ADR-0028).
    pub currency_provisional: bool,
    /// How often it renews.
    #[serde(rename = "cadence")]
    pub period: Cadence,
    /// What starts it.
    pub activation: Activation,
    /// The day of the month its periods start on, 1 to 31 (a shorter month starts its period on
    /// its last day).
    pub billing_day_anchor: u16,
    /// Its start, end, billing start, activation and ending.
    pub dates: Dates,
    /// The billing period it is in.
    pub current_period: CurrentPeriod,
    /// Its trial; absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trial: Option<SubscriptionTrial>,
    /// What the offers applied to it give: each grant with its window, where it came from and
    /// what it wrote.
    pub grants: Vec<crate::v2::offers::SubscriptionGrant>,
    /// Monthly recurring revenue, tax excluded.
    pub mrr: Money,
    /// Its prices are quoted tax included (its plan version's, when it was created).
    pub tax_inclusive: bool,
    /// The stored resource it is for (a workspace, a project), fixed once active: it bills the
    /// metrics attributed to that resource's type, for the events carrying its key value. Absent:
    /// the whole customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceRef>,
    /// How it is invoiced.
    pub invoicing: Invoicing,
    /// How its invoices are paid; absent: as its invoicing entity offers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payment_methods: Option<PaymentMethods>,
    /// Values of the tenant's subscription properties, by key.
    #[schema(value_type = HashMap<String, Value>)]
    pub custom_properties: serde_json::Value,
    /// When it was created.
    pub created_at: ApiDateTime,
    /// When it, or anything read of it, last changed.
    pub updated_at: ApiDateTime,
}

/// A subscription read whole.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct Subscription {
    #[serde(flatten)]
    pub summary: SubscriptionSummary,
    /// The managed quantities it holds (seats), by code.
    pub quantities: BTreeMap<String, QuantityState>,
    /// The level of each usage-levels charge, by product code, as the usage it includes:
    /// `{"api": "10000"}`, its free level too (whose charge reads as an allowance, a `usage`
    /// charge with `included` and its overage price).
    pub levels: BTreeMap<String, String>,
    /// The charges it bills: its plan's, its add-ons' and those added to it.
    pub charges: Vec<SubscriptionCharge>,
    /// The add-ons it holds.
    pub add_ons: Vec<SubscribedAddOn>,
    /// The codes redeemed on it, oldest first: a code's own discount, or the offer it gives.
    pub coupons: Vec<AppliedCoupon>,
    /// The changes waiting for their date, soonest first.
    pub schedule: Vec<ScheduledChange>,
    /// The cancellation waiting for its date; absent when none is scheduled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancellation: Option<Cancellation>,
    /// What its contract bills once, apart from its charges: an early-termination fee, a
    /// milestone of its payment schedule billed or billed by its ending. Absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contract_charges: Vec<ContractCharge>,
    /// The floor on what it is billed each period; absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<Minimum>,
    /// How the customer portal treats it: its own portal policy and the actions it sets over the
    /// policy it follows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub portal: Option<SubscriptionPortal>,
    /// Its own entitlement rows, the subscription tier (`set` only).
    pub entitlement_overrides: Vec<Entitlement>,
    /// Read whole, what it is sold with as it stands: `plan_sold_for_mismatch` (the plan is sold
    /// for another resource type than the subscription's resource, or for the customer),
    /// `metric_not_attributed` (its resource never bills some metrics it prices).
    pub warnings: Vec<String>,
    /// With `metric_not_attributed`: the codes of the metrics it prices that are not attributed
    /// to its resource's type, so it bills none of their usage.
    pub metrics_not_attributed: Vec<String>,
    /// Answered by `POST /subscriptions` with `activation: on_checkout`: the checkout session
    /// the customer pays on, which activates it. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout_session: Option<SubscriptionCheckout>,
}

crate::v2_list!(SubscriptionList, SubscriptionSummary);

/// The trials a list narrows to.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrialListParam {
    Ending,
    AwaitingDecision,
    AwaitingPayment,
}

#[derive(Deserialize, IntoParams, Debug, Clone, Default)]
#[into_params(parameter_in = Query)]
pub struct SubscriptionListQuery {
    /// Only this customer's: its id or external id.
    pub customer: Option<String>,
    /// Only those on this plan, by code or id.
    pub plan: Option<String>,
    /// Only those in one of these statuses: repeat the parameter for several
    /// (`?status=active&status=trial_active`).
    #[param(style = Form, explode)]
    pub status: Option<Vec<SubscriptionStatus>>,
    /// Only those changed after this moment (RFC 3339), to sync changes since a last read. A
    /// change can commit under a time earlier than one already read: ask from the latest
    /// `updated_at` read minus 5 minutes, and skip what reads again unchanged.
    #[param(format = DateTime)]
    pub updated_after: Option<String>,
    /// Only those created after this moment (RFC 3339).
    #[param(format = DateTime)]
    pub created_after: Option<String>,
    /// Only those created before this moment (RFC 3339).
    #[param(format = DateTime)]
    pub created_before: Option<String>,
    /// Only those whose trial is ending (running, ending within `trial_ends_within_days`),
    /// awaiting a decision or awaiting payment.
    pub trial: Option<TrialListParam>,
    /// With `trial=ending`: within this many days from today, 1 to 3650; 7 by default.
    pub trial_ends_within_days: Option<u32>,
    /// How many items, 1 to 100; 20 by default.
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`, oldest first.
    pub order: Option<crate::v2::pagination::Order>,
}

// ── Creating ────────────────────────────────────────────────────────

/// How the subscription is invoiced.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct InvoicingInput {
    /// Days an invoice is due after it is issued, 0 to 365; the plan's when left out (due on
    /// receipt when it sells credit).
    #[serde(default)]
    pub net_terms: Option<u32>,
    /// The customer's purchase order number, printed on every invoice.
    #[serde(default)]
    pub purchase_order: Option<String>,
    /// Printed on every invoice.
    #[serde(default)]
    pub memo: Option<String>,
    /// Invoices are finalized and sent without a review; true when left out.
    #[serde(default)]
    pub auto_finalize: Option<bool>,
    /// Invoices are charged to the customer's payment method; true when left out: the invoicing
    /// entity then needs a payment provider.
    #[serde(default)]
    pub charge_automatically: Option<bool>,
}

/// Another price for one charge of the subscription: the charge keeps how it bills its product.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ChargeOverride {
    /// The charge, by its product's code (or id).
    pub charge: String,
    /// Its name on invoices; unchanged when left out.
    #[serde(default)]
    pub name: Option<String>,
    /// Its price for this subscription, in the subscription's currency and major units.
    pub price: PriceModel,
    /// The charge's cadence when left out.
    #[serde(default)]
    pub cadence: Option<Cadence>,
}

/// How a new subscription's charges differ from its plan's.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct CreateCharges {
    /// Plan charges at another price, 100 at most.
    #[serde(default, rename = "override")]
    pub overrides: Vec<ChargeOverride>,
    /// Charges beside the plan's, each with one price in the subscription's currency, 100 at
    /// most.
    #[serde(default)]
    pub add: Vec<Charge>,
    /// Plan charges left out, by product code.
    #[serde(default)]
    pub remove: Vec<String>,
}

fn one() -> u32 {
    1
}

/// An add-on bought with the subscription, or added by an amendment.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct AddOnPurchase {
    /// The add-on, by code or id.
    pub add_on: String,
    /// Instances held, a whole number from 1 to 2147483647; 1 when left out.
    #[serde(default = "one")]
    pub quantity: u32,
}

/// An add-on bought with a new subscription or quote: at its catalog price, or at its own
/// (`override`).
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[schema(as = CreateSubscriptionAddOn)]
#[serde(deny_unknown_fields)]
pub struct AddOnBought {
    /// The add-on, by code or id.
    pub add_on: String,
    /// Instances held, a whole number from 1 to 2147483647; 1 when left out.
    #[serde(default = "one")]
    pub quantity: u32,
    /// Its price for this subscription in place of its catalog price; the catalog price when left
    /// out.
    #[serde(default, rename = "override")]
    pub price_override: Option<AddOnOverride>,
}

/// Another price for an add-on bought: the add-on keeps how it bills its product, and a seat
/// add-on the seats `quantities` sets.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AddOnOverride {
    /// Its name on invoices; the add-on's when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its price, in the subscription's currency and major units.
    pub price: PriceModel,
    /// The cadence of the add-on's catalog price in that currency when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cadence: Option<Cadence>,
}

/// The plan's minimum.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct MinimumOfThePlan {}

/// No minimum, the plan's left out.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct NoMinimum {}

/// A minimum of its own in place of the plan's (Enterprise).
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CustomMinimum {
    /// Billed at least each period, in minor units of the subscription's currency.
    #[schema(minimum = 0)]
    pub amount: i64,
    /// The products whose charges count, by code or id; every charge when left out.
    #[serde(default)]
    pub products: Option<Vec<String>>,
}

/// The floor on what a new subscription is billed each period: its plan's (`plan`), none
/// (`none`), or its own (`custom`, Enterprise).
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SubscriptionMinimumInput {
    Plan(MinimumOfThePlan),
    None(NoMinimum),
    Custom(CustomMinimum),
}

/// A phase of a new subscription, starting `offset_months` after its billing start. What it
/// changes is stated against what the subscription is sold, not against the previous phase;
/// plan charges are named by `plan_charge`. A live subscription's timeline dates each phase
/// (`start_date`).
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreatePhase {
    /// Months from the billing start, a whole number of every period its charges bill on; 0
    /// prices the subscription from its start.
    pub offset_months: u32,
    #[serde(default)]
    pub label: Option<String>,
    /// Every charge the phase prices, adds or removes: one it leaves out bills as sold.
    #[serde(default)]
    pub charges: Vec<PhaseCharge>,
    #[serde(default)]
    pub add_ons: Vec<PhaseAddOn>,
    #[serde(default)]
    pub promotions: Vec<PhasePromotionInput>,
    /// The least seats billed over the phase. A floor the phase at `offset_months: 0` sets is
    /// not carried: every later phase, up to one switching plan, states its own (the same one to
    /// keep it), else the phases are refused.
    #[serde(default)]
    pub min_seats: Vec<PhaseSeatFloor>,
    #[serde(default = "crate::v2::phase_terms::kept")]
    pub minimum: PhaseMinimum,
    /// A later phase only.
    #[serde(default)]
    pub plan: Option<PhasePlan>,
}

/// How the customer portal treats a new subscription (a plan feature).
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct SubscriptionPortalInput {
    /// A portal policy of yours, `ppol_…`, in place of its plan's default; the plan's default
    /// when left out.
    #[serde(default, with = "common_domain::ids::string_serde_opt")]
    pub policy_id: Option<PortalPolicyId>,
    /// Actions set for this subscription over the policy it follows; an action left out is as
    /// the policy sets it.
    #[serde(default)]
    pub actions: PortalActions,
}

impl SubscriptionPortalInput {
    pub fn assignment(&self) -> PortalAssignment {
        PortalAssignment {
            policy_id: self.policy_id,
            overrides: self.actions.to_domain(),
        }
    }
}

/// A subscription to create: a customer on a published version of a plan, in one of its
/// options, with its seats, levels, price overrides, own charges, add-ons and coupons.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct CreateSubscription {
    /// The customer's id, or its external id.
    pub customer: String,
    /// The plan, by code or id.
    pub plan: String,
    /// The option's alias; the first the currency sells when left out.
    #[serde(default)]
    pub option: Option<String>,
    /// A published version's number; the active one when left out.
    #[serde(default)]
    pub version: Option<i32>,
    /// What it is sold in (ISO 4217): its customer's, another refused (no need to send it). A
    /// customer without one buys in the one sent, required unless the plan bills nothing, and
    /// adopts it once billed.
    #[serde(default)]
    pub currency: Option<String>,
    /// The integrator's own id, unique per tenant, 1 to 255 bytes; paths take it in place of the
    /// id. One taken answers `409 code_taken`.
    #[serde(default)]
    pub external_id: Option<String>,
    /// A stored resource of the customer to subscribe for, `{"id": …}` or
    /// `{"type": …, "key": …}`; the whole customer when left out.
    #[serde(default)]
    pub resource: Option<ResourceName>,
    /// The subscription's own entitlement rows, above its plan's (`set` only).
    #[serde(default)]
    pub entitlement_overrides: Vec<EntitlementInput>,
    /// The day it starts; today when left out. A past date bills the periods since, unless
    /// `skip_past_invoices`.
    #[serde(default)]
    pub start_date: Option<NaiveDate>,
    /// With a past `start_date`: no invoice for the periods before the current one, which it
    /// starts in (a subscription moved from another system). False when left out.
    #[serde(default)]
    pub skip_past_invoices: bool,
    /// The day it stops renewing and completes; it renews until cancelled when left out.
    #[serde(default)]
    pub end_date: Option<NaiveDate>,
    /// What it is given beside its plan: its trial and grants. Left out, the plan's start offer,
    /// nothing when the customer already had it; `plan` or a catalog offer the
    /// customer already had is refused (`already_redeemed` at `/offer`).
    #[serde(default)]
    pub offer: Option<crate::v2::offers::OfferInput>,
    /// A trial in place of the chosen offer's: none, or one of its own terms. Left out (or
    /// `null`), the chosen offer's.
    #[serde(default)]
    pub trial: Option<TrialInput>,
    /// The day of the month periods start on, 1 to 31; the start date's when left out.
    #[serde(default)]
    pub billing_day_anchor: Option<u16>,
    /// What starts it; `on_start` when left out.
    #[serde(default)]
    pub activation: Activation,
    /// The starting count of each managed quantity its seat charges count, by code: `{"users": "12"}`.
    #[serde(default)]
    pub quantities: BTreeMap<String, String>,
    /// The level of each usage-levels charge, by product code, as the usage it includes:
    /// `{"api": "10000"}`. The lowest when left out.
    #[serde(default)]
    pub levels: BTreeMap<String, String>,
    /// How its charges differ from its plan's: prices overridden, charges added or left out.
    #[serde(default)]
    pub charges: CreateCharges,
    /// Add-ons bought with it, 100 at most.
    #[serde(default)]
    pub add_ons: Vec<AddOnBought>,
    /// Coupons, by id (`cou_…`) or code, 20 at most, each checked as a creation redeems it
    /// (a refusal at `/coupons/<i>`).
    #[serde(default)]
    pub coupons: Vec<String>,
    /// Its minimum: the plan's when left out, none, or its own (Enterprise).
    #[serde(default)]
    pub minimum: Option<SubscriptionMinimumInput>,
    /// How it is invoiced.
    #[serde(default)]
    pub invoicing: InvoicingInput,
    /// How its invoices are paid; as its invoicing entity offers when left out.
    #[serde(default)]
    pub payment_methods: Option<PaymentMethods>,
    /// Its phases, in place of its plan version's: the plan's when left out, none when empty.
    /// Phases of its own are Enterprise.
    #[serde(default)]
    pub phases: Option<Vec<CreatePhase>>,
    /// Its contract term, in place of its plan version's default (Enterprise): the plan's when
    /// left out, none when `null`.
    #[serde(default, with = "::serde_with::rust::double_option")]
    #[schema(value_type = Option<crate::v2::quotes::model::QuoteTerm>)]
    pub term: Option<Option<crate::v2::quotes::model::QuoteTerm>>,
    /// Validated against the tenant's custom property definitions.
    #[serde(default)]
    #[schema(value_type = Option<HashMap<String, Value>>)]
    pub custom_properties: Option<serde_json::Value>,
    /// How the customer portal treats it (a plan feature): a portal policy in place of its
    /// plan's default, and actions set over the policy. Left out, it follows its plan's default.
    #[serde(default)]
    pub portal: Option<SubscriptionPortalInput>,
}

// ── Changing ────────────────────────────────────────────────────────

/// When a change takes effect: `immediate` now, prorated; `period_end` at the end of the current
/// period; `date` on `date` (cancellations only).
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WhenType {
    /// Now, prorated.
    Immediate,
    /// At the end of the current period.
    PeriodEnd,
    /// On `date` (cancellations).
    Date,
}

/// When a change takes effect: a plan change, an amendment or a level move now or at the period's
/// end, a downgrade of plan or level at the period's end only; a cancellation also on a date. A
/// `when` the change cannot take is refused (`422 when_refused`).
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct When {
    /// When it takes effect.
    #[serde(rename = "type")]
    pub kind: WhenType,
    /// The day it takes effect, with `type: date` only (required then).
    #[serde(default)]
    pub date: Option<NaiveDate>,
}

/// A move to another plan, option or version.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[schema(as = ChangePlan)]
#[serde(deny_unknown_fields)]
pub struct PlanChangeInput {
    /// The plan moved to, by code or id.
    pub plan: String,
    /// The option's alias. Left out: the subscription's own alias when the new version sells it in
    /// the subscription's currency, else the option billing on the same period, else the first
    /// sold there. A subscription never changes currency: a version not sold in it is refused.
    #[serde(default)]
    pub option: Option<String>,
    /// A published version's number; the active one when left out.
    #[serde(default)]
    pub version: Option<i32>,
    /// Seat counts on the new plan, by managed quantity code; the counts held when left out.
    #[serde(default)]
    pub quantities: BTreeMap<String, String>,
    /// Levels on the new plan, by product code; the level held when the new plan sells it.
    #[serde(default)]
    pub levels: BTreeMap<String, String>,
    /// Prices on the new plan, by product code: a charge priced by one amount (a rate, a seat,
    /// a capacity) at its own price, a decimal in the subscription's currency, over the list
    /// price.
    #[serde(default)]
    pub prices: BTreeMap<String, String>,
    /// Required: `immediate` or `period_end`; a downgrade at the period's end only. Left out on a
    /// subscription billing nothing (a free plan, no period to wait for): `immediate`.
    #[serde(default)]
    pub when: Option<When>,
    /// Where an immediate change starts the first full billing period; not `date` with a
    /// `checkout`. Left out: the account's default for a change to another billing period, else
    /// the billing day.
    #[serde(default)]
    pub billing_cycle: Option<BillingCycleInput>,
    /// Sold at a checkout: when the change is an immediate upgrade and the customer can pay
    /// online, it is not made yet; the answer is `checkout_required` with the `checkout` to send
    /// the customer to, and the change is made once it is paid. Otherwise the change is made as
    /// without it. Not with `prices`: a checkout sells the plan's own prices.
    #[serde(default)]
    pub checkout: Option<ChangeCheckoutInput>,
}

/// Where an immediate plan change starts the first full billing period.
#[derive(Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[schema(as = PlanChangeBillingCycle)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BillingCycleInput {
    Unchanged(UnchangedBillingCycle),
    PlanChangeDate(PlanChangeDateBillingCycle),
    StartOfMonth(StartOfMonthBillingCycle),
    Date(DateBillingCycle),
}

/// On the current billing day, after a partial period up to it.
#[derive(Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct UnchangedBillingCycle {}

/// On the change's effective date, with no partial period.
#[derive(Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct PlanChangeDateBillingCycle {}

/// On the first 1st of a month on or after the effective date, after a partial period up to it.
#[derive(Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct StartOfMonthBillingCycle {}

/// On `date`, after a partial period up to it.
#[derive(Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DateBillingCycle {
    /// After the effective date, and at most one new billing period after it.
    pub date: NaiveDate,
}

impl From<BillingCycleInput> for meteroid_domain::subscription_changes::BillingCycle {
    fn from(input: BillingCycleInput) -> Self {
        use meteroid_domain::subscription_changes::BillingCycle;
        match input {
            BillingCycleInput::Unchanged(_) => BillingCycle::Unchanged,
            BillingCycleInput::PlanChangeDate(_) => BillingCycle::PlanChangeDate,
            BillingCycleInput::StartOfMonth(_) => BillingCycle::StartOfMonth,
            BillingCycleInput::Date(DateBillingCycle { date }) => BillingCycle::Date(date),
        }
    }
}

/// Where the customer goes back to from the checkout selling a plan change.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct ChangeCheckoutInput {
    /// After paying (http or https).
    #[serde(default)]
    pub success_url: Option<String>,
    /// On leaving without paying (http or https).
    #[serde(default)]
    pub cancel_url: Option<String>,
}

/// The checkout selling a `checkout_required` change.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ChangeCheckout {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    #[schema(value_type = String)]
    pub id: CheckoutSessionId,
    /// The hosted checkout page to send the customer to.
    pub url: String,
}

/// When the seats an increase adds are in force: `immediate` at once, their prorated invoice
/// issued beside them as the subscription's invoicing says; `on_payment` once the invoice billing
/// them is paid, the change `pending_payment` until then (an increase billing nothing applies at
/// once).
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SeatActivation {
    /// At once, their prorated invoice issued beside them as the subscription's invoicing says.
    #[default]
    Immediate,
    /// Once the invoice billing them is paid: until then the change is `pending_payment`. An
    /// increase billing nothing applies at once.
    OnPayment,
}

/// A new count of a managed quantity: `set` or `delta`, not both.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[schema(as = ChangeQuantity)]
#[serde(deny_unknown_fields)]
pub struct QuantityChangeInput {
    /// The count to hold.
    #[serde(default)]
    #[schema(example = "12")]
    pub set: Option<String>,
    /// The change of the count: `"+1"`, `"-2"`.
    #[serde(default)]
    #[schema(example = "+1")]
    pub delta: Option<String>,
    /// When an increase is in force: `immediate` (the default) or `on_payment` of its invoice. A
    /// decrease follows the quantity's policy either way.
    #[serde(default)]
    pub activation: SeatActivation,
}

/// A move of a usage-levels charge to another of its levels.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[schema(as = ChangeLevel)]
#[serde(deny_unknown_fields)]
pub struct LevelChangeInput {
    /// The usage the level includes, one of the charge's levels.
    #[schema(format = "decimal", example = "10000")]
    pub included: String,
    /// A higher level applies `immediate`, a lower one at `period_end`; checked when sent, and
    /// as the direction says when left out.
    #[serde(default)]
    pub when: Option<When>,
}

/// How an amendment changes the subscription's charges.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct ChargeChanges {
    /// Charges beside the plan's, each with one price in the subscription's currency.
    #[serde(default)]
    pub add: Vec<Charge>,
    /// Charges of the subscription at another price.
    #[serde(default)]
    pub edit: Vec<ChargeOverride>,
    /// Charges removed, by product code.
    #[serde(default)]
    pub remove: Vec<String>,
}

/// How an amendment changes the subscription's add-ons.
#[derive(Deserialize, ToSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct AddOnChanges {
    /// Add-ons bought.
    #[serde(default)]
    pub add: Vec<AddOnPurchase>,
    /// Add-ons held at another quantity.
    #[serde(default)]
    pub edit: Vec<AddOnPurchase>,
    /// Add-ons removed, by code.
    #[serde(default)]
    pub remove: Vec<String>,
}

/// Changes to a subscription's charges and add-ons, its plan kept.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[schema(as = AmendSubscription)]
#[serde(deny_unknown_fields)]
pub struct AmendmentInput {
    /// Charges added, repriced or removed.
    #[serde(default)]
    pub charges: ChargeChanges,
    /// Add-ons added, held at another quantity or removed.
    #[serde(default)]
    pub add_ons: AddOnChanges,
    /// Required: `immediate` or `period_end`.
    #[serde(default)]
    pub when: Option<When>,
}

/// A cancellation of the subscription.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[schema(as = CancelSubscription)]
#[serde(deny_unknown_fields)]
pub struct CancelInput {
    /// Required: `immediate`, `period_end` or `date` (today or later, not after the
    /// subscription's own end).
    #[serde(default)]
    pub when: Option<When>,
    /// Why it is cancelled, kept with the cancellation; blank reads as none.
    #[serde(default)]
    pub reason: Option<String>,
}

/// What ending the contract term early bills, on the final invoice beside the period's charges
/// (`documents`).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct EarlyTermination {
    /// The first day the term lets the subscription end.
    pub free_on: NaiveDate,
    /// The term's cancellation policy.
    pub cancellation: crate::v2::quotes::model::TermCancellation,
    /// The early-termination fee billed; absent when the policy bills none or it is waived.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee: Option<Money>,
    /// The milestones of the payment schedule not billed yet, billed on the ending; 0 when
    /// waived.
    pub milestones: Money,
}

/// Which way a change goes: `downgrade` when any part of it gets less (a cheaper fee, less
/// credit, a shorter cadence, fewer seats, a lower level; a cancellation is one); `upgrade` when
/// a part gets more and none less; `lateral` when none changes either way.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Upgrade,
    Downgrade,
    Lateral,
}

impl From<ChangeDirection> for Direction {
    fn from(direction: ChangeDirection) -> Self {
        match direction {
            ChangeDirection::Upgrade => Direction::Upgrade,
            ChangeDirection::Downgrade => Direction::Downgrade,
            ChangeDirection::Lateral => Direction::Lateral,
        }
    }
}

/// What a document a change issues is: `invoice` the prorated charges, issued when the change
/// applies; `credit_note` the unused time given back, issued when it applies, its amounts
/// negative; `next_invoice` the next renewal, under the change.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DocumentType {
    /// Issued when the change applies: the prorated charges.
    Invoice,
    /// Issued when the change applies: the unused time given back. Its amounts are negative.
    CreditNote,
    /// The next renewal, under the change.
    NextInvoice,
}

/// A document a change issues, its amounts in minor units, its lines as an invoice's read.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct Document {
    /// What the document is.
    #[serde(rename = "type")]
    pub kind: DocumentType,
    /// ISO 4217.
    pub currency: String,
    /// The lines' total before discounts, credit and tax, in minor units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subtotal: Option<i64>,
    /// What discounts and coupons take off, in minor units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discount: Option<i64>,
    /// The tax, in minor units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tax: Option<i64>,
    /// The total, tax included, in minor units.
    pub total: i64,
    /// What is left to pay once the customer's credit applies, in minor units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount_due: Option<i64>,
    /// Its lines, as an invoice's read.
    pub lines: Vec<DocumentLine>,
    /// Its tax by rate; absent when it has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taxes: Vec<DocumentTax>,
    /// The coupons it applies; absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub coupons: Vec<DocumentCoupon>,
}

/// A part of a preview that could not be priced, left out of it: `invoice` the invoice the change
/// issues; `credit_note` the credit note it issues; `next_invoice` the renewal under it;
/// `subscription_after` the subscription it leaves, which then reads the new charges on the
/// subscription as it stands, its MRR possibly left out.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PreviewPart {
    /// The invoice the change issues.
    Invoice,
    /// The credit note it issues.
    CreditNote,
    /// The renewal under it.
    NextInvoice,
    /// The subscription it leaves: `subscription_after` then reads the new charges on the
    /// subscription as it stands, its MRR possibly left out.
    SubscriptionAfter,
}

/// What a change would do, nothing written.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ChangePreview {
    /// The day it would take effect.
    pub effective_date: NaiveDate,
    /// Which way it goes.
    pub direction: Direction,
    /// When it takes effect, as asked or as its rules decide.
    pub when: WhenType,
    /// The documents it would issue: the invoice and credit note when it applies, the renewal
    /// under it.
    pub documents: Vec<Document>,
    /// True when a part of the preview could not be priced and is left out (`missing` names
    /// it): `documents` then never reads as the change billing nothing.
    pub incomplete: bool,
    /// What is left out, when `incomplete`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<PreviewPart>,
    /// The subscription as it would read once the change is in force: its plan and option,
    /// charges, add-ons, quantities, levels, minimum and MRR.
    pub subscription_after: Subscription,
    /// What the change does to the subscription's timeline (its phases, dated add-ons and
    /// discounts, renewal), when one follows it: each written again over the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeline: Option<TimelineEffect>,
    /// A cancellation ending its contract term early: what that bills. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub early_termination: Option<EarlyTermination>,
}

/// A subscription's timeline written again over a change.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct TimelineEffect {
    pub entries: Vec<TimelineEntry>,
    /// The invoices ahead without the change, fixed fees before tax and credits.
    pub invoices_before: Vec<TimelineInvoice>,
    /// The same with the change.
    pub invoices_after: Vec<TimelineInvoice>,
    pub total_before: i64,
    pub total_after: i64,
}

/// An invoice the timeline projects.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct TimelineInvoice {
    pub date: NaiveDate,
    /// Minor units.
    pub total: i64,
}

/// What a timeline entry is of.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TimelineOwnerType {
    Phase,
    /// A dated add-on or discount.
    Item,
    Renewal,
}

/// What a change does to an entry of the timeline.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TimelineChangeEffect {
    /// Written again as it was.
    Kept,
    /// Some of its terms name nothing on the subscription from its start: kept, billing nothing.
    Inactive,
    /// Its start is no longer a renewal: settled on its day.
    Prorated,
    /// Withdrawn: what it changes is no longer on the subscription.
    Dropped,
    /// Its switch is replaced by this plan change.
    SwitchReplaced,
}

/// An entry of the timeline a change rewrites, and what the change does to it.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct TimelineEntry {
    pub owner_type: TimelineOwnerType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<String>,
    pub label: String,
    pub date: NaiveDate,
    pub effect: TimelineChangeEffect,
    /// The inactive terms, or why it was dropped.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<String>,
}

impl From<meteroid_domain::subscription_phases::TimelineEffect> for TimelineEffect {
    fn from(effect: meteroid_domain::subscription_phases::TimelineEffect) -> Self {
        use meteroid_domain::subscription_phases::{RewriteEffect, TimelineOwner};
        let totals = |projection: &meteroid_domain::timeline::Projection| {
            projection
                .invoices
                .iter()
                .map(|invoice| TimelineInvoice {
                    date: invoice.on,
                    total: invoice.total,
                })
                .collect()
        };
        TimelineEffect {
            invoices_before: totals(&effect.before),
            invoices_after: totals(&effect.after),
            total_before: effect.before.total,
            total_after: effect.after.total,
            entries: effect
                .entries
                .into_iter()
                .map(|entry| {
                    let (owner_type, owner_id) = match entry.owner {
                        TimelineOwner::Phase(id) => {
                            (TimelineOwnerType::Phase, Some(id.to_string()))
                        }
                        TimelineOwner::Item(id) => (TimelineOwnerType::Item, Some(id.to_string())),
                        TimelineOwner::Renewal => (TimelineOwnerType::Renewal, None),
                    };
                    let (effect, details) = match entry.effect {
                        RewriteEffect::Kept => (TimelineChangeEffect::Kept, Vec::new()),
                        RewriteEffect::Inactive(terms) => (TimelineChangeEffect::Inactive, terms),
                        RewriteEffect::Prorated => (TimelineChangeEffect::Prorated, Vec::new()),
                        RewriteEffect::Dropped(why) => (TimelineChangeEffect::Dropped, vec![why]),
                        RewriteEffect::SwitchReplaced => {
                            (TimelineChangeEffect::SwitchReplaced, Vec::new())
                        }
                    };
                    TimelineEntry {
                        owner_type,
                        owner_id,
                        label: entry.label,
                        date: entry.on,
                        effect,
                        details,
                    }
                })
                .collect(),
        }
    }
}

/// Where a change made stands: `applied` in force; `scheduled` waiting for `effective_date` (see
/// the subscription's `schedule`); `pending_payment` waiting for the payment of
/// `awaiting_payment`, the invoice billing it, and applied once that invoice is paid;
/// `checkout_required` not made yet, made once the customer pays `checkout`.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChangeStatus {
    /// In force.
    Applied,
    /// Waiting for `effective_date`: see the subscription's `schedule`.
    Scheduled,
    /// Waiting for the payment of `awaiting_payment`, the invoice billing it: it applies once
    /// that invoice is paid.
    PendingPayment,
    /// Not made yet: made once the customer pays `checkout` (a plan change asking `checkout`).
    CheckoutRequired,
}

/// A change made.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct ChangeResult {
    /// Where the change stands.
    pub status: ChangeStatus,
    /// The day it took or takes effect.
    pub effective_date: NaiveDate,
    /// The scheduled change, revocable until its date.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(serialize_with = "common_domain::ids::string_serde_opt::serialize")]
    pub scheduled_change: Option<ScheduledEventId>,
    /// Invoices the change issued.
    pub invoices: Vec<InvoiceRef>,
    /// Credit notes the change issued.
    pub credit_notes: Vec<CreditNoteRef>,
    /// The invoice whose payment applies a `pending_payment` change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub awaiting_payment: Option<InvoiceRef>,
    /// The checkout selling a `checkout_required` change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<ChangeCheckout>,
    /// The subscription once changed; left out when it cannot be read back in v2 (data API v2
    /// does not express, read with API v1): the change is made all the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<Subscription>,
}

#[cfg(test)]
mod billing_cycle_input_tests {
    use super::{
        BillingCycleInput, DateBillingCycle, PlanChangeDateBillingCycle, StartOfMonthBillingCycle,
        UnchangedBillingCycle,
    };
    use chrono::NaiveDate;

    fn read(json: &str) -> Result<BillingCycleInput, serde_json::Error> {
        serde_json::from_str(json)
    }

    #[test]
    fn each_type_reads() {
        assert_eq!(
            read(r#"{"type":"unchanged"}"#).unwrap(),
            BillingCycleInput::Unchanged(UnchangedBillingCycle {})
        );
        assert_eq!(
            read(r#"{"type":"plan_change_date"}"#).unwrap(),
            BillingCycleInput::PlanChangeDate(PlanChangeDateBillingCycle {})
        );
        assert_eq!(
            read(r#"{"type":"start_of_month"}"#).unwrap(),
            BillingCycleInput::StartOfMonth(StartOfMonthBillingCycle {})
        );
        assert_eq!(
            read(r#"{"type":"date","date":"2024-03-10"}"#).unwrap(),
            BillingCycleInput::Date(DateBillingCycle {
                date: NaiveDate::from_ymd_opt(2024, 3, 10).unwrap()
            })
        );
    }

    #[test]
    fn a_date_only_goes_with_the_date_type() {
        assert!(read(r#"{"type":"start_of_month","date":"2024-03-10"}"#).is_err());
        assert!(read(r#"{"type":"date"}"#).is_err());
        assert!(read(r#"{"type":"next_month"}"#).is_err());
    }
}
