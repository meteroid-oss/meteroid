use std::error::Error;

use error_stack::Report;
use thiserror::Error;

use common_grpc_error_as_tonic_macros_impl::ErrorAsTonic;
use meteroid_domain::errors::StoreError;

#[derive(Debug, Error, ErrorAsTonic)]
pub enum SubscriptionApiError {
    #[error("Invalid argument: {0}")]
    #[code(InvalidArgument)]
    InvalidArgument(String),

    #[error("Missing argument: {0}")]
    #[code(InvalidArgument)]
    MissingArgument(String),

    #[error("{0}")]
    #[code(FailedPrecondition)]
    FailedPrecondition(String),

    #[error("Failed to retrieve the subscription details: {0}")]
    #[code(Internal)]
    SubscriptionDetailsError(String, #[source] anyhow::Error),

    #[error("Serialization error: {0}")]
    #[code(Internal)]
    SerializationError(String, #[source] serde_json::Error),

    #[error("Store error: {0}")]
    #[code(Internal)]
    StoreError(String, #[source] Box<dyn Error>),
}

impl From<Report<StoreError>> for SubscriptionApiError {
    fn from(value: Report<StoreError>) -> Self {
        let err = value.current_context();
        let coded = |msg: &String| meteroid_grpc_mapping::errors::coded(&value, msg);

        match err {
            StoreError::InvalidArgument(msg) => Self::InvalidArgument(coded(msg)),
            StoreError::ValueNotFound(msg) => Self::InvalidArgument(msg.clone()),
            StoreError::FailedPrecondition(msg) => Self::FailedPrecondition(coded(msg)),
            StoreError::DuplicateValue { entity, key } => {
                let msg = match key {
                    Some(k) => format!("{} with key '{}' already exists", entity, k),
                    None => format!("{} already exists", entity),
                };
                Self::InvalidArgument(msg)
            }
            _ => Self::StoreError(
                "Error in subscription service".to_string(),
                Box::new(value.into_error()),
            ),
        }
    }
}
