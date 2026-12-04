//! Errors of API v2: RFC 9457 problem details, `application/problem+json`, each with a specific
//! `code` and, for a refused field, a JSON pointer to it (ADR-0013 §3).
use axum::extract::rejection::{BytesRejection, JsonRejection, PathRejection, QueryRejection};
use axum::response::{IntoResponse, Response};
use error_stack::Report;
use http::{HeaderValue, StatusCode};
use meteroid_app::errors::RestApiError;
use meteroid_domain::errors::{
    EntitlementRefusal, FieldRefusal, IdempotencyKeyReused, IdempotencyRunCommitted, NotInPlan,
    OfferRefusal, PaymentDeclined, RateLimited, StateRefusal, StoreError,
};
use meteroid_store::adapters::payment::error::CustomerFacingMessage;
use meteroid_store::repositories::resources::{ResourceAtFault, ResourceRefusal};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

pub const PROBLEM_CONTENT_TYPE: &str = "application/problem+json";
const TYPE_BASE: &str = "https://docs.meteroid.com/api/v2/errors/";

/// What went wrong. New codes may be added without a new `Meteroid-Version`: read a code you do
/// not know by its HTTP status.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    InvalidRequest,
    ValidationFailed,
    NotExpressible,
    NotFound,
    CodeTaken,
    AlreadyExists,
    Conflict,
    InvoiceNotDraft,
    InvoiceNotFinalized,
    CustomerHasLiveSubscriptions,
    SubscriptionEnded,
    SubscriptionChangePending,
    PlanNotPublished,
    NoDraft,
    ResourceRequired,
    StaleSet,
    KeyTaken,
    ResourceLimitReached,
    CreditRuleDisagreement,
    CreditOverageUnpriced,
    CreditDenyNeedsEnterprise,
    WhenRefused,
    PaymentDeclined,
    IdempotencyKeyReused,
    IdempotencyRequestInProgress,
    IdempotencyResponseLost,
    IdempotencyResponseNotKept,
    IdempotencyKeyRequired,
    UnsupportedVersion,
    Unauthorized,
    TokenExpired,
    Forbidden,
    FeatureNotAvailable,
    RateLimited,
    PayloadTooLarge,
    MethodNotAllowed,
    UnsupportedMediaType,
    Unavailable,
    NotImplemented,
    InternalError,
    WrittenNotReadBack,
}

impl ProblemCode {
    /// Every code, in the spec's order.
    pub const ALL: [ProblemCode; 41] = [
        ProblemCode::InvalidRequest,
        ProblemCode::ValidationFailed,
        ProblemCode::NotExpressible,
        ProblemCode::NotFound,
        ProblemCode::CodeTaken,
        ProblemCode::AlreadyExists,
        ProblemCode::Conflict,
        ProblemCode::InvoiceNotDraft,
        ProblemCode::InvoiceNotFinalized,
        ProblemCode::CustomerHasLiveSubscriptions,
        ProblemCode::SubscriptionEnded,
        ProblemCode::SubscriptionChangePending,
        ProblemCode::PlanNotPublished,
        ProblemCode::NoDraft,
        ProblemCode::ResourceRequired,
        ProblemCode::StaleSet,
        ProblemCode::KeyTaken,
        ProblemCode::ResourceLimitReached,
        ProblemCode::CreditRuleDisagreement,
        ProblemCode::CreditOverageUnpriced,
        ProblemCode::CreditDenyNeedsEnterprise,
        ProblemCode::WhenRefused,
        ProblemCode::PaymentDeclined,
        ProblemCode::IdempotencyKeyReused,
        ProblemCode::IdempotencyRequestInProgress,
        ProblemCode::IdempotencyResponseLost,
        ProblemCode::IdempotencyResponseNotKept,
        ProblemCode::IdempotencyKeyRequired,
        ProblemCode::UnsupportedVersion,
        ProblemCode::Unauthorized,
        ProblemCode::TokenExpired,
        ProblemCode::Forbidden,
        ProblemCode::FeatureNotAvailable,
        ProblemCode::RateLimited,
        ProblemCode::PayloadTooLarge,
        ProblemCode::MethodNotAllowed,
        ProblemCode::UnsupportedMediaType,
        ProblemCode::Unavailable,
        ProblemCode::NotImplemented,
        ProblemCode::InternalError,
        ProblemCode::WrittenNotReadBack,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ProblemCode::InvalidRequest => "invalid_request",
            ProblemCode::ValidationFailed => "validation_failed",
            ProblemCode::NotExpressible => "not_expressible",
            ProblemCode::NotFound => "not_found",
            ProblemCode::CodeTaken => "code_taken",
            ProblemCode::AlreadyExists => "already_exists",
            ProblemCode::Conflict => "conflict",
            ProblemCode::InvoiceNotDraft => "invoice_not_draft",
            ProblemCode::InvoiceNotFinalized => "invoice_not_finalized",
            ProblemCode::CustomerHasLiveSubscriptions => "customer_has_live_subscriptions",
            ProblemCode::SubscriptionEnded => "subscription_ended",
            ProblemCode::SubscriptionChangePending => "subscription_change_pending",
            ProblemCode::PlanNotPublished => "plan_not_published",
            ProblemCode::NoDraft => "no_draft",
            ProblemCode::ResourceRequired => "resource_required",
            ProblemCode::StaleSet => "stale_set",
            ProblemCode::KeyTaken => "key_taken",
            ProblemCode::ResourceLimitReached => "resource_limit_reached",
            ProblemCode::CreditRuleDisagreement => "credit_rule_disagreement",
            ProblemCode::CreditOverageUnpriced => "credit_overage_unpriced",
            ProblemCode::CreditDenyNeedsEnterprise => "credit_deny_needs_enterprise",
            ProblemCode::WhenRefused => "when_refused",
            ProblemCode::PaymentDeclined => "payment_declined",
            ProblemCode::IdempotencyKeyReused => "idempotency_key_reused",
            ProblemCode::IdempotencyRequestInProgress => "idempotency_request_in_progress",
            ProblemCode::IdempotencyResponseLost => "idempotency_response_lost",
            ProblemCode::IdempotencyResponseNotKept => "idempotency_response_not_kept",
            ProblemCode::IdempotencyKeyRequired => "idempotency_key_required",
            ProblemCode::UnsupportedVersion => "unsupported_version",
            ProblemCode::Unauthorized => "unauthorized",
            ProblemCode::TokenExpired => "token_expired",
            ProblemCode::Forbidden => "forbidden",
            ProblemCode::FeatureNotAvailable => "feature_not_available",
            ProblemCode::RateLimited => "rate_limited",
            ProblemCode::PayloadTooLarge => "payload_too_large",
            ProblemCode::MethodNotAllowed => "method_not_allowed",
            ProblemCode::UnsupportedMediaType => "unsupported_media_type",
            ProblemCode::Unavailable => "unavailable",
            ProblemCode::NotImplemented => "not_implemented",
            ProblemCode::InternalError => "internal_error",
            ProblemCode::WrittenNotReadBack => "written_not_read_back",
        }
    }

    fn title(self) -> &'static str {
        match self {
            ProblemCode::InvalidRequest => "The request could not be read",
            ProblemCode::ValidationFailed => "A field of the request is refused",
            ProblemCode::NotExpressible => "The model cannot express this",
            ProblemCode::NotFound => "Not found",
            ProblemCode::CodeTaken => "The code is taken",
            ProblemCode::AlreadyExists => "It already exists",
            ProblemCode::Conflict => "The resource's state refuses the change",
            ProblemCode::InvoiceNotDraft => "The invoice is not a draft",
            ProblemCode::InvoiceNotFinalized => "The invoice is not an issued one",
            ProblemCode::CustomerHasLiveSubscriptions => "The customer has live subscriptions",
            ProblemCode::SubscriptionEnded => "The subscription has ended",
            ProblemCode::SubscriptionChangePending => "A change of the subscription is pending",
            ProblemCode::PlanNotPublished => "The plan version is not published",
            ProblemCode::NoDraft => "The plan has no draft",
            ProblemCode::ResourceRequired => "A resource is required",
            ProblemCode::StaleSet => "The count set is older than the operations kept",
            ProblemCode::KeyTaken => "The key is taken",
            ProblemCode::ResourceLimitReached => "The customer holds the most resources allowed",
            ProblemCode::CreditRuleDisagreement => {
                "Features counted from one credit unit make different choices"
            }
            ProblemCode::CreditOverageUnpriced => "Usage past zero would be invoiced at no money",
            ProblemCode::CreditDenyNeedsEnterprise => {
                "Deny access for credit limits needs Enterprise"
            }
            ProblemCode::WhenRefused => "The change cannot take effect when asked",
            ProblemCode::PaymentDeclined => "The payment was declined",
            ProblemCode::IdempotencyKeyReused => {
                "The Idempotency-Key was used with another request"
            }
            ProblemCode::IdempotencyRequestInProgress => {
                "The first request with this Idempotency-Key is still running"
            }
            ProblemCode::IdempotencyResponseLost => {
                "The first request with this Idempotency-Key was applied, its response lost"
            }
            ProblemCode::IdempotencyResponseNotKept => {
                "The first request with this Idempotency-Key was applied, its response not kept"
            }
            ProblemCode::IdempotencyKeyRequired => "An Idempotency-Key is required",
            ProblemCode::UnsupportedVersion => "Unsupported Meteroid-Version",
            ProblemCode::Unauthorized => "Unauthorized",
            ProblemCode::TokenExpired => "The token expired",
            ProblemCode::Forbidden => "Forbidden",
            ProblemCode::FeatureNotAvailable => "The feature is not available",
            ProblemCode::RateLimited => "Too many requests",
            ProblemCode::PayloadTooLarge => "The request body is too large",
            ProblemCode::MethodNotAllowed => "Method not allowed",
            ProblemCode::UnsupportedMediaType => "Unsupported media type",
            ProblemCode::Unavailable => "Unavailable, retry later",
            ProblemCode::NotImplemented => "Not implemented",
            ProblemCode::InternalError => "Internal error",
            ProblemCode::WrittenNotReadBack => "Written, but not read back",
        }
    }

    /// What the code means and what to do about it, as the spec and the error pages say.
    pub fn description(self) -> &'static str {
        match self {
            ProblemCode::InvalidRequest => {
                "400. The request could not be read: malformed JSON, a wrong type, an unknown \
                 parameter value."
            }
            ProblemCode::ValidationFailed => {
                "422. The request was read but a field or parameter is refused: see `errors`."
            }
            ProblemCode::NotExpressible => {
                "422. The model cannot express what was asked (a flat price on seats, arrears \
                 seats…); `errors` names the field."
            }
            ProblemCode::NotFound => "404. The resource, or one the request names, does not exist.",
            ProblemCode::CodeTaken => {
                "409. The `code` or `external_id` is used by another resource of the same kind."
            }
            ProblemCode::AlreadyExists => "409. The resource already exists.",
            ProblemCode::Conflict => "409. The resource's state refuses the change: read `detail`.",
            ProblemCode::InvoiceNotDraft => {
                "409. Only a draft takes this; the invoice is issued, paid, void or written \
                 off. Correct an issued invoice with a credit note."
            }
            ProblemCode::InvoiceNotFinalized => {
                "409. Only an issued invoice takes this: finalize the draft first."
            }
            ProblemCode::CustomerHasLiveSubscriptions => {
                "409. The customer has an active, trialing or pending subscription: cancel it \
                 before archiving the customer."
            }
            ProblemCode::SubscriptionEnded => {
                "409. The subscription is cancelled, completed or aborted: it takes no more \
                 changes."
            }
            ProblemCode::SubscriptionChangePending => {
                "409. A change is already scheduled, or a plan change awaits payment: revoke it, \
                 or let its checkout complete or expire."
            }
            ProblemCode::PlanNotPublished => {
                "409. The plan has no published version, or the version asked is its draft: \
                 publish it (`POST /api/v2/plans/{id_or_code}/draft/publish`)."
            }
            ProblemCode::NoDraft => "409. The plan has no draft.",
            ProblemCode::ResourceRequired => {
                "422. The feature applies per resource and the request names none."
            }
            ProblemCode::StaleSet => {
                "409. The count `set` is older than the operations kept: later adds are unknown."
            }
            ProblemCode::KeyTaken => "409. A resource type's key is held by another type.",
            ProblemCode::ResourceLimitReached => {
                "409. The customer holds as many stored resources of the type as allowed."
            }
            ProblemCode::CreditRuleDisagreement => {
                "422. Features counted from one credit unit choose alike what usage past zero in \
                 the unit does: the request's choice is not another feature's."
            }
            ProblemCode::CreditOverageUnpriced => {
                "422. Usage past zero in a credit unit would be invoiced at no money: it has no \
                 overage price and the credit unit no value in its currency. Set either, or deny \
                 access at zero."
            }
            ProblemCode::CreditDenyNeedsEnterprise => {
                "422. Deny access at zero on a limit counted from credits needs the Enterprise \
                 edition."
            }
            ProblemCode::WhenRefused => {
                "422. The change cannot take effect at `when`: an immediate downgrade, a date \
                 where only now or the period's end are allowed…"
            }
            ProblemCode::PaymentDeclined => {
                "402. The provider declined the charge; nothing was charged. `detail` says why, \
                 fit to show the customer. The same payment method fails again: ask for another."
            }
            ProblemCode::IdempotencyKeyReused => {
                "422. The `Idempotency-Key` was used with another request: use a new key."
            }
            ProblemCode::IdempotencyRequestInProgress => {
                "409. The first request with this `Idempotency-Key` is still running: retry \
                 shortly."
            }
            ProblemCode::IdempotencyResponseLost => {
                "409. The first request with this `Idempotency-Key` was applied but its response \
                 was lost. Read the resource for its result."
            }
            ProblemCode::IdempotencyResponseNotKept => {
                "409. The first request with this `Idempotency-Key` was applied, but its response \
                 was not kept: it held a secret, or was larger than 512 KB. Read the resource by \
                 the problem's `id` (a secret has a read of its own); it never runs again."
            }
            ProblemCode::IdempotencyKeyRequired => {
                "400. The operation moves money and requires an `Idempotency-Key`."
            }
            ProblemCode::UnsupportedVersion => {
                "400. `Meteroid-Version` is not a date from the first version to the latest."
            }
            ProblemCode::Unauthorized => "401. The API key is missing, unknown or revoked.",
            ProblemCode::TokenExpired => {
                "401. The client API's customer token is genuine but expired: mint another."
            }
            ProblemCode::Forbidden => {
                "403. The credentials may not do this: a scope, delegated access, an express \
                 organization."
            }
            ProblemCode::FeatureNotAvailable => {
                "403. The feature is not in the organization's plan or edition, or is turned off."
            }
            ProblemCode::RateLimited => "429. Too many requests: retry after `Retry-After`.",
            ProblemCode::PayloadTooLarge => "413. The request body is too large.",
            ProblemCode::MethodNotAllowed => "405. The path does not take this method.",
            ProblemCode::UnsupportedMediaType => {
                "415. The body's `Content-Type` is not one the operation takes."
            }
            ProblemCode::Unavailable => {
                "503. A service the request needs is unavailable: retry later."
            }
            ProblemCode::NotImplemented => "501. Not implemented in this deployment.",
            ProblemCode::InternalError => {
                "500. Something failed on Meteroid's side: quote the `request_id` to support."
            }
            ProblemCode::WrittenNotReadBack => {
                "500. The write was made, but reading its result back failed: read the resource \
                 by the problem's `id` (when the write named one); a retry with the same \
                 `Idempotency-Key` answers this again and never writes twice."
            }
        }
    }

    /// The code a store refusal of a resource's state is answered with.
    pub fn of_state(refusal: StateRefusal) -> Self {
        match refusal {
            StateRefusal::InvoiceNotDraft => ProblemCode::InvoiceNotDraft,
            StateRefusal::InvoiceNotFinalized => ProblemCode::InvoiceNotFinalized,
            StateRefusal::CustomerHasLiveSubscriptions => ProblemCode::CustomerHasLiveSubscriptions,
            StateRefusal::SubscriptionEnded => ProblemCode::SubscriptionEnded,
            StateRefusal::SubscriptionChangePending => ProblemCode::SubscriptionChangePending,
        }
    }

    /// The code an error status answered outside a handler reads as.
    pub fn of_status(status: StatusCode) -> Self {
        match status {
            StatusCode::BAD_REQUEST => ProblemCode::InvalidRequest,
            StatusCode::UNAUTHORIZED => ProblemCode::Unauthorized,
            StatusCode::FORBIDDEN => ProblemCode::Forbidden,
            StatusCode::NOT_FOUND => ProblemCode::NotFound,
            StatusCode::METHOD_NOT_ALLOWED => ProblemCode::MethodNotAllowed,
            StatusCode::CONFLICT => ProblemCode::Conflict,
            StatusCode::PAYLOAD_TOO_LARGE => ProblemCode::PayloadTooLarge,
            StatusCode::UNSUPPORTED_MEDIA_TYPE => ProblemCode::UnsupportedMediaType,
            StatusCode::UNPROCESSABLE_ENTITY => ProblemCode::ValidationFailed,
            StatusCode::TOO_MANY_REQUESTS => ProblemCode::RateLimited,
            StatusCode::NOT_IMPLEMENTED => ProblemCode::NotImplemented,
            StatusCode::SERVICE_UNAVAILABLE | StatusCode::BAD_GATEWAY => ProblemCode::Unavailable,
            status if status.is_client_error() => ProblemCode::InvalidRequest,
            _ => ProblemCode::InternalError,
        }
    }
}

/// Why a field is refused. New codes may be added without a new `Meteroid-Version`: a client
/// reads one it does not know as `invalid`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FieldErrorCode {
    /// Left out, or empty, where it is required (a header too: `Idempotency-Key`).
    Required,
    /// Present but not a value it can take.
    Invalid,
    /// A field the body does not take (a misspelt name).
    Unknown,
    /// It names something that does not exist, or not for this tenant.
    NotFound,
    /// It names something archived, which takes no new use.
    Archived,
    /// It could name more than one thing (a product several charges bill).
    Ambiguous,
    /// Its value is another resource's, or repeated in the request.
    Duplicate,
    /// The model cannot express it (`not_expressible`).
    NotExpressible,
    /// It contradicts the preset the charge names.
    PresetConflict,
    /// The change cannot take effect when asked (`when_refused`).
    WhenRefused,
    /// The code cannot be redeemed now: not yet valid, expired, archived (it or the offer it
    /// gives), disabled, or its redemption limit reached.
    NotRedeemable,
    /// The customer already redeemed the code, or was already given the offer.
    AlreadyRedeemed,
    /// The offer, or the code's, is already applied to the subscription.
    AlreadyApplied,
    /// The customer is outside the code's eligibility.
    NotEligible,
    /// Not for this plan, add-ons or currency; or, on a running subscription, an offer with a
    /// trial, a discount starting after its end, or a grant with nothing written yet.
    NotApplicable,
}

impl FieldErrorCode {
    pub const ALL: [FieldErrorCode; 15] = [
        FieldErrorCode::Required,
        FieldErrorCode::Invalid,
        FieldErrorCode::Unknown,
        FieldErrorCode::NotFound,
        FieldErrorCode::Archived,
        FieldErrorCode::Ambiguous,
        FieldErrorCode::Duplicate,
        FieldErrorCode::NotExpressible,
        FieldErrorCode::PresetConflict,
        FieldErrorCode::WhenRefused,
        FieldErrorCode::NotRedeemable,
        FieldErrorCode::AlreadyRedeemed,
        FieldErrorCode::AlreadyApplied,
        FieldErrorCode::NotEligible,
        FieldErrorCode::NotApplicable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            FieldErrorCode::Required => "required",
            FieldErrorCode::Invalid => "invalid",
            FieldErrorCode::Unknown => "unknown",
            FieldErrorCode::NotFound => "not_found",
            FieldErrorCode::Archived => "archived",
            FieldErrorCode::Ambiguous => "ambiguous",
            FieldErrorCode::Duplicate => "duplicate",
            FieldErrorCode::NotExpressible => "not_expressible",
            FieldErrorCode::PresetConflict => "preset_conflict",
            FieldErrorCode::WhenRefused => "when_refused",
            FieldErrorCode::NotRedeemable => "not_redeemable",
            FieldErrorCode::AlreadyRedeemed => "already_redeemed",
            FieldErrorCode::AlreadyApplied => "already_applied",
            FieldErrorCode::NotEligible => "not_eligible",
            FieldErrorCode::NotApplicable => "not_applicable",
        }
    }

    /// Whether `code` is one of the documented codes.
    pub fn documents(code: &str) -> bool {
        Self::ALL.iter().any(|known| known.as_str() == code)
    }
}

/// A field the request was refused for.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
pub struct FieldError {
    /// JSON pointer into the request body (`/charges/0/prices/1/model`), or the parameter or
    /// header name (`limit`, `Idempotency-Key`).
    pub path: String,
    /// Why the field is refused.
    // Text, so a problem read back (the envelope, a replay) keeps its code whatever it is; every
    // code answered is a `FieldErrorCode` (asserted in debug builds by `into_response`).
    #[schema(value_type = FieldErrorCode)]
    pub code: String,
    /// What is wrong with it, in English, for a person to read; it may change at any time.
    pub message: String,
}

/// An RFC 9457 problem: every v2 error answers one, as `application/problem+json`.
#[derive(Serialize, Deserialize, ToSchema, Debug, Clone)]
pub struct Problem {
    /// A URI naming the kind of problem, documented per `code`:
    /// `https://docs.meteroid.com/api/v2/errors/<code>`.
    #[serde(rename = "type")]
    pub kind: String,
    /// A short summary of the kind of problem, the same for every problem of its `code`.
    pub title: String,
    /// The HTTP status of the response.
    pub status: u16,
    /// What went wrong; branch on it, not on `title` or `detail`.
    pub code: ProblemCode,
    /// What went wrong with this request, in English, for a person to read; it may change at any
    /// time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The fields refused, each at its path; absent when the problem is not a field's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<FieldError>,
    /// The id of the request, as in the `Request-Id` header: quote it to support.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// With `written_not_read_back` or `idempotency_response_not_kept`: the resource the write
    /// made or changed, when it named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Sent as the `Retry-After` header, not in the body.
    #[serde(skip)]
    pub retry_after: Option<u64>,
}

impl Problem {
    pub fn new(status: StatusCode, code: ProblemCode, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        Problem {
            kind: format!("{TYPE_BASE}{}", code.as_str()),
            title: code.title().to_owned(),
            status: status.as_u16(),
            code,
            detail: (!detail.is_empty()).then_some(detail),
            errors: Vec::new(),
            request_id: None,
            id: None,
            retry_after: None,
        }
    }

    pub fn status(&self) -> StatusCode {
        StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }

    pub fn invalid_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, ProblemCode::InvalidRequest, detail)
    }

    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, ProblemCode::NotFound, detail)
    }

    pub fn conflict(code: ProblemCode, detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, detail)
    }

    /// A money write sent without an `Idempotency-Key`: `400 idempotency_key_required`, the
    /// header named in `errors`.
    pub fn key_required(message: impl Into<String>) -> Self {
        let message = message.into();
        let mut problem = Self::new(
            StatusCode::BAD_REQUEST,
            ProblemCode::IdempotencyKeyRequired,
            message.clone(),
        );
        problem.errors.push(FieldError {
            path: crate::v2::idempotency::IDEMPOTENCY_KEY_HEADER.to_owned(),
            code: FieldErrorCode::Required.as_str().to_owned(),
            message,
        });
        problem
    }

    /// The organization's plan or edition does not include what was asked, or it is not turned
    /// on for the organization: `403 feature_not_available`.
    pub fn feature_not_available(detail: impl Into<String>) -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            ProblemCode::FeatureNotAvailable,
            detail,
        )
    }

    /// A gate's refusal (`meteroid_app::features`): a feature the plan lacks, its message the
    /// detail; any other status as v1 reads it.
    pub fn gated(status: tonic::Status) -> Self {
        if status.code() == tonic::Code::PermissionDenied {
            Self::feature_not_available(status.message())
        } else {
            Self::from(RestApiError::from(status))
        }
    }

    /// A write the store committed whose result could not be read back: `500
    /// written_not_read_back`, naming what was written.
    pub fn written_not_read_back(id: Option<String>) -> Self {
        let mut problem = Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ProblemCode::WrittenNotReadBack,
            "The write was made but could not be read back: read the resource for its result; \
             never send the write again without its Idempotency-Key.",
        );
        problem.id = id;
        problem
    }

    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ProblemCode::InternalError,
            "Internal error. Quote the request_id to support.",
        )
    }

    /// One field refused: `validation_failed` naming it.
    pub fn field(path: impl Into<String>, code: &str, message: impl Into<String>) -> Self {
        let message = message.into();
        let mut problem = Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemCode::ValidationFailed,
            message.clone(),
        );
        problem.errors.push(FieldError {
            path: path.into(),
            code: code.to_owned(),
            message,
        });
        problem
    }

    /// The `validator` rules a body breaks, each at its JSON pointer (`/events/0/code`).
    pub fn invalid_fields(errors: &validator::ValidationErrors) -> Self {
        fn collect(errors: &validator::ValidationErrors, prefix: &str, out: &mut Vec<FieldError>) {
            for (field, kind) in errors.errors() {
                let path = format!("{prefix}/{field}");
                match kind {
                    validator::ValidationErrorsKind::Field(refusals) => {
                        out.extend(refusals.iter().map(|refusal| {
                            FieldError {
                                path: path.clone(),
                                code: "invalid".to_owned(),
                                message: refusal
                                    .message
                                    .as_ref()
                                    .map(|message| message.to_string())
                                    .unwrap_or_else(|| refusal.code.to_string()),
                            }
                        }))
                    }
                    validator::ValidationErrorsKind::Struct(inner) => collect(inner, &path, out),
                    validator::ValidationErrorsKind::List(items) => {
                        for (index, inner) in items {
                            collect(inner, &format!("{path}/{index}"), out);
                        }
                    }
                }
            }
        }
        let mut problem = Self::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemCode::ValidationFailed,
            errors.to_string(),
        );
        collect(errors, "", &mut problem.errors);
        problem.errors.sort_by(|a, b| a.path.cmp(&b.path));
        problem
    }

    /// What the model cannot express, at `path`: refused, never stored differently.
    pub fn not_expressible(path: impl Into<String>, message: impl Into<String>) -> Self {
        let mut problem = Self::field(path, "not_expressible", message);
        problem.code = ProblemCode::NotExpressible;
        problem.kind = format!("{TYPE_BASE}{}", ProblemCode::NotExpressible.as_str());
        problem.title = ProblemCode::NotExpressible.title().to_owned();
        problem
    }

    /// A refusal of the state of what the request names at `path`: `409`, its own code.
    pub fn state_at(
        code: ProblemCode,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        let message = message.into();
        let mut problem = Self::conflict(code, message.clone());
        problem.errors.push(FieldError {
            path: path.into(),
            code: FieldErrorCode::Invalid.as_str().to_owned(),
            message,
        });
        problem
    }

    /// A change refused at the moment `when` asks, at `path` (`/when/type`, `/when/date`).
    pub fn when_refused(path: impl Into<String>, message: impl Into<String>) -> Self {
        let mut problem = Self::field(path, "when_refused", message);
        problem.code = ProblemCode::WhenRefused;
        problem.kind = format!("{TYPE_BASE}{}", ProblemCode::WhenRefused.as_str());
        problem.title = ProblemCode::WhenRefused.title().to_owned();
        problem
    }

    /// A store refusal, its message as the detail of a refused field at `path`; a refused offer
    /// or code at `path` with its own code.
    pub fn at(path: impl Into<String>, error: Report<StoreError>) -> Self {
        let path: String = path.into();
        if let Some(refusal) = OfferRefusal::of(&error) {
            return Self::refused(refusal, store_message(error.current_context()), &path);
        }
        let code = match (ResourceRefusal::of(&error), EntitlementRefusal::of(&error)) {
            (Some(ResourceRefusal::TypeArchived), _)
            | (_, Some(EntitlementRefusal::CreditUnitArchived)) => FieldErrorCode::Archived,
            (_, Some(EntitlementRefusal::CreditUnitNotFound)) => FieldErrorCode::NotFound,
            _ => FieldErrorCode::Invalid,
        };
        let mut problem = Problem::from(error);
        let fielded = matches!(
            problem.code,
            ProblemCode::ValidationFailed
                | ProblemCode::CreditRuleDisagreement
                | ProblemCode::CreditOverageUnpriced
                | ProblemCode::CreditDenyNeedsEnterprise
        );
        if fielded && problem.errors.is_empty() {
            problem.errors.push(FieldError {
                path,
                code: code.as_str().to_owned(),
                message: problem.detail.clone().unwrap_or_default(),
            });
        }
        problem
    }

    /// The pointer a credit-limit refusal of a feature write names: the choice at the limit,
    /// the credit unit, or the code; None for any other refusal.
    pub fn credit_refusal_path<'a>(
        error: &Report<StoreError>,
        at_limit: &'a str,
        credit_unit: &'a str,
    ) -> Option<&'a str> {
        match EntitlementRefusal::of(error)? {
            EntitlementRefusal::CreditRuleDisagreement
            | EntitlementRefusal::CreditOverageUnpriced
            | EntitlementRefusal::CreditDenyNeedsEnterprise => Some(at_limit),
            EntitlementRefusal::CreditUnitArchived | EntitlementRefusal::CreditUnitNotFound => {
                Some(credit_unit)
            }
            EntitlementRefusal::ResourceRequired
            | EntitlementRefusal::NotSubscribed
            | EntitlementRefusal::IdempotencyKeyReused
            | EntitlementRefusal::StaleSet
            | EntitlementRefusal::FeatureCodeTaken => None,
        }
    }

    /// A store refusal of a write naming a resource: at `/resource` when the resource is at
    /// fault, else at `otherwise` (no field when `None`).
    pub fn resource_or(otherwise: Option<&str>, error: Report<StoreError>) -> Self {
        if ResourceAtFault::of(&error) {
            return Self::at("/resource", error);
        }
        match otherwise {
            Some(path) => Self::at(path, error),
            None => Self::from(error),
        }
    }

    /// An offer or a code refused (R-181): `422 validation_failed`, one field error at `pointer`
    /// (`/offer`, `/coupons/<i>`, `/coupon`, a path parameter) with the refusal's code.
    pub fn refused(refusal: OfferRefusal, message: impl Into<String>, pointer: &str) -> Self {
        Self::field(pointer, refusal.field_code(), message)
    }

    /// A unique violation on create read as the code being taken.
    pub fn code_taken(self, code: &str) -> Self {
        if self.code == ProblemCode::AlreadyExists {
            let mut taken = Self::conflict(
                ProblemCode::CodeTaken,
                format!("The code '{code}' is taken"),
            );
            taken.errors.push(FieldError {
                path: "/code".to_owned(),
                code: "duplicate".to_owned(),
                message: format!("The code '{code}' is taken"),
            });
            return taken;
        }
        self
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = self.status();
        debug_assert!(
            self.errors
                .iter()
                .all(|error| FieldErrorCode::documents(&error.code)),
            "a field error code missing from FieldErrorCode: {self:?}"
        );
        if status.is_server_error() {
            log::error!("Responding with HTTP {status}: {self:?}");
        }
        let body = serde_json::to_vec(&self).unwrap_or_default();
        let mut response = (status, body).into_response();
        response.headers_mut().insert(
            http::header::CONTENT_TYPE,
            HeaderValue::from_static(PROBLEM_CONTENT_TYPE),
        );
        if let Some(seconds) = self.retry_after {
            response
                .headers_mut()
                .insert(http::header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}

pub fn store_message(error: &StoreError) -> String {
    match error {
        StoreError::InvalidArgument(message)
        | StoreError::Conflict(message)
        | StoreError::FailedPrecondition(message)
        | StoreError::Forbidden(message)
        | StoreError::ValueNotFound(message) => message.clone(),
        other => other.to_string(),
    }
}

impl From<Report<StoreError>> for Problem {
    fn from(error: Report<StoreError>) -> Self {
        if let Some(RateLimited(message)) = error
            .frames()
            .find_map(|frame| frame.downcast_ref::<RateLimited>())
        {
            return Problem::new(
                StatusCode::TOO_MANY_REQUESTS,
                ProblemCode::RateLimited,
                message.clone(),
            );
        }
        // The store's own claim of the key (a write keyed beside the middleware's) refusing it.
        if error
            .frames()
            .any(|frame| frame.downcast_ref::<IdempotencyKeyReused>().is_some())
        {
            return Problem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ProblemCode::IdempotencyKeyReused,
                crate::v2::idempotency::KEY_REUSED_DETAIL,
            );
        }
        // Another run of the request's key wrote first: this one never writes again.
        if error
            .frames()
            .any(|frame| frame.downcast_ref::<IdempotencyRunCommitted>().is_some())
        {
            return Problem::conflict(
                ProblemCode::IdempotencyResponseLost,
                crate::v2::idempotency::RESPONSE_LOST_DETAIL,
            );
        }
        let context = error.current_context();
        let message = store_message(context);
        match EntitlementRefusal::of(&error) {
            Some(EntitlementRefusal::IdempotencyKeyReused) => {
                return Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    ProblemCode::IdempotencyKeyReused,
                    message,
                );
            }
            Some(EntitlementRefusal::StaleSet) => {
                return Problem::conflict(ProblemCode::StaleSet, message);
            }
            Some(EntitlementRefusal::ResourceRequired) => {
                return Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    ProblemCode::ResourceRequired,
                    message,
                );
            }
            Some(EntitlementRefusal::CreditRuleDisagreement) => {
                return Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    ProblemCode::CreditRuleDisagreement,
                    message,
                );
            }
            Some(EntitlementRefusal::CreditOverageUnpriced) => {
                return Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    ProblemCode::CreditOverageUnpriced,
                    message,
                );
            }
            Some(EntitlementRefusal::CreditDenyNeedsEnterprise) => {
                return Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    ProblemCode::CreditDenyNeedsEnterprise,
                    message,
                );
            }
            Some(EntitlementRefusal::FeatureCodeTaken) => {
                let message = match context {
                    StoreError::DuplicateValue { key: Some(key), .. } => key.clone(),
                    _ => message,
                };
                let mut taken = Problem::conflict(ProblemCode::CodeTaken, message.clone());
                taken.errors.push(FieldError {
                    path: "/code".to_owned(),
                    code: FieldErrorCode::Duplicate.as_str().to_owned(),
                    message,
                });
                return taken;
            }
            // Refused fields: `at` names the field.
            Some(
                EntitlementRefusal::CreditUnitArchived
                | EntitlementRefusal::CreditUnitNotFound
                | EntitlementRefusal::NotSubscribed,
            )
            | None => {}
        }
        match ResourceRefusal::of(&error) {
            Some(ResourceRefusal::KeyClash) => {
                return Problem::conflict(ProblemCode::KeyTaken, message);
            }
            Some(ResourceRefusal::LimitReached) => {
                return Problem::conflict(ProblemCode::ResourceLimitReached, message);
            }
            Some(ResourceRefusal::TypeArchived | ResourceRefusal::HierarchyUnsupported) | None => {}
        }
        if let Some(refusal) = StateRefusal::of(&error) {
            return Problem::conflict(ProblemCode::of_state(refusal), message);
        }
        if PaymentDeclined::of(&error) {
            let reason = error
                .frames()
                .find_map(|frame| frame.downcast_ref::<CustomerFacingMessage>())
                .map_or_else(
                    || "The payment was declined".to_owned(),
                    |CustomerFacingMessage(reason)| reason.clone(),
                );
            return Problem::new(
                StatusCode::PAYMENT_REQUIRED,
                ProblemCode::PaymentDeclined,
                reason,
            );
        }
        if let Some(refusal) = FieldRefusal::of(&error) {
            let (pointer, code) = match refusal {
                FieldRefusal::BankAccountUnknown => {
                    ("/payment_methods/bank_account", FieldErrorCode::NotFound)
                }
                FieldRefusal::BankAccountCurrency => {
                    ("/payment_methods/bank_account", FieldErrorCode::Invalid)
                }
            };
            return Problem::field(pointer, code.as_str(), message);
        }
        // A refusal the handler does not place is the offer's: `/offer` (ADR-0013 §3).
        if let Some(refusal) = OfferRefusal::of(&error) {
            return Problem::refused(refusal, message, "/offer");
        }
        match context {
            StoreError::ValueNotFound(_) => Problem::not_found(store_message(context)),
            // A row a query was sure to find: the resource asked for does not exist.
            StoreError::DatabaseError(_) if context.is_row_not_found() => {
                Problem::not_found("Not found")
            }
            StoreError::DuplicateValue { .. } => {
                Problem::conflict(ProblemCode::AlreadyExists, "It already exists")
            }
            StoreError::Conflict(_) | StoreError::FailedPrecondition(_) => {
                Problem::conflict(ProblemCode::Conflict, store_message(context))
            }
            StoreError::InvalidArgument(_) | StoreError::InvalidPriceComponents(_) => Problem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                ProblemCode::ValidationFailed,
                store_message(context),
            ),
            StoreError::Forbidden(_)
                if error
                    .frames()
                    .any(|frame| frame.downcast_ref::<NotInPlan>().is_some()) =>
            {
                Problem::feature_not_available(store_message(context))
            }
            StoreError::Forbidden(_) => Problem::new(
                StatusCode::FORBIDDEN,
                ProblemCode::Forbidden,
                store_message(context),
            ),
            StoreError::UsageUnavailable
            | StoreError::MeteringNotReady
            | StoreError::DatabaseConnectionError => Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                ProblemCode::Unavailable,
                context.to_string(),
            ),
            // Metering down or late reads as v1 reads it: `503 unavailable`, else internal.
            StoreError::MeteringServiceError => Problem::from(RestApiError::from(error)),
            _ => {
                log::error!("Store error while handling a v2 request: {error:?}");
                Problem::internal()
            }
        }
    }
}

impl From<RestApiError> for Problem {
    fn from(error: RestApiError) -> Self {
        match error {
            RestApiError::InvalidInput(message) | RestApiError::Unprocessable(message) => {
                Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    ProblemCode::ValidationFailed,
                    message,
                )
            }
            RestApiError::NotFound => Problem::not_found(""),
            RestApiError::Conflict => Problem::conflict(ProblemCode::Conflict, ""),
            RestApiError::FailedPrecondition(message) => {
                Problem::conflict(ProblemCode::Conflict, message)
            }
            RestApiError::Unauthorized => {
                Problem::new(StatusCode::UNAUTHORIZED, ProblemCode::Unauthorized, "")
            }
            // v1 refuses a feature the plan lacks with it, and nothing else v2 reaches.
            RestApiError::Forbidden => {
                Problem::feature_not_available("Your plan does not include this feature")
            }
            RestApiError::ForbiddenBecause(message) => {
                Problem::new(StatusCode::FORBIDDEN, ProblemCode::Forbidden, message)
            }
            RestApiError::Denied(message) => Problem::feature_not_available(message),
            RestApiError::RateLimitExceeded(message) => Problem::new(
                StatusCode::TOO_MANY_REQUESTS,
                ProblemCode::RateLimited,
                message,
            ),
            RestApiError::RetryAfter(seconds) => Problem {
                retry_after: Some(seconds),
                ..Problem::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    ProblemCode::RateLimited,
                    format!("Retry after {seconds} seconds"),
                )
            },
            RestApiError::PayloadTooLarge(message) => Problem::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                ProblemCode::PayloadTooLarge,
                message,
            ),
            RestApiError::Unavailable(message) | RestApiError::NotConfigured(message) => {
                Problem::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    ProblemCode::Unavailable,
                    message,
                )
            }
            RestApiError::NotImplemented(message) => Problem::new(
                StatusCode::NOT_IMPLEMENTED,
                ProblemCode::NotImplemented,
                message,
            ),
            other => {
                log::error!("Error while handling a v2 request: {other:?}");
                Problem::internal()
            }
        }
    }
}

macro_rules! from_rejection {
    ($($rejection:ty),+) => {$(
        impl From<$rejection> for Problem {
            fn from(rejection: $rejection) -> Self {
                let status = rejection.status();
                let code = match status {
                    StatusCode::UNPROCESSABLE_ENTITY => ProblemCode::InvalidRequest,
                    other => ProblemCode::of_status(other),
                };
                // A body that does not deserialize is unreadable (400), not a refused field.
                let status = if status == StatusCode::UNPROCESSABLE_ENTITY {
                    StatusCode::BAD_REQUEST
                } else {
                    status
                };
                Problem::new(status, code, rejection.body_text())
            }
        }
    )+};
}
from_rejection!(JsonRejection, PathRejection, BytesRejection);

/// A query string that does not deserialize is a refused parameter, as a `limit` or a cursor out
/// of range is: `422 validation_failed` naming it (`status`, `granularity`, `from`) when the
/// refusal says which; the parameter's own message otherwise.
impl From<QueryRejection> for Problem {
    fn from(rejection: QueryRejection) -> Self {
        let text = rejection.body_text();
        Problem::query_refused(
            text.strip_prefix("Failed to deserialize query string: ")
                .unwrap_or(text.as_str()),
        )
    }
}

impl Problem {
    /// A query string that does not read: `422 validation_failed`, the parameter it names in
    /// `errors`.
    pub fn query_refused(refusal: &str) -> Self {
        let mut problem = Problem::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemCode::ValidationFailed,
            refusal,
        );
        if let Some((parameter, message)) = query_refusal(refusal) {
            problem.errors.push(FieldError {
                path: parameter,
                code: "invalid".to_owned(),
                message,
            });
        }
        problem
    }
}

/// The parameter a query refusal names and what is wrong with it: `status: unknown variant …`
/// (its path, as `serde_path_to_error` writes it, an index into a repeated parameter left out),
/// or `missing field `from``.
fn query_refusal(refusal: &str) -> Option<(String, String)> {
    if let Some((parameter, message)) = refusal.split_once(": ")
        && !parameter.is_empty()
        && parameter
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '[' | ']'))
    {
        let parameter = parameter.split(['[', '.']).next().unwrap_or(parameter);
        return Some((parameter.to_owned(), message.to_owned()));
    }
    let missing = refusal.strip_prefix("missing field `")?.strip_suffix('`')?;
    Some((missing.to_owned(), format!("{missing} is required")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_serializes_as_rfc_9457() {
        let mut problem = Problem::field("/charges/0/prices", "required", "a price is required");
        problem.request_id = Some("req_1".to_owned());
        let json = serde_json::to_value(&problem).unwrap();
        assert_eq!(
            json["type"],
            "https://docs.meteroid.com/api/v2/errors/validation_failed"
        );
        assert_eq!(json["status"], 422);
        assert_eq!(json["code"], "validation_failed");
        assert_eq!(json["errors"][0]["path"], "/charges/0/prices");
        assert_eq!(json["request_id"], "req_1");
    }

    #[test]
    fn every_code_is_listed_once_by_its_wire_name() {
        let mut seen = std::collections::BTreeSet::new();
        for code in ProblemCode::ALL {
            assert_eq!(serde_json::to_value(code).unwrap(), code.as_str());
            assert!(seen.insert(code.as_str()), "{code:?} twice");
        }
    }

    #[test]
    fn a_state_refusal_answers_its_own_code() {
        let refused = StateRefusal::InvoiceNotDraft.report(StoreError::InvalidArgument(
            "Can only edit draft invoices".to_owned(),
        ));
        let problem = Problem::at("/lines", refused);
        assert_eq!(problem.status(), StatusCode::CONFLICT);
        assert_eq!(problem.code, ProblemCode::InvoiceNotDraft);
        assert_eq!(
            problem.kind,
            "https://docs.meteroid.com/api/v2/errors/invoice_not_draft"
        );
        assert!(problem.errors.is_empty());
        let unmarked = Problem::from(Report::new(StoreError::Conflict("busy".to_owned())));
        assert_eq!(unmarked.code, ProblemCode::Conflict);
    }

    /// A decline answers what the customer may read, never the provider's own reason.
    #[test]
    fn a_declined_payment_answers_its_own_code() {
        let declined = Report::new(StoreError::FailedPrecondition(
            "the top-up payment failed: card_declined: do_not_honor (ch_3Px)".to_owned(),
        ))
        .attach_opaque(CustomerFacingMessage("Your card was declined.".to_owned()))
        .attach_opaque(PaymentDeclined);
        let problem = Problem::from(declined);
        assert_eq!(problem.status(), StatusCode::PAYMENT_REQUIRED);
        assert_eq!(problem.code, ProblemCode::PaymentDeclined);
        assert_eq!(problem.detail.as_deref(), Some("Your card was declined."));
        assert_eq!(
            problem.kind,
            "https://docs.meteroid.com/api/v2/errors/payment_declined"
        );
        let busy = Problem::from(Report::new(StoreError::Conflict(
            "this top-up is being retried concurrently; try again".to_owned(),
        )));
        assert_eq!(busy.code, ProblemCode::Conflict);
    }

    #[test]
    fn a_query_refusal_names_its_parameter() {
        assert_eq!(
            query_refusal("status: unknown variant `CREATED`, expected `created` or `expired`"),
            Some((
                "status".to_owned(),
                "unknown variant `CREATED`, expected `created` or `expired`".to_owned()
            ))
        );
        assert_eq!(
            query_refusal("missing field `from`"),
            Some(("from".to_owned(), "from is required".to_owned()))
        );
        assert_eq!(query_refusal("invalid type: expected a map"), None);
    }

    #[test]
    fn a_store_refusal_reads_as_its_problem() {
        let not_found: Problem =
            Report::new(StoreError::ValueNotFound("plan pro".to_owned())).into();
        assert_eq!(not_found.code, ProblemCode::NotFound);
        assert_eq!(not_found.status, 404);
        let duplicate: Problem = Report::new(StoreError::DuplicateValue {
            entity: "db entity",
            key: None,
        })
        .into();
        assert_eq!(duplicate.code_taken("pro").code, ProblemCode::CodeTaken);
    }

    #[test]
    fn a_feature_the_plan_lacks_is_told_apart_from_authorization() {
        let lacking: Problem = Report::new(StoreError::Forbidden("not in plan".to_owned()))
            .attach_opaque(NotInPlan)
            .into();
        assert_eq!(lacking.code, ProblemCode::FeatureNotAvailable);
        assert_eq!(lacking.status, 403);
        let refused: Problem = Report::new(StoreError::Forbidden("not yours".to_owned())).into();
        assert_eq!(refused.code, ProblemCode::Forbidden);
        assert_eq!(
            Problem::from(RestApiError::Forbidden).code,
            ProblemCode::FeatureNotAvailable
        );
    }

    #[test]
    fn a_money_write_without_a_key_names_the_header() {
        let json = serde_json::to_value(Problem::key_required("a key")).unwrap();
        assert_eq!(json["status"], 400);
        assert_eq!(json["code"], "idempotency_key_required");
        assert_eq!(json["errors"][0]["path"], "Idempotency-Key");
        assert_eq!(json["errors"][0]["code"], "required");
    }

    #[test]
    fn every_field_error_code_reads_as_documented() {
        for code in FieldErrorCode::ALL {
            assert_eq!(
                serde_json::to_value(code).unwrap(),
                serde_json::json!(code.as_str())
            );
        }
    }

    #[test]
    fn a_credit_limit_refusal_reads_as_its_code_at_its_field() {
        let unpriced = Problem::at(
            "/type/policy/at_limit",
            EntitlementRefusal::CreditOverageUnpriced.report("no money"),
        );
        assert_eq!(unpriced.code, ProblemCode::CreditOverageUnpriced);
        assert_eq!(unpriced.status, 422);
        assert_eq!(unpriced.errors[0].path, "/type/policy/at_limit");
        assert_eq!(unpriced.errors[0].code, "invalid");
        let deny = Problem::from(EntitlementRefusal::CreditDenyNeedsEnterprise.report("needs"));
        assert_eq!(deny.code, ProblemCode::CreditDenyNeedsEnterprise);
        assert_eq!(deny.status, 422);
        let missing = Problem::at(
            "/type/credit_unit",
            EntitlementRefusal::CreditUnitNotFound.report("Credit unit not found"),
        );
        assert_eq!(missing.code, ProblemCode::ValidationFailed);
        assert_eq!(missing.errors[0].code, "not_found");
        let archived = Problem::at(
            "/type/credit_unit",
            EntitlementRefusal::CreditUnitArchived.report("archived"),
        );
        assert_eq!(archived.errors[0].code, "archived");
        let taken = Problem::from(
            EntitlementRefusal::FeatureCodeTaken.report("The code 'emails' is taken"),
        );
        assert_eq!(taken.code, ProblemCode::CodeTaken);
        assert_eq!(taken.status, 409);
        assert_eq!(taken.errors[0].path, "/code");
        assert_eq!(taken.detail.as_deref(), Some("The code 'emails' is taken"));
        assert_eq!(
            Problem::credit_refusal_path(
                &EntitlementRefusal::CreditRuleDisagreement.report("disagree"),
                "/at",
                "/unit"
            ),
            Some("/at")
        );
    }

    #[test]
    fn a_key_the_store_refuses_for_another_request_reads_as_reused() {
        let reused: Problem = Report::new(StoreError::Conflict(
            "this Idempotency-Key was already used with a different request".to_owned(),
        ))
        .attach_opaque(IdempotencyKeyReused)
        .into();
        assert_eq!(reused.code, ProblemCode::IdempotencyKeyReused);
        assert_eq!(reused.status, 422);
        let conflict: Problem = Report::new(StoreError::Conflict("taken".to_owned())).into();
        assert_eq!(conflict.code, ProblemCode::Conflict);
    }

    fn every_refusal() -> Vec<OfferRefusal> {
        use meteroid_domain::errors::{NotApplicable, NotRedeemable};
        let mut all = vec![
            OfferRefusal::Unavailable,
            OfferRefusal::AlreadyGiven,
            OfferRefusal::AlreadyApplied,
            OfferRefusal::TrialNotApplicable,
            OfferRefusal::CodeUnknown,
            OfferRefusal::CodeAmbiguous,
            OfferRefusal::CodeAlreadyRedeemed,
            OfferRefusal::NotEligible,
        ];
        all.extend(
            [
                NotRedeemable::NotYetValid,
                NotRedeemable::Expired,
                NotRedeemable::Archived,
                NotRedeemable::Disabled,
                NotRedeemable::LimitReached,
            ]
            .map(OfferRefusal::NotRedeemable),
        );
        all.extend(
            [
                NotApplicable::Plan,
                NotApplicable::AddOns,
                NotApplicable::Currency,
                NotApplicable::NoAmountIn,
                NotApplicable::Trial,
                NotApplicable::EndsBefore,
                NotApplicable::NothingWritten,
            ]
            .map(OfferRefusal::NotApplicable),
        );
        all
    }

    /// Rules: R-181, R-173.
    #[test]
    fn every_offer_refusal_answers_a_documented_field_code() {
        for refusal in every_refusal() {
            assert!(
                FieldErrorCode::documents(refusal.field_code()),
                "{refusal:?} answers `{}`, not a FieldErrorCode",
                refusal.field_code()
            );
        }
    }

    /// A `403` names the feature refused, never the gate (ADR-0013 §3).
    #[test]
    fn no_problem_text_names_an_internal_gate() {
        let spec = crate::v2::spec_json(&crate::v2::spec(
            &meteroid_rest_common::spec::EditionSpec::core(),
        ));
        let document = serde_json::to_string(&spec).expect("the document serializes");
        let gate = meteroid_app::features::gates::MULTIPLE_PHASES.as_str();
        for named in [gate, "Subscription phases", "subscription phases"] {
            assert!(!document.contains(named), "the document names `{named}`");
        }
    }

    /// Rules: R-181, R-173.
    #[test]
    fn a_refused_offer_or_code_is_a_field_error_at_its_pointer() {
        let given: Problem = OfferRefusal::AlreadyGiven.report("had it").into();
        assert_eq!(given.code, ProblemCode::ValidationFailed);
        assert_eq!(given.status, 422);
        assert_eq!(given.errors.len(), 1);
        assert_eq!(given.errors[0].path, "/offer", "unplaced, at the offer");
        assert_eq!(given.errors[0].code, "already_redeemed");
        assert_eq!(given.errors[0].message, "had it");
        let expired = Problem::at(
            "/coupons/0",
            OfferRefusal::NotRedeemable(meteroid_domain::errors::NotRedeemable::Expired)
                .report("Coupon WINTER20 has expired"),
        );
        assert_eq!(expired.errors[0].path, "/coupons/0");
        assert_eq!(expired.errors[0].code, "not_redeemable");
        assert_eq!(
            expired.detail.as_deref(),
            Some("Coupon WINTER20 has expired")
        );
        let applied = Problem::refused(OfferRefusal::AlreadyApplied, "applied", "grant_id");
        let json = serde_json::to_value(&applied).unwrap();
        assert_eq!(json["code"], "validation_failed");
        assert_eq!(
            json["errors"][0],
            serde_json::json!({
                "path": "grant_id", "code": "already_applied", "message": "applied"
            })
        );
    }
}
