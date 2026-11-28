//! `POST /api/v2/subscriptions/{id_or_external_id}/grants/{grant_id}/end` and
//! `…/coupons/{coupon}/end`: a grant, or a code's redemption, ended early (R-185), in every
//! edition. Ending what is already ended answers the subscription unchanged.
use super::model::Subscription;
use super::render;
use crate::AppState;
use crate::v2::extract::Path;
use crate::v2::idempotency::committed_write;
use crate::v2::ids;
use crate::v2::problem::{Problem, store_message};
use axum::Extension;
use axum::extract::State;
use axum::response::Response;
use common_domain::ids::{CouponId, OfferGrantId, SubscriptionId, TenantId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use error_stack::Report;
use http::StatusCode;
use meteroid_store::errors::{OfferRefusal, StoreError};
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(end_subscription_grant))
        .routes(routes!(end_subscription_coupon))
}

/// A store refusal at the path parameter `parameter`; any other error as v2 reads it.
fn refused_at(error: Report<StoreError>, parameter: &str) -> Problem {
    match OfferRefusal::of(&error) {
        Some(refusal) => {
            Problem::refused(refusal, store_message(error.current_context()), parameter)
        }
        None => Problem::from(error),
    }
}

/// The subscription once ended, read whole; by its id when it is not read back.
async fn ended(state: &AppState, tenant_id: TenantId, id: SubscriptionId) -> Response {
    committed_write(
        StatusCode::OK,
        render::subscription(state, tenant_id, id).await,
        || serde_json::json!({"id": id.to_string()}),
    )
}

/// End a subscription's grant
///
/// Ends one grant of an offer applied to the subscription now: a discount takes nothing off the
/// invoices finalized from now (issued ones keep it); credit ends, what is left lapsing as at its
/// expiry; an entitlement's row ends today; a dated add-on's free window ends today with its end.
/// `offer.grant_ended` is sent once, reason `revoked`. A grant of a subscription not started
/// that wrote nothing yet is refused (`not_applicable`); cancel the subscription instead.
#[utoipa::path(
    post,
    tag = "Subscriptions",
    path = "/api/v2/subscriptions/{id_or_external_id}/grants/{grant_id}/end",
    operation_id = "end_subscription_grant",
    params(
        ("id_or_external_id" = String, Path, description = "Subscription id or external id"),
        ("grant_id" = OfferGrantId, Path, description = "The grant, as the subscription's `grants` name it"),
    ),
    responses(
        (status = 200, description = "The subscription, the grant ended", body = Subscription, example = json!(crate::v2::examples::response("end_subscription_grant"))),
        (status = 404, description = "The subscription is not found, or the grant is not given to it", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "The grant wrote nothing yet (`not_applicable` at `grant_id`)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn end_subscription_grant(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path((id_or_external_id, grant_id)): Path<(String, String)>,
) -> Result<Response, Problem> {
    let id = ids::subscription_id(&state, auth.tenant_id, &id_or_external_id).await?;
    let raw = grant_id.trim();
    let grant_id = ids::parse_id::<OfferGrantId>(raw).ok_or_else(|| {
        Problem::not_found(format!("grant {raw} is not given to this subscription"))
    })?;
    state
        .services
        .end_grant(auth.as_actor(), auth.tenant_id, id, grant_id)
        .await
        .map_err(|error| refused_at(error, "grant_id"))?;
    Ok(ended(&state, auth.tenant_id, id).await)
}

/// End a coupon's redemption on a subscription
///
/// Ends what the code redeemed on the subscription gives, now: its own discount (and its funded
/// credit), or every grant of the offer it gave, as ending each grant does. `{coupon}` is the
/// coupon's id or its code, as the subscription's `coupons` list it.
#[utoipa::path(
    post,
    tag = "Subscriptions",
    path = "/api/v2/subscriptions/{id_or_external_id}/coupons/{coupon}/end",
    operation_id = "end_subscription_coupon",
    params(
        ("id_or_external_id" = String, Path, description = "Subscription id or external id"),
        ("coupon" = String, Path, description = "The coupon redeemed, by id or code"),
    ),
    responses(
        (status = 200, description = "The subscription, the redemption ended", body = Subscription, example = json!(crate::v2::examples::response("end_subscription_coupon"))),
        (status = 404, description = "The subscription is not found, or the coupon is not redeemed on it", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A grant it gave wrote nothing yet (`not_applicable` at `coupon`), or the code names several coupons redeemed on it (`ambiguous`)", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn end_subscription_coupon(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path((id_or_external_id, coupon)): Path<(String, String)>,
) -> Result<Response, Problem> {
    let id = ids::subscription_id(&state, auth.tenant_id, &id_or_external_id).await?;
    let coupon_id = redeemed_coupon(&state, auth.tenant_id, id, &coupon).await?;
    state
        .services
        .end_coupon(auth.as_actor(), auth.tenant_id, id, coupon_id)
        .await
        .map_err(|error| refused_at(error, "coupon"))?;
    Ok(ended(&state, auth.tenant_id, id).await)
}

/// The coupon `raw` names among those redeemed on the subscription: by id, else by its code
/// exactly, else the only one equal ignoring ASCII case.
async fn redeemed_coupon(
    state: &AppState,
    tenant_id: TenantId,
    id: SubscriptionId,
    raw: &str,
) -> Result<CouponId, Problem> {
    let raw = raw.trim();
    if let Some(coupon_id) = ids::parse_id::<CouponId>(raw) {
        return Ok(coupon_id);
    }
    let details = state.store.get_subscription_details(tenant_id, id).await?;
    let redeemed = render::redeemed_coupons(state, tenant_id, &details).await?;
    let codes: Vec<(CouponId, &str)> = redeemed
        .iter()
        .map(|applied| (applied.coupon.id, applied.coupon.code.as_str()))
        .collect();
    match pick_code(&codes, raw) {
        Picked::One(coupon_id) => Ok(coupon_id),
        Picked::None => Err(Problem::not_found(format!(
            "coupon {raw} is not redeemed on this subscription"
        ))),
        Picked::Several => Err(Problem::field(
            "coupon",
            "ambiguous",
            format!(
                "Several coupons redeemed on this subscription have the code {raw} but for its \
                 case: send the exact code or the coupon's id"
            ),
        )),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Picked {
    One(CouponId),
    None,
    Several,
}

fn pick_code(codes: &[(CouponId, &str)], raw: &str) -> Picked {
    if let Some((id, _)) = codes.iter().find(|(_, code)| *code == raw) {
        return Picked::One(*id);
    }
    let mut folded = codes
        .iter()
        .filter(|(_, code)| code.trim().eq_ignore_ascii_case(raw));
    match (folded.next(), folded.next()) {
        (Some((id, _)), None) => Picked::One(*id),
        (None, _) => Picked::None,
        (Some(_), Some(_)) => Picked::Several,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    #[test]
    fn a_redeemed_code_is_named_exactly_else_ignoring_case_once() {
        let (winter, summer, lower) = (CouponId::new(), CouponId::new(), CouponId::new());
        let codes = [(winter, "WINTER"), (summer, "Summer")];
        assert_eq!(pick_code(&codes, "WINTER"), Picked::One(winter));
        assert_eq!(pick_code(&codes, "summer"), Picked::One(summer));
        assert_eq!(pick_code(&codes, "SPRING"), Picked::None);
        let cased = [(winter, "WINTER"), (lower, "winter")];
        assert_eq!(pick_code(&cased, "winter"), Picked::One(lower));
        assert_eq!(pick_code(&cased, "Winter"), Picked::Several);
    }
}
