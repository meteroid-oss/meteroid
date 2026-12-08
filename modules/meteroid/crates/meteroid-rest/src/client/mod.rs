use crate::AppState;
use crate::openapi::{
    ClientApiDoc, add_problem_rate_limit_responses, apply_sorted_tags,
    discriminate_tagged_variants, label_beta_operations,
};
use axum::response::Response;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod auth;
pub(crate) mod entitlements;
pub(crate) mod feature_requests;
mod legacy;
mod mapping;
pub mod model;
pub(crate) mod public;
mod router;
pub mod v2;

pub use auth::client_auth_middleware;
pub use legacy::{is_v2_3_3_route, legacy_errors};
pub use meteroid_rest_common::client::{AuthorizedAsCustomer, AuthorizedAsPublishable};

/// Routes under this prefix authenticate with a customer portal token or, on the public routes,
/// a publishable key; never a secret API key.
pub const CLIENT_API_PREFIX: &str = "/api/client/";

/// The public routes: the tenant's public data (its pricing pages), read with a publishable key
/// and only with one. Every other client route is the customer's own, read with its token.
const PUBLIC_ROUTE_PREFIXES: &[&str] = &["/api/client/v1/pricing-pages/"];

/// A public route: a `GET` of one resource under a public prefix. Anything else is a customer
/// route, which a publishable key never reaches.
pub fn is_public_route(method: &http::Method, path: &str) -> bool {
    *method == http::Method::GET
        && PUBLIC_ROUTE_PREFIXES.iter().any(|prefix| {
            path.strip_prefix(prefix)
                .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
        })
}

/// Marks the refusal of a browser origin a publishable key does not list.
#[derive(Clone, Copy, Debug)]
pub struct OriginRefused;

/// Outside the CORS layer, which reflects any origin: a refused origin's answer leaves without
/// the headers that would let its page read it.
pub async fn strip_refused_cors(mut response: Response) -> Response {
    if response.extensions().get::<OriginRefused>().is_some() {
        let headers = response.headers_mut();
        headers.remove(http::header::ACCESS_CONTROL_ALLOW_ORIGIN);
        headers.remove(http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS);
        headers.remove(http::header::ACCESS_CONTROL_EXPOSE_HEADERS);
    }
    response
}

/// The browser-facing API, with its own OpenAPI document, which the edition's modules' client
/// operations (`module_doc`) join; an edition that names its own license publishes under it.
pub fn client_api(
    module_doc: utoipa::openapi::OpenApi,
) -> (axum::Router<AppState>, utoipa::openapi::OpenApi) {
    let (router, mut open_api) = OpenApiRouter::with_openapi(ClientApiDoc::openapi())
        .routes(routes!(router::get_customer))
        .routes(routes!(entitlements::get_entitlements))
        .routes(routes!(entitlements::check_entitlement))
        .routes(routes!(entitlements::check_entitlement_by_query))
        .routes(routes!(router::list_subscriptions))
        .routes(routes!(
            feature_requests::list_feature_requests,
            feature_requests::create_feature_request
        ))
        .routes(routes!(public::get_pricing_page))
        .split_for_parts();
    if let Some(license) = module_doc.info.license.clone() {
        open_api.info.license = Some(license);
    }
    open_api.merge(module_doc);
    type_v2_3_3_entitlements(&mut open_api);
    meteroid_rest_common::spec::mark_operations(
        &mut open_api,
        meteroid_rest_common::spec::OperationEdition::Oss,
    );
    add_problem_rate_limit_responses(&mut open_api);
    discriminate_tagged_variants(&mut open_api);
    apply_sorted_tags(&mut open_api);
    label_beta_operations(&mut open_api);
    (router, open_api)
}

/// `ClientEntitlements.data` and the `GET` check typed as v2.3.3 typed them, the server API v1's
/// `EffectiveEntitlement` and `EntitlementCheck`: their schemas join the document, each one whose
/// name a different schema of v2 takes as `V1<name>`.
fn type_v2_3_3_entitlements(open_api: &mut utoipa::openapi::OpenApi) {
    use crate::entitlements::model::{EffectiveEntitlement, EntitlementCheck};
    use utoipa::{PartialSchema, ToSchema};

    let mut v1 = vec![
        (
            EffectiveEntitlement::name().into_owned(),
            EffectiveEntitlement::schema(),
        ),
        (
            EntitlementCheck::name().into_owned(),
            EntitlementCheck::schema(),
        ),
    ];
    EffectiveEntitlement::schemas(&mut v1);
    EntitlementCheck::schemas(&mut v1);
    let mut seen = std::collections::BTreeSet::new();
    v1.retain(|(name, _)| seen.insert(name.clone()));
    let components = open_api.components.get_or_insert_with(Default::default);
    let json = |schema: &utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>| {
        serde_json::to_value(schema).unwrap_or_default()
    };
    let renamed: Vec<(String, String)> = v1
        .iter()
        .filter(|(name, schema)| {
            components
                .schemas
                .get(name)
                .is_some_and(|taken| json(taken) != json(schema))
        })
        .map(|(name, _)| (name.clone(), format!("V1{name}")))
        .collect();
    let reference = |name: &str| format!("#/components/schemas/{name}");
    // A schema whose refs are renamed is rebuilt from its JSON; the others are kept as they are,
    // since one with an untyped (`{}`) property does not read back.
    let rename = |schema: &utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>| {
        let text = json(schema).to_string();
        let mut rewritten = text.clone();
        for (old, new) in &renamed {
            rewritten = rewritten.replace(
                &format!("\"{}\"", reference(old)),
                &format!("\"{}\"", reference(new)),
            );
        }
        if rewritten == text {
            Ok(schema.clone())
        } else {
            serde_json::from_str(&rewritten)
        }
    };
    let name_of = |name: &str| {
        renamed
            .iter()
            .find(|(old, _)| old == name)
            .map_or_else(|| name.to_owned(), |(_, new)| new.clone())
    };
    for (name, schema) in &v1 {
        match rename(schema) {
            Ok(schema) => {
                components.schemas.insert(name_of(name), schema);
            }
            Err(error) => log::warn!("v1's {name} left out of the client document: {error}"),
        }
    }
    let entitlement = reference(&name_of(&EffectiveEntitlement::name()));
    if let Some(listed) = components.schemas.get_mut("ClientEntitlements") {
        let mut value = json(listed);
        let parts: Vec<&mut serde_json::Value> = if value.get("allOf").is_some() {
            value["allOf"]
                .as_array_mut()
                .map(|parts| parts.iter_mut().collect())
                .unwrap_or_default()
        } else {
            vec![&mut value]
        };
        for part in parts {
            if let Some(data) = part.pointer_mut("/properties/data") {
                data["items"] = serde_json::json!({ "$ref": entitlement });
            }
        }
        if let Ok(typed) = serde_json::from_value(value) {
            *listed = typed;
        }
    }
    let check = reference(&name_of(&EntitlementCheck::name()));
    let answered = open_api
        .paths
        .paths
        .get_mut("/api/client/v1/entitlements/{feature}/check")
        .and_then(|item| item.get.as_mut())
        .and_then(|operation| operation.responses.responses.get_mut("200"));
    if let Some(utoipa::openapi::RefOr::T(answered)) = answered {
        answered.content.insert(
            "application/json".to_owned(),
            utoipa::openapi::ContentBuilder::new()
                .schema(Some(utoipa::openapi::Ref::new(check)))
                .build()
                .into(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::is_public_route;
    use http::Method;

    #[test]
    fn only_a_get_of_one_public_resource_is_public() {
        assert!(is_public_route(
            &Method::GET,
            "/api/client/v1/pricing-pages/cloud"
        ));
        for (method, path) in [
            (Method::POST, "/api/client/v1/pricing-pages/cloud"),
            (Method::GET, "/api/client/v1/pricing-pages/"),
            (Method::GET, "/api/client/v1/pricing-pages/cloud/x"),
            (Method::GET, "/api/client/v1/pricing-pages"),
            (Method::GET, "/api/client/v1/customer"),
            (Method::GET, "/api/client/v1/entitlements"),
            (Method::GET, "/api/client/v1/subscriptions"),
            (Method::GET, "/api/client/v1/entitlements/sso/check"),
            (Method::GET, "/api/v2/pricing-pages/cloud"),
            (Method::GET, "/api/client/v2/pricing-pages/cloud"),
        ] {
            assert!(!is_public_route(&method, path), "{method} {path}");
        }
    }

    fn refs<'a>(value: &'a serde_json::Value, out: &mut Vec<&'a str>) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(reference) = map.get("$ref").and_then(serde_json::Value::as_str) {
                    out.push(reference);
                }
                map.values().for_each(|value| refs(value, out));
            }
            serde_json::Value::Array(items) => items.iter().for_each(|value| refs(value, out)),
            _ => {}
        }
    }

    #[test]
    fn the_v2_3_3_list_and_check_are_typed_as_v2_3_3_typed_them() {
        let (_, doc) = super::client_api(utoipa::openapi::OpenApiBuilder::new().build());
        let doc = serde_json::to_value(doc).unwrap();
        let schemas = &doc["components"]["schemas"];
        let data = schemas["ClientEntitlements"]["allOf"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|part| part.pointer("/properties/data"))
            .unwrap();
        assert_eq!(
            data["items"]["$ref"],
            "#/components/schemas/EffectiveEntitlement"
        );
        assert!(schemas["EffectiveEntitlement"]["properties"]["feature"].is_object());
        let check = &doc["paths"]["/api/client/v1/entitlements/{feature}/check"]["get"]["responses"]
            ["200"]["content"]["application/json"]["schema"]["$ref"];
        assert_eq!(check, "#/components/schemas/V1EntitlementCheck");
        assert!(schemas["V1EntitlementCheck"]["properties"]["has_access"].is_object());
        let mut found = Vec::new();
        refs(&doc, &mut found);
        for name in found
            .iter()
            .filter_map(|reference| reference.strip_prefix("#/components/schemas/"))
        {
            assert!(schemas.get(name).is_some(), "{name} resolves");
        }
    }
}
