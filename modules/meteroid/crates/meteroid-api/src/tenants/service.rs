use crate::tenants::error::TenantApiError;
use chrono::NaiveDateTime;
use common_domain::ids::TenantId;
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_app::conversions::ProtoConv;
use meteroid_app::features::{
    BRANDED_EXPERIENCE_NOT_IN_PLAN, ResolvedEntitlements, ensure_change_allowed,
    ensure_production_tenant_allowed, gates, tenant_limits,
};
use meteroid_domain::TenantEnvironmentEnum;
use meteroid_domain::sandbox_seeds::{SandboxSeed, SandboxSeedStatus};
use meteroid_domain::tenants::normalize_embed_origins;
use meteroid_grpc::meteroid::api::tenants::v1::{
    ActiveTenantRequest, ActiveTenantResponse, CancelTenantDeletionRequest,
    CancelTenantDeletionResponse, CreateTenantRequest, CreateTenantResponse, DeleteTenantRequest,
    DeleteTenantResponse, GetSandboxUpgradeRequest, GetSandboxUpgradeResponse,
    GetTenantByIdRequest, GetTenantByIdResponse, GetTenantSeedingStatusRequest,
    GetTenantSeedingStatusResponse, ListPendingDeletionTenantsRequest,
    ListPendingDeletionTenantsResponse, ListTenantsCurrenciesRequest,
    ListTenantsCurrenciesResponse, ListTenantsCurrenciesWithCustomerCountRequest,
    ListTenantsCurrenciesWithCustomerCountResponse, ListTenantsRequest, ListTenantsResponse,
    PendingDeletionTenant, RegenerateSandboxRequest, RegenerateSandboxResponse,
    ResumeTenantRequest, ResumeTenantResponse, SandboxPreset,
    UpdateTenantAvailableCurrenciesRequest, UpdateTenantAvailableCurrenciesResponse,
    UpdateTenantRequest, UpdateTenantResponse,
    list_tenants_currencies_with_customer_count_response::ListCurrency,
    tenants_service_server::TenantsService,
};
use meteroid_store::hooks::{AnalyticsProgress, SandboxTemplate};
use meteroid_store::repositories::sandbox::SandboxInterface;
use meteroid_store::repositories::tenants::TENANT_RESTORE_WINDOW;
use meteroid_store::repositories::{OrganizationsInterface, TenantInterface};
use tonic::{Request, Response, Status};

use super::{TenantServiceComponents, mapping};

const SEEDING_GRACE: chrono::Duration = chrono::Duration::minutes(3);
const SEEDING_MAX_DURATION: chrono::Duration = chrono::Duration::minutes(30);

/// Whether a seed still fills its sandbox: its Postgres data and catch-up, then the analytics
/// derived from them. `analytics` is `None` without analytics or before Postgres is done.
fn seeding_in_progress(
    seed: Option<&SandboxSeed>,
    pending: u64,
    elapsed: chrono::Duration,
    analytics: Option<AnalyticsProgress>,
) -> bool {
    if elapsed > SEEDING_MAX_DURATION {
        return false;
    }
    match seed {
        Some(seed) => match seed.status {
            SandboxSeedStatus::InProgress => true,
            SandboxSeedStatus::Failed => false,
            // Before the subscriptions exist `pending` is 0 although seeding isn't finished.
            SandboxSeedStatus::Completed => {
                pending > 0 || analytics_pending(seed.started_at, analytics)
            }
        },
        // Seeded before seeds were tracked.
        None => pending > 0 || elapsed < SEEDING_GRACE,
    }
}

/// The warmup after a seed prepares its analytics (settled invoices, history re-derived, plan):
/// they are ready once it did, and the projection derived everything committed up to then.
fn analytics_pending(seed_started_at: NaiveDateTime, analytics: Option<AnalyticsProgress>) -> bool {
    let Some(progress) = analytics else {
        return false;
    };
    match progress.sandbox_prepared_at {
        Some(prepared) if prepared >= seed_started_at => progress.derived_through < prepared,
        _ => true,
    }
}

/// The environments a plan lets an organization create: a sandbox needs `admin_sandboxes` (but
/// for [`ensure_sandbox_entitled`]'s), QA and staging `staging_environments`.
fn ensure_environment_entitled(
    environment: &TenantEnvironmentEnum,
    resolved: &ResolvedEntitlements,
) -> Result<(), Status> {
    let (gate, refusal) = match environment {
        TenantEnvironmentEnum::Sandbox => (
            gates::ADMIN_SANDBOXES,
            "Creating sandboxes is not enabled for this organization.",
        ),
        TenantEnvironmentEnum::Qa | TenantEnvironmentEnum::Staging => (
            gates::STAGING_ENVIRONMENTS,
            "QA and staging tenants are not in this organization's plan.",
        ),
        _ => return Ok(()),
    };
    if resolved.is_enabled(gate) {
        Ok(())
    } else {
        Err(Status::permission_denied(refusal))
    }
}

/// Each seeds a backdated history: without `admin_sandboxes`, deleting and creating again is
/// limited too.
const MAX_SANDBOXES_PER_DAY: i64 = 3;

/// Without `admin_sandboxes`, an organization holds one sandbox of the default example: the
/// signup's or onboarding's, or one made again after deleting it.
fn ensure_sandbox_entitled(
    resolved: &ResolvedEntitlements,
    holds_a_sandbox: bool,
    preset: SandboxPreset,
    template: Option<&str>,
) -> Result<(), Status> {
    if resolved.is_enabled(gates::ADMIN_SANDBOXES)
        || (!holds_a_sandbox && preset == SandboxPreset::Default && template.is_none())
    {
        Ok(())
    } else {
        Err(Status::permission_denied(
            "This organization holds one sandbox of the default example: delete it to create another.",
        ))
    }
}

/// Seeded from an older version of `current`, or before templates were recorded.
fn is_older_edition(seed: Option<&SandboxSeed>, current: SandboxTemplate) -> bool {
    match seed {
        Some(seed) if seed.status == SandboxSeedStatus::InProgress => false,
        Some(SandboxSeed {
            template: Some((code, version)),
            ..
        }) => code == current.code && *version < current.version,
        _ => true,
    }
}

impl TenantServiceComponents {
    /// Without `admin_sandboxes`, an organization holds one active sandbox: restoring another
    /// waits for its deletion.
    async fn one_sandbox(&self, organization_id: common_domain::ids::OrganizationId) -> bool {
        !self
            .feature_resolver
            .resolve(organization_id)
            .await
            .is_enabled(gates::ADMIN_SANDBOXES)
    }

    /// Once per edition: none once the organization has a sandbox of the current one.
    async fn sandbox_upgrade_available(
        &self,
        tenant: &meteroid_domain::Tenant,
    ) -> Result<bool, Status> {
        if tenant.environment != TenantEnvironmentEnum::Sandbox || tenant.archived_at.is_some() {
            return Ok(false);
        }
        let current = self.sandboxes.default_template();
        let seed = self
            .store
            .get_sandbox_seed(tenant.id)
            .await
            .map_err(Into::<TenantApiError>::into)?;
        if !is_older_edition(seed.as_ref(), current) {
            return Ok(false);
        }
        let has_current = self
            .store
            .organization_has_sandbox_edition(tenant.organization_id, current)
            .await
            .map_err(Into::<TenantApiError>::into)?;
        Ok(!has_current)
    }
}

#[tonic::async_trait]
impl TenantsService for TenantServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn get_sandbox_upgrade(
        &self,
        request: Request<GetSandboxUpgradeRequest>,
    ) -> Result<Response<GetSandboxUpgradeResponse>, Status> {
        let organization_id = request.organization()?;
        let tenant_id = TenantId::from_proto(request.into_inner().tenant_id)?;
        let tenant = self
            .store
            .find_tenant_by_id_and_organization(tenant_id, organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        Ok(Response::new(GetSandboxUpgradeResponse {
            available: self.sandbox_upgrade_available(&tenant).await?,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn regenerate_sandbox(
        &self,
        request: Request<RegenerateSandboxRequest>,
    ) -> Result<Response<RegenerateSandboxResponse>, Status> {
        request.require_admin()?;
        let actor = request.actor_user()?;
        let organization_id = request.organization()?;
        let request_context = meteroid_app::security_context::from_request(&request);
        let tenant_id = TenantId::from_proto(request.into_inner().tenant_id)?;

        let tenant = self
            .store
            .find_tenant_by_id_and_organization(tenant_id, organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;
        if !self.sandbox_upgrade_available(&tenant).await? {
            return Err(Status::failed_precondition(
                "This sandbox is already on the latest edition, or was already regenerated.",
            ));
        }

        let set_aside = self
            .store
            .set_aside_sandbox(organization_id, tenant_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;
        let one_sandbox = self.one_sandbox(organization_id).await;
        let created = match self
            .sandboxes
            .provision_default(organization_id, set_aside.name.clone())
            .await
        {
            Ok(created) => created,
            Err(e) => {
                if let Err(restore) = self
                    .store
                    .restore_set_aside_sandbox(organization_id, tenant_id, &set_aside, one_sandbox)
                    .await
                {
                    log::error!(
                        "restoring sandbox {tenant_id} after a failed regeneration: {restore:?}"
                    );
                }
                return Err(TenantApiError::from(e).into());
            }
        };
        let kept = if one_sandbox {
            self.store
                .keep_replacement_sandbox(organization_id, created.id, &set_aside)
                .await
                .map_err(Into::<TenantApiError>::into)?
        } else {
            true
        };
        // Already marked: this records the deletion in the security log.
        self.store
            .schedule_tenant_deletion(actor, organization_id, tenant_id, request_context)
            .await
            .map_err(Into::<TenantApiError>::into)?;
        // The new sandbox took the previous one's slug; the notification clears other replicas.
        self.store.slug_ids.clear();
        if !kept {
            return Err(Status::aborted(
                "A sandbox was restored meanwhile, so the regenerated one was discarded.",
            ));
        }
        let previous = self
            .store
            .find_tenant_by_id_and_organization(tenant_id, organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        Ok(Response::new(RegenerateSandboxResponse {
            tenant: Some(mapping::tenants::domain_to_server(created)),
            previous: Some(mapping::tenants::domain_to_server(previous)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn update_tenant(
        &self,
        request: Request<UpdateTenantRequest>,
    ) -> Result<Response<UpdateTenantResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let actor = request.actor_typed()?;
        // Moving a tenant in or out of production decides whether it charges real money: an
        // admin's call, as deleting it is.
        let admin = request.require_admin();

        let inner = request
            .into_inner()
            .data
            .ok_or(TenantApiError::MissingArgument(
                "No data provided".to_string(),
            ))?;

        let req = mapping::tenants::update_req_to_domain(inner)?;

        if req.documents_as_production.is_some() {
            admin.clone()?;
        }
        if let Some(environment) = &req.environment {
            let current = self
                .store
                .find_tenant_by_id(tenant_id)
                .await
                .map_err(Into::<TenantApiError>::into)?;
            if current.tenant.environment != *environment {
                admin?;
                ensure_environment_entitled(
                    environment,
                    &self.feature_resolver.resolve(organization_id).await,
                )?;
                if *environment == TenantEnvironmentEnum::Production {
                    ensure_production_tenant_allowed(
                        self.feature_resolver.as_ref(),
                        &self.store,
                        organization_id,
                    )
                    .await?;
                }
            }
        }
        // No longer offered: a tenant that has it keeps it, or turns it off for good.
        if req.keep_last_events == Some(true) {
            let current = self
                .store
                .find_tenant_by_id(tenant_id)
                .await
                .map_err(Into::<TenantApiError>::into)?;
            if !current.tenant.keep_last_events {
                return Err(Status::failed_precondition(
                    "Keeping the last copy of re-sent events is no longer offered",
                ));
            }
        }
        if let Some(origins) = &req.portal_embed_origins {
            let current = self
                .store
                .get_portal_embed_origins(tenant_id)
                .await
                .map_err(Into::<TenantApiError>::into)?;
            let origins = normalize_embed_origins(origins.clone())
                .map_err(|e| Status::invalid_argument(e.to_string()))?;
            let adds = origins.iter().any(|o| !current.contains(o));
            ensure_change_allowed(
                self.feature_resolver.as_ref(),
                organization_id,
                tenant_id,
                gates::BRANDED_EXPERIENCE,
                adds,
                BRANDED_EXPERIENCE_NOT_IN_PLAN,
            )
            .await?;
        }

        let organization = self
            .store
            .get_organization_by_id(organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        let limits = tenant_limits(self.feature_resolver.as_ref(), organization_id).await;
        let res = self
            .store
            .update_tenant_within_quota(actor, req, organization_id, tenant_id, limits)
            .await
            .map(mapping::tenants::domain_to_server)
            .map_err(Into::<TenantApiError>::into)?;

        self.store.slug_ids.remove(&organization.slug, &res.slug);

        Ok(Response::new(UpdateTenantResponse { tenant: Some(res) }))
    }

    #[tracing::instrument(skip_all)]
    async fn active_tenant(
        &self,
        request: Request<ActiveTenantRequest>,
    ) -> Result<Response<ActiveTenantResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;

        let tenant = self
            .store
            .find_tenant_by_id_and_organization(tenant_id, organization_id)
            .await
            .map(mapping::tenants::domain_to_server)
            .map_err(Into::<TenantApiError>::into)?;

        // Primary activity signal (throttled): the app loads this on every tenant
        // page. Powers sandbox freshness and unused-tenant detection; never fail on it.
        let _ = self.store.touch_tenant_activity(tenant_id).await;

        let organization = self
            .store
            .get_organization_by_id(organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        Ok(Response::new(ActiveTenantResponse {
            tenant: Some(tenant),
            trade_name: organization.trade_name,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn list_tenants(
        &self,
        request: Request<ListTenantsRequest>,
    ) -> Result<Response<ListTenantsResponse>, Status> {
        let organization = request.organization()?;

        let result = self
            .store
            .list_tenants_by_organization_id(organization)
            .await
            .map(|x| {
                x.into_iter()
                    .map(mapping::tenants::domain_to_server)
                    .collect()
            })
            .map_err(Into::<TenantApiError>::into)?;

        Ok(Response::new(ListTenantsResponse { tenants: result }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_tenant_by_id(
        &self,
        request: Request<GetTenantByIdRequest>,
    ) -> Result<Response<GetTenantByIdResponse>, Status> {
        let organization_id = request.organization()?;

        let req = request.into_inner();
        let tenant_id = TenantId::from_proto(req.tenant_id)?;

        let domain_tenant = self
            .store
            .find_tenant_by_id_and_organization(tenant_id, organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        // Best-effort activity signal (throttled): powers sandbox freshness and
        // unused-tenant detection. Never fail the request on it.
        let _ = self.store.touch_tenant_activity(tenant_id).await;

        Ok(Response::new(GetTenantByIdResponse {
            tenant: Some(mapping::tenants::domain_to_server(domain_tenant)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_tenant_seeding_status(
        &self,
        request: Request<GetTenantSeedingStatusRequest>,
    ) -> Result<Response<GetTenantSeedingStatusResponse>, Status> {
        let organization_id = request.organization()?;
        let tenant_id = TenantId::from_proto(request.into_inner().tenant_id)?;

        // Scope check: the tenant must belong to the caller's organization.
        let tenant = self
            .store
            .find_tenant_by_id_and_organization(tenant_id, organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        let seed = self
            .store
            .get_sandbox_seed(tenant_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        // Past this window seeding is over: a sandbox still lagging behind is stuck, and a failure is old news.
        let now = common_clock::wall().naive_utc();
        let started_at = seed.as_ref().map_or(tenant.created_at, |s| s.started_at);
        if now - started_at > SEEDING_MAX_DURATION {
            return Ok(Response::new(GetTenantSeedingStatusResponse {
                in_progress: false,
                pending_subscriptions: 0,
                failed: false,
                failure_reason: None,
            }));
        }

        if let Some(seed) = &seed
            && seed.status == SandboxSeedStatus::Failed
        {
            return Ok(Response::new(GetTenantSeedingStatusResponse {
                in_progress: false,
                pending_subscriptions: 0,
                failed: true,
                failure_reason: seed.failure_reason.clone(),
            }));
        }

        let pending = self
            .store
            .count_subscriptions_pending_catchup(tenant_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        let analytics = match &seed {
            Some(seed) if seed.status == SandboxSeedStatus::Completed && pending == 0 => {
                self.analytics.analytics_progress(tenant_id).await
            }
            _ => None,
        };
        let in_progress = seeding_in_progress(seed.as_ref(), pending, now - started_at, analytics);

        Ok(Response::new(GetTenantSeedingStatusResponse {
            in_progress,
            pending_subscriptions: pending as u32,
            failed: false,
            failure_reason: None,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn resume_tenant(
        &self,
        request: Request<ResumeTenantRequest>,
    ) -> Result<Response<ResumeTenantResponse>, Status> {
        let organization_id = request.organization()?;
        let tenant_id = TenantId::from_proto(request.into_inner().tenant_id)?;

        let mut domain_tenant = self
            .store
            .find_tenant_by_id_and_organization(tenant_id, organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        self.store
            .resume_tenant(tenant_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;
        domain_tenant.status = meteroid_domain::enums::TenantStatusEnum::Active;

        Ok(Response::new(ResumeTenantResponse {
            tenant: Some(mapping::tenants::domain_to_server(domain_tenant)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn create_tenant(
        &self,
        request: Request<CreateTenantRequest>,
    ) -> Result<Response<CreateTenantResponse>, Status> {
        let organization_id = request.organization()?;

        let admin = request.require_admin();
        let request = request.into_inner();
        let preset = request.sandbox_preset();
        let template = request
            .sandbox_template
            .clone()
            .filter(|template| !template.trim().is_empty());
        if request.copy_from.is_some() {
            return Err(Status::failed_precondition(
                "Starting a tenant as a copy of another is disabled for now",
            ));
        }
        let req = mapping::tenants::create_req_to_domain(request)?;
        let resolved = self.feature_resolver.resolve(organization_id).await;
        if req.environment == TenantEnvironmentEnum::Sandbox {
            let holds_a_sandbox = self
                .store
                .get_organizations_with_tenants_by_id(organization_id)
                .await
                .map_err(Into::<TenantApiError>::into)?
                .tenants
                .iter()
                .any(|t| {
                    t.environment == TenantEnvironmentEnum::Sandbox && t.archived_at.is_none()
                });
            ensure_sandbox_entitled(&resolved, holds_a_sandbox, preset, template.as_deref())?;
            if !resolved.is_enabled(gates::ADMIN_SANDBOXES)
                && self
                    .store
                    .count_sandboxes_created_today(organization_id)
                    .await
                    .map_err(Into::<TenantApiError>::into)?
                    >= MAX_SANDBOXES_PER_DAY
            {
                return Err(Status::resource_exhausted(format!(
                    "This organization created {MAX_SANDBOXES_PER_DAY} sandboxes today: try again tomorrow"
                )));
            }
        } else {
            ensure_environment_entitled(&req.environment, &resolved)?;
        }

        if req.environment == TenantEnvironmentEnum::Production {
            admin?;
            ensure_production_tenant_allowed(
                self.feature_resolver.as_ref(),
                &self.store,
                organization_id,
            )
            .await?;
        }

        let limits = tenant_limits(self.feature_resolver.as_ref(), organization_id).await;
        let res = if req.environment == TenantEnvironmentEnum::Sandbox {
            match template {
                Some(template) => {
                    self.sandboxes
                        .create_template(
                            organization_id,
                            req.name,
                            req.email_delivery_mode,
                            &template,
                        )
                        .await
                }
                None => {
                    self.sandboxes
                        .create(organization_id, req.name, req.email_delivery_mode, preset)
                        .await
                }
            }
            .map_err(Into::<TenantApiError>::into)?
        } else {
            self.store
                .insert_tenant_within_quota(req, organization_id, limits)
                .await
                .map_err(Into::<TenantApiError>::into)?
        };

        Ok(Response::new(CreateTenantResponse {
            tenant: Some(mapping::tenants::domain_to_server(res)),
            copied: vec![],
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn delete_tenant(
        &self,
        request: Request<DeleteTenantRequest>,
    ) -> Result<Response<DeleteTenantResponse>, Status> {
        request.require_admin()?;
        let actor = request.actor_user()?;
        let organization_id = request.organization()?;
        let request_context = meteroid_app::security_context::from_request(&request);
        let tenant_id = TenantId::from_proto(request.into_inner().tenant_id)?;

        let organization_deleted = self
            .store
            .schedule_tenant_deletion(actor, organization_id, tenant_id, request_context)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        Ok(Response::new(DeleteTenantResponse {
            organization_deleted,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn list_pending_deletion_tenants(
        &self,
        request: Request<ListPendingDeletionTenantsRequest>,
    ) -> Result<Response<ListPendingDeletionTenantsResponse>, Status> {
        request.require_admin()?;
        let organization_id = request.organization()?;

        let restorable = self
            .store
            .list_restorable_tenants(organization_id)
            .await
            .map_err(Into::<TenantApiError>::into)?;
        let active_sandbox = if self.one_sandbox(organization_id).await
            && restorable
                .iter()
                .any(|t| t.environment == TenantEnvironmentEnum::Sandbox)
        {
            self.store
                .list_active_sandboxes(organization_id)
                .await
                .map_err(Into::<TenantApiError>::into)?
                .into_iter()
                .next()
        } else {
            None
        };
        let tenants = restorable
            .into_iter()
            .filter_map(|tenant| {
                let deleted_at = tenant.archived_at?;
                let blocked_by = active_sandbox
                    .clone()
                    .filter(|_| tenant.environment == TenantEnvironmentEnum::Sandbox);
                Some(PendingDeletionTenant {
                    deleted_at: deleted_at.as_proto(),
                    restorable_until: (deleted_at + TENANT_RESTORE_WINDOW).as_proto(),
                    tenant: Some(mapping::tenants::domain_to_server(tenant)),
                    active_sandbox: blocked_by.map(mapping::tenants::domain_to_server),
                })
            })
            .collect();

        Ok(Response::new(ListPendingDeletionTenantsResponse {
            tenants,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn cancel_tenant_deletion(
        &self,
        request: Request<CancelTenantDeletionRequest>,
    ) -> Result<Response<CancelTenantDeletionResponse>, Status> {
        request.require_admin()?;
        let actor = request.actor_user()?;
        let organization_id = request.organization()?;
        let request_context = meteroid_app::security_context::from_request(&request);
        let tenant_id = TenantId::from_proto(request.into_inner().tenant_id)?;

        let one_sandbox = self.one_sandbox(organization_id).await;
        let tenant = self
            .store
            .cancel_tenant_deletion(
                actor,
                organization_id,
                tenant_id,
                one_sandbox,
                request_context,
            )
            .await
            .map_err(Into::<TenantApiError>::into)?;

        Ok(Response::new(CancelTenantDeletionResponse {
            tenant: Some(mapping::tenants::domain_to_server(tenant)),
        }))
    }

    async fn list_tenant_currencies(
        &self,
        request: Request<ListTenantsCurrenciesRequest>,
    ) -> Result<Response<ListTenantsCurrenciesResponse>, Status> {
        let tenant = request.tenant()?;

        let res = self
            .store
            .list_tenant_currencies(tenant)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        Ok(Response::new(ListTenantsCurrenciesResponse {
            currencies: res,
        }))
    }

    async fn list_tenant_currencies_with_customer_count(
        &self,
        request: Request<ListTenantsCurrenciesWithCustomerCountRequest>,
    ) -> Result<Response<ListTenantsCurrenciesWithCustomerCountResponse>, Status> {
        let tenant = request.tenant()?;

        let res = self
            .store
            .list_tenant_currencies_with_customer_count(tenant)
            .await
            .map_err(Into::<TenantApiError>::into)?;

        Ok(Response::new(
            ListTenantsCurrenciesWithCustomerCountResponse {
                currencies: res
                    .into_iter()
                    .map(|(c, cc)| ListCurrency {
                        currency: c,
                        customer_count: cc,
                    })
                    .collect(),
            },
        ))
    }

    async fn update_tenant_available_currencies(
        &self,
        request: Request<UpdateTenantAvailableCurrenciesRequest>,
    ) -> Result<Response<UpdateTenantAvailableCurrenciesResponse>, Status> {
        let tenant = request.tenant()?;
        let res = self
            .store
            .update_tenant_available_currencies(tenant, request.into_inner().currencies)
            .await
            .map_err(Into::<TenantApiError>::into)?;
        for listener in &self.currency_listeners {
            let listener = listener.clone();
            let currencies = res.clone();
            tokio::spawn(async move { listener.currencies_changed(tenant, &currencies).await });
        }

        Ok(Response::new(UpdateTenantAvailableCurrenciesResponse {
            currencies: res,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sandbox_needs_its_gate_and_qa_or_staging_theirs() {
        let none = ResolvedEntitlements::with_enabled(&[]);
        assert!(ensure_environment_entitled(&TenantEnvironmentEnum::Development, &none).is_ok());
        assert!(ensure_environment_entitled(&TenantEnvironmentEnum::Production, &none).is_ok());
        for environment in [
            TenantEnvironmentEnum::Sandbox,
            TenantEnvironmentEnum::Qa,
            TenantEnvironmentEnum::Staging,
        ] {
            assert!(ensure_environment_entitled(&environment, &none).is_err());
            assert!(
                ensure_environment_entitled(&environment, &ResolvedEntitlements::outage()).is_err()
            );
        }
        let sandboxes = ResolvedEntitlements::with_enabled(&[gates::ADMIN_SANDBOXES]);
        assert!(ensure_environment_entitled(&TenantEnvironmentEnum::Sandbox, &sandboxes).is_ok());
        assert!(ensure_environment_entitled(&TenantEnvironmentEnum::Qa, &sandboxes).is_err());
        let staging = ResolvedEntitlements::with_enabled(&[gates::STAGING_ENVIRONMENTS]);
        assert!(ensure_environment_entitled(&TenantEnvironmentEnum::Staging, &staging).is_ok());
        assert!(ensure_environment_entitled(&TenantEnvironmentEnum::Qa, &staging).is_ok());
    }

    #[test]
    fn one_default_sandbox_is_everyones_and_more_need_the_gate() {
        let none = ResolvedEntitlements::with_enabled(&[]);
        assert!(ensure_sandbox_entitled(&none, false, SandboxPreset::Default, None).is_ok());
        assert!(ensure_sandbox_entitled(&none, true, SandboxPreset::Default, None).is_err());
        assert!(ensure_sandbox_entitled(&none, false, SandboxPreset::AiCredits, None).is_err());
        assert!(
            ensure_sandbox_entitled(&none, false, SandboxPreset::Default, Some("saas")).is_err()
        );
        let flagged = ResolvedEntitlements::with_enabled(&[gates::ADMIN_SANDBOXES]);
        assert!(ensure_sandbox_entitled(&flagged, true, SandboxPreset::AiCredits, None).is_ok());
    }

    fn at(minutes: i64) -> NaiveDateTime {
        chrono::DateTime::from_timestamp(1_800_000_000, 0)
            .unwrap()
            .naive_utc()
            + chrono::Duration::minutes(minutes)
    }

    fn seed(status: SandboxSeedStatus) -> SandboxSeed {
        SandboxSeed {
            status,
            failure_reason: None,
            started_at: at(0),
            finished_at: None,
            template: None,
        }
    }

    fn progress(derived_through: i64, prepared_at: Option<i64>) -> Option<AnalyticsProgress> {
        Some(AnalyticsProgress {
            derived_through: at(derived_through),
            sandbox_prepared_at: prepared_at.map(at),
        })
    }

    fn seeding(
        seed: Option<&SandboxSeed>,
        pending: u64,
        elapsed_minutes: i64,
        analytics: Option<AnalyticsProgress>,
    ) -> bool {
        seeding_in_progress(
            seed,
            pending,
            chrono::Duration::minutes(elapsed_minutes),
            analytics,
        )
    }

    #[test]
    fn postgres_seeding_is_in_progress_whatever_the_analytics() {
        let running = seed(SandboxSeedStatus::InProgress);
        assert!(seeding(Some(&running), 0, 1, progress(10, Some(5))));
        let completed = seed(SandboxSeedStatus::Completed);
        assert!(seeding(Some(&completed), 3, 1, progress(10, Some(5))));
        assert!(!seeding(Some(&seed(SandboxSeedStatus::Failed)), 0, 1, None));
    }

    #[test]
    fn a_completed_seed_waits_for_its_analytics() {
        let completed = seed(SandboxSeedStatus::Completed);
        assert!(
            seeding(Some(&completed), 0, 5, progress(4, None)),
            "the warmup has not prepared the analytics yet"
        );
        assert!(
            seeding(Some(&completed), 0, 5, progress(4, Some(-60))),
            "prepared for an earlier seed of the tenant"
        );
        assert!(
            seeding(Some(&completed), 0, 5, progress(3, Some(4))),
            "the projection is behind the warmup"
        );
        assert!(!seeding(Some(&completed), 0, 5, progress(4, Some(4))));
        assert!(!seeding(Some(&completed), 0, 5, progress(6, Some(4))));
    }

    #[test]
    fn without_analytics_a_completed_seed_is_done_once_caught_up() {
        let completed = seed(SandboxSeedStatus::Completed);
        assert!(!seeding(Some(&completed), 0, 5, None));
        assert!(seeding(Some(&completed), 1, 5, None));
        assert!(seeding(None, 1, 5, None));
        assert!(
            seeding(None, 0, 2, None),
            "within the grace of untracked seeds"
        );
        assert!(!seeding(None, 0, 4, None));
    }

    #[test]
    fn seeding_never_outlasts_its_maximum() {
        let completed = seed(SandboxSeedStatus::Completed);
        assert!(seeding(Some(&completed), 0, 30, progress(1, None)));
        assert!(!seeding(Some(&completed), 0, 31, progress(1, None)));
        assert!(!seeding(
            Some(&seed(SandboxSeedStatus::InProgress)),
            4,
            31,
            None
        ));
    }
}
