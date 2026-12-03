//! `/api/v2/quotes`: a quote written whole on the store's create and replace paths, its purchase
//! named as a subscription's creation names it and its lines priced as the dashboard's are; read
//! whole, listed by keyset in SQL; sent with each signer's link, accepted for the customer,
//! converted, cancelled and duplicated.
use crate::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub mod model;
mod read;
pub mod render;
mod write;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(read::list_quotes, write::create_quote))
        .routes(routes!(read::get_quote, write::update_quote))
        .routes(routes!(write::send_quote))
        .routes(routes!(write::accept_quote))
        .routes(routes!(write::convert_quote))
        .routes(routes!(write::cancel_quote))
        .routes(routes!(write::duplicate_quote))
}
