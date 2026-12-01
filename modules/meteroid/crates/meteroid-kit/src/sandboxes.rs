//! Demo tenants seeded with sample data.

use std::sync::Arc;

use common_domain::ids::OrganizationId;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::Tenant;
use meteroid_domain::enums::EmailDeliveryMode;
use meteroid_domain::errors::StoreError;
use meteroid_grpc::meteroid::api::tenants::v1::SandboxPreset;
use meteroid_seeder::{presets, warmup};
use meteroid_store::hooks::{AnalyticsHook, PULSE_TEMPLATE, SandboxTemplate};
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
        PULSE_TEMPLATE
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

/// Seeds a preset, then finalizes it once its history is billed so the data reads as live.
#[derive(Clone)]
pub struct SeededSandboxes {
    store: Arc<Store>,
    services: Arc<Services>,
    analytics: Arc<dyn AnalyticsHook>,
}

impl SeededSandboxes {
    pub fn new(ctx: &ApiContext) -> Self {
        Self {
            store: Arc::new(ctx.store.clone()),
            services: Arc::new(ctx.services.clone()),
            analytics: ctx.analytics.clone(),
        }
    }

    /// Seeds `scenario`, then warms it up in the background.
    pub async fn create_scenario(
        &self,
        organization_id: OrganizationId,
        name: String,
        email_delivery_mode: Option<EmailDeliveryMode>,
        scenario: presets::Scenario,
    ) -> StoreResult<Tenant> {
        let tenant = presets::run_preset(
            &self.store,
            &self.services,
            scenario,
            organization_id,
            Some(name),
            email_delivery_mode,
            self.analytics.clone(),
        )
        .await?;
        warmup::spawn_sandbox_warmup(
            self.store.clone(),
            self.services.clone(),
            self.analytics.clone(),
            tenant.id,
        );
        Ok(tenant)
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
            SandboxPreset::Default => presets::default_scenario(),
            SandboxPreset::AiCredits => presets::ai_credits_scenario(),
            SandboxPreset::CurrenciesAndCoupons => presets::currencies_scenario(),
        };
        self.create_scenario(organization_id, name, email_delivery_mode, scenario)
            .await
    }
}
