use super::{InvoiceServiceComponents, mapping};
use crate::customers::mapping::customer::DomainAddressWrapper;
use crate::invoices::error::InvoiceApiError;
use chrono::NaiveDate;
use common_domain::ids::{
    CreditNoteId, CustomerId, InvoiceId, PaymentTransactionId, SubscriptionId, TenantId,
};
use common_grpc::middleware::server::auth::RequestExt;
use common_utils::decimals::ToSubunit;
use meteroid_app::conversions::{AsProtoOpt, FromProtoOpt, ProtoConv};
use meteroid_app::features::gates;
use meteroid_domain::invoices::CustomerDetailsUpdate;
use meteroid_domain::pgmq::{InvoicePdfRequestEvent, PgmqMessageNew, PgmqQueue};
use meteroid_domain::utils::local_id::{IdType, LocalId};
use meteroid_domain::{InvoiceNew, InvoicingEntity, UpdateInvoiceParams, UpdateLineItemParams};
use meteroid_grpc::meteroid::api::invoices::v1::{
    CheckEinvoicingReadinessRequest, CheckEinvoicingReadinessResponse,
    CreateCorrectedInvoiceRequest, CreateCorrectedInvoiceResponse, CreateInvoiceRequest,
    CreateInvoiceResponse, DeleteInvoiceRequest, DeleteInvoiceResponse, FinalizeInvoiceRequest,
    FinalizeInvoiceResponse, GenerateInvoicePaymentTokenRequest,
    GenerateInvoicePaymentTokenResponse, GetInvoiceRequest, GetInvoiceResponse, Invoice,
    ListInvoicesRequest, ListInvoicesResponse, MarkInvoiceAsUncollectibleRequest,
    MarkInvoiceAsUncollectibleResponse, NewInvoice, PreviewInvoiceRequest, PreviewInvoiceResponse,
    PreviewInvoiceUpdateRequest, PreviewInvoiceUpdateResponse, PreviewNewInvoiceRequest,
    PreviewNewInvoiceResponse, RefreshInvoiceDataRequest, RefreshInvoiceDataResponse,
    RegenerateInvoiceRequest, RegenerateInvoiceResponse, RequestPdfGenerationRequest,
    RequestPdfGenerationResponse, SubLineItem as ProtoSubLineItem, SyncToPennylaneRequest,
    SyncToPennylaneResponse, UpdateInvoiceRequest, UpdateInvoiceResponse, VoidInvoiceRequest,
    VoidInvoiceResponse, invoices_service_server::InvoicesService,
};
use meteroid_grpc_mapping::utils::PaginationExt;
use meteroid_store::Services;
use meteroid_store::repositories::CreditNoteInterface;
use meteroid_store::repositories::InvoiceInterface;
use meteroid_store::repositories::invoices::InvoiceListFlags;
use meteroid_store::repositories::payment_transactions::PaymentTransactionInterface;
use meteroid_store::repositories::pgmq::PgmqInterface;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::services::{
    ManualInvoice, ManualInvoiceCustomer, ManualInvoiceLine, OfflineRefundCommand, RefundCommand,
    ReverseManualPaymentCommand,
};
use tonic::{Request, Response, Status};

impl InvoiceServiceComponents {
    /// Gates the invoice-annex surface behind the tenant's entitlement, matching
    /// `AnnexTemplatesService`. Reads stay open — an invoice issued while entitled keeps
    /// rendering its appendix; only editing and regenerating are gated.
    async fn ensure_annexes_entitled<T>(&self, request: &Request<T>) -> Result<(), Status> {
        let organization_id = request.organization()?;
        let tenant_id = request.tenant()?;
        if !meteroid_app::features::tenant_gate_open(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            gates::INVOICE_ANNEXES,
        )
        .await
        {
            return Err(Status::permission_denied(
                meteroid_app::features::INVOICE_ANNEXES_NOT_IN_PLAN,
            ));
        }
        Ok(())
    }

    /// Refund amounts arrive as decimals in major units, like manual payments, and are read in
    /// the parent transaction's currency — a refund never converts.
    async fn parse_transaction_amount(
        &self,
        tenant_id: TenantId,
        transaction_id: PaymentTransactionId,
        amount: &String,
    ) -> Result<i64, Status> {
        let transaction = self
            .store
            .get_payment_tx_by_id(tenant_id, transaction_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let currency = meteroid_money::iso::find(&transaction.currency).ok_or_else(|| {
            InvoiceApiError::InvalidArgument(format!("Unknown currency {}", transaction.currency))
        })?;

        parse_as_minor(amount, currency)
    }
}

#[tonic::async_trait]
impl InvoicesService for InvoiceServiceComponents {
    #[tracing::instrument(skip_all, fields(
        customer_id = request.get_ref().customer_id.as_deref(),
        subscription_id = request.get_ref().subscription_id.as_deref(),
    ))]
    async fn list_invoices(
        &self,
        request: Request<ListInvoicesRequest>,
    ) -> Result<Response<ListInvoicesResponse>, Status> {
        let tenant_id = request.tenant()?;

        let inner = request.into_inner();

        let customer_id = CustomerId::from_proto_opt(inner.customer_id)?;
        let subscription_id = SubscriptionId::from_proto_opt(inner.subscription_id)?;

        let pagination_req = inner.pagination.into_domain();

        let flags = InvoiceListFlags {
            overdue: inner.overdue.unwrap_or(false),
            overdue_min_days: inner.overdue_min_days,
            overdue_max_days: inner.overdue_max_days,
            blocked: inner.blocked.unwrap_or(false),
            in_recovery: inner.in_recovery.unwrap_or(false),
        };

        let res = self
            .store
            .list_invoices_flagged(
                tenant_id,
                customer_id,
                subscription_id,
                mapping::invoices::status_server_to_domain(inner.status),
                mapping::invoices::payment_status_server_to_domain(inner.payment_status),
                mapping::invoices::einvoicing_status_server_to_domain(inner.einvoicing_status),
                flags,
                inner.search,
                meteroid_grpc_mapping::filters::map_filters(inner.filters)?,
                inner.order_by,
                pagination_req,
            )
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        // The list shows the stable billing-period date ("Invoice date") and does not project
        // draft emission dates — that's a detail-view concern.
        let items = res.items;

        let settled = self
            .store
            .invoices_settled_by_credit_notes(
                tenant_id,
                &items.iter().map(|item| &item.invoice).collect::<Vec<_>>(),
            )
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let now = common_clock::now();
        let mut invoices: Vec<Invoice> = items
            .into_iter()
            .map(|item| Invoice {
                settled_by_credit_notes: settled.contains(&item.invoice.id),
                ..mapping::invoices::domain_to_server(item, now)
            })
            .collect();

        // For merged children in this page (subscription-scoped listings), resolve the consolidated
        // parent's invoice number for display ("Merged into INV-…").
        let parent_ids: Vec<InvoiceId> = invoices
            .iter()
            .filter_map(|i| i.consolidated_into_invoice_id.as_deref())
            .filter_map(|s| InvoiceId::from_proto(s).ok())
            .collect();
        if !parent_ids.is_empty() {
            let numbers: std::collections::HashMap<String, String> = self
                .store
                .list_invoices_by_ids(parent_ids)
                .await
                .map_err(Into::<InvoiceApiError>::into)?
                .into_iter()
                .map(|p| (p.id.to_string(), p.invoice_number))
                .collect();
            for inv in invoices.iter_mut() {
                if let Some(pid) = &inv.consolidated_into_invoice_id {
                    inv.consolidated_into_invoice_number = numbers.get(pid).cloned();
                }
            }
        }

        let response = ListInvoicesResponse {
            pagination_meta: inner.pagination.into_response(
                res.total_pages,
                res.total_results,
                res.total_is_lower_bound,
            ),
            invoices,
        };

        Ok(Response::new(response))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn get_invoice(
        &self,
        request: Request<GetInvoiceRequest>,
    ) -> Result<Response<GetInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(&req.id)?;

        let transactions = self
            .store
            .list_payment_tx_by_invoice_id(tenant_id, invoice_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?
            .into_iter()
            .map(mapping::transactions::domain_with_method_to_server)
            .collect::<Vec<_>>();

        let mut detailed = self
            .store
            .get_detailed_invoice_by_id(tenant_id, invoice_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        // Drafts display the dates finalization would stamp; `dates_projected` tells the UI
        // whether these are projected or the real stored values, so it can label them honestly.
        let dates_projected = self
            .store
            .project_draft_emission_dates(&mut detailed.invoice)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;
        let regenerable = self
            .services
            .can_regenerate_invoice(tenant_id, &detailed.invoice)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;
        let settled_by_credit_notes = self
            .store
            .invoices_settled_by_credit_notes(tenant_id, &[&detailed.invoice])
            .await
            .map_err(Into::<InvoiceApiError>::into)?
            .contains(&invoice_id);

        let links = self
            .store
            .list_carry_links(tenant_id, invoice_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;
        let carry = meteroid_domain::CarrySummary::of(&detailed.invoice, &links);
        let finalize_failure =
            if detailed.invoice.status == meteroid_domain::enums::InvoiceStatusEnum::Draft {
                self.store
                    .get_invoice_finalize_failure(tenant_id, invoice_id)
                    .await
                    .map_err(Into::<InvoiceApiError>::into)?
                    .map(mapping::invoices::finalize_failure_domain_to_server)
            } else {
                None
            };

        let contract_charges = match detailed.invoice.subscription_id {
            Some(subscription_id) => {
                let charges = meteroid_store::services::contract_milestones::contract_charges(
                    &self.store,
                    tenant_id,
                    subscription_id,
                )
                .await
                .map_err(Into::<InvoiceApiError>::into)?;
                detailed
                    .invoice
                    .line_items
                    .iter()
                    .filter_map(|line| {
                        let charge = charges.get(line.sub_component_id.as_ref()?)?;
                        Some((line.local_id.clone(), *charge))
                    })
                    .collect()
            }
            None => std::collections::HashMap::new(),
        };

        let mut invoice = mapping::invoices::domain_invoice_with_transactions_to_server(
            detailed.invoice,
            detailed.transactions,
            self.jwt_secret.clone(),
        )
        .map_err(Into::<InvoiceApiError>::into)?;
        for line in &mut invoice.line_items {
            if let Some(charge) = contract_charges.get(&line.id) {
                use meteroid_grpc::meteroid::api::invoices::v1::ContractCharge as Proto;
                use meteroid_store::services::contract_milestones::ContractCharge;
                line.contract_charge = match charge {
                    ContractCharge::Milestone => Proto::Milestone,
                    ContractCharge::TerminationFee => Proto::TerminationFee,
                }
                .into();
            }
        }
        invoice.dates_projected = dates_projected;
        invoice.regenerable = regenerable;
        invoice.settled_by_credit_notes = settled_by_credit_notes;
        invoice.previous_balance = carry.previous_balance;
        invoice.carried_forward = carry.carried_forward;
        invoice.finalize_failure = finalize_failure;
        invoice.carried_balances = links
            .into_iter()
            .map(
                |link| meteroid_grpc::meteroid::api::invoices::v1::CarriedBalance {
                    outgoing: link.outgoing,
                    amount: link.amount,
                    invoice_id: link.invoice_id.map(|id| id.as_proto()),
                    invoice_number: link.invoice_number,
                },
            )
            .collect();

        invoice.transactions = transactions;

        invoice.child_invoice_id = self
            .store
            .find_child_invoice_id(tenant_id, invoice_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?
            .map(|id| id.as_proto());

        // For a consolidated parent, surface the per-subscription children so the UI can show
        // which subscription/plan contributed which amount. Empty for ordinary invoices.
        invoice.consolidated_children = self
            .store
            .list_consolidated_children(tenant_id, invoice_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?
            .iter()
            .map(mapping::invoices::domain_consolidated_child_to_server)
            .collect();

        // For a child, resolve the consolidated parent's invoice number for display
        // ("Merged into INV-…"). The parent is finalized by the time the child is viewed.
        if let Some(parent_id) = &invoice.consolidated_into_invoice_id
            && let Ok(parent_id) = InvoiceId::from_proto(parent_id)
            && let Ok(parent) = self.store.get_invoice_by_id(tenant_id, parent_id).await
        {
            invoice.consolidated_into_invoice_number = Some(parent.invoice_number);
        }

        let response = GetInvoiceResponse {
            invoice: Some(invoice),
        };

        Ok(Response::new(response))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn preview_invoice_svg(
        &self,
        request: Request<PreviewInvoiceRequest>,
    ) -> Result<Response<PreviewInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let svgs = self
            .preview_rendering
            .preview_invoice_by_id(InvoiceId::from_proto(&req.id)?, tenant_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let response = PreviewInvoiceResponse { svgs };

        Ok(Response::new(response))
    }

    /// The e-invoicing gate, run as a dry run instead of at finalization.
    ///
    /// Meaningful for drafts: the report is recomputed from the live customer and
    /// entity records, so a finding here can still be fixed on this invoice —
    /// the window the post-finalization report on `GetInvoice` says is closed.
    /// A separate RPC rather than a `GetInvoice` field because it costs the full
    /// document assembly (payment resolution included) and its failure must not
    /// take the invoice page down with it.
    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn check_einvoicing_readiness(
        &self,
        request: Request<CheckEinvoicingReadinessRequest>,
    ) -> Result<Response<CheckEinvoicingReadinessResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let report = self
            .preview_rendering
            .check_einvoicing_readiness(InvoiceId::from_proto(&req.id)?, tenant_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(CheckEinvoicingReadinessResponse {
            readiness: report
                .as_ref()
                .map(mapping::invoices::einvoicing_readiness_to_server),
        }))
    }

    // for demo & local use when the worker was not started initially
    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn request_pdf_generation(
        &self,
        request: Request<RequestPdfGenerationRequest>,
    ) -> Result<Response<RequestPdfGenerationResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let invoice = self
            .store
            .get_detailed_invoice_by_id(tenant_id, InvoiceId::from_proto(&req.id)?)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let pgmq_msg_new: PgmqMessageNew =
            InvoicePdfRequestEvent::new(tenant_id, invoice.invoice.id, false)
                .try_into()
                .map_err(Into::<InvoiceApiError>::into)?;

        // check if already generated ?
        self.store
            .pgmq_send_batch(PgmqQueue::InvoicePdfRequest, vec![pgmq_msg_new])
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let response = RequestPdfGenerationResponse {};

        Ok(Response::new(response))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn refresh_invoice_data(
        &self,
        request: Request<RefreshInvoiceDataRequest>,
    ) -> Result<Response<RefreshInvoiceDataResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let invoice = self
            .services
            .refresh_invoice_data(InvoiceId::from_proto(&req.id)?, tenant_id)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv.invoice,
                    inv.transactions,
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        let response = RefreshInvoiceDataResponse {
            invoice: Some(invoice),
        };

        Ok(Response::new(response))
    }

    #[tracing::instrument(skip_all)]
    async fn sync_to_pennylane(
        &self,
        request: Request<SyncToPennylaneRequest>,
    ) -> Result<Response<SyncToPennylaneResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let ids = req
            .invoice_ids
            .iter()
            .map(InvoiceId::from_proto)
            .collect::<Result<Vec<_>, _>>()?;

        self.store
            .sync_invoices_to_pennylane(ids, tenant_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(SyncToPennylaneResponse {}))
    }

    #[tracing::instrument(skip_all)]
    async fn create_invoice(
        &self,
        request: Request<CreateInvoiceRequest>,
    ) -> Result<Response<CreateInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;

        if request
            .get_ref()
            .invoice
            .as_ref()
            .is_some_and(|i| !i.annexes.is_empty())
        {
            self.ensure_annexes_entitled(&request).await?;
        }

        let req = request.into_inner();

        let invoice_req = req
            .invoice
            .ok_or_else(|| InvoiceApiError::InputError("Missing invoice data".to_string()))?;

        let (new_invoice, _) =
            to_domain_invoice_new(tenant_id, invoice_req, &self.services).await?;

        let inserted = self
            .store
            .insert_invoice(new_invoice)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let invoice = self
            .store
            .get_detailed_invoice_by_id(tenant_id, inserted.id)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv.invoice,
                    inv.transactions,
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(CreateInvoiceResponse {
            invoice: Some(invoice),
        }))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().parent_invoice_id))]
    async fn create_corrected_invoice(
        &self,
        request: Request<CreateCorrectedInvoiceRequest>,
    ) -> Result<Response<CreateCorrectedInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let parent_invoice_id = InvoiceId::from_proto(&req.parent_invoice_id)?;

        let created = self
            .services
            .create_corrected_invoice_from(tenant_id, parent_invoice_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let invoice = self
            .store
            .get_detailed_invoice_by_id(tenant_id, created.id)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv.invoice,
                    inv.transactions,
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(CreateCorrectedInvoiceResponse {
            invoice: Some(invoice),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn preview_new_invoice_svg(
        &self,
        request: Request<PreviewNewInvoiceRequest>,
    ) -> Result<Response<PreviewNewInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let invoice_req = req
            .invoice
            .ok_or_else(|| InvoiceApiError::InputError("Missing invoice data".to_string()))?;

        let (new_invoice, inv_entity) =
            to_domain_invoice_new(tenant_id, invoice_req, &self.services).await?;

        let svgs = self
            .preview_rendering
            .preview_invoice(new_invoice.into(), inv_entity)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let response = PreviewNewInvoiceResponse { svgs };

        Ok(Response::new(response))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn finalize_invoice(
        &self,
        request: Request<FinalizeInvoiceRequest>,
    ) -> Result<Response<FinalizeInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;

        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(&req.id)?;

        let finalized = self
            .services
            .finalize_invoice(actor, invoice_id, tenant_id)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv.invoice,
                    inv.transactions,
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(FinalizeInvoiceResponse {
            invoice: Some(finalized),
        }))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn update_invoice(
        &self,
        request: Request<UpdateInvoiceRequest>,
    ) -> Result<Response<UpdateInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;

        if request.get_ref().annexes.is_some() {
            self.ensure_annexes_entitled(&request).await?;
        }

        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(&req.id)?;

        let params = to_update_invoice_params(req)?;

        let updated = self
            .services
            .update_draft_invoice(invoice_id, tenant_id, params)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv.invoice,
                    inv.transactions,
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(UpdateInvoiceResponse {
            invoice: Some(updated),
        }))
    }

    #[tracing::instrument(skip_all, fields(
        invoice_id = request.get_ref().update_request.as_ref().map(|u| u.id.as_str())
    ))]
    async fn preview_invoice_update(
        &self,
        request: Request<PreviewInvoiceUpdateRequest>,
    ) -> Result<Response<PreviewInvoiceUpdateResponse>, Status> {
        let tenant_id = request.tenant()?;

        if request
            .get_ref()
            .update_request
            .as_ref()
            .is_some_and(|r| r.annexes.is_some())
        {
            self.ensure_annexes_entitled(&request).await?;
        }

        let req = request.into_inner();
        let update_req = req
            .update_request
            .ok_or_else(|| InvoiceApiError::InputError("Missing update_request".to_string()))?;

        let invoice_id = InvoiceId::from_proto(&update_req.id)?;

        let params = to_update_invoice_params(update_req)?;

        let preview = self
            .services
            .preview_draft_invoice_update(invoice_id, tenant_id, params)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv,
                    Vec::new(), // no transaction in draft
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(PreviewInvoiceUpdateResponse {
            preview: Some(preview),
        }))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn delete_invoice(
        &self,
        request: Request<DeleteInvoiceRequest>,
    ) -> Result<Response<DeleteInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(&req.id)?;

        self.store
            .delete_invoice(actor, invoice_id, tenant_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(DeleteInvoiceResponse {}))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn void_invoice(
        &self,
        request: Request<VoidInvoiceRequest>,
    ) -> Result<Response<VoidInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(&req.id)?;

        let invoice = self
            .store
            .void_invoice(actor, invoice_id, tenant_id)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv.invoice,
                    inv.transactions,
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(VoidInvoiceResponse {
            invoice: Some(invoice),
        }))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn regenerate_invoice(
        &self,
        request: Request<RegenerateInvoiceRequest>,
    ) -> Result<Response<RegenerateInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(&req.id)?;

        let invoice = self
            .services
            .regenerate_invoice(actor, tenant_id, invoice_id)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv.invoice,
                    inv.transactions,
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(RegenerateInvoiceResponse {
            invoice: Some(invoice),
        }))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().id))]
    async fn mark_invoice_as_uncollectible(
        &self,
        request: Request<MarkInvoiceAsUncollectibleRequest>,
    ) -> Result<Response<MarkInvoiceAsUncollectibleResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(&req.id)?;

        let invoice = self
            .store
            .mark_invoice_as_uncollectible(actor, invoice_id, tenant_id)
            .await
            .and_then(|inv| {
                mapping::invoices::domain_invoice_with_transactions_to_server(
                    inv.invoice,
                    inv.transactions,
                    self.jwt_secret.clone(),
                )
            })
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(MarkInvoiceAsUncollectibleResponse {
            invoice: Some(invoice),
        }))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().invoice_id))]
    async fn generate_invoice_payment_token(
        &self,
        request: Request<GenerateInvoicePaymentTokenRequest>,
    ) -> Result<Response<GenerateInvoicePaymentTokenResponse>, Status> {
        let tenant_id = request.tenant()?;
        let delegated = request.delegated();

        let req = request.into_inner();
        let invoice_id = InvoiceId::from_proto(req.invoice_id)?;

        // A consolidated child is billed via its parent; don't mint a portal payment link for it.
        let invoice = self
            .store
            .get_invoice_by_id(tenant_id, invoice_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;
        if invoice.consolidated_into_invoice_id.is_some() {
            return Err(Status::failed_precondition(
                "Cannot generate a payment link for an invoice merged into a consolidated parent",
            ));
        }

        let token = self
            .store
            .invoice_portal_token(tenant_id, invoice_id, delegated)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(GenerateInvoicePaymentTokenResponse { token }))
    }

    /// Test gateway only: the connector behind the transaction must be the mock, so a real
    /// provider's transaction can never be settled from here.
    #[tracing::instrument(skip_all)]
    async fn simulate_test_gateway_event(
        &self,
        request: Request<
            meteroid_grpc::meteroid::api::invoices::v1::SimulateTestGatewayEventRequest,
        >,
    ) -> Result<
        Response<meteroid_grpc::meteroid::api::invoices::v1::SimulateTestGatewayEventResponse>,
        Status,
    > {
        use meteroid_app::payment_webhooks::test_gateway::{
            self, TestGatewayError, TestGatewayEvent,
        };
        use meteroid_grpc::meteroid::api::invoices::v1::simulate_test_gateway_event_request::TestGatewayEvent as ProtoEvent;
        use meteroid_store::repositories::connectors::ConnectorsInterface;
        use meteroid_store::repositories::customer_connection::CustomerConnectionInterface;
        use meteroid_store::repositories::customer_payment_methods::CustomerPaymentMethodsInterface;
        use meteroid_store::repositories::payment_transactions::PaymentTransactionInterface;

        let tenant_id = request.tenant()?;
        let req = request.into_inner();
        let event = match ProtoEvent::try_from(req.event) {
            Ok(ProtoEvent::Succeeded) => TestGatewayEvent::Succeeded,
            Ok(ProtoEvent::Failed) => TestGatewayEvent::Failed,
            Ok(ProtoEvent::Refunded) => TestGatewayEvent::Refunded,
            Ok(ProtoEvent::ChargedBack) => TestGatewayEvent::ChargedBack,
            Err(_) => {
                return Err(InvoiceApiError::InvalidArgument(
                    "unknown test gateway event".to_string(),
                )
                .into());
            }
        };
        let transaction_id = PaymentTransactionId::from_proto(req.transaction_id)?;

        let tx = self
            .store
            .get_payment_tx_by_id(tenant_id, transaction_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;
        let payment_method_id = tx.payment_method_id.ok_or_else(|| {
            InvoiceApiError::InvalidArgument("this transaction has no payment method".to_string())
        })?;
        let method = self
            .store
            .get_payment_method_by_id(&tenant_id, &payment_method_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;
        let connection = self
            .store
            .get_connection_by_id(&tenant_id, &method.connection_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;
        let connector = self
            .store
            .get_connector_with_data(connection.connector_id, tenant_id)
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        test_gateway::simulate(&self.store, &self.services, &connector, &tx, event)
            .await
            .map_err(|report| match report.current_context() {
                TestGatewayError::NotTestGateway | TestGatewayError::InvalidState(..) => {
                    InvoiceApiError::InvalidArgument(report.current_context().to_string())
                }
                TestGatewayError::Dispatch => InvoiceApiError::StoreError(
                    "simulated test gateway event failed".to_string(),
                    Box::new(report.into_error()),
                ),
            })?;

        Ok(Response::new(
            meteroid_grpc::meteroid::api::invoices::v1::SimulateTestGatewayEventResponse {},
        ))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().invoice_id))]
    async fn add_manual_payment_transaction(
        &self,
        request: Request<
            meteroid_grpc::meteroid::api::invoices::v1::AddManualPaymentTransactionRequest,
        >,
    ) -> Result<
        Response<meteroid_grpc::meteroid::api::invoices::v1::AddManualPaymentTransactionResponse>,
        Status,
    > {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(req.invoice_id)?;
        let amount = rust_decimal::Decimal::from_proto_ref(&req.amount)?;
        let payment_date = manual_payment_date(req.payment_date)?;

        let transaction = self
            .services
            .add_manual_payment_transaction(
                actor,
                tenant_id,
                invoice_id,
                amount,
                payment_date,
                req.reference,
            )
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(
            meteroid_grpc::meteroid::api::invoices::v1::AddManualPaymentTransactionResponse {
                transaction_id: transaction.id.as_proto(),
                invoice_id: transaction
                    .invoice_id
                    .ok_or_else(|| {
                        Status::internal("Manual payment transaction missing invoice_id")
                    })?
                    .as_proto(),
                amount: rust_decimal::Decimal::from(transaction.amount).as_proto(),
                currency: transaction.currency,
                status: format!("{:?}", transaction.status),
                payment_date: transaction
                    .processed_at
                    .as_proto()
                    .unwrap_or_else(|| common_clock::now().naive_utc().as_proto()),
            },
        ))
    }

    #[tracing::instrument(skip_all)]
    async fn refund_transaction(
        &self,
        request: Request<meteroid_grpc::meteroid::api::invoices::v1::RefundTransactionRequest>,
    ) -> Result<
        Response<meteroid_grpc::meteroid::api::invoices::v1::RefundTransactionResponse>,
        Status,
    > {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let transaction_id = PaymentTransactionId::from_proto(req.transaction_id)?;
        let amount = self
            .parse_transaction_amount(tenant_id, transaction_id, &req.amount)
            .await?;

        let refund = self
            .services
            .refund_transaction(
                actor,
                tenant_id,
                RefundCommand {
                    parent_transaction_id: transaction_id,
                    amount,
                    credit_note_id: CreditNoteId::from_proto_opt(req.credit_note_id)?,
                    reason: req.reason,
                },
            )
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(
            meteroid_grpc::meteroid::api::invoices::v1::RefundTransactionResponse {
                transaction: Some(mapping::transactions::domain_to_server(refund)),
            },
        ))
    }

    #[tracing::instrument(skip_all)]
    async fn record_offline_refund(
        &self,
        request: Request<meteroid_grpc::meteroid::api::invoices::v1::RecordOfflineRefundRequest>,
    ) -> Result<
        Response<meteroid_grpc::meteroid::api::invoices::v1::RecordOfflineRefundResponse>,
        Status,
    > {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let transaction_id = PaymentTransactionId::from_proto(req.transaction_id)?;
        let amount = self
            .parse_transaction_amount(tenant_id, transaction_id, &req.amount)
            .await?;
        let refund_date = chrono::NaiveDateTime::from_proto_opt(req.refund_date)?
            .unwrap_or_else(|| common_clock::now().naive_utc());

        let refund = self
            .services
            .record_offline_refund(
                actor,
                tenant_id,
                OfflineRefundCommand {
                    parent_transaction_id: transaction_id,
                    amount,
                    credit_note_id: CreditNoteId::from_proto_opt(req.credit_note_id)?,
                    refund_date,
                    reference: req.reference,
                    reason: req.reason,
                },
            )
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(
            meteroid_grpc::meteroid::api::invoices::v1::RecordOfflineRefundResponse {
                transaction: Some(mapping::transactions::domain_to_server(refund)),
            },
        ))
    }

    #[tracing::instrument(skip_all)]
    async fn reverse_manual_payment(
        &self,
        request: Request<meteroid_grpc::meteroid::api::invoices::v1::ReverseManualPaymentRequest>,
    ) -> Result<
        Response<meteroid_grpc::meteroid::api::invoices::v1::ReverseManualPaymentResponse>,
        Status,
    > {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let kind = mapping::transactions::reversal_kind_server_to_domain(req.kind)
            .ok_or_else(|| InvoiceApiError::InvalidArgument("unknown reversal kind".to_string()))?;
        let reversed_at = chrono::NaiveDateTime::from_proto_opt(req.reversed_at)?
            .unwrap_or_else(|| common_clock::now().naive_utc());

        let reversed = self
            .services
            .reverse_manual_payment(
                actor,
                tenant_id,
                ReverseManualPaymentCommand {
                    transaction_id: PaymentTransactionId::from_proto(req.transaction_id)?,
                    kind,
                    reason: req.reason,
                    reversed_at,
                },
            )
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(
            meteroid_grpc::meteroid::api::invoices::v1::ReverseManualPaymentResponse {
                transaction: Some(mapping::transactions::domain_to_server(reversed)),
            },
        ))
    }

    #[tracing::instrument(skip_all, fields(invoice_id = %request.get_ref().invoice_id))]
    async fn mark_invoice_as_paid(
        &self,
        request: Request<meteroid_grpc::meteroid::api::invoices::v1::MarkInvoiceAsPaidRequest>,
    ) -> Result<
        Response<meteroid_grpc::meteroid::api::invoices::v1::MarkInvoiceAsPaidResponse>,
        Status,
    > {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let req = request.into_inner();

        let invoice_id = InvoiceId::from_proto(req.invoice_id)?;
        let total_amount = rust_decimal::Decimal::from_proto_ref(&req.total_amount)?;
        let payment_date = manual_payment_date(req.payment_date)?;

        let invoice = self
            .services
            .mark_invoice_as_paid(
                actor,
                tenant_id,
                invoice_id,
                total_amount,
                payment_date,
                req.reference,
            )
            .await
            .map_err(Into::<InvoiceApiError>::into)?;

        let proto_invoice = mapping::invoices::domain_invoice_with_transactions_to_server(
            invoice.invoice,
            invoice.transactions,
            self.jwt_secret.clone(),
        )
        .map_err(Into::<InvoiceApiError>::into)?;

        Ok(Response::new(
            meteroid_grpc::meteroid::api::invoices::v1::MarkInvoiceAsPaidResponse {
                invoice: Some(proto_invoice),
            },
        ))
    }
}

fn parse_as_minor(s: &String, currency: &meteroid_money::iso::Currency) -> Result<i64, Status> {
    let decimal = rust_decimal::Decimal::from_proto_ref(s)?;

    let money = meteroid_money::Money::from_decimal(decimal, currency);

    let minor_units = money
        .amount()
        .to_subunit_opt(currency.exponent as u8)
        .ok_or_else(|| {
            InvoiceApiError::InputError("Decimal to subunit conversion failed".to_string())
        })?;

    Ok(minor_units)
}

fn parse_as_minor_opt(
    str_ref: Option<&String>,
    currency: &meteroid_money::iso::Currency,
) -> Result<Option<i64>, Status> {
    str_ref
        .map(|str_val| parse_as_minor(str_val, currency))
        .transpose()
}

/// Converts proto sublines to domain. Does NOT compute `total` — callers must
/// recompute from quantity * unit_price using the invoice currency's precision
/// (the client-supplied `total` is ignored; backend is authoritative).
fn convert_sublines_from_proto(
    proto_sublines: &[ProtoSubLineItem],
) -> Result<Vec<meteroid_domain::invoice_lines::SubLineItem>, Status> {
    use meteroid_domain::invoice_lines::SubLineAttributes;

    proto_sublines
        .iter()
        .map(|sub| {
            let quantity_dec =
                rust_decimal::Decimal::from_proto_ref(&sub.quantity).map_err(|e| {
                    InvoiceApiError::InputError(format!("Invalid subline quantity: {}", e))
                })?;
            let unit_price_dec =
                rust_decimal::Decimal::from_proto_ref(&sub.unit_price).map_err(|e| {
                    InvoiceApiError::InputError(format!("Invalid subline unit price: {}", e))
                })?;

            let attributes = sub.subline_attributes.as_ref().and_then(|attr| {
                use meteroid_grpc::meteroid::api::invoices::v1::sub_line_item::SublineAttributes;
                match attr {
                    SublineAttributes::Tiered(t) => Some(SubLineAttributes::Tiered {
                        first_unit: t.first_unit,
                        last_unit: t.last_unit,
                        flat_cap: rust_decimal::Decimal::from_proto_opt(t.flat_cap.clone())
                            .ok()
                            .flatten(),
                        flat_fee: rust_decimal::Decimal::from_proto_opt(t.flat_fee.clone())
                            .ok()
                            .flatten(),
                    }),
                    SublineAttributes::Volume(v) => Some(SubLineAttributes::Volume {
                        first_unit: v.first_unit,
                        last_unit: v.last_unit,
                        flat_cap: rust_decimal::Decimal::from_proto_opt(v.flat_cap.clone())
                            .ok()
                            .flatten(),
                        flat_fee: rust_decimal::Decimal::from_proto_opt(v.flat_fee.clone())
                            .ok()
                            .flatten(),
                    }),
                    SublineAttributes::Matrix(m) => Some(SubLineAttributes::Matrix {
                        dimension1_key: m.dimension1_key.clone(),
                        dimension1_value: m.dimension1_value.clone(),
                        dimension2_key: m.dimension2_key.clone(),
                        dimension2_value: m.dimension2_value.clone(),
                    }),
                    SublineAttributes::Package(p) => {
                        let raw = rust_decimal::Decimal::from_proto_opt(Some(p.raw_usage.clone()))
                            .ok()
                            .flatten();
                        raw.map(|r| SubLineAttributes::Package { raw_usage: r })
                    }
                }
            });

            Ok(meteroid_domain::invoice_lines::SubLineItem {
                local_id: if sub.id.is_empty() {
                    LocalId::generate_for(IdType::Other)
                } else {
                    sub.id.clone()
                },
                name: sub.name.clone(),
                total: 0, // computed by caller using invoice currency precision
                quantity: quantity_dec,
                unit_price: unit_price_dec,
                attributes,
            })
        })
        .collect()
}

/// The proto's one-off invoice as the store writes it (`manual_invoice_new`): the store prices it.
async fn to_domain_invoice_new(
    tenant_id: TenantId,
    invoice_req: NewInvoice,
    services: &Services,
) -> Result<(InvoiceNew, InvoicingEntity), Status> {
    let customer_id = CustomerId::from_proto(invoice_req.customer_id.as_str())?;
    let invoice_date = NaiveDate::from_proto_ref(&invoice_req.invoice_date)?;
    let due_date = invoice_req
        .due_date
        .as_ref()
        .map(NaiveDate::from_proto_ref)
        .transpose()?;
    let currency = meteroid_money::iso::find(invoice_req.currency.as_str())
        .ok_or_else(|| InvoiceApiError::InputError("Invalid currency".to_string()))?;

    let discount = parse_as_minor_opt(invoice_req.discount.as_ref(), currency)?;

    let mut lines = vec![];
    for line in &invoice_req.line_items {
        // Optional quantity and unit_price (null for items with sublines).
        lines.push(ManualInvoiceLine {
            name: line.product.clone(),
            description: line.description.clone(),
            quantity: line
                .quantity
                .clone()
                .map(rust_decimal::Decimal::from_proto)
                .transpose()?,
            unit_price: line
                .unit_price
                .clone()
                .map(rust_decimal::Decimal::from_proto)
                .transpose()?,
            tax_rate: rust_decimal::Decimal::from_proto_ref(&line.tax_rate)?,
            start_date: NaiveDate::from_proto_ref(&line.start_date)?,
            end_date: NaiveDate::from_proto_ref(&line.end_date)?,
            // Their totals are recomputed by the store from quantity × unit_price.
            sub_lines: convert_sublines_from_proto(&line.sub_line_items)?,
        });
    }

    // Custom customer details if provided, otherwise the customer's.
    let customer_details = invoice_req
        .customer_details
        .map(|custom_details| {
            let billing_address = custom_details
                .billing_address
                .map(DomainAddressWrapper::try_from)
                .transpose()
                .map_err(|_| InvoiceApiError::InputError("Invalid address".to_string()))?
                .map(|w| w.0);
            Ok::<_, InvoiceApiError>(ManualInvoiceCustomer {
                name: custom_details.name,
                billing_address,
                vat_number: custom_details.vat_number,
                email: custom_details.email,
            })
        })
        .transpose()?;

    let invoice = ManualInvoice {
        customer_id,
        currency: invoice_req.currency,
        invoice_date,
        due_date,
        lines,
        discount,
        tax_inclusive: invoice_req.tax_inclusive,
        reference: invoice_req.reference,
        purchase_order: invoice_req.purchase_order,
        memo: invoice_req.memo,
        customer_details,
        annexes: mapping::invoices::server_annexes_to_domain(invoice_req.annexes)?,
        custom_properties: invoice_req
            .custom_properties
            .map(|s| serde_json::from_str::<serde_json::Value>(&s))
            .transpose()
            .map_err(|e| {
                InvoiceApiError::InputError(format!("Invalid custom_properties JSON: {e}"))
            })?
            .unwrap_or(serde_json::Value::Null),
    };
    let built = services
        .manual_invoice_new(tenant_id, invoice)
        .await
        .map_err(Into::<InvoiceApiError>::into)?;
    Ok(built)
}

fn to_update_invoice_params(req: UpdateInvoiceRequest) -> Result<UpdateInvoiceParams, Status> {
    let line_items = if let Some(line_items_wrapper) = req.line_items {
        let mut items = vec![];
        for line in line_items_wrapper.items {
            // Handle optional quantity and unit_price (can be None for items with sublines)
            let quantity = match &line.quantity {
                Some(q) if !q.is_empty() => Some(rust_decimal::Decimal::from_proto_ref(q)?),
                _ => None,
            };
            let unit_price = match &line.unit_price {
                Some(p) if !p.is_empty() => Some(rust_decimal::Decimal::from_proto_ref(p)?),
                _ => None,
            };
            let tax_rate = rust_decimal::Decimal::from_proto_ref(&line.tax_rate)?;
            let start_date = NaiveDate::from_proto_ref(&line.start_date)?;
            let end_date = NaiveDate::from_proto_ref(&line.end_date)?;

            let sub_lines = convert_sublines_from_proto(&line.sub_line_items)?;

            items.push(UpdateLineItemParams {
                id: line.id,
                name: line.name,
                start_date,
                end_date,
                quantity,
                unit_price,
                tax_rate,
                description: line.description,
                sub_lines,
            });
        }
        Some(items)
    } else {
        None
    };

    let discount = req.discount;

    let customer_details = req.customer_details.map(|cd| {
        if cd.refresh_from_customer {
            CustomerDetailsUpdate::RefreshFromCustomer
        } else {
            use crate::customers::mapping::customer::DomainAddressWrapper;
            CustomerDetailsUpdate::InlineEdit {
                name: cd.name,
                billing_address: cd
                    .billing_address
                    .and_then(|addr| DomainAddressWrapper::try_from(addr).ok().map(|w| w.0)),
                vat_number: cd.vat_number,
            }
        }
    });

    let invoicing_entity_id = req
        .invoicing_entity_id
        .as_ref()
        .map(common_domain::ids::InvoicingEntityId::from_proto)
        .transpose()?;

    let due_date = req
        .due_date
        .as_ref()
        .map(|d| NaiveDate::from_proto_ref(d).map(Some))
        .transpose()?;

    let custom_properties = req
        .custom_properties
        .as_ref()
        .map(|raw| {
            serde_json::from_str::<serde_json::Value>(raw).map_err(|e| {
                Status::invalid_argument(format!("Invalid custom_properties JSON: {e}"))
            })
        })
        .transpose()?;

    let annexes = req
        .annexes
        .map(|a| mapping::invoices::server_annexes_to_domain(a.items))
        .transpose()?;

    Ok(UpdateInvoiceParams {
        memo: req.memo.map(Some),
        reference: req.reference.map(Some),
        purchase_order: req.purchase_order.map(Some),
        due_date,
        line_items,
        discount,
        customer_details,
        invoicing_entity_id,
        annexes,
        custom_properties,
    })
}

/// A manual payment's date as the dashboard sends it, RFC 3339 with the operator's UTC offset, so
/// "today" is the operator's. Without an offset (an older dashboard) it is read as UTC; absent, now.
fn manual_payment_date(
    proto: Option<String>,
) -> Result<chrono::DateTime<chrono::FixedOffset>, Status> {
    let Some(value) = proto else {
        return Ok(common_clock::now().fixed_offset());
    };
    chrono::DateTime::parse_from_rfc3339(&value)
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(&value, "%Y-%m-%dT%H:%M:%S")
                .map(|naive| naive.and_utc().fixed_offset())
        })
        .map_err(|e| Status::invalid_argument(format!("Invalid payment date: {e}")))
}
