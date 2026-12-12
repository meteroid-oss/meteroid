use super::model::{ClientInvoice, ClientInvoiceList, ClientInvoicePaymentLink};
use crate::AppState;
use crate::client::AuthorizedAsCustomer;
use crate::v2::documents;
use crate::v2::extract::{Path, Query};
use crate::v2::ids;
use crate::v2::invoices::model::{InvoiceStatus, PaymentStatus};
use crate::v2::invoices::read::{invoice, issued, reference_ids, summary};
use crate::v2::pagination::{Cursor, ListQuery, Order};
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::refs::Refs;
use axum::Extension;
use axum::Json;
use axum::extract::State;
use axum::response::Response;
use common_domain::ids::{BaseId, InvoiceId};
use meteroid_domain::Invoice as DomainInvoice;
use meteroid_domain::enums::{InvoicePaymentStatus, InvoiceStatusEnum};
use meteroid_store::repositories::document_pages::InvoicePageFilter;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::{DocumentPagesInterface, InvoiceInterface};
use serde::Deserialize;
use utoipa::IntoParams;

const LIST: &str = "client_invoices";

/// What a customer is shown: issued invoices, a voided one only if it was issued first.
const SHOWN: [InvoiceStatusEnum; 3] = [
    InvoiceStatusEnum::Finalized,
    InvoiceStatusEnum::Uncollectible,
    InvoiceStatusEnum::Void,
];

#[derive(Deserialize, IntoParams, Debug, Clone, Default)]
#[into_params(parameter_in = Query)]
pub struct InvoiceListQuery {
    /// How many items, 1 to 100; 20 by default.
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`.
    pub order: Option<Order>,
    /// Only this subscription's, by id.
    pub subscription: Option<String>,
    /// Only those in one of these statuses, repeated for several.
    #[param(style = Form, explode)]
    pub status: Option<Vec<InvoiceStatus>>,
    /// Only those in one of these payment statuses, repeated for several.
    #[param(style = Form, explode)]
    pub payment_status: Option<Vec<PaymentStatus>>,
}

/// The customer's issued invoice a path names; a draft reads as not found.
async fn shown_invoice(
    state: &AppState,
    auth: &AuthorizedAsCustomer,
    raw: &str,
) -> Result<DomainInvoice, Problem> {
    let id: InvoiceId = ids::plain_id(raw, "invoice")?;
    let not_found = || Problem::not_found(format!("invoice {id}"));
    let found = state
        .store
        .get_invoice_by_id(auth.tenant_id, id)
        .await
        .map_err(|_| not_found())?;
    if found.customer_id != auth.customer_id || !issued(&found) {
        return Err(not_found());
    }
    Ok(found)
}

/// List invoices
///
/// The customer's issued invoices, newest first, paged by cursor, without their lines.
#[utoipa::path(
    get,
    tag = "Invoices",
    path = "/api/client/v2/invoices",
    operation_id = "list_invoices",
    params(InvoiceListQuery),
    responses(
        (status = 200, description = "A page of invoices", body = ClientInvoiceList),
        (status = 422, description = "A parameter is refused", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn list_invoices(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Query(query): Query<InvoiceListQuery>,
) -> Result<Json<ClientInvoiceList>, Problem> {
    let page = ListQuery::new(query.limit, query.after.clone(), query.order);
    let limit = page.limit()?;
    let cursor = page.cursor(LIST)?;
    let subscription_id = match query.subscription.as_deref() {
        Some(raw) => Some(ids::plain_id(raw, "subscription")?),
        None => None,
    };
    let statuses = query.status.map_or_else(
        || SHOWN.to_vec(),
        |statuses| {
            statuses
                .into_iter()
                .map(Into::into)
                .filter(|status| SHOWN.contains(status))
                .collect()
        },
    );
    let mut items = state
        .store
        .list_invoices_after(
            auth.tenant_id,
            InvoicePageFilter {
                customer_id: Some(auth.customer_id),
                subscription_id,
                statuses: Some(statuses),
                payment_statuses: query
                    .payment_status
                    .map(|statuses| statuses.into_iter().map(Into::into).collect()),
                newest_first: page.newest_first(),
                ..InvoicePageFilter::default()
            },
            cursor.map(|Cursor(after)| InvoiceId::from(after)),
            limit + 1,
        )
        .await?;
    let has_more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = has_more
        .then(|| {
            items
                .last()
                .map(|item| page.next_cursor(item.invoice.id.as_uuid(), LIST))
        })
        .flatten();
    let invoices: Vec<&DomainInvoice> = items
        .iter()
        .map(|item| &item.invoice)
        .filter(|invoice| issued(invoice))
        .collect();
    let refs = Refs::load(
        &state.store,
        auth.tenant_id,
        &reference_ids(invoices.iter().copied(), []),
    )
    .await?;
    Ok(Json(ClientInvoiceList {
        data: invoices
            .into_iter()
            .map(|invoice| summary(invoice, None, &refs).into())
            .collect(),
        next_cursor,
        has_more,
    }))
}

/// Get an invoice
///
/// With its lines as they were billed, its taxes and coupons.
#[utoipa::path(
    get,
    tag = "Invoices",
    path = "/api/client/v2/invoices/{id}",
    operation_id = "get_invoice",
    params(("id" = String, Path, description = "Invoice id")),
    responses(
        (status = 200, description = "The invoice", body = ClientInvoice),
        (status = 404, description = "Not one of the customer's issued invoices", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn get_invoice(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ClientInvoice>, Problem> {
    let found = shown_invoice(&state, &auth, &id).await?;
    Ok(Json(
        invoice(&state, auth.tenant_id, found.id).await?.into(),
    ))
}

/// Download an invoice's PDF
///
/// `404` until it is generated, shortly after the invoice is issued: see `files.pdf`.
#[utoipa::path(
    get,
    tag = "Invoices",
    path = "/api/client/v2/invoices/{id}/pdf",
    operation_id = "download_invoice_pdf",
    params(("id" = String, Path, description = "Invoice id")),
    responses(
        (status = 200, description = "The PDF", content_type = "application/pdf", body = inline(crate::invoices::model::BinaryFile)),
        (status = 404, description = "Not found, or no PDF yet", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn download_invoice_pdf(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, Problem> {
    let found = shown_invoice(&state, &auth, &id).await?;
    documents::pdf_response(&state, found.pdf_document_id).await
}

/// Create an invoice's payment link
///
/// The hosted page where the customer pays an issued invoice that is still due. Requires the
/// `manage` scope.
#[utoipa::path(
    post,
    tag = "Invoices",
    path = "/api/client/v2/invoices/{id}/payment-link",
    operation_id = "create_invoice_payment_link",
    params(("id" = String, Path, description = "Invoice id")),
    responses(
        (status = 200, description = "The link", body = ClientInvoicePaymentLink),
        (status = 404, description = "Not one of the customer's issued invoices", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "Nothing is to pay on it", body = Problem, content_type = "application/problem+json"),
    ),
    security(("customer_token" = []))
)]
pub async fn create_invoice_payment_link(
    Extension(auth): Extension<AuthorizedAsCustomer>,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ClientInvoicePaymentLink>, Problem> {
    let found = shown_invoice(&state, &auth, &id).await?;
    let payable = found.status == InvoiceStatusEnum::Finalized
        && !found.is_consolidated_child()
        && !matches!(
            found.payment_status,
            InvoicePaymentStatus::Paid | InvoicePaymentStatus::Carried
        );
    if !payable {
        return Err(Problem::conflict(
            ProblemCode::Conflict,
            "Nothing is to pay on this invoice",
        ));
    }
    let token = state
        .store
        .invoice_portal_token(auth.tenant_id, found.id, false)
        .await?;
    Ok(Json(ClientInvoicePaymentLink {
        url: format!(
            "{}/portal/invoice-payment?token={token}",
            state.portal_url.trim_end_matches('/')
        ),
    }))
}
