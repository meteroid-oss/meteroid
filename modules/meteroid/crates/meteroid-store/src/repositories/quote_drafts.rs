use crate::Store;
use common_domain::ids::{BaseId, CustomerId, QuoteDraftId, QuoteId, TenantId, UserId};
use diesel_models::customers::CustomerRow;
use diesel_models::quote_drafts::{QuoteDraftRow, QuoteDraftRowNew};
use diesel_models::quotes::QuoteRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::misc::{PaginatedVec, PaginationRequest};
use meteroid_domain::quote_drafts::{
    QuoteDraft, QuoteDraftDeleteOutcome, QuoteDraftSave, QuoteDraftSaveOutcome, QuoteDraftSummary,
};
use scoped_futures::ScopedFutureExt;

/// Larger payloads are refused: an editor state is a few kilobytes.
pub const MAX_QUOTE_DRAFT_BYTES: usize = 512 * 1024;

#[async_trait::async_trait]
pub trait QuoteDraftsInterface {
    async fn save_quote_draft(
        &self,
        tenant_id: TenantId,
        user_id: UserId,
        save: QuoteDraftSave,
    ) -> StoreResult<QuoteDraftSaveOutcome>;

    async fn get_quote_draft(
        &self,
        tenant_id: TenantId,
        id: QuoteDraftId,
    ) -> StoreResult<Option<QuoteDraft>>;

    async fn get_quote_draft_by_quote(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<Option<QuoteDraft>>;

    /// The draft of a quote not created yet for this customer.
    async fn get_quote_draft_by_customer(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<Option<QuoteDraft>>;

    async fn list_unsaved_quote_drafts(
        &self,
        tenant_id: TenantId,
        search: Option<String>,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<QuoteDraftSummary>>;

    /// Deletes the draft; with `expected_version`, only if nobody saved it since.
    async fn delete_quote_draft(
        &self,
        tenant_id: TenantId,
        id: QuoteDraftId,
        expected_version: Option<i32>,
    ) -> StoreResult<QuoteDraftDeleteOutcome>;
}

#[async_trait::async_trait]
impl QuoteDraftsInterface for Store {
    async fn save_quote_draft(
        &self,
        tenant_id: TenantId,
        user_id: UserId,
        save: QuoteDraftSave,
    ) -> StoreResult<QuoteDraftSaveOutcome> {
        if serde_json::to_vec(&save.payload).map_or(0, |b| b.len()) > MAX_QUOTE_DRAFT_BYTES {
            return Err(StoreError::InvalidArgument("Quote draft is too large".to_string()).into());
        }

        let customer_id = save.customer_id.filter(|_| save.quote_id.is_none());

        self.transaction(|conn| {
            async move {
                if let Some(quote_id) = save.quote_id {
                    // Tenant check: the draft of another tenant's quote must not be creatable.
                    QuoteRow::find_by_id(conn, tenant_id, quote_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                }
                let customers_draft = match customer_id {
                    Some(customer_id) => {
                        CustomerRow::find_by_id(conn, &customer_id, &tenant_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                        QuoteDraftRow::find_unsaved_by_customer(conn, tenant_id, customer_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?
                    }
                    None => None,
                };

                let existing = match (save.id, save.quote_id) {
                    (Some(id), _) => QuoteDraftRow::find_by_id(conn, tenant_id, id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?,
                    (None, Some(quote_id)) => {
                        QuoteDraftRow::find_by_quote_id(conn, tenant_id, quote_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?
                    }
                    (None, None) => customers_draft.clone(),
                };

                let Some(existing) = existing else {
                    // A new quote's draft deleted meanwhile is started again, its editor still open.
                    if save.id.is_some() && save.quote_id.is_some() {
                        return Err(StoreError::ValueNotFound("quote draft".to_string()).into());
                    }
                    if let Some(other) = customers_draft {
                        return Ok(QuoteDraftSaveOutcome::Conflict(other.into()));
                    }
                    let row = QuoteDraftRowNew {
                        id: QuoteDraftId::new(),
                        tenant_id,
                        quote_id: save.quote_id,
                        customer_id,
                        created_by: user_id,
                        updated_by: Some(user_id),
                        label: save.label,
                        payload: save.payload,
                        payload_version: save.payload_version,
                    }
                    .insert(conn)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                    return Ok(QuoteDraftSaveOutcome::Saved(row.into()));
                };

                if existing.quote_id != save.quote_id {
                    return Err(StoreError::InvalidArgument(
                        "The draft belongs to another quote".to_string(),
                    )
                    .into());
                }
                if let Some(other) = customers_draft.filter(|other| other.id != existing.id) {
                    return Ok(QuoteDraftSaveOutcome::Conflict(other.into()));
                }

                let Some(expected) = save.expected_version else {
                    return Ok(QuoteDraftSaveOutcome::Conflict(existing.into()));
                };

                let updated = QuoteDraftRow::update_if_version(
                    conn,
                    tenant_id,
                    existing.id,
                    expected,
                    save.payload,
                    save.payload_version,
                    save.label,
                    customer_id,
                    user_id,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

                Ok(match updated {
                    Some(row) => QuoteDraftSaveOutcome::Saved(row.into()),
                    None => QuoteDraftSaveOutcome::Conflict(
                        QuoteDraftRow::find_by_id(conn, tenant_id, existing.id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?
                            .unwrap_or(existing)
                            .into(),
                    ),
                })
            }
            .scope_boxed()
        })
        .await
    }

    async fn get_quote_draft(
        &self,
        tenant_id: TenantId,
        id: QuoteDraftId,
    ) -> StoreResult<Option<QuoteDraft>> {
        let mut conn = self.get_conn().await?;
        QuoteDraftRow::find_by_id(&mut conn, tenant_id, id)
            .await
            .map(|r| r.map(Into::into))
            .map_err(Into::into)
    }

    async fn get_quote_draft_by_quote(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<Option<QuoteDraft>> {
        let mut conn = self.get_conn().await?;
        QuoteDraftRow::find_by_quote_id(&mut conn, tenant_id, quote_id)
            .await
            .map(|r| r.map(Into::into))
            .map_err(Into::into)
    }

    async fn get_quote_draft_by_customer(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<Option<QuoteDraft>> {
        let mut conn = self.get_conn().await?;
        QuoteDraftRow::find_unsaved_by_customer(&mut conn, tenant_id, customer_id)
            .await
            .map(|r| r.map(Into::into))
            .map_err(Into::into)
    }

    async fn list_unsaved_quote_drafts(
        &self,
        tenant_id: TenantId,
        search: Option<String>,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<QuoteDraftSummary>> {
        let mut conn = self.get_conn().await?;
        let page = QuoteDraftRow::list_unsaved(&mut conn, tenant_id, search, pagination.into())
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        Ok(PaginatedVec {
            items: page.items.into_iter().map(Into::into).collect(),
            total_pages: page.total_pages,
            total_results: page.total_results,
            total_is_lower_bound: page.total_is_lower_bound,
        })
    }

    async fn delete_quote_draft(
        &self,
        tenant_id: TenantId,
        id: QuoteDraftId,
        expected_version: Option<i32>,
    ) -> StoreResult<QuoteDraftDeleteOutcome> {
        let mut conn = self.get_conn().await?;
        let deleted = QuoteDraftRow::delete(&mut conn, tenant_id, id, expected_version)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        if deleted > 0 {
            return Ok(QuoteDraftDeleteOutcome::Deleted);
        }
        let still_there = QuoteDraftRow::find_by_id(&mut conn, tenant_id, id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .is_some();
        Ok(if still_there {
            QuoteDraftDeleteOutcome::Changed
        } else {
            QuoteDraftDeleteOutcome::Deleted
        })
    }
}
