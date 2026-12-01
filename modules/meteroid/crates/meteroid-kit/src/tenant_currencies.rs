//! Told when a tenant changes the currencies it bills in.

use common_domain::ids::TenantId;

#[async_trait::async_trait]
pub trait TenantCurrenciesListener: Send + Sync {
    /// After the change is saved. It runs in the background, so it reports its own failures
    /// instead of failing the save.
    async fn currencies_changed(&self, tenant_id: TenantId, currencies: &[String]);
}
