//! The module traits and an edition's module list: what a module contributes to the APIs and the
//! workers, and the contexts it receives.

use std::sync::Arc;

pub mod eventbus;
pub mod process;
mod sandboxes;
mod tenant_currencies;

pub use sandboxes::{Sandboxes, SeededSandboxes, run_sandbox_seed_queue};
pub use tenant_currencies::TenantCurrenciesListener;

/// The edition's environment file, when there is one.
pub fn load_dotenv() -> Result<(), dotenvy::Error> {
    match dotenvy::dotenv() {
        Err(error) if error.not_found() => Ok(()),
        Err(error) => Err(error),
        Ok(_) => Ok(()),
    }
}

use common_domain::ids::{
    CustomerId, LicenseId, NotificationChannelId, OrganizationId, SqlQueryId, TenantId,
};
use common_eventbus::{Event, EventHandler};
use meteroid_grpc::meteroid::portal::customer::v1::{
    GetLicenseActivationCodeResponse, ListLicensesResponse,
};
#[cfg(feature = "api")]
use meteroid_middleware::server::auth::SharedSupportGrantReader;
pub use meteroid_middleware::server::auth::rbac::{RouteAuth, RoutePolicy};
pub use meteroid_middleware::server::auth::route_access;
pub use meteroid_rest_common::spec::{EditionSpec, OperationEdition};
use meteroid_store::clients::pending_usage::PendingUsageSource;
use meteroid_store::hooks::{
    AnalyticsHook, CreditControlHooks, EmailAudiences, EmailFooter, InstanceEdition, MemberHooks,
    OrganizationHooks, QuoteDocuments, SegmentHooks, SignalHooks, StoreHooks, UsageCostHooks,
    core_email_footer, core_instance, no_analytics_hook, no_organization_hooks, no_quote_documents,
    no_usage_costs,
};
use meteroid_store::repositories::revenue_stats::{RevenueStats, postgres_revenue_stats};
use meteroid_store::{Services, Store};
use rate_limiter::RateLimiter;
use tokio::task::JoinSet;
use utoipa_axum::router::OpenApiRouter;

use meteroid_app::config::Config;
use meteroid_app::features::{Entitlements, FeatureGate, OssEntitlements};
use meteroid_app::services::egress::Egress;
use meteroid_app::services::storage::ObjectStoreService;
#[cfg(feature = "api")]
use meteroid_rest_common::delegated_auth::RestDelegatedAuth;

pub struct ApiContext {
    pub config: Config,
    pub store: Store,
    pub services: Services,
    pub feature_resolver: Arc<dyn Entitlements>,
    /// The gates the edition's modules declare.
    pub feature_gates: Arc<[FeatureGate]>,
    pub rate_limiter: RateLimiter,
    /// Set in the gRPC API only.
    pub redis: Option<fred::prelude::Client>,
    pub analytics: Arc<dyn AnalyticsHook>,
    pub egress: Egress,
    pub object_store: Arc<dyn ObjectStoreService>,
    pub saved_sql: Option<Arc<dyn SavedSqlQueries>>,
    pub team_channels: Option<Arc<dyn TeamChannels>>,
    /// What customers may do with subscriptions in the portal; `None`: everything is allowed.
    pub portal_policies: Option<Arc<dyn PortalPolicies>>,
    pub usage_costs: Arc<dyn UsageCostHooks>,
    pub credit_policy: Arc<dyn CreditPolicy>,
    pub portal_self_service: Arc<dyn PortalSelfService>,
    pub schedule_writes: Arc<dyn ScheduleWrites>,
    pub feature_requests: Arc<dyn FeatureRequestIntake>,
}

pub use meteroid_app::credit_policy::CreditPolicy;
pub use meteroid_app::feature_requests::FeatureRequestIntake;
pub use meteroid_app::portal::policies::PortalPolicies;
pub use meteroid_app::portal::self_service::PortalSelfService;
pub use meteroid_app::schedule_writes::ScheduleWrites;

/// The licenses a customer holds, as the customer portal shows them.
#[async_trait::async_trait]
pub trait PortalLicenses: Send + Sync {
    async fn list(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> Result<ListLicensesResponse, tonic::Status>;

    async fn activation_code(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        license_id: LicenseId,
    ) -> Result<GetLicenseActivationCodeResponse, tonic::Status>;
}

/// A module's routes, with their state already provided (see [`ModuleRestState`]).
#[derive(Default)]
pub struct RestRoutes {
    /// Part of the public REST API: authenticated and published in the edition's OpenAPI spec.
    pub api: OpenApiRouter,
    /// Part of the client API (`/api/client/v1`): authenticated with a customer portal token and
    /// published in the edition's client spec.
    pub client: OpenApiRouter,
    /// Part of the client API v2 (`/api/client/v2`): API v2's conventions, problems for errors,
    /// published in the edition's client v2 spec. Empty by default.
    pub client_v2: OpenApiRouter,
    /// Part of the public REST API v2 (`/api/v2`, ADR-0013): mounted beside core's v2 routes,
    /// under v2's version, problem and idempotency middlewares, and published in the edition's v2
    /// spec. Empty by default.
    pub v2: OpenApiRouter,
    /// Outside the published API, e.g. protocol endpoints called by other installations.
    pub other: axum::Router,
    /// Paths whose request bodies may exceed the server's 1 MB, with their own limit in bytes.
    pub body_limits: Vec<(&'static str, usize)>,
}

/// A saved SQL query's result, as a workflow step reads it.
#[derive(Debug, Clone)]
pub struct SavedSqlRows {
    pub query_name: String,
    /// Name and ClickHouse type of each column, in order.
    pub columns: Vec<(String, String)>,
    /// JSON array of rows (arrays of values); 64-bit integers and decimals are strings.
    pub rows_json: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum SavedSqlFailure {
    /// The query or its parameters were refused, or the plan has no SQL: running it again fails too.
    #[error("{0}")]
    Refused(String),
    #[error("no such saved query")]
    NotFound,
    /// A limit of the plan, or a busy or unavailable platform: worth retrying later.
    #[error("{0}")]
    Retriable(String),
}

/// Runs a tenant's saved SQL queries for other modules (workflow steps), as no user.
#[async_trait::async_trait]
pub trait SavedSqlQueries: Send + Sync {
    async fn run(
        &self,
        tenant_id: TenantId,
        organization_id: OrganizationId,
        query_id: SqlQueryId,
        parameters: &std::collections::HashMap<String, String>,
        max_rows: u32,
    ) -> Result<SavedSqlRows, SavedSqlFailure>;
}

/// A message for one of a tenant's notification channels, sent by another module (a workflow).
#[derive(Debug, Clone)]
pub struct ChannelPost {
    pub channel_id: NotificationChannelId,
    pub title: String,
    pub message: String,
    /// A button: label and absolute URL.
    pub link: Option<(String, String)>,
    /// What sent it, for the channel's activity.
    pub workflow_id: Option<common_domain::ids::WorkflowId>,
}

#[async_trait::async_trait]
pub trait TeamChannels: Send + Sync {
    /// Retriable failures are a busy or unreachable destination.
    async fn post(
        &self,
        tenant_id: TenantId,
        organization_id: OrganizationId,
        post: ChannelPost,
    ) -> Result<String, SavedSqlFailure>;
}

/// What module REST handlers usually read; a module may use a state of its own instead.
#[derive(Clone)]
pub struct ModuleRestState {
    pub store: Store,
    pub services: Services,
    pub feature_resolver: Arc<dyn Entitlements>,
    pub object_store: Arc<dyn ObjectStoreService>,
    /// `REST_API_EXTERNAL_URL`, without a trailing slash.
    pub api_url: String,
}

impl ModuleRestState {
    pub fn new(ctx: &ApiContext) -> Self {
        Self {
            store: ctx.store.clone(),
            services: ctx.services.clone(),
            feature_resolver: ctx.feature_resolver.clone(),
            object_store: ctx.object_store.clone(),
            api_url: ctx
                .config
                .rest_api_external_url
                .trim_end_matches('/')
                .to_string(),
        }
    }
}

#[async_trait::async_trait]
pub trait ApiModule: Send + Sync {
    fn id(&self) -> &'static str;

    /// The gates of this module's features, including those core checks on its behalf.
    fn feature_gates(&self) -> &'static [FeatureGate] {
        &[]
    }

    #[cfg(feature = "api")]
    fn grpc(&self, _ctx: &ApiContext, _routes: &mut tonic::service::RoutesBuilder) {}

    #[cfg(feature = "api")]
    async fn rest(&self, _ctx: &ApiContext) -> RestRoutes {
        RestRoutes::default()
    }

    #[cfg(feature = "api")]
    /// The operations `rest` publishes, for generating the spec without building any state.
    fn openapi(&self) -> Option<utoipa::openapi::OpenApi> {
        None
    }

    #[cfg(feature = "api")]
    /// The client API operations `rest` publishes.
    fn client_openapi(&self) -> Option<utoipa::openapi::OpenApi> {
        None
    }

    #[cfg(feature = "api")]
    /// The API v2 operations `rest` publishes (`RestRoutes::v2`).
    fn openapi_v2(&self) -> Option<utoipa::openapi::OpenApi> {
        None
    }

    #[cfg(feature = "api")]
    /// The client API v2 operations `rest` publishes (`RestRoutes::client_v2`).
    fn client_openapi_v2(&self) -> Option<utoipa::openapi::OpenApi> {
        None
    }

    #[cfg(feature = "api")]
    /// The edition serving the operations this module publishes, marked on each of them in the
    /// specs (`x-meteroid-edition`); an Enterprise module's by default. Core's are `oss`.
    fn spec_edition(&self) -> OperationEdition {
        OperationEdition::Enterprise
    }

    #[cfg(feature = "api")]
    /// The webhook events this module emits among those core documents but publishes only when
    /// a module emits them (`WebhookOutEventTypeEnum::needs_module`), by name.
    fn webhook_events(&self) -> &'static [&'static str] {
        &[]
    }

    #[cfg(feature = "api")]
    /// The access callers need on the gRPC services whose protos this module owns; core
    /// classifies every service of a core proto.
    fn route_policies(&self) -> &'static [RoutePolicy] {
        &[]
    }

    #[cfg(feature = "api")]
    /// The encoded descriptor sets of the protos this module owns, so the edition checks that
    /// `route_policies` classifies every one of their RPCs.
    fn grpc_descriptor_sets(&self) -> &'static [&'static [u8]] {
        &[]
    }

    #[cfg(feature = "api")]
    /// Lets platform admins with a live grant into organizations they are not members of.
    fn support_grants(&self, _ctx: &ApiContext) -> Option<SharedSupportGrantReader> {
        None
    }

    /// Replaces core's [`SeededSandboxes`], which gives a new organization no sandbox.
    fn sandboxes(&self, _ctx: &ApiContext) -> Option<Arc<dyn Sandboxes>> {
        None
    }

    /// Told when a tenant changes the currencies it bills in.
    fn tenant_currencies_listener(
        &self,
        _ctx: &ApiContext,
    ) -> Option<Arc<dyn TenantCurrenciesListener>> {
        None
    }

    /// A sandbox template the module adds, by its code, as the seed queue rebuilds it.
    fn sandbox_scenario(&self, _code: &str) -> Option<meteroid_seeder::presets::Scenario> {
        None
    }

    #[cfg(feature = "api")]
    fn rest_auth(&self, _ctx: &ApiContext) -> Option<Arc<dyn RestDelegatedAuth>> {
        None
    }

    #[cfg(feature = "api")]
    fn portal_licenses(&self, _ctx: &ApiContext) -> Option<Arc<dyn PortalLicenses>> {
        None
    }

    /// What customers may do in the portal; without it, everything is allowed.
    fn portal_policies(&self, _store: &Store) -> Option<Arc<dyn PortalPolicies>> {
        None
    }

    /// Built with the store, before any context exists.
    fn signal_hooks(&self) -> Option<Arc<dyn SignalHooks>> {
        None
    }

    fn member_hooks(&self) -> Option<Arc<dyn MemberHooks>> {
        None
    }

    fn segment_hooks(&self) -> Option<Arc<dyn SegmentHooks>> {
        None
    }

    /// The "Send to" rules of customer emails; without them, every email goes to everyone.
    fn email_audiences(&self) -> Option<Arc<dyn EmailAudiences>> {
        None
    }

    /// The configuration this module keeps per tenant, copied into a tenant started as a copy.
    fn tenant_copy(&self) -> Option<meteroid_store::hooks::ModuleTenantCopy> {
        None
    }

    /// The live usage controls; without them, core never watches usage live.
    fn credit_control_hooks(&self) -> Option<Arc<dyn CreditControlHooks>> {
        None
    }

    /// Moves this module's times derived from a customer's days when its zones change.
    fn timezone_hooks(&self) -> Option<Arc<dyn meteroid_store::hooks::TimezoneHooks>> {
        None
    }

    /// Serves the home dashboard's MRR and revenue figures in place of Postgres.
    fn revenue_stats(&self, _ctx: &ApiContext) -> Option<Arc<dyn RevenueStats>> {
        None
    }

    /// Runs saved SQL queries for the other modules; none without SQL access.
    fn saved_sql_queries(
        &self,
        _store: &Store,
        _config: &Config,
        _feature_resolver: Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn SavedSqlQueries>> {
        None
    }

    /// Posts to the tenant's notification channels for the other modules; none without them.
    fn team_channels(&self, _store: &Store, _egress: &Egress) -> Option<Arc<dyn TeamChannels>> {
        None
    }

    /// Replaces core's hook, which ignores history written after the fact.
    fn analytics_hook(
        &self,
        _store: &Store,
        _config: &Config,
        _egress: &Egress,
        _feature_resolver: Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn AnalyticsHook>> {
        None
    }

    /// Quote PDFs and their signature pages, in the API and the workers; core has none.
    fn quote_documents(&self, _deps: &QuoteDocumentsDeps) -> Option<Arc<dyn QuoteDocuments>> {
        None
    }

    /// The footer of customer emails, in the workers; core's names Meteroid.
    fn email_footer(
        &self,
        _store: &Arc<Store>,
        _feature_resolver: &Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn EmailFooter>> {
        None
    }

    /// What a subscription's usage adds so far to its next invoice; core's shows none.
    fn usage_cost_hooks(
        &self,
        _feature_resolver: &Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn UsageCostHooks>> {
        None
    }

    /// What a tenant may newly set up in credits; core's allows none of it.
    fn credit_policy(
        &self,
        _store: &Store,
        _feature_resolver: &Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn CreditPolicy>> {
        None
    }

    /// What customers may change on their subscriptions in the portal; core's refuses it.
    fn portal_self_service(
        &self,
        _store: &Store,
        _services: &Services,
        _feature_resolver: &Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn PortalSelfService>> {
        None
    }

    /// What a tenant may newly write of a schedule; core's allows none of it.
    fn schedule_writes(
        &self,
        _feature_resolver: &Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn ScheduleWrites>> {
        None
    }

    /// Customers' feature requests taken in from the portal and licensed installations; core's
    /// refuses them.
    fn feature_request_intake(&self, _store: &Store) -> Option<Arc<dyn FeatureRequestIntake>> {
        None
    }

    /// Once per process (API, workers or standalone), after migrations ran.
    async fn on_startup(&self, _store: &Store, _config: &Config) {}

    /// Subscribed to the process's event bus, in the API and the workers.
    fn event_handlers(
        &self,
        _store: &Store,
        _config: &Config,
    ) -> Vec<Arc<dyn EventHandler<Event>>> {
        Vec::new()
    }
}

/// What the quote documents hook is built from, the same in the API and the workers.
pub struct QuoteDocumentsDeps {
    pub config: Config,
    pub store: Store,
    pub object_store: Arc<dyn ObjectStoreService>,
    pub feature_resolver: Arc<dyn Entitlements>,
}

pub struct WorkerContext {
    pub config: Config,
    pub store: Arc<Store>,
    pub services: Arc<Services>,
    pub feature_resolver: Arc<dyn Entitlements>,
    pub analytics: Arc<dyn AnalyticsHook>,
    /// The metering reads that price usage not invoiced yet.
    pub pending_usage: Arc<dyn PendingUsageSource>,
    pub egress: Egress,
    pub object_store: Arc<dyn ObjectStoreService>,
    pub saved_sql: Option<Arc<dyn SavedSqlQueries>>,
    pub team_channels: Option<Arc<dyn TeamChannels>>,
    pub portal_policies: Option<Arc<dyn PortalPolicies>>,
    pub usage_costs: Arc<dyn UsageCostHooks>,
    pub credit_policy: Arc<dyn CreditPolicy>,
    pub portal_self_service: Arc<dyn PortalSelfService>,
    pub schedule_writes: Arc<dyn ScheduleWrites>,
    pub feature_requests: Arc<dyn FeatureRequestIntake>,
}

pub trait WorkerModule: Send + Sync {
    fn id(&self) -> &'static str;

    fn spawn(&self, ctx: &WorkerContext, join_set: &mut JoinSet<()>);

    /// Queues bound to a topic in SQL that this module consumes; core drains the others.
    fn consumed_queues(&self) -> &'static [meteroid_domain::pgmq::PgmqQueue] {
        &[]
    }
}

/// What an edition decides beyond its modules: how entitlements resolve, what the installation
/// is, and what happens around organizations. Built with the edition's settings.
pub trait Edition: Send + Sync {
    fn entitlements(&self, store: &Store) -> Arc<dyn Entitlements>;

    fn organization_hooks(&self, _config: &Config) -> Arc<dyn OrganizationHooks> {
        no_organization_hooks()
    }

    fn instance(&self) -> Arc<dyn InstanceEdition> {
        core_instance()
    }

    /// The SPDX identifier the edition is licensed under, when it is not core's.
    fn license(&self) -> Option<&'static str> {
        None
    }

    /// Settings found in the environment that the edition ignores, logged at startup.
    fn ignored_settings(&self) -> Vec<&'static str> {
        Vec::new()
    }
}

/// The OSS edition: no license, every installation alike.
pub struct CoreEdition;

impl Edition for CoreEdition {
    fn entitlements(&self, _store: &Store) -> Arc<dyn Entitlements> {
        Arc::new(OssEntitlements)
    }
}

/// The modules an edition is composed of, and the edition itself.
#[derive(Clone)]
pub struct Modules {
    pub api: Vec<Arc<dyn ApiModule>>,
    pub workers: Vec<Arc<dyn WorkerModule>>,
    pub edition: Arc<dyn Edition>,
}

impl Modules {
    pub fn new(edition: Arc<dyn Edition>) -> Self {
        Self {
            api: Vec::new(),
            workers: Vec::new(),
            edition,
        }
    }

    /// No module, on the OSS edition.
    pub fn core() -> Self {
        Self::new(Arc::new(CoreEdition))
    }

    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .api
            .iter()
            .map(|m| m.id().to_string())
            .chain(self.workers.iter().map(|m| m.id().to_string()))
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    pub async fn startup(&self, store: &Store, config: &Config) {
        for module in &self.api {
            module.on_startup(store, config).await;
        }
    }

    #[cfg(feature = "api")]
    pub fn support_grants(&self, ctx: &ApiContext) -> Option<SharedSupportGrantReader> {
        self.api
            .iter()
            .find_map(|module| module.support_grants(ctx))
    }

    pub fn tenant_currencies_listeners(
        &self,
        ctx: &ApiContext,
    ) -> Vec<Arc<dyn TenantCurrenciesListener>> {
        self.api
            .iter()
            .filter_map(|module| module.tenant_currencies_listener(ctx))
            .collect()
    }

    /// The template a queued sandbox seed is rebuilt from: a module's, else core's.
    pub fn sandbox_scenario(&self, code: &str) -> Option<meteroid_seeder::presets::Scenario> {
        self.api
            .iter()
            .find_map(|module| module.sandbox_scenario(code))
            .or_else(|| meteroid_seeder::presets::scenario_by_code(code))
    }

    pub fn sandboxes(&self, ctx: &ApiContext) -> Arc<dyn Sandboxes> {
        self.api
            .iter()
            .find_map(|module| module.sandboxes(ctx))
            .unwrap_or_else(|| Arc::new(SeededSandboxes::new(ctx)))
    }

    #[cfg(feature = "api")]
    pub fn rest_auth(&self, ctx: &ApiContext) -> Vec<Arc<dyn RestDelegatedAuth>> {
        self.api
            .iter()
            .filter_map(|module| module.rest_auth(ctx))
            .collect()
    }

    #[cfg(feature = "api")]
    pub fn portal_licenses(&self, ctx: &ApiContext) -> Option<Arc<dyn PortalLicenses>> {
        self.api
            .iter()
            .find_map(|module| module.portal_licenses(ctx))
    }

    pub fn portal_policies(&self, store: &Store) -> Option<Arc<dyn PortalPolicies>> {
        self.api
            .iter()
            .find_map(|module| module.portal_policies(store))
    }

    pub fn store_hooks(&self) -> StoreHooks {
        let core = StoreHooks::default();
        StoreHooks {
            timezone: self
                .api
                .iter()
                .filter_map(|module| module.timezone_hooks())
                .collect(),
            signals: self
                .api
                .iter()
                .find_map(|module| module.signal_hooks())
                .unwrap_or(core.signals),
            members: self
                .api
                .iter()
                .find_map(|module| module.member_hooks())
                .unwrap_or(core.members),
            credit: self
                .api
                .iter()
                .find_map(|module| module.credit_control_hooks())
                .unwrap_or(core.credit),
            segments: self
                .api
                .iter()
                .find_map(|module| module.segment_hooks())
                .unwrap_or(core.segments),
            email_audiences: self
                .api
                .iter()
                .find_map(|module| module.email_audiences())
                .unwrap_or(core.email_audiences),
            tenant_copy: self
                .api
                .iter()
                .filter_map(|module| module.tenant_copy())
                .collect(),
        }
    }

    pub fn revenue_stats(&self, ctx: &ApiContext) -> Arc<dyn RevenueStats> {
        self.api
            .iter()
            .find_map(|module| module.revenue_stats(ctx))
            .unwrap_or_else(|| postgres_revenue_stats(&ctx.store))
    }

    pub fn quote_documents(&self, deps: &QuoteDocumentsDeps) -> Arc<dyn QuoteDocuments> {
        self.api
            .iter()
            .find_map(|module| module.quote_documents(deps))
            .unwrap_or_else(no_quote_documents)
    }

    pub fn email_footer(
        &self,
        store: &Arc<Store>,
        feature_resolver: &Arc<dyn Entitlements>,
    ) -> Arc<dyn EmailFooter> {
        self.api
            .iter()
            .find_map(|module| module.email_footer(store, feature_resolver))
            .unwrap_or_else(core_email_footer)
    }

    pub fn usage_cost_hooks(
        &self,
        feature_resolver: &Arc<dyn Entitlements>,
    ) -> Arc<dyn UsageCostHooks> {
        self.api
            .iter()
            .find_map(|module| module.usage_cost_hooks(feature_resolver))
            .unwrap_or_else(no_usage_costs)
    }

    pub fn credit_policy(
        &self,
        store: &Store,
        feature_resolver: &Arc<dyn Entitlements>,
    ) -> Arc<dyn CreditPolicy> {
        self.api
            .iter()
            .find_map(|module| module.credit_policy(store, feature_resolver))
            .unwrap_or_else(meteroid_app::credit_policy::core_credit_policy)
    }

    pub fn portal_self_service(
        &self,
        store: &Store,
        services: &Services,
        feature_resolver: &Arc<dyn Entitlements>,
    ) -> Arc<dyn PortalSelfService> {
        self.api
            .iter()
            .find_map(|module| module.portal_self_service(store, services, feature_resolver))
            .unwrap_or_else(meteroid_app::portal::self_service::core_portal_self_service)
    }

    pub fn schedule_writes(
        &self,
        feature_resolver: &Arc<dyn Entitlements>,
    ) -> Arc<dyn ScheduleWrites> {
        self.api
            .iter()
            .find_map(|module| module.schedule_writes(feature_resolver))
            .unwrap_or_else(meteroid_app::schedule_writes::core_schedule_writes)
    }

    pub fn feature_request_intake(&self, store: &Store) -> Arc<dyn FeatureRequestIntake> {
        self.api
            .iter()
            .find_map(|module| module.feature_request_intake(store))
            .unwrap_or_else(meteroid_app::feature_requests::core_feature_request_intake)
    }

    pub fn consumes(&self, queue: meteroid_domain::pgmq::PgmqQueue) -> bool {
        self.workers
            .iter()
            .any(|module| module.consumed_queues().contains(&queue))
    }

    pub fn entitlements(&self, store: &Store) -> Arc<dyn Entitlements> {
        meteroid_app::features::with_bundled_gates(
            self.edition.entitlements(store),
            &self.feature_gates(),
        )
    }

    /// Core's gates, then the gates the modules declare, each code once, in module order.
    pub fn feature_gates(&self) -> Vec<FeatureGate> {
        let mut gates: Vec<FeatureGate> = Vec::new();
        let modules = self.api.iter().flat_map(|module| module.feature_gates());
        for gate in meteroid_app::features::CORE_GATES.iter().chain(modules) {
            if !gates.iter().any(|g| g.code == gate.code) {
                gates.push(*gate);
            }
        }
        gates
    }

    pub fn saved_sql_queries(
        &self,
        store: &Store,
        config: &Config,
        feature_resolver: Arc<dyn Entitlements>,
    ) -> Option<Arc<dyn SavedSqlQueries>> {
        self.api
            .iter()
            .find_map(|module| module.saved_sql_queries(store, config, feature_resolver.clone()))
    }

    pub fn team_channels(&self, store: &Store, egress: &Egress) -> Option<Arc<dyn TeamChannels>> {
        self.api
            .iter()
            .find_map(|module| module.team_channels(store, egress))
    }

    pub fn analytics_hook(
        &self,
        store: &Store,
        config: &Config,
        egress: &Egress,
    ) -> Arc<dyn AnalyticsHook> {
        let feature_resolver = self.entitlements(store);
        self.api
            .iter()
            .find_map(|module| {
                module.analytics_hook(store, config, egress, feature_resolver.clone())
            })
            .unwrap_or_else(no_analytics_hook)
    }

    #[cfg(feature = "api")]
    pub fn route_policies(&self) -> Vec<RoutePolicy> {
        self.api
            .iter()
            .flat_map(|module| module.route_policies().iter().copied())
            .collect()
    }

    #[cfg(feature = "api")]
    /// The edition's modules' share of the REST specs, under the edition's license when it has one.
    pub fn spec(&self) -> EditionSpec {
        let license = self.edition.license().map(|id| {
            utoipa::openapi::LicenseBuilder::new()
                .name(id)
                .identifier(Some(id))
                .build()
        });
        let merged = |docs: Vec<utoipa::openapi::OpenApi>| {
            let mut doc = docs.into_iter().fold(
                utoipa::openapi::OpenApiBuilder::new().build(),
                |mut merged, doc| {
                    merged.merge(doc);
                    merged
                },
            );
            doc.info.license = license.clone();
            doc
        };
        // Each module's operations marked with the edition serving them before they are merged.
        let marked = |module: &Arc<dyn ApiModule>, doc: Option<utoipa::openapi::OpenApi>| {
            doc.map(|mut doc| {
                meteroid_rest_common::spec::mark_operations(&mut doc, module.spec_edition());
                doc
            })
        };
        let v2_modules: Vec<(&'static str, utoipa::openapi::OpenApi)> = self
            .api
            .iter()
            .filter_map(|m| marked(m, m.openapi_v2()).map(|doc| (m.id(), doc)))
            .collect();
        EditionSpec {
            api: merged(
                self.api
                    .iter()
                    .filter_map(|m| marked(m, m.openapi()))
                    .collect(),
            ),
            client: merged(
                self.api
                    .iter()
                    .filter_map(|m| marked(m, m.client_openapi()))
                    .collect(),
            ),
            client_v2: merged(
                self.api
                    .iter()
                    .filter_map(|m| marked(m, m.client_openapi_v2()))
                    .collect(),
            ),
            api_v2: merged(v2_modules.iter().map(|(_, doc)| doc.clone()).collect()),
            api_v2_modules: v2_modules,
            webhook_events: self.webhook_events(),
        }
    }

    #[cfg(feature = "api")]
    /// The webhook events the modules emit among those only a module emits.
    pub fn webhook_events(&self) -> Vec<&'static str> {
        self.api
            .iter()
            .flat_map(|module| module.webhook_events().iter().copied())
            .collect()
    }
}
