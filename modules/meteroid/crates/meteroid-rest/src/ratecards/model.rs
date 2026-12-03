use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What usage no key rates does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, ToSchema, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateCardUnmatched {
    /// The invoice waits until the usage is rated.
    #[default]
    Hold,
    /// The usage is left unbilled, on purpose.
    Ignore,
}
