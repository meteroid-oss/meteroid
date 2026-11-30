use axum::Json;
use axum::response::{IntoResponse, Response};
use error_stack::Report;
use hyper::StatusCode;
use meteroid_domain::errors::StoreError;
use meteroid_rest_common::error::{ErrorCode, RestErrorResponse};

#[derive(Debug, thiserror::Error, PartialEq, Clone)]
pub enum AdapterWebhookError {
    #[error("Endpoint is not registered")]
    UnknownEndpointId,
    #[error("Connector was deleted")]
    ConnectorDeleted,
    #[error("Provider not supported : {0}")]
    ProviderNotSupported(String),
    #[error("Failed to decode body")]
    BodyDecodingFailed,
    #[error("Webhook payload too large")]
    PayloadTooLarge,
    #[error("Webhook event type not supported : {0}")]
    EventTypeNotSupported(String),
    #[error("Failed to verify webhook signature")]
    SignatureVerificationFailed,
    #[error("Failed to verify webhook signature")]
    SignatureNotFound,
    #[error("Failed to archive in object store")]
    ObjectStoreUnreachable,
    #[error("Database error")]
    DatabaseError,
    #[error("Event is missing metadata : {0}")]
    MissingMetadata(String),
    #[error("Invalid metadata")]
    InvalidMetadata,
    #[error("Error in payment provider")]
    ProviderError,
    #[error("Error in store")]
    StoreError,
}

impl AdapterWebhookError {
    /// Only transient failures (DB, provider fetch) are retried via pgmq; everything else is acked
    /// so a bad event can't block the queue.
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::ProviderError
                | Self::StoreError
                | Self::DatabaseError
                | Self::ObjectStoreUnreachable
        )
    }
}

impl IntoResponse for AdapterWebhookError {
    fn into_response(self) -> Response {
        let status = match self {
            AdapterWebhookError::UnknownEndpointId => StatusCode::NOT_FOUND,
            // Tells providers that retry on errors (Stripe) this endpoint is gone for good.
            AdapterWebhookError::ConnectorDeleted => StatusCode::GONE,
            AdapterWebhookError::ProviderNotSupported(_) => StatusCode::NOT_IMPLEMENTED,
            AdapterWebhookError::BodyDecodingFailed => StatusCode::BAD_REQUEST,
            AdapterWebhookError::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            AdapterWebhookError::EventTypeNotSupported(_) => StatusCode::BAD_REQUEST,
            AdapterWebhookError::SignatureVerificationFailed => StatusCode::FORBIDDEN,
            AdapterWebhookError::SignatureNotFound => StatusCode::BAD_REQUEST,
            AdapterWebhookError::InvalidMetadata => StatusCode::BAD_REQUEST,
            AdapterWebhookError::MissingMetadata(_) => StatusCode::BAD_REQUEST,
            AdapterWebhookError::ObjectStoreUnreachable => StatusCode::INTERNAL_SERVER_ERROR,
            AdapterWebhookError::DatabaseError => StatusCode::INTERNAL_SERVER_ERROR,
            AdapterWebhookError::ProviderError => StatusCode::INTERNAL_SERVER_ERROR,
            AdapterWebhookError::StoreError => StatusCode::INTERNAL_SERVER_ERROR,
        };

        let error_message = match status {
            StatusCode::INTERNAL_SERVER_ERROR => {
                "Internal server error. Please refer to logs or support.".to_string()
            }
            _ => format!("{self}"),
        };
        (status, error_message).into_response()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Clone)]
pub enum WorkerError {
    #[error("Failed to update currency rates")]
    CurrencyRatesUpdateError,
    #[error("Failed to cleanup checkout sessions")]
    CheckoutSessionCleanupError,
}

#[derive(Debug, thiserror::Error)]
pub enum InvoicingRenderError {
    #[error("Failed to initialize invoice rendering service")]
    InitializationError,
    #[error("Invalid currency value: {0}")]
    InvalidCurrency(String),
    #[error("Failed to render invoice")]
    RenderError,
    #[error("Failed to generate pdf")]
    PdfError,
    #[error("Failed to store invoice document")]
    StorageError,
    #[error("Failed to load data to render invoice")]
    StoreError,
    #[error("The invoice does not satisfy the e-invoicing standard it is issued under")]
    EInvoicingError,
}

#[allow(unused)]
#[derive(Debug, thiserror::Error, Clone)]
pub enum RestApiError {
    #[error("Object store error")]
    ObjectStoreError,
    #[error("Failed to load image")]
    ImageLoadingError,
    #[error("Unauthorized")]
    Unauthorized,
    #[error("Internal server error")]
    StoreError,
    #[error("Forbidden")]
    Forbidden,
    /// A `403` that says why.
    #[error("{0}")]
    ForbiddenBecause(String),
    /// A 403 for a feature the organization's plan lacks.
    #[error("{0}")]
    Denied(String),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    /// Well-formed input the API refuses (`422`).
    #[error("{0}")]
    Unprocessable(String),
    #[error("Resource not found")]
    NotFound,
    #[error("Conflict")]
    Conflict,
    #[error("{0}")]
    FailedPrecondition(String),
    #[error("Service not configured: {0}")]
    NotConfigured(String),
    #[error("Service unavailable: {0}")]
    Unavailable(String),
    #[error("Feature not implemented: {0}")]
    NotImplemented(String),
    #[error("Database error: {0}")]
    DatabaseError(String),
    #[error("External service error: {0}")]
    ExternalServiceError(String),
    #[error("Rate limit exceeded. {0}")]
    RateLimitExceeded(String),
    /// A limit counted within the request; its 429 carries `Retry-After`.
    #[error("Rate limit exceeded. Retry after {0} seconds")]
    RetryAfter(u64),
    /// A batch larger than one request may count against its limit (`413`): split, not retried.
    #[error("{0}")]
    PayloadTooLarge(String),
    /// An entitlement refusal answered with its own `code`.
    #[error("{1}")]
    Refused(meteroid_domain::errors::EntitlementRefusal, String),
}

impl IntoResponse for RestApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self {
            RestApiError::ObjectStoreError => (
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::InternalServerError,
            ),
            RestApiError::ImageLoadingError => (
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::InternalServerError,
            ),
            RestApiError::Unauthorized => (StatusCode::UNAUTHORIZED, ErrorCode::Unauthorized),
            RestApiError::Forbidden
            | RestApiError::ForbiddenBecause(_)
            | RestApiError::Denied(_) => (StatusCode::FORBIDDEN, ErrorCode::Forbidden),
            RestApiError::InvalidInput(_) => (StatusCode::BAD_REQUEST, ErrorCode::BadRequest),
            RestApiError::Unprocessable(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, ErrorCode::BadRequest)
            }
            RestApiError::StoreError => (
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::InternalServerError,
            ),
            RestApiError::NotFound => (StatusCode::NOT_FOUND, ErrorCode::NotFound),
            RestApiError::Conflict => (StatusCode::CONFLICT, ErrorCode::Conflict),
            RestApiError::FailedPrecondition(_) => (StatusCode::CONFLICT, ErrorCode::Conflict),
            RestApiError::NotConfigured(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::InternalServerError,
            ),
            RestApiError::Unavailable(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::InternalServerError,
            ),
            RestApiError::NotImplemented(_) => {
                (StatusCode::NOT_IMPLEMENTED, ErrorCode::InternalServerError)
            }
            RestApiError::DatabaseError(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                ErrorCode::InternalServerError,
            ),
            RestApiError::ExternalServiceError(_) => {
                (StatusCode::BAD_GATEWAY, ErrorCode::InternalServerError)
            }
            RestApiError::RateLimitExceeded(_) | RestApiError::RetryAfter(_) => {
                (StatusCode::TOO_MANY_REQUESTS, ErrorCode::TooManyRequests)
            }
            RestApiError::PayloadTooLarge(_) => {
                (StatusCode::PAYLOAD_TOO_LARGE, ErrorCode::BadRequest)
            }
            RestApiError::Refused(refusal, _) => {
                use meteroid_domain::errors::EntitlementRefusal as R;
                match refusal {
                    R::ResourceRequired => (StatusCode::BAD_REQUEST, ErrorCode::ResourceRequired),
                    R::NotSubscribed => (StatusCode::BAD_REQUEST, ErrorCode::NotSubscribed),
                    R::IdempotencyKeyReused => {
                        (StatusCode::CONFLICT, ErrorCode::IdempotencyKeyReused)
                    }
                    R::StaleSet => (StatusCode::CONFLICT, ErrorCode::StaleSet),
                    // v1 answers these as it answered them before they had a code.
                    R::CreditRuleDisagreement
                    | R::CreditOverageUnpriced
                    | R::CreditUnitArchived
                    | R::CreditUnitNotFound
                    | R::CreditDenyNeedsEnterprise => {
                        (StatusCode::BAD_REQUEST, ErrorCode::BadRequest)
                    }
                    R::FeatureCodeTaken => (StatusCode::CONFLICT, ErrorCode::Conflict),
                }
            }
        };

        // 4xx are logged with request context at the call site / middleware
        if status.is_server_error() {
            log::error!("Responding with HTTP {status}: {self:?}");
        } else {
            log::debug!("Responding with HTTP {status}: {self:?}");
        }

        let error_message = match status {
            StatusCode::INTERNAL_SERVER_ERROR => {
                "Internal server error. Please refer to logs or support.".to_string()
            }
            _ => format!("{self}"),
        };
        let error_body = Json(RestErrorResponse {
            code,
            message: error_message,
        });

        let mut response = (status, error_body).into_response();
        if let RestApiError::RetryAfter(seconds) = self {
            response
                .headers_mut()
                .insert(http::header::RETRY_AFTER, http::HeaderValue::from(seconds));
        }
        response
    }
}

impl From<Report<StoreError>> for RestApiError {
    fn from(err: Report<StoreError>) -> Self {
        {
            use meteroid_domain::errors::EntitlementRefusal as R;
            match (R::of(&err), err.current_context()) {
                (
                    Some(
                        refusal @ (R::ResourceRequired
                        | R::NotSubscribed
                        | R::IdempotencyKeyReused
                        | R::StaleSet),
                    ),
                    StoreError::Conflict(message) | StoreError::InvalidArgument(message),
                ) => return RestApiError::Refused(refusal, message.clone()),
                // A capability of the edition, refused as the request's.
                (Some(R::CreditDenyNeedsEnterprise), StoreError::FailedPrecondition(message)) => {
                    return RestApiError::InvalidInput(message.clone());
                }
                _ => {}
            }
        }
        if let (Some(_), StoreError::InvalidArgument(message)) = (
            meteroid_domain::errors::TrialRefusal::of(&err),
            err.current_context(),
        ) {
            return RestApiError::Unprocessable(message.clone());
        }
        match err.current_context() {
            StoreError::ValueNotFound(_) => RestApiError::NotFound,
            StoreError::DuplicateValue { .. } => RestApiError::Conflict,
            StoreError::InvalidArgument(msg) => RestApiError::InvalidInput(msg.clone()),
            StoreError::UsageUnavailable
            | StoreError::MeteringNotReady
            | StoreError::DatabaseConnectionError => {
                RestApiError::Unavailable(err.current_context().to_string())
            }
            // Metering down, or not answering in time (ingestion, event corrections, reads):
            // unavailable, retried, never an internal error.
            _ if err.downcast_ref::<tonic::Status>().is_some_and(|status| {
                matches!(
                    status.code(),
                    tonic::Code::Unavailable | tonic::Code::DeadlineExceeded
                )
            }) =>
            {
                log::warn!("Upstream service unavailable while handling REST request: {err:?}");
                RestApiError::Unavailable("please retry later".to_string())
            }
            _ => {
                // the response body only exposes an opaque 500, so keep the
                // full error chain (attachments + source location) in the logs
                log::error!("Store error while handling REST request: {err:?}");
                RestApiError::StoreError
            }
        }
    }
}

/// A store error as the gRPC status every service answers: the caller's mistakes and refusals
/// keep their message, anything else is logged and answered `INTERNAL` with `context`.
pub fn store_status(context: &str, report: &Report<StoreError>) -> tonic::Status {
    use tonic::Status;
    match report.current_context() {
        StoreError::InvalidArgument(message) => Status::invalid_argument(message.clone()),
        StoreError::ValueNotFound(message) => Status::not_found(message.clone()),
        StoreError::FailedPrecondition(message) | StoreError::Conflict(message) => {
            Status::failed_precondition(message.clone())
        }
        StoreError::Forbidden(message) => Status::permission_denied(message.clone()),
        StoreError::DuplicateValue { entity, key } => Status::already_exists(match key {
            Some(key) => format!("{entity} '{key}' already exists"),
            None => format!("{entity} already exists"),
        }),
        StoreError::UsageUnavailable
        | StoreError::MeteringNotReady
        | StoreError::DatabaseConnectionError => {
            Status::unavailable(format!("{context}: {}", report.current_context()))
        }
        _ => {
            log::error!("{context}: {report:?}");
            Status::internal(context.to_string())
        }
    }
}

impl From<tonic::Status> for RestApiError {
    fn from(status: tonic::Status) -> Self {
        match status.code() {
            tonic::Code::NotFound => RestApiError::NotFound,
            tonic::Code::AlreadyExists => RestApiError::Conflict,
            tonic::Code::InvalidArgument => {
                RestApiError::InvalidInput(status.message().to_string())
            }
            tonic::Code::Unauthenticated => RestApiError::Unauthorized,
            tonic::Code::PermissionDenied if status.message().is_empty() => RestApiError::Forbidden,
            tonic::Code::PermissionDenied => RestApiError::Denied(status.message().to_string()),
            tonic::Code::Unavailable => RestApiError::Unavailable("please retry later".to_string()),
            code => {
                log::error!(
                    "gRPC error while handling REST request: {code:?} {}",
                    status.message()
                );
                RestApiError::StoreError
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ObjectStoreError {
    #[error("Failed to parse url")]
    InvalidUrl,
    #[error("Error saving object to object store")]
    SaveError,
    #[error("Error loading object from object store")]
    LoadError,
    #[error("Error signing url from object store")]
    SignedUrlError,
    #[error("Unsupported object store: {0}")]
    UnsupportedStore(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_errors_map_to_their_status() {
        let unavailable = Report::new(tonic::Status::unavailable("metering is down"))
            .change_context(StoreError::MeteringServiceError);
        assert!(matches!(
            RestApiError::from(unavailable),
            RestApiError::Unavailable(_)
        ));
        let late = Report::new(tonic::Status::deadline_exceeded("ingest_events timed out"))
            .change_context(StoreError::MeteringServiceError);
        assert!(matches!(
            RestApiError::from(late),
            RestApiError::Unavailable(_)
        ));
        let other = Report::new(tonic::Status::internal("boom"))
            .change_context(StoreError::MeteringServiceError);
        assert!(matches!(
            RestApiError::from(other),
            RestApiError::StoreError
        ));
        let gated = RestApiError::from(tonic::Status::permission_denied("Not in your plan."));
        assert!(matches!(&gated, RestApiError::Denied(message) if message == "Not in your plan."));
        assert_eq!(gated.into_response().status(), StatusCode::FORBIDDEN);
        assert!(matches!(
            RestApiError::from(tonic::Status::permission_denied("")),
            RestApiError::Forbidden
        ));
        let pool = Report::new(StoreError::DatabaseConnectionError);
        let error = RestApiError::from(pool);
        assert!(matches!(error, RestApiError::Unavailable(_)));
        assert_eq!(
            error.into_response().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn store_errors_map_to_one_grpc_status() {
        let code = |error: StoreError| store_status("ctx", &Report::new(error)).code();
        assert_eq!(
            code(StoreError::InvalidArgument("x".into())),
            tonic::Code::InvalidArgument
        );
        assert_eq!(
            code(StoreError::ValueNotFound("x".into())),
            tonic::Code::NotFound
        );
        assert_eq!(
            code(StoreError::FailedPrecondition("x".into())),
            tonic::Code::FailedPrecondition
        );
        assert_eq!(
            code(StoreError::Conflict("x".into())),
            tonic::Code::FailedPrecondition
        );
        assert_eq!(
            code(StoreError::Forbidden("x".into())),
            tonic::Code::PermissionDenied
        );
        assert_eq!(
            code(StoreError::DuplicateValue {
                entity: "rate card",
                key: Some("api".into()),
            }),
            tonic::Code::AlreadyExists
        );
        assert_eq!(code(StoreError::UsageUnavailable), tonic::Code::Unavailable);
        assert_eq!(code(StoreError::BillingError), tonic::Code::Internal);
        let message = store_status("ctx", &Report::new(StoreError::CryptError("key".into())));
        assert_eq!(message.message(), "ctx");
    }
}
