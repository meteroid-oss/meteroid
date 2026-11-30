use tonic::Status;
use tonic::metadata::MetadataMap;
use tonic::transport::Channel;

use common_grpc::middleware::common::idempotency::{
    IDEMPOTENCY_CACHE_RESPONSE_HEADER, IDEMPOTENCY_KEY_HEADER,
};

use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::SeedLevel;

#[tokio::test]
async fn test_idempotency() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    {
        // don't set idempotency key header
        // it's not required so call should pass
        let res = grpc_call(setup.channel.clone(), None).await;
        assert!(res.is_ok());
    }

    // ~~~

    {
        // validation doesn't check because target grpc method is not using idempotency
        let res = grpc_call(setup.channel.clone(), Some("fake")).await;
        assert!(res.is_ok());
    }

    // same idempotency key

    let key = "key-0123456789";

    {
        // 1st call - set idempotency key header
        // call should pass because method doesn't use idempotency
        let res = grpc_call(setup.channel.clone(), Some(key)).await;
        assert!(res.is_ok());
        assert!(
            res.unwrap()
                .get(IDEMPOTENCY_CACHE_RESPONSE_HEADER)
                .is_none()
        );
    }

    // ~~~

    {
        // 2nd call - set same idempotency key header
        // call should pass because method doesn't use idempotency
        let res = grpc_call(setup.channel.clone(), Some(key)).await;
        assert!(res.is_ok());
        assert!(
            res.unwrap()
                .get(IDEMPOTENCY_CACHE_RESPONSE_HEADER)
                .is_none()
        );
    }
    // teardown
    // meteroid_it::container::terminate_meteroid(setup.token, &setup.join_handle).await;
}

async fn grpc_call(channel: Channel, idempotency: Option<&str>) -> Result<MetadataMap, Status> {
    let mut request =
        tonic::Request::new(meteroid_grpc::meteroid::api::instance::v1::GetInstanceRequest {});

    let metadata = request.metadata_mut();

    if let Some(idempotency) = idempotency {
        let value = idempotency.parse().unwrap();
        metadata.insert(IDEMPOTENCY_KEY_HEADER, value);
    }

    AllClients::from_channel(channel, "", "TESTORG", "")
        .instance
        .clone()
        .get_instance(request)
        .await
        .map(|r| r.metadata().to_owned())
}

#[derive(diesel::QueryableByName)]
struct KeptKey {
    #[diesel(sql_type = diesel::sql_types::Text)]
    operation: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    idempotency_key: String,
}

/// Retention forgets only the v2 middleware's records past 24 hours: its replays and their write
/// marks. The store's own keys (a payment's, a grant's) are kept, so a late retry replays them.
#[tokio::test]
async fn test_idempotency_purge_keeps_the_store_keys() {
    use diesel::sql_types::{Integer, Text, Uuid as SqlUuid};
    use diesel_models::run::RunQueryDsl;
    use meteroid_store::repositories::{V2_OPERATION, V2_WRITE_OPERATION};
    use meteroid_workers::misc::idempotency_key_cleanup::purge_v2_idempotency_keys;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let mut conn = setup.store.get_conn().await.unwrap();

    let rows = [
        (V2_OPERATION, "old-replay", 25),
        (V2_OPERATION, "new-replay", 1),
        (V2_WRITE_OPERATION, "old-replay", 25),
        (V2_WRITE_OPERATION, "new-replay", 1),
        ("payment.create", "old-payment", 25),
        ("credit_grant.create", "old-grant", 48),
    ];
    for (operation, key, hours) in rows {
        diesel::sql_query(
            "INSERT INTO api_idempotency_key (tenant_id, operation, idempotency_key, \
             request_fingerprint, created_at) \
             VALUES ($1, $2, $3, '\\x00'::bytea, now() - make_interval(hours => $4))",
        )
        .bind::<SqlUuid, _>(*crate::data::ids::TENANT_ID)
        .bind::<Text, _>(operation)
        .bind::<Text, _>(key)
        .bind::<Integer, _>(hours)
        .execute(&mut conn)
        .await
        .unwrap();
    }

    let cutoff = common_clock::wall() - chrono::Duration::hours(24);
    assert_eq!(
        purge_v2_idempotency_keys(&setup.store, cutoff, 100).await,
        2
    );
    assert_eq!(
        purge_v2_idempotency_keys(&setup.store, cutoff, 100).await,
        0,
        "nothing left to purge"
    );

    let mut kept: Vec<(String, String)> = diesel::sql_query(
        "SELECT operation, idempotency_key FROM api_idempotency_key \
         WHERE tenant_id = $1 AND idempotency_key IN \
         ('old-replay', 'new-replay', 'old-payment', 'old-grant')",
    )
    .bind::<SqlUuid, _>(*crate::data::ids::TENANT_ID)
    .load::<KeptKey>(&mut conn)
    .await
    .unwrap()
    .into_iter()
    .map(|row| (row.operation, row.idempotency_key))
    .collect();
    kept.sort();
    let expected: Vec<(String, String)> = [
        ("credit_grant.create", "old-grant"),
        ("payment.create", "old-payment"),
        (V2_OPERATION, "new-replay"),
        (V2_WRITE_OPERATION, "new-replay"),
    ]
    .into_iter()
    .map(|(operation, key)| (operation.to_owned(), key.to_owned()))
    .collect();
    assert_eq!(kept, expected);
}
