//! Demo-data writes of Sandbox tenants, kept off the production repository traits.

use common_domain::ids::{BaseId, InvoiceId, OrganizationId, PaymentTransactionId, TenantId};
use diesel_models::enums::{
    InvoicePaymentStatus, InvoiceStatusEnum, PaymentStatusEnum, PaymentTypeEnum,
    TenantEnvironmentEnum,
};
use diesel_models::invoices::InvoiceRow;
use diesel_models::payments::PaymentTransactionRowNew;
use diesel_models::tenants::TenantRow;
use error_stack::{Report, bail};
use scoped_futures::ScopedFutureExt;

use crate::Store;
use crate::hooks::SandboxTemplate;
use diesel_models::customer_credit::CreditRecomputeMarkRow;
use diesel_models::sandbox_seed::SandboxSeedRow;
use meteroid_domain::Invoice;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::sandbox_seeds::SandboxSeed;

/// Raised once this process queues a seed: a test environment starts its seed queue only then,
/// so the many that seed nothing hold no connection for it.
pub static SEED_QUEUED: std::sync::LazyLock<tokio::sync::watch::Sender<bool>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::Sender::new(false));

pub const INTERRUPTED_SEED_REASON: &str =
    "Seeding was interrupted. Create a new sandbox to try again.";

#[async_trait::async_trait]
pub trait SandboxInterface {
    /// Records a declined card payment on a finalized, unpaid invoice of a Sandbox tenant and
    /// marks the invoice ERRORED, without touching any payment provider.
    async fn stage_sandbox_payment_failure(
        &self,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> StoreResult<Invoice>;

    /// Dates a seeded Sandbox's signatures before what they started, as a real book would have
    /// them: a subscription signed a week before it started, a pending cancellation given twelve
    /// days' notice (never later than now). Seeding writes them all today otherwise, and a target's
    /// past days would read as if billing never knew anything ahead.
    async fn backdate_sandbox_signatures(&self, tenant_id: TenantId) -> StoreResult<()>;

    async fn start_sandbox_seed(
        &self,
        tenant_id: TenantId,
        template: SandboxTemplate,
    ) -> StoreResult<()>;

    /// Queues the seed of a sandbox, for a worker to claim.
    async fn queue_sandbox_seed(
        &self,
        tenant_id: TenantId,
        template: SandboxTemplate,
    ) -> StoreResult<()>;

    /// Claims up to `limit` queued seeds, oldest first, with the template code of each.
    async fn claim_queued_sandbox_seeds(
        &self,
        limit: i64,
    ) -> StoreResult<Vec<(TenantId, Option<String>)>>;

    /// Whether an active tenant of the organization was seeded from `template` at its version.
    async fn organization_has_sandbox_edition(
        &self,
        organization_id: OrganizationId,
        template: SandboxTemplate,
    ) -> StoreResult<bool>;

    /// Completes the running seed, or fails it with a reason shown to the user.
    async fn finish_sandbox_seed(
        &self,
        tenant_id: TenantId,
        failure_reason: Option<String>,
    ) -> StoreResult<()>;

    /// Fails the seeds a dead process left running; their tenants' customers are marked for a
    /// recompute, as when a seed finishes.
    async fn reap_interrupted_sandbox_seeds(&self) -> StoreResult<Vec<TenantId>>;

    /// `None` for a tenant seeded before seeds were tracked.
    async fn get_sandbox_seed(&self, tenant_id: TenantId) -> StoreResult<Option<SandboxSeed>>;
}

#[async_trait::async_trait]
impl SandboxInterface for Store {
    async fn start_sandbox_seed(
        &self,
        tenant_id: TenantId,
        template: SandboxTemplate,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        SandboxSeedRow::start(&mut conn, tenant_id, template.code, template.version)
            .await
            .map_err(Into::<Report<StoreError>>::into)
    }

    async fn queue_sandbox_seed(
        &self,
        tenant_id: TenantId,
        template: SandboxTemplate,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        SandboxSeedRow::queue(&mut conn, tenant_id, template.code, template.version)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        SEED_QUEUED.send_replace(true);
        Ok(())
    }

    async fn claim_queued_sandbox_seeds(
        &self,
        limit: i64,
    ) -> StoreResult<Vec<(TenantId, Option<String>)>> {
        let mut conn = self.get_conn().await?;
        SandboxSeedRow::claim_queued(&mut conn, limit)
            .await
            .map_err(Into::<Report<StoreError>>::into)
    }

    async fn organization_has_sandbox_edition(
        &self,
        organization_id: OrganizationId,
        template: SandboxTemplate,
    ) -> StoreResult<bool> {
        let mut conn = self.get_conn().await?;
        SandboxSeedRow::organization_has_edition(
            &mut conn,
            organization_id,
            template.code,
            template.version,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)
    }

    async fn finish_sandbox_seed(
        &self,
        tenant_id: TenantId,
        failure_reason: Option<String>,
    ) -> StoreResult<()> {
        // The recompute leader skipped the tenant while it seeded: it judges every balance now.
        self.transaction(|conn| {
            async move {
                let finished = SandboxSeedRow::finish(conn, tenant_id, failure_reason)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                if finished {
                    CreditRecomputeMarkRow::mark_tenant_customers(conn, tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                }
                Ok(())
            }
            .scope_boxed()
        })
        .await
    }

    async fn reap_interrupted_sandbox_seeds(&self) -> StoreResult<Vec<TenantId>> {
        self.transaction(|conn| {
            async move {
                let reaped = SandboxSeedRow::fail_interrupted(conn, INTERRUPTED_SEED_REASON)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                for tenant_id in &reaped {
                    CreditRecomputeMarkRow::mark_tenant_customers(conn, *tenant_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                }
                Ok(reaped)
            }
            .scope_boxed()
        })
        .await
    }

    async fn get_sandbox_seed(&self, tenant_id: TenantId) -> StoreResult<Option<SandboxSeed>> {
        let mut conn = self.get_conn().await?;
        SandboxSeedRow::find(&mut conn, tenant_id)
            .await
            .map(|row| row.map(Into::into))
            .map_err(Into::<Report<StoreError>>::into)
    }

    async fn backdate_sandbox_signatures(&self, tenant_id: TenantId) -> StoreResult<()> {
        self.transaction(|conn| {
            async move {
                let tenant = TenantRow::find_by_id(conn, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                if tenant.environment != TenantEnvironmentEnum::Sandbox {
                    bail!(StoreError::InvalidArgument(
                        "only a sandbox's signatures are backdated".to_string()
                    ));
                }
                diesel_models::query::sandbox_seed::backdate_sandbox_signatures(conn, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                Ok(())
            }
            .scope_boxed()
        })
        .await
    }

    async fn stage_sandbox_payment_failure(
        &self,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> StoreResult<Invoice> {
        self.transaction(|conn| {
            async move {
                let tenant = TenantRow::find_by_id(conn, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                if tenant.environment != TenantEnvironmentEnum::Sandbox {
                    bail!(StoreError::InvalidArgument(
                        "payment failures can only be staged on sandbox tenants".to_string()
                    ));
                }

                let invoice = InvoiceRow::find_by_id(conn, tenant_id, invoice_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                if invoice.status != InvoiceStatusEnum::Finalized
                    || invoice.payment_status != InvoicePaymentStatus::Unpaid
                    || invoice.amount_due <= 0
                {
                    bail!(StoreError::InvalidArgument(
                        "only a finalized, unpaid invoice with an amount due can fail".to_string()
                    ));
                }

                PaymentTransactionRowNew {
                    id: PaymentTransactionId::new(),
                    tenant_id,
                    invoice_id: Some(invoice_id),
                    provider_transaction_id: None,
                    amount: invoice.amount_due,
                    currency: invoice.currency.clone(),
                    payment_method_id: None,
                    status: PaymentStatusEnum::Failed,
                    payment_type: PaymentTypeEnum::Payment,
                    error_type: Some("card_declined".to_string()),
                    processed_at: Some(common_clock::now().naive_utc()),
                    checkout_session_id: None,
                    pending_plan_version_id: None,
                    next_action: None,
                    initiated_by_customer_id: None,
                    pending_provider_intent_id: None,
                    pending_connection_id: None,
                    parent_transaction_id: None,
                    credit_note_id: None,
                    refund_mode: None,
                    reversal_reason: None,
                }
                .insert(conn)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

                // The declined attempt is recorded: the account reads the invoice Errored.
                crate::repositories::invoice_account::settle_tx(conn, tenant_id, invoice_id, None)
                    .await?
                    .row
                    .try_into()
            }
            .scope_boxed()
        })
        .await
    }
}
