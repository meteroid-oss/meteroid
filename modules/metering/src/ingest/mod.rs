pub mod clock;
pub mod common;
#[cfg(all(feature = "kafka", feature = "clickhouse"))]
pub mod consumer;
pub mod domain;
mod errors;
pub mod internal_service;
mod metrics;
pub mod rejections;
pub mod service;
pub mod sinks;

use crate::ingest::internal_service::InternalEventsService;
use crate::ingest::rejections::RejectionCounter;
use crate::ingest::service::EventsService;
use crate::ingest::sinks::Sink;

use common_grpc::middleware::client::LayeredClientService;
use metering_grpc::meteroid::metering::v1::events_service_server::EventsServiceServer;
use metering_grpc::meteroid::metering::v1::internal_events_service_server::InternalEventsServiceServer;
use meteroid_grpc::meteroid::internal::v1::internal_service_client::InternalServiceClient;
use std::sync::Arc;

pub fn service(
    internal_client: InternalServiceClient<LayeredClientService>,
    sink: Arc<dyn Sink + Send + Sync>,
    rejections: Arc<RejectionCounter>,
    test_clock: bool,
) -> EventsServiceServer<EventsService> {
    let inner = EventsService::new(internal_client, sink, rejections, test_clock);
    EventsServiceServer::new(inner)
}

pub fn internal_service(
    internal_client: InternalServiceClient<LayeredClientService>,
    sink: Arc<dyn Sink + Send + Sync>,
    rejections: Arc<RejectionCounter>,
    test_clock: bool,
) -> InternalEventsServiceServer<InternalEventsService> {
    let inner = InternalEventsService::new(internal_client, sink, rejections, test_clock);
    InternalEventsServiceServer::new(inner)
}
