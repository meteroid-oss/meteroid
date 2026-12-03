use crate::entitlements::model::Entitlement;
use crate::products::model::ProductFeeTypeEnum;
use common_domain::ids::{AddOnId, PriceId, ProductId, string_serde, string_serde_opt};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_rest_common::model::{PaginatedRequest, PaginationResponse};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use validator::Validate;

// ── Response ───────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AddOn {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: AddOnId,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub product_id: ProductId,
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub price_id: PriceId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee_type: Option<ProductFeeTypeEnum>,
    pub self_serviceable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_instances_per_subscription: Option<i32>,
    pub created_at: ApiDateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<ApiDateTime>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub entitlements: Vec<Entitlement>,
}

// ── Requests ───────────────────────────────────────────────────

#[derive(Clone, Debug, Deserialize, Validate, ToSchema)]
pub struct CreateAddOnRequest {
    #[validate(length(min = 1))]
    pub name: String,
    #[serde(with = "string_serde")]
    pub product_id: ProductId,
    #[serde(with = "string_serde")]
    pub price_id: PriceId,
    /// How the add-on bills its product. When absent, as the charges its price or product is
    /// linked to bill it, else as its pricing tells (a rate, a one-time fee, a credit pack, seats
    /// of the quantity the product names); required when that stays ambiguous. An add-on
    /// charging per seat has one instance at most.
    #[serde(default)]
    pub fee_structure: Option<crate::products::model::ProductFeeStructure>,
    pub description: Option<String>,
    #[serde(default)]
    pub self_serviceable: bool,
    pub max_instances_per_subscription: Option<i32>,
}

#[derive(Clone, Debug, Deserialize, Validate, ToSchema)]
pub struct UpdateAddOnRequest {
    #[validate(length(min = 1))]
    pub name: Option<String>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub description: Option<Option<String>>,
    #[serde(default, with = "string_serde_opt")]
    pub price_id: Option<PriceId>,
    pub self_serviceable: Option<bool>,
    #[serde(default, with = "::serde_with::rust::double_option")]
    pub max_instances_per_subscription: Option<Option<i32>>,
}

// ── List ────────────────────────────────────────────────────────

#[derive(Clone, Debug, Deserialize, Validate, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AddOnListRequest {
    #[serde(flatten)]
    #[validate(nested)]
    pub pagination: PaginatedRequest,
    pub search: Option<String>,
    pub currency: Option<String>,
    /// Include archived add-ons in the results (default: false)
    #[serde(default)]
    pub include_archived: bool,
    /// Sort order. Format: `column.direction`. Allowed columns: `name`, `created_at`. Direction: `asc` or `desc`. Default: `created_at.desc`.
    pub order_by: Option<String>,
}

#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AddOnListResponse {
    pub data: Vec<AddOn>,
    pub pagination_meta: PaginationResponse,
}
