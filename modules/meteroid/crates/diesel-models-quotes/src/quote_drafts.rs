use chrono::NaiveDateTime;
use common_domain::ids::{CustomerId, QuoteDraftId, QuoteId, TenantId, UserId};
use diesel::{Identifiable, Insertable, NullableExpressionMethods, Queryable, Selectable};

#[derive(Debug, Clone, Identifiable, Queryable, Selectable)]
#[diesel(table_name = crate::schema::quote_draft)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct QuoteDraftRow {
    pub id: QuoteDraftId,
    pub tenant_id: TenantId,
    pub quote_id: Option<QuoteId>,
    pub created_by: UserId,
    pub updated_by: Option<UserId>,
    pub label: Option<String>,
    pub payload: serde_json::Value,
    pub payload_version: i32,
    pub version: i32,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub customer_id: Option<CustomerId>,
}

/// A draft without its payload, with its customer's name, for listing.
#[derive(Debug, Clone, Queryable, Selectable)]
#[diesel(table_name = crate::schema::quote_draft)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct QuoteDraftSummaryRow {
    pub id: QuoteDraftId,
    pub customer_id: Option<CustomerId>,
    #[diesel(select_expression = crate::schema::customer::name.nullable())]
    #[diesel(select_expression_type = diesel::dsl::Nullable<crate::schema::customer::name>)]
    pub customer_name: Option<String>,
    pub updated_by: Option<UserId>,
    pub label: Option<String>,
    pub version: i32,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = crate::schema::quote_draft)]
pub struct QuoteDraftRowNew {
    pub id: QuoteDraftId,
    pub tenant_id: TenantId,
    pub quote_id: Option<QuoteId>,
    pub created_by: UserId,
    pub updated_by: Option<UserId>,
    pub label: Option<String>,
    pub payload: serde_json::Value,
    pub payload_version: i32,
    pub customer_id: Option<CustomerId>,
}
