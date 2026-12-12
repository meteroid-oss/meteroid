use meteroid_grpc::meteroid::api;

use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;

#[tokio::test]
async fn test_billable_metrics_basic() {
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

    let metric_name = "friends and co".to_owned();
    let metric_code = "vvv".to_owned();

    // create family
    let family = clients
        .product_families
        .clone()
        .create_product_family(api::productfamilies::v1::CreateProductFamilyRequest {
            name: "product_family_name".into(),
        })
        .await
        .unwrap()
        .into_inner()
        .product_family
        .unwrap();

    // create metric
    let created = clients
        .metrics
        .clone()
        .create_billable_metric(api::billablemetrics::v1::CreateBillableMetricRequest {
            attributed_to: None,
            name: metric_name.to_string(),
            code: metric_code.to_string(),
            description: None,
            aggregation: Some(api::billablemetrics::v1::Aggregation {
                aggregation_type: api::billablemetrics::v1::aggregation::AggregationType::Sum as i32,
                aggregation_key: Some("aggregation_key".to_string()),
                unit_conversion: Some(api::billablemetrics::v1::aggregation::UnitConversion {
                    factor: 1.0,
                    rounding: api::billablemetrics::v1::aggregation::unit_conversion::UnitConversionRounding::Nearest as i32,
                }),
            }),
            segmentation_matrix: None, // todo add
            usage_group_key: Some("usage".to_string()),
            usage_breakdown_key: None,
            unit_label: None,
            family_local_id: family.local_id.clone(),
            product_id: None,
            filters: vec![],
            counts_money: false,
            money_in_minor_units: false,
        })
        .await
        .unwrap()
        .into_inner()
        .billable_metric
        .unwrap();

    assert_eq!(created.name, metric_name.clone());
    assert_eq!(created.code, metric_code.clone());

    // get billable metric
    let get_by_id = clients
        .metrics
        .clone()
        .get_billable_metric(api::billablemetrics::v1::GetBillableMetricRequest {
            id: created.id.to_string(),
        })
        .await
        .unwrap()
        .into_inner()
        .billable_metric
        .unwrap();

    assert_eq!(get_by_id.id, created.id.clone());
    assert_eq!(get_by_id.name, metric_name.clone());

    // teardown
    // meteroid_it::container::terminate_meteroid(setup.token, &setup.join_handle).await
}

/// An update naming one of the two measure fields keeps the other as stored; money takes no rounding.
#[tokio::test]
async fn test_billable_metric_measure_patch() {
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
    let family = clients
        .product_families
        .clone()
        .create_product_family(api::productfamilies::v1::CreateProductFamilyRequest {
            name: "payments".into(),
        })
        .await
        .unwrap()
        .into_inner()
        .product_family
        .unwrap();

    let created = clients
        .metrics
        .clone()
        .create_billable_metric(api::billablemetrics::v1::CreateBillableMetricRequest {
            attributed_to: None,
            name: "Payment volume".to_owned(),
            code: "payment_volume".to_owned(),
            description: None,
            aggregation: Some(api::billablemetrics::v1::Aggregation {
                aggregation_type: api::billablemetrics::v1::aggregation::AggregationType::Sum
                    as i32,
                aggregation_key: Some("amount".to_string()),
                unit_conversion: None,
            }),
            segmentation_matrix: None,
            usage_group_key: None,
            usage_breakdown_key: None,
            unit_label: None,
            family_local_id: family.local_id.clone(),
            product_id: None,
            filters: vec![],
            counts_money: true,
            money_in_minor_units: false,
        })
        .await
        .unwrap()
        .into_inner()
        .billable_metric
        .unwrap();

    let update = |counts_money, money_in_minor_units, rounding: Option<i32>| {
        api::billablemetrics::v1::UpdateBillableMetricRequest {
            attribution: None,
            id: created.id.clone(),
            name: None,
            description: None,
            unit_conversion: rounding.map(|rounding| {
                api::billablemetrics::v1::aggregation::UnitConversion {
                    factor: 1.0,
                    rounding,
                }
            }),
            segmentation_matrix_values: None,
            usage_breakdown_key: None,
            filters: None,
            unit_label: None,
            counts_money,
            money_in_minor_units,
        }
    };
    let measure = |metric: api::billablemetrics::v1::BillableMetric| {
        (metric.counts_money, metric.money_in_minor_units)
    };

    let minor = clients
        .metrics
        .clone()
        .update_billable_metric(update(None, Some(true), None))
        .await
        .unwrap()
        .into_inner()
        .billable_metric
        .unwrap();
    assert_eq!(measure(minor), (true, true));

    let still_minor = clients
        .metrics
        .clone()
        .update_billable_metric(update(Some(true), None, None))
        .await
        .unwrap()
        .into_inner()
        .billable_metric
        .unwrap();
    assert_eq!(measure(still_minor), (true, true));

    let up = api::billablemetrics::v1::aggregation::unit_conversion::UnitConversionRounding::Up;
    let err = clients
        .metrics
        .clone()
        .update_billable_metric(update(None, None, Some(up as i32)))
        .await
        .expect_err("money takes no rounding");
    assert!(err.message().contains("rounding"), "{err:?}");
}
