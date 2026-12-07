//! The public REST API v2 (ADR-0013), served under `/api/v2` beside the frozen v1 by the same
//! binary, with the same API keys and tenants. Its own OpenAPI document is
//! `spec/api/v2/openapi.json`.
//!
//! The conventions every v2 route shares live here: the dated `Meteroid-Version` and the problem
//! responses (`envelope`, outside authentication), `Idempotency-Key` on every POST and the
//! PATCHes listing changes (`idempotency`, inside it), cursor pagination (`pagination`) and `{id_or_code}` paths (`ids`).
//! A new resource adds its router to [`resource_routes`]; an edition's module adds its own
//! (`RestRoutes::v2`), mounted by [`module_routes`] under the same middlewares and published in
//! the edition's v2 document, finished as JSON by [`spec_json`] (`document`).
use crate::AppState;
use meteroid_rest_common::spec::{EditionSpec, OperationEdition, mark_operations};
use std::collections::BTreeMap;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;

pub mod add_ons;
pub mod bounds;
pub mod charges;
pub mod checkout_sessions;
pub mod concepts;
pub mod coupons;
pub mod credit_notes;
pub mod credit_units;
pub mod custom_properties;
pub mod customers;
pub mod document;
pub mod documents;
pub mod entitlements;
pub mod envelope;
pub mod events;
pub mod examples;
pub mod extract;
pub mod feature_requests;
pub mod features;
pub mod idempotency;
pub mod ids;
pub mod invoices;
pub mod invoicing_entities;
pub mod managed_quantities;
pub mod me;
pub mod metrics;
pub mod offers;
pub mod pagination;
pub mod phase_terms;
pub mod plan_entitlements;
pub mod plans;
pub mod price_changes;
pub mod pricing_pages;
pub mod problem;
pub mod product_families;
pub mod products;
pub mod quotes;
pub mod rate_cards;
pub mod references;
pub mod refs;
pub mod resource_types;
pub mod segment;
pub mod subscriptions;
pub mod tenant;
pub mod trials;
pub mod usage;
pub mod version;
pub mod vocab;
pub mod webhook_payloads;
pub mod webhooks;

/// What the v2 renderers read: the store and its services. A request's `AppState` holds them,
/// and so does the webhook worker, which renders payloads in v2's shapes with the GETs' own
/// renderers (`webhook_payloads::Renderer`).
pub trait Reader: Sync {
    fn store(&self) -> &meteroid_store::Store;
    fn services(&self) -> &meteroid_store::Services;
}

impl Reader for AppState {
    fn store(&self) -> &meteroid_store::Store {
        &self.store
    }

    fn services(&self) -> &meteroid_store::Services {
        &self.services
    }
}

/// Core's v2 routers, one per resource, named.
fn resource_routes() -> Vec<(&'static str, OpenApiRouter<AppState>)> {
    vec![
        ("plans", plans::routes()),
        ("products", products::routes()),
        ("product_families", product_families::routes()),
        ("managed_quantities", managed_quantities::routes()),
        ("metrics", metrics::routes()),
        ("rate_cards", rate_cards::routes()),
        ("add_ons", add_ons::routes()),
        ("features", features::routes()),
        ("feature_requests", feature_requests::routes()),
        ("entitlements", entitlements::routes()),
        ("resource_types", resource_types::routes()),
        ("coupons", coupons::routes()),
        ("credit_units", credit_units::routes()),
        ("pricing_pages", pricing_pages::routes()),
        ("subscriptions", subscriptions::routes()),
        ("quotes", quotes::routes()),
        ("customers", customers::routes()),
        ("custom_properties", custom_properties::routes()),
        ("invoices", invoices::routes()),
        ("credit_notes", credit_notes::routes()),
        ("invoicing_entities", invoicing_entities::routes()),
        ("events", events::routes()),
        ("usage", usage::routes()),
        ("checkout_sessions", checkout_sessions::routes()),
        ("webhooks", webhooks::routes()),
        ("me", me::routes()),
        ("tenant", tenant::routes()),
    ]
}

pub fn api_v2_routes() -> OpenApiRouter<AppState> {
    resource_routes()
        .into_iter()
        .fold(OpenApiRouter::new(), |router, (_, routes)| {
            router.merge(routes)
        })
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Meteroid API v2",
        version = "2026-12-04",
        description = "Meteroid's public REST API.\n\n\
            **Versions.** Send `Meteroid-Version: YYYY-MM-DD` to pin a version; without it, \
            the latest (2026-12-04) answers. Responses carry the version and a `Request-Id`.\n\n\
            **Idempotency.** POSTs (and a few PATCHes) take an `Idempotency-Key`: a retry with \
            the same key replays the first response (`Idempotent-Replayed: true`). It is \
            required on writes that move money (`x-idempotency: required`).\n\n\
            **Errors.** RFC 9457 problems (`application/problem+json`) with a `code`.\n\n\
            **Lists.** Paged by cursor (`limit`, `after`), newest first; `order=asc` for oldest \
            first. A filter taking several values repeats the parameter \
            (`?status=active&status=trial_active`).\n\n\
            **Money.** Prices and rates are decimal strings in major units; billed amounts are \
            integers in minor units.\n\n\
            **Enums are open.** New values can appear without a new version: accept a value you \
            do not know.\n\n\
            **Rate limits.** Per tenant environment, shared by its API keys; see the `429` \
            response.",
        contact(name = "Meteroid", url = "https://meteroid.com", email = "hey@meteroid.com"),
        terms_of_service = "https://meteroid.com/terms"
    ),
    external_docs(
        url = "https://docs.meteroid.com/api/v2",
        description = "The API v2 reference and guides"
    ),
    modifiers(&SecurityAddon, &WebhookSignature),
    components(schemas(
        problem::Problem,
        problem::FieldError,
        problem::FieldErrorCode,
        problem::ProblemCode,
        coupons::CouponStatus,
        checkout_sessions::CheckoutStatus,
        subscriptions::model::TrialListParam,
        webhooks::DeliveryStatus,
        pagination::Order,
        usage::Granularity,
        crate::webhooks::out_model::WebhookOutEventTypeEnum
    )),
    tags(
        (name = "Plans", description = "A plan is a price sheet: versions of charges in options, written through a draft and published."),
        (name = "Products", description = "What is sold. How it is billed is each charge's."),
        (name = "Product families", description = "The product lines a catalog is sorted in, each with its pricing page."),
        (name = "Managed quantities", description = "Counts a subscription holds and changes (seats), shared by the charges naming them."),
        (name = "Metrics", description = "What usage is measured by: the usage events of an event code, aggregated. Several metrics may read one event code, each its own way."),
        (name = "Rate cards", description = "Dated rates of a metric's usage by its dimensions, and their history."),
        (name = "Add-ons", description = "A charge sold beside a plan."),
        (name = "Features", description = "What a customer may use (a flag, a limit, a value), its policy and the level it applies per, granted by its defaults, plan versions, add-ons, products, subscriptions and customer overrides."),
        (name = "Entitlements", description = "What a customer may use: its snapshot, the check (the call to make before serving a feature), usage counted by your app, a customer's overrides and a subscription's entitlements; and any row giving a feature a value, whoever it belongs to, with its history (an edit keeps the row's id and adds a version)."),
        (name = "Feature requests", description = "A customer asking for features, a trial of them or more of a limit: from the dashboard, the API, your app, the portal or a self-hosted installation. Accepting one may grant customer overrides; the customer is emailed only with `notify_customer`."),
        (name = "Resources", description = "What a customer has several of (sites, workspaces): types with identifying keys and attributes, one level below the customer. A customer's stored resources are under `/customers/{id_or_external_id}/resources`, tagged here too."),
        (name = "Coupons", description = "Codes customers redeem, each giving a discount or promotional credit of its own, or a catalog offer: for how long, with which plans and add-ons, who may redeem them, and whether a code would be redeemed now."),
        (name = "Credit units", description = "Denominations usage is priced and credit granted in instead of money, each with its selling price per currency."),
        (name = "Pricing pages", description = "A product family's pricing page, priced in one currency and option."),
        (name = "Subscriptions", description = "A customer on a plan: its seats, levels, charges and add-ons, changed now or at the period's end, each change previewed first.\n\n**Which endpoint changes what**\n\n| To change | Call |\n|---|---|\n| Its own fields | `PATCH /subscriptions/{id}` |\n| The plan, option or version, now or at the period's end | `POST …/plan-change` |\n| A managed quantity (seats) | `POST …/quantities/{quantity}` |\n| A usage level | `POST …/levels/{product}` |\n| Its charges and add-ons | `POST …/amendments` |\n| Anything from a given date, several changes at once (Enterprise) | `POST …/phases` |\n| An offer or a coupon (Enterprise) | `POST …/offers`, `POST …/coupons` |\n| End a grant or a coupon early | `POST …/grants/{id}/end`, `POST …/coupons/{coupon}/end` |\n| Its trial | `POST …/trial/extend`, `…/trial/end` |\n| Start one created `activation: manual` | `POST …/activate` |\n| End it | `POST …/cancel`; to ask why and offer to stay first (Enterprise), `POST …/cancellation-flow` |\n| Withdraw a change waiting for its date | `DELETE …/schedule/{id}` (a cancellation: `POST …/cancel/revoke`, the same) |\n\nA change with a `…/preview` twin can be priced there first, nothing written."),
        (name = "Quotes", description = "A proposal a customer signs: a plan with its prices, add-ons, coupons, price schedule and contract term, sent to its signers and converted into the subscription it describes once accepted."),
        (name = "Customers", description = "Who is billed: named by id or by external id, with their addresses, tax and invoicing settings and portal token, and their payment methods. What else is under a customer's path is tagged by what it is: `Entitlements`, `Credits`, `Usage`, `Resources`, `Spend limits`."),
        (name = "Custom properties", description = "The properties a tenant defines on its customers, subscriptions, invoices, credit notes and quotes, which their `custom_properties` are checked against."),
        (name = "Invoices", description = "What a customer is billed: drafts priced as usage comes in, then issued, paid, voided or written off."),
        (name = "Credit notes", description = "What an invoice gives back: to the customer's balance, in money, or as debt cancelled."),
        (name = "Invoicing entities", description = "The legal entities a tenant invoices from, each with its numbering, currency of account and payment providers; a customer's `invoicing.entity` names one. Read only."),
        (name = "Events", description = "Usage events, ingested for metering and billing: 1 to 500 a request, each naming its `customer` by id or external id, its properties strings, numbers or booleans."),
        (name = "Usage", description = "Usage by metric: the tenant's, a customer's (with its costs, events and what no subscription priced) and a subscription's (with its estimate)."),
        (name = "Checkout sessions", description = "A hosted checkout of a plan: the customer pays on its page, which creates the subscription."),
        (name = "Credentials", description = "The calling credentials: their tenant and organization, and the key."),
        (name = "Tenant", description = "The tenant the credentials act on, and the currencies it bills in."),
        (name = "Webhooks", description = "Endpoints receiving signed event payloads, their secrets and deliveries.")
    )
)]
pub struct ApiV2Doc;

struct SecurityAddon;

/// What `bearer_auth` takes, by kind of credentials.
const BEARER_AUTH: &str = "`Authorization: Bearer <credentials>`, one of:\n\
    - a **secret key** (`pv_prod_…`, `pv_sand_…`), from Settings → API keys, for one tenant. \
    A restricted key gets `403 forbidden` outside the resources it is given; \
    `/webhooks/events` needs an unrestricted key. Keep it on a server.\n\
    - an **OAuth access token** of a Connect platform, for its connected account and scopes. \
    Money operations refuse it.\n\n\
    A publishable key (`pk_…`) is refused (`401`). `GET /api/v2/me` describes the credentials.";

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                "bearer_auth",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .description(Some(BEARER_AUTH))
                        .build(),
                ),
            );
    }
}

/// The Webhooks tag's paragraph on verifying a delivery ([`webhooks::SIGNATURE_VERIFICATION`]),
/// after the tag's own text.
struct WebhookSignature;

impl Modify for WebhookSignature {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        for tag in openapi.tags.iter_mut().flatten() {
            if tag.name == "Webhooks" {
                let described = match tag.description.take() {
                    Some(text) => format!("{text}\n\n{}", webhooks::SIGNATURE_VERIFICATION),
                    None => webhooks::SIGNATURE_VERIFICATION.to_owned(),
                };
                tag.description = Some(described);
            }
        }
    }
}

/// Where the Connect module forwards OAuth's protocol endpoints (`/api/v2/oauth/token`…), which
/// authenticate the client in the request, not with an API key.
pub const OAUTH_PREFIX: &str = "/api/v2/oauth/";

/// Core's v2 routes, and the document with the edition's modules' operations merged in.
fn assemble(edition: &EditionSpec) -> (axum::Router<AppState>, utoipa::openapi::OpenApi) {
    let (router, mut open_api) = OpenApiRouter::<AppState>::with_openapi(ApiV2Doc::openapi())
        .merge(api_v2_routes())
        .split_for_parts();
    if let Some(license) = edition.api_v2.info.license.clone() {
        open_api.info.license = Some(license);
    }
    open_api.merge(edition.api_v2.clone());
    // The modules' operations come marked with their edition (`Modules::spec`); core's are oss.
    mark_operations(&mut open_api, OperationEdition::Oss);
    crate::openapi::discriminate_tagged_variants(&mut open_api);
    crate::openapi::apply_sorted_tags(&mut open_api);
    (router, open_api)
}

/// The v2 router, its POSTs idempotent, and its OpenAPI document with the edition's modules'
/// operations.
pub fn api_v2(
    state: AppState,
    edition: &EditionSpec,
) -> (axum::Router<AppState>, utoipa::openapi::OpenApi) {
    let (router, open_api) = assemble(edition);
    let router = router.layer(axum::middleware::from_fn_with_state(
        state,
        idempotency::idempotency,
    ));
    (router, open_api)
}

/// The v2 routes of the edition's modules, their state provided, their POSTs idempotent as
/// core's. The envelope (version, request id, problems) wraps the whole server.
pub fn module_routes(router: axum::Router, state: AppState) -> axum::Router {
    router.layer(axum::middleware::from_fn_with_state(
        state,
        idempotency::idempotency,
    ))
}

/// The v2 document of an edition, as the routes give it; [`spec_json`] finishes it.
pub fn spec(edition: &EditionSpec) -> utoipa::openapi::OpenApi {
    assemble(edition).1
}

/// A v2 document as published and served: beta operations marked as v1's, then finished
/// (`document::finish`).
pub fn spec_json(openapi: &utoipa::openapi::OpenApi) -> serde_json::Value {
    let mut value = crate::openapi::spec_json(openapi);
    if let Some(root) = value.as_object_mut() {
        document::finish(root);
    }
    value
}

/// The v2 document of an edition as published and served: [`spec_json`], with the edition's
/// webhooks in v2's payloads (`document::attach_webhooks`), the entitlement alerts v1 keeps beta
/// included, the routes not released left out (`meteroid_rest_common::unreleased`), the operations
/// not for SDKs or not documented marked (`meteroid_rest_common::visibility`), tagged by concept and
/// the tags grouped (`concepts`).
pub fn published_spec_json(
    openapi: &utoipa::openapi::OpenApi,
    edition: &EditionSpec,
) -> serde_json::Value {
    let mut value = spec_json(openapi);
    if let Some(root) = value.as_object_mut() {
        document::attach_webhooks(root, &crate::openapi::v2_webhooks_root(edition));
        meteroid_rest_common::unreleased::strip_unreleased(root);
        meteroid_rest_common::visibility::mark_visibility(root);
        concepts::tag_by_concept(root);
    }
    value
}

/// The component names two documents give different schemas: two Rust types named alike for
/// utoipa (`ToSchema::name`), of which a merge keeps one and drops the other silently. Within one
/// document the last type registered wins unseen, so each resource's router is compared apart.
pub fn component_name_collisions(documents: &[(&str, &utoipa::openapi::OpenApi)]) -> Vec<String> {
    let mut seen: BTreeMap<String, (String, serde_json::Value)> = BTreeMap::new();
    let mut collisions = Vec::new();
    for (document, openapi) in documents {
        let Some(components) = openapi.components.as_ref() else {
            continue;
        };
        for (name, schema) in &components.schemas {
            let schema = serde_json::to_value(schema).expect("a schema serializes");
            match seen.get(name) {
                Some((first, first_schema)) if *first_schema != schema => {
                    collisions.push(format!("{name}: {first} and {document}"));
                }
                Some(_) => {}
                None => {
                    seen.insert(name.clone(), ((*document).to_owned(), schema));
                }
            }
        }
    }
    collisions
}

/// Core's v2 documents, one per resource and the shared one, compared by
/// [`component_name_collisions`] with an edition's modules'.
pub fn resource_documents() -> Vec<(&'static str, utoipa::openapi::OpenApi)> {
    let mut documents: Vec<(&'static str, utoipa::openapi::OpenApi)> = resource_routes()
        .into_iter()
        .map(|(name, routes)| (name, routes.split_for_parts().1))
        .collect();
    documents.push(("ApiV2Doc", ApiV2Doc::openapi()));
    documents.push((
        "webhook_payloads",
        webhook_payloads::WebhookPayloadsDoc::openapi(),
    ));
    documents
}

/// Refuses to publish an edition's v2 document where two types share a component name: the
/// generators (`openapi-generate`, `openapi-generate-enterprise`) fail instead. Each module's
/// document is compared apart, as their merge keeps one schema of a name silently.
pub fn assert_one_type_per_component(edition: &EditionSpec) {
    let mut documents = resource_documents();
    if edition.api_v2_modules.is_empty() {
        documents.push(("the edition's modules", edition.api_v2.clone()));
    } else {
        documents.extend(
            edition
                .api_v2_modules
                .iter()
                .map(|(module, openapi)| (*module, openapi.clone())),
        );
    }
    let documents: Vec<(&str, &utoipa::openapi::OpenApi)> = documents
        .iter()
        .map(|(name, openapi)| (*name, openapi))
        .collect();
    let collisions = component_name_collisions(&documents);
    assert!(
        collisions.is_empty(),
        "two types share a component name of the v2 document (rename one, or \
         `#[schema(as = …)]`): {collisions:?}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_component_name_is_one_type() {
        assert_one_type_per_component(&EditionSpec::core());
    }

    #[test]
    fn a_name_two_types_give_is_a_collision() {
        use utoipa::openapi::{ComponentsBuilder, ObjectBuilder, OpenApiBuilder, Type};
        let address = |field: &str| {
            let schema = ObjectBuilder::new()
                .property(field, ObjectBuilder::new().schema_type(Type::String));
            OpenApiBuilder::new()
                .components(Some(
                    ComponentsBuilder::new().schema("Address", schema).build(),
                ))
                .build()
        };
        let (customers, documents, subscriptions) = (
            address("postal_code"),
            address("zip_code"),
            address("postal_code"),
        );
        assert_eq!(
            component_name_collisions(&[("customers", &customers), ("invoices", &documents)]),
            vec!["Address: customers and invoices".to_owned()]
        );
        assert!(
            component_name_collisions(&[
                ("customers", &customers),
                ("subscriptions", &subscriptions)
            ])
            .is_empty()
        );
    }
}
