use std::sync::Arc;

use meteroid_app::features::Entitlements;
use meteroid_grpc::meteroid::api::financeexports::v1::finance_exports_service_server::FinanceExportsServiceServer;
use meteroid_store::Store;
use secrecy::SecretString;

mod service;

pub struct FinanceExportsServiceComponents {
    pub store: Store,
    pub feature_resolver: Arc<dyn Entitlements>,
    pub jwt_secret: SecretString,
}

pub fn service(
    store: Store,
    feature_resolver: Arc<dyn Entitlements>,
    jwt_secret: SecretString,
) -> FinanceExportsServiceServer<FinanceExportsServiceComponents> {
    FinanceExportsServiceServer::new(FinanceExportsServiceComponents {
        store,
        feature_resolver,
        jwt_secret,
    })
}
