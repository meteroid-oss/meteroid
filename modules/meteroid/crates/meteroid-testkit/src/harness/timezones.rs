//! A customer's timezone change, as the API schedules it (ADR-0029).

use common_domain::ids::{CustomerId, TenantId};
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::{Customer, CustomerPatch, StoreResult, TimezoneChangeRequest};
use meteroid_store::Store;
use meteroid_store::repositories::CustomersInterface;

/// Schedules `change` for the customer, or cancels its scheduled change when `None`.
pub async fn schedule_timezone_change(
    store: &Store,
    tenant_id: TenantId,
    customer: CustomerId,
    change: Option<TimezoneChangeRequest>,
) -> StoreResult<Option<Customer>> {
    store
        .patch_customer(
            Actor::System,
            tenant_id,
            CustomerPatch {
                scheduled_timezone_change: Some(change),
                id: customer,
                name: None,
                alias: None,
                billing_email: None,
                invoicing_emails: None,
                phone: None,
                currency: None,
                billing_address: None,
                shipping_address: None,
                invoicing_entity_id: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                custom_taxes: None,
                current_payment_method_id: None,
                tax_status: None,
                exemption_reason: None,
                connected_account_id: None,
                custom_properties: None,
                preferred_locales: None,
                customer_type: None,
                first_name: None,
                last_name: None,
            },
        )
        .await
}
