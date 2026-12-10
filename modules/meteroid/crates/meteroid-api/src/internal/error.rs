use error_stack::Report;
use std::error::Error;
use thiserror::Error;

use common_grpc_error_as_tonic_macros_impl::ErrorAsTonic;
use meteroid_domain::errors::StoreError;

#[derive(Debug, Error, ErrorAsTonic)]
pub enum InternalApiError {
    #[error("Store error: {0}")]
    #[code(Internal)]
    StoreError(String, #[source] Box<dyn Error>),

    #[error("Not found: {0}")]
    #[code(NotFound)]
    NotFound(String),
}

impl From<Report<StoreError>> for InternalApiError {
    fn from(value: Report<StoreError>) -> Self {
        if value.current_context().is_row_not_found() {
            return Self::NotFound("The requested resource does not exist".to_string());
        }
        let err = Box::new(value.into_error());
        Self::StoreError("Error in api internal service".to_string(), err)
    }
}
