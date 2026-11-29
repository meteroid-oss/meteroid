//! What trials read and write in v2 (ADR-0015 §3): a trial is a free period before billing, what
//! its end does (`at_end`), what a converting end does without a payment method
//! (`missing_payment_method`), and the estimates read beside it. Shared by offers, plans,
//! subscriptions, checkouts and pricing pages.
use crate::v2::Reader;
use crate::v2::charges::Cadence;
use crate::v2::ids;
use crate::v2::offers::{OfferRef, offer_ref};
use crate::v2::problem::Problem;
use crate::v2::refs::PlanRef;
use chrono::NaiveDate;
use common_domain::ids::{PlanId, PlanVersionId, TenantId};
use error_stack::Report;
use meteroid_store::domain::trials as domain;
use meteroid_store::domain::{PlanVersionFilter, SubscriptionDetails};
use meteroid_store::errors::StoreError;
use meteroid_store::repositories::CatalogCodesInterface;
use meteroid_store::repositories::plans::{PlansInterface, PlansInterfaceAuto};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub use meteroid_store::domain::trials::TRIAL_IS_FREE;

/// The longest trial an offer gives.
pub const MAX_OFFER_TRIAL_DAYS: u32 = domain::MAX_TRIAL_DAYS;

/// Whether sign-up, checkout and the pricing page ask for a payment method to start the trial:
/// `required` or `optional`. A subscription's activation decides for itself.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrialPaymentMethod {
    Required,
    Optional,
}

impl TrialPaymentMethod {
    pub fn of(card_required: bool) -> Self {
        if card_required {
            TrialPaymentMethod::Required
        } else {
            TrialPaymentMethod::Optional
        }
    }

    pub fn is_required(self) -> bool {
        self == TrialPaymentMethod::Required
    }
}

// ── What a trial's end does ─────────────────────────────────────────

/// The subscription goes on, billed from the trial's end.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct TrialConverts {}

/// Nothing is billed at the trial's end: its access goes on until the trial is ended
/// (`…/trial/end`), extended or the subscription cancelled.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct TrialAwaitsDecision {}

/// The subscription ends with the trial, nothing billed.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct TrialCancels {}

/// The subscription moves to `plan` at the trial's end.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct TrialSwitches {
    /// The plan switched to, at its version.
    pub plan: PlanRef,
}

/// The subscription moves to `plan` at the trial's end, as written.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TrialSwitchesInput {
    /// The plan, by code or id.
    pub plan: String,
    /// A published version's number; the active one when left out.
    #[serde(default)]
    pub version: Option<i32>,
}

/// What a trial's end does: `convert` billing starts; `decide` nothing is billed until the trial
/// is ended, extended or cancelled; `cancel` the subscription ends; `switch` it moves to a plan.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrialAtEnd {
    Convert(TrialConverts),
    Decide(TrialAwaitsDecision),
    Cancel(TrialCancels),
    Switch(TrialSwitches),
}

/// What a trial's end does, as written: `switch` names its plan.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrialAtEndInput {
    Convert(TrialConverts),
    Decide(TrialAwaitsDecision),
    Cancel(TrialCancels),
    Switch(TrialSwitchesInput),
}

impl TrialAtEnd {
    pub fn converts(&self) -> bool {
        matches!(self, TrialAtEnd::Convert(_))
    }
}

// ── What a converting end does without a payment method ─────────────

/// Its opening invoice is issued and it turns active once paid.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct AwaitPayment {}

/// It ends with the trial, nothing invoiced.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct CancelWithoutPaymentMethod {}

/// It moves to `plan`.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SwitchWithoutPaymentMethod {
    /// The plan switched to, at its version.
    pub plan: PlanRef,
}

/// It moves to `plan`, as written.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SwitchWithoutPaymentMethodInput {
    /// The plan, by code or id.
    pub plan: String,
    /// A published version's number; the active one when left out.
    #[serde(default)]
    pub version: Option<i32>,
}

/// What a converting trial's end does if the subscription is charged automatically and has no
/// payment method then: `await_payment`, `cancel`, `switch` or `convert`. A subscription paid by
/// invoice converts and is invoiced on its terms.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrialMissingPaymentMethod {
    AwaitPayment(AwaitPayment),
    Cancel(CancelWithoutPaymentMethod),
    Switch(SwitchWithoutPaymentMethod),
    Convert(ConvertWithoutPaymentMethod),
}

/// It converts as with a payment method, active with its opening invoice unpaid, as trials did
/// before `await_payment` existed: the trials running then and the plan trials moved to offers.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct ConvertWithoutPaymentMethod {}

/// What a converting trial's end does without a payment method, as written: `switch` names its
/// plan.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrialMissingPaymentMethodInput {
    AwaitPayment(AwaitPayment),
    Cancel(CancelWithoutPaymentMethod),
    Switch(SwitchWithoutPaymentMethodInput),
    Convert(ConvertWithoutPaymentMethod),
}

// ── A subscription's trial ──────────────────────────────────────────

/// Where a subscription's trial stands: `active` running; `converted` billing started;
/// `cancelled` the subscription ended with it; `switched` it moved plan; `awaiting_payment`
/// converted without a payment method, billing waiting for its opening invoice's payment;
/// `awaiting_decision` ended with nothing billed until it is decided.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrialStatus {
    Active,
    Converted,
    Cancelled,
    Switched,
    AwaitingPayment,
    AwaitingDecision,
}

impl From<domain::TrialStatus> for TrialStatus {
    fn from(status: domain::TrialStatus) -> Self {
        match status {
            domain::TrialStatus::Active => TrialStatus::Active,
            domain::TrialStatus::Converted => TrialStatus::Converted,
            domain::TrialStatus::Cancelled => TrialStatus::Cancelled,
            domain::TrialStatus::Switched => TrialStatus::Switched,
            domain::TrialStatus::AwaitingPayment => TrialStatus::AwaitingPayment,
            domain::TrialStatus::AwaitingDecision => TrialStatus::AwaitingDecision,
        }
    }
}

/// The status a trial's end left it in.
impl From<domain::TrialOutcome> for TrialStatus {
    fn from(outcome: domain::TrialOutcome) -> Self {
        match outcome {
            domain::TrialOutcome::Converted => TrialStatus::Converted,
            domain::TrialOutcome::Cancelled => TrialStatus::Cancelled,
            domain::TrialOutcome::Switched => TrialStatus::Switched,
            domain::TrialOutcome::AwaitingPayment => TrialStatus::AwaitingPayment,
            domain::TrialOutcome::AwaitingDecision => TrialStatus::AwaitingDecision,
        }
    }
}

/// What the trial's end is estimated to charge first: the opening invoice billed from its end,
/// with coupons and tax as they stand and before any usage. An estimate: usage, coupons and tax
/// may change it.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct FirstChargeEstimate {
    /// In minor units of `currency`.
    pub amount: i64,
    /// ISO 4217.
    pub currency: String,
    /// The day it is charged: the trial's end.
    pub date: NaiveDate,
}

/// What the subscription bills once its trial ends: its recurring fees per cadence, before
/// coupons, usage and tax.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[schema(example = json!({
    "currency": "EUR",
    "start_date": "2026-12-15",
    "recurring": [
        {"amount": 49000, "cadence": "annual"},
        {"amount": 4000, "cadence": "monthly"}
    ]
}))]
pub struct AfterTrial {
    /// ISO 4217.
    pub currency: String,
    /// The trial's end, when billing starts.
    pub start_date: NaiveDate,
    /// One per cadence, the subscription's own first; empty when only usage is billed.
    pub recurring: Vec<RecurringAmount>,
}

/// The recurring fees billed on one cadence.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecurringAmount {
    /// In minor units of the currency.
    pub amount: i64,
    /// How often it is billed.
    #[serde(rename = "cadence")]
    pub interval: Cadence,
}

impl From<domain::AfterTrial> for AfterTrial {
    fn from(after: domain::AfterTrial) -> Self {
        AfterTrial {
            currency: after.currency,
            start_date: after.starts_on,
            recurring: after
                .recurring
                .into_iter()
                .map(|entry| RecurringAmount {
                    amount: entry.amount,
                    interval: entry.period.into(),
                })
                .collect(),
        }
    }
}

// ── An offer's trial ────────────────────────────────────────────────

/// An offer's trial: a free period before billing, and what its end does.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct OfferTrial {
    /// Its length in days.
    #[schema(minimum = 1, maximum = 3650)]
    pub days: u32,
    pub payment_method: TrialPaymentMethod,
    pub at_end: TrialAtEnd,
    pub missing_payment_method: TrialMissingPaymentMethod,
    /// The plan whose entitlements it gives over the subscription's own (a reverse trial); null:
    /// the subscription's plan's.
    #[schema(required)]
    pub entitlements_from: Option<PlanRef>,
}

/// An offer's trial as written.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OfferTrialInput {
    #[schema(minimum = 1, maximum = 3650)]
    pub days: u32,
    /// `required` when left out.
    #[serde(default)]
    pub payment_method: Option<TrialPaymentMethod>,
    /// `convert` when left out.
    #[serde(default)]
    pub at_end: Option<TrialAtEndInput>,
    /// `await_payment` when left out.
    #[serde(default)]
    pub missing_payment_method: Option<TrialMissingPaymentMethodInput>,
    /// The plan whose entitlements it gives, by code or id; the subscription's plan's when left
    /// out.
    #[serde(default)]
    pub entitlements_from: Option<String>,
}

/// A merge patch of an offer's trial: a field left out is unchanged, `null` clears
/// `entitlements_from`. `days` is required to give a trial to an offer without one.
#[derive(Deserialize, ToSchema, Debug, Clone, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OfferTrialPatch {
    #[serde(default)]
    #[schema(minimum = 1, maximum = 3650)]
    pub days: Option<u32>,
    #[serde(default)]
    pub payment_method: Option<TrialPaymentMethod>,
    #[serde(default)]
    pub at_end: Option<TrialAtEndInput>,
    #[serde(default)]
    pub missing_payment_method: Option<TrialMissingPaymentMethodInput>,
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub entitlements_from: Option<Option<String>>,
}

impl From<OfferTrialInput> for OfferTrialPatch {
    fn from(input: OfferTrialInput) -> Self {
        OfferTrialPatch {
            days: Some(input.days),
            payment_method: input.payment_method,
            at_end: input.at_end,
            missing_payment_method: input.missing_payment_method,
            entitlements_from: input.entitlements_from.map(Some),
        }
    }
}

/// A merge patch's field sent: `Some(None)` for `null`; left out, it stays `None`.
fn present<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

/// An offer's trial as v2 reads it.
pub async fn offer_trial_out(
    reader: &impl Reader,
    tenant_id: TenantId,
    trial: &meteroid_store::domain::offers::OfferTrial,
) -> Result<OfferTrial, Problem> {
    let entitlements_from = match trial.trial_plan_id {
        Some(plan_id) => Some(plan_ref(reader, tenant_id, plan_id).await?),
        None => None,
    };
    Ok(OfferTrial {
        days: trial.days,
        payment_method: TrialPaymentMethod::of(trial.card_required),
        at_end: at_end_out(reader, tenant_id, &trial.end_action).await?,
        missing_payment_method: missing_payment_method_out(reader, tenant_id, &trial.without_card)
            .await?,
        entitlements_from,
    })
}

/// The trial `patch` makes of `current` (none for a new trial), checked at `pointer`; each
/// field left out is the current trial's, else its default.
pub async fn offer_trial_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    current: Option<&meteroid_store::domain::offers::OfferTrial>,
    patch: &OfferTrialPatch,
    pointer: &str,
) -> Result<meteroid_store::domain::offers::OfferTrial, Problem> {
    let days = patch
        .days
        .or(current.map(|trial| trial.days))
        .ok_or_else(|| {
            Problem::field(
                format!("{pointer}/days"),
                "required",
                "A trial lasts some days",
            )
        })?;
    if !(1..=MAX_OFFER_TRIAL_DAYS).contains(&days) {
        return Err(Problem::field(
            format!("{pointer}/days"),
            "invalid",
            format!("A trial lasts 1 to {MAX_OFFER_TRIAL_DAYS} days"),
        ));
    }
    let trial_plan_id = match &patch.entitlements_from {
        None => current.and_then(|trial| trial.trial_plan_id),
        Some(None) => None,
        Some(Some(raw)) => Some(
            plan_in(
                reader,
                tenant_id,
                raw,
                &format!("{pointer}/entitlements_from"),
            )
            .await?,
        ),
    };
    let end_action = match &patch.at_end {
        Some(at_end) => at_end_in(reader, tenant_id, at_end, &format!("{pointer}/at_end")).await?,
        None => current.map_or(domain::TrialEndAction::Convert, |trial| trial.end_action),
    };
    let without_card = match &patch.missing_payment_method {
        Some(input) => {
            missing_payment_method_in(
                reader,
                tenant_id,
                input,
                &format!("{pointer}/missing_payment_method"),
            )
            .await?
        }
        None => current.map_or(domain::TrialWithoutCard::AwaitPayment, |trial| {
            trial.without_card
        }),
    };
    Ok(meteroid_store::domain::offers::OfferTrial {
        days,
        free: true,
        trial_plan_id,
        card_required: match patch.payment_method {
            Some(method) => method.is_required(),
            None => current.is_none_or(|trial| trial.card_required),
        },
        end_action,
        without_card,
    })
}

// ── Plans named ─────────────────────────────────────────────────────

/// A plan version, named by its plan at its number.
pub async fn version_ref(
    reader: &impl Reader,
    tenant_id: TenantId,
    version_id: PlanVersionId,
) -> Result<PlanRef, Problem> {
    let plan = reader
        .store()
        .get_plan_by_version_id(version_id, tenant_id)
        .await?;
    Ok(PlanRef {
        id: plan.plan.id,
        code: plan.plan.code,
        version: plan.version.map(|version| version.version),
        option: None,
    })
}

/// A plan alone, by its code.
pub async fn plan_ref(
    reader: &impl Reader,
    tenant_id: TenantId,
    plan_id: PlanId,
) -> Result<PlanRef, Problem> {
    let code = reader
        .store()
        .plan_codes(tenant_id, &[plan_id])
        .await?
        .remove(&plan_id)
        .unwrap_or_else(|| plan_id.to_string());
    Ok(PlanRef {
        id: plan_id,
        code,
        version: None,
        option: None,
    })
}

/// The tenant's plan named by code or id, refused at `pointer` when it has none.
pub async fn plan_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
    pointer: &str,
) -> Result<PlanId, Problem> {
    let raw = raw.trim();
    let not_found = || Problem::field(pointer, "not_found", format!("plan {raw} not found"));
    match ids::parse_id::<PlanId>(raw) {
        Some(id) => reader
            .store()
            .plan_codes(tenant_id, &[id])
            .await?
            .contains_key(&id)
            .then_some(id)
            .ok_or_else(not_found),
        None => reader
            .store()
            .find_plan_id_by_code(tenant_id, raw)
            .await
            .map_err(|_| not_found()),
    }
}

/// The published version of a plan switched to: `version`'s number, else the active one.
async fn switch_version_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    plan: &str,
    version: Option<i32>,
    pointer: &str,
) -> Result<PlanVersionId, Problem> {
    let plan_id = plan_in(reader, tenant_id, plan, &format!("{pointer}/plan")).await?;
    let filter = match version {
        Some(number) => PlanVersionFilter::Version(number),
        None => PlanVersionFilter::Active,
    };
    let full = reader
        .store()
        .get_full_plan(plan_id, tenant_id, filter)
        .await
        .map_err(|_| {
            Problem::field(
                format!("{pointer}/version"),
                "not_found",
                "The plan has no such published version",
            )
        })?;
    Ok(full.version.id)
}

pub async fn at_end_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    input: &TrialAtEndInput,
    pointer: &str,
) -> Result<domain::TrialEndAction, Problem> {
    Ok(match input {
        TrialAtEndInput::Convert(_) => domain::TrialEndAction::Convert,
        TrialAtEndInput::Decide(_) => domain::TrialEndAction::Manual,
        TrialAtEndInput::Cancel(_) => domain::TrialEndAction::Cancel,
        TrialAtEndInput::Switch(switch) => domain::TrialEndAction::Fallback {
            plan_version_id: switch_version_in(
                reader,
                tenant_id,
                &switch.plan,
                switch.version,
                pointer,
            )
            .await?,
        },
    })
}

pub async fn at_end_out(
    reader: &impl Reader,
    tenant_id: TenantId,
    action: &domain::TrialEndAction,
) -> Result<TrialAtEnd, Problem> {
    Ok(match action {
        domain::TrialEndAction::Convert => TrialAtEnd::Convert(TrialConverts {}),
        domain::TrialEndAction::Manual => TrialAtEnd::Decide(TrialAwaitsDecision {}),
        domain::TrialEndAction::Cancel => TrialAtEnd::Cancel(TrialCancels {}),
        domain::TrialEndAction::Fallback { plan_version_id } => TrialAtEnd::Switch(TrialSwitches {
            plan: version_ref(reader, tenant_id, *plan_version_id).await?,
        }),
    })
}

pub async fn missing_payment_method_in(
    reader: &impl Reader,
    tenant_id: TenantId,
    input: &TrialMissingPaymentMethodInput,
    pointer: &str,
) -> Result<domain::TrialWithoutCard, Problem> {
    Ok(match input {
        TrialMissingPaymentMethodInput::AwaitPayment(_) => domain::TrialWithoutCard::AwaitPayment,
        TrialMissingPaymentMethodInput::Cancel(_) => domain::TrialWithoutCard::Cancel,
        TrialMissingPaymentMethodInput::Convert(_) => domain::TrialWithoutCard::Convert,
        TrialMissingPaymentMethodInput::Switch(switch) => domain::TrialWithoutCard::Switch {
            plan_version_id: switch_version_in(
                reader,
                tenant_id,
                &switch.plan,
                switch.version,
                pointer,
            )
            .await?,
        },
    })
}

pub async fn missing_payment_method_out(
    reader: &impl Reader,
    tenant_id: TenantId,
    without_card: &domain::TrialWithoutCard,
) -> Result<TrialMissingPaymentMethod, Problem> {
    Ok(match without_card {
        domain::TrialWithoutCard::AwaitPayment => {
            TrialMissingPaymentMethod::AwaitPayment(AwaitPayment {})
        }
        domain::TrialWithoutCard::Cancel => {
            TrialMissingPaymentMethod::Cancel(CancelWithoutPaymentMethod {})
        }
        domain::TrialWithoutCard::Switch { plan_version_id } => {
            TrialMissingPaymentMethod::Switch(SwitchWithoutPaymentMethod {
                plan: version_ref(reader, tenant_id, *plan_version_id).await?,
            })
        }
        domain::TrialWithoutCard::Convert => {
            TrialMissingPaymentMethod::Convert(ConvertWithoutPaymentMethod {})
        }
    })
}

/// A store refusal of the trial asked at `pointer`, at it; none for another refusal (an offer's
/// answers at its own pointer, `Problem::refused`).
pub fn trial_refusal(error: &Report<StoreError>, pointer: &str) -> Option<Problem> {
    use meteroid_store::errors::TrialRefusal;
    Some(match TrialRefusal::of(error)? {
        TrialRefusal::Billed => Problem::field(pointer, "invalid", TRIAL_IS_FREE),
        TrialRefusal::AlreadyHad => Problem::field(
            pointer,
            "already_redeemed",
            "The customer already had this trial",
        ),
    })
}

/// A trial of its own ending on `until` checked against its billing start, at `pointer`.
pub fn check_until(
    until: NaiveDate,
    billing_start: NaiveDate,
    pointer: &str,
) -> Result<(), Problem> {
    let days = (until - billing_start).num_days();
    if days <= 0 {
        return Err(Problem::field(
            pointer,
            "invalid",
            format!("A trial ends after its start, {billing_start}"),
        ));
    }
    if days > i64::from(domain::MAX_TRIAL_DAYS) {
        return Err(Problem::field(
            pointer,
            "invalid",
            format!("A trial lasts {} days at most", domain::MAX_TRIAL_DAYS),
        ));
    }
    Ok(())
}

// ── A subscription's recorded trial ─────────────────────────────────

/// A subscription's trial as its fact records it, with the offer it came from.
pub struct RecordedTrial {
    pub trial: domain::SubscriptionTrial,
    pub offer: Option<domain::TrialOffer>,
}

pub async fn recorded_trial(
    reader: &impl Reader,
    tenant_id: TenantId,
    details: &SubscriptionDetails,
) -> Result<Option<RecordedTrial>, Problem> {
    Ok(reader
        .services()
        .subscription_trial(tenant_id, details.subscription.id)
        .await?
        .map(|(trial, offer)| RecordedTrial { trial, offer }))
}

impl RecordedTrial {
    pub fn status(&self) -> TrialStatus {
        self.trial.status().into()
    }

    /// Its length in days, from its first day to its end.
    pub fn days(&self) -> u32 {
        u32::try_from((self.trial.until - self.trial.from).num_days()).unwrap_or(0)
    }

    /// Billing starts on its end for a free trial, on its start for one recorded billed.
    pub fn billing_starts_on(&self) -> NaiveDate {
        if self.trial.free {
            self.trial.until
        } else {
            self.trial.from
        }
    }

    /// The offer it came from; none for a trial of its own.
    pub fn offer_ref(&self) -> Option<OfferRef> {
        self.offer
            .as_ref()
            .map(|offer| offer_ref(offer.id, offer.code.clone(), offer.name.clone()))
    }

    /// Its end action as recorded, the plan of a switch read from its scheduled switch, else its
    /// offer's.
    pub fn end_action(&self, details: &SubscriptionDetails) -> domain::TrialEndAction {
        match self.trial.end_action {
            domain::TrialEnd::Convert => domain::TrialEndAction::Convert,
            domain::TrialEnd::Manual => domain::TrialEndAction::Manual,
            domain::TrialEnd::Cancel => domain::TrialEndAction::Cancel,
            domain::TrialEnd::Fallback => {
                let scheduled = details
                    .pending_events
                    .iter()
                    .filter(|event| event.scheduled_date == self.trial.until)
                    .find_map(|event| event.new_plan_version_id);
                let offered = self
                    .offer
                    .as_ref()
                    .and_then(|offer| match offer.end_action {
                        domain::TrialEndAction::Fallback { plan_version_id } => {
                            Some(plan_version_id)
                        }
                        _ => None,
                    });
                match scheduled.or(offered) {
                    Some(plan_version_id) => domain::TrialEndAction::Fallback { plan_version_id },
                    None => domain::TrialEndAction::Convert,
                }
            }
        }
    }

    pub fn without_card(&self) -> domain::TrialWithoutCard {
        self.trial.without_card
    }
}

/// Whether the subscription resolves a payment method it is charged or invoiced with.
pub async fn has_payment_method(
    reader: &impl Reader,
    tenant_id: TenantId,
    details: &SubscriptionDetails,
) -> Result<bool, Problem> {
    use meteroid_store::domain::customer_payment_methods::ResolvedPaymentMethod;
    use meteroid_store::repositories::customer_payment_methods::CustomerPaymentMethodsInterface;
    let resolved = reader
        .store()
        .resolve_payment_method_for_subscription(tenant_id, details.subscription.id)
        .await?;
    Ok(!matches!(resolved, ResolvedPaymentMethod::NotConfigured))
}

/// The opening invoice of `details` billed from `on`, as the checkout prices a new subscription.
pub async fn opening_invoice(
    reader: &impl Reader,
    details: &SubscriptionDetails,
    on: NaiveDate,
) -> Result<meteroid_store::services::invoice_lines::invoice_lines::ComputedInvoiceContent, Problem>
{
    let mut from = details.clone();
    from.subscription.billing_start_date = Some(on);
    Ok(reader
        .services()
        .compute_new_subscription_invoice(&from)
        .await?)
}

/// What a running converting trial's end is estimated to charge; none when it cannot be priced.
pub async fn first_charge_estimate(
    reader: &impl Reader,
    details: &SubscriptionDetails,
    on: NaiveDate,
) -> Option<FirstChargeEstimate> {
    match opening_invoice(reader, details, on).await {
        Ok(content) => Some(FirstChargeEstimate {
            amount: content.total,
            currency: details.subscription.currency.clone(),
            date: on,
        }),
        Err(problem) => {
            log::warn!(
                "The first charge of subscription {}'s trial is not estimated: {problem:?}",
                details.subscription.id
            );
            None
        }
    }
}

/// What a self-serve checkout's subscription bills each period after its trial; none without a
/// trial or when it cannot be priced.
pub async fn after_trial_of_session(
    reader: &impl Reader,
    tenant_id: TenantId,
    session: &meteroid_store::domain::checkout_sessions::CheckoutSession,
) -> Option<AfterTrial> {
    let details = match reader
        .services()
        .build_preview_subscription_details(session, tenant_id, None)
        .await
    {
        Ok(details) => details,
        Err(error) => {
            log::warn!(
                "Checkout session {} is not priced after its trial: {error:?}",
                session.id
            );
            return None;
        }
    };
    match reader.services().after_trial(&details).await {
        Ok(after) => after.map(AfterTrial::from),
        Err(error) => {
            log::warn!(
                "Checkout session {} is not priced after its trial: {error:?}",
                session.id
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_end_action_reads_with_the_release_names() {
        for (written, decide) in [
            (json!({"type": "convert"}), false),
            (json!({"type": "decide"}), true),
            (json!({"type": "cancel"}), false),
            (
                json!({"type": "switch", "plan": "scale", "version": 2}),
                false,
            ),
        ] {
            let input: TrialAtEndInput = serde_json::from_value(written.clone()).unwrap();
            assert_eq!(
                matches!(input, TrialAtEndInput::Decide(_)),
                decide,
                "{written}"
            );
        }
        for refused in [
            json!({"type": "manual"}),
            json!({"type": "switch"}),
            json!({"type": "convert", "plan": "scale"}),
        ] {
            assert!(
                serde_json::from_value::<TrialAtEndInput>(refused.clone()).is_err(),
                "{refused}"
            );
        }
        assert_eq!(
            serde_json::to_value(TrialAtEnd::Decide(TrialAwaitsDecision {})).unwrap(),
            json!({"type": "decide"})
        );
    }

    #[test]
    fn a_missing_payment_method_reads_as_written() {
        let input: TrialMissingPaymentMethodInput =
            serde_json::from_value(json!({"type": "await_payment"})).unwrap();
        assert_eq!(
            input,
            TrialMissingPaymentMethodInput::AwaitPayment(AwaitPayment {})
        );
        assert!(
            serde_json::from_value::<TrialMissingPaymentMethodInput>(
                json!({"type": "switch", "plan": "free"})
            )
            .is_ok()
        );
        assert_eq!(
            serde_json::from_value::<TrialMissingPaymentMethodInput>(json!({"type": "convert"}))
                .unwrap(),
            TrialMissingPaymentMethodInput::Convert(ConvertWithoutPaymentMethod {})
        );
        assert_eq!(
            serde_json::to_value(TrialMissingPaymentMethod::Cancel(
                CancelWithoutPaymentMethod {}
            ))
            .unwrap(),
            json!({"type": "cancel"})
        );
    }

    #[test]
    fn an_offer_trial_patch_tells_null_from_left_out() {
        let cleared: OfferTrialPatch =
            serde_json::from_value(json!({"entitlements_from": null})).unwrap();
        assert_eq!(cleared.entitlements_from, Some(None));
        let kept: OfferTrialPatch = serde_json::from_value(json!({"days": 7})).unwrap();
        assert_eq!(kept.entitlements_from, None);
        let input: OfferTrialInput = serde_json::from_value(
            json!({"days": 14, "payment_method": "optional", "entitlements_from": "scale"}),
        )
        .unwrap();
        let patch = OfferTrialPatch::from(input);
        assert_eq!(patch.days, Some(14));
        assert_eq!(patch.entitlements_from, Some(Some("scale".to_owned())));
        assert!(
            serde_json::from_value::<OfferTrialInput>(json!({"days": 14, "card": "required"}))
                .is_err()
        );
    }

    #[test]
    fn a_trial_status_reads_its_outcome() {
        assert_eq!(
            TrialStatus::from(domain::TrialOutcome::AwaitingDecision),
            TrialStatus::AwaitingDecision
        );
        assert_eq!(
            serde_json::to_value(TrialStatus::AwaitingPayment).unwrap(),
            json!("awaiting_payment")
        );
        assert!(TrialPaymentMethod::of(true).is_required());
        assert_eq!(
            serde_json::to_value(TrialPaymentMethod::of(false)).unwrap(),
            json!("optional")
        );
    }
}
