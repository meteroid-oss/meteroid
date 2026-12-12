use meteroid_app::credit_policy::CreditPolicy;
use meteroid_grpc::meteroid::api::ratecards::v1::rate_cards_service_server::RateCardsServiceServer;
use meteroid_store::Store;
use std::sync::Arc;

mod service;

#[derive(Clone)]
pub struct RateCardsServiceComponents {
    store: Store,
    credit_policy: Arc<dyn CreditPolicy>,
}

pub fn service(
    store: Store,
    credit_policy: Arc<dyn CreditPolicy>,
) -> RateCardsServiceServer<RateCardsServiceComponents> {
    RateCardsServiceServer::new(RateCardsServiceComponents {
        store,
        credit_policy,
    })
}
