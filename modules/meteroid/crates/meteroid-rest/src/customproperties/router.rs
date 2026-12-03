use crate::AppState;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use common_domain::ids::CustomPropertyDefinitionId;
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use meteroid_app::errors::RestApiError;
use meteroid_rest_common::customproperties::mapping::{domain_to_rest, entity_type_to_domain};
use meteroid_rest_common::customproperties::model::{
    CustomPropertyDefinition, CustomPropertyDefinitionListRequest,
    CustomPropertyDefinitionListResponse,
};
use meteroid_rest_common::error::RestErrorResponse;
use meteroid_rest_common::extract::{ApiPath, ApiQuery, ApiValid};
use meteroid_rest_common::model::PaginationExt;
use meteroid_store::repositories::CustomPropertyDefinitionsInterface;

/// List custom property definitions
#[utoipa::path(
    get,
    tag = "Custom Properties",
    path = "/api/v1/custom-property-definitions",
    params(CustomPropertyDefinitionListRequest),
    responses(
        (status = 200, description = "List of custom property definitions", body = CustomPropertyDefinitionListResponse),
        (status = 401, description = "Unauthorized", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn list_definitions(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    ApiValid(ApiQuery(request)): ApiValid<ApiQuery<CustomPropertyDefinitionListRequest>>,
    State(app_state): State<AppState>,
) -> Result<impl IntoResponse, RestApiError> {
    let entity_type = request.entity_type.map(entity_type_to_domain);
    let defs = app_state
        .store
        .list_custom_property_definitions(
            authorized_state.tenant_id,
            entity_type,
            request.include_archived.unwrap_or(false),
        )
        .await
        .map_err(|e| {
            log::error!("Error handling list_custom_property_definitions: {e}");
            RestApiError::from(e)
        })?;

    let all: Vec<CustomPropertyDefinition> = defs.into_iter().filter_map(domain_to_rest).collect();
    let total = all.len() as u64;
    let page = request.pagination.page.unwrap_or(0) as usize;
    let per_page = request
        .pagination
        .per_page
        .unwrap_or(meteroid_rest_common::model::DEFAULT_PER_PAGE) as usize;
    let data = all
        .into_iter()
        .skip(page * per_page)
        .take(per_page)
        .collect();

    Ok(Json(CustomPropertyDefinitionListResponse {
        data,
        pagination_meta: request
            .pagination
            .into_response(total.div_ceil(per_page as u64) as u32, total),
    }))
}

/// Get a custom property definition
#[utoipa::path(
    get,
    tag = "Custom Properties",
    path = "/api/v1/custom-property-definitions/{id}",
    params(("id" = String, Path, description = "custom property definition ID")),
    responses(
        (status = 200, description = "Custom property definition", body = CustomPropertyDefinition),
        (status = 404, description = "Not found", body = RestErrorResponse),
        (status = 500, description = "Internal error", body = RestErrorResponse),
        (status = 503, description = "Temporarily unavailable; retry shortly", body = RestErrorResponse),
    ),
    security(("bearer_auth" = []))
)]
#[axum::debug_handler]
pub async fn get_definition(
    Extension(authorized_state): Extension<AuthorizedAsTenant>,
    State(app_state): State<AppState>,
    ApiPath(id): ApiPath<CustomPropertyDefinitionId>,
) -> Result<impl IntoResponse, RestApiError> {
    let definition = app_state
        .store
        .get_custom_property_definition(authorized_state.tenant_id, id)
        .await
        .map_err(RestApiError::from)?;
    domain_to_rest(definition)
        .map(Json)
        .ok_or(RestApiError::NotFound)
}
