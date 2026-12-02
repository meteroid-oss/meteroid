//! Demo tenants seeded with sample data.

use std::sync::Arc;

use common_domain::ids::{OrganizationId, TenantId};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::Tenant;
use meteroid_domain::enums::EmailDeliveryMode;
use meteroid_domain::errors::StoreError;
use meteroid_grpc::meteroid::api::tenants::v1::SandboxPreset;
use meteroid_seeder::{presets, warmup};
use meteroid_store::hooks::{AnalyticsHook, SandboxTemplate};
use meteroid_store::repositories::sandbox::SandboxInterface;
use meteroid_store::{Services, Store};

use crate::ApiContext;

#[async_trait::async_trait]
pub trait Sandboxes: Send + Sync {
    /// The demo tenant a new organization starts with, when the edition gives it one.
    async fn provision_for_signup(
        &self,
        _organization_id: OrganizationId,
    ) -> StoreResult<Option<Tenant>> {
        Ok(None)
    }

    async fn create(
        &self,
        organization_id: OrganizationId,
        name: String,
        email_delivery_mode: Option<EmailDeliveryMode>,
        preset: SandboxPreset,
    ) -> StoreResult<Tenant>;

    /// What a sandbox is seeded from by default. A sandbox of an older version of it, or seeded
    /// before templates were recorded, can be replaced by a new one.
    fn default_template(&self) -> SandboxTemplate {
        presets::scenarios::beacon::CORE_TEMPLATE
    }

    /// A new sandbox of the default template.
    async fn provision_default(
        &self,
        organization_id: OrganizationId,
        name: String,
    ) -> StoreResult<Tenant> {
        self.create(organization_id, name, None, SandboxPreset::Default)
            .await
    }

    /// A sandbox of a template an edition adds, by its code; core adds none.
    async fn create_template(
        &self,
        _organization_id: OrganizationId,
        _name: String,
        _email_delivery_mode: Option<EmailDeliveryMode>,
        template: &str,
    ) -> StoreResult<Tenant> {
        Err(Report::new(StoreError::InvalidArgument(format!(
            "No sandbox template `{template}` in this edition."
        ))))
    }
}

/// Creates a sandbox tenant and queues its seed; the seed queue seeds and warms it up.
#[derive(Clone)]
pub struct SeededSandboxes {
    store: Arc<Store>,
}

impl SeededSandboxes {
    pub fn new(ctx: &ApiContext) -> Self {
        Self {
            store: Arc::new(ctx.store.clone()),
        }
    }

    pub async fn create_scenario(
        &self,
        organization_id: OrganizationId,
        name: String,
        email_delivery_mode: Option<EmailDeliveryMode>,
        scenario: presets::Scenario,
    ) -> StoreResult<Tenant> {
        presets::enqueue_preset(
            &self.store,
            &scenario,
            organization_id,
            Some(name),
            email_delivery_mode,
        )
        .await
    }
}

#[async_trait::async_trait]
impl Sandboxes for SeededSandboxes {
    async fn create(
        &self,
        organization_id: OrganizationId,
        name: String,
        email_delivery_mode: Option<EmailDeliveryMode>,
        preset: SandboxPreset,
    ) -> StoreResult<Tenant> {
        let scenario = match preset {
            SandboxPreset::Default => presets::beacon_core_scenario(),
            SandboxPreset::AiCredits => presets::ai_credits_scenario(),
            SandboxPreset::CurrenciesAndCoupons => presets::currencies_scenario(),
        };
        self.create_scenario(organization_id, name, email_delivery_mode, scenario)
            .await
    }
}

const SEED_QUEUE_POLL: std::time::Duration = std::time::Duration::from_secs(2);
const UNKNOWN_TEMPLATE: &str =
    "This sandbox's example data is no longer available. Create a new sandbox.";

/// Runs queued sandbox seeds, at most `concurrency` at once: a seed, then its warmup, holds a slot
/// until done, so creating sandboxes cannot load the process past it.
pub async fn run_sandbox_seed_queue(
    store: Arc<Store>,
    services: Arc<Services>,
    analytics: Arc<dyn AnalyticsHook>,
    modules: crate::Modules,
    concurrency: usize,
) {
    let slots = Arc::new(tokio::sync::Semaphore::new(concurrency.max(1)));
    loop {
        let free = slots.available_permits();
        if free > 0 {
            match store.claim_queued_sandbox_seeds(free as i64).await {
                Ok(claimed) => {
                    for (tenant_id, template) in claimed {
                        let Ok(slot) = slots.clone().acquire_owned().await else {
                            return;
                        };
                        let scenario = template
                            .as_deref()
                            .and_then(|code| modules.sandbox_scenario(code));
                        let (store, services, analytics) =
                            (store.clone(), services.clone(), analytics.clone());
                        tokio::spawn(async move {
                            seed_and_warm(&store, &services, &analytics, tenant_id, scenario).await;
                            drop(slot);
                        });
                    }
                }
                Err(e) => tracing::warn!("sandbox seed queue: claim failed: {e:?}"),
            }
        }
        tokio::time::sleep(SEED_QUEUE_POLL).await;
    }
}

#[tracing::instrument(skip_all, fields(tenant_id = %tenant_id))]
async fn seed_and_warm(
    store: &Arc<Store>,
    services: &Arc<Services>,
    analytics: &Arc<dyn AnalyticsHook>,
    tenant_id: TenantId,
    scenario: Option<presets::Scenario>,
) {
    let Some(scenario) = scenario else {
        if let Err(e) = store
            .finish_sandbox_seed(tenant_id, Some(UNKNOWN_TEMPLATE.to_string()))
            .await
        {
            tracing::error!("sandbox seed queue: failing {tenant_id} failed: {e:?}");
        }
        return;
    };
    let edition = scenario.edition_warmup.clone();
    // A failure is recorded on the seed, for the user to see.
    if presets::seed_queued(store, services, tenant_id, scenario, analytics.as_ref())
        .await
        .is_err()
    {
        return;
    }
    if let Err(e) =
        warmup::warm_up_sandbox(store, services, analytics, tenant_id, edition.as_deref()).await
    {
        tracing::warn!("sandbox warmup failed for tenant {tenant_id}: {e:?}");
    }
}
