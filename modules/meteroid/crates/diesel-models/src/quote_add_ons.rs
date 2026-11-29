use crate::enums::SubscriptionFeeBillingPeriod;
use common_domain::ids::{AddOnId, PriceId, ProductId, QuoteAddOnId, QuoteId};
use diesel::{Identifiable, Insertable, Queryable, Selectable};

#[derive(Queryable, Debug, Identifiable, Selectable)]
#[diesel(table_name = crate::schema::quote_add_on)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct QuoteAddOnRow {
    pub id: QuoteAddOnId,
    pub name: String,
    pub quote_id: QuoteId,
    pub add_on_id: AddOnId,
    pub period: SubscriptionFeeBillingPeriod,
    pub legacy_fee: Option<serde_json::Value>,
    pub product_id: Option<ProductId>,
    pub price_id: Option<PriceId>,
    pub quantity: i32,
    pub description: Option<String>,
    pub sort_order: i32,
    pub discount_percent: Option<rust_decimal::Decimal>,
    pub list_fee: Option<serde_json::Value>,
}

#[derive(Insertable, Debug)]
#[diesel(table_name = crate::schema::quote_add_on)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct QuoteAddOnRowNew {
    pub id: QuoteAddOnId,
    pub name: String,
    pub quote_id: QuoteId,
    pub add_on_id: AddOnId,
    pub period: SubscriptionFeeBillingPeriod,
    pub legacy_fee: Option<serde_json::Value>,
    pub product_id: Option<ProductId>,
    pub price_id: Option<PriceId>,
    pub quantity: i32,
    pub description: Option<String>,
    pub sort_order: i32,
    pub discount_percent: Option<rust_decimal::Decimal>,
    pub list_fee: Option<serde_json::Value>,
}
