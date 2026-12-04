use crate::store::Store;
use common_domain::ids::{BankAccountId, TenantId};
use common_eventbus::Event;
use diesel_models::bank_accounts::{BankAccountRow, BankAccountRowNew, BankAccountRowPatch};
use error_stack::Report;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::errors::{FieldRefusal, StoreError};
use meteroid_domain::{self as domain, StoreResult};
use meteroid_domain::{BankAccount, BankAccountPatch};

#[async_trait::async_trait]
pub trait BankAccountsInterface {
    async fn list_bank_accounts(&self, tenant_id: TenantId) -> StoreResult<Vec<BankAccount>>;

    async fn get_bank_account_by_id(
        &self,
        id: BankAccountId,
        tenant_id: TenantId,
    ) -> StoreResult<BankAccount>;

    async fn delete_bank_account(&self, id: BankAccountId, tenant_id: TenantId) -> StoreResult<()>;

    async fn insert_bank_account(
        &self,
        actor: Actor,
        plan: domain::BankAccountNew,
    ) -> StoreResult<BankAccount>;

    async fn patch_bank_account(
        &self,
        plan: BankAccountPatch,
        actor: Actor,
    ) -> StoreResult<BankAccount>;

    /// Refuses a bank transfer to an account that is not the tenant's or not in `currency`, as
    /// a subscription's creation does.
    async fn check_transfer_account(
        &self,
        tenant_id: TenantId,
        config: Option<&meteroid_domain::PaymentMethodsConfig>,
        currency: &str,
    ) -> StoreResult<()>;
}

#[async_trait::async_trait]
impl BankAccountsInterface for Store {
    async fn check_transfer_account(
        &self,
        tenant_id: TenantId,
        config: Option<&meteroid_domain::PaymentMethodsConfig>,
        currency: &str,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        check_transfer_account_tx(&mut conn, tenant_id, config, currency).await
    }

    async fn list_bank_accounts(&self, tenant_id: TenantId) -> StoreResult<Vec<BankAccount>> {
        let mut conn = self.get_conn().await?;

        let bank_accounts = BankAccountRow::list_by_tenant_id(&mut conn, tenant_id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;

        Ok(bank_accounts.into_iter().map(Into::into).collect())
    }

    async fn get_bank_account_by_id(
        &self,
        id: BankAccountId,
        tenant_id: TenantId,
    ) -> StoreResult<BankAccount> {
        let mut conn = self.get_conn().await?;

        let bank_account = BankAccountRow::get_by_id(&mut conn, tenant_id, id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;

        Ok(bank_account.into())
    }

    async fn delete_bank_account(&self, id: BankAccountId, tenant_id: TenantId) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;

        BankAccountRow::delete(&mut conn, tenant_id, id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;

        Ok(())
    }

    async fn insert_bank_account(
        &self,
        actor: Actor,
        entity: domain::BankAccountNew,
    ) -> StoreResult<domain::BankAccount> {
        let mut conn = self.get_conn().await?;

        let insertable: BankAccountRowNew = entity.into();

        let result: Result<domain::BankAccount, Report<StoreError>> = insertable
            .insert(&mut conn)
            .await
            .map_err(Into::into)
            .map(Into::into);

        if result.is_ok() {
            let _ = self
                .eventbus
                .publish(Event::bank_account_created(
                    actor,
                    insertable.id,
                    insertable.tenant_id,
                ))
                .await;
        }

        result
    }

    async fn patch_bank_account(
        &self,
        patch: BankAccountPatch,
        actor: Actor,
    ) -> StoreResult<BankAccount> {
        let mut conn = self.get_conn().await?;

        let patch_row: BankAccountRowPatch = patch.into();

        let result: Result<BankAccount, Report<StoreError>> = patch_row
            .patch(&mut conn)
            .await
            .map_err(Into::into)
            .map(Into::into);

        if result.is_ok() {
            let _ = self
                .eventbus
                .publish(Event::bank_account_edited(
                    actor,
                    patch_row.id,
                    patch_row.tenant_id,
                ))
                .await;
        }

        result
    }
}

/// The bank account a bank transfer names is one of the tenant's, in the subscription's currency;
/// unset, the invoicing entity's is used. Every creation, preview and update checks it here.
pub(crate) async fn check_transfer_account_tx(
    conn: &mut diesel_models::PgConn,
    tenant_id: TenantId,
    config: Option<&meteroid_domain::PaymentMethodsConfig>,
    currency: &str,
) -> StoreResult<()> {
    let Some(meteroid_domain::PaymentMethodsConfig::BankTransfer {
        account_id: Some(id),
    }) = config
    else {
        return Ok(());
    };
    let account = BankAccountRow::list_by_ids(conn, &[*id], tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .pop()
        .ok_or_else(|| {
            FieldRefusal::BankAccountUnknown.report(format!(
                "payment_methods.bank_account: no bank account {id}"
            ))
        })?;
    if account.currency != currency {
        return Err(FieldRefusal::BankAccountCurrency.report(format!(
            "payment_methods.bank_account: the bank account {id} is in {}, the subscription in {currency}",
            account.currency
        )));
    }
    Ok(())
}
