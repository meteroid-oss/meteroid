use chrono::NaiveDateTime;
use common_domain::ids::{CustomerId, QuoteDraftId, QuoteId, TenantId, UserId};
use diesel_models::quote_drafts::{QuoteDraftRow, QuoteDraftSummaryRow};

/// Editor state saved as the user types, so a reload or an expired session loses nothing. The
/// payload is the web editor's own format, opaque to the server.
#[derive(Debug, Clone)]
pub struct QuoteDraft {
    pub id: QuoteDraftId,
    pub tenant_id: TenantId,
    pub quote_id: Option<QuoteId>,
    /// Set on the draft of a quote not created yet: one per customer.
    pub customer_id: Option<CustomerId>,
    pub created_by: UserId,
    pub updated_by: Option<UserId>,
    pub label: Option<String>,
    pub payload: serde_json::Value,
    pub payload_version: i32,
    pub version: i32,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

impl From<QuoteDraftRow> for QuoteDraft {
    fn from(row: QuoteDraftRow) -> Self {
        Self {
            id: row.id,
            tenant_id: row.tenant_id,
            quote_id: row.quote_id,
            customer_id: row.customer_id,
            created_by: row.created_by,
            updated_by: row.updated_by,
            label: row.label,
            payload: row.payload,
            payload_version: row.payload_version,
            version: row.version,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

/// A draft without its payload, for listing.
#[derive(Debug, Clone)]
pub struct QuoteDraftSummary {
    pub id: QuoteDraftId,
    pub customer_id: Option<CustomerId>,
    pub customer_name: Option<String>,
    pub updated_by: Option<UserId>,
    pub label: Option<String>,
    pub version: i32,
    pub updated_at: NaiveDateTime,
}

impl From<QuoteDraftSummaryRow> for QuoteDraftSummary {
    fn from(row: QuoteDraftSummaryRow) -> Self {
        Self {
            id: row.id,
            customer_id: row.customer_id,
            customer_name: row.customer_name,
            updated_by: row.updated_by,
            label: row.label,
            version: row.version,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Debug, Clone)]
pub struct QuoteDraftSave {
    /// `None` starts a draft; a draft is otherwise found by `quote_id`, else by `customer_id`.
    pub id: Option<QuoteDraftId>,
    pub quote_id: Option<QuoteId>,
    /// The customer of a quote not created yet; ignored with `quote_id`.
    pub customer_id: Option<CustomerId>,
    /// The version the editor loaded; `None` only when starting a draft.
    pub expected_version: Option<i32>,
    pub label: Option<String>,
    pub payload: serde_json::Value,
    pub payload_version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuoteDraftDeleteOutcome {
    /// Deleted, or already gone.
    Deleted,
    /// Saved since the version the caller saw: kept.
    Changed,
}

#[derive(Debug, Clone)]
pub enum QuoteDraftSaveOutcome {
    Saved(QuoteDraft),
    /// Someone saved a newer version, or the customer already has another draft: the editor gets
    /// it back to reload or overwrite.
    Conflict(QuoteDraft),
}
