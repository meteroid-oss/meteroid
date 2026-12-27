use diesel::result::Error;
use diesel_models::errors::DatabaseError;
use error_stack::IntoReport;

/// Attached to a refusal caused by a rate limit, so an API can answer "too many requests".
#[derive(Debug, Clone)]
pub struct RateLimited(pub String);

/// Attached to a `Forbidden` refusing a feature the organization's plan does not include, so API
/// v2 can answer `403 feature_not_available` rather than an authorization's `forbidden`.
#[derive(Debug, Clone, Copy)]
pub struct NotInPlan;

/// Attached to the `Conflict` refusing an Idempotency-Key already used with another request, so
/// API v2 can answer its documented `422 idempotency_key_reused` (v1 keeps its 409).
#[derive(Debug, Clone, Copy)]
pub struct IdempotencyKeyReused;
/// Attached to the `Conflict` aborting a write whose Idempotency-Key another run of the same
/// request already wrote under, so API v2 answers `409 idempotency_response_lost`.
#[derive(Debug, Clone, Copy)]
pub struct IdempotencyRunCommitted;
/// An entitlement refusal the APIs answer with its own code (ADR 0011 §5), attached to the
/// report like `ResourceRefusal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntitlementRefusal {
    ResourceRequired,
    NotSubscribed,
    IdempotencyKeyReused,
    StaleSet,
    /// Features counted from one credit unit disagree on what usage past zero does.
    CreditRuleDisagreement,
    /// Usage past zero in a credit unit would be invoiced at no money.
    CreditOverageUnpriced,
    CreditUnitArchived,
    CreditUnitNotFound,
    FeatureCodeTaken,
    /// Deny access at zero on a credit limit needs the usage controls (the live balance).
    CreditDenyNeedsEnterprise,
}

impl EntitlementRefusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::ResourceRequired => "RESOURCE_REQUIRED",
            Self::NotSubscribed => "NOT_SUBSCRIBED",
            Self::IdempotencyKeyReused => "IDEMPOTENCY_KEY_REUSED",
            Self::StaleSet => "STALE_SET",
            Self::CreditRuleDisagreement => "CREDIT_RULE_DISAGREEMENT",
            Self::CreditOverageUnpriced => "CREDIT_OVERAGE_UNPRICED",
            Self::CreditUnitArchived => "CREDIT_UNIT_ARCHIVED",
            Self::CreditUnitNotFound => "CREDIT_UNIT_NOT_FOUND",
            Self::FeatureCodeTaken => "FEATURE_CODE_TAKEN",
            Self::CreditDenyNeedsEnterprise => "CREDIT_DENY_NEEDS_ENTERPRISE",
        }
    }

    /// The reused key and the stale set are conflicts, a taken code a duplicate (`message` its
    /// key), a capability of the edition a failed precondition, the others invalid arguments.
    pub fn report(self, message: impl Into<String>) -> error_stack::Report<StoreError> {
        let message = message.into();
        let error = match self {
            Self::IdempotencyKeyReused | Self::StaleSet => StoreError::Conflict(message),
            Self::FeatureCodeTaken => StoreError::DuplicateValue {
                entity: "feature",
                key: Some(message),
            },
            Self::CreditDenyNeedsEnterprise => StoreError::FailedPrecondition(message),
            Self::ResourceRequired
            | Self::NotSubscribed
            | Self::CreditRuleDisagreement
            | Self::CreditOverageUnpriced
            | Self::CreditUnitArchived
            | Self::CreditUnitNotFound => StoreError::InvalidArgument(message),
        };
        error_stack::Report::new(error).attach_opaque(self)
    }

    pub fn of(error: &error_stack::Report<StoreError>) -> Option<Self> {
        error
            .frames()
            .find_map(|f| f.downcast_ref::<Self>())
            .copied()
    }
}

/// A trial refused for what it asks, attached to its `InvalidArgument` so the APIs point at the
/// field it refuses (R-153, R-159).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrialRefusal {
    /// A billed trial: a trial is free.
    Billed,
    /// A trial given once that the customer already had.
    AlreadyHad,
}

impl TrialRefusal {
    pub fn report(self, message: impl Into<String>) -> error_stack::Report<StoreError> {
        error_stack::Report::new(StoreError::InvalidArgument(message.into())).attach_opaque(self)
    }

    pub fn of(error: &error_stack::Report<StoreError>) -> Option<Self> {
        error
            .frames()
            .find_map(|f| f.downcast_ref::<Self>())
            .copied()
    }
}

/// A request's field refused for the value it names, attached to its `InvalidArgument` so API v2
/// answers at the field; v1 and gRPC read the message beneath it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldRefusal {
    /// `payment_methods.bank_account` names no bank account of the tenant.
    BankAccountUnknown,
    /// `payment_methods.bank_account` is in another currency than what it pays.
    BankAccountCurrency,
}

impl FieldRefusal {
    pub fn report(self, message: impl Into<String>) -> error_stack::Report<StoreError> {
        error_stack::Report::new(StoreError::InvalidArgument(message.into())).attach_opaque(self)
    }

    pub fn of(error: &error_stack::Report<StoreError>) -> Option<Self> {
        error
            .frames()
            .find_map(|f| f.downcast_ref::<Self>())
            .copied()
    }
}

/// A payment the provider declined, attached to its error so API v2 answers `402
/// payment_declined` with the customer-safe reason beside it (`CustomerFacingMessage`), never
/// the provider's; v1 and gRPC read the error beneath it unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaymentDeclined;

impl PaymentDeclined {
    pub fn of(error: &error_stack::Report<StoreError>) -> bool {
        error
            .frames()
            .any(|frame| frame.downcast_ref::<Self>().is_some())
    }
}

/// A resource's state refusing a change, attached to its error so API v2 answers a specific
/// `409` code; v1 and gRPC read the error beneath it unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateRefusal {
    InvoiceNotDraft,
    InvoiceNotFinalized,
    CustomerHasLiveSubscriptions,
    SubscriptionEnded,
    SubscriptionChangePending,
}

impl StateRefusal {
    pub fn report(self, error: StoreError) -> error_stack::Report<StoreError> {
        error_stack::Report::new(error).attach_opaque(self)
    }

    pub fn of(error: &error_stack::Report<StoreError>) -> Option<Self> {
        error
            .frames()
            .find_map(|f| f.downcast_ref::<Self>())
            .copied()
    }
}

/// Why an offer, or a code, was not applied (ADR 0019, R-181), attached to its
/// `InvalidArgument`: the APIs answer with its field error code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferRefusal {
    /// Not a live catalog offer.
    Unavailable,
    /// Given once to a customer who already had it (R-173).
    AlreadyGiven,
    /// Already applied to the subscription (R-173).
    AlreadyApplied,
    /// An offer with a trial applied after the subscription's start.
    TrialNotApplicable,
    /// No live coupon has the code.
    CodeUnknown,
    /// Several live coupons match the code, none exactly.
    CodeAmbiguous,
    NotRedeemable(NotRedeemable),
    /// The customer already redeemed a code that is not reusable or gives credit.
    CodeAlreadyRedeemed,
    /// The customer is outside the code's eligibility.
    NotEligible,
    NotApplicable(NotApplicable),
}

/// Why a code cannot be redeemed now, whoever asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotRedeemable {
    NotYetValid,
    Expired,
    /// The coupon, or the offer it gives, is archived.
    Archived,
    Disabled,
    /// Its redemptions, with the checkouts awaiting payment holding it, reached its limit.
    LimitReached,
}

/// Why a code or an offer does not apply to this subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotApplicable {
    Plan,
    AddOns,
    /// A credit in another currency.
    Currency,
    /// A fixed discount with no amount in the currency.
    NoAmountIn,
    /// An offer with a trial on a running subscription.
    Trial,
    /// The subscription ends on or before the discounts' start.
    EndsBefore,
    /// A grant of a subscription not started, with no row written yet.
    NothingWritten,
}

impl OfferRefusal {
    /// The API v2 field error code (`FieldErrorCode`).
    pub fn field_code(&self) -> &'static str {
        match self {
            OfferRefusal::Unavailable | OfferRefusal::CodeUnknown => "not_found",
            OfferRefusal::CodeAmbiguous => "ambiguous",
            OfferRefusal::NotRedeemable(_) => "not_redeemable",
            OfferRefusal::AlreadyGiven | OfferRefusal::CodeAlreadyRedeemed => "already_redeemed",
            OfferRefusal::AlreadyApplied => "already_applied",
            OfferRefusal::NotEligible => "not_eligible",
            OfferRefusal::NotApplicable(_) | OfferRefusal::TrialNotApplicable => "not_applicable",
        }
    }

    /// The API v2 `CouponRefusal.reason`; `NothingWritten` never comes from a code check.
    pub fn reason(&self) -> Option<&'static str> {
        match self {
            OfferRefusal::NotRedeemable(reason) => Some(match reason {
                NotRedeemable::NotYetValid => "not_yet_valid",
                NotRedeemable::Expired => "expired",
                NotRedeemable::Archived => "archived",
                NotRedeemable::Disabled => "disabled",
                NotRedeemable::LimitReached => "limit_reached",
            }),
            OfferRefusal::NotApplicable(reason) => match reason {
                NotApplicable::Plan => Some("plan"),
                NotApplicable::AddOns => Some("add_ons"),
                NotApplicable::Currency => Some("currency"),
                NotApplicable::NoAmountIn => Some("no_amount_in"),
                NotApplicable::Trial => Some("trial"),
                NotApplicable::EndsBefore => Some("ends_before"),
                NotApplicable::NothingWritten => None,
            },
            OfferRefusal::TrialNotApplicable => Some("trial"),
            OfferRefusal::Unavailable
            | OfferRefusal::AlreadyGiven
            | OfferRefusal::AlreadyApplied
            | OfferRefusal::CodeUnknown
            | OfferRefusal::CodeAmbiguous
            | OfferRefusal::CodeAlreadyRedeemed
            | OfferRefusal::NotEligible => None,
        }
    }

    pub fn report(self, message: impl Into<String>) -> error_stack::Report<StoreError> {
        error_stack::Report::new(StoreError::InvalidArgument(message.into())).attach_opaque(self)
    }

    pub fn of(error: &error_stack::Report<StoreError>) -> Option<Self> {
        error
            .frames()
            .find_map(|f| f.downcast_ref::<Self>())
            .copied()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("Initialization Error: {0}")]
    InitializationError(String),
    #[error("DatabaseError: {0:?}")]
    DatabaseError(error_stack::Report<DatabaseError>),
    #[error("ValueNotFound: {0}")]
    ValueNotFound(String),
    #[error("DuplicateValue: {entity} already exists {key:?}")]
    DuplicateValue {
        entity: &'static str,
        key: Option<String>,
    },
    /// The request conflicts with one already recorded under the same identity.
    #[error("Conflict: {0}")]
    Conflict(String),
    #[error("Invalid Argument: {0}")]
    InvalidArgument(String),
    #[error("Forbidden: {0}")]
    Forbidden(String),
    #[error("Timed out while trying to connect to the database")]
    DatabaseConnectionError,
    #[error("Invalid decimal value")]
    InvalidDecimal,
    #[error("Failed to cancel subscription")]
    CancellationError,
    #[error("Failed to insert subscription")]
    InsertError,
    #[error("Failed to compute invoice lines")]
    InvoiceComputationError,
    /// A money invariant broke: the operation stops and alerts, a retry repeats it.
    #[error("A billing invariant does not hold: {0}")]
    BillingInvariantViolated(String),
    #[error("Failed to bill subscription")]
    BillingError,
    #[error("Failed to process price components: {0}")]
    InvalidPriceComponents(String),
    #[error("Failed to serialize/deserialize data: {0}")]
    SerdeError(String, #[source] serde_json::Error),
    #[error("Failed to encrypt/decrypt data")]
    CryptError(String),
    #[error("Login failure")]
    LoginError(String),
    #[error("Registration closed")]
    UserRegistrationClosed(String),
    #[error("Error in metering client")]
    MeteringServiceError,
    #[error("The metering service does not support usage filters yet; retry shortly")]
    MeteringNotReady,
    #[error("Usage could not be read in time; retry shortly")]
    UsageUnavailable,
    #[error("Webhook Service error: {0}")]
    WebhookServiceError(String),
    #[error("Failed to send email")]
    MailServiceError,
    #[error("Error in object store service")]
    ObjectStoreError,
    #[error("Error received from payment provider")]
    PaymentProviderError,
    #[error("Payment failed or pending: {0}")]
    PaymentError(String),
    #[error("OAuth failure: {0}")]
    OauthError(String),
    #[error("Checkout could not complete")]
    CheckoutError,
    #[error("Provider is not connected")]
    ProviderNotConnected,
    #[error("Invalid date value")]
    InvalidDate,
    #[error("Failed to compute taxes")]
    TaxError,
    /// A third-party API answered with an error or could not be reached; names the service.
    #[error("Error received from {0}")]
    ExternalServiceError(String),
    /// The current state doesn't allow the action. The message is fit for the end user.
    #[error("{0}")]
    FailedPrecondition(String),
    /// The connector is a draft, disabled or deleted, so it can't start a payment.
    #[error("{0}")]
    ConnectorNotActive(String),
    /// Credentials were sent to a connector that belongs to another provider: a client bug, or a
    /// page left open while the connection was replaced. Its own variant so the caller can tell
    /// it apart from a typo in a key.
    #[error("These credentials are for {sent:?}, but this connection is a {stored:?} one")]
    ProviderMismatch { sent: String, stored: String },
}

impl StoreError {
    /// The refusal as a person reads it: a refusal's own sentence, without the kind of error
    /// before it; any other error as it displays.
    pub fn message(&self) -> String {
        match self {
            StoreError::InvalidArgument(message)
            | StoreError::Conflict(message)
            | StoreError::FailedPrecondition(message)
            | StoreError::Forbidden(message)
            | StoreError::ValueNotFound(message) => message.clone(),
            other => other.to_string(),
        }
    }

    /// A row a query expected was not there: the resource asked for does not exist.
    pub fn is_row_not_found(&self) -> bool {
        matches!(
            self,
            StoreError::DatabaseError(db)
                if matches!(db.current_context(), DatabaseError::NotFound)
        )
    }

    pub fn is_payment_error(&self) -> bool {
        matches!(
            self,
            StoreError::PaymentError(_) | StoreError::PaymentProviderError
        )
    }
}

// used in some o2o macros failing to compile, https://github.com/meteroid-oss/meteroid/actions/runs/10921372280/job/30313299862
pub type StoreErrorReport = error_stack::Report<StoreError>;

impl From<DatabaseError> for StoreError {
    fn from(err: DatabaseError) -> Self {
        match err {
            DatabaseError::DatabaseConnectionError => StoreError::DatabaseConnectionError,
            DatabaseError::NotFound => {
                StoreError::ValueNotFound(String::from("db value not found"))
            }
            DatabaseError::UniqueViolation => StoreError::DuplicateValue {
                entity: "db entity",
                key: None,
            },
            DatabaseError::ValidationError(msg) => StoreError::InvalidArgument(msg),
            _ => StoreError::DatabaseError(err.into_report()),
        }
    }
}

impl From<Error> for StoreError {
    fn from(value: Error) -> Self {
        DatabaseError::from(&value).into()
    }
}

// Container type used for transactions
#[derive(Debug)]
pub struct StoreErrorContainer {
    pub error: error_stack::Report<StoreError>,
}

impl From<error_stack::Report<StoreError>> for StoreErrorContainer {
    fn from(error: error_stack::Report<StoreError>) -> Self {
        Self {
            error: error.attach("Transaction failed"),
        }
    }
}

impl From<Error> for StoreErrorContainer {
    fn from(error: Error) -> Self {
        let store_error = StoreError::from(DatabaseError::from(&error));
        Self {
            error: error_stack::Report::from(error).change_context(store_error),
        }
    }
}

impl From<StoreErrorContainer> for error_stack::Report<StoreError> {
    fn from(container: StoreErrorContainer) -> Self {
        container.error
    }
}

#[cfg(test)]
mod tests {
    use super::{NotApplicable, NotRedeemable, OfferRefusal};

    /// Every refusal answers one of the API v2 field error codes (spec §5.2), and a reason only
    /// from the `CouponRefusal.reason` list.
    #[test]
    fn every_offer_refusal_has_a_field_code() {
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
        let codes = [
            "not_found",
            "ambiguous",
            "not_redeemable",
            "already_redeemed",
            "already_applied",
            "not_eligible",
            "not_applicable",
        ];
        let reasons = [
            "not_yet_valid",
            "expired",
            "archived",
            "disabled",
            "limit_reached",
            "plan",
            "add_ons",
            "currency",
            "no_amount_in",
            "trial",
            "ends_before",
        ];
        for refusal in all {
            assert!(codes.contains(&refusal.field_code()), "{refusal:?}");
            assert!(
                refusal
                    .reason()
                    .is_none_or(|reason| reasons.contains(&reason)),
                "{refusal:?}"
            );
            // Exhaustive: a variant added must be listed above.
            match refusal {
                OfferRefusal::Unavailable
                | OfferRefusal::AlreadyGiven
                | OfferRefusal::AlreadyApplied
                | OfferRefusal::TrialNotApplicable
                | OfferRefusal::CodeUnknown
                | OfferRefusal::CodeAmbiguous
                | OfferRefusal::NotRedeemable(_)
                | OfferRefusal::CodeAlreadyRedeemed
                | OfferRefusal::NotEligible
                | OfferRefusal::NotApplicable(_) => {}
            }
        }
        assert_eq!(
            OfferRefusal::NotRedeemable(NotRedeemable::LimitReached).reason(),
            Some("limit_reached")
        );
        assert_eq!(
            OfferRefusal::TrialNotApplicable.field_code(),
            "not_applicable"
        );
    }
}
