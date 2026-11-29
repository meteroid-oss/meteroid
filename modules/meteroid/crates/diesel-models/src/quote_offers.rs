//! The offer a quote states (R-187): the plan's start offer or a catalog one, frozen at publish.
use chrono::{DateTime, Utc};
use common_domain::ids::{OfferId, QuoteId, TenantId};
use diesel::{Insertable, Queryable, Selectable};

#[derive(Debug, Clone, Queryable, Selectable, Insertable)]
#[diesel(table_name = crate::schema::quote_offer)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct QuoteOfferRow {
    pub quote_id: QuoteId,
    pub tenant_id: TenantId,
    /// The catalog offer asked; with `PLAN`, the plan's start offer once frozen (none: NULL).
    pub offer_id: Option<OfferId>,
    /// `{"offer": {...} | null}`, set with `frozen_at`.
    pub offer_snapshot: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    /// `PLAN` or `OFFER`.
    pub asked: String,
    pub frozen_at: Option<DateTime<Utc>>,
}
