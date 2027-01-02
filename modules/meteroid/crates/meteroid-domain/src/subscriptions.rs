use crate::utils::periods::calculate_advance_period_range;
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::BankAccountId;
use serde::{Deserialize, Serialize};

use crate::connectors::ConnectionMeta;
use crate::entitlements::{Entitlement, EntitlementSpec};
use crate::enums::{BillingPeriodEnum, ScheduledEventTypeEnum, SubscriptionActivationCondition};
use crate::errors::{StoreError, StoreErrorReport};
use crate::subscription_add_ons::{
    CreateSubscriptionAddOns, SubscriptionAddOn, SubscriptionAddOnNewInternal,
};
use crate::subscription_components::SubscriptionComponentNewInternal;
use crate::{
    AppliedCouponDetailed, BillableMetric, CreateSubscriptionComponents, CreateSubscriptionCoupons,
    Customer, InvoicingEntity, PlanForSubscription, SubscriptionComponent, SubscriptionStatusEnum,
    SubscriptionUsageScopes,
};

use common_domain::ids::CouponId;
use common_domain::ids::{
    CustomerId, InvoicingEntityId, PlanId, PlanVersionId, QuoteId, ResourceId, SubscriptionId,
    TenantId,
};
use diesel_models::subscriptions::SubscriptionRowNew;
use diesel_models::subscriptions::{SubscriptionForDisplayRow, SubscriptionRow};
use o2o::o2o;

/// Three mutually exclusive payment strategies:
/// - `Online`: Card and/or direct debit
/// - `BankTransfer`: Bank transfer only
/// - `External`: No system payment collection
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PaymentMethodsConfig {
    /// Card and/or direct debit.
    Online {
        /// If None, inherits all online providers from invoicing entity.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        config: Option<OnlineMethodsConfig>,
    },

    BankTransfer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_id: Option<BankAccountId>,
    },

    External,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct OnlineMethodsConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<OnlineMethodConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_debit: Option<OnlineMethodConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OnlineMethodConfig {
    pub enabled: bool,
}

impl PaymentMethodsConfig {
    pub fn online() -> Self {
        Self::Online { config: None }
    }

    pub fn online_specific(card: bool, direct_debit: bool) -> Self {
        Self::Online {
            config: Some(OnlineMethodsConfig {
                card: Some(OnlineMethodConfig { enabled: card }),
                direct_debit: Some(OnlineMethodConfig {
                    enabled: direct_debit,
                }),
            }),
        }
    }

    pub fn bank_transfer() -> Self {
        Self::BankTransfer { account_id: None }
    }

    pub fn external() -> Self {
        Self::External
    }

    pub fn is_online(&self) -> bool {
        matches!(self, Self::Online { .. })
    }

    pub fn is_bank_transfer(&self) -> bool {
        matches!(self, Self::BankTransfer { .. })
    }

    pub fn is_external(&self) -> bool {
        matches!(self, Self::External)
    }

    /// For Online with no config (inherit), defaults to true. For non-Online, returns false.
    pub fn card_enabled(&self) -> bool {
        match self {
            Self::Online { config: None } => true,
            Self::Online { config: Some(c) } => c.card.as_ref().map(|m| m.enabled).unwrap_or(true),
            _ => false,
        }
    }

    /// For Online with no config (inherit), defaults to true. For non-Online, returns false.
    pub fn direct_debit_enabled(&self) -> bool {
        match self {
            Self::Online { config: None } => true,
            Self::Online { config: Some(c) } => {
                c.direct_debit.as_ref().map(|m| m.enabled).unwrap_or(true)
            }
            _ => false,
        }
    }

    pub fn bank_transfer_enabled(&self) -> bool {
        matches!(self, Self::BankTransfer { .. })
    }

    pub fn has_online_payment(&self) -> bool {
        self.is_online() && (self.card_enabled() || self.direct_debit_enabled())
    }
}

#[derive(Debug, Clone, o2o)]
#[from_owned(SubscriptionRow)]
pub struct CreatedSubscription {
    pub id: SubscriptionId,
    pub customer_id: CustomerId,
    pub billing_day_anchor: i16,
    pub tenant_id: TenantId,
    pub currency: String,
    /// Its trial's days, as recorded: filled once its trial fact is written.
    #[ghost({None})]
    pub trial_duration: Option<i32>,
    pub start_date: NaiveDate,
    pub end_date: Option<NaiveDate>,
    pub billing_start_date: Option<NaiveDate>,
    pub plan_version_id: PlanVersionId,
    pub created_at: NaiveDateTime,
    pub net_terms: i32,
    pub invoice_memo: Option<String>,
    pub activated_at: Option<NaiveDateTime>,
    pub mrr_cents: i64,
    #[from(~.into())]
    pub period: BillingPeriodEnum,
    pub pending_checkout: bool,
    #[ghost({None})]
    pub checkout_url: Option<String>,
    #[from(~.into())]
    pub status: SubscriptionStatusEnum,
    pub purchase_order: Option<String>,
    pub resource_id: Option<ResourceId>,
    /// `plan_sold_for_mismatch`, `metric_not_attributed`: accepted, worth telling the caller.
    #[ghost({Vec::new()})]
    pub warnings: Vec<String>,
    /// With `metric_not_attributed`: the codes of the metrics its resource never bills (§3.6).
    #[ghost({Vec::new()})]
    pub metrics_not_attributed: Vec<crate::usage_attribution::MetricCodes>,
}

#[derive(Debug, Clone)]
pub struct Subscription {
    pub id: SubscriptionId,
    pub customer_id: CustomerId,
    pub customer_alias: Option<String>,
    pub customer_name: String,
    /// The customer's zones, on whose days the subscription bills (ADR-0029).
    pub timezone_history: common_domain::timezone_history::TimezoneHistory,
    pub billing_day_anchor: u16,
    pub tenant_id: TenantId,
    pub currency: String,
    pub trial_duration: Option<u32>,
    pub start_date: NaiveDate,
    pub end_date: Option<NaiveDate>,
    pub billing_start_date: Option<NaiveDate>,
    pub plan_id: PlanId,
    pub plan_name: String,
    pub plan_description: Option<String>,
    pub plan_version_id: PlanVersionId,
    /// The plan option bought; none for a subscription older than options or whose option is gone.
    pub plan_option_id: Option<common_domain::ids::PlanOptionId>,
    pub version: u32,
    pub created_at: NaiveDateTime,
    pub net_terms: u32,
    pub invoice_memo: Option<String>,
    pub activated_at: Option<NaiveDateTime>,
    pub activation_condition: SubscriptionActivationCondition,
    pub mrr_cents: u64,
    pub period: BillingPeriodEnum,
    pub pending_checkout: bool,
    pub conn_meta: Option<ConnectionMeta>,
    pub invoicing_entity_id: InvoicingEntityId,
    pub current_period_start: NaiveDate,
    pub current_period_end: Option<NaiveDate>,
    pub cycle_index: Option<u32>,
    pub status: SubscriptionStatusEnum,
    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub purchase_order: Option<String>,
    // Error tracking fields
    pub error_count: i32,
    pub last_error: Option<String>,
    pub next_retry: Option<NaiveDateTime>,
    /// Why billing waits on the user (usage no rate prices), shown at once: no failure counted.
    pub billing_hold: Option<String>,
    // Quote to subscription linking
    pub quote_id: Option<QuoteId>,
    pub payment_methods_config: Option<PaymentMethodsConfig>,
    /// User-defined property values, keyed by definition `key`.
    pub custom_properties: serde_json::Value,
    /// When the subscription terminated. Immediate cancellation records the actual UTC instant;
    /// a date-effective cancel or natural completion records that date at midnight. The terminal
    /// period bills usage up to this instant (see `fetch_usage`). None while active.
    pub terminated_at: Option<NaiveDateTime>,
    /// The subscription's prices are quoted tax-included. Snapshotted from the plan version
    /// at creation, like `currency`: what was sold keeps reading the way it was sold, and
    /// everything billed under the subscription (add-ons, minimum, proration) follows it.
    pub tax_inclusive: bool,
    /// The tax rate those quoted prices carry, resolved once at creation. MRR is read off
    /// the fee amounts, so this is what takes the tax back out of it. `None` when the
    /// prices are net, or when the customer bears no tax at all.
    pub tax_inclusive_rate: Option<rust_decimal::Decimal>,
    /// The stored resource it is for, fixed once active; `None` for the whole customer.
    pub resource_id: Option<ResourceId>,
    /// How it was sold: SELF_SERVE, QUOTE, APP, API or IMPORT; `None` when unknown (ADR-0022 §4).
    pub sold_via: Option<String>,
    /// Its currency follows its customer's, not fixed by it: it bills nothing (ADR-0028).
    pub currency_provisional: bool,
}

pub enum CyclePosition {
    Start,
    End,
}

/// Billing failures in a row past which a failure shows in the API and alerts.
pub const BILLING_FAILURES_SHOWN: i32 = 5;

/// The subscription's billing failures in a row once they reach the alert's threshold, else 0.
fn shown_failures(row: &SubscriptionRow) -> i32 {
    if row.billing_failures >= BILLING_FAILURES_SHOWN {
        row.billing_failures
    } else {
        0
    }
}

impl TryFrom<SubscriptionForDisplayRow> for Subscription {
    type Error = StoreErrorReport;

    fn try_from(val: SubscriptionForDisplayRow) -> Result<Self, Self::Error> {
        let failures = shown_failures(&val.subscription);
        let timezone_history = val.timezone_history()?;
        let period: BillingPeriodEnum = val.subscription.period.into();
        // Whole periods since billing started: what the invoice code reads as its cycle.
        let cycle_index = val.subscription.billing_start_date.map(|billing_start| {
            crate::utils::periods::calculate_elapsed_cycles(
                billing_start,
                val.subscription.current_period_start,
                &period,
                u32::from(val.subscription.billing_day_anchor.unsigned_abs()),
            )
        });
        Ok(Subscription {
            id: val.subscription.id,
            customer_id: val.subscription.customer_id,
            customer_name: val.customer_name,
            timezone_history,
            customer_alias: val.customer_alias,
            invoicing_entity_id: val.invoicing_entity_id,
            billing_day_anchor: val.subscription.billing_day_anchor as u16,
            tenant_id: val.subscription.tenant_id,
            currency: val.subscription.currency,
            trial_duration: val
                .trial_from
                .zip(val.trial_until)
                .and_then(|(from, until)| u32::try_from((until - from).num_days()).ok()),
            billing_start_date: val.subscription.billing_start_date,
            end_date: val.subscription.end_date,
            start_date: val.subscription.start_date,
            plan_id: val.plan_id,
            plan_name: val.plan_name,
            plan_description: val.plan_description,
            plan_version_id: val.subscription.plan_version_id,
            plan_option_id: val.subscription.plan_option_id,
            version: val.version as u32,
            created_at: val.subscription.created_at,
            net_terms: val.subscription.net_terms as u32,
            invoice_memo: val.subscription.invoice_memo,
            activated_at: val.subscription.activated_at,
            mrr_cents: val.subscription.mrr_cents as u64,
            period,
            pending_checkout: val.subscription.pending_checkout,
            activation_condition: val.subscription.activation_condition.into(),
            current_period_start: val.subscription.current_period_start,
            current_period_end: val.subscription.current_period_end,
            conn_meta: val
                .subscription
                .conn_meta
                .map(TryInto::try_into)
                .transpose()?,
            cycle_index,
            status: val.subscription.status.into(),
            charge_automatically: val.subscription.charge_automatically,
            auto_advance_invoices: val.subscription.auto_advance_invoices,
            purchase_order: val.subscription.purchase_order,
            // A billing failure shows once it repeats: the first ones retry within the hour.
            error_count: failures,
            last_error: (failures > 0)
                .then(|| val.subscription.billing_last_error.clone())
                .flatten(),
            next_retry: (failures > 0)
                .then_some(val.subscription.billing_retry_at)
                .flatten()
                .map(|at| at.naive_utc()),
            billing_hold: (val.subscription.billing_failures == 0)
                .then_some(val.subscription.billing_last_error)
                .flatten(),
            quote_id: val.subscription.quote_id,
            payment_methods_config: val
                .subscription
                .payment_methods_config
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| {
                    crate::errors::StoreError::SerdeError(
                        format!("Failed to parse payment_methods_config: {}", e),
                        e,
                    )
                })?,
            custom_properties: val.subscription.custom_properties,
            terminated_at: val.subscription.terminated_at,
            tax_inclusive: val.subscription.tax_inclusive,
            tax_inclusive_rate: val.subscription.tax_inclusive_rate,
            resource_id: val.subscription.resource_id,
            sold_via: val.subscription.sold_via.clone(),
            currency_provisional: val.subscription.currency_provisional,
        })
    }
}

// activated = paid or considered as paid. If not activated, then the trial fallback applies
#[derive(Debug, Clone)]
pub struct SubscriptionNew {
    pub customer_id: CustomerId,
    pub plan_version_id: PlanVersionId,

    pub net_terms: Option<u32>, // 0 = due on issue, null = default to plan.net_terms TODO overrides
    pub invoice_memo: Option<String>,

    // when the subscription associated benefits should run from, trial included. Can be in the past (will be billed accordingly, for any past period)
    pub start_date: NaiveDate, // contract_start_date
    pub end_date: Option<NaiveDate>,

    // when the subscription should be billed from. Defaults to start_date + possible free trial period
    pub billing_start_date: Option<NaiveDate>,

    pub activation_condition: SubscriptionActivationCondition,

    /// The offer asked for, resolved once at creation with the trial (`offers::resolve_tx`,
    /// R-170): its grants, and the trial when `trial` asks the offer's.
    pub offer: crate::offers::OfferRequest,
    /// The trial asked for, resolved once at creation (`trials::resolve_trial_tx`, R-153).
    pub trial: crate::trials::TrialRequest,

    // if None, defaults to billing_start_date.day
    pub billing_day_anchor: Option<u16>,

    pub payment_methods_config: Option<PaymentMethodsConfig>,

    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub purchase_order: Option<String>,
    pub backdate_invoices: bool,
    /// When true, prevents checkout session creation even with OnCheckout activation.
    /// Used when creating subscriptions from checkout completion (SelfServe flow).
    pub skip_checkout_session: bool,
    /// When true with a past start_date, skip creating invoices for past cycles.
    /// Used for migrations where past billing was handled externally.
    pub skip_past_invoices: bool,
    /// JSON object of custom property values. Null means "not managed" (validation is skipped and
    /// the row falls back to an empty object); validated against tenant definitions at insert time.
    pub custom_properties: serde_json::Value,
    /// The integrator's own id, unique per tenant: written with the row, so a taken one fails
    /// the insert (`StoreError::DuplicateValue`).
    pub external_id: Option<String>,
    /// A stored resource of the customer; `None` for the whole customer.
    pub resource_id: Option<ResourceId>,
}

pub struct SubscriptionNewEnriched<'a> {
    pub subscription: &'a SubscriptionNew,
    pub subscription_id: SubscriptionId,
    pub tenant_id: TenantId,
    pub period: BillingPeriodEnum,
    pub plan: &'a PlanForSubscription,
    pub payment_setup_result: &'a PaymentSetupResult,
    pub billing_day_anchor: u16,
    pub billing_start_date: NaiveDate,
    pub status: SubscriptionStatusEnum,
    pub current_period_start: NaiveDate,
    pub current_period_end: Option<NaiveDate>,
    pub activated_at: Option<NaiveDateTime>,
    pub net_terms: u32,
    pub quote_id: Option<QuoteId>,
    /// Set to now() when skip_past_invoices is true, to track migrated subscriptions
    pub imported_at: Option<NaiveDateTime>,
    /// The tax the plan's quoted prices carry, resolved against this customer in the
    /// context-gathering step. `None` for a tax-exclusive plan or an untaxed customer.
    pub tax_inclusive_rate: Option<rust_decimal::Decimal>,
    /// The customer's, else a provisional one (`currency_provisional`).
    pub currency: &'a str,
    pub currency_provisional: bool,
    /// The option bought, of the plan version.
    pub plan_option_id: Option<common_domain::ids::PlanOptionId>,
}

impl SubscriptionNewEnriched<'_> {
    /// `calendar` is the customer's.
    pub fn map_to_row(
        &self,
        timezone_history: &common_domain::timezone_history::TimezoneHistory,
    ) -> Result<SubscriptionRowNew, StoreError> {
        let sub = &self.subscription;

        // pending_checkout controls billing logic (is_completed check) - always true for OnCheckout
        // skip_checkout_session is handled separately in persist_subscriptions_internal
        let pending_checkout = match sub.activation_condition {
            SubscriptionActivationCondition::OnCheckout => self.payment_setup_result.checkout,
            _ => false,
        };

        let payment_methods_config = sub
            .payment_methods_config
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| {
                StoreError::SerdeError("Failed to serialize payment_methods_config".to_string(), e)
            })?;

        let created_at = common_clock::now().naive_utc();
        Ok(SubscriptionRowNew {
            id: self.subscription_id,
            customer_id: sub.customer_id,
            billing_day_anchor: self.billing_day_anchor as i16,
            tenant_id: self.tenant_id,
            currency: self.currency.to_owned(),
            billing_start_date: Some(self.billing_start_date),
            end_date: sub.end_date,
            plan_version_id: sub.plan_version_id,
            created_at,
            net_terms: self.net_terms as i32,
            invoice_memo: sub.invoice_memo.clone(),
            activated_at: self.activated_at,
            mrr_cents: 0,
            period: self.period.into(),
            start_date: sub.start_date,
            activation_condition: sub.activation_condition.clone().into(),
            pending_checkout,
            status: self.status.clone().into(),
            current_period_start: self.current_period_start,
            current_period_end: self.current_period_end,
            charge_automatically: sub.charge_automatically,
            auto_advance_invoices: sub.auto_advance_invoices,
            purchase_order: sub.purchase_order.clone(),
            quote_id: self.quote_id,
            backdate_invoices: sub.backdate_invoices,
            payment_methods_config,
            imported_at: self.imported_at,
            // Validated/normalized against tenant definitions in persist_subscriptions_internal;
            // a null bag (system/import flows) falls back to an empty object there.
            custom_properties: sub.custom_properties.clone(),
            tax_inclusive: self.plan.tax_inclusive,
            tax_inclusive_rate: self.tax_inclusive_rate,
            usage_filter_property: None,
            usage_filter_value: None,
            usage_filter_since: None,
            plan_option_id: self.plan_option_id,
            external_id: sub.external_id.clone(),
            resource_id: sub.resource_id,
            sold_via: if self.quote_id.is_some() {
                Some("QUOTE".to_string())
            } else if self.imported_at.is_some() {
                Some("IMPORT".to_string())
            } else if sub.skip_checkout_session {
                Some("SELF_SERVE".to_string())
            } else {
                None
            },
            currency_provisional: self.currency_provisional,
            usage_from: (sub.start_date == timezone_history.day_of(created_at.and_utc()))
                .then_some(created_at),
        })
    }
}

#[derive(Debug, Clone)]
pub struct CreateSubscription {
    pub subscription: SubscriptionNew,
    /// The currency it is sold in: its customer's (another refused), else for a customer without
    /// one the one asked, which an entry point may require (the app's, API v2's).
    pub currency: Option<String>,
    /// The plan option bought; none: the first sold in the subscription's currency, or the one
    /// whose cells bill the cadences `price_components` asks (as before options).
    pub option: Option<crate::plan_options::PlanOptionRef>,
    pub price_components: Option<CreateSubscriptionComponents>,
    pub add_ons: Option<CreateSubscriptionAddOns>,
    pub coupons: Option<CreateSubscriptionCoupons>,
    pub entitlements: Vec<EntitlementSpec>,
    /// Operator-set minimum override applied at creation. When present it replaces the plan
    /// snapshot with an `is_override = true` entry (preserved across later plan changes). The scope
    /// is unresolved here: inline new-product extras are referenced by name and resolved to their
    /// minted product ids in the persist transaction.
    pub minimum_override: Option<(i64, crate::plan_minimums::CreateMinimumScope)>,
    /// Drop the plan's minimum-commitment floor at creation: when `true` (and `minimum_override`
    /// is `None`), the plan snapshot is not applied, leaving the subscription with no floor.
    pub drop_minimum: bool,
    /// Phases at offsets from its billing start in place of its plan version's template; empty:
    /// none (R-193).
    pub phases: Option<Vec<crate::trial_offers::PlanPhaseTemplate>>,
    pub term: CreationTerm,
    /// Its own portal policy and changes over it; none: its plan's.
    pub portal: Option<crate::portal_policy::PortalAssignment>,
}

/// The contract term a subscription is created with (ADR-0022 §2).
#[derive(Debug, Clone, Default, PartialEq)]
pub enum CreationTerm {
    /// Its plan version's default term, if it has one.
    #[default]
    Plan,
    None,
    Own(crate::subscription_phases::QuoteTerm),
}

/// Components and add-ons are already processed (fees computed), so we skip plan-based processing.
#[derive(Debug, Clone)]
pub struct CreateSubscriptionFromQuote {
    pub subscription: SubscriptionNew,
    /// The quote's: its plan's, or its customer's for a plan billing nothing (ADR-0028).
    pub currency: String,
    /// The plan option the quote sold; none: the one whose cells hold its prices.
    pub option: Option<crate::plan_options::PlanOptionRef>,
    pub components: Vec<SubscriptionComponentNewInternal>,
    pub add_ons: Vec<SubscriptionAddOnNewInternal>,
    pub coupon_ids: Vec<CouponId>,
    pub quote_id: QuoteId,
    pub entitlements: Vec<crate::entitlements::EntitlementSpec>,
    /// The quote's minimum, replacing the plan's (see `CreateSubscription::minimum_override`).
    pub minimum_override: Option<(i64, crate::plan_minimums::CreateMinimumScope)>,
}

/// The subscription's trial, as its fact records it (I29).
#[derive(Debug, Clone)]
pub struct TrialConfig {
    pub duration_days: u32,
    pub is_free: bool,
    pub starts_on: chrono::NaiveDate,
    /// When it ended or ends, exclusive: its length after the billing start, an extension, or the
    /// plan change that ended it earlier. None in a checkout preview, priced from its start.
    pub ends_on: Option<chrono::NaiveDate>,
    pub trialing_plan_id: Option<PlanId>,
    pub trialing_plan_name: Option<String>,
    pub offer: Option<crate::trials::TrialOffer>,
    pub end_action: crate::trials::TrialEnd,
}

impl TrialConfig {
    /// A free trial whose offer asks no card at its start: a checkout may start it without one.
    pub fn starts_without_card(&self) -> bool {
        self.is_free
            && self
                .offer
                .as_ref()
                .is_some_and(|offer| !offer.card_required)
    }
}

#[derive(Debug, Clone)]
pub struct PendingScheduledEvent {
    pub id: common_domain::ids::ScheduledEventId,
    pub event_type: ScheduledEventTypeEnum,
    pub scheduled_date: NaiveDate,
    pub new_plan_name: Option<String>,
    pub new_plan_version_id: Option<PlanVersionId>,
    pub new_plan_id: Option<PlanId>,
    pub new_plan_version: Option<i32>,
    /// The option of `new_plan_version_id` it moves to, by alias, when the change records it.
    pub new_plan_option: Option<String>,
    pub cancel_reason: Option<String>,
    pub customer_initiated: bool,
    pub amendment_summary: Option<AmendmentSummary>,
    /// A change of the subscription's timeline (a phase, a dated item): edited there (I33).
    pub timeline: bool,
}

#[derive(Debug, Clone, Default)]
pub struct AmendmentSummary {
    pub added_component_names: Vec<String>,
    pub removed_component_names: Vec<String>,
    pub added_add_on_names: Vec<String>,
    pub removed_add_on_names: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SubscriptionDetails {
    pub subscription: Subscription,
    pub invoicing_entity: InvoicingEntity,
    pub customer: Customer,
    pub price_components: Vec<SubscriptionComponent>,
    pub add_ons: Vec<SubscriptionAddOn>,
    pub applied_coupons: Vec<AppliedCouponDetailed>,
    /// Scoped by `usage_scopes`, as are metrics loaded later for the subscription.
    pub metrics: Vec<BillableMetric>,
    pub usage_scopes: SubscriptionUsageScopes,
    pub trial_config: Option<TrialConfig>,
    pub pending_events: Vec<PendingScheduledEvent>,
    pub entitlements: Vec<Entitlement>,
    pub minimum: Option<crate::subscription_minimums::SubscriptionMinimum>,
    /// The plan option the subscription bought, when it still exists.
    pub plan_option: Option<crate::plan_options::PlanOption>,
    /// The priced rows whose price no longer resolves, shown at their stored fee: billing them
    /// refuses (`UnpricedFee`).
    pub unpriced_rows: Vec<uuid::Uuid>,
}

#[derive(Clone, Debug)]
pub struct SubscriptionPatch {
    pub id: SubscriptionId,
    pub charge_automatically: Option<bool>,
    pub auto_advance_invoices: Option<bool>,
    pub net_terms: Option<u32>,
    pub invoice_memo: Option<Option<String>>,
    pub purchase_order: Option<Option<String>>,
    /// None = no change, Some(None) = reset to inherit, Some(Some(config)) = set config
    pub payment_methods_config: Option<Option<PaymentMethodsConfig>>,
    /// Raw provided delta (validated & merged by the store in-tx). `None` leaves properties as-is.
    pub custom_properties: Option<serde_json::Value>,
    /// None = no change; only before the subscription is active.
    pub resource_id: Option<Option<ResourceId>>,
}

/// What API v2's PATCH changes of a subscription, written together or not at all: its end date
/// (R-140), its patch, its external id, its entitlement overrides. `None` leaves a part
/// unchanged; `Some(None)` clears it.
#[derive(Clone, Debug)]
pub struct SubscriptionUpdate {
    pub end_date: Option<Option<chrono::NaiveDate>>,
    /// Written when it changes something (`SubscriptionPatch::id` is the subscription's).
    pub patch: Option<SubscriptionPatch>,
    /// Checked free under the transaction: one another subscription holds is a duplicate.
    pub external_id: Option<Option<String>>,
    /// The subscription's own entitlement rows, written whole.
    pub entitlement_overrides: Option<Vec<EntitlementSpec>>,
}

/// Attached to the refusal of a `SubscriptionUpdate`: the part it refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscriptionUpdatePart {
    EndDate,
    ExternalId,
    EntitlementOverrides,
}

golden::golden!(PaymentMethodsConfig, {
    "online_inherit" => PaymentMethodsConfig::online(),
    "online_card_only" => PaymentMethodsConfig::online_specific(true, false),
    "bank_transfer" => PaymentMethodsConfig::bank_transfer(),
    "external" => PaymentMethodsConfig::external()
});

/// Net terms of a subscription or quote that names none: due on receipt when it sells credit,
/// so the credit is funded as soon as the card is charged; otherwise the plan's own terms.
pub fn default_net_terms(sells_credit: bool, plan_net_terms: u32) -> u32 {
    if sells_credit { 0 } else { plan_net_terms }
}

#[derive(Debug, Clone)]
pub struct PaymentSetupResult {
    pub checkout: bool,
}

impl PaymentSetupResult {
    pub fn external() -> Self {
        Self { checkout: false }
    }
}

impl SubscriptionDetails {
    /// Whether the subscription can accrue billable amounts in arrears — usage/metered or
    /// pure-arrears components/add-ons, or a minimum commitment. Such a subscription must be
    /// recomputed at finalization even when its current invoice lines are empty, because usage may
    /// have been imported since the draft was created; short-circuiting on empty lines would drop
    /// it. Advance-only subscriptions can safely reuse their stored lines.
    pub fn can_accrue_arrears(&self) -> bool {
        self.minimum.is_some()
            || self
                .price_components
                .iter()
                .any(|c| c.fee.is_pure_arrears() || c.fee.metric_id().is_some())
            || self
                .add_ons
                .iter()
                .any(|a| a.fee.is_pure_arrears() || a.fee.metric_id().is_some())
    }

    /// Without a trial, nothing it can ever bill: no priced fee, minimum or scheduled change.
    pub fn bills_nothing(&self) -> bool {
        self.trial_config.is_none()
            && self.minimum.is_none()
            && !self.price_components.iter().any(|c| c.fee.charges())
            && !self.add_ons.iter().any(|a| a.fee.charges())
            && !self
                .pending_events
                .iter()
                .any(|event| event.timeline || event.new_plan_version_id.is_some())
    }

    /// No minimum, and no fee or add-on that charges or includes credit: nothing runs on its
    /// billing cycle, whatever its trial or pending changes. Included credit counts here, unlike
    /// in [`Self::bills_nothing`]: it is minted per period (ADR-0028).
    pub fn cycle_bills_nothing(&self) -> bool {
        self.minimum.is_none()
            && !self
                .price_components
                .iter()
                .any(|c| c.fee.bills_on_its_cycle())
            && !self.add_ons.iter().any(|a| a.fee.bills_on_its_cycle())
    }

    /// Its checkout may start it without a payment method: free, or a trial asking no card.
    pub fn card_optional(&self) -> bool {
        self.bills_nothing()
            || self
                .trial_config
                .as_ref()
                .is_some_and(TrialConfig::starts_without_card)
    }

    pub fn calculate_cancellable_end_of_period_date(&self, now: NaiveDate) -> Option<NaiveDate> {
        // to calculate last billing period :
        // if there is a commitment, use that commitment (currently no commitment so let's ignore)
        // else, we take the longest period from the main components (rate/slots/capacity), as that's what the user has already paid
        // else, that mean we're arrear and it's monthly. TODO
        let period = self
            .price_components
            .iter()
            .filter(|c| c.is_standard())
            .map(|c| c.period)
            .max_by(|a, b| a.as_months().cmp(&b.as_months()))
            .and_then(|p| p.as_billing_period_opt())
            .unwrap_or(BillingPeriodEnum::Monthly);

        let periods = calculate_advance_period_range(
            now,
            u32::from(self.subscription.billing_day_anchor),
            false,
            &period,
        );

        Some(periods.end)
    }
}

#[cfg(test)]
mod default_net_terms_tests {
    use super::default_net_terms;
    use crate::SubscriptionFee;
    use crate::enums::BillingPeriodEnum;
    use crate::prices::Pricing;
    use crate::{Price, PriceComponent};
    use common_domain::ids::{BaseId, PriceComponentId, PriceId, ProductId, TenantId};
    use rust_decimal::Decimal;
    use rust_decimal_macros::dec;

    fn component(pricing: Pricing) -> PriceComponent {
        PriceComponent {
            id: PriceComponentId::new(),
            name: "c".to_owned(),
            fee_structure: None,
            product_id: None,
            prices: vec![Price {
                id: PriceId::new(),
                product_id: ProductId::new(),
                cadence: BillingPeriodEnum::Monthly,
                currency: "USD".to_owned(),
                pricing,
                tenant_id: TenantId::new(),
                created_at: chrono::NaiveDateTime::default(),
                archived_at: None,
                catalog: true,
                credit_unit: None,
            }],
            option_prices: vec![],
            legacy_pricing: None,
        }
    }

    fn credit(unit_price: Decimal) -> Pricing {
        Pricing::Credit {
            unit_price,
            quantity: 1,
            credit_amount: dec!(550),
            expiry: None,
            credit_unit_id: None,
            rollover: None,
            once: false,
            pays_for: Vec::new(),
        }
    }

    fn pack(rate: Decimal) -> SubscriptionFee {
        SubscriptionFee::Credit {
            rate,
            quantity: 1,
            credit_amount: dec!(550),
            expiry: None,
            credit_unit: None,
            rollover: None,
            once: false,
            pays_for: Vec::new(),
        }
    }

    #[test]
    fn selling_credit_is_due_on_receipt_otherwise_the_plan_terms_apply() {
        assert!(component(credit(dec!(500))).sells_credit());
        assert!(!component(credit(Decimal::ZERO)).sells_credit());
        assert!(pack(dec!(500)).sells_credit());
        assert!(!pack(Decimal::ZERO).sells_credit());
        assert_eq!(default_net_terms(true, 30), 0);
        assert_eq!(default_net_terms(false, 45), 45);
    }
}
