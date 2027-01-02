use chrono::{DateTime, Duration, NaiveDate, Utc};
use common_domain::ids::{
    BaseId, CheckoutSessionId, CouponId, CreditUnitPriceId, CustomerId, PlanVersionId, ResourceId,
    SubscriptionId, TenantId, WalletId,
};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::checkout_sessions::{CheckoutSessionRow, CheckoutSessionRowNew};
use diesel_models::enums::{CheckoutSessionStatusEnum, CheckoutTypeEnum};
use o2o::o2o;
use serde::{Deserialize, Serialize};

use crate::StoreResult;
use crate::credit::TopUpWalletQuote;
use crate::errors::StoreError;

use crate::subscription_add_ons::CreateSubscriptionAddOns;
use crate::subscription_components::CreateSubscriptionComponents;
use crate::subscriptions::{CreateSubscription, PaymentMethodsConfig, SubscriptionNew};
use crate::{CreateSubscriptionCoupon, CreateSubscriptionCoupons, SubscriptionActivationCondition};

#[derive(Debug, Clone, PartialEq, Eq, o2o)]
#[map_owned(CheckoutSessionStatusEnum)]
pub enum CheckoutSessionStatus {
    Created,
    AwaitingPayment,
    Completed,
    Expired,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, o2o)]
#[map_owned(CheckoutTypeEnum)]
pub enum CheckoutType {
    #[default]
    SelfServe,
    SubscriptionActivation,
    PlanChange,
    AddonPurchase,
    TopUp,
}

#[derive(Debug, Clone)]
pub struct CheckoutSession {
    pub id: CheckoutSessionId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub plan_version_id: Option<PlanVersionId>,
    /// The plan option bought, by alias; none: the plan's default in the customer's currency.
    pub option: Option<String>,

    // Basic subscription parameters
    pub billing_start_date: Option<NaiveDate>,
    /// The billing cycle a plan change applies: as its request names it, else as its payment was
    /// quoted; None before a payment when the request names none.
    pub billing_cycle: Option<crate::subscription_changes::BillingCycleAlignment>,
    pub billing_day_anchor: Option<i16>,
    pub net_terms: Option<i32>,
    /// The trial it asks, as it was sent (R-153).
    pub trial: crate::trials::TrialRequest,
    /// The offer it asks, as it was sent (R-170).
    pub offer: crate::offers::OfferRequest,
    /// The trial in days as v1 reads it: none the plan's, 0 none.
    pub trial_duration_days: Option<i32>,
    pub end_date: Option<NaiveDate>,

    // Billing options
    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub invoice_memo: Option<String>,
    pub purchase_order: Option<String>,

    // Payment configuration
    pub payment_methods_config: Option<PaymentMethodsConfig>,

    // Complex parameters
    pub components: Option<CreateSubscriptionComponents>,
    pub add_ons: Option<CreateSubscriptionAddOns>,

    // Coupons
    pub coupon_code: Option<String>,
    pub coupon_ids: Vec<CouponId>,

    // Session state
    pub status: CheckoutSessionStatus,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub subscription_id: Option<SubscriptionId>,
    pub metadata: Option<serde_json::Value>,
    pub checkout_type: CheckoutType,
    pub change_date: Option<NaiveDate>,
    pub success_url: Option<String>,
    pub cancel_url: Option<String>,
    /// The stored resource the subscription is for (§3.5).
    pub resource_id: Option<ResourceId>,
    /// On creation, what its subscription would be accepted with: `plan_sold_for_mismatch`,
    /// `metric_not_attributed`.
    pub warnings: Vec<String>,
    /// With `metric_not_attributed`: the codes of the metrics its resource would never bill.
    pub metrics_not_attributed: Vec<crate::usage_attribution::MetricCodes>,
    /// It stores a trial it cannot read: it creates no subscription, rather than another trial.
    pub trial_unreadable: bool,
}

impl CheckoutSession {
    pub fn subscription_plan_version_id(&self) -> crate::StoreResult<PlanVersionId> {
        self.plan_version_id.ok_or_else(|| {
            crate::errors::StoreError::InvalidArgument(
                "Top-up checkout has no subscription plan".into(),
            )
            .into()
        })
    }

    /// What a plan-change session moves to: its option of its plan version.
    pub fn plan_target(&self) -> crate::StoreResult<crate::subscription_changes::PlanTarget> {
        Ok(crate::subscription_changes::PlanTarget {
            version: self.subscription_plan_version_id()?,
            option: self.option_ref(),
            prices: Vec::new(),
            billing_cycle: self.billing_cycle.map(Into::into),
        })
    }

    /// The parameters a plan change checkout moves with: the levels its usage-levels charges land
    /// on, as the customer picked them.
    pub fn component_params(
        &self,
    ) -> Vec<crate::subscription_components::ComponentParameterization> {
        self.components
            .as_ref()
            .map(|c| c.parameterized_components.clone())
            .unwrap_or_default()
    }

    /// The option bought, as subscription creation and plan changes name it.
    pub fn option_ref(&self) -> Option<crate::plan_options::PlanOptionRef> {
        self.option
            .clone()
            .map(crate::plan_options::PlanOptionRef::Alias)
    }

    pub fn is_expired(&self) -> bool {
        self.status == CheckoutSessionStatus::Expired
            || self.expires_at.is_some_and(|exp| common_clock::now() > exp)
    }

    pub fn is_completed(&self) -> bool {
        self.status == CheckoutSessionStatus::Completed
    }

    pub fn can_complete(&self) -> bool {
        // Allow completion from Created (first attempt) or AwaitingPayment (retry after failed payment)
        (self.status == CheckoutSessionStatus::Created
            || self.status == CheckoutSessionStatus::AwaitingPayment)
            && !self.is_expired()
    }

    /// The trial the subscription it creates asks for (R-153).
    pub fn trial_request(&self) -> crate::trials::TrialRequest {
        self.trial.clone()
    }

    /// The offer the subscription it creates asks for (R-170).
    pub fn offer_request(&self) -> crate::offers::OfferRequest {
        self.offer.clone()
    }

    /// Refused when it stores a trial it cannot read: checked before anything is charged.
    pub fn ensure_trial_readable(&self) -> crate::StoreResult<()> {
        if self.trial_unreadable {
            return Err(error_stack::Report::new(
                crate::errors::StoreError::InvalidArgument(format!(
                    "Checkout session {} stores a trial it cannot read: create a new session",
                    self.id
                )),
            ));
        }
        Ok(())
    }

    /// The day the subscription it creates starts when paid on `today`: a start passed while the
    /// session stayed open moves to `today`, so a checkout never bills periods behind it.
    pub fn start_on(&self, today: NaiveDate) -> NaiveDate {
        self.billing_start_date
            .map_or(today, |start| start.max(today))
    }

    pub fn to_subscription_new(
        &self,
        start_date: NaiveDate,
    ) -> crate::StoreResult<SubscriptionNew> {
        self.ensure_trial_readable()?;
        Ok(SubscriptionNew {
            customer_id: self.customer_id,
            plan_version_id: self.subscription_plan_version_id()?,
            net_terms: self.net_terms.map(|n| n as u32),
            invoice_memo: self.invoice_memo.clone(),
            start_date,
            end_date: self.end_date,
            billing_start_date: self.billing_start_date.map(|start| start.max(start_date)),
            // Use OnCheckout activation for proper period setup, but skip_checkout_session
            // prevents creating another checkout session (we're already completing one)
            activation_condition: SubscriptionActivationCondition::OnCheckout,
            offer: self.offer_request(),
            trial: self.trial_request(),
            billing_day_anchor: self.billing_day_anchor.map(|a| a as u16),
            payment_methods_config: self.payment_methods_config.clone(),
            auto_advance_invoices: self.auto_advance_invoices,
            charge_automatically: self.charge_automatically,
            purchase_order: self.purchase_order.clone(),
            backdate_invoices: false,
            skip_checkout_session: true,
            skip_past_invoices: false,
            resource_id: self.resource_id,
            custom_properties: serde_json::Value::Null,
            external_id: None,
        })
    }

    pub fn to_create_subscription(
        &self,
        start_date: NaiveDate,
        coupon_ids: Vec<CouponId>,
    ) -> crate::StoreResult<CreateSubscription> {
        let coupons = if coupon_ids.is_empty() {
            None
        } else {
            Some(CreateSubscriptionCoupons {
                coupons: coupon_ids
                    .into_iter()
                    .map(|coupon_id| CreateSubscriptionCoupon { coupon_id })
                    .collect(),
            })
        };

        Ok(CreateSubscription {
            currency: None,
            portal: None,
            subscription: self.to_subscription_new(start_date)?,
            option: self.option_ref(),
            price_components: self.components.clone(),
            add_ons: self.add_ons.clone(),
            coupons,
            entitlements: vec![],
            minimum_override: None,
            drop_minimum: false,
            phases: None,
            term: crate::subscriptions::CreationTerm::None,
        })
    }
}

impl From<CheckoutSessionRow> for CheckoutSession {
    fn from(row: CheckoutSessionRow) -> Self {
        let session_id = row.id;

        let components: Option<CreateSubscriptionComponents> = row.components.and_then(|v| {
            serde_json::from_value(v.clone()).map_err(|e| {
                log::error!(
                    "Failed to deserialize components for checkout session {}: {}. This may result in a subscription without the expected price components!",
                    session_id, e
                );
                e
            }).ok()
        });

        let add_ons: Option<CreateSubscriptionAddOns> = row.add_ons.and_then(|v| {
            serde_json::from_value(v.clone()).map_err(|e| {
                log::error!(
                    "Failed to deserialize add_ons for checkout session {}: {}. This may result in a subscription without the expected add-ons!",
                    session_id, e
                );
                e
            }).ok()
        });

        let payment_methods_config: Option<PaymentMethodsConfig> =
            row.payment_methods_config.and_then(|v| {
                serde_json::from_value(v.clone())
                    .map_err(|e| {
                        log::error!(
                        "Failed to deserialize payment_methods_config for checkout session {}: {}",
                        session_id, e
                    );
                        e
                    })
                    .ok()
            });

        let read = stored_trial(
            session_id,
            row.trial_request,
            row.trial_duration_days,
            row.trial_free,
            row.trial_offer_id,
        );
        let trial_unreadable = read.is_none();
        let (trial, trial_offer) = read.unwrap_or((crate::trials::TrialRequest::None, None));
        // A trial naming an offer, as sessions stored it before: that offer asked (R-170).
        let offer = match (
            crate::offers::OfferRequest::from_stored(session_id, row.offer_request),
            trial_offer,
        ) {
            (crate::offers::OfferRequest::Plan, Some(named)) => {
                crate::offers::OfferRequest::Offer(named)
            }
            (offer, _) => offer,
        };
        Self {
            id: row.id,
            tenant_id: row.tenant_id,
            customer_id: row.customer_id,
            plan_version_id: row.plan_version_id,
            option: row.plan_option,
            billing_start_date: row.billing_start_date,
            billing_cycle: row.billing_cycle.map(Into::into),
            billing_day_anchor: row.billing_day_anchor,
            net_terms: row.net_terms,
            trial,
            offer,
            trial_duration_days: row.trial_duration_days,
            end_date: row.end_date,
            auto_advance_invoices: row.auto_advance_invoices,
            charge_automatically: row.charge_automatically,
            invoice_memo: row.invoice_memo,
            purchase_order: row.purchase_order,
            payment_methods_config,
            components,
            add_ons,
            coupon_code: row.coupon_code,
            coupon_ids: row.coupon_ids.into_iter().flatten().collect(),
            status: row.status.into(),
            created_at: row.created_at,
            expires_at: row.expires_at,
            completed_at: row.completed_at,
            subscription_id: row.subscription_id,
            metadata: row.metadata,
            checkout_type: row.checkout_type.into(),
            change_date: row.change_date,
            success_url: row.success_url,
            cancel_url: row.cancel_url,
            resource_id: row.resource_id,
            warnings: Vec::new(),
            metrics_not_attributed: Vec::new(),
            trial_unreadable,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CreateCheckoutSession {
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub plan_version_id: PlanVersionId,
    /// The plan option bought, by alias, of those sold in the customer's currency.
    pub option: Option<String>,

    // Basic subscription parameters
    pub billing_start_date: Option<NaiveDate>,
    pub billing_day_anchor: Option<i16>,
    pub net_terms: Option<i32>,
    /// Days or an end date counted from the billing start, else today.
    pub trial: crate::trials::TrialRequest,
    /// The offer the subscription it creates is given (R-170).
    pub offer: crate::offers::OfferRequest,
    pub end_date: Option<NaiveDate>,

    // Billing options
    pub auto_advance_invoices: bool,
    pub charge_automatically: bool,
    pub invoice_memo: Option<String>,
    pub purchase_order: Option<String>,

    // Payment configuration
    pub payment_methods_config: Option<PaymentMethodsConfig>,

    // Complex parameters
    pub components: Option<CreateSubscriptionComponents>,
    pub add_ons: Option<CreateSubscriptionAddOns>,

    // Coupons
    pub coupon_code: Option<String>,
    pub coupon_ids: Vec<CouponId>,

    // Session options
    pub expires_in_hours: Option<u32>,
    pub metadata: Option<serde_json::Value>,
    pub checkout_type: CheckoutType,
    pub subscription_id: Option<SubscriptionId>,
    pub change_date: Option<NaiveDate>,
    /// On a plan change: the billing cycle its request names.
    pub billing_cycle: Option<crate::subscription_changes::BillingCycleAlignment>,
    pub success_url: Option<String>,
    pub cancel_url: Option<String>,
    /// The stored resource the subscription is for (§3.5).
    pub resource_id: Option<ResourceId>,
}

impl CreateCheckoutSession {
    /// `calendar` is the customer's: without a start date, the subscription starts on its today.
    pub fn try_into_row(
        self,
        timezone_history: &TimezoneHistory,
    ) -> Result<CheckoutSessionRowNew, crate::errors::StoreError> {
        // Checked: a term past what a date holds is refused, never a panic.
        let expires_at = self
            .expires_in_hours
            .map(|h| {
                Duration::try_hours(i64::from(h))
                    .and_then(|term| common_clock::now().checked_add_signed(term))
                    .ok_or_else(|| {
                        crate::errors::StoreError::InvalidArgument(
                            "a checkout session's expiry is too far ahead".to_owned(),
                        )
                    })
            })
            .transpose()?;

        let components = self
            .components
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| crate::errors::StoreError::SerdeError("components".to_string(), e))?;
        let add_ons = self
            .add_ons
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| crate::errors::StoreError::SerdeError("add_ons".to_string(), e))?;
        let payment_methods_config = self
            .payment_methods_config
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| {
                crate::errors::StoreError::SerdeError("payment_methods_config".to_string(), e)
            })?;

        let trial_duration_days = trial_days(
            &self.trial,
            self.billing_start_date
                .unwrap_or_else(|| timezone_history.day_of(common_clock::now())),
        );
        let trial_request = StoredTrial::of(&self.trial)
            .map(serde_json::to_value)
            .transpose()
            .map_err(|e| crate::errors::StoreError::SerdeError("trial_request".to_string(), e))?;
        Ok(CheckoutSessionRowNew {
            id: CheckoutSessionId::new(),
            tenant_id: self.tenant_id,
            customer_id: self.customer_id,
            plan_version_id: Some(self.plan_version_id),
            plan_option: self.option,
            billing_start_date: self.billing_start_date,
            billing_day_anchor: self.billing_day_anchor,
            net_terms: self.net_terms,
            trial_duration_days,
            end_date: self.end_date,
            auto_advance_invoices: self.auto_advance_invoices,
            charge_automatically: self.charge_automatically,
            invoice_memo: self.invoice_memo,
            purchase_order: self.purchase_order,
            payment_methods_config,
            components,
            add_ons,
            coupon_code: self.coupon_code,
            coupon_ids: self.coupon_ids.into_iter().map(Some).collect(),
            expires_at,
            metadata: self.metadata,
            checkout_type: self.checkout_type.into(),
            subscription_id: self.subscription_id,
            change_date: self.change_date,
            success_url: self.success_url,
            cancel_url: self.cancel_url,
            resource_id: self.resource_id,
            trial_free: None,
            trial_offer_id: None,
            trial_request,
            offer_request: self.offer.stored(),
            billing_cycle: self.billing_cycle.map(Into::into),
        })
    }
}

/// The trial in days as v1 reads it: none the plan's, 0 none. The request itself is the stored
/// `trial_request`; freeness and offer are no longer written beside it.
fn trial_days(trial: &crate::trials::TrialRequest, billing_start: NaiveDate) -> Option<i32> {
    use crate::trials::{TrialLength, TrialRequest};
    match trial {
        TrialRequest::Default | TrialRequest::Plan => None,
        TrialRequest::None => Some(0),
        TrialRequest::Custom { length, .. } => {
            let days = match length {
                TrialLength::Days(days) => i64::from(*days),
                TrialLength::Until(until) => (*until - billing_start).num_days().max(0),
            };
            Some(i32::try_from(days).unwrap_or(i32::MAX))
        }
    }
}

/// A trial request as a session stores it, read back as it was sent; `Default` is stored as none.
/// `Offer` and `Custom.manual` are read only: sessions stored them before (R-170).
#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StoredTrial {
    Plan,
    None,
    Offer {
        offer: common_domain::ids::OfferId,
    },
    Custom {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        days: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until: Option<NaiveDate>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        free: Option<bool>,
        #[serde(default)]
        features_of: StoredFeaturesOf,
        #[serde(default, skip_serializing)]
        manual: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_end: Option<StoredTrialEnd>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        without_card: Option<StoredWithoutCard>,
    },
}

/// Whose features a custom trial gives.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StoredFeaturesOf {
    /// Its plan's trial's.
    #[default]
    PlanTrial,
    /// The subscription's own plan's.
    Own,
    Plan {
        plan: common_domain::ids::PlanId,
    },
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StoredTrialEnd {
    Convert,
    Cancel,
    Fallback {
        plan_version: PlanVersionId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        option: Option<String>,
    },
    Manual,
}

impl From<crate::trials::TrialEndAction> for StoredTrialEnd {
    fn from(action: crate::trials::TrialEndAction) -> Self {
        use crate::trials::TrialEndAction;
        match action {
            TrialEndAction::Convert => StoredTrialEnd::Convert,
            TrialEndAction::Cancel => StoredTrialEnd::Cancel,
            TrialEndAction::Fallback {
                plan_version_id,
                option,
            } => StoredTrialEnd::Fallback {
                plan_version: plan_version_id,
                option,
            },
            TrialEndAction::Manual => StoredTrialEnd::Manual,
        }
    }
}

impl From<StoredTrialEnd> for crate::trials::TrialEndAction {
    fn from(stored: StoredTrialEnd) -> Self {
        use crate::trials::TrialEndAction;
        match stored {
            StoredTrialEnd::Convert => TrialEndAction::Convert,
            StoredTrialEnd::Cancel => TrialEndAction::Cancel,
            StoredTrialEnd::Fallback {
                plan_version,
                option,
            } => TrialEndAction::Fallback {
                plan_version_id: plan_version,
                option,
            },
            StoredTrialEnd::Manual => TrialEndAction::Manual,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StoredWithoutCard {
    AwaitPayment,
    Cancel,
    Switch {
        plan_version: PlanVersionId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        option: Option<String>,
    },
    Convert,
}

impl From<crate::trials::TrialWithoutCard> for StoredWithoutCard {
    fn from(without_card: crate::trials::TrialWithoutCard) -> Self {
        use crate::trials::TrialWithoutCard;
        match without_card {
            TrialWithoutCard::AwaitPayment => StoredWithoutCard::AwaitPayment,
            TrialWithoutCard::Cancel => StoredWithoutCard::Cancel,
            TrialWithoutCard::Switch {
                plan_version_id,
                option,
            } => StoredWithoutCard::Switch {
                plan_version: plan_version_id,
                option,
            },
            TrialWithoutCard::Convert => StoredWithoutCard::Convert,
        }
    }
}

impl From<StoredWithoutCard> for crate::trials::TrialWithoutCard {
    fn from(stored: StoredWithoutCard) -> Self {
        use crate::trials::TrialWithoutCard;
        match stored {
            StoredWithoutCard::AwaitPayment => TrialWithoutCard::AwaitPayment,
            StoredWithoutCard::Cancel => TrialWithoutCard::Cancel,
            StoredWithoutCard::Switch {
                plan_version,
                option,
            } => TrialWithoutCard::Switch {
                plan_version_id: plan_version,
                option,
            },
            StoredWithoutCard::Convert => TrialWithoutCard::Convert,
        }
    }
}

impl StoredTrial {
    fn of(trial: &crate::trials::TrialRequest) -> Option<Self> {
        use crate::trials::{TrialLength, TrialRequest};
        Some(match trial {
            TrialRequest::Default => return None,
            TrialRequest::Plan => StoredTrial::Plan,
            TrialRequest::None => StoredTrial::None,
            TrialRequest::Custom {
                length,
                free,
                trial_plan,
                at_end,
                without_card,
            } => {
                let (days, until) = match length {
                    TrialLength::Days(days) => (Some(*days), None),
                    TrialLength::Until(until) => (None, Some(*until)),
                };
                StoredTrial::Custom {
                    days,
                    until,
                    free: *free,
                    features_of: match trial_plan {
                        None => StoredFeaturesOf::PlanTrial,
                        Some(None) => StoredFeaturesOf::Own,
                        Some(Some(plan)) => StoredFeaturesOf::Plan { plan: *plan },
                    },
                    manual: false,
                    at_end: at_end.clone().map(StoredTrialEnd::from),
                    without_card: without_card.clone().map(StoredWithoutCard::from),
                }
            }
        })
    }

    /// The request, and the offer a trial stored naming one names.
    fn request(
        self,
    ) -> Option<(
        crate::trials::TrialRequest,
        Option<common_domain::ids::OfferId>,
    )> {
        use crate::trials::{TrialEndAction, TrialLength, TrialRequest};
        Some(match self {
            StoredTrial::Plan => (TrialRequest::Plan, None),
            StoredTrial::None => (TrialRequest::None, None),
            StoredTrial::Offer { offer } => (TrialRequest::Default, Some(offer)),
            StoredTrial::Custom {
                days,
                until,
                free,
                features_of,
                manual,
                at_end,
                without_card,
            } => (
                TrialRequest::Custom {
                    length: match (days, until) {
                        (Some(days), None) => TrialLength::Days(days),
                        (None, Some(until)) => TrialLength::Until(until),
                        _ => return None,
                    },
                    free,
                    trial_plan: match features_of {
                        StoredFeaturesOf::PlanTrial => None,
                        StoredFeaturesOf::Own => Some(None),
                        StoredFeaturesOf::Plan { plan } => Some(Some(plan)),
                    },
                    at_end: at_end
                        .map(TrialEndAction::from)
                        .or(manual.then_some(TrialEndAction::Manual)),
                    without_card: without_card.map(Into::into),
                },
                None,
            ),
        })
    }
}

/// The trial a session asks, and the offer a trial stored naming one names: as stored, else (a
/// session created before) from its days, freeness and offer. None: it stores one it cannot read.
fn stored_trial(
    session_id: CheckoutSessionId,
    stored: Option<serde_json::Value>,
    days: Option<i32>,
    free: Option<bool>,
    offer: Option<common_domain::ids::OfferId>,
) -> Option<(
    crate::trials::TrialRequest,
    Option<common_domain::ids::OfferId>,
)> {
    use crate::trials::TrialRequest;
    if let Some(value) = stored {
        let read = serde_json::from_value::<StoredTrial>(value)
            .ok()
            .and_then(StoredTrial::request);
        if read.is_none() {
            log::error!(
                "Checkout session {session_id} stores a trial request it cannot read: it completes no subscription"
            );
        }
        return read;
    }
    Some(match offer {
        Some(offer) => (TrialRequest::Default, Some(offer)),
        None => (
            TrialRequest::from_days(days.map(|days| u32::try_from(days).unwrap_or(0)), free),
            None,
        ),
    })
}

#[derive(Debug, Clone)]
pub enum CheckoutCompletionResult {
    TopUpCompleted {
        transaction: crate::PaymentTransaction,
    },
    /// Checkout completed successfully - subscription and optionally invoice created
    Completed {
        subscription_id: SubscriptionId,
        transaction: Option<crate::PaymentTransaction>,
    },
    /// Payment is pending (async payment method like SEPA) - awaiting webhook confirmation
    /// No subscription or invoice created yet - will be created when payment settles
    AwaitingPayment {
        transaction: crate::PaymentTransaction,
        /// Set when the customer must complete 3DS/SCA (transient client secret).
        next_action: Option<crate::payment_transactions::PaymentNextAction>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopUpCheckout {
    pub wallet_id: WalletId,
    pub amount_minor: i64,
    pub currency: String,
    pub idempotency_key: String,
    /// Absolute expiry of the purchased credit, chosen before the hosted page is opened.
    #[serde(default)]
    pub expires_at: Option<chrono::DateTime<Utc>>,
    /// The months `expires_at` was resolved from, when asked relative: a retry asking them again
    /// reuses it, so it is the very same request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_months: Option<u32>,
    /// A credit unit wallet: the price the page shows, pinned so paying charges exactly it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit_sale: Option<CheckoutUnitSale>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckoutUnitSale {
    pub price_id: CreditUnitPriceId,
    /// Major units of `currency` per credit, as a decimal.
    pub unit_price: String,
    /// Sold at a price given for this purchase rather than the customer's or the list price.
    pub negotiated: bool,
    pub net_minor: i64,
    pub tax_minor: i64,
    pub charge_minor: i64,
}

impl TopUpCheckout {
    /// What the hosted page charges: the credit itself, or the price of a unit wallet's credits.
    pub fn charge_minor(&self) -> i64 {
        self.unit_sale
            .as_ref()
            .map_or(self.amount_minor, |sale| sale.charge_minor)
    }

    /// The charge before tax.
    pub fn net_minor(&self) -> i64 {
        self.unit_sale
            .as_ref()
            .map_or(self.amount_minor, |sale| sale.net_minor)
    }

    pub fn tax_minor(&self) -> i64 {
        self.unit_sale.as_ref().map_or(0, |sale| sale.tax_minor)
    }

    /// The price the page showed, which paying it must match.
    pub fn quote(&self) -> TopUpWalletQuote {
        TopUpWalletQuote {
            charge_minor: self.charge_minor(),
            currency: self.currency.clone(),
            net_minor: self.net_minor(),
            tax_minor: self.tax_minor(),
        }
    }

    pub fn negotiated_unit_price(&self) -> StoreResult<Option<rust_decimal::Decimal>> {
        self.unit_sale
            .as_ref()
            .filter(|sale| sale.negotiated)
            .map(|sale| {
                sale.unit_price.parse().map_err(|_| {
                    error_stack::Report::new(StoreError::FailedPrecondition(
                        "the top-up checkout price is malformed".into(),
                    ))
                })
            })
            .transpose()
    }

    /// Whether a request under the same key asks for this very top-up.
    pub fn same_request(
        &self,
        wallet_id: WalletId,
        amount_minor: i64,
        expires_at: Option<chrono::DateTime<Utc>>,
        unit_price: Option<rust_decimal::Decimal>,
    ) -> StoreResult<bool> {
        Ok(self.wallet_id == wallet_id
            && self.amount_minor == amount_minor
            && self.expires_at == expires_at
            && self.negotiated_unit_price()?.map(|price| price.normalize())
                == unit_price.map(|price| price.normalize()))
    }
}

impl CheckoutSession {
    pub fn top_up(&self) -> StoreResult<TopUpCheckout> {
        if self.checkout_type != CheckoutType::TopUp {
            return Err(error_stack::Report::new(StoreError::InvalidArgument(
                "expected a top-up checkout".into(),
            )));
        }
        serde_json::from_value(self.metadata.clone().unwrap_or_default())
            .map_err(|error| StoreError::SerdeError("top-up checkout".into(), error).into())
    }
}

#[cfg(test)]
mod tests {
    use super::{StoredTrial, stored_trial};
    use crate::trials::{TrialEndAction, TrialLength, TrialRequest, TrialWithoutCard};
    use common_domain::ids::{BaseId, CheckoutSessionId, OfferId, PlanVersionId};

    fn read_back(trial: &TrialRequest) -> (TrialRequest, Option<OfferId>) {
        let stored = StoredTrial::of(trial).map(|stored| serde_json::to_value(stored).unwrap());
        stored_trial(CheckoutSessionId::new(), stored, None, None, None).expect("readable")
    }

    #[test]
    fn a_stored_trial_of_its_own_reads_back_its_end_and_its_end_without_a_card() {
        let version = PlanVersionId::new();
        for (at_end, without_card) in [
            (None, None),
            (Some(TrialEndAction::Manual), Some(TrialWithoutCard::Cancel)),
            (
                Some(TrialEndAction::Cancel),
                Some(TrialWithoutCard::AwaitPayment),
            ),
            (
                Some(TrialEndAction::Fallback {
                    plan_version_id: version,
                    option: Some("annual".to_string()),
                }),
                Some(TrialWithoutCard::Switch {
                    plan_version_id: version,
                    option: None,
                }),
            ),
            (Some(TrialEndAction::Convert), None),
        ] {
            let trial = TrialRequest::Custom {
                length: TrialLength::Days(10),
                free: None,
                trial_plan: Some(None),
                at_end,
                without_card,
            };
            assert_eq!(read_back(&trial), (trial, None));
        }
    }

    #[test]
    fn a_trial_stored_naming_an_offer_reads_back_as_that_offer_asked() {
        let offer = OfferId::new();
        let stored = serde_json::json!({"type": "offer", "offer": offer});
        assert_eq!(
            stored_trial(CheckoutSessionId::new(), Some(stored), None, None, None),
            Some((TrialRequest::Default, Some(offer)))
        );
        assert_eq!(
            stored_trial(CheckoutSessionId::new(), None, None, None, Some(offer)),
            Some((TrialRequest::Default, Some(offer)))
        );
    }

    #[test]
    fn a_manual_trial_stored_before_reads_back_awaiting_a_decision() {
        let stored = serde_json::json!({"type": "custom", "days": 7, "manual": true});
        assert_eq!(
            stored_trial(CheckoutSessionId::new(), Some(stored), None, None, None),
            Some((
                TrialRequest::Custom {
                    length: TrialLength::Days(7),
                    free: None,
                    trial_plan: None,
                    at_end: Some(TrialEndAction::Manual),
                    without_card: None,
                },
                None
            ))
        );
    }

    #[test]
    fn a_trial_stored_unreadable_is_not_rebuilt_from_its_days() {
        let stored = serde_json::json!({"type": "custom"});
        assert_eq!(
            stored_trial(
                CheckoutSessionId::new(),
                Some(stored),
                Some(14),
                Some(true),
                None
            ),
            None
        );
        assert_eq!(
            stored_trial(
                CheckoutSessionId::new(),
                Some(serde_json::json!({"type": "a later kind"})),
                Some(14),
                None,
                None
            ),
            None
        );
    }
}
