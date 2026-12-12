use meteroid_grpc::meteroid::api::coupons::v1::coupons_service_server::CouponsServiceServer;
use meteroid_store::{Services, Store};

mod error;
pub mod mapping;
mod service;

pub struct CouponsServiceComponents {
    pub store: Store,
    pub services: Services,
}

pub fn service(store: Store, services: Services) -> CouponsServiceServer<CouponsServiceComponents> {
    CouponsServiceServer::new(CouponsServiceComponents { store, services })
}
