use meteroid_app::conversions::ProtoConv;
use rust_decimal::Decimal;

use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use meteroid_grpc::meteroid::api;
use meteroid_grpc::meteroid::api::plans::v1::PlanType;

use crate::data::ids::TENANT_ID;
use common_domain::timezone::UtcDayOf;
use meteroid_domain::PaginationRequest;
use meteroid_store::repositories::InvoiceInterface;

#[tokio::test]
#[ignore] // needs to be revisited
async fn test_main() {
    // Generic setup
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;

    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    let tenant = clients
        .tenants
        .clone()
        .create_tenant(tonic::Request::new(api::tenants::v1::CreateTenantRequest {
            name: "Test - usage".to_string(),
            environment: 0,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: None,
            sandbox_template: None,
        }))
        .await
        .unwrap()
        .into_inner()
        .tenant
        .unwrap();

    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        tenant.slug.as_str(),
    );

    let product_family = clients
        .product_families
        .clone()
        .create_product_family(tonic::Request::new(
            api::productfamilies::v1::CreateProductFamilyRequest {
                name: "Test - usage".to_string(),
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .product_family
        .unwrap();

    let plan = clients
        .plans
        .clone()
        .create_draft_plan(tonic::Request::new(
            api::plans::v1::CreateDraftPlanRequest {
                sold_for_resource_type_id: None,
                name: "Test - usage".to_string(),
                description: None,
                product_family_local_id: product_family.local_id,
                plan_type: PlanType::Standard as i32,
                currency: "EUR".to_string(),
                entitlements: vec![],
                tax_inclusive: false,
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .plan
        .unwrap();

    let plan_version = plan.version.unwrap();

    let _price_component = clients
        .price_components
        .clone()
        .create_price_component(tonic::Request::new(
            api::components::v1::CreatePriceComponentRequest {
                plan_version_id: plan_version.clone().id,
                name: "One Time".to_string(),
                product: Some(api::components::v1::ProductRef {
                    r#ref: Some(api::components::v1::product_ref::Ref::ExistingProductId(
                        "018c344b-da87-7392-bbae-c5c8780adb1b".to_string(),
                    )),
                }),
                prices: vec![api::components::v1::PriceEntry {
                    entry: Some(api::components::v1::price_entry::Entry::NewPrice(
                        api::components::v1::PriceInput {
                            cadence: api::shared::v1::BillingPeriod::Monthly.into(),
                            currency: "EUR".to_string(),
                            pricing: Some(
                                api::components::v1::price_input::Pricing::OneTimePricing(
                                    api::prices::v1::OneTimePricing {
                                        unit_price: Decimal::new(100, 2).to_string(),
                                        quantity: 1,
                                        model: None,
                                    },
                                ),
                            ),
                            credit_unit: None,
                        },
                    )),
                }],
                fee_structure: None,
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .component
        .unwrap();

    let _published_plan = clients
        .plans
        .clone()
        .publish_plan_version(tonic::Request::new(
            api::plans::v1::PublishPlanVersionRequest {
                plan_id: plan.plan.unwrap().id,
                plan_version_id: plan_version.clone().id,
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .plan_version
        .unwrap();

    let customer = clients
        .customers
        .clone()
        .create_customer(tonic::Request::new(
            api::customers::v1::CreateCustomerRequest {
                subscribe_to_signup_plan: false,
                signup_product_family_id: None,
                signup_levels: vec![],
                data: Some(api::customers::v1::CustomerNew {
                    timezone: None,
                    name: "Customer A".to_string(),
                    customer_type: api::customers::v1::CustomerType::Company as i32,
                    first_name: None,
                    last_name: None,
                    billing_email: Some("customer@domain.com".to_string()),
                    alias: None,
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
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .customer
        .unwrap();

    let now = chrono::Utc::now().utc_day();

    let subscription = clients
        .subscriptions
        .clone()
        .create_subscription(tonic::Request::new(
            api::subscriptions::v1::CreateSubscriptionRequest {
                portal: None,
                subscription: Some(api::subscriptions::v1::CreateSubscription {
                    option: None,
                    plan_version_id: plan_version.clone().id,
                    start_date: Some(now.as_proto()),
                    billing_day_anchor: Some(1),
                    customer_id: customer.id.clone(),
                    ..Default::default()
                }),
            },
        ))
        .await
        .unwrap()
        .into_inner()
        .subscription
        .unwrap();

    // check DB state
    assert_eq!(subscription.customer_id.clone(), customer.id.clone());
    assert_eq!(subscription.billing_day_anchor, 1);
    assert_eq!(subscription.plan_version_id, plan_version.id);

    let db_invoices = setup
        .store
        .list_invoices(
            TENANT_ID,
            None,
            None,
            None,
            None,
            None,
            false,
            None,
            vec![],
            Some("created_at.asc".to_string()),
            PaginationRequest {
                per_page: Some(10),
                page: 0,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items;

    assert_eq!(db_invoices.len(), 1);

    let db_invoice = &db_invoices.first().unwrap().invoice;

    assert_eq!(db_invoice.tenant_id.to_string(), tenant.id);
    assert_eq!(db_invoice.customer_id.clone().to_string(), customer.id);
    assert_eq!(
        db_invoice.subscription_id.map(|x| x.to_string()),
        Some(subscription.id.clone())
    );
}
