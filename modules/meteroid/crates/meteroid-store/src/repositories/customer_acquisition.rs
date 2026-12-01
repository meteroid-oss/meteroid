use crate::store::{PgConn, Store};
use common_domain::ids::{AliasOr, CustomerId, TenantId};
use diesel_models::customer_acquisition::CustomerAcquisitionRow;
use diesel_models::customers::CustomerRow;
use meteroid_domain::StoreResult;
use meteroid_domain::customer_acquisition::{
    AcquisitionCapture, AcquisitionInput, CustomerAcquisition,
};

#[async_trait::async_trait]
pub trait CustomerAcquisitionInterface {
    async fn record_customer_acquisition(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        input: AcquisitionInput,
        via: AcquisitionCapture,
        overwrite_touch: bool,
    ) -> StoreResult<CustomerAcquisition>;

    async fn list_customer_acquisitions(
        &self,
        tenant_id: TenantId,
        customer_ids: &[CustomerId],
    ) -> StoreResult<Vec<CustomerAcquisition>>;
}

/// Inside the caller's transaction, so a customer is never created without what it came with.
/// An empty input writes nothing, unless it is the app's edit clearing the fields.
pub async fn record_customer_acquisition_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
    input: AcquisitionInput,
    via: AcquisitionCapture,
    overwrite_touch: bool,
) -> StoreResult<Option<CustomerAcquisition>> {
    if input.is_empty() && via != AcquisitionCapture::App {
        return Ok(None);
    }
    let row = input
        .into_row(tenant_id, customer_id, via, common_clock::now().naive_utc())
        .upsert(conn, overwrite_touch)
        .await?;
    Ok(Some(row.into()))
}

#[async_trait::async_trait]
impl CustomerAcquisitionInterface for Store {
    async fn record_customer_acquisition(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        input: AcquisitionInput,
        via: AcquisitionCapture,
        overwrite_touch: bool,
    ) -> StoreResult<CustomerAcquisition> {
        let mut conn = self.get_conn().await?;
        CustomerRow::find_by_id_or_alias(&mut conn, tenant_id, AliasOr::Id(customer_id)).await?;
        let recorded = record_customer_acquisition_tx(
            &mut conn,
            tenant_id,
            customer_id,
            input,
            via,
            overwrite_touch,
        )
        .await?;
        match recorded {
            Some(acquisition) => Ok(acquisition),
            None => self
                .list_customer_acquisitions(tenant_id, &[customer_id])
                .await?
                .pop()
                .ok_or_else(|| {
                    error_stack::Report::new(meteroid_domain::errors::StoreError::InvalidArgument(
                        "Nothing to record".to_owned(),
                    ))
                }),
        }
    }

    async fn list_customer_acquisitions(
        &self,
        tenant_id: TenantId,
        customer_ids: &[CustomerId],
    ) -> StoreResult<Vec<CustomerAcquisition>> {
        if customer_ids.is_empty() {
            return Ok(vec![]);
        }
        let mut conn = self.get_conn().await?;
        Ok(
            CustomerAcquisitionRow::find_by_customers(&mut conn, tenant_id, customer_ids)
                .await?
                .into_iter()
                .map(Into::into)
                .collect(),
        )
    }
}
