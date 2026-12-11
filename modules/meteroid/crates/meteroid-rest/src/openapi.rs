use crate::invoices::model::InvoiceStatus;
use crate::metrics::model::BillingMetricAggregateEnum;
use crate::products::model::ProductFeeTypeEnum;
use crate::subscriptions::model::SubscriptionStatusEnum;
use crate::webhooks::out_model::{
    CreditGrantSource, CreditGrantType, WebhookOutAlertPeriod, WebhookOutAlertTriggeredEvent,
    WebhookOutAlertTriggeredEventData, WebhookOutAutoTopUpCapReachedEvent,
    WebhookOutAutoTopUpCapReachedEventData, WebhookOutAutoTopUpConsentChangedEvent,
    WebhookOutAutoTopUpConsentChangedEventData, WebhookOutAutoTopUpEvent,
    WebhookOutAutoTopUpEventData, WebhookOutCheckoutPaymentKeptAsCreditEvent,
    WebhookOutCheckoutPaymentKeptAsCreditEventData, WebhookOutCreditGrantExpiredEvent,
    WebhookOutCreditGrantExpiredEventData, WebhookOutCreditGrantUpdatedEvent,
    WebhookOutCreditGrantUpdatedEventData, WebhookOutEntitlementAlertEvent,
    WebhookOutEntitlementAlertEventData, WebhookOutEntitlementAlertLevel,
    WebhookOutEntitlementAlertResource, WebhookOutOverrideEndingEvent,
    WebhookOutOverrideEndingEventData, WebhookOutRenewalMode, WebhookOutRenewalSource,
    WebhookOutRenewalUpcomingEvent, WebhookOutRenewalUpcomingEventData,
    WebhookOutRetentionOfferKind, WebhookOutRetentionOutcome, WebhookOutRetentionSessionEvent,
    WebhookOutRetentionSessionEventData, WebhookOutSpendLimitAlertEvent,
    WebhookOutSpendLimitAlertEventData, WebhookOutSqlScheduledRunEvent,
    WebhookOutSqlScheduledRunEventData, WebhookOutTooManyGroupsEvent,
    WebhookOutTooManyGroupsEventData, WebhookOutTrialEndedEvent, WebhookOutTrialEndedEventData,
    WebhookOutTrialEndingEvent, WebhookOutTrialEndingEventData, WebhookOutTrialOutcome,
    WebhookOutWalletBalanceLowEvent, WebhookOutWalletBalanceLowEventData,
    WebhookOutWalletCreditRecoveredEvent, WebhookOutWalletCreditRecoveredEventData,
    WebhookOutWalletCreditUnrecoveredEvent, WebhookOutWalletCreditUnrecoveredEventData,
    WebhookOutWalletDebitedEvent, WebhookOutWalletDebitedEventData, WebhookOutWalletDepletedEvent,
    WebhookOutWalletDepletedEventData, WebhookOutWalletFundedEvent,
    WebhookOutWalletFundedEventData, WebhookOutWalletRecoveredEvent,
    WebhookOutWalletRecoveredEventData,
};
use crate::webhooks::out_model::{
    CreditNoteStatus, WebhookOutGrantKind, WebhookOutOfferAppliedEvent,
    WebhookOutOfferAppliedEventData, WebhookOutOfferGrantEndReason, WebhookOutOfferGrantEndedEvent,
    WebhookOutOfferGrantEndedEventData, WebhookOutOfferSource, WebhookOutPriceChangeEvent,
    WebhookOutPriceChangeEventData, WebhookOutPriceChangeLine, WebhookOutPriceLineChange,
};
use crate::webhooks::out_model::{
    WebhookOutAddOnEvent, WebhookOutAddOnEventData, WebhookOutCouponEvent,
    WebhookOutCouponEventData, WebhookOutCreditNoteEvent, WebhookOutCreditNoteEventData,
    WebhookOutCustomerEvent, WebhookOutCustomerEventData, WebhookOutEInvoicingFinding,
    WebhookOutEventGroupEnum, WebhookOutEventTypeEnum, WebhookOutInvoiceDocumentsEvent,
    WebhookOutInvoiceDocumentsEventData, WebhookOutInvoiceEvent, WebhookOutInvoiceEventData,
    WebhookOutInvoiceFinalizeFailedEvent, WebhookOutInvoiceFinalizeFailedEventData,
    WebhookOutInvoiceFinalizeFailureReason, WebhookOutMetricEvent, WebhookOutMetricEventData,
    WebhookOutPaymentEvent, WebhookOutPlanEvent, WebhookOutPlanEventData, WebhookOutProductEvent,
    WebhookOutProductEventData, WebhookOutQuoteEvent, WebhookOutQuoteEventData,
    WebhookOutRefundEventData, WebhookOutSubscriptionEvent, WebhookOutSubscriptionEventData,
};
use crate::{AppState, api_routes};
use common_domain::ids::{
    AddOnId, BaseId, BillableMetricId, CouponId, CreditGrantId, CreditNoteId, CustomerId, EventId,
    FeatureId, InvoiceId, LedgerEntryId, OfferGrantId, OfferId, PaymentTransactionId, PlanId,
    ProductFamilyId, ProductId, QuoteId, ResourceId, RolloutId, SpendLimitId, SubscriptionId,
};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_rest_common::model::BillingPeriodEnum;
pub use meteroid_rest_common::spec::EditionSpec;
use strum::IntoEnumIterator;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;

/// Builds the merged spec. Beta webhooks (and their `EventType` values) are left out; beta REST
/// operations are published, labelled as beta.
fn build_spec(edition: &EditionSpec) -> utoipa::openapi::OpenApi {
    build_spec_hiding(edition, |event| event.group().is_beta())
}

/// v2 lists the entitlement alerts, in the v2 model, but not the retired too-many-groups event.
fn hidden_from_v2(event: WebhookOutEventTypeEnum) -> bool {
    match event.group() {
        WebhookOutEventGroupEnum::Entitlement => {
            event == WebhookOutEventTypeEnum::EntitlementTooManyGroups
        }
        group => group.is_beta(),
    }
}

fn build_spec_hiding(
    edition: &EditionSpec,
    hidden: impl Fn(WebhookOutEventTypeEnum) -> bool,
) -> utoipa::openapi::OpenApi {
    let (_router, mut open_api) = assemble(api_routes());
    let schemas_before = referenced_schemas(&open_api);
    merge_edition(&mut open_api, edition);
    remove_hidden_webhooks(&mut open_api, hidden);
    prune_schemas(&mut open_api, &schemas_before);
    add_rate_limit_responses(&mut open_api);
    discriminate_tagged_variants(&mut open_api);
    apply_sorted_tags(&mut open_api);
    label_beta_operations(&mut open_api);

    // Sort tags alphabetically by name
    if let Some(tags) = open_api.tags.as_mut() {
        tags.sort_by(|a, b| a.name.cmp(&b.name));
    }
    open_api
}

/// The REST API of an edition: the core and module routes.
pub fn assemble(
    routes: OpenApiRouter<AppState>,
) -> (axum::Router<AppState>, utoipa::openapi::OpenApi) {
    OpenApiRouter::<AppState>::with_openapi(ApiDoc::openapi())
        .merge(routes)
        .split_for_parts()
}

/// Adds the modules' operations and leaves out the webhooks no module of the edition emits; an
/// edition that names its own license publishes under it. Every operation is marked with the
/// edition serving it (`x-meteroid-edition`). Leaves the unreferenced schemas.
pub fn merge_edition(open_api: &mut utoipa::openapi::OpenApi, edition: &EditionSpec) {
    if let Some(license) = edition.api.info.license.clone() {
        open_api.info.license = Some(license);
    }
    open_api.merge(edition.api.clone());
    // The modules' operations come marked with their edition (`Modules::spec`); core's are oss.
    meteroid_rest_common::spec::mark_operations(
        open_api,
        meteroid_rest_common::spec::OperationEdition::Oss,
    );
    let unemitted = WebhookOutEventTypeEnum::iter()
        .filter(|event| event.needs_module())
        .map(|event| event.to_string())
        .filter(|name| !edition.webhook_events.contains(&name.as_str()))
        .collect::<Vec<_>>();
    remove_webhooks(open_api, &unemitted);
}

/// The served spec of an edition, with the schemas only the webhooks it leaves out referenced.
pub fn edition_spec(edition: &EditionSpec) -> (axum::Router<AppState>, utoipa::openapi::OpenApi) {
    let (router, mut open_api) = assemble(api_routes());
    let schemas_before = referenced_schemas(&open_api);
    merge_edition(&mut open_api, edition);
    prune_schemas(&mut open_api, &schemas_before);
    (router, open_api)
}

/// Promotes `webhooks` out of utoipa's `extensions` bucket into the OpenAPI 3.1 top-level key,
/// which is where the published file's readers expect to find it.
fn promote_webhooks_to_top_level(
    open_api: &utoipa::openapi::OpenApi,
) -> serde_json::Map<String, serde_json::Value> {
    let mut json_value: serde_json::Value = serde_json::from_str(
        &open_api
            .to_pretty_json()
            .expect("Failed to serialize OpenAPI"),
    )
    .expect("Failed to parse OpenAPI JSON");
    order_extensions(&mut json_value);
    let webhooks = json_value
        .get_mut("extensions")
        .and_then(|ext| ext.as_object_mut())
        .and_then(|ext| ext.remove("webhooks"));
    let mut root = match json_value.take() {
        serde_json::Value::Object(map) => map,
        _ => unreachable!("OpenApi always serializes to a JSON object"),
    };
    root.remove("extensions");
    if let Some(webhooks) = webhooks {
        root.insert("webhooks".to_string(), webhooks);
    }
    root
}

/// A served v1 document as JSON, as it is published: webhooks at the top level, beta operations
/// marked, the routes not released left out (`meteroid_rest_common::unreleased`).
pub fn served_spec_json(open_api: &utoipa::openapi::OpenApi) -> serde_json::Value {
    let mut root = promote_webhooks_to_top_level(open_api);
    mark_beta_operations(&mut root);
    meteroid_rest_common::unreleased::strip_unreleased(&mut root);
    serde_json::Value::Object(root)
}

/// The published spec as a JSON object: webhooks at the top level, beta operations marked, the
/// routes not released left out (`meteroid_rest_common::unreleased`).
pub fn published_spec_root(edition: &EditionSpec) -> serde_json::Map<String, serde_json::Value> {
    let mut root = promote_webhooks_to_top_level(&build_spec(edition));
    mark_beta_operations(&mut root);
    meteroid_rest_common::unreleased::strip_unreleased(&mut root);
    root
}

/// The operations of a document, as `METHOD path`, sorted.
pub fn operations(
    root: &serde_json::Map<String, serde_json::Value>,
) -> std::collections::BTreeSet<String> {
    const METHODS: &[&str] = &[
        "get", "put", "post", "delete", "options", "head", "patch", "trace",
    ];
    root.get("paths")
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flatten()
        .flat_map(|(path, item)| {
            item.as_object()
                .into_iter()
                .flatten()
                .filter(|(method, _)| METHODS.contains(&method.as_str()))
                .map(move |(method, _)| format!("{} {path}", method.to_ascii_uppercase()))
        })
        .collect()
}

/// Panics unless the published v1 document of `edition` holds exactly the operations of
/// `frozen`, one `METHOD path` per line: API v1 is frozen at v2.3.3, a new operation goes in v2.
pub fn assert_v1_frozen(edition: &EditionSpec, frozen: &str) {
    let published = operations(&published_spec_root(edition));
    let frozen: std::collections::BTreeSet<String> = frozen
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    let added: Vec<&String> = published.difference(&frozen).collect();
    let removed: Vec<&String> = frozen.difference(&published).collect();
    assert!(
        added.is_empty() && removed.is_empty(),
        "API v1 is frozen at v2.3.3: add new operations to API v2 only.\n\
         Published but not in v2.3.3: {added:#?}\nIn v2.3.3 but not published: {removed:#?}"
    );
}

/// The v1 document whose webhook payloads the v2 document carries (`v2::published_spec_json`).
pub fn v2_webhooks_root(edition: &EditionSpec) -> serde_json::Map<String, serde_json::Value> {
    promote_webhooks_to_top_level(&build_spec_hiding(edition, hidden_from_v2))
}

/// Writes the specs of an edition, whose modules add `edition`, under `dir`.
pub fn generate_spec(edition: EditionSpec, dir: &str) {
    let path = format!("{dir}/api/v1/openapi.json");

    println!("Generating OpenAPI spec {path:?}");

    let mut root = published_spec_root(&edition);

    // The published key order (webhooks last) is what CI diffs against: keep it stable.
    let mut ordered = serde_json::Map::new();
    let key_order = ["openapi", "info", "paths", "components", "tags", "webhooks"];

    for key in key_order {
        if let Some(value) = root.remove(key) {
            ordered.insert(key.to_string(), value);
        }
    }

    // Add any remaining keys not in our order list
    for (key, value) in root.iter() {
        ordered.insert(key.clone(), value.clone());
    }

    let output = serde_json::to_string_pretty(&serde_json::Value::Object(ordered))
        .expect("Failed to serialize OpenAPI");

    std::fs::create_dir_all(format!("{dir}/api/v1")).expect("Unable to create the spec directory");
    write_if_changed(&path, &output);

    // API v2 (ADR-0013): its own document, with the edition's modules' v2 operations, refused
    // when two types share a component name.
    let v2_path = format!("{dir}/api/v2/openapi.json");
    println!("Generating OpenAPI spec {v2_path:?}");
    crate::v2::assert_one_type_per_component(&edition);
    std::fs::create_dir_all(format!("{dir}/api/v2")).expect("Unable to create spec/api/v2");
    write_if_changed(
        &v2_path,
        &serde_json::to_string_pretty(&crate::v2::published_spec_json(
            &crate::v2::spec(&edition),
            &edition,
        ))
        .expect("Failed to serialize the v2 OpenAPI"),
    );

    let client_v2_path = format!("{dir}/client/v2/openapi.json");
    println!("Generating OpenAPI spec {client_v2_path:?}");
    let (_router, client_v2_api) = crate::client::v2::client_api_v2(edition.client_v2.clone());
    std::fs::create_dir_all(format!("{dir}/client/v2")).expect("Unable to create spec/client/v2");
    write_if_changed(
        &client_v2_path,
        &serde_json::to_string_pretty(&crate::client::v2::spec_json(&client_v2_api))
            .expect("Failed to serialize the client v2 OpenAPI"),
    );

    let client_path = format!("{dir}/client/v1/openapi.json");
    println!("Generating OpenAPI spec {client_path:?}");
    let (_router, client_api) = crate::client::client_api(edition.client);
    std::fs::create_dir_all(format!("{dir}/client/v1")).expect("Unable to create spec/client/v1");
    write_if_changed(
        &client_path,
        &serde_json::to_string_pretty(&spec_json(&client_api))
            .expect("Failed to serialize client OpenAPI"),
    );
}

/// Leaves an unchanged spec untouched: crates embed them, and a new mtime alone recompiles them.
fn write_if_changed(path: &str, contents: &str) {
    if std::fs::read_to_string(path).is_ok_and(|current| current == contents) {
        return;
    }
    std::fs::write(path, contents).unwrap_or_else(|e| panic!("Unable to write {path}: {e}"));
}

#[derive(OpenApi)]
#[openapi(
    // The published title, set here since this crate is no longer `meteroid`.
    info(title = "meteroid"),
    modifiers(&SecurityAddon, &WebhooksAddon),
    components(
        schemas(
            WebhookOutCustomerEvent,
        WebhookOutInvoiceEvent,
        WebhookOutInvoiceDocumentsEvent,
        WebhookOutSubscriptionEvent,
        WebhookOutMetricEvent,
        WebhookOutQuoteEvent,
        WebhookOutCreditNoteEvent,
        WebhookOutPlanEvent,
        WebhookOutProductEvent,
        WebhookOutCouponEvent,
        WebhookOutAddOnEvent,
        WebhookOutPaymentEvent,
        WebhookOutWalletFundedEvent,
        WebhookOutWalletDebitedEvent,
        WebhookOutCreditGrantExpiredEvent,
        WebhookOutCreditGrantUpdatedEvent,
        WebhookOutWalletBalanceLowEvent,
        WebhookOutWalletDepletedEvent,
        WebhookOutWalletRecoveredEvent,
        WebhookOutWalletCreditUnrecoveredEvent,
        WebhookOutWalletCreditRecoveredEvent,
        WebhookOutAutoTopUpEvent,
        WebhookOutAutoTopUpConsentChangedEvent,
        WebhookOutAutoTopUpCapReachedEvent,
        WebhookOutEntitlementAlertEvent,
        WebhookOutSpendLimitAlertEvent,
        WebhookOutTooManyGroupsEvent,
        WebhookOutCheckoutPaymentKeptAsCreditEvent,
        WebhookOutRetentionSessionEvent,
        crate::webhooks::out_model::WebhookOutRetentionContactRequestEvent,
        crate::webhooks::out_model::WebhookOutFeatureRequestEvent,
        WebhookOutSqlScheduledRunEvent,
        WebhookOutAlertTriggeredEvent,
        WebhookOutRenewalUpcomingEvent,
        WebhookOutInvoiceFinalizeFailedEvent,
        WebhookOutOverrideEndingEvent,
        WebhookOutTrialEndingEvent,
        crate::webhooks::out_model::WebhookOutWorkflowRunEvent,
        crate::webhooks::out_model::WebhookOutCustomerSignalEvent,
        crate::webhooks::out_model::WebhookOutCustomerActivationEvent,
        WebhookOutTrialEndedEvent,
        WebhookOutOfferAppliedEvent,
        WebhookOutOfferGrantEndedEvent,
        WebhookOutPriceChangeEvent,
      )
    ),
    tags(
        (name = "Webhook Endpoints", description = "Manage outbound webhook endpoints and inspect their deliveries"),
        (name = "Credits", description = "Prepaid credit: a customer's wallets, credit grants, ledger and top-ups. Promotional credit applies before tax like a discount; paid credit applies after tax like a payment."),
        (name = "Credit units", description = "Custom denominations, such as \"credits\", that usage can be priced in and credit granted or sold in, instead of money.")
    )
)]
pub struct ApiDoc;

/// The browser-facing API under `/api/client/v1`, published as its own document.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Meteroid Client API",
        description = "Browser-facing API. The customer's own routes are authenticated with a \
            customer portal token; the public routes (pricing pages) with a publishable key \
            (`pk_…`). It follows API v2's conventions: snake_case, prefixed ids, errors as RFC \
            9457 problems (`application/problem+json`), and `Meteroid-Version: YYYY-MM-DD` to \
            pin a version. The routes of v2.3.3 (`GET /customer`, `/entitlements`, \
            `/subscriptions`) answer as v2.3.3 did, their errors `{code, message}` included."
    ),
    modifiers(&ClientSecurityAddon),
    components(schemas(
        crate::v2::problem::Problem,
        crate::v2::problem::FieldError,
        crate::v2::problem::ProblemCode,
        meteroid_rest_common::error::RestErrorResponse,
        meteroid_rest_common::error::ErrorCode
    ))
)]
pub struct ClientApiDoc;

struct SecurityAddon;

struct ClientSecurityAddon;

struct WebhooksAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        if let Some(components) = openapi.components.as_mut() {
            components.add_security_scheme(
                "bearer_auth",
                SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
            );
        }
    }
}

impl Modify for ClientSecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                "customer_token",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .bearer_format("JWT")
                        .description(Some(
                            "Customer portal token, minted by your backend with \
                             `POST /api/v1/customers/{id_or_alias}/portal-token`. \
                             It needs the `read` scope.",
                        ))
                        .build(),
                ),
            );
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                "publishable_key",
                SecurityScheme::Http(
                    HttpBuilder::new()
                        .scheme(HttpAuthScheme::Bearer)
                        .description(Some(
                            "Publishable key (`pk_…`), created in Settings → API keys. \
                             Read-only and safe in a browser: it reads the public routes only, \
                             from its allowed origins when it lists any.",
                        ))
                        .build(),
                ),
            );
    }
}

/// Tags of routes published as beta, with their tag description: their shape may still change,
/// so each operation says so and carries `x-beta: true` for SDK generators. Their webhooks stay
/// out of the spec (`WebhookOutEventGroupEnum::is_beta`).
const BETA_TAGS: &[(&str, &str)] = &[
    (
        "Checks",
        "Beta: may change before general availability. Whether a customer may consume more of a feature right now.",
    ),
    (
        "Rate cards",
        "Beta: may change before general availability. The rates of a metric's usage by its dimensions (model, token type), a rate per currency for each key, that usage prices name with a multiplier.",
    ),
    (
        "Usage costs",
        "Beta: may change before general availability. A customer's or a subscription's usage events and usage over time, with what they cost.",
    ),
];

const BETA_NOTICE: &str = "Beta: the request and response shapes of this endpoint may change before general availability.";

fn is_beta_tag(name: &str) -> bool {
    BETA_TAGS.iter().any(|(beta, _)| *beta == name)
}

/// Says in each beta operation's description, and in its tag's, that its shape may change. Runs
/// after `apply_sorted_tags`, which lists the tags the operations use.
pub fn label_beta_operations(openapi: &mut utoipa::openapi::OpenApi) {
    for item in openapi.paths.paths.values_mut() {
        for op in [
            item.get.as_mut(),
            item.put.as_mut(),
            item.post.as_mut(),
            item.delete.as_mut(),
            item.options.as_mut(),
            item.head.as_mut(),
            item.patch.as_mut(),
            item.trace.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            let beta = op
                .tags
                .as_ref()
                .is_some_and(|tags| tags.iter().any(|tag| is_beta_tag(tag)));
            if beta
                && !op
                    .description
                    .as_deref()
                    .unwrap_or_default()
                    .contains(BETA_NOTICE)
            {
                op.description = Some(match op.description.take() {
                    Some(description) if !description.trim().is_empty() => {
                        format!("{description}\n\n{BETA_NOTICE}")
                    }
                    _ => BETA_NOTICE.to_owned(),
                });
            }
        }
    }
    for tag in openapi.tags.iter_mut().flatten() {
        if let Some((_, description)) = BETA_TAGS.iter().find(|(name, _)| *name == tag.name) {
            tag.description = Some((*description).to_owned());
        }
    }
}

/// Marks every beta operation, and its tag, with the `x-beta: true` extension.
fn mark_beta_operations(root: &mut serde_json::Map<String, serde_json::Value>) {
    let is_beta = |op: &serde_json::Map<String, serde_json::Value>| {
        op.get("tags")
            .and_then(|tags| tags.as_array())
            .is_some_and(|tags| tags.iter().filter_map(|t| t.as_str()).any(is_beta_tag))
    };
    if let Some(paths) = root.get_mut("paths").and_then(|p| p.as_object_mut()) {
        for item in paths.values_mut().filter_map(|item| item.as_object_mut()) {
            for op in item.values_mut().filter_map(|op| op.as_object_mut()) {
                if is_beta(op) {
                    op.insert("x-beta".to_owned(), serde_json::Value::Bool(true));
                }
            }
        }
    }
    if let Some(tags) = root.get_mut("tags").and_then(|t| t.as_array_mut()) {
        for tag in tags.iter_mut().filter_map(|tag| tag.as_object_mut()) {
            if tag
                .get("name")
                .and_then(|n| n.as_str())
                .is_some_and(is_beta_tag)
            {
                tag.insert("x-beta".to_owned(), serde_json::Value::Bool(true));
            }
        }
    }
}

/// A served spec as JSON, beta operations marked like the published one.
pub fn spec_json(openapi: &utoipa::openapi::OpenApi) -> serde_json::Value {
    let mut value = serde_json::to_value(openapi).expect("Failed to serialize OpenAPI");
    order_extensions(&mut value);
    if let Some(root) = value.as_object_mut() {
        mark_beta_operations(root);
    }
    value
}

/// Puts the `x-` keys of every object last, by name: utoipa keeps extensions in a `HashMap`,
/// which would otherwise order them differently from one generation to the next.
fn order_extensions(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            let mut extensions: Vec<String> = map
                .keys()
                .filter(|key| key.starts_with("x-"))
                .cloned()
                .collect();
            extensions.sort();
            for key in extensions {
                if let Some(extension) = map.shift_remove(&key) {
                    map.insert(key, extension);
                }
            }
            map.values_mut().for_each(order_extensions);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(order_extensions),
        _ => {}
    }
}

fn remove_hidden_webhooks(
    openapi: &mut utoipa::openapi::OpenApi,
    hidden: impl Fn(WebhookOutEventTypeEnum) -> bool,
) {
    let names = WebhookOutEventTypeEnum::iter()
        .filter(|event| hidden(*event))
        .map(|event| event.to_string())
        .collect::<Vec<_>>();
    remove_webhooks(openapi, &names);
}

/// Drops the named webhooks and their `EventType` values.
fn remove_webhooks(openapi: &mut utoipa::openapi::OpenApi, names: &[String]) {
    use utoipa::openapi::{RefOr, Schema};

    if names.is_empty() {
        return;
    }
    if let Some(webhooks) = openapi
        .extensions
        .as_mut()
        .and_then(|extensions| extensions.get_mut("webhooks"))
        .and_then(serde_json::Value::as_object_mut)
    {
        webhooks.retain(|name, _| !names.contains(name));
    }
    if let Some(RefOr::T(Schema::Object(event_type))) = openapi
        .components
        .as_mut()
        .and_then(|components| components.schemas.get_mut("EventType"))
        && let Some(values) = event_type.enum_values.as_mut()
    {
        values.retain(|value| {
            !value
                .as_str()
                .is_some_and(|name| names.iter().any(|n| n == name))
        });
    }
}

/// Schema names reachable through `$ref` from anything outside `components.schemas`.
fn referenced_schemas(openapi: &utoipa::openapi::OpenApi) -> std::collections::BTreeSet<String> {
    use std::collections::BTreeSet;

    fn collect(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, v) in map {
                    match (key.as_str(), v) {
                        ("$ref", serde_json::Value::String(r)) => {
                            if let Some(name) = r.strip_prefix("#/components/schemas/") {
                                out.push(name.to_string());
                            }
                        }
                        _ => collect(v, out),
                    }
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|v| collect(v, out)),
            _ => {}
        }
    }

    let mut root = serde_json::to_value(openapi).expect("Failed to serialize OpenAPI");
    order_extensions(&mut root);
    let schemas = root
        .get_mut("components")
        .and_then(|c| c.as_object_mut())
        .and_then(|c| c.remove("schemas"))
        .unwrap_or_default();

    let mut pending = Vec::new();
    collect(&root, &mut pending);
    let mut seen = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if seen.insert(name.clone())
            && let Some(schema) = schemas.get(&name)
        {
            collect(schema, &mut pending);
        }
    }
    seen
}

/// Drops the schemas that were referenced before beta operations were removed and no longer are.
fn prune_schemas(
    openapi: &mut utoipa::openapi::OpenApi,
    before: &std::collections::BTreeSet<String>,
) {
    let after = referenced_schemas(openapi);
    if let Some(components) = openapi.components.as_mut() {
        components
            .schemas
            .retain(|name, _| after.contains(name) || !before.contains(name));
    }
}

/// Collects all tags used across path operations and sets the top-level `tags`
/// array to a sorted, deduplicated list. Call this **after** routes have been merged.
pub fn apply_sorted_tags(openapi: &mut utoipa::openapi::OpenApi) {
    use std::collections::BTreeSet;
    use utoipa::openapi::tag::TagBuilder;

    // Index existing tags by name so we can preserve their descriptions
    let mut existing: std::collections::HashMap<String, utoipa::openapi::Tag> = openapi
        .tags
        .take()
        .unwrap_or_default()
        .into_iter()
        .map(|t| (t.name.clone(), t))
        .collect();

    let mut tag_names = BTreeSet::new();
    for tag in existing.keys() {
        tag_names.insert(tag.clone());
    }
    for (_, path_item) in openapi.paths.paths.iter() {
        for op in [
            path_item.get.as_ref(),
            path_item.put.as_ref(),
            path_item.post.as_ref(),
            path_item.delete.as_ref(),
            path_item.options.as_ref(),
            path_item.head.as_ref(),
            path_item.patch.as_ref(),
            path_item.trace.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(tags) = &op.tags {
                for tag in tags {
                    tag_names.insert(tag.clone());
                }
            }
        }
    }

    let sorted_tags: Vec<utoipa::openapi::Tag> = tag_names
        .into_iter()
        .map(|name| {
            existing
                .remove(&name)
                .unwrap_or_else(|| TagBuilder::new().name(name).build())
        })
        .collect();

    openapi.tags = Some(sorted_tags);
}

/// Schemas `$ref`'d anywhere other than as a member of a discriminated union's `oneOf`.
fn standalone_schemas(spec: &serde_json::Value) -> std::collections::BTreeSet<String> {
    fn collect(value: &serde_json::Value, out: &mut std::collections::BTreeSet<String>) {
        match value {
            serde_json::Value::Object(map) => {
                let discriminated = map.contains_key("discriminator");
                for (key, v) in map {
                    match (key.as_str(), v) {
                        ("$ref", serde_json::Value::String(r)) => {
                            if let Some(name) = r.strip_prefix("#/components/schemas/") {
                                out.insert(name.to_owned());
                            }
                        }
                        ("oneOf", serde_json::Value::Array(members)) if discriminated => {
                            for member in members.iter().filter_map(|m| m.as_object()) {
                                member
                                    .iter()
                                    .filter(|(k, _)| k.as_str() != "$ref")
                                    .for_each(|(_, v)| collect(v, out));
                            }
                        }
                        _ => collect(v, out),
                    }
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|v| collect(v, out)),
            _ => {}
        }
    }
    let mut out = std::collections::BTreeSet::new();
    collect(spec, &mut out);
    out
}

/// Moves each inline variant of a discriminated union to its own schema, `{Union}{Tag}`, mapped
/// by its tag: a generator reads a payload by the mapping, which names schemas only.
fn name_inline_variants(openapi: &mut utoipa::openapi::OpenApi) {
    use utoipa::openapi::schema::Schema;
    use utoipa::openapi::{Ref, RefOr};

    let Some(components) = openapi.components.as_mut() else {
        return;
    };
    let mut named = Vec::new();
    for (union, schema) in components.schemas.iter_mut() {
        let RefOr::T(Schema::OneOf(one_of)) = schema else {
            continue;
        };
        let Some(discriminator) = one_of.discriminator.as_mut() else {
            continue;
        };
        for item in one_of.items.iter_mut() {
            let RefOr::T(Schema::Object(object)) = item else {
                continue;
            };
            let tag = match object.properties.get(&discriminator.property_name) {
                Some(RefOr::T(Schema::Object(property))) => match property.enum_values.as_deref() {
                    Some([serde_json::Value::String(tag)]) => tag.clone(),
                    _ => continue,
                },
                _ => continue,
            };
            if discriminator.mapping.contains_key(&tag) {
                continue;
            }
            let name = format!("{union}{}", pascal(&tag));
            discriminator
                .mapping
                .insert(tag, format!("#/components/schemas/{name}"));
            let variant = std::mem::replace(item, RefOr::Ref(Ref::from_schema_name(&name)));
            named.push((name, variant));
        }
    }
    components.schemas.extend(named);
}

fn pascal(tag: &str) -> String {
    tag.split(['_', '-'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            let mut chars = lower.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// Declares the tag of every mapped discriminated union on each variant as a required
/// single-value enum, so a payload matches one variant only, as JSON Schema `oneOf` requires.
/// A variant also used outside its union is serialized there without the tag, so it gets none.
pub fn discriminate_tagged_variants(openapi: &mut utoipa::openapi::OpenApi) {
    use utoipa::openapi::RefOr;
    use utoipa::openapi::schema::{ObjectBuilder, Schema, Type};

    name_inline_variants(openapi);
    let standalone =
        standalone_schemas(&serde_json::to_value(&*openapi).expect("the spec serializes"));
    let Some(components) = openapi.components.as_mut() else {
        return;
    };
    let tags: Vec<(String, String, String)> = components
        .schemas
        .values()
        .filter_map(|schema| match schema {
            RefOr::T(Schema::OneOf(one_of)) => one_of.discriminator.as_ref(),
            _ => None,
        })
        .flat_map(|discriminator| {
            discriminator.mapping.iter().map(|(tag, reference)| {
                let variant = reference.rsplit('/').next().unwrap_or(reference);
                (
                    variant.to_owned(),
                    discriminator.property_name.clone(),
                    tag.clone(),
                )
            })
        })
        .filter(|(variant, _, _)| !standalone.contains(variant))
        .collect();
    for (variant, property, tag) in tags {
        if let Some(RefOr::T(Schema::Object(object))) = components.schemas.get_mut(&variant) {
            if !object.required.contains(&property) {
                object.required.push(property.clone());
            }
            object.properties.entry(property).or_insert_with(|| {
                ObjectBuilder::new()
                    .schema_type(Type::String)
                    .enum_values(Some([tag]))
                    .into()
            });
        }
    }
}

/// Adds a `429 Too Many Requests` response to every operation whose path starts
/// with `/api/`. Call this **after** routes have been merged into the `OpenApi`
/// object (i.e. after `split_for_parts()`), because utoipa modifiers run before
/// routes are incorporated and would see an empty path list.
pub fn add_rate_limit_responses(openapi: &mut utoipa::openapi::OpenApi) {
    add_rate_limit_responses_as(openapi, "application/json", "RestErrorResponse");
    declare_error_bodies(openapi);
}

/// Every v1 error answers a `RestErrorResponse`: a body-less error response is given it, and
/// each operation a `default` one, for the statuses it does not list (`422`, `413`, `502`…). A
/// list paged by cursor says so (`x-pagination`), so an SDK pages it whole.
fn declare_error_bodies(openapi: &mut utoipa::openapi::OpenApi) {
    use utoipa::openapi::content::ContentBuilder;
    use utoipa::openapi::response::ResponseBuilder;
    use utoipa::openapi::{Ref, RefOr};

    let content = || {
        ContentBuilder::new()
            .schema(Some(RefOr::Ref(Ref::from_schema_name("RestErrorResponse"))))
            .build()
    };
    let other_error = RefOr::T(
        ResponseBuilder::new()
            .description("Any other error")
            .content("application/json", content())
            .build(),
    );
    for (path, item) in openapi.paths.paths.iter_mut() {
        if !path.starts_with("/api/v1/") {
            continue;
        }
        for operation in [
            item.get.as_mut(),
            item.put.as_mut(),
            item.post.as_mut(),
            item.delete.as_mut(),
            item.patch.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            let responses = &mut operation.responses.responses;
            for (status, response) in responses.iter_mut() {
                let error = status.starts_with('4') || status.starts_with('5');
                if let RefOr::T(response) = response
                    && error
                    && response.content.is_empty()
                {
                    response
                        .content
                        .insert("application/json".to_owned(), RefOr::T(content()));
                }
            }
            responses
                .entry("default".to_owned())
                .or_insert_with(|| other_error.clone());
            let by_cursor = operation.parameters.iter().flatten().any(
                |parameter| matches!(parameter, RefOr::T(parameter) if parameter.name == "cursor"),
            );
            if by_cursor {
                operation
                    .extensions
                    .get_or_insert_with(Default::default)
                    .insert(
                        "x-pagination".to_owned(),
                        serde_json::json!({
                            "cursor": "cursor",
                            "next_cursor": "next_cursor",
                            "items": "data",
                            "limit": "limit"
                        }),
                    );
            }
        }
    }
}

/// As [`add_rate_limit_responses`], the `429` a problem: the client API's.
pub fn add_problem_rate_limit_responses(openapi: &mut utoipa::openapi::OpenApi) {
    add_rate_limit_responses_as(openapi, "application/problem+json", "Problem");
}

fn add_rate_limit_responses_as(
    openapi: &mut utoipa::openapi::OpenApi,
    content_type: &str,
    schema: &str,
) {
    use utoipa::openapi::content::ContentBuilder;
    use utoipa::openapi::response::ResponseBuilder;
    use utoipa::openapi::{Ref, RefOr};

    let rate_limited_response = RefOr::T(
        ResponseBuilder::new()
            .description("Too many requests")
            .content(
                content_type,
                ContentBuilder::new()
                    .schema(Some(RefOr::Ref(Ref::from_schema_name(schema))))
                    .build(),
            )
            .build(),
    );

    for (path, path_item) in openapi.paths.paths.iter_mut() {
        if !path.starts_with("/api/") {
            continue;
        }

        for operation in [
            path_item.get.as_mut(),
            path_item.put.as_mut(),
            path_item.post.as_mut(),
            path_item.delete.as_mut(),
            path_item.options.as_mut(),
            path_item.head.as_mut(),
            path_item.patch.as_mut(),
            path_item.trace.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            operation
                .responses
                .responses
                .entry("429".to_string())
                .or_insert_with(|| rate_limited_response.clone());
        }
    }
}

impl Modify for WebhooksAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use serde_json::json;
        use std::collections::BTreeMap;

        // Build webhook definitions
        let mut webhooks = BTreeMap::new();

        for event in WebhookOutEventTypeEnum::iter() {
            let event_name = event.to_string();
            let description = event.description();
            let group = event.group();

            let example: serde_json::Value = match group {
                WebhookOutEventGroupEnum::Customer => {
                    let event = WebhookOutCustomerEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutCustomerEventData {
                            customer_id: CustomerId::default(),
                            name: "Acme Corporation".to_string(),
                            alias: Some("ACME".to_string()),
                            billing_email: Some("billing@acme.example".to_string()),
                            invoicing_emails: vec!["invoices@acme.example".to_string()],
                            phone: Some("+1-555-0123".to_string()),
                            currency: Some("USD".to_string()),
                            custom_properties: serde_json::json!({ "account_tier": "enterprise" }),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Subscription
                    if event == WebhookOutEventTypeEnum::SubscriptionTrialEndingSoon =>
                {
                    serde_json::to_value(WebhookOutTrialEndingEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutTrialEndingEventData {
                            subscription_id: SubscriptionId::default(),
                            customer_id: CustomerId::default(),
                            trial_end: chrono::NaiveDate::from_ymd_opt(2027, 1, 15)
                                .unwrap_or_default(),
                            free: true,
                            trial_offer_id: Some(
                                "0195f1c2-0000-7000-8000-000000000000".to_string(),
                            ),
                            billing_starts_on: chrono::NaiveDate::from_ymd_opt(2027, 1, 15),
                            has_payment_method: Some(true),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Subscription
                    if event == WebhookOutEventTypeEnum::SubscriptionTrialEnded =>
                {
                    serde_json::to_value(WebhookOutTrialEndedEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutTrialEndedEventData {
                            subscription_id: SubscriptionId::default(),
                            customer_id: CustomerId::default(),
                            trial_end: chrono::NaiveDate::from_ymd_opt(2027, 1, 15)
                                .unwrap_or_default(),
                            outcome: WebhookOutTrialOutcome::Converted,
                            ended_at: Default::default(),
                            trial_offer_id: Some(
                                "0195f1c2-0000-7000-8000-000000000000".to_string(),
                            ),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Subscription
                    if event == WebhookOutEventTypeEnum::OfferApplied =>
                {
                    serde_json::to_value(WebhookOutOfferAppliedEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutOfferAppliedEventData {
                            subscription_id: SubscriptionId::default(),
                            customer_id: CustomerId::default(),
                            offer_id: OfferId::default(),
                            coupon_id: None,
                            source: Some(WebhookOutOfferSource::Plan),
                            grant_ids: vec![OfferGrantId::default()],
                            applied_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Subscription
                    if event == WebhookOutEventTypeEnum::OfferGrantEnded =>
                {
                    serde_json::to_value(WebhookOutOfferGrantEndedEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutOfferGrantEndedEventData {
                            subscription_id: SubscriptionId::default(),
                            customer_id: CustomerId::default(),
                            offer_id: OfferId::default(),
                            grant_id: OfferGrantId::default(),
                            kind: Some(WebhookOutGrantKind::Credit),
                            reason: WebhookOutOfferGrantEndReason::SubscriptionEnded,
                            ended_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Subscription
                    if event == WebhookOutEventTypeEnum::SubscriptionRenewalUpcoming =>
                {
                    serde_json::to_value(WebhookOutRenewalUpcomingEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutRenewalUpcomingEventData {
                            customer_id: CustomerId::default(),
                            subscription_id: SubscriptionId::default(),
                            renewal_date: chrono::NaiveDate::from_ymd_opt(2027, 1, 1)
                                .unwrap_or_default(),
                            mode: WebhookOutRenewalMode::Renewing,
                            source: WebhookOutRenewalSource::Term,
                            days_before: 30,
                            opt_out_deadline: chrono::NaiveDate::from_ymd_opt(2026, 12, 2),
                            auto_renew: Some(true),
                            renewal_months: Some(12),
                            uplift_percent: Some("5".to_string()),
                            notice_days: Some(30),
                            plan_name: "Enterprise".to_string(),
                            currency: "EUR".to_string(),
                            mrr_cents: 250_000,
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Subscription
                    if event.schema_name() == "PriceChangeWebhookEvent" =>
                {
                    serde_json::to_value(WebhookOutPriceChangeEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutPriceChangeEventData {
                            subscription_id: SubscriptionId::default(),
                            customer_id: CustomerId::default(),
                            rollout_id: RolloutId::default(),
                            effective_date: chrono::NaiveDate::from_ymd_opt(2027, 1, 1)
                                .unwrap_or_default(),
                            ramp_from: None,
                            currency: "EUR".to_string(),
                            before_amount: Some(9_900),
                            after_amount: Some(11_900),
                            first_step_amount: None,
                            period_months: 1,
                            lines: vec![WebhookOutPriceChangeLine {
                                name: "Platform fee".to_string(),
                                current: Some(rust_decimal::Decimal::new(9_900, 2)),
                                new: Some(rust_decimal::Decimal::new(11_900, 2)),
                                usage: false,
                                change: WebhookOutPriceLineChange::Repriced,
                            }],
                            occurred_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Subscription => {
                    let event = WebhookOutSubscriptionEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutSubscriptionEventData {
                            subscription_id: SubscriptionId::default(),
                            customer_id: Default::default(),
                            customer_alias: Some("ACME".to_string()),
                            customer_name: "Acme Corporation".to_string(),
                            billing_day_anchor: 1,
                            currency: "EUR".to_string(),
                            currency_provisional: false,
                            trial_duration: None,
                            start_date: Default::default(),
                            end_date: None,
                            billing_start_date: None,
                            plan_name: "default".to_string(),
                            version: 0,
                            created_at: Default::default(),
                            net_terms: 0,
                            invoice_memo: None,
                            invoice_threshold: None,
                            activated_at: None,
                            mrr_cents: 0,
                            period: BillingPeriodEnum::Monthly,
                            status: SubscriptionStatusEnum::PendingActivation,
                            auto_advance_invoices: true,
                            charge_automatically: true,
                            purchase_order: None,
                            change_type: None,
                            cancellation_reason: None,
                            origin: None,
                            custom_properties: serde_json::json!({ "pdp_external_status": "approved" }),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Invoice
                    if event == WebhookOutEventTypeEnum::InvoiceFinalizeFailed =>
                {
                    serde_json::to_value(WebhookOutInvoiceFinalizeFailedEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutInvoiceFinalizeFailedEventData {
                            invoice_id: InvoiceId::default(),
                            customer_id: CustomerId::default(),
                            subscription_id: Some(SubscriptionId::default()),
                            reason: WebhookOutInvoiceFinalizeFailureReason::Unrated,
                            error: "Tokens: no rate prices usage with model=gpt-5. Add a rate for it, or set the rate card to leave unmatched usage unbilled: billing resumes as soon as you do.".to_string(),
                            failed_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Invoice => {
                    let event = WebhookOutInvoiceEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutInvoiceEventData {
                            invoice_id: InvoiceId::default(),
                            invoice_number: Some("INV-0001".to_string()),
                            customer_id: Default::default(),
                            status: InvoiceStatus::Draft,
                            currency: "EUR".to_string(),
                            total: 10000,
                            tax_amount: 2000,
                            created_at: Default::default(),
                            consolidated_into_invoice_id: None,
                            parent_invoice_id: None,
                            custom_properties: serde_json::json!({}),
                            settled_by_credit_notes: false,
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::InvoiceDocuments => {
                    let event = WebhookOutInvoiceDocumentsEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutInvoiceDocumentsEventData {
                            invoice_id: InvoiceId::default(),
                            customer_id: CustomerId::default(),
                            pdf_document_id: "doc_01HXYZ".to_string(),
                            xml_document_id: None,
                            einvoicing_status: Some(
                                crate::invoices::model::EInvoicingStatus::Failed,
                            ),
                            einvoicing_profile: Some("EN 16931".to_string()),
                            einvoicing_findings: vec![WebhookOutEInvoicingFinding {
                                rule: "BR-11".to_string(),
                                term: "BG-8/BT-55".to_string(),
                                message:
                                    "The Buyer postal address shall contain a Buyer country code."
                                        .to_string(),
                                hint: None,
                            }],
                            einvoicing_error: None,
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::BillableMetric => {
                    let event = WebhookOutMetricEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutMetricEventData {
                            metric_id: BillableMetricId::default(),
                            name: "Api Calls".to_string(),
                            description: None,
                            code: "api_calls".to_string(),
                            aggregation_type: BillingMetricAggregateEnum::Count,
                            aggregation_key: None,
                            unit_conversion_factor: None,
                            unit_conversion_rounding: None,
                            segmentation_matrix: None,
                            usage_group_key: None,
                            usage_breakdown_key: None,
                            unit_singular: None,
                            unit_plural: None,
                            counts_money: false,
                            created_at: Default::default(),
                            product_family_id: Default::default(),
                            product_id: None,
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Quote => {
                    let event = WebhookOutQuoteEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutQuoteEventData {
                            quote_id: QuoteId::default(),
                            customer_id: Default::default(),
                            subscription_id: None,
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::CreditNote => {
                    let event = WebhookOutCreditNoteEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutCreditNoteEventData {
                            credit_note_id: CreditNoteId::default(),
                            credit_note_number: Some("CN-000001".to_string()),
                            customer_id: Default::default(),
                            invoice_id: Default::default(),
                            invoice_number: Some("INV-0001".to_string()),
                            status: CreditNoteStatus::Draft,
                            currency: "EUR".to_string(),
                            subtotal: 4000,
                            total: 5000,
                            tax_amount: 1000,
                            refunded_amount_cents: 0,
                            credited_amount_cents: 5000,
                            line_items: vec![],
                            tax_breakdown: vec![],
                            reason: Some("Partial refund".to_string()),
                            memo: None,
                            custom_properties: serde_json::json!({}),
                            created_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Plan => {
                    let event = WebhookOutPlanEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutPlanEventData {
                            plan_id: PlanId::default(),
                            name: "Enterprise Plan".to_string(),
                            description: Some("Our enterprise tier".to_string()),
                            plan_type: crate::plans::model::PlanTypeEnum::Standard,
                            status: crate::plans::model::PlanStatusEnum::Active,
                            currency: "USD".to_string(),
                            version: 1,
                            created_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Product => {
                    let event = WebhookOutProductEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutProductEventData {
                            product_id: ProductId::default(),
                            name: "API Calls Product".to_string(),
                            description: Some("Usage-based API calls product".to_string()),
                            fee_type: None,
                            product_family_id: ProductFamilyId::default(),
                            created_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Coupon => {
                    let event = WebhookOutCouponEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutCouponEventData {
                            coupon_id: CouponId::default(),
                            code: "WELCOME20".to_string(),
                            description: "20% off for new customers".to_string(),
                            discount: crate::coupons::model::CouponDiscount::Percentage(
                                crate::coupons::model::PercentageDiscount {
                                    percentage: "20".to_string(),
                                },
                            ),
                            expires_at: None,
                            redemption_limit: Some(100),
                            recurring_value: None,
                            duration_months: Some(3),
                            reusable: false,
                            disabled: false,
                            created_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::AddOn => {
                    let event = WebhookOutAddOnEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutAddOnEventData {
                            add_on_id: AddOnId::default(),
                            name: "Extra Storage".to_string(),
                            description: Some("Additional storage capacity".to_string()),
                            product_id: ProductId::default(),
                            price_id: common_domain::ids::PriceId::default(),
                            fee_type: Some(ProductFeeTypeEnum::Usage),
                            self_serviceable: true,
                            max_instances_per_subscription: Some(5),
                            created_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Payment
                    if matches!(
                        event,
                        WebhookOutEventTypeEnum::PaymentFailed
                            | WebhookOutEventTypeEnum::PaymentSucceeded
                    ) =>
                {
                    let failed = event == WebhookOutEventTypeEnum::PaymentFailed;
                    let event = WebhookOutPaymentEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutRefundEventData {
                            transaction_id: PaymentTransactionId::default(),
                            invoice_id: Some(InvoiceId::default()),
                            provider_transaction_id: Some("pi_3Q1abcDEF".to_string()),
                            amount: 2500,
                            currency: "EUR".to_string(),
                            status: if failed {
                                crate::invoices::model::PaymentStatusEnum::Failed
                            } else {
                                crate::invoices::model::PaymentStatusEnum::Settled
                            },
                            payment_type: crate::invoices::model::PaymentTypeEnum::Payment,
                            error: failed.then(|| "Your card has expired.".to_string()),
                            decline_kind: failed
                                .then_some(crate::invoices::model::DeclineKind::CardExpired),
                            processed_at: (!failed).then(Default::default),
                            amount_refunded: 0,
                            amount_reversed: 0,
                            amount_disputed: 0,
                            amount_reversed_excess: 0,
                            reversal_kind: None,
                            parent_transaction_id: None,
                            credit_note_id: None,
                            refund_mode: None,
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Payment => {
                    let event = WebhookOutPaymentEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutRefundEventData {
                            transaction_id: PaymentTransactionId::default(),
                            invoice_id: Some(InvoiceId::default()),
                            provider_transaction_id: Some("re_3Q1abcDEF".to_string()),
                            amount: 2500,
                            currency: "EUR".to_string(),
                            status: crate::invoices::model::PaymentStatusEnum::Settled,
                            payment_type: crate::invoices::model::PaymentTypeEnum::Refund,
                            error: None,
                            decline_kind: None,
                            processed_at: Some(Default::default()),
                            amount_refunded: 0,
                            amount_reversed: 0,
                            amount_disputed: 0,
                            amount_reversed_excess: 0,
                            reversal_kind: None,
                            parent_transaction_id: Some(PaymentTransactionId::default()),
                            credit_note_id: Some(CreditNoteId::default()),
                            refund_mode: Some(crate::invoices::model::RefundMode::Online),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Wallet | WebhookOutEventGroupEnum::CreditGrant => {
                    wallet_example(event)
                }
                WebhookOutEventGroupEnum::Entitlement | WebhookOutEventGroupEnum::SpendLimit => {
                    alert_example(event)
                }
                WebhookOutEventGroupEnum::Retention
                    if event == WebhookOutEventTypeEnum::RetentionContactRequested =>
                {
                    serde_json::to_value(
                        crate::webhooks::out_model::WebhookOutRetentionContactRequestEvent {
                            id: EventId::default(),
                            event_type: event,
                            data:
                                crate::webhooks::out_model::WebhookOutRetentionContactRequestEventData {
                                    session_id: Default::default(),
                                    customer_id: CustomerId::default(),
                                    subscription_id: SubscriptionId::default(),
                                    reason: Some("Too expensive".to_string()),
                                    comment: Some("Can we talk about volume pricing?".to_string()),
                                    offer_title: Some("Talk to our team".to_string()),
                                    mrr_cents: 49_900,
                                    currency: "EUR".to_string(),
                                    requested_at: Default::default(),
                                },
                            timestamp: Default::default(),
                        },
                    )
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Retention => {
                    serde_json::to_value(WebhookOutRetentionSessionEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutRetentionSessionEventData {
                            session_id: Default::default(),
                            customer_id: CustomerId::default(),
                            subscription_id: SubscriptionId::default(),
                            outcome: WebhookOutRetentionOutcome::Saved,
                            reason: Some("Too expensive".to_string()),
                            comment: Some("Budget cuts this quarter".to_string()),
                            offer_kind: Some(WebhookOutRetentionOfferKind::Coupon),
                            offer_title: Some("Stay for 30% off your next 3 months".to_string()),
                            effective_date: Some(Default::default()),
                            completed_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::FeatureRequest => {
                    use crate::webhooks::out_model::{
                        WebhookOutFeatureRequestEvent, WebhookOutFeatureRequestEventData,
                        WebhookOutFeatureRequestItem, WebhookOutFeatureRequestSource,
                        WebhookOutFeatureRequestStatus,
                    };
                    let resolved = event == WebhookOutEventTypeEnum::FeatureRequestResolved;
                    serde_json::to_value(WebhookOutFeatureRequestEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutFeatureRequestEventData {
                            feature_request_id: Default::default(),
                            customer_id: CustomerId::default(),
                            subscription_id: None,
                            source: WebhookOutFeatureRequestSource::Portal,
                            status: if resolved {
                                WebhookOutFeatureRequestStatus::Accepted
                            } else {
                                WebhookOutFeatureRequestStatus::Open
                            },
                            message: "We are onboarding a new team next month".to_string(),
                            requested_by: Some("ops@acme.example".to_string()),
                            items: vec![WebhookOutFeatureRequestItem {
                                kind: crate::webhooks::out_model::WebhookOutFeatureRequestItemKind::Feature,
                                target_id: "feat_6LpjDCKhqIWtQbWS7yfS9Z".to_string(),
                                code: "seats".to_string(),
                                name: "Seats".to_string(),
                                requested_value: Some("50".to_string()),
                                trial_days: None,
                                entitlement_id: resolved.then(Default::default),
                            }],
                            resolution_note: None,
                            occurred_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Sql => {
                    serde_json::to_value(WebhookOutSqlScheduledRunEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutSqlScheduledRunEventData {
                            schedule_id: Default::default(),
                            saved_query_id: Default::default(),
                            query_name: "Monthly revenue".to_string(),
                            run_id: Some(Default::default()),
                            succeeded: true,
                            error: None,
                            row_count: Some(1240),
                            truncated: false,
                            period_start: Some(Default::default()),
                            period_end: Some(Default::default()),
                            ran_at: Default::default(),
                            result_url: Some(
                                "https://api.meteroid.com/files/v1/sql-result/sqlr_…?token=…"
                                    .to_string(),
                            ),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::Alert => {
                    serde_json::to_value(WebhookOutAlertTriggeredEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutAlertTriggeredEventData {
                            alert_id: Default::default(),
                            name: "MRR drop".to_string(),
                            kind: "monitor".to_string(),
                            severity: "WARNING".to_string(),
                            summary: "[WARNING] MRR drop: value 12,345 on 2026-11-28".to_string(),
                            metric_key: "mrr".to_string(),
                            window_date: Default::default(),
                            value: Some(12345.0),
                            customer_ids: vec![],
                            triggered_at: Default::default(),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::CustomerActivation => serde_json::to_value(
                    crate::webhooks::out_model::WebhookOutCustomerActivationEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: crate::webhooks::out_model::WebhookOutCustomerActivationEventData {
                            customer_id: Default::default(),
                            code: Some("first_api_call".to_string()),
                            name: Some("First API call".to_string()),
                            kind: Some("USAGE".to_string()),
                            occurred_at: Some(Default::default()),
                            step: None,
                            activated_at: None,
                            definition_version: None,
                            reason: None,
                            next_step: None,
                            stalled_since: None,
                            mrr_cents: None,
                            currency: None,
                        },
                        timestamp: Default::default(),
                    },
                )
                .expect("Failed to serialize webhook example"),
                WebhookOutEventGroupEnum::WorkflowRun => {
                    serde_json::to_value(crate::webhooks::out_model::WebhookOutWorkflowRunEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: crate::webhooks::out_model::WebhookOutWorkflowRunEventData {
                            run_id: Default::default(),
                            workflow_id: Default::default(),
                            status: "SUCCEEDED".to_string(),
                            error_code: None,
                            error_message: None,
                            failed_step: None,
                            started_at: Default::default(),
                            finished_at: Some(Default::default()),
                        },
                        timestamp: Default::default(),
                    })
                    .expect("Failed to serialize webhook example")
                }
                WebhookOutEventGroupEnum::CustomerSignal => serde_json::to_value(
                    crate::webhooks::out_model::WebhookOutCustomerSignalEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: crate::webhooks::out_model::WebhookOutCustomerSignalEventData {
                            signal_id: uuid::Uuid::nil().to_string(),
                            customer_id: CustomerId::default(),
                            customer_name: Some("Acme".to_string()),
                            code: "usage_collapse".to_string(),
                            name: "Usage collapse".to_string(),
                            category: "risk".to_string(),
                            severity: "warning".to_string(),
                            peak_severity: Some("warning".to_string()),
                            impact_cents: Some(-120_000),
                            impact_currency: Some("EUR".to_string()),
                            window_date: Default::default(),
                            fired_at: Default::default(),
                            occurred_at: Default::default(),
                            evidence: None,
                        },
                        timestamp: Default::default(),
                    },
                )
                .expect("Failed to serialize webhook example"),
                WebhookOutEventGroupEnum::Checkout => {
                    let event = WebhookOutCheckoutPaymentKeptAsCreditEvent {
                        id: EventId::default(),
                        event_type: event,
                        data: WebhookOutCheckoutPaymentKeptAsCreditEventData {
                            customer_id: CustomerId::default(),
                            checkout_session_id: common_domain::ids::CheckoutSessionId::default(),
                            payment_id: PaymentTransactionId::default(),
                            plan_version_id: Some(common_domain::ids::PlanVersionId::default()),
                            resource_id: Some(ResourceId::default()),
                            amount: 4900,
                            currency: "EUR".to_string(),
                            reason: "resource res_4cd9Hk2 is already sold by subscription \
                                     sub_7Fq2Lm over this period: change its plan instead"
                                .to_string(),
                        },
                        timestamp: Default::default(),
                    };
                    serde_json::to_value(&event).expect("Failed to serialize webhook example")
                }
            };

            let webhook_def = json!({
                "post": {
                    "summary": format!("{} webhook", event_name),
                    "description": description,
                    "operationId": format!("webhook_{}", event_name.replace('.', "_")),
                    "tags": ["webhooks"],
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "$ref": format!("#/components/schemas/{}", event.schema_name())
                                },
                                "example": example
                            }
                        }
                    },
                    "responses": {
                        "200": {
                            "description": "Webhook received successfully"
                        }
                    }
                }
            });

            webhooks.insert(event_name, webhook_def);
        }

        // Add webhooks extension
        if openapi.extensions.is_none() {
            openapi.extensions = Some(Default::default());
        }

        if let Some(extensions) = openapi.extensions.as_mut() {
            extensions.insert("webhooks".to_string(), json!(webhooks));
        }
    }
}

fn wallet_example(event: WebhookOutEventTypeEnum) -> serde_json::Value {
    let changed_at = ApiDateTime::default();
    let example = match event {
        WebhookOutEventTypeEnum::WalletFunded => {
            serde_json::to_value(WebhookOutWalletFundedEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutWalletFundedEventData {
                    customer_id: CustomerId::default(),
                    applies_to: crate::credits::model::CreditAppliesTo::All,
                    subscription_id: None,
                    applicable_product_ids: Vec::new(),
                    ledger_entry_id: LedgerEntryId::default(),
                    credit_grant_id: CreditGrantId::default(),
                    invoice_id: Some(InvoiceId::default()),
                    credit_note_id: None,
                    amount: 5000,
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                    source: CreditGrantSource::Purchase,
                    grant_type: CreditGrantType::Paid,
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::WalletDebited => {
            serde_json::to_value(WebhookOutWalletDebitedEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutWalletDebitedEventData {
                    customer_id: CustomerId::default(),
                    applies_to: crate::credits::model::CreditAppliesTo::All,
                    subscription_id: None,
                    applicable_product_ids: Vec::new(),
                    ledger_entry_id: LedgerEntryId::default(),
                    credit_grant_id: CreditGrantId::default(),
                    invoice_id: None,
                    credit_note_id: None,
                    amount: 1250,
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                    reason: "Credit removed by hand".to_string(),
                    actor: Some(crate::webhooks::out_model::WebhookOutActor {
                        actor_type: crate::webhooks::out_model::WebhookOutActorType::User,
                        id: Some(common_domain::ids::UserId::default().as_base62()),
                    }),
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::WalletCreditUnrecovered => {
            serde_json::to_value(WebhookOutWalletCreditUnrecoveredEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutWalletCreditUnrecoveredEventData {
                    customer_id: CustomerId::default(),
                    invoice_id: Some(InvoiceId::default()),
                    payment_id: Some(PaymentTransactionId::default()),
                    credit_note_id: None,
                    cause: "PAYMENT_DISPUTED".to_string(),
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                    credit_taken_back: 3500,
                    credit_unrecovered: 1500,
                    credit_unrecovered_total: 1500,
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::WalletCreditRecovered => {
            serde_json::to_value(WebhookOutWalletCreditRecoveredEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutWalletCreditRecoveredEventData {
                    customer_id: CustomerId::default(),
                    invoice_id: Some(InvoiceId::default()),
                    payment_id: Some(PaymentTransactionId::default()),
                    credit_note_id: None,
                    cause: "PAYMENT_DISPUTED".to_string(),
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                    credit_recovered: 1500,
                    credit_unrecovered_total: 0,
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::WalletBalanceLow => {
            serde_json::to_value(WebhookOutWalletBalanceLowEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutWalletBalanceLowEventData {
                    customer_id: CustomerId::default(),
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                    balance: 800,
                    threshold: 1000,
                    shared_balance: Some(300),
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::WalletDepleted => {
            serde_json::to_value(WebhookOutWalletDepletedEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutWalletDepletedEventData {
                    customer_id: CustomerId::default(),
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::WalletRecovered => {
            serde_json::to_value(WebhookOutWalletRecoveredEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutWalletRecoveredEventData {
                    customer_id: CustomerId::default(),
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                    balance: 500,
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::AutoTopUpCapReached => {
            serde_json::to_value(WebhookOutAutoTopUpCapReachedEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutAutoTopUpCapReachedEventData {
                    customer_id: CustomerId::default(),
                    currency: "EUR".to_string(),
                    period: "MONTHLY".to_string(),
                    cap: 150_000,
                    attempted_amount: 50_000,
                    period_start: changed_at,
                    period_end: changed_at,
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::AutoTopUpConsentChanged => {
            serde_json::to_value(WebhookOutAutoTopUpConsentChangedEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutAutoTopUpConsentChangedEventData {
                    currency: "EUR".to_owned(),
                    customer_id: CustomerId::default(),
                    enabled: true,
                    previous_configuration_revision: None,
                    configuration_revision: Some(
                        "3f0c9a4be1d27f5c8e6a0b9d4c2f1e7a5b8d6c3e9f0a1b2c4d5e6f7a8b9c0d1e"
                            .to_string(),
                    ),
                    actor: crate::webhooks::out_model::WebhookOutActor {
                        actor_type: crate::webhooks::out_model::WebhookOutActorType::Customer,
                        id: Some(CustomerId::default().as_base62()),
                    },
                    changed_at,
                    consent_attested_by: None,
                    consent_attested_at: None,
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::CreditGrantExpired => {
            serde_json::to_value(WebhookOutCreditGrantExpiredEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutCreditGrantExpiredEventData {
                    customer_id: CustomerId::default(),
                    applies_to: crate::credits::model::CreditAppliesTo::Usage,
                    subscription_id: Some(common_domain::ids::SubscriptionId::default()),
                    applicable_product_ids: Vec::new(),
                    reason: crate::webhooks::out_model::CreditGrantLapseReason::SubscriptionEnded,
                    credit_grant_id: CreditGrantId::default(),
                    ledger_entry_id: LedgerEntryId::default(),
                    expired_amount: 300,
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                    expired_at: changed_at,
                },
                timestamp: Default::default(),
            })
        }
        WebhookOutEventTypeEnum::CreditGrantUpdated => {
            serde_json::to_value(WebhookOutCreditGrantUpdatedEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutCreditGrantUpdatedEventData {
                    customer_id: CustomerId::default(),
                    applies_to: crate::credits::model::CreditAppliesTo::All,
                    subscription_id: Some(common_domain::ids::SubscriptionId::default()),
                    applicable_product_ids: Vec::new(),
                    credit_grant_id: CreditGrantId::default(),
                    currency: Some("EUR".to_string()),
                    credit_unit: None,
                    credit_unit_precision: None,
                    effective_at: changed_at,
                    expires_at: Some(changed_at),
                },
                timestamp: Default::default(),
            })
        }
        _ => {
            let suspended = event == WebhookOutEventTypeEnum::AutoTopUpSuspended;
            serde_json::to_value(WebhookOutAutoTopUpEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutAutoTopUpEventData {
                    customer_id: CustomerId::default(),
                    currency: "EUR".to_string(),
                    amount: 5000,
                    consecutive_failures: if suspended { 3 } else { 1 },
                    suspended_at: suspended.then_some(changed_at),
                    error:
                        "stripe rejected: Your card was declined. (code=Some(\"card_declined\"))"
                            .to_string(),
                },
                timestamp: Default::default(),
            })
        }
    };
    example.expect("Failed to serialize webhook example")
}

fn alert_example(event: WebhookOutEventTypeEnum) -> serde_json::Value {
    let period = || WebhookOutAlertPeriod {
        start: Default::default(),
        end: Some(Default::default()),
    };
    let as_of = ApiDateTime::default();
    let reached = matches!(
        event,
        WebhookOutEventTypeEnum::EntitlementLimitReached
            | WebhookOutEventTypeEnum::SpendLimitReached
    ) || event == WebhookOutEventTypeEnum::SpendLimitCleared;
    if matches!(
        event,
        WebhookOutEventTypeEnum::EntitlementOverrideEndingSoon
            | WebhookOutEventTypeEnum::EntitlementOverrideEnded
    ) {
        return serde_json::to_value(WebhookOutOverrideEndingEvent {
            id: EventId::default(),
            event_type: event,
            data: WebhookOutOverrideEndingEventData {
                customer_id: CustomerId::default(),
                feature_id: FeatureId::default(),
                feature_code: "api_calls".to_string(),
                override_id: "0195f1c2-0000-7000-8000-000000000000".to_string(),
                resource_id: None,
                value: serde_json::json!({ "limit": "2000000" }),
                effect: "raise_to".to_string(),
                valid_until: as_of,
                reason: Some("Pilot extension".to_string()),
            },
            timestamp: Default::default(),
        })
        .expect("Failed to serialize webhook example");
    }
    if event == WebhookOutEventTypeEnum::EntitlementTooManyGroups {
        return serde_json::to_value(WebhookOutTooManyGroupsEvent {
            id: EventId::default(),
            event_type: event,
            data: WebhookOutTooManyGroupsEventData {
                customer_id: CustomerId::default(),
                customer_alias: Some("acme".to_string()),
                feature_id: Some(FeatureId::default()),
                subscription_id: Some(SubscriptionId::default()),
                metric_code: "api_calls".to_string(),
                group_by: "api_key".to_string(),
                max_groups: 50_000,
                period: period(),
                as_of,
            },
            timestamp: Default::default(),
        })
        .expect("Failed to serialize webhook example");
    }
    let threshold_pct = if reached { 100 } else { 80 };
    let used = rust_decimal::Decimal::new(if reached { 1000 } else { 800 }, 0);
    let example = match event {
        WebhookOutEventTypeEnum::EntitlementUsageThresholdReached
        | WebhookOutEventTypeEnum::EntitlementLimitReached => {
            serde_json::to_value(WebhookOutEntitlementAlertEvent {
                id: EventId::default(),
                event_type: event,
                data: WebhookOutEntitlementAlertEventData {
                    customer_id: CustomerId::default(),
                    customer_alias: Some("acme".to_string()),
                    feature_id: FeatureId::default(),
                    feature_code: Some("api_requests".to_string()),
                    subscription_id: Some(SubscriptionId::default()),
                    metric_code: Some("api_calls".to_string()),
                    level: Some(WebhookOutEntitlementAlertLevel::ResourceType),
                    resource: Some(WebhookOutEntitlementAlertResource {
                        id: Some(ResourceId::default()),
                        resource_type: "site".to_string(),
                        key: "s1".to_string(),
                    }),
                    path: Some("site=s1".to_string()),
                    group: Some([("site_id".to_string(), "s1".to_string())].into()),
                    threshold_pct,
                    used,
                    limit: rust_decimal::Decimal::new(1000, 0),
                    period: period(),
                    as_of,
                    exact: false,
                },
                timestamp: Default::default(),
            })
        }
        _ => serde_json::to_value(WebhookOutSpendLimitAlertEvent {
            id: EventId::default(),
            event_type: event,
            data: WebhookOutSpendLimitAlertEventData {
                customer_id: CustomerId::default(),
                customer_alias: Some("acme".to_string()),
                spend_limit_id: SpendLimitId::default(),
                currency: "EUR".to_string(),
                threshold_pct,
                used: match event {
                    WebhookOutEventTypeEnum::SpendLimitReached => 100_000,
                    WebhookOutEventTypeEnum::SpendLimitCleared => 0,
                    _ => 80_000,
                },
                amount: 100_000,
                action: crate::webhooks::out_model::WebhookOutSpendLimitAction::Stop,
                set_by: crate::webhooks::out_model::WebhookOutSpendLimitSetBy::Customer,
                resets_at: chrono::NaiveDate::from_ymd_opt(2026, 4, 1),
                as_of,
                exact: false,
            },
            timestamp: Default::default(),
        }),
    };
    example.expect("Failed to serialize webhook example")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A union's schema name, its serde tag, and, when it deserializes, how it refuses `{}`.
    type SerdeTag = (&'static str, &'static str, Option<fn() -> Option<String>>);

    /// The serde tag of every mapped discriminated union of both specs. A union that also
    /// deserializes is checked to refuse an untagged payload; the others are response-only, and an
    /// internally tagged enum always writes its tag.
    fn serde_tags() -> Vec<SerdeTag> {
        use crate::{coupons, entitlements, metrics, plans, products, subscriptions};
        fn untagged<T: serde::de::DeserializeOwned>() -> Option<String> {
            serde_json::from_value::<T>(serde_json::json!({}))
                .err()
                .map(|error| error.to_string())
        }
        vec![
            (
                "ConfigValue",
                "kind",
                Some(untagged::<entitlements::model::ConfigValue>),
            ),
            (
                "CouponDiscount",
                "type",
                Some(untagged::<coupons::model::CouponDiscount>),
            ),
            (
                "CreateFeatureRequestItem",
                "type",
                Some(untagged::<crate::v2::feature_requests::CreateFeatureRequestItem>),
            ),
            (
                "CreditExhaustedRule",
                "type",
                Some(untagged::<plans::model::CreditExhaustedRule>),
            ),
            ("EffectiveEntitlementValue", "type", None),
            (
                "EntitlementValue",
                "type",
                Some(untagged::<entitlements::model::EntitlementValue>),
            ),
            ("FeatureRequestItem", "type", None),
            (
                "FeatureType",
                "type",
                Some(untagged::<entitlements::model::FeatureType>),
            ),
            ("Fee", "type", Some(untagged::<plans::model::Fee>)),
            (
                "MetricSegmentationMatrix",
                "type",
                Some(untagged::<metrics::model::MetricSegmentationMatrix>),
            ),
            (
                "MinimumCommitmentInputScope",
                "type",
                Some(untagged::<plans::model::MinimumCommitmentInputScope>),
            ),
            (
                "MinimumCommitmentScope",
                "type",
                Some(untagged::<plans::model::MinimumCommitmentScope>),
            ),
            (
                "PaymentMethodsConfig",
                "type",
                Some(untagged::<subscriptions::model::PaymentMethodsConfig>),
            ),
            (
                "PlanUsagePricingModel",
                "type",
                Some(untagged::<plans::model::UsagePricingModel>),
            ),
            (
                "PriceEntry",
                "type",
                Some(untagged::<subscriptions::model::PriceEntry>),
            ),
            (
                "Pricing",
                "type",
                Some(untagged::<subscriptions::model::Pricing>),
            ),
            (
                "ProductFeeStructure",
                "type",
                Some(untagged::<products::model::ProductFeeStructure>),
            ),
            (
                "ProductRef",
                "type",
                Some(untagged::<subscriptions::model::ProductRef>),
            ),
            // The client API's entitlements read as v2's: `Reset` is a v2 policy's, response-only.
            ("Reset", "type", None),
            (
                "ResetPeriod",
                "type",
                Some(untagged::<entitlements::model::ResetPeriod>),
            ),
            ("ResolvedEntitlementValue", "type", None),
            (
                "SubscriptionAddOnCustomization",
                "type",
                Some(untagged::<subscriptions::model::SubscriptionAddOnCustomization>),
            ),
            (
                "SubscriptionFee",
                "type",
                Some(untagged::<subscriptions::model::SubscriptionFee>),
            ),
            ("TrialAtEnd", "type", None),
            ("TrialMissingPaymentMethod", "type", None),
            (
                "UsagePricingModel",
                "type",
                Some(untagged::<subscriptions::model::UsagePricingModel>),
            ),
            // v1's `EntitlementValue`, as the client API's v2.3.3 list types it.
            (
                "V1EntitlementValue",
                "type",
                Some(untagged::<entitlements::model::EntitlementValue>),
            ),
        ]
    }

    /// In every mapped discriminated union of both specs, each variant declares its tag as a
    /// single-value enum, so the variants are pairwise disjoint, and requires it as serde does.
    #[test]
    fn discriminated_union_variants_are_disjoint_and_tagged_as_serde() {
        let tags = serde_tags();
        for (union, tag, untagged) in &tags {
            if let Some(untagged) = untagged {
                let error = untagged().unwrap_or_else(|| panic!("{union} accepts no tag"));
                assert!(
                    error.contains(&format!("missing field `{tag}`")),
                    "{union}: {error}"
                );
            }
        }
        let published = serde_json::Value::Object(promote_webhooks_to_top_level(&build_spec(
            &EditionSpec::core(),
        )));
        let client = serde_json::to_value(crate::client::client_api(EditionSpec::core().client).1)
            .expect("the client spec serializes");
        for spec in [&published, &client] {
            let standalone = standalone_schemas(spec);
            let schemas = spec["components"]["schemas"]
                .as_object()
                .expect("components.schemas");
            for (union, schema) in schemas {
                let Some(discriminator) = schema.get("discriminator") else {
                    continue;
                };
                let property = discriminator["propertyName"]
                    .as_str()
                    .expect("a discriminator property");
                assert!(
                    tags.iter()
                        .any(|(name, tag, _)| name == union && *tag == property),
                    "{union}: add its serde tag to `serde_tags`"
                );
                let mapping = discriminator["mapping"].as_object().expect("a mapping");
                let mut seen = std::collections::BTreeSet::new();
                for (tag, reference) in mapping {
                    let variant = reference
                        .as_str()
                        .and_then(|r| r.strip_prefix("#/components/schemas/"))
                        .expect("a schema reference");
                    assert!(seen.insert(tag.clone()), "{union}: tag {tag} mapped twice");
                    if standalone.contains(variant) {
                        assert!(
                            schemas[variant]["properties"].get(property).is_none()
                                && !schemas[variant]["required"]
                                    .as_array()
                                    .is_some_and(|required| required.contains(&property.into())),
                            "{union}: {variant} is also used standalone, untagged"
                        );
                        continue;
                    }
                    assert_eq!(
                        &schemas[variant]["properties"][property]["enum"],
                        &serde_json::json!([tag]),
                        "{union}: {variant} must declare {property} = {tag}"
                    );
                    assert!(
                        schemas[variant]["required"]
                            .as_array()
                            .is_some_and(|required| required.contains(&property.into())),
                        "{union}: {variant} must require {property}, as serde does"
                    );
                }
            }
        }
    }

    #[test]
    fn variant_used_standalone_gets_no_tag() {
        let mut openapi: utoipa::openapi::OpenApi = serde_json::from_value(serde_json::json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {},
            "components": {"schemas": {
                "Matrix": {
                    "oneOf": [
                        {"$ref": "#/components/schemas/Dimension"},
                        {"$ref": "#/components/schemas/Double"}
                    ],
                    "discriminator": {"propertyName": "type", "mapping": {
                        "SINGLE": "#/components/schemas/Dimension",
                        "DOUBLE": "#/components/schemas/Double"
                    }}
                },
                "Dimension": {
                    "type": "object",
                    "required": ["key"],
                    "properties": {"key": {"type": "string"}}
                },
                "Double": {
                    "type": "object",
                    "required": ["dimension1"],
                    "properties": {"dimension1": {"$ref": "#/components/schemas/Dimension"}}
                }
            }}
        }))
        .expect("a valid spec");
        discriminate_tagged_variants(&mut openapi);
        let spec = serde_json::to_value(&openapi).expect("the spec serializes");
        let schemas = &spec["components"]["schemas"];
        assert_eq!(schemas["Dimension"]["required"], serde_json::json!(["key"]));
        assert!(schemas["Dimension"]["properties"].get("type").is_none());
        assert_eq!(
            schemas["Double"]["required"],
            serde_json::json!(["dimension1", "type"])
        );
        assert_eq!(
            schemas["Double"]["properties"]["type"]["enum"],
            serde_json::json!(["DOUBLE"])
        );
    }

    #[test]
    fn published_spec_hides_beta_events() {
        let root = promote_webhooks_to_top_level(&build_spec(&EditionSpec::core()));
        let webhooks = root
            .get("webhooks")
            .and_then(serde_json::Value::as_object)
            .cloned()
            .unwrap_or_default();
        let event_type_enum_values = root
            .get("components")
            .and_then(|c| c.get("schemas"))
            .and_then(|s| s.get("EventType"))
            .and_then(|e| e.get("enum"))
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();

        for event in WebhookOutEventTypeEnum::iter().filter(|event| event.group().is_beta()) {
            let name = event.to_string();
            assert!(
                !webhooks.contains_key(&name),
                "published spec must not list beta webhook `{name}`"
            );
            assert!(
                !event_type_enum_values
                    .iter()
                    .any(|value| value.as_str() == Some(name.as_str())),
                "published EventType enum must not list beta value `{name}`"
            );
        }
    }

    /// API v1 is frozen at v2.3.3: the published document holds that tag's operations, no other.
    #[test]
    fn v1_is_frozen_at_2_3_3() {
        assert_v1_frozen(
            &EditionSpec::core(),
            include_str!("../../../../../spec/api/v1/operations-2.3.3.txt"),
        );
    }

    /// The credit routes and their webhooks are published (GA) under their final names; the
    /// routes of `BETA_TAGS` are published too, each marked beta, in industry vocabulary.
    #[test]
    fn published_spec_has_the_credit_surface_and_labels_beta_rest_paths() {
        let root = published_spec_root(&EditionSpec::core());
        let paths = root["paths"].as_object().expect("paths");
        for (path, methods) in [
            ("/api/v1/customers/{id_or_alias}/wallets", &["get"][..]),
            (
                "/api/v1/customers/{id_or_alias}/wallets/{currency}",
                &["patch"],
            ),
            (
                "/api/v1/customers/{id_or_alias}/credit-grants",
                &["get", "post"],
            ),
            ("/api/v1/customers/{id_or_alias}/credit-ledger", &["get"]),
            ("/api/v1/customers/{id_or_alias}/top-ups", &["post"]),
            ("/api/v1/credit-units", &["get", "post"]),
            ("/api/v1/credit-units/{id}", &["get", "patch"]),
            ("/api/v1/credit-units/{id}/prices", &["get"]),
            (
                "/api/v1/credit-units/{id}/prices/{currency}",
                &["put", "delete"],
            ),
        ] {
            for method in methods {
                assert!(
                    paths.get(path).and_then(|item| item.get(*method)).is_some(),
                    "{method} {path} must be published"
                );
            }
        }
        let path = "/api/v1/customers/{id_or_alias}/wallets";
        let parameters = paths[path]["get"]["parameters"]
            .as_array()
            .expect("parameters");
        let subscription = parameters
            .iter()
            .find(|parameter| parameter["name"] == "subscription_id")
            .unwrap_or_else(|| panic!("GET {path} must take subscription_id"));
        assert_eq!(subscription["in"], "query", "GET {path}");
        assert_ne!(subscription["required"], true, "GET {path}");
        assert_eq!(
            subscription["schema"]["$ref"], "#/components/schemas/SubscriptionId",
            "GET {path}"
        );
        let path = "/api/v1/customers/{id_or_alias}/wallets/check";
        assert!(paths.get(path).is_none(), "{path} is a module's");
        // The check is core (ADR 0011 §3.14), in API v2 and the client API only: v1 is frozen at
        // v2.3.3, which had none.
        for path in [
            "/api/v1/customers/{id_or_alias}/entitlements/check",
            "/api/v1/customers/{id_or_alias}/entitlements/{feature_id_or_code}/check",
            "/api/v1/customers/{id_or_alias}/entitlements/{feature_id_or_code}/usage",
            "/api/v1/entitlements/{entitlement_id}/history",
        ] {
            assert!(paths.get(path).is_none(), "{path} is API v2's");
        }
        for (path, method) in [
            ("/api/v1/usage/customer/{customer_id}/costs", "get"),
            ("/api/v1/usage/customer/{customer_id}/events", "get"),
            ("/api/v1/usage/subscription/{subscription_id}/costs", "get"),
            ("/api/v1/usage/subscription/{subscription_id}/events", "get"),
        ] {
            assert_eq!(
                paths[path][method]["x-beta"], true,
                "{method} {path} must be published as beta"
            );
        }
        for (path, item) in paths {
            for (method, op) in item.as_object().into_iter().flatten() {
                let Some(tags) = op.get("tags").and_then(|tags| tags.as_array()) else {
                    continue;
                };
                let beta = tags.iter().filter_map(|tag| tag.as_str()).any(is_beta_tag);
                assert_eq!(
                    op.get("x-beta").is_some(),
                    beta,
                    "{method} {path}: x-beta must match its tags"
                );
                if beta {
                    assert!(
                        op["description"]
                            .as_str()
                            .is_some_and(|d| d.ends_with(BETA_NOTICE)),
                        "{method} {path} must say its shape may change"
                    );
                }
            }
        }
        let tags = root["tags"].as_array().expect("tags");
        for (name, _) in BETA_TAGS.iter().filter(|(name, _)| *name == "Usage costs") {
            let tag = tags
                .iter()
                .find(|tag| tag["name"] == *name)
                .unwrap_or_else(|| panic!("tag {name}"));
            assert!(
                tag["description"]
                    .as_str()
                    .is_some_and(|d| d.starts_with("Beta")),
                "{name}"
            );
            assert_eq!(tag["x-beta"], true, "{name}");
        }

        let client = spec_json(&crate::client::client_api(EditionSpec::core().client).1);
        for (path, method) in [
            ("/api/client/v1/entitlements", "get"),
            ("/api/client/v1/entitlements/check", "post"),
            ("/api/client/v1/entitlements/{feature}/check", "get"),
        ] {
            assert!(
                client["paths"]
                    .get(path)
                    .and_then(|item| item.get(method))
                    .is_some(),
                "{method} {path} is core's"
            );
        }
        let v2 = crate::v2::spec_json(&crate::v2::spec(&EditionSpec::core()));
        for (path, method) in [
            ("/api/v2/customers/{id_or_external_id}/entitlements", "get"),
            (
                "/api/v2/customers/{id_or_external_id}/entitlements/check",
                "post",
            ),
            (
                "/api/v2/customers/{id_or_external_id}/entitlements/{feature}/check",
                "get",
            ),
            (
                "/api/v2/customers/{id_or_external_id}/entitlements/{feature}/usage",
                "post",
            ),
            ("/api/v2/entitlements/{id}/history", "get"),
        ] {
            assert!(
                v2["paths"]
                    .get(path)
                    .and_then(|item| item.get(method))
                    .is_some(),
                "{method} {path} is core's in v2"
            );
        }
        assert!(
            v2["paths"]["/api/v2/customers/{id_or_external_id}/entitlements/check"]["post"]
                .get("x-idempotency")
                .is_none(),
            "the check reads: it takes no Idempotency-Key"
        );

        let webhooks = root["webhooks"].as_object().expect("webhooks");
        let event_types = root["components"]["schemas"]["EventType"]["enum"]
            .as_array()
            .expect("EventType");
        for event in WebhookOutEventTypeEnum::iter().filter(|event| {
            matches!(
                event.group(),
                WebhookOutEventGroupEnum::Wallet | WebhookOutEventGroupEnum::CreditGrant
            )
        }) {
            let name = event.to_string();
            let listed = event_types.iter().any(|value| value == name.as_str());
            if event.needs_module() {
                assert!(!webhooks.contains_key(&name), "{name} is a module's");
                assert!(!listed, "{name} is a module's");
            } else {
                assert!(webhooks.contains_key(&name), "{name} must be published");
                assert!(listed, "{name} must be an EventType");
            }
        }

        let schemas = &root["components"]["schemas"];
        assert!(
            schemas["Wallet"]["properties"]["shared_balance"].is_object(),
            "Wallet carries shared_balance"
        );
        assert!(
            !schemas["Wallet"]["required"]
                .as_array()
                .is_some_and(|required| required.iter().any(|name| name == "shared_balance")),
            "Wallet.shared_balance is optional"
        );
        assert!(schemas["UsagePlanFee"]["properties"]["credit_unit"].is_object());
        assert!(schemas["CapacityPlanFee"]["properties"]["credit_unit"].is_object());
        assert!(schemas["PlanFeeCreditUnit"]["properties"]["rate"].is_object());
        assert!(schemas["UsageFee"]["properties"]["credit_unit"].is_object());
        assert!(schemas["FeeCreditUnit"]["properties"]["credit_unit_id"].is_object());
        assert!(schemas["CreditFee"]["properties"]["credit_unit"].is_object());
        assert!(schemas["CreditFee"]["properties"]["rollover"].is_object());
        assert!(schemas["Actor"]["properties"]["type"].is_object());

        let published = serde_json::to_string(&root).unwrap();
        for jargon in [
            "live_balance",
            "pending_usage",
            "available_balance",
            "available_usage_only",
            "upcoming_grants",
            "actor_id",
            "Freshness SLO",
            "bounded",
            "overshoot",
            "monitor",
            "projection",
            "watermark",
            "quiesce",
            "answer cache",
            "metering backend",
            "p95",
            "overflow",
        ] {
            assert!(
                !published.contains(jargon),
                "the published spec says {jargon:?}"
            );
        }
    }

    /// A dangling `$ref` (a `ToSchema` type used only as a query parameter) breaks SDK generation.
    #[test]
    fn every_component_ref_resolves() {
        fn refs<'a>(value: &'a serde_json::Value, out: &mut Vec<&'a str>) {
            match value {
                serde_json::Value::Object(map) => {
                    for (key, v) in map {
                        match (key.as_str(), v) {
                            ("$ref", serde_json::Value::String(r)) => out.push(r),
                            _ => refs(v, out),
                        }
                    }
                }
                serde_json::Value::Array(items) => items.iter().for_each(|v| refs(v, out)),
                _ => {}
            }
        }

        let published = serde_json::Value::Object(published_spec_root(&EditionSpec::core()));
        let client = spec_json(&crate::client::client_api(EditionSpec::core().client).1);
        for (name, spec) in [("published", &published), ("client", &client)] {
            let mut found = Vec::new();
            refs(spec, &mut found);
            assert!(!found.is_empty(), "{name} spec has refs");
            let missing = found
                .into_iter()
                .filter(|r| {
                    r.strip_prefix('#')
                        .filter(|pointer| pointer.starts_with("/components/"))
                        .and_then(|pointer| spec.pointer(pointer))
                        .is_none()
                })
                .collect::<std::collections::BTreeSet<_>>();
            assert!(missing.is_empty(), "{name} spec: unresolved {missing:?}");
        }
    }

    /// Core's specs serve every edition: each operation, v1's, v2's and the client API's, is
    /// marked `oss` and its description carries no edition notice.
    #[test]
    fn every_core_operation_is_marked_oss() {
        let published = serde_json::Value::Object(published_spec_root(&EditionSpec::core()));
        let v2 = crate::v2::spec_json(&crate::v2::spec(&EditionSpec::core()));
        let client = spec_json(&crate::client::client_api(EditionSpec::core().client).1);
        for (name, spec) in [("v1", &published), ("v2", &v2), ("client", &client)] {
            let paths = spec["paths"].as_object().expect("paths");
            assert!(!paths.is_empty(), "{name}");
            for (path, item) in paths {
                for (method, op) in item.as_object().into_iter().flatten() {
                    if !op.is_object() || method == "parameters" {
                        continue;
                    }
                    assert_eq!(
                        op["x-meteroid-edition"], "oss",
                        "{name}: {method} {path} must be marked oss"
                    );
                    assert!(
                        !op["description"]
                            .as_str()
                            .unwrap_or_default()
                            .starts_with("Plan feature."),
                        "{name}: {method} {path}"
                    );
                }
            }
        }
    }
}
