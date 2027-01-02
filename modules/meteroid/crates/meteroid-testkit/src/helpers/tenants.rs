//! Tenants of the seeded organization made over the API, as an admin makes them.
use meteroid_grpc::meteroid::api;

use crate::meteroid_it::clients::AllClients;

/// A Production tenant of the organization `clients` act in, with nothing in it.
pub async fn production_tenant(clients: &AllClients) -> api::tenants::v1::Tenant {
    // 0 == PRODUCTION
    clients
        .tenants
        .clone()
        .create_tenant(api::tenants::v1::CreateTenantRequest {
            name: "Production".to_string(),
            environment: 0,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: None,
            sandbox_template: None,
        })
        .await
        .unwrap()
        .into_inner()
        .tenant
        .unwrap()
}

/// One customer created in the tenant `clients` act in.
pub async fn add_customer(clients: &AllClients) {
    clients
        .customers
        .clone()
        .create_customer(api::customers::v1::CreateCustomerRequest {
            subscribe_to_signup_plan: false,
            signup_product_family_id: None,
            signup_levels: vec![],
            data: Some(api::customers::v1::CustomerNew {
                timezone: None,
                name: "Live customer".to_string(),
                customer_type: api::customers::v1::CustomerType::Company as i32,
                first_name: None,
                last_name: None,
                alias: None,
                billing_email: Some("live@example.com".to_string()),
                invoicing_emails: Vec::new(),
                phone: None,
                currency: Some("EUR".to_string()),
                billing_address: None,
                shipping_address: None,
                invoicing_entity_id: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                custom_taxes: vec![],
                tax_status: None,
                exemption_reason: None,
                connected_account_id: None,
                custom_properties: None,
                preferred_locales: vec![],
            }),
        })
        .await
        .unwrap();
}
