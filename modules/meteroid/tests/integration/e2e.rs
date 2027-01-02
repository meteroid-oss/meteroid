use meteroid_domain::payment_terms::PaymentTerms;
use std::str::FromStr;
use std::sync::Arc;

use crate::data::ids::INVOICING_ENTITY_ID;
use crate::metering_it;
use crate::{helpers, meteroid_it};
use chrono::{Datelike, Days, Months};
use common_domain::ids::{
    BaseId, CustomerId, InvoicingEntityId, PlanVersionId, SubscriptionId, TenantId,
};
use common_domain::timezone::UtcDayOf;
use metering::ingest::domain::RawEventRow;
use metering_grpc::meteroid::metering::v1::{Event, IngestRequest, event};
use meteroid::clients::usage::MeteringUsageClient;
use meteroid::mapping::common::chrono_to_date;
use meteroid_domain::enums::{InvoiceStatusEnum, InvoiceType};
use meteroid_domain::{
    Address, InlineCustomer, InlineInvoicingEntity, Invoice, InvoiceNew, InvoicePaymentStatus,
    PaginationRequest,
};
use meteroid_grpc::meteroid::api;
use meteroid_grpc::meteroid::api::billablemetrics::v1::aggregation::AggregationType;
use meteroid_grpc::meteroid::api::billablemetrics::v1::segmentation_matrix::{
    Dimension, Matrix, SegmentationMatrixDouble,
};
use meteroid_grpc::meteroid::api::billablemetrics::v1::{
    Aggregation, CreateBillableMetricRequest, SegmentationMatrix,
};
use meteroid_grpc::meteroid::api::plans::v1::PlanType;
use meteroid_grpc::meteroid::api::shared::v1::BillingPeriod;
use meteroid_mailer::config::MailerConfig;
use meteroid_store::Store;
use meteroid_store::repositories::InvoiceInterface;
use rust_decimal::Decimal;
use tonic::Request;
use uuid::{Uuid, uuid};
/*
Plan with Capacity
(aka fixed advance fee + usage fee)

In this case, we are at the end of p1, just before workers run.
So we have :
- a finalized invoice for p1
- a draft invoice for p2

After the workers run we will have :
- a finalized invoice for p1
- a finalized invoice for p2, with the advance for p2, and the arrear for p1
- a draft invoice for p3

 */

#[tokio::test]
#[ignore] // create subscription fails
async fn test_metering_e2e() {
    helpers::init::logging();

    // we start pg, clickhouse, kafka

    let postgres_connection_string = meteroid_it::container::create_seeded_test_database(
        meteroid_it::container::SeedLevel::PRODUCT,
    )
    .await;

    let metering_data = metering_it::shared::shared_metering().await;

    // we start meteroid and metering

    // Hold the meteroid gRPC listener from the moment its port is chosen so the
    // port can't be stolen by a parallel test before meteroid binds it. Its port
    // is cross-wired into the metering config below.
    let meteroid_grpc_listener = meteroid_it::container::bind_meteroid_grpc().await;
    let meteroid_port = meteroid_grpc_listener
        .local_addr()
        .expect("Could not get meteroid gRPC addr")
        .port();
    let metering_listener = metering_it::container::bind_metering_grpc().await;
    let metering_port = metering_listener.local_addr().unwrap().port();

    let metering_config = metering_data.config(meteroid_port, metering_port);

    let metering_setup =
        metering_it::container::start_metering(metering_config.clone(), metering_listener).await;

    let api_key = "pv_sand_9XzHg0EYO2Usy9ITU6bbhBnkYYbx/2vO7XtUUeQ7Wq9EZCAbBG";

    let mut metering_clients = metering_it::clients::AllClients::from_channel(
        metering_setup.channel.clone(),
        api_key,
        &metering_config.internal_auth,
    );

    let metering_client = Arc::new(MeteringUsageClient::from_channel(
        metering_setup.channel.clone(),
        &metering_config.internal_auth,
    ));

    let meteroid_setup = meteroid_it::container::start_meteroid_with_grpc_listener(
        meteroid_grpc_listener,
        metering_port,
        postgres_connection_string,
        meteroid_it::container::SeedLevel::PRODUCT,
        metering_client.clone(),
        meteroid_mailer::service::mailer_service(MailerConfig::dummy()),
    )
    .await;
    metering_client.bind_tenant_lookup(meteroid_setup.store.keep_last_events_lookup());

    let store = meteroid_setup.store.clone();

    let jwt_auth = meteroid_it::svc_auth::login(meteroid_setup.channel.clone()).await;

    let mut meteroid_clients = meteroid_it::clients::AllClients::from_channel(
        meteroid_setup.channel.clone(),
        jwt_auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    let tenant_id = TenantId::from(uuid!("018c2c82-3df1-7e84-9e05-6e141d0e751a"));

    let customer_1 = CustomerId::from(uuid!("018c345f-7324-7cd2-a692-78e5ab9158e0"));
    let customer_2 = CustomerId::from(uuid!("018c345f-dff1-7857-b988-6c792ed6fa3f"));

    let now = chrono::Utc::now();

    // period 2 started yesterday.
    // so after workers we expect a draft for period 2, and a finalized/issued for period 1
    // we will create the draft invoice for period 1 manually, as the draft worker only check last 7 days
    let period_2_start = now - chrono::Duration::days(1);
    let _period_2_end = period_2_start.checked_add_months(Months::new(1)).unwrap();

    let billing_day = period_2_start.day();

    let period_1_start = period_2_start.checked_sub_days(Days::new(20)).unwrap();
    let _period_1_end = period_2_start;

    // we consider a billing period 1, customer 1, inference endpoint
    let events = vec![
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_calls".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_1.to_string(),
            )),
            timestamp: period_1_start.to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "inference".to_string()),
                ("model".to_string(), "gpt_3.5".to_string()),
                ("tokens".to_string(), "20".to_string()),
            ]
            .into(),
        },
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_calls".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_1.to_string(),
            )),
            timestamp: period_1_start
                .checked_add_days(Days::new(1))
                .unwrap()
                .to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "inference".to_string()),
                ("model".to_string(), "gpt_3.5".to_string()),
                ("tokens".to_string(), "150".to_string()),
            ]
            .into(),
        },
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_calls".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_1.to_string(),
            )),
            timestamp: period_1_start
                .checked_add_days(Days::new(10))
                .unwrap()
                .to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "inference".to_string()),
                ("model".to_string(), "gpt_3.5".to_string()),
                ("tokens".to_string(), "70".to_string()),
            ]
            .into(),
        },
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_calls".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_1.to_string(),
            )),
            timestamp: period_2_start
                .checked_sub_days(Days::new(1))
                .unwrap()
                .to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "inference".to_string()),
                ("model".to_string(), "gpt_3.5".to_string()),
                ("tokens".to_string(), "9".to_string()),
            ]
            .into(),
        },
        // out of period
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_calls".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_1.to_string(),
            )),
            timestamp: period_2_start.to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "inference".to_string()),
                ("model".to_string(), "gpt_3.5".to_string()),
                ("tokens".to_string(), "25000".to_string()),
            ]
            .into(),
        },
        // other customer
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_calls".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_2.to_string(),
            )),
            timestamp: period_1_start
                .checked_add_days(Days::new(10))
                .unwrap()
                .to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "inference".to_string()),
                ("model".to_string(), "gpt_3.5".to_string()),
                ("tokens".to_string(), "25000".to_string()),
            ]
            .into(),
        },
        // other event type
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_response".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_1.to_string(),
            )),
            timestamp: period_1_start
                .checked_add_days(Days::new(10))
                .unwrap()
                .to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "inference".to_string()),
                ("model".to_string(), "gpt_3.5".to_string()),
                ("tokens".to_string(), "25000".to_string()),
            ]
            .into(),
        },
        // other endpoint
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_response".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_1.to_string(),
            )),
            timestamp: period_1_start
                .checked_add_days(Days::new(10))
                .unwrap()
                .to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "embedding".to_string()),
                ("model".to_string(), "gpt_3.5".to_string()),
                ("tokens".to_string(), "25000".to_string()),
            ]
            .into(),
        },
        // other model
        Event {
            id: Uuid::new_v4().to_string(),
            code: "api_calls".to_string(),
            customer_id: Some(event::CustomerId::MeteroidCustomerId(
                customer_1.to_string(),
            )),
            timestamp: period_1_start
                .checked_add_days(Days::new(10))
                .unwrap()
                .to_rfc3339(),
            properties: [
                ("endpoint".to_string(), "inference".to_string()),
                ("model".to_string(), "gpt_4".to_string()),
                ("tokens".to_string(), "25000".to_string()),
            ]
            .into(),
        },
    ];

    // we ingest events in metering
    let ingested = metering_clients
        .events
        .ingest(Request::new(IngestRequest {
            events,
            allow_backfilling: true,
        }))
        .await
        .expect("Could not ingest events");

    let ingested = ingested.into_inner();

    assert_eq!(ingested.failures.len(), 0);

    // TODO loop & count(*) until it is ingested
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;

    // we create a meter
    let created_metric = meteroid_clients
        .metrics
        .create_billable_metric(Request::new(CreateBillableMetricRequest {
            attributed_to: None,
            name: "inference api calls".to_string(),
            code: "api_calls".to_string(),
            description: None,
            aggregation: Some(Aggregation {
                aggregation_type: AggregationType::Sum as i32,
                aggregation_key: Some("tokens".to_string()),
                unit_conversion: None,
            }),
            segmentation_matrix: Some(SegmentationMatrix {
                // TODO simplify. Also, Vec<Dimension / LinkedDimension> ?
                matrix: Some(Matrix::Double(SegmentationMatrixDouble {
                    dimension1: Some(Dimension {
                        key: "endpoint".to_string(),
                        values: vec!["inference".to_string()],
                    }),
                    dimension2: Some(Dimension {
                        key: "model".to_string(),
                        values: vec!["gpt_3.5".to_string()],
                    }),
                })),
            }),
            usage_group_key: None,
            usage_breakdown_key: None,
            unit_label: None,
            family_local_id: "default".to_string(),
            product_id: None,
            filters: vec![],
            counts_money: false,
            money_in_minor_units: false,
        }))
        .await
        .expect("Could not create meter");

    let created_metric = created_metric.into_inner();

    let _metric_id = created_metric.billable_metric.as_ref().unwrap().id.clone();

    let clickhouse_client = metering_data.clickhouse();

    // check that events were ingested
    let _events = clickhouse_client
        .query("SELECT * FROM raw_events")
        .fetch_all::<RawEventRow>()
        .await
        .expect("Could not query events");

    // we create a plan
    let plan = meteroid_clients
        .plans
        .create_draft_plan(Request::new(api::plans::v1::CreateDraftPlanRequest {
            sold_for_resource_type_id: None,
            name: "Meteroid AI".to_string(),
            description: None,
            product_family_local_id: "default".to_string(),
            plan_type: PlanType::Standard as i32,
            currency: "EUR".to_string(),
            entitlements: vec![],
            tax_inclusive: false,
        }))
        .await
        .unwrap();

    let plan = plan.into_inner().plan.unwrap();
    let plan_version = plan.version.unwrap();
    let plan = plan.plan.unwrap();

    let plan_version_id = plan_version.id;

    let price_component = meteroid_clients
        .price_components
        .clone()
        .create_price_component(Request::new(
            api::components::v1::CreatePriceComponentRequest {
                plan_version_id: plan_version_id.clone(),
                name: "Capacity".to_string(),
                product: Some(api::components::v1::ProductRef {
                    r#ref: Some(api::components::v1::product_ref::Ref::ExistingProductId(
                        "018c344b-da87-7392-bbae-c5c8780adb1b".to_string(),
                    )),
                }),
                prices: vec![api::components::v1::PriceEntry {
                    entry: Some(api::components::v1::price_entry::Entry::NewPrice(
                        api::components::v1::PriceInput {
                            cadence: BillingPeriod::Monthly.into(),
                            currency: "EUR".to_string(),
                            pricing: Some(
                                api::components::v1::price_input::Pricing::CapacityPricing(
                                    api::prices::v1::CapacityPricing {
                                        rate: Decimal::new(1200, 2).to_string(),
                                        included: 100,
                                        overage_rate: Decimal::new(5, 2).to_string(),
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

    meteroid_clients
        .plans
        .publish_plan_version(Request::new(api::plans::v1::PublishPlanVersionRequest {
            plan_version_id: plan_version_id.clone(),
            plan_id: plan.id.clone(), // TODO drop ?
        }))
        .await
        .unwrap();

    // we create a subscription
    let subscription = meteroid_clients
        .subscriptions
        .create_subscription(Request::new(
            api::subscriptions::v1::CreateSubscriptionRequest {
                portal: None,
                subscription: Some(
                    api::subscriptions::v1::CreateSubscription {
                        currency: None,
                        option: None,
                        plan_version_id: plan_version_id.clone(),
                        start_date: Some(period_1_start.utc_day().to_string()),
                        end_date: None,
                        net_terms: None,
                        invoice_memo: None,
                        billing_day_anchor: Some(billing_day),
                        customer_id: customer_1.to_string(),
                        trial: None,
                        offer: None,
                        components: Some(api::subscriptions::v1::CreateSubscriptionComponents {
                            parameterized_components: vec![
                                api::subscriptions::v1::create_subscription_components::ComponentParameterization {
                                    component_id: price_component.id.clone(),
                                    initial_slot_count: Some(100),
                                    billing_period: None,
                                    committed_capacity: None,
                                }
                            ],
                            overridden_components: vec![],
                            extra_components: vec![],
                            remove_components: vec![],
                        }),
                        add_ons: None,
                        coupons: None,
                        activation_condition: api::subscriptions::v1::ActivationCondition::Manual.into(),
                        purchase_order: None,
                        auto_advance_invoices: None,
                        charge_automatically: None,
                        payment_methods_config: None,
                        skip_past_invoices: None,
                        entitlements: vec![],
                        minimum_commitment_override: None,
                        drop_minimum_commitment: false,
                        phases: None,
                        term: Default::default(),
                        custom_properties: None,
                        resource_id: None,
                    },
                )
            },
        ))
        .await
        .unwrap();

    let subscription = subscription.into_inner().subscription.unwrap();

    let _dbg_start_date = chrono_to_date(period_1_start.utc_day()).unwrap();
    let _dbg_end_date = chrono_to_date(period_2_start.utc_day()).unwrap();

    let _invoice_p2 = store
        .insert_invoice(InvoiceNew {
            status: InvoiceStatusEnum::Draft,
            tenant_id,
            customer_id: customer_1,
            subscription_id: Some(SubscriptionId::from_proto(&subscription.id).unwrap()),
            cycle_index: None,
            currency: subscription.currency.clone(),
            plan_name: None,
            invoice_number: "2021-0001".to_string(),
            line_items: Vec::new(),
            coupons: vec![],
            data_updated_at: None,
            invoice_date: period_2_start.utc_day(),
            billing_period_start: period_2_start.utc_day(),
            tax_inclusive: false,
            total: 100,
            amount_due: 100,
            applied_credits: 0,
            promotional_credits: 0,
            payment_terms: PaymentTerms::from_columns(
                period_2_start.utc_day(),
                0,
                Some(
                    period_2_start.naive_utc()
                        + chrono::Duration::days(subscription.net_terms as i64),
                ),
                None,
            ),
            reference: None,
            purchase_order: None,
            memo: None,
            plan_version_id: Some(PlanVersionId::from_str(&plan_version_id).unwrap()),
            invoice_type: InvoiceType::Recurring,
            finalized_at: None,
            subtotal: 100,
            discount: 0,
            tax_amount: 0,
            customer_details: InlineCustomer {
                billing_address: None,
                id: customer_1,
                name: "Customer 1".to_string(),
                email: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                alias: None,
                snapshot_at: period_2_start.naive_utc(),
                preferred_locales: vec![],
            },
            seller_details: InlineInvoicingEntity {
                id: InvoicingEntityId::new(),
                legal_name: "".to_string(),
                vat_number: None,
                legal_number: None,
                address: Address {
                    line1: None,
                    line2: None,
                    city: None,
                    country: None,
                    state: None,
                    zip_code: None,
                },
                snapshot_at: period_2_start.naive_utc(),
                invoicing_language: None,
                contact_name: None,
                contact_phone: None,
                contact_email: None,
                electronic_address: None,
            },
            auto_advance: true,
            payment_status: InvoicePaymentStatus::Unpaid,
            tax_breakdown: vec![],
            manual: false,
            invoicing_entity_id: INVOICING_ENTITY_ID,
            parent_invoice_id: None,
            consolidated_into_invoice_id: None,
            annexes: vec![],
            custom_properties: serde_json::Value::Null,
        })
        .await
        .unwrap();

    let db_invoices = fetch_invoices(&store, tenant_id).await;

    assert_eq!(db_invoices.len(), 2);
    assert_eq!(
        db_invoices
            .into_iter()
            .map(|i| i.status)
            .collect::<Vec<_>>(),
        vec![InvoiceStatusEnum::Finalized, InvoiceStatusEnum::Draft]
    );

    // // DRAFT WORKER
    // meteroid::workers::invoicing::draft_worker::draft_worker(&store, now.date_naive())
    //     .await
    //     .unwrap();
    //
    // let db_invoices = &fetch_invoices(&store, tenant_uuid.into()).await;
    //
    // assert_eq!(db_invoices.len(), 3);
    // assert_eq!(
    //     db_invoices.iter().map(|i| i.status).collect::<Vec<_>>(),
    //     vec![
    //         InvoiceStatusEnum::Finalized,
    //         InvoiceStatusEnum::Draft,
    //         InvoiceStatusEnum::Draft,
    //     ]
    // );
    //
    // let invoice_p1 = db_invoices.first().unwrap();
    // let invoice_p2 = db_invoices.get(1).unwrap();
    // let invoice_p3 = db_invoices.get(2).unwrap();
    //
    // assert_eq!(invoice_p1.invoice_date, period_1_start.date_naive());
    // assert_eq!(invoice_p2.invoice_date, period_2_start.date_naive());
    // assert_eq!(invoice_p3.invoice_date, period_2_end.date_naive());
    //
    // // PRICE WORKER
    // meteroid::workers::invoicing::price_worker::price_worker(&store)
    //     .await
    //     .unwrap();
    //
    // let invoice_p2 = store
    //     .get_detailed_invoice_by_id(invoice_p2.tenant_id, invoice_p2.id)
    //     .await
    //     .unwrap()
    //     .invoice;
    //
    // assert_eq!(invoice_p2.invoice_date, period_2_start.date_naive());
    //
    // let invoice_lines: Vec<LineItem> = invoice_p2.line_items;
    // assert_eq!(invoice_lines.len(), 2);
    //
    // let invoice_line = invoice_lines.first().unwrap();
    // assert_eq!(invoice_line.total, 1200);
    // assert_eq!(invoice_line.quantity, Some(dec!(1)));
    // assert_eq!(
    //     (invoice_line.start_date, invoice_line.end_date),
    //     (period_2_start.date_naive(), period_2_end.date_naive())
    // );
    //
    // let invoice_line = invoice_lines.get(1).unwrap();
    // assert_eq!(invoice_line.quantity, Some(dec!(149)));
    // assert_eq!(invoice_line.unit_price, Some(dec!(5.0)));
    // assert_eq!(invoice_line.total, 745);
    // assert_eq!(
    //     (invoice_line.start_date, invoice_line.end_date),
    //     (period_1_start.date_naive(), period_1_end.date_naive())
    // );
    //
    // meteroid::workers::invoicing::pending_status_worker::pending_worker(
    //     &store,
    //     chrono::Utc::now().naive_utc(),
    // )
    // .await
    // .unwrap();
    //
    // let db_invoices = fetch_invoices(&store, tenant_uuid.into()).await;
    // assert_eq!(
    //     db_invoices
    //         .into_iter()
    //         .map(|i| i.status)
    //         .collect::<Vec<_>>(),
    //     vec![
    //         InvoiceStatusEnum::Finalized,
    //         InvoiceStatusEnum::Draft, // the invoice is ready to be finalized, so it is not picked up by the pending worker. TODO drop that rule ?
    //         InvoiceStatusEnum::Draft,
    //     ]
    // );
    //
    // // FINALIZER
    // meteroid::workers::invoicing::finalize_worker::finalize_worker(&store)
    //     .await
    //     .unwrap();
    //
    // let db_invoices = fetch_invoices(&store, tenant_uuid.into()).await;
    // assert_eq!(
    //     db_invoices
    //         .into_iter()
    //         .map(|i| i.status)
    //         .collect::<Vec<_>>(),
    //     vec![
    //         InvoiceStatusEnum::Finalized,
    //         InvoiceStatusEnum::Finalized,
    //         InvoiceStatusEnum::Draft,
    //     ]
    // );
    //
    // // ISSUE
    // // TODO mock stripe or use a test account
    //
    // meteroid_it::container::terminate_meteroid(meteroid_setup.token, meteroid_setup.join_handle)
    //     .await;
    // metering_it::container::terminate_metering(metering_setup.token, metering_setup.join_handle)
    //     .await;
}

async fn fetch_invoices(store: &Store, tenant_id: TenantId) -> Vec<Invoice> {
    store
        .list_invoices(
            tenant_id,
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
                per_page: Some(100),
                page: 0,
                exact_total: false,
            },
        )
        .await
        .unwrap()
        .items
        .into_iter()
        .map(|x| x.invoice)
        .collect()
}
