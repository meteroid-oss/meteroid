use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use meteroid_store::Services;
use tokio::signal;

use crate::eventbus::setup_eventbus_handlers;
use crate::module::Modules;
use crate::process::{self, Process, connect_redis};
use crate::services::storage::S3Storage;
use crate::{bootstrap, migrations};

#[cfg(feature = "workers")]
mod standalone;
#[cfg(feature = "workers")]
pub use standalone::*;

/// The gRPC and REST APIs of an edition.
pub async fn run_api(edition: impl FnOnce() -> Modules) -> Result<(), Box<dyn std::error::Error>> {
    let Process {
        config,
        modules,
        store,
        usage_client,
        egress,
    } = process::start(edition)?;
    let services = Services::new(Arc::new(store.clone()), Arc::new(usage_client));

    // One client (connection pool) shared by every Redis-backed service.
    let fred_client = connect_redis(&config.redis).await?;

    migrations::run(&store.pool).await?;
    // Once the schema is current: edition state (e.g. the instance license) lives in it.
    modules.startup(&store, &config).await;
    bootstrap::bootstrap_once(
        store.clone(),
        &config.instance_bootstrap,
        config.rates_url(),
    )
    .await?;
    setup_eventbus_handlers(store.clone(), config.clone(), &modules).await;

    let ready = Arc::new(AtomicBool::new(true));

    let object_store_service = Arc::new(S3Storage::try_new(
        &config.object_store_uri,
        &config.object_store_prefix,
    )?);

    let rate_limiter = process::rate_limiter(fred_client.as_ref()).await;

    let grpc_server = crate::api::server::start_api_server(
        config.clone(),
        store.clone(),
        services.clone(),
        object_store_service.clone(),
        rate_limiter.clone(),
        fred_client,
        modules.clone(),
        egress.clone(),
        std::sync::Arc::new(crate::api_rest::webhook_catalog::RestWebhookCatalog),
    );

    let rest_server = crate::api_rest::server::start_rest_server(
        config.clone(),
        object_store_service.clone(),
        store.clone(),
        services.clone(),
        ready.clone(),
        rate_limiter.clone(),
        modules,
        egress,
    );

    tokio::select! {
        grpc_result = grpc_server => {
            if let Err(e) = grpc_result {
                tracing::error!("Error starting gRPC API server: {e:?}");
            }
        },
        rest_result = rest_server => {
            if let Err(e) = rest_result {
                tracing::error!("Error starting REST API server: {e:?}");
            }
        },
        _ = signal::ctrl_c() => {
              tracing::info!("Interrupted");
        }
    }

    Ok(())
}
