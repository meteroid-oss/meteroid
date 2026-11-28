//! `/api/v2/subscriptions` (ADR-0013 §10): a subscription created on the store's create path with
//! every code resolved, read back with its charges as plans render them, listed by keyset in SQL,
//! and changed — its plan, a seat count, a level, its charges and add-ons, its cancellation —
//! each change with a `/preview` writing nothing, each on the store service the gRPC API uses.
//! Its summary (`…/summary`) reads as lists read it; its entitlements as a customer's; its next
//! invoice (`…/upcoming-invoice`) as the dashboard forecasts it. Its trial is extended or ended
//! now (`…/trial`); a grant or a code's redemption ended early (`…/grants`, `…/coupons`).
use crate::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

mod changes;
pub(crate) mod create;
mod entitlements;
mod grants;
pub mod model;
mod patch;
mod read;
pub(crate) mod render;
pub(crate) mod resolve;
mod trial;
mod upcoming;
mod when;

/// A subscription read whole, as `GET /subscriptions/{id}` answers it: the Enterprise modules'
/// writes on a subscription answer it too.
pub use render::subscription as read_subscription;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(
            read::list_subscriptions,
            create::create_subscription
        ))
        .routes(routes!(read::get_subscription, patch::update_subscription))
        .routes(routes!(read::get_subscription_summary))
        .routes(routes!(upcoming::get_upcoming_invoice))
        .routes(routes!(entitlements::list_subscription_entitlements))
        .routes(routes!(entitlements::get_subscription_entitlement))
        .merge(changes::routes())
        .merge(trial::routes())
        .merge(grants::routes())
}
