//! `/api/v2/checkout-sessions` (ADR-0013 §15): a hosted checkout of a plan, its purchase named
//! as `POST /subscriptions` names it (the plan by code, its option by alias, the customer by id or
//! external id, seats, levels, charges, add-ons, its offer and trial, and coupons by id or
//! code) and resolved by the same
//! code (`subscriptions::create::resolve_purchase`), created, read, listed by keyset in SQL and
//! cancelled on the store calls v1 uses. Completing it, on the hosted page (or on the test
//! gateway, through the API), creates the subscription.
use crate::AppState;
use crate::checkoutsessions::router::{generate_checkout_url, validate_redirect_url};
use crate::v2::Reader;
use crate::v2::bounds;
use crate::v2::customers::resources::{ResourceName, resource_refs, stored_resource_id};
use crate::v2::documents::{document_not_found, filter_not_found};
use crate::v2::extract::{Body, Path, Query};
use crate::v2::idempotency::committed_write;
use crate::v2::ids;
use crate::v2::pagination::{Cursor, ListQuery, Order};
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::refs::{
    AddOnRef, CouponRef, CustomerRef, PlanRef, ReferenceIds, Refs, ResourceRef, SubscriptionRef,
};
use crate::v2::subscriptions::create::{PurchaseAsked, Terms, check_terms, resolve_purchase};
use crate::v2::subscriptions::model::{AddOnPurchase, CreateCharges, InvoicingInput, TrialInput};
use crate::v2::subscriptions::resolve::not_found_at;
use crate::v2::trials::AfterTrial;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::Response;
use chrono::NaiveDate;
use common_domain::ids::{BaseId, CheckoutSessionId, PlanId, PlanVersionId, ResourceId, TenantId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use http::StatusCode;
use meteroid_app::errors::RestApiError;
use meteroid_domain::checkout_sessions::{
    CheckoutSession as DomainSession, CheckoutSessionStatus, CheckoutType, CreateCheckoutSession,
};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;
use meteroid_store::repositories::coupons::CouponInterface;
use meteroid_store::repositories::plans::PlansInterfaceAuto;
use meteroid_store::services::CodeUse;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

// ── Model ───────────────────────────────────────────────────────────

/// Where a checkout stands: `created` waiting for the customer; `awaiting_payment` paid and being
/// confirmed, or failed and open to a retry; `completed` paid, its subscription created;
/// `expired` past its `expires_at` unpaid; `cancelled` cancelled before it was paid.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckoutStatus {
    /// Waiting for the customer.
    Created,
    /// The customer paid and the payment is being confirmed, or failed and may be retried.
    AwaitingPayment,
    /// Paid: its subscription is created.
    Completed,
    Expired,
    Cancelled,
}

impl From<CheckoutSessionStatus> for CheckoutStatus {
    fn from(status: CheckoutSessionStatus) -> Self {
        match status {
            CheckoutSessionStatus::Created => CheckoutStatus::Created,
            CheckoutSessionStatus::AwaitingPayment => CheckoutStatus::AwaitingPayment,
            CheckoutSessionStatus::Completed => CheckoutStatus::Completed,
            CheckoutSessionStatus::Expired => CheckoutStatus::Expired,
            CheckoutSessionStatus::Cancelled => CheckoutStatus::Cancelled,
        }
    }
}

impl From<CheckoutStatus> for CheckoutSessionStatus {
    fn from(status: CheckoutStatus) -> Self {
        match status {
            CheckoutStatus::Created => CheckoutSessionStatus::Created,
            CheckoutStatus::AwaitingPayment => CheckoutSessionStatus::AwaitingPayment,
            CheckoutStatus::Completed => CheckoutSessionStatus::Completed,
            CheckoutStatus::Expired => CheckoutSessionStatus::Expired,
            CheckoutStatus::Cancelled => CheckoutSessionStatus::Cancelled,
        }
    }
}

/// What the checkout buys: `self_serve` a new subscription, created when it is paid
/// (`POST /checkout-sessions`); `subscription_activation` the activation of a subscription
/// waiting for its checkout; `plan_change` a plan change of a subscription, from the customer
/// portal or a plan change asking `checkout`; `add_on_purchase` an add-on bought for a
/// subscription, from the customer portal.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckoutKind {
    /// A new subscription, created when it is paid (`POST /checkout-sessions`).
    SelfServe,
    /// The activation of a subscription waiting for its checkout.
    SubscriptionActivation,
    /// A plan change of a subscription, from the customer portal or a plan change asking
    /// `checkout`.
    PlanChange,
    /// An add-on bought for a subscription, from the customer portal.
    AddOnPurchase,
}

/// The kind a plan checkout reads as; a top-up checkout buys credit, not a plan, and is not
/// one.
fn kind(checkout_type: CheckoutType) -> Option<CheckoutKind> {
    match checkout_type {
        CheckoutType::SelfServe => Some(CheckoutKind::SelfServe),
        CheckoutType::SubscriptionActivation => Some(CheckoutKind::SubscriptionActivation),
        CheckoutType::PlanChange => Some(CheckoutKind::PlanChange),
        CheckoutType::AddonPurchase => Some(CheckoutKind::AddOnPurchase),
        CheckoutType::TopUp => None,
    }
}

/// An add-on the checkout buys.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct CheckoutAddOn {
    /// The add-on bought.
    pub add_on: AddOnRef,
    /// Instances bought, a whole number.
    pub quantity: i32,
}

/// The invoicing terms of the subscription the checkout creates.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct CheckoutInvoicing {
    /// The plan's when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net_terms: Option<i32>,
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

/// A hosted checkout: the customer pays on `url`, which creates (or changes) the subscription.
/// The quantities, levels and charges asked are the page's and the subscription's, not read back
/// here; a list item carries no `url` (read it on the session).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CheckoutSession {
    /// The session's id.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: CheckoutSessionId,
    /// What it buys.
    #[serde(rename = "type")]
    pub kind: CheckoutKind,
    /// Where it stands.
    pub status: CheckoutStatus,
    /// The customer checking out.
    pub customer: CustomerRef,
    /// The plan bought, with its version and option.
    pub plan: PlanRef,
    /// The resource the subscription is for; none: the whole customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceRef>,
    /// On creation, what its subscription would be accepted with: `plan_sold_for_mismatch` (the
    /// plan is sold for another target), `metric_not_attributed` (its resource would never bill
    /// some metrics it prices).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// With `metric_not_attributed`: the codes of the metrics it prices that are not attributed
    /// to its resource's type, so its subscription would bill none of their usage.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub metrics_not_attributed: Vec<String>,
    /// The add-ons bought with it.
    pub add_ons: Vec<CheckoutAddOn>,
    /// A coupon deleted since the session was created is left out.
    pub coupons: Vec<CouponRef>,
    /// When billing starts; the day it is paid when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_date: Option<NaiveDate>,
    /// The day the subscription stops renewing; it renews until cancelled when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_date: Option<NaiveDate>,
    /// What the subscription it creates is given beside its plan, as asked; absent when left out
    /// (the plan's start offer, nothing when the customer already had it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offer: Option<crate::v2::offers::OfferInput>,
    /// The trial the subscription it creates asks for, as sent, its plans by code; absent when
    /// left out (the chosen offer's).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<TrialInput>)]
    pub trial: Option<serde_json::Value>,
    /// What the subscription bills each period once its trial ends; read on a single session
    /// with a trial.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_trial: Option<AfterTrial>,
    /// The day of the month periods start on; the start date's when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub billing_day_anchor: Option<i16>,
    /// The invoicing terms of the subscription it creates.
    pub invoicing: CheckoutInvoicing,
    /// The hosted page, while the customer can pay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Where the customer is sent once paid, `checkout_session_id` appended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub success_url: Option<String>,
    /// Where the customer may leave to without paying.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancel_url: Option<String>,
    /// The subscription created (or changed) by the checkout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    /// The integrator's own key-value data, as sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<HashMap<String, Value>>)]
    pub metadata: Option<serde_json::Value>,
    /// Absent: it never expires.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<ApiDateTime>,
    /// When it was paid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<ApiDateTime>,
    /// When it was created.
    pub created_at: ApiDateTime,
}

crate::v2_list!(CheckoutSessionList, CheckoutSession);

/// A hosted checkout of a plan to create, its purchase named as `POST /subscriptions` names it.
#[derive(Deserialize, ToSchema, Debug, Clone)]
#[schema(as = CreateCheckoutSession)]
#[serde(deny_unknown_fields)]
pub struct CreateCheckoutSessionBody {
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
    /// takes it on with the session.
    #[serde(default)]
    pub currency: Option<String>,
    /// A stored resource of the customer the subscription is for, `{"id": …}` or
    /// `{"type": …, "key": …}`; the whole customer when left out.
    #[serde(default)]
    pub resource: Option<ResourceName>,
    /// The starting count of each managed quantity its seat charges count, by code.
    #[serde(default)]
    pub quantities: BTreeMap<String, String>,
    /// The level of each usage-levels charge, by product code, as the usage it includes.
    #[serde(default)]
    pub levels: BTreeMap<String, String>,
    /// How its charges differ from its plan's: prices overridden, charges added or left out.
    #[serde(default)]
    pub charges: CreateCharges,
    /// Add-ons bought with it, 100 at most.
    #[serde(default)]
    pub add_ons: Vec<AddOnPurchase>,
    /// Coupons, by id (`cou_…`) or code, 20 at most, each checked at `/coupons/<i>` and redeemed
    /// when it is paid.
    #[serde(default)]
    pub coupons: Vec<String>,
    /// When billing starts, today or later; the day it is paid when left out or passed by then.
    #[serde(default)]
    pub start_date: Option<NaiveDate>,
    /// The day the subscription stops renewing; it renews until cancelled when left out.
    #[serde(default)]
    pub end_date: Option<NaiveDate>,
    /// What the subscription it creates is given beside its plan: its trial and grants. Left
    /// out, the plan's start offer, nothing when the customer already had it; `plan` or a
    /// catalog offer the customer already had is refused (`already_redeemed`).
    #[serde(default)]
    pub offer: Option<crate::v2::offers::OfferInput>,
    /// A trial in place of the chosen offer's: none, or one of its own terms. Left out, the
    /// chosen offer's.
    #[serde(default)]
    pub trial: Option<TrialInput>,
    /// The day of the month periods start on, 1 to 31; the start date's when left out.
    #[serde(default)]
    pub billing_day_anchor: Option<u16>,
    /// How the subscription it creates is invoiced.
    #[serde(default)]
    pub invoicing: InvoicingInput,
    /// Hours before it expires, 1 to 8760: 1 by default, 0 for never.
    #[serde(default)]
    pub expires_in_hours: Option<u32>,
    /// Absolute http(s) URL the customer is sent to once paid, `checkout_session_id` appended.
    #[serde(default)]
    pub success_url: Option<String>,
    /// Absolute http(s) URL offered to the customer to leave without paying.
    #[serde(default)]
    pub cancel_url: Option<String>,
    /// The integrator's own key-value data, kept with the session and read back as sent.
    #[serde(default)]
    #[schema(value_type = Option<HashMap<String, Value>>)]
    pub metadata: Option<serde_json::Value>,
}

#[derive(Deserialize, IntoParams, Debug, Clone)]
#[into_params(parameter_in = Query)]
pub struct CheckoutSessionListQuery {
    /// How many items, 1 to 100; 20 by default.
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`, oldest first.
    pub order: Option<Order>,
    /// The customer's id, or its external id.
    pub customer: Option<String>,
    /// Only the sessions of this subscription, by id or external id: the one an `on_checkout`
    /// subscription was created with, or one that created it.
    pub subscription: Option<String>,
    /// Only the sessions in one of these statuses: repeat the parameter for several
    /// (`?status=created&status=awaiting_payment`).
    #[param(style = Form, explode)]
    pub status: Option<Vec<CheckoutStatus>>,
}

// ── Rendering ───────────────────────────────────────────────────────

/// What the sessions of a response name, read once for all of them: a plan version each
/// distinct one, the rest in one round.
struct Names<'a, R: Reader> {
    state: &'a R,
    tenant_id: TenantId,
    plans: HashMap<PlanVersionId, (PlanId, i32)>,
    refs: Refs,
    /// The coupons of codes redeemed when paid, by code as the session holds it.
    redeemed: HashMap<String, CouponRef>,
    resources: HashMap<ResourceId, ResourceRef>,
}

/// The code a session redeems when paid, as v1 names a coupon.
fn redeemed_code(session: &DomainSession) -> Option<&str> {
    session
        .coupon_code
        .as_deref()
        .map(str::trim)
        .filter(|code| !code.is_empty())
}

impl<'a, R: Reader> Names<'a, R> {
    async fn load(
        state: &'a R,
        tenant_id: TenantId,
        sessions: &[DomainSession],
    ) -> Result<Self, Problem> {
        let mut ids = ReferenceIds::default();
        let mut codes = Vec::new();
        for session in sessions {
            ids.customers.push(session.customer_id);
            ids.subscriptions.extend(session.subscription_id);
            ids.add_ons.extend(
                session
                    .add_ons
                    .iter()
                    .flat_map(|bought| &bought.add_ons)
                    .map(|add_on| add_on.add_on_id),
            );
            ids.coupons.extend(&session.coupon_ids);
            if session.coupon_ids.is_empty()
                && let Some(code) = redeemed_code(session)
            {
                codes.push(code.to_owned());
            }
        }
        let refs = Refs::load(state.store(), tenant_id, &ids).await?;
        let resources = resource_refs(
            state,
            tenant_id,
            sessions.iter().filter_map(|s| s.resource_id),
        )
        .await?;
        let redeemed = if codes.is_empty() {
            HashMap::new()
        } else {
            let coupons = state
                .store()
                .list_coupons_by_codes(tenant_id, &codes)
                .await?;
            codes
                .into_iter()
                .filter_map(|code| {
                    coupons
                        .iter()
                        .find(|coupon| coupon.code.eq_ignore_ascii_case(&code))
                        .map(|coupon| {
                            (
                                code,
                                CouponRef {
                                    id: coupon.id,
                                    code: coupon.code.clone(),
                                },
                            )
                        })
                })
                .collect()
        };
        Ok(Names {
            state,
            tenant_id,
            plans: HashMap::new(),
            refs,
            redeemed,
            resources,
        })
    }

    /// The resource as read; by its id when it was deleted since.
    fn resource(&self, id: ResourceId) -> ResourceRef {
        self.resources
            .get(&id)
            .cloned()
            .unwrap_or_else(|| ResourceRef::of_id(id))
    }

    async fn plan(
        &mut self,
        version_id: PlanVersionId,
        option: Option<String>,
    ) -> Result<PlanRef, Problem> {
        let (plan_id, number) = match self.plans.get(&version_id) {
            Some(found) => *found,
            None => {
                let plan = self
                    .state
                    .store()
                    .get_plan_by_version_id(version_id, self.tenant_id)
                    .await?;
                let number = plan.version.map(|version| version.version).unwrap_or(0);
                let found = (plan.plan.id, number);
                self.plans.insert(version_id, found);
                self.refs.know_plan(plan.plan.id, plan.plan.code);
                found
            }
        };
        Ok(self.refs.plan(plan_id, Some(number), option))
    }

    /// The trial the session was sent, read back as written: its plans by code.
    async fn trial(&mut self, session: &DomainSession) -> Result<Option<Value>, Problem> {
        use meteroid_domain::trials::{
            TrialEndAction, TrialLength, TrialRequest, TrialWithoutCard,
        };
        Ok(Some(match session.trial_request() {
            // The chosen offer's trial asked explicitly: what sessions stored before reads back.
            TrialRequest::Default | TrialRequest::Plan => return Ok(None),
            TrialRequest::None => json!({"type": "none"}),
            TrialRequest::Custom {
                length,
                trial_plan,
                at_end,
                without_card,
                ..
            } => {
                let mut trial = Map::new();
                trial.insert("type".to_owned(), json!("custom"));
                match length {
                    TrialLength::Days(days) => trial.insert("days".to_owned(), json!(days)),
                    TrialLength::Until(end_date) => {
                        trial.insert("end_date".to_owned(), json!(end_date))
                    }
                };
                if let Some(plan_id) = trial_plan.flatten() {
                    let plan =
                        crate::v2::trials::plan_ref(self.state, self.tenant_id, plan_id).await?;
                    trial.insert("entitlements_from".to_owned(), json!(plan.code));
                }
                if let Some(at_end) = at_end {
                    let written = match at_end {
                        TrialEndAction::Convert => json!({"type": "convert"}),
                        TrialEndAction::Manual => json!({"type": "decide"}),
                        TrialEndAction::Cancel => json!({"type": "cancel"}),
                        TrialEndAction::Fallback {
                            plan_version_id,
                            option,
                        } => self.switch(plan_version_id, option).await?,
                    };
                    trial.insert("at_end".to_owned(), written);
                }
                if let Some(without_card) = without_card {
                    let written = match without_card {
                        TrialWithoutCard::AwaitPayment => json!({"type": "await_payment"}),
                        TrialWithoutCard::Cancel => json!({"type": "cancel"}),
                        TrialWithoutCard::Convert => json!({"type": "convert"}),
                        TrialWithoutCard::Switch {
                            plan_version_id,
                            option,
                        } => self.switch(plan_version_id, option).await?,
                    };
                    trial.insert("missing_payment_method".to_owned(), written);
                }
                Value::Object(trial)
            }
        }))
    }

    /// A switch to a plan version, as written: the plan by code at its number, and its option.
    async fn switch(
        &mut self,
        version_id: PlanVersionId,
        option: Option<String>,
    ) -> Result<Value, Problem> {
        let plan = self.plan(version_id, None).await?;
        let mut switch = json!({"type": "switch", "plan": plan.code, "version": plan.version});
        if let Some(option) = option {
            switch["option"] = json!(option);
        }
        Ok(switch)
    }

    /// The session as v2 reads it; none for a checkout that buys no plan (a top-up).
    async fn session(
        &mut self,
        session: DomainSession,
        url: Option<String>,
    ) -> Result<Option<CheckoutSession>, Problem> {
        let (Some(kind), Some(version_id)) = (kind(session.checkout_type), session.plan_version_id)
        else {
            return Ok(None);
        };
        let plan = self.plan(version_id, session.option.clone()).await?;
        let add_ons = session
            .add_ons
            .iter()
            .flat_map(|bought| &bought.add_ons)
            .map(|add_on| CheckoutAddOn {
                add_on: self.refs.add_on(add_on.add_on_id),
                quantity: add_on.quantity,
            })
            .collect();
        // A coupon deleted since the session named it is left out.
        let mut coupons: Vec<CouponRef> = session
            .coupon_ids
            .iter()
            .filter_map(|id| self.refs.found_coupon(*id))
            .collect();
        if session.coupon_ids.is_empty()
            && let Some(coupon) = redeemed_code(&session).and_then(|code| self.redeemed.get(code))
        {
            coupons.push(coupon.clone());
        }
        let trial = self.trial(&session).await?;
        let offer = crate::v2::offers::offer_input(session.offer_request());
        Ok(Some(CheckoutSession {
            id: session.id,
            kind,
            status: session.status.into(),
            customer: self.refs.customer(session.customer_id),
            plan,
            resource: session.resource_id.map(|id| self.resource(id)),
            warnings: session.warnings,
            metrics_not_attributed: session
                .metrics_not_attributed
                .into_iter()
                .map(|m| m.catalog_code)
                .collect(),
            add_ons,
            coupons,
            start_date: session.billing_start_date,
            end_date: session.end_date,
            offer,
            trial,
            after_trial: None,
            billing_day_anchor: session.billing_day_anchor,
            invoicing: CheckoutInvoicing {
                net_terms: session.net_terms,
                purchase_order: session.purchase_order,
                memo: session.invoice_memo,
                auto_finalize: session.auto_advance_invoices,
                charge_automatically: session.charge_automatically,
            },
            url,
            success_url: session.success_url,
            cancel_url: session.cancel_url,
            subscription: session.subscription_id.map(|id| self.refs.subscription(id)),
            metadata: session.metadata,
            expires_at: session.expires_at.map(Into::into),
            completed_at: session.completed_at.map(Into::into),
            created_at: session.created_at.into(),
        }))
    }
}

/// The plan checkout a path names, checked to be the tenant's.
async fn find_session(
    state: &impl Reader,
    tenant_id: TenantId,
    raw: &str,
) -> Result<DomainSession, Problem> {
    let id: CheckoutSessionId = ids::plain_id(raw, "checkout session")?;
    let session = state
        .store()
        .get_checkout_session(tenant_id, id)
        .await
        .map_err(|error| document_not_found("checkout session", id)(Problem::from(error)))?;
    if session.plan_version_id.is_none() || kind(session.checkout_type).is_none() {
        return Err(Problem::not_found(format!("checkout session {id}")));
    }
    Ok(session)
}

/// The latest plan checkout of the subscription, with its page while the customer can pay; none
/// when it has none.
pub(crate) async fn subscription_checkout(
    state: &AppState,
    tenant_id: TenantId,
    subscription_id: common_domain::ids::SubscriptionId,
) -> Result<Option<crate::v2::subscriptions::model::SubscriptionCheckout>, Problem> {
    let Some(session) = state
        .store
        .list_checkout_sessions_after(tenant_id, None, Some(subscription_id), None, None, true, 1)
        .await?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let url = if session.can_complete() {
        Some(generate_checkout_url(state, tenant_id, session.id).await?)
    } else {
        None
    };
    Ok(Some(
        crate::v2::subscriptions::model::SubscriptionCheckout {
            id: session.id,
            url,
        },
    ))
}

/// The session read whole, with its page while the customer can pay.
async fn render(
    state: &AppState,
    tenant_id: TenantId,
    session: DomainSession,
) -> Result<CheckoutSession, Problem> {
    let id = session.id;
    let url = if session.can_complete() {
        Some(generate_checkout_url(state, tenant_id, id).await?)
    } else {
        None
    };
    render_with(state, tenant_id, session, url).await
}

async fn render_with(
    state: &impl Reader,
    tenant_id: TenantId,
    session: DomainSession,
    url: Option<String>,
) -> Result<CheckoutSession, Problem> {
    let id = session.id;
    let after_trial = if session.checkout_type == CheckoutType::SelfServe {
        crate::v2::trials::after_trial_of_session(state, tenant_id, &session).await
    } else {
        None
    };
    let mut read = Names::load(state, tenant_id, std::slice::from_ref(&session))
        .await?
        .session(session, url)
        .await?
        .ok_or_else(|| Problem::not_found(format!("checkout session {id}")))?;
    read.after_trial = after_trial;
    Ok(read)
}

/// The session as `GET /checkout-sessions/{id}` reads it, without its page (`url`): what a
/// session the customer can no longer pay (completed, expired, cancelled) reads exactly.
pub(crate) async fn session_without_page(
    state: &impl Reader,
    tenant_id: TenantId,
    id: CheckoutSessionId,
) -> Result<CheckoutSession, Problem> {
    let session = find_session(state, tenant_id, &id.to_string()).await?;
    render_with(state, tenant_id, session, None).await
}

pub(crate) fn redirect(field: &'static str, url: Option<&str>) -> Result<(), Problem> {
    validate_redirect_url(field, url).map_err(|error| match error {
        RestApiError::InvalidInput(message) => {
            Problem::field(format!("/{field}"), "invalid", message)
        }
        other => Problem::from(other),
    })
}

// ── Handlers ────────────────────────────────────────────────────────

/// Create a checkout session
///
/// A hosted checkout of a plan for a customer, checked as `POST /subscriptions` checks a
/// subscription. The customer pays on `url`, which creates the subscription. Expires in an hour
/// unless `expires_in_hours` says otherwise.
#[utoipa::path(
    post,
    tag = "Checkout sessions",
    path = "/api/v2/checkout-sessions",
    request_body(content = CreateCheckoutSessionBody, example = json!(crate::v2::examples::request("create_checkout_session"))),
    responses(
        (status = 201, description = "Created, with its hosted page", body = CheckoutSession),
        (status = 422, description = "A field is refused: an unknown customer, plan or option, a currency the plan is not sold in, a resource not the customer's or sold to another subscription, a redirect URL that is not http(s), a start date in the past…; an offer or a coupon refused, at `/offer` or `/coupons/<i>`", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn create_checkout_session(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Body(body): Body<CreateCheckoutSessionBody>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    redirect("success_url", body.success_url.as_deref())?;
    redirect("cancel_url", body.cancel_url.as_deref())?;
    if let Some(start) = body.start_date {
        meteroid_domain::subscription_start::check_checkout_start(
            start,
            common_clock::now().date_naive(),
        )
        .map_err(|message| Problem::field("/start_date", "invalid", message))?;
    }
    let offer =
        crate::v2::offers::offer_request(&state, &auth, body.offer.as_ref(), "/offer").await?;
    let trial = crate::v2::subscriptions::create::trial_request(
        &state,
        &auth,
        body.trial.as_ref(),
        body.start_date
            .unwrap_or_else(|| common_clock::now().date_naive()),
        "/trial",
    )
    .await?;
    check_terms(Terms {
        billing_day_anchor: body.billing_day_anchor,
        net_terms: body.invoicing.net_terms,
    })?;
    let expires_in_hours = match body.expires_in_hours.unwrap_or(1) {
        0 => None,
        hours if hours <= bounds::MAX_CHECKOUT_EXPIRY_HOURS => Some(hours),
        _ => {
            return Err(Problem::field(
                "/expires_in_hours",
                "invalid",
                format!(
                    "A session expires 1 to {} hours after it is created, or never (0)",
                    bounds::MAX_CHECKOUT_EXPIRY_HOURS
                ),
            ));
        }
    };
    let customer = ids::customer(&state, tenant_id, &body.customer)
        .await
        .map_err(not_found_at(
            "/customer".to_owned(),
            "customer",
            &body.customer,
        ))?;
    let resource_id = match &body.resource {
        Some(name) => {
            Some(stored_resource_id(&state, tenant_id, customer.id, name, "/resource").await?)
        }
        None => None,
    };
    let purchase = resolve_purchase(
        &state,
        &auth,
        &customer,
        PurchaseAsked {
            plan: &body.plan,
            version: body.version,
            option: body.option.as_deref(),
            currency: body.currency.as_deref(),
            quantities: &body.quantities,
            levels: &body.levels,
            charges: &body.charges,
            add_ons: body.add_ons.iter().map(AddOnPurchase::asked).collect(),
            coupons: &body.coupons,
            redeemed: CodeUse::Checkout {
                session: None,
                subscription: None,
            },
            bills_beside: false,
        },
    )
    .await?;
    let coupon_codes = purchase.coupon_codes.clone();
    // A customer without a currency takes on the one sent with the session: its hosted page and
    // its completion sell in the customer's (a plan billing nothing fixes none, ADR-0028).
    if customer.currency.is_none()
        && !crate::v2::subscriptions::resolve::bills_nothing(&purchase.fp)
    {
        state
            .services
            .adopt_customer_currency(tenant_id, customer.id, &purchase.currency)
            .await
            .map_err(|error| Problem::resource_or(Some("/currency"), error))?;
    }
    let invoicing = body.invoicing;
    let to_i32 = |value: u32, path: &str| {
        i32::try_from(value).map_err(|_| Problem::field(path, "invalid", "The number is too large"))
    };
    let created = state
        .store
        .create_checkout_session(CreateCheckoutSession {
            tenant_id,
            customer_id: customer.id,
            plan_version_id: purchase.fp.version.id,
            // Kept by alias, as the hosted page and its completion read it.
            option: purchase.option.map(|option| option.alias),
            billing_start_date: body.start_date,
            billing_day_anchor: body
                .billing_day_anchor
                .map(|day| {
                    i16::try_from(day).map_err(|_| {
                        Problem::field("/billing_day_anchor", "invalid", "A day of the month")
                    })
                })
                .transpose()?,
            net_terms: invoicing
                .net_terms
                .map(|days| to_i32(days, "/invoicing/net_terms"))
                .transpose()?,
            offer,
            trial,
            end_date: body.end_date,
            auto_advance_invoices: invoicing.auto_finalize.unwrap_or(true),
            charge_automatically: invoicing.charge_automatically.unwrap_or(true),
            invoice_memo: invoicing.memo,
            purchase_order: invoicing.purchase_order,
            payment_methods_config: None,
            components: purchase.components,
            add_ons: (!purchase.add_ons.is_empty()).then_some(
                meteroid_domain::subscription_add_ons::CreateSubscriptionAddOns {
                    add_ons: purchase.add_ons,
                },
            ),
            coupon_code: None,
            coupon_ids: purchase.coupons,
            expires_in_hours,
            metadata: body.metadata,
            checkout_type: CheckoutType::SelfServe,
            subscription_id: None,
            change_date: None,
            billing_cycle: None,
            success_url: body.success_url,
            cancel_url: body.cancel_url,
            resource_id,
        })
        .await
        .map_err(|error| {
            crate::v2::subscriptions::create::offer_refusal(&error, &coupon_codes)
                .or_else(|| crate::v2::trials::trial_refusal(&error, "/trial"))
                .unwrap_or_else(|| Problem::resource_or(Some("/plan"), error))
        })?;
    // Written: a retry replays this answer, never a second session, whatever is read back.
    let id = created.id;
    let read = render(&state, tenant_id, created).await;
    Ok(committed_write(
        StatusCode::CREATED,
        read,
        || serde_json::json!({"id": id.to_string()}),
    ))
}

/// Get a checkout session
///
/// With its hosted page while the customer can pay.
#[utoipa::path(
    get,
    tag = "Checkout sessions",
    path = "/api/v2/checkout-sessions/{id}",
    params(("id" = String, Path, description = "Checkout session id")),
    responses(
        (status = 200, description = "The checkout session", body = CheckoutSession),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_checkout_session(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CheckoutSession>, Problem> {
    let session = find_session(&state, auth.tenant_id, &id).await?;
    Ok(Json(render(&state, auth.tenant_id, session).await?))
}

/// List checkout sessions
///
/// The tenant's plan checkouts, newest first unless `order=asc`, paged by cursor, without their
/// page (`url`, read on a single one). Top-up checkouts are not listed.
#[utoipa::path(
    get,
    tag = "Checkout sessions",
    path = "/api/v2/checkout-sessions",
    params(CheckoutSessionListQuery),
    responses(
        (status = 200, description = "A page of checkout sessions", body = CheckoutSessionList),
        (status = 422, description = "A filter is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_checkout_sessions(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Query(query): Query<CheckoutSessionListQuery>,
) -> Result<Json<CheckoutSessionList>, Problem> {
    const LIST: &str = "checkout_sessions";
    let tenant_id = auth.tenant_id;
    let paging = ListQuery::new(query.limit, query.after.clone(), query.order);
    let limit = paging.limit()?;
    let cursor = paging.cursor(LIST)?;
    let customer_id = match query.customer.as_deref() {
        Some(raw) => Some(
            ids::customer(&state, tenant_id, raw)
                .await
                .map_err(filter_not_found("customer", raw))?
                .id,
        ),
        None => None,
    };
    let subscription_id = match query.subscription.as_deref() {
        Some(raw) => Some(
            ids::subscription_id(&state, tenant_id, raw)
                .await
                .map_err(filter_not_found("subscription", raw))?,
        ),
        None => None,
    };
    let mut rows = state
        .store
        .list_checkout_sessions_after(
            tenant_id,
            customer_id,
            subscription_id,
            query
                .status
                .map(|statuses| statuses.into_iter().map(Into::into).collect()),
            cursor.map(|Cursor(after)| CheckoutSessionId::from(after)),
            paging.newest_first(),
            limit + 1,
        )
        .await?;
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let next_cursor = if has_more {
        rows.last()
            .map(|row| paging.next_cursor(row.id.as_uuid(), LIST))
    } else {
        None
    };
    let mut names = Names::load(&state, tenant_id, &rows).await?;
    let mut data = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(session) = names.session(row, None).await? {
            data.push(session);
        }
    }
    Ok(Json(CheckoutSessionList {
        data,
        next_cursor,
        has_more,
    }))
}

/// Cancel a checkout session
///
/// Only while the customer has not paid (`created` or `awaiting_payment`); its page then
/// refuses the payment.
#[utoipa::path(
    post,
    tag = "Checkout sessions",
    path = "/api/v2/checkout-sessions/{id}/cancel",
    params(("id" = String, Path, description = "Checkout session id")),
    responses(
        (status = 200, description = "Cancelled", body = CheckoutSession),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Completed, expired or cancelled already", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn cancel_checkout_session(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let session = find_session(&state, tenant_id, &id).await?;
    let refused = || {
        Problem::conflict(
            ProblemCode::Conflict,
            format!(
                "The checkout session is {}: only one the customer has not paid is cancelled",
                serde_json::to_value(CheckoutStatus::from(session.status.clone()))
                    .ok()
                    .and_then(|status| status.as_str().map(str::to_owned))
                    .unwrap_or_default()
            ),
        )
    };
    if !matches!(
        session.status,
        CheckoutSessionStatus::Created | CheckoutSessionStatus::AwaitingPayment
    ) {
        return Err(refused());
    }
    let cancelled = match state
        .store
        .cancel_checkout_session(tenant_id, session.id)
        .await
    {
        Ok(cancelled) => cancelled,
        // Paid or expired since it was read.
        Err(error)
            if matches!(
                error.current_context(),
                meteroid_domain::errors::StoreError::InvalidArgument(_)
            ) =>
        {
            return Err(refused());
        }
        Err(error) => return Err(error.into()),
    };
    // Cancelled: what it answers from here is what it did, whatever is read back.
    let known = serde_json::json!({
        "id": cancelled.id.to_string(),
        "status": CheckoutStatus::from(cancelled.status.clone()),
    });
    let read = render(&state, tenant_id, cancelled).await;
    Ok(committed_write(StatusCode::OK, read, || known))
}

/// Complete a checkout on the test gateway
///
/// Pays a checkout as its hosted page would, with a new test card that succeeds, for the amount
/// the page shows: what the customer's payment does follows, its subscription created
/// (`on_checkout`: activated), its plan changed or its add-ons bought. For tests and server-side
/// integrations on a test instance: only a checkout whose customer pays by card on the test
/// gateway is completed this way.
#[utoipa::path(
    post,
    tag = "Checkout sessions",
    path = "/api/v2/checkout-sessions/{id}/complete",
    params(("id" = String, Path, description = "Checkout session id")),
    responses(
        (status = 200, description = "Completed, its subscription named", body = CheckoutSession),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "The checkout is not waiting for the customer, or its customer does not pay by card on the test gateway (`conflict`)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn complete_checkout_session(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, Problem> {
    let tenant_id = auth.tenant_id;
    let session = find_session(&state, tenant_id, &id).await?;
    state
        .services
        .complete_checkout_on_test_gateway(tenant_id, session.id)
        .await?;
    let known = serde_json::json!({"id": session.id.to_string()});
    let read = session_without_page(&state, tenant_id, session.id).await;
    Ok(committed_write(StatusCode::OK, read, || known))
}

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_checkout_sessions, create_checkout_session))
        .routes(routes!(get_checkout_session))
        .routes(routes!(cancel_checkout_session))
        .routes(routes!(complete_checkout_session))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_map_both_ways_in_snake_case() {
        for status in [
            CheckoutStatus::Created,
            CheckoutStatus::AwaitingPayment,
            CheckoutStatus::Completed,
            CheckoutStatus::Expired,
            CheckoutStatus::Cancelled,
        ] {
            assert_eq!(
                CheckoutStatus::from(CheckoutSessionStatus::from(status)),
                status
            );
        }
        assert_eq!(
            serde_json::to_value(CheckoutStatus::AwaitingPayment).unwrap(),
            "awaiting_payment"
        );
        assert_eq!(kind(CheckoutType::TopUp), None);
        assert_eq!(
            serde_json::to_value(kind(CheckoutType::AddonPurchase)).unwrap(),
            "add_on_purchase"
        );
    }
}
