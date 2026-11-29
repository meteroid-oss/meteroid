//! `GET /api/v2/quotes` paged by keyset in SQL, and `GET /api/v2/quotes/{id}` read whole.
use super::model::{Quote, QuoteList, QuoteListQuery};
use super::render;
use crate::AppState;
use crate::v2::extract::{Path, Query};
use crate::v2::ids;
use crate::v2::pagination::{Cursor, ListQuery, keyset};
use crate::v2::problem::Problem;
use crate::v2::subscriptions::resolve::not_found_at;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use common_domain::ids::{BaseId, QuoteId};
use common_grpc::middleware::server::auth::AuthorizedAsTenant;
use meteroid_store::repositories::QuotesInterface;

/// List quotes
///
/// The tenant's quotes, newest first unless `order=asc`, without what is read on a single one
/// (charges, add-ons, coupons, minimum, schedule, term, signatures, totals).
#[utoipa::path(
    get,
    tag = "Quotes",
    path = "/api/v2/quotes",
    params(QuoteListQuery),
    responses(
        (status = 200, description = "A page of quotes", body = QuoteList),
        (status = 422, description = "A filter is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn list_quotes(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Query(query): Query<QuoteListQuery>,
) -> Result<Json<QuoteList>, Problem> {
    const LIST: &str = "quotes";
    let tenant_id = auth.tenant_id;
    let page = ListQuery::new(query.limit, query.after.clone(), query.order);
    let limit = page.limit()?;
    let cursor = page.cursor(LIST)?;
    let customer_id = match query.customer.as_deref() {
        Some(raw) => Some(
            ids::customer(&state, tenant_id, raw)
                .await
                .map_err(not_found_at("customer".to_owned(), "customer", raw))?
                .id,
        ),
        None => None,
    };
    let rows = state
        .store
        .list_quotes_after(
            tenant_id,
            customer_id,
            query
                .status
                .map(|statuses| statuses.into_iter().map(Into::into).collect()),
            cursor.map(|Cursor(after)| QuoteId::from(after)),
            page.newest_first(),
            limit + 1,
        )
        .await?;
    let page = keyset(rows, limit, LIST, |quote| quote.id.as_uuid());
    let data = render::summaries(&state, tenant_id, &page.data).await?;
    Ok(Json(QuoteList {
        data,
        next_cursor: page.next_cursor,
        has_more: page.has_more,
    }))
}

/// Get a quote
///
/// Whole: its charges as plans render theirs, add-ons, coupons, minimum, price schedule and
/// term, signers and signatures, totals, and the subscription it converted to or why its
/// conversion failed.
#[utoipa::path(
    get,
    tag = "Quotes",
    path = "/api/v2/quotes/{id}",
    params(("id" = String, Path, description = "Quote id")),
    responses(
        (status = 200, description = "The quote", body = Quote),
        (status = 404, description = "Not found", body = Problem, content_type = "application/problem+json"),
    ),
    security(("bearer_auth" = []))
)]
pub async fn get_quote(
    Extension(auth): Extension<AuthorizedAsTenant>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Quote>, Problem> {
    let quote_id: QuoteId = ids::plain_id(&id, "quote")?;
    Ok(Json(render::quote(&state, auth.tenant_id, quote_id).await?))
}
