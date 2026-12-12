use meteroid_grpc::meteroid::api::creditunits::v1::credit_units_service_server::CreditUnitsServiceServer;
use meteroid_store::Store;

mod error;
mod service;

#[derive(Clone)]
pub struct CreditUnitsServiceComponents {
    store: Store,
}

pub fn service(store: Store) -> CreditUnitsServiceServer<CreditUnitsServiceComponents> {
    CreditUnitsServiceServer::new(CreditUnitsServiceComponents { store })
}
