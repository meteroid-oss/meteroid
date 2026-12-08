//! The client API v2 (`/api/client/v2`): what a browser reads and does for the customer of its
//! token, and the tenant's public pages with a publishable key, in API v2's conventions
//! throughout. v1 stays as v2.3.3 shipped it.
use crate::AppState;
use crate::openapi::{
    add_problem_rate_limit_responses, apply_sorted_tags, discriminate_tagged_variants,
    label_beta_operations,
};
use utoipa::Modify;
use utoipa::OpenApi;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod billing;
mod entitlements;
mod feature_requests;
mod invoices;
pub mod model;
mod plan_changes;
mod pricing_pages;
mod subscriptions;

pub const PREFIX: &str = "/api/client/v2/";

/// Routes a publishable key or a customer token both read: anonymously the same for every
/// visitor, with a token for that customer.
const PUBLIC_OR_CUSTOMER_PREFIXES: &[&str] = &["/api/client/v2/pricing-pages/"];

const PUBLIC_OR_CUSTOMER_PATHS: &[&str] = &["/api/client/v2/pricing-page"];

/// A `GET` of one resource under a prefix a publishable key reads.
pub fn is_public_or_customer_route(method: &http::Method, path: &str) -> bool {
    *method == http::Method::GET
        && (PUBLIC_OR_CUSTOMER_PATHS.contains(&path)
            || PUBLIC_OR_CUSTOMER_PREFIXES.iter().any(|prefix| {
                path.strip_prefix(prefix)
                    .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
            }))
}

/// The value of the query parameter `name`, decoded.
pub(crate) fn query_param(raw: Option<&str>, name: &str) -> Option<String> {
    url::form_urlencoded::parse(raw.unwrap_or_default().as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Meteroid Client API",
        description = "The browser-facing API: what a signed-in customer reads and does from your \
            app (its entitlements, subscriptions, invoices, payment methods and wallets), and your \
            public pages (pricing pages) for anyone.\n\n\
            **Credentials.** A customer's routes take a customer token, minted by your backend \
            with `POST /api/v2/customers/{id_or_external_id}/portal-token` (`[\"read\"]` to gate \
            features, every scope to also act) and handed to the browser; refetch it when a \
            request answers `401` with the code `token_expired`. The public routes take a \
            publishable key (`pk_…`), or a customer token for that customer's view. A secret key \
            is refused everywhere.\n\n\
            **Conventions.** API v2's: snake_case, prefixed ids, errors as RFC 9457 problems \
            (`application/problem+json`) with a `code`, lists paged by cursor (`limit`, \
            `after`), `Meteroid-Version: YYYY-MM-DD` to pin a version. Amounts billed are \
            integers in minor units; prices and rates decimal strings."
    ),
    modifiers(&ClientV2SecurityAddon),
    components(schemas(
        crate::v2::problem::Problem,
        crate::v2::problem::FieldError,
        crate::v2::problem::ProblemCode,
        crate::v2::pagination::Order,
    ))
)]
pub struct ClientV2ApiDoc;

struct ClientV2SecurityAddon;

impl Modify for ClientV2SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "customer_token",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some(
                        "A customer token: opaque, minted by your backend with \
                         `POST /api/v2/customers/{id_or_external_id}/portal-token`, whose \
                         answer also gives the API's URL (`api_url`) and when the token expires \
                         (`expires_at`). Reading takes the `read` scope; acting (a `POST` other \
                         than a check) the `manage` scope.",
                    ))
                    .build(),
            ),
        );
        components.add_security_scheme(
            "publishable_key",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .description(Some(
                        "A publishable key (`pk_…`), created in Settings → API keys. Not a \
                         secret: it reads the public routes only, from its allowed origins when \
                         it lists any.",
                    ))
                    .build(),
            ),
        );
    }
}

/// The client API v2 and its document, the edition's modules' client v2 operations joined.
pub fn client_api_v2(
    module_doc: utoipa::openapi::OpenApi,
) -> (axum::Router<AppState>, utoipa::openapi::OpenApi) {
    let (router, mut open_api) = OpenApiRouter::with_openapi(ClientV2ApiDoc::openapi())
        .routes(routes!(billing::get_customer))
        .routes(routes!(billing::list_payment_methods))
        .routes(routes!(billing::list_wallets))
        .routes(routes!(entitlements::get_entitlements))
        .routes(routes!(entitlements::check_entitlement))
        .routes(routes!(entitlements::check_entitlement_by_query))
        .routes(routes!(subscriptions::list_subscriptions))
        .routes(routes!(subscriptions::get_subscription))
        .routes(routes!(subscriptions::get_subscription_usage))
        .routes(routes!(plan_changes::preview_plan_change))
        .routes(routes!(plan_changes::change_plan))
        .routes(routes!(invoices::list_invoices))
        .routes(routes!(invoices::get_invoice))
        .routes(routes!(invoices::download_invoice_pdf))
        .routes(routes!(invoices::create_invoice_payment_link))
        .routes(routes!(
            feature_requests::list_feature_requests,
            feature_requests::create_feature_request
        ))
        .routes(routes!(pricing_pages::get_pricing_page))
        .routes(routes!(pricing_pages::get_default_pricing_page))
        .split_for_parts();
    if let Some(license) = module_doc.info.license.clone() {
        open_api.info.license = Some(license);
    }
    open_api.info.version = crate::v2::version::latest_version().as_header();
    open_api.merge(module_doc);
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

/// The document as published and served: v2's finish (servers, problem responses, version and
/// request-id headers).
pub fn spec_json(open_api: &utoipa::openapi::OpenApi) -> serde_json::Value {
    crate::v2::spec_json(open_api)
}

#[cfg(test)]
mod tests {
    use super::is_public_or_customer_route;
    use http::Method;

    #[test]
    fn only_a_get_of_one_page_takes_either_credential() {
        for path in [
            "/api/client/v2/pricing-pages/cloud",
            "/api/client/v2/pricing-page",
        ] {
            assert!(is_public_or_customer_route(&Method::GET, path), "{path}");
        }
        for (method, path) in [
            (Method::POST, "/api/client/v2/pricing-pages/cloud"),
            (Method::GET, "/api/client/v2/pricing-pages/"),
            (Method::GET, "/api/client/v2/pricing-pages/cloud/x"),
            (Method::GET, "/api/client/v2/customer"),
            (Method::POST, "/api/client/v2/pricing-page"),
            (Method::GET, "/api/client/v2/pricing-page/x"),
            (Method::GET, "/api/client/v1/pricing-pages/cloud"),
        ] {
            assert!(
                !is_public_or_customer_route(&method, path),
                "{method} {path}"
            );
        }
    }
}
