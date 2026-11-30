use std::error::Error;

use error_stack::Report;
use thiserror::Error;

use common_grpc_error_as_tonic_macros_impl::ErrorAsTonic;
use meteroid_domain::errors::StoreError;

#[derive(Debug, Error, ErrorAsTonic)]
pub enum ApiTokenApiError {
    #[error("Password hash error: {0}")]
    #[code(Internal)]
    PasswordHashError(String),

    #[error("Invalid argument: {0}")]
    #[code(InvalidArgument)]
    InvalidArgument(String),

    #[error("Not found: {0}")]
    #[code(NotFound)]
    NotFound(String),

    #[error("Store error: {0}")]
    #[code(Internal)]
    StoreError(String, #[source] Box<dyn Error>),
}

impl From<Report<StoreError>> for ApiTokenApiError {
    fn from(value: Report<StoreError>) -> Self {
        if let StoreError::InvalidArgument(msg) = value.current_context() {
            return Self::InvalidArgument(msg.clone());
        }
        if let StoreError::ValueNotFound(msg) = value.current_context() {
            return Self::NotFound(msg.clone());
        }
        let err = Box::new(value.into_error());
        Self::StoreError("Error in api token service".to_string(), err)
    }
}
