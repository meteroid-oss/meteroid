use super::{QuoteServiceComponents, mapping};
use crate::entitlements::mapping::entitlement_spec_from_proto;
use crate::quotes::error::QuoteApiError;
use common_domain::ids::QuoteDraftId;
use common_domain::ids::{BaseId, CouponId, CustomerId, PlanVersionId, QuoteId};
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_app::conversions::FromProtoOpt;
use meteroid_app::features::{
    QUOTE_MULTIPLE_SIGNERS_NOT_IN_PLAN, ensure_change_allowed, ensure_credit_pricing_allowed,
    gates, minimum_commitments_open, minimum_commitments_refused,
};
use meteroid_domain::customer_emails::EmailKind;
use meteroid_domain::quote_drafts::{
    QuoteDraftDeleteOutcome, QuoteDraftSave, QuoteDraftSaveOutcome,
};
use meteroid_domain::quotes::QuotePriceComponentNew;
use meteroid_domain::quotes::{QuoteAddOnNew, QuoteCouponNew, UnsavedQuote};
use meteroid_grpc::meteroid::api::quotes::v1::{
    CancelQuoteRequest, CancelQuoteResponse, ConvertQuoteToSubscriptionRequest,
    ConvertQuoteToSubscriptionResponse, CreateQuote, CreateQuoteRequest, CreateQuoteResponse,
    DuplicateQuoteRequest, DuplicateQuoteResponse, ExpireQuoteRequest, ExpireQuoteResponse,
    GenerateQuotePortalTokenRequest, GenerateQuotePortalTokenResponse, GetQuoteRequest,
    GetQuoteResponse, ListQuotesRequest, ListQuotesResponse, PreviewQuotePortalRequest,
    PreviewQuotePortalResponse, PreviewQuoteRequest, PreviewQuoteResponse,
    PreviewQuoteTotalsRequest, PreviewQuoteTotalsResponse, PublishQuoteRequest,
    PublishQuoteResponse, SendQuoteRequest, SendQuoteResponse, UpdateQuoteRequest,
    UpdateQuoteResponse, quotes_service_server::QuotesService,
};
use meteroid_grpc::meteroid::api::quotes::v1::{
    CountersignQuoteRequest, CountersignQuoteResponse, DeclineQuoteRequest, DeclineQuoteResponse,
    DeleteQuoteDraftRequest, DeleteQuoteDraftResponse, GetQuoteApprovalRequest,
    GetQuoteApprovalResponse, GetQuoteDraftRequest, GetQuoteDraftResponse, ListQuoteDraftsRequest,
    ListQuoteDraftsResponse, ListQuoteEvidenceRequest, ListQuoteEvidenceResponse,
    ListQuoteRevisionsRequest, ListQuoteRevisionsResponse, SaveQuoteDraftRequest,
    SaveQuoteDraftResponse,
};
use meteroid_grpc_mapping::utils::PaginationExt;
use meteroid_store::repositories::QuotesInterface;
use meteroid_store::repositories::bank_accounts::BankAccountsInterface;
use meteroid_store::repositories::customer_emails::CustomerEmailsInterface;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::quote_approvals::QuoteApprovalsInterface;
use meteroid_store::repositories::quote_drafts::QuoteDraftsInterface;
use meteroid_store::repositories::quote_signing::{QuoteSigningInterface, SignQuoteInput};
use meteroid_store::services::quote_lines::QuoteLinesAsked;
use tonic::{Request, Response, Status};

use crate::subscriptions::mapping::add_ons::create_subscription_add_ons_from_grpc;
use crate::subscriptions::mapping::price_components::create_subscription_components_from_grpc;

#[tonic::async_trait]
impl QuotesService for QuoteServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn create_quote(
        &self,
        request: Request<CreateQuoteRequest>,
    ) -> Result<Response<CreateQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let quote = inner
            .quote
            .ok_or_else(|| Status::invalid_argument("quote is required"))?;

        let quote_id = QuoteId::new();
        let mut prepared = self
            .prepare_quote(tenant_id, quote_id, quote, String::new())
            .await?;
        if let common_domain::actor::Actor::User { id } = &actor {
            prepared.quote_new.owner_id = Some(*id);
        }
        self.ensure_new_quote_allowed(
            organization_id,
            tenant_id,
            &prepared.quote_new,
            &prepared.components,
            &prepared.add_ons,
            prepared.minimum.is_some(),
            prepared.schedule.as_ref(),
        )
        .await?;
        self.ensure_contract_allowed(organization_id, tenant_id, &prepared.contract, None)
            .await?;
        ensure_credit_pricing_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            prepared.creates_credit_product,
        )
        .await?;

        let created_quote = self
            .store
            .insert_quote_with_contract(
                prepared.quote_new,
                prepared.components,
                prepared.add_ons,
                prepared.coupons,
                prepared.pending_addon_materializations,
                prepared.minimum,
                prepared.schedule,
                prepared.contract,
                actor,
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        self.after_quote_write(tenant_id, created_quote.id).await?;

        let detailed_quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, created_quote.id)
            .await
            .map_err(Into::<QuoteApiError>::into)
            .map(|q| mapping::quotes::detailed_quote_domain_to_proto(&q))?;

        Ok(Response::new(CreateQuoteResponse {
            quote: Some(detailed_quote),
            warnings: created_quote.warnings,
            metrics_not_attributed: created_quote
                .metrics_not_attributed
                .into_iter()
                .map(|m| m.code)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_quote(
        &self,
        request: Request<GetQuoteRequest>,
    ) -> Result<Response<GetQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let inner = request.into_inner();

        let quote_id = QuoteId::from_proto(&inner.id)?;

        let detailed_quote_domain = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        let email_settings = self
            .store
            .get_email_settings(tenant_id, detailed_quote_domain.invoicing_entity.id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        let mut detailed_quote =
            mapping::quotes::detailed_quote_domain_to_proto(&detailed_quote_domain);
        detailed_quote.quote_email_enabled = Some(email_settings.is_enabled(EmailKind::QuoteReady));
        if detailed_quote_domain.quote.signature_level
            == meteroid_domain::enums::QuoteSignatureLevelEnum::Verified
        {
            // The rule the portal applies when a signer asks for a code.
            let signers: Vec<String> = detailed_quote_domain
                .quote
                .recipients
                .iter()
                .map(|r| r.email.clone())
                .chain(
                    detailed_quote_domain
                        .quote
                        .countersigners
                        .iter()
                        .filter(|c| !c.automatic)
                        .map(|c| c.email.clone()),
                )
                .collect();
            detailed_quote.signature_codes_unavailable = self
                .store
                .signature_code_channels(tenant_id, &signers)
                .await
                .map_err(Into::<QuoteApiError>::into)?
                .contains(&meteroid_domain::quote_signing::SignatureCodeChannel::Unavailable);
        }
        // Display-only: the quote still loads when its totals cannot be computed.
        detailed_quote.totals = match self
            .services
            .quote_totals(tenant_id, &detailed_quote_domain)
            .await
        {
            Ok(totals) => Some(mapping::quotes::totals_to_proto(&totals)),
            Err(error) => {
                log::warn!("no totals for quote {quote_id:?}: {error:?}");
                None
            }
        };
        if self.gate_open(organization_id, tenant_id, gates::CPQ).await {
            let engagement = self
                .store
                .list_quote_recipient_engagement(tenant_id, quote_id)
                .await
                .map_err(Into::<QuoteApiError>::into)?;
            let sessions = self
                .store
                .list_quote_view_sessions(tenant_id, quote_id)
                .await
                .map_err(Into::<QuoteApiError>::into)?;
            detailed_quote.engagement =
                Some(mapping::quotes::engagement_to_proto(&engagement, &sessions));
        }
        detailed_quote.pdf_url = self
            .quote_documents
            .pdf_url(tenant_id, &detailed_quote_domain.quote)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        if let Some(quote) = detailed_quote.quote.as_mut() {
            super::link_attachments(
                self.quote_documents.as_ref(),
                tenant_id,
                detailed_quote_domain.quote.id,
                quote,
            )?;
        }

        Ok(Response::new(GetQuoteResponse {
            quote: Some(detailed_quote),
        }))
    }

    #[tracing::instrument(skip_all, fields(customer_id = request.get_ref().customer_id.as_deref()))]
    async fn list_quotes(
        &self,
        request: Request<ListQuotesRequest>,
    ) -> Result<Response<ListQuotesResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();

        let customer_id = CustomerId::from_proto_opt(inner.customer_id)?;
        let pagination_req = inner.pagination.into_domain();

        let status = mapping::quotes::status_server_to_domain(inner.status);

        let quotes = self
            .store
            .list_quotes(
                tenant_id,
                customer_id,
                status,
                inner.search,
                meteroid_grpc_mapping::filters::map_filters(inner.filters)?,
                inner.order_by,
                pagination_req,
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        let proto_quotes = quotes
            .items
            .into_iter()
            .map(|quote_with_customer| {
                mapping::quotes::quote_to_proto(
                    &quote_with_customer.quote,
                    Some(quote_with_customer.customer.name),
                    false,
                )
            })
            .collect();

        Ok(Response::new(ListQuotesResponse {
            quotes: proto_quotes,
            pagination_meta: inner
                .pagination
                .into_response(quotes.total_pages, quotes.total_results),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn send_quote(
        &self,
        request: Request<SendQuoteRequest>,
    ) -> Result<Response<SendQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let quote_id = QuoteId::from_proto(&inner.id)?;

        self.ensure_publishable(tenant_id, quote_id).await?;
        // Send the quote (publishes if draft, queues email)
        let _updated_quote = self
            .store
            .send_quote(
                actor.clone(),
                quote_id,
                tenant_id,
                inner.recipient_email.filter(|e| !e.trim().is_empty()),
                inner.message,
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        self.after_publish(tenant_id, organization_id, quote_id, &actor)
            .await?;

        Ok(Response::new(SendQuoteResponse {
            success: true,
            message: Some("Quote sent successfully".to_string()),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn preview_quote_html(
        &self,
        _request: Request<PreviewQuoteRequest>,
    ) -> Result<Response<PreviewQuoteResponse>, Status> {
        Err(Status::unimplemented(
            "A quote's HTML preview is not available: read it with GetQuote",
        ))
    }

    #[tracing::instrument(skip_all)]
    async fn expire_quote(
        &self,
        request: Request<ExpireQuoteRequest>,
    ) -> Result<Response<ExpireQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let quote_id = QuoteId::from_proto(&request.into_inner().id)?;
        self.store
            .expire_quote(actor, quote_id, tenant_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        let quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(ExpireQuoteResponse {
            quote: Some(mapping::quotes::detailed_quote_domain_to_proto(&quote)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn cancel_quote(
        &self,
        request: Request<CancelQuoteRequest>,
    ) -> Result<Response<CancelQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let quote_id = QuoteId::from_proto(&inner.id)?;

        // Cancel the quote
        let updated_quote = self
            .store
            .cancel_quote(actor, quote_id, tenant_id, inner.reason)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        // Cancelled already: the deal is synced again by the next change.
        if let Err(error) = self.store.sync_quote_to_hubspot(tenant_id, quote_id).await {
            log::error!("cancelled quote {quote_id:?} not synced to HubSpot: {error:?}");
        }

        // Get the detailed quote for the response
        let detailed_quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, updated_quote.id)
            .await
            .map_err(Into::<QuoteApiError>::into)
            .map(|q| mapping::quotes::detailed_quote_domain_to_proto(&q))?;

        Ok(Response::new(CancelQuoteResponse {
            quote: Some(detailed_quote),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn duplicate_quote(
        &self,
        request: Request<DuplicateQuoteRequest>,
    ) -> Result<Response<DuplicateQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();
        let source_id = QuoteId::from_proto(&inner.id)?;
        let customer_id = inner
            .new_customer_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .map(CustomerId::from_proto)
            .transpose()?;
        let source = self
            .store
            .get_detailed_quote_by_id(tenant_id, source_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        let owner_id = match &actor {
            common_domain::actor::Actor::User { id } => Some(*id),
            _ => None,
        };
        let copy = source.copy_as(QuoteId::new(), customer_id, owner_id);
        self.ensure_new_quote_allowed(
            organization_id,
            tenant_id,
            &copy.quote,
            &copy.components,
            &copy.add_ons,
            copy.minimum.is_some(),
            Some(&copy.schedule),
        )
        .await?;
        let (mut contract, mut warnings) = self
            .services
            .copied_quote_contract(
                tenant_id,
                &source,
                &copy.quote.currency,
                copy.quote.billing_start_date,
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        // A copy keeps what the plan still allows, the rest named rather than refused.
        if contract.milestones.as_ref().is_some_and(|m| !m.is_empty())
            && !self
                .gate_open(organization_id, tenant_id, gates::CONTRACT_TERMS_FULL)
                .await
        {
            contract.milestones = Some(vec![]);
            warnings.push("Payment schedule not copied: not available for your plan".to_string());
        }
        if contract
            .volume_agreement
            .is_some_and(|agreement| agreement.is_some())
            && !self
                .gate_open(organization_id, tenant_id, gates::VOLUME_AGREEMENTS)
                .await
        {
            contract.volume_agreement = Some(None);
            warnings.push("Volume agreement not copied: not available for your plan".to_string());
        }
        let created = self
            .store
            .insert_quote_with_contract(
                copy.quote,
                copy.components,
                copy.add_ons,
                copy.coupons,
                vec![],
                copy.minimum,
                Some(copy.schedule),
                contract,
                actor,
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        self.after_quote_write(tenant_id, created.id).await?;
        let quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, created.id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(DuplicateQuoteResponse {
            quote: Some(mapping::quotes::detailed_quote_domain_to_proto(&quote)),
            warnings,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn update_quote(
        &self,
        request: Request<UpdateQuoteRequest>,
    ) -> Result<Response<UpdateQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let quote_id = QuoteId::from_proto(&inner.id)?;
        let quote = inner
            .quote
            .ok_or_else(|| Status::invalid_argument("quote is required"))?;
        let expected_updated_at = inner
            .expected_updated_at
            .map(|at| {
                (!at.is_empty())
                    .then(|| {
                        <chrono::NaiveDateTime as meteroid_app::conversions::ProtoConv<
                                String,
                            >>::from_proto_ref(&at)
                    })
                    .transpose()
            })
            .transpose()?;

        let existing = self
            .store
            .get_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        if !matches!(
            existing.status,
            meteroid_domain::enums::QuoteStatusEnum::Draft
                | meteroid_domain::enums::QuoteStatusEnum::Pending
        ) {
            return Err(Status::failed_precondition(
                "Only draft or pending quotes can be edited",
            ));
        }

        let prepared = self
            .prepare_quote(tenant_id, quote_id, quote, existing.quote_number.clone())
            .await?;
        let stored = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        let mut prepared = prepared;
        prepared.quote_new.owner_id = existing.owner_id;
        ensure_quote_offer_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            prepared.quote_new.offer,
            stored.offer.as_ref().map(|offer| offer.ask),
        )
        .await?;
        super::v2::ensure_v2_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            &prepared.quote_new,
            &prepared.components,
            &prepared.add_ons,
            Some(&stored),
        )
        .await?;
        let revisions = self.gate_open(organization_id, tenant_id, gates::CPQ).await;
        if let Some((amount_subunit, scope)) = &prepared.minimum
            && !minimum_commitments_open(self.feature_resolver.as_ref(), organization_id, tenant_id)
                .await
        {
            let kept = self
                .store
                .get_quote_minimum(tenant_id, quote_id)
                .await
                .map_err(Into::<QuoteApiError>::into)?
                .is_some_and(|stored| {
                    stored.amount_subunit == *amount_subunit && stored.create_scope().same_as(scope)
                });
            if !kept {
                return Err(minimum_commitments_refused());
            }
        }
        self.ensure_signers_allowed(
            organization_id,
            tenant_id,
            prepared.quote_new.recipients.len(),
            existing.recipients.len(),
        )
        .await?;
        meteroid_app::features::ensure_schedule_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            prepared.schedule.as_ref(),
            &stored.phases,
        )
        .await?;
        self.ensure_contract_allowed(
            organization_id,
            tenant_id,
            &prepared.contract,
            Some(&stored),
        )
        .await?;
        ensure_credit_pricing_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            prepared.creates_credit_product,
        )
        .await?;

        let replaced = self
            .store
            .replace_quote_with_contract(
                prepared.quote_new,
                prepared.components,
                prepared.add_ons,
                prepared.coupons,
                prepared.pending_addon_materializations,
                prepared.minimum,
                prepared.schedule,
                prepared.contract,
                actor.clone(),
                revisions,
                expected_updated_at,
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        // A revision held for approval is recorded when it is published.
        if revisions && replaced.status == meteroid_domain::enums::QuoteStatusEnum::Pending {
            self.services
                .refresh_quote_contract_value(tenant_id, quote_id)
                .await
                .map_err(Into::<QuoteApiError>::into)?;
            self.store
                .record_quote_revision(
                    tenant_id,
                    quote_id,
                    Some(meteroid_store::services::quote_lines::actor_label(&actor)),
                )
                .await
                .map_err(Into::<QuoteApiError>::into)?;
        }
        self.after_quote_write(tenant_id, quote_id).await?;

        let detailed_quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)
            .map(|q| mapping::quotes::detailed_quote_domain_to_proto(&q))?;

        Ok(Response::new(UpdateQuoteResponse {
            quote: Some(detailed_quote),
            warnings: replaced.warnings,
            metrics_not_attributed: replaced
                .metrics_not_attributed
                .into_iter()
                .map(|m| m.code)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn preview_quote_portal(
        &self,
        request: Request<PreviewQuotePortalRequest>,
    ) -> Result<Response<PreviewQuotePortalResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();
        let quote_id = QuoteId::from_proto(&inner.quote_id)?;

        let detailed = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        let quote = &detailed.quote;
        let viewer_email = match inner.recipient_email.as_deref().map(str::trim) {
            None | Some("") => quote
                .recipients
                .first()
                .map(|r| r.email.clone())
                .ok_or_else(|| Status::invalid_argument("The quote has no recipient"))?,
            Some(requested) => quote
                .recipients
                .iter()
                .map(|r| &r.email)
                .chain(
                    quote
                        .countersigners
                        .iter()
                        .filter(|c| !c.automatic)
                        .map(|c| &c.email),
                )
                .find(|email| email.trim().eq_ignore_ascii_case(requested))
                .cloned()
                .ok_or_else(|| {
                    Status::invalid_argument("Recipient not found in quote recipients")
                })?,
        };

        let details = crate::portal::quotes::quote_portal_details(
            &self.store,
            &self.services,
            &self.links,
            self.quote_documents.as_ref(),
            self.feature_resolver.as_ref(),
            tenant_id,
            detailed,
            viewer_email,
        )
        .await?;
        Ok(Response::new(PreviewQuotePortalResponse {
            quote: Some(details),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn preview_quote_totals(
        &self,
        request: Request<PreviewQuoteTotalsRequest>,
    ) -> Result<Response<PreviewQuoteTotalsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let request = request.into_inner();
        let quote_id = match request.quote_id.as_deref() {
            Some(id) => QuoteId::from_proto(id)?,
            None => QuoteId::new(),
        };
        let quote = request
            .quote
            .ok_or_else(|| Status::invalid_argument("quote is required"))?;

        // Prepared like a create, so the totals match what saving it would store.
        let prepared = self
            .prepare_quote(tenant_id, quote_id, quote, String::new())
            .await?;
        let (totals, valued) = self
            .services
            .unsaved_quote_totals(
                tenant_id,
                UnsavedQuote {
                    quote: prepared.quote_new,
                    components: prepared.components,
                    add_ons: prepared.add_ons,
                    coupons: prepared.coupons,
                    minimum: prepared.minimum,
                    schedule: prepared.schedule,
                    milestones: prepared.contract.milestones,
                },
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        Ok(Response::new(PreviewQuoteTotalsResponse {
            totals: Some(mapping::quotes::totals_to_proto(&totals)),
            price_schedule: mapping::quotes::price_schedule_to_proto(&valued),
            coupon_terms: valued
                .coupon_terms()
                .iter()
                .map(mapping::quotes::coupon_terms_to_proto)
                .collect(),
            offer: valued
                .offer
                .as_ref()
                .and_then(|offer| offer.document.as_ref())
                .map(mapping::quotes::coupon_offer_to_proto),
            components: valued
                .components
                .iter()
                .map(|c| mapping::quotes::quote_component_to_proto(c, &valued.quote.currency))
                .collect(),
            add_ons: valued
                .add_ons
                .iter()
                .map(mapping::quotes::quote_add_on_to_proto)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn generate_quote_portal_token(
        &self,
        request: Request<GenerateQuotePortalTokenRequest>,
    ) -> Result<Response<GenerateQuotePortalTokenResponse>, Status> {
        let tenant_id = request.tenant()?;
        let delegated = request.delegated();
        let inner = request.into_inner();

        let quote_id = QuoteId::from_proto(&inner.quote_id)?;

        // Verify the quote exists and the recipient is valid
        let quote = self
            .store
            .get_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        // The token carries the email as stored on the quote, so every link of a person shares
        // its signing codes and evidence whatever case was typed.
        let requested = inner.recipient_email.trim();
        let recipient_email = quote
            .recipients
            .iter()
            .map(|r| &r.email)
            .chain(
                quote
                    .countersigners
                    .iter()
                    .filter(|c| !c.automatic)
                    .map(|c| &c.email),
            )
            .find(|email| email.trim().eq_ignore_ascii_case(requested))
            .cloned()
            .ok_or_else(|| Status::invalid_argument("Recipient not found in quote recipients"))?;

        let token = self
            .store
            .quote_portal_token(tenant_id, quote_id, recipient_email, delegated)
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        Ok(Response::new(GenerateQuotePortalTokenResponse { token }))
    }

    #[tracing::instrument(skip_all)]
    async fn publish_quote(
        &self,
        request: Request<PublishQuoteRequest>,
    ) -> Result<Response<PublishQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let quote_id = QuoteId::from_proto(&inner.id)?;

        self.ensure_publishable(tenant_id, quote_id).await?;
        let updated_quote = self
            .store
            .publish_quote(actor.clone(), quote_id, tenant_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        self.after_publish(tenant_id, organization_id, quote_id, &actor)
            .await?;

        let detailed_quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, updated_quote.id)
            .await
            .map_err(Into::<QuoteApiError>::into)
            .map(|q| mapping::quotes::detailed_quote_domain_to_proto(&q))?;

        Ok(Response::new(PublishQuoteResponse {
            quote: Some(detailed_quote),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn convert_quote_to_subscription(
        &self,
        request: Request<ConvertQuoteToSubscriptionRequest>,
    ) -> Result<Response<ConvertQuoteToSubscriptionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor_typed = request.actor_typed()?;
        let inner = request.into_inner();

        let quote_id = QuoteId::from_proto(&inner.quote_id)?;

        // Convert the quote to a subscription
        let result = self
            .services
            .convert_quote_to_subscription(actor_typed, tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        // Get the updated quote
        let updated_quote = self
            .store
            .get_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        // Map the subscription to proto
        let subscription = crate::subscriptions::mapping::subscriptions::created_domain_to_proto(
            result.subscription,
        )?;

        Ok(Response::new(ConvertQuoteToSubscriptionResponse {
            quote: Some(mapping::quotes::quote_to_proto(&updated_quote, None, false)),
            subscription: Some(subscription),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn save_quote_draft(
        &self,
        request: Request<SaveQuoteDraftRequest>,
    ) -> Result<Response<SaveQuoteDraftResponse>, Status> {
        let tenant_id = request.tenant()?;
        let user_id = editor(&request.actor_typed()?)?;
        let inner = request.into_inner();
        let payload: serde_json::Value = serde_json::from_str(&inner.payload)
            .map_err(|e| Status::invalid_argument(format!("Invalid draft payload: {e}")))?;

        let outcome = self
            .store
            .save_quote_draft(
                tenant_id,
                user_id,
                QuoteDraftSave {
                    id: inner
                        .id
                        .as_deref()
                        .map(QuoteDraftId::from_proto)
                        .transpose()?,
                    quote_id: inner
                        .quote_id
                        .as_deref()
                        .map(QuoteId::from_proto)
                        .transpose()?,
                    customer_id: inner
                        .customer_id
                        .as_deref()
                        .map(CustomerId::from_proto)
                        .transpose()?,
                    expected_version: inner.expected_version,
                    label: inner.label.filter(|l| !l.trim().is_empty()),
                    payload,
                    payload_version: inner.payload_version,
                },
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        let (draft, conflict) = match outcome {
            QuoteDraftSaveOutcome::Saved(d) => (d, false),
            QuoteDraftSaveOutcome::Conflict(d) => (d, true),
        };
        Ok(Response::new(SaveQuoteDraftResponse {
            draft: Some(mapping::quotes::draft_to_proto(&draft)),
            conflict,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_quote_draft(
        &self,
        request: Request<GetQuoteDraftRequest>,
    ) -> Result<Response<GetQuoteDraftResponse>, Status> {
        use meteroid_grpc::meteroid::api::quotes::v1::get_quote_draft_request::Target;

        let tenant_id = request.tenant()?;
        let draft = match request.into_inner().target {
            Some(Target::Id(id)) => {
                self.store
                    .get_quote_draft(tenant_id, QuoteDraftId::from_proto(&id)?)
                    .await
            }
            Some(Target::QuoteId(id)) => {
                self.store
                    .get_quote_draft_by_quote(tenant_id, QuoteId::from_proto(&id)?)
                    .await
            }
            Some(Target::CustomerId(id)) => {
                self.store
                    .get_quote_draft_by_customer(tenant_id, CustomerId::from_proto(&id)?)
                    .await
            }
            None => {
                return Err(Status::invalid_argument(
                    "id, quote_id or customer_id is required",
                ));
            }
        }
        .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(GetQuoteDraftResponse {
            draft: draft.as_ref().map(mapping::quotes::draft_to_proto),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn list_quote_drafts(
        &self,
        request: Request<ListQuoteDraftsRequest>,
    ) -> Result<Response<ListQuoteDraftsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();
        let pagination = inner.pagination;
        let search = inner.search.filter(|s| !s.trim().is_empty());
        let drafts = self
            .store
            .list_unsaved_quote_drafts(tenant_id, search, pagination.into_domain())
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(ListQuoteDraftsResponse {
            drafts: drafts
                .items
                .iter()
                .map(mapping::quotes::draft_summary_to_proto)
                .collect(),
            pagination_meta: pagination.into_response(drafts.total_pages, drafts.total_results),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn delete_quote_draft(
        &self,
        request: Request<DeleteQuoteDraftRequest>,
    ) -> Result<Response<DeleteQuoteDraftResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();
        let id = QuoteDraftId::from_proto(&inner.id)?;
        let outcome = self
            .store
            .delete_quote_draft(tenant_id, id, inner.expected_version)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(DeleteQuoteDraftResponse {
            changed: outcome == QuoteDraftDeleteOutcome::Changed,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn list_quote_revisions(
        &self,
        request: Request<ListQuoteRevisionsRequest>,
    ) -> Result<Response<ListQuoteRevisionsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let quote_id = QuoteId::from_proto(&request.into_inner().quote_id)?;
        let revisions = self
            .store
            .list_quote_revisions(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(ListQuoteRevisionsResponse {
            revisions: revisions
                .iter()
                .map(mapping::quotes::revision_to_proto)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn list_quote_evidence(
        &self,
        request: Request<ListQuoteEvidenceRequest>,
    ) -> Result<Response<ListQuoteEvidenceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let quote_id = QuoteId::from_proto(&request.into_inner().quote_id)?;
        let events = self
            .store
            .list_quote_evidence(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(ListQuoteEvidenceResponse {
            chain_intact: meteroid_domain::quote_signing::evidence_chain_intact(&events),
            events: events
                .iter()
                .map(mapping::quotes::evidence_to_proto)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_quote_approval(
        &self,
        request: Request<GetQuoteApprovalRequest>,
    ) -> Result<Response<GetQuoteApprovalResponse>, Status> {
        let tenant_id = request.tenant()?;
        let quote_id = QuoteId::from_proto(&request.into_inner().quote_id)?;
        let (quote, requirement) = self
            .store
            .quote_approval_requirement(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(GetQuoteApprovalResponse {
            satisfied: requirement.is_satisfied(quote.document_hash.as_deref()),
            matched_rules: requirement
                .matched_rules
                .iter()
                .map(mapping::quotes::approval_rule_to_proto)
                .collect(),
            latest: requirement
                .latest
                .as_ref()
                .map(mapping::quotes::approval_to_proto),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn countersign_quote(
        &self,
        request: Request<CountersignQuoteRequest>,
    ) -> Result<Response<CountersignQuoteResponse>, Status> {
        use meteroid_store::repositories::users::UserInterface;

        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let user_id = editor(&actor)?;
        let origin = crate::portal::quotes::origin_of(&request);
        let inner = request.into_inner();
        let quote_id = QuoteId::from_proto(&inner.quote_id)?;

        let user = self
            .store
            .find_user_by_id_and_tenant(user_id, tenant_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        let quote = self
            .store
            .get_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        let countersigner = quote
            .countersigners
            .iter()
            .find(|c| !c.automatic && c.email.eq_ignore_ascii_case(&user.email))
            .ok_or_else(|| {
                Status::permission_denied("You are not a countersigner of this quote")
            })?;

        let outcome = self
            .store
            .sign_quote(
                tenant_id,
                SignQuoteInput {
                    quote_id,
                    role: meteroid_domain::enums::QuoteSignerRoleEnum::Countersigner,
                    signed_by_name: countersigner.name.clone(),
                    signed_by_email: countersigner.email.clone(),
                    signed_by_title: inner
                        .title
                        .filter(|t| !t.trim().is_empty())
                        .or_else(|| countersigner.title.clone()),
                    signature_data: inner.signature_data.filter(|d| !d.is_empty()),
                    signature_method: "countersignature".to_string(),
                    document_hash: Some(inner.document_hash),
                    consent_text: inner.consent_text,
                    authenticated: true,
                    origin,
                    actor,
                },
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        // Accepted, it is valued from the day it starts on.
        if outcome.accepted
            && let Err(error) = self
                .services
                .refresh_quote_contract_value(tenant_id, quote_id)
                .await
        {
            log::warn!("quote {quote_id:?} accepted, not revalued: {error:?}");
        }
        self.store
            .sync_quote_to_hubspot(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        let detailed = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(CountersignQuoteResponse {
            quote: Some(mapping::quotes::detailed_quote_domain_to_proto(&detailed)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn decline_quote(
        &self,
        request: Request<DeclineQuoteRequest>,
    ) -> Result<Response<DeclineQuoteResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();
        let quote_id = QuoteId::from_proto(&inner.id)?;

        let quote = self
            .store
            .get_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        if quote.status != meteroid_domain::enums::QuoteStatusEnum::Pending {
            return Err(Status::failed_precondition(
                "Only pending quotes can be declined",
            ));
        }
        self.store
            .decline_quote(
                actor,
                quote_id,
                tenant_id,
                inner.reason.filter(|r| !r.trim().is_empty()),
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        self.store
            .sync_quote_to_hubspot(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        let detailed = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        Ok(Response::new(DeclineQuoteResponse {
            quote: Some(mapping::quotes::detailed_quote_domain_to_proto(&detailed)),
        }))
    }
}

/// Accepts RFC 3339 timestamps as well as the plain `yyyy-MM-dd` dates sent by the date pickers.
/// A catalog offer named on a quote is Enterprise; keeping the one it states is not (R-187).
async fn ensure_quote_offer_allowed(
    resolver: &dyn meteroid_app::features::Entitlements,
    organization_id: common_domain::ids::OrganizationId,
    tenant_id: common_domain::ids::TenantId,
    asked: Option<meteroid_domain::quotes::QuoteOfferAsk>,
    stored: Option<meteroid_domain::quotes::QuoteOfferAsk>,
) -> Result<(), Status> {
    use meteroid_domain::quotes::QuoteOfferAsk;
    let changes = matches!(asked, Some(QuoteOfferAsk::Offer(_))) && asked != stored;
    crate::offers::ensure_offers_allowed(resolver, organization_id, tenant_id, changes).await
}

fn parse_quote_datetime(s: &str) -> Option<chrono::NaiveDateTime> {
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.naive_utc())
        .ok()
        .or_else(|| {
            chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        })
}

/// Drafts and countersignatures belong to a signed-in member, not an API token.
fn editor(actor: &common_domain::actor::Actor) -> Result<common_domain::ids::UserId, Status> {
    match actor {
        common_domain::actor::Actor::User { id } => Ok(*id),
        _ => Err(Status::permission_denied(
            "Only a signed-in member can do this",
        )),
    }
}

impl QuoteServiceComponents {
    async fn gate_open(
        &self,
        organization_id: common_domain::ids::OrganizationId,
        tenant_id: common_domain::ids::TenantId,
        code: meteroid_app::features::FeatureCode,
    ) -> bool {
        meteroid_app::features::tenant_gate_open(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            code,
        )
        .await
    }

    async fn resolve_attachments(
        &self,
        tenant_id: common_domain::ids::TenantId,
        ids: Vec<String>,
    ) -> Result<Vec<meteroid_domain::quotes::QuoteAttachment>, Status> {
        let ids = ids
            .iter()
            .map(common_domain::ids::QuoteAttachmentId::from_proto)
            .collect::<Result<Vec<_>, _>>()?;
        self.quote_documents
            .resolve_attachments(tenant_id, &ids)
            .await
            .map_err(|e| Into::<QuoteApiError>::into(e).into())
    }

    /// Recomputes what the edit changed: the document hash, the largest discount, the
    /// approval status, and the linked deal.
    async fn after_quote_write(
        &self,
        tenant_id: common_domain::ids::TenantId,
        quote_id: QuoteId,
    ) -> Result<(), Status> {
        self.services
            .after_quote_write(tenant_id, quote_id)
            .await
            .map_err(|e| Into::<QuoteApiError>::into(e).into())
    }

    async fn after_publish(
        &self,
        tenant_id: common_domain::ids::TenantId,
        organization_id: common_domain::ids::OrganizationId,
        quote_id: QuoteId,
        actor: &common_domain::actor::Actor,
    ) -> Result<(), Status> {
        let revisions = self.gate_open(organization_id, tenant_id, gates::CPQ).await;
        self.services
            .after_quote_publish(tenant_id, quote_id, revisions, actor)
            .await
            .map_err(|e| Into::<QuoteApiError>::into(e).into())
    }

    /// Publishing a quote needs the volume agreement it names to take its subscription, and, when
    /// it matches an approval rule, an approval of its current content.
    async fn ensure_publishable(
        &self,
        tenant_id: common_domain::ids::TenantId,
        quote_id: QuoteId,
    ) -> Result<(), Status> {
        self.services
            .check_quote_volume_agreement(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        match self
            .services
            .quote_unapproved_rules(tenant_id, quote_id)
            .await
            .map_err(Into::<QuoteApiError>::into)?
        {
            None => Ok(()),
            Some(rules) => Err(Status::failed_precondition(format!(
                "This quote needs an approval before it is published ({rules})"
            ))),
        }
    }

    async fn ensure_signers_allowed(
        &self,
        organization_id: common_domain::ids::OrganizationId,
        tenant_id: common_domain::ids::TenantId,
        signers: usize,
        stored: usize,
    ) -> Result<(), Status> {
        ensure_change_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            gates::CPQ,
            signers > stored.max(1),
            QUOTE_MULTIPLE_SIGNERS_NOT_IN_PLAN,
        )
        .await
    }
}

struct PreparedQuote {
    quote_new: meteroid_domain::quotes::QuoteNew,
    components: Vec<QuotePriceComponentNew>,
    add_ons: Vec<QuoteAddOnNew>,
    coupons: Vec<QuoteCouponNew>,
    pending_addon_materializations: Vec<meteroid_store::services::PendingMaterialization>,
    minimum: Option<(i64, meteroid_domain::plan_minimums::CreateMinimumScope)>,
    schedule: Option<meteroid_domain::quotes::QuoteSchedule>,
    contract: meteroid_domain::quotes::QuoteContractParts,
    creates_credit_product: bool,
}

impl QuoteServiceComponents {
    async fn prepare_quote(
        &self,
        tenant_id: common_domain::ids::TenantId,
        quote_id: QuoteId,
        mut quote: CreateQuote,
        default_quote_number: String,
    ) -> Result<PreparedQuote, Status> {
        let attachments = self
            .resolve_attachments(tenant_id, std::mem::take(&mut quote.attachments))
            .await?;
        let line_details = std::mem::take(&mut quote.line_details);
        let display_options =
            mapping::quotes::display_options_to_domain(quote.display_options.take());
        let sections = std::mem::take(&mut quote.sections)
            .into_iter()
            .map(mapping::quotes::section_to_domain)
            .collect();
        let countersigners = std::mem::take(&mut quote.countersigners)
            .into_iter()
            .map(mapping::quotes::countersigner_to_domain)
            .collect();
        let signature_level = mapping::quotes::signature_level_to_domain(quote.signature_level());
        let hubspot_deal_id = quote
            .hubspot_deal_id
            .take()
            .map(|d| super::v2::parse_hubspot_deal_id(&d))
            .transpose()?
            .flatten();
        let template_id = quote
            .template_id
            .take()
            .filter(|t| !t.is_empty())
            .map(|t| common_domain::ids::QuoteTemplateId::from_proto(&t))
            .transpose()?;
        let schedule = quote
            .schedule
            .take()
            .map(|schedule| {
                Ok::<_, Status>(meteroid_domain::quotes::QuoteSchedule {
                    phases: schedule
                        .phases
                        .into_iter()
                        .map(meteroid_grpc_mapping::subscriptionphases::template_from_proto)
                        .collect::<Result<_, _>>()?,
                    term: schedule
                        .term
                        .map(meteroid_grpc_mapping::subscriptionphases::quote_term_from_proto)
                        .transpose()?,
                })
            })
            .transpose()?;
        let contract = meteroid_domain::quotes::QuoteContractParts {
            milestones: quote
                .payment_schedule
                .take()
                .map(|schedule| {
                    schedule
                        .milestones
                        .into_iter()
                        .map(meteroid_grpc_mapping::subscriptionphases::milestone_from_proto)
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?,
            volume_agreement: quote
                .volume_agreement
                .take()
                .map(|choice| {
                    choice
                        .agreement_id
                        .filter(|id| !id.is_empty())
                        .map(|id| common_domain::ids::VolumeAgreementId::from_proto(&id))
                        .transpose()
                })
                .transpose()?,
            // The editor states no purchase order: the stored one is kept.
            purchase_order: None,
        };
        let consent_text = quote.consent_text.take().filter(|c| !c.trim().is_empty());
        let customer_actions = quote.customer_actions.take();
        let customer_id = CustomerId::from_proto(&quote.customer_id)?;
        let plan_version_id = PlanVersionId::from_proto(&quote.plan_version_id)?;
        let asked_option = crate::plans::mapping::plans::option_ref_from_proto(quote.option.take());

        // Parsed with the create-time parser so inline new-product extras (by name) survive to
        // conversion, where the created subscription's `minimum_override` resolves them.
        let minimum = quote
            .minimum_commitment_override
            .clone()
            .map(crate::plans::mapping::plans::create_minimum_from_proto)
            .transpose()
            .map_err(Status::invalid_argument)?;

        // Map activation condition from proto to domain
        let activation_condition =
            mapping::quotes::activation_condition_to_domain(quote.activation_condition());

        let recipients = quote
            .recipients
            .into_iter()
            .map(mapping::quotes::recipient_details_to_domain)
            .collect();

        // `billing_start_date` and `start_date` are one date: the subscription's start.
        let billing_start_date = quote
            .billing_start_date
            .filter(|s| !s.trim().is_empty())
            .or(quote.start_date)
            .and_then(|s| chrono::NaiveDate::from_proto_opt(Some(s)).ok())
            .flatten();

        let custom_properties = quote
            .custom_properties
            .as_deref()
            .map(serde_json::from_str::<serde_json::Value>)
            .transpose()
            .map_err(|e| {
                QuoteApiError::InvalidArgument(format!("Invalid custom_properties JSON: {e}"))
            })?
            .unwrap_or(serde_json::Value::Null);

        let requested_net_terms = quote.net_terms;

        let mut quote_new = meteroid_domain::quotes::QuoteNew {
            // Set once the components are priced in an option, below.
            plan_option: None,
            id: quote_id,
            status: meteroid_domain::enums::QuoteStatusEnum::Draft,
            tenant_id,
            customer_id,
            plan_version_id,
            currency: quote.currency,
            quote_number: quote.quote_number.unwrap_or(default_quote_number),
            // Subscription-like fields
            trial_duration_days: quote.trial_duration.map(|d| d as i32),
            // A trial is free (R-153).
            trial_free: (quote.trial_duration.unwrap_or(0) > 0).then_some(true),
            trial_plan_id: common_domain::ids::PlanId::from_proto_opt(
                quote.trial_plan_id.as_ref(),
            )?
            .filter(|_| quote.trial_duration.unwrap_or(0) > 0),
            trial_end_action:
                match meteroid_grpc::meteroid::api::quotes::v1::QuoteTrialEndAction::try_from(
                    quote.trial_end_action,
                ) {
                    Ok(meteroid_grpc::meteroid::api::quotes::v1::QuoteTrialEndAction::Manual)
                        if quote.trial_duration.unwrap_or(0) > 0 =>
                    {
                        meteroid_domain::quotes::QuoteTrialEnd::Manual
                    }
                    _ => meteroid_domain::quotes::QuoteTrialEnd::Convert,
                },
            billing_start_date,
            billing_end_date: quote
                .end_date
                .and_then(|s| chrono::NaiveDate::from_proto_opt(Some(s)).ok())
                .flatten(),
            billing_day_anchor: quote.billing_day_anchor.map(|d| d as i32),
            activation_condition,
            // Quote-specific fields
            valid_until: quote.valid_until.as_deref().and_then(parse_quote_datetime),
            expires_at: quote.expires_at.as_deref().and_then(parse_quote_datetime),
            internal_notes: quote.internal_notes,
            cover_image: quote.cover_image.and_then(|s| s.parse().ok()),
            overview: quote.overview,
            terms_and_services: quote.terms_and_services,
            // Set once the quote's components are resolved, when the request names none.
            net_terms: requested_net_terms.unwrap_or_default(),
            attachments,
            pdf_document_id: None,
            sharing_key: Some(uuid::Uuid::new_v4().to_string()),
            recipients,
            // Payment configuration fields
            auto_advance_invoices: quote.auto_advance_invoices.unwrap_or(true),
            charge_automatically: quote.charge_automatically.unwrap_or(true),
            invoice_memo: quote.invoice_memo,
            create_subscription_on_acceptance: quote
                .create_subscription_on_acceptance
                .unwrap_or(false),
            payment_methods_config: mapping::quotes::payment_methods_config_to_domain(
                quote.payment_methods_config,
            )?,
            custom_properties,
            resource_id: common_domain::ids::ResourceId::from_proto_opt(
                quote.resource_id.as_ref(),
            )?,
            entitlements: quote
                .entitlements
                .into_iter()
                .map(entitlement_spec_from_proto)
                .collect::<Result<Vec<_>, _>>()?,
            owner_id: None,
            template_id,
            display_options,
            sections,
            signature_level,
            consent_text,
            countersigners,
            hubspot_deal_id,
            max_discount_percent: None,
            allow_questions: customer_actions.as_ref().is_none_or(|a| a.questions),
            allow_change_requests: customer_actions.as_ref().is_none_or(|a| a.change_requests),
            allow_decline: customer_actions.as_ref().is_none_or(|a| a.decline),
            offer: mapping::quotes::offer_ask_from_proto(quote.offer)?,
        };

        // Parse informative usage example quantities (display-only).
        // Components are matched by plan price_component_id when present, else by name.
        let mut examples_by_component_id: std::collections::HashMap<
            common_domain::ids::PriceComponentId,
            rust_decimal::Decimal,
        > = std::collections::HashMap::new();
        let mut examples_by_name: std::collections::HashMap<String, rust_decimal::Decimal> =
            std::collections::HashMap::new();
        for ex in &quote.usage_examples {
            let qty = ex
                .example_quantity
                .parse::<rust_decimal::Decimal>()
                .map_err(|_| {
                    Status::invalid_argument(format!(
                        "Invalid example_quantity '{}'",
                        ex.example_quantity
                    ))
                })?;
            if let Some(pc_id) = &ex.price_component_id {
                examples_by_component_id.insert(
                    common_domain::ids::PriceComponentId::from_proto(pc_id)?,
                    qty,
                );
            } else if let Some(name) = &ex.component_name {
                examples_by_name.insert(name.clone(), qty);
            }
        }

        // A transfer to an account the quote could not convert with is refused while it is edited.
        self.store
            .check_transfer_account(
                tenant_id,
                quote_new.payment_methods_config.as_ref(),
                &quote_new.currency,
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;

        let lines = self
            .services
            .resolve_quote_lines(
                tenant_id,
                quote_id,
                QuoteLinesAsked {
                    plan_version_id,
                    customer_id: quote_new.customer_id,
                    currency: quote_new.currency.clone(),
                    option: asked_option,
                    components: quote
                        .components
                        .map(create_subscription_components_from_grpc)
                        .transpose()?,
                    add_ons: quote
                        .add_ons
                        .map(create_subscription_add_ons_from_grpc)
                        .transpose()?,
                    net_terms: requested_net_terms,
                },
            )
            .await
            .map_err(Into::<QuoteApiError>::into)?;
        quote_new.plan_option = lines.plan_option;
        quote_new.net_terms = lines.net_terms;
        let creates_credit_product = lines.creates_credit_product;
        let mut quote_components = lines.components;
        let mut quote_add_ons = lines.add_ons;
        let mut pending_addon_materializations = lines.pending_addon_materializations;

        // Attach informative example usage quantities to usage-based components only.
        if !examples_by_component_id.is_empty() || !examples_by_name.is_empty() {
            for component in quote_components.iter_mut() {
                if matches!(
                    component.fee,
                    meteroid_domain::SubscriptionFee::Usage { .. }
                ) {
                    component.example_usage_quantity = component
                        .price_component_id
                        .and_then(|id| examples_by_component_id.get(&id).copied())
                        .or_else(|| examples_by_name.get(&component.name).copied());
                }
            }
        }

        super::v2::apply_line_details(
            &line_details,
            &mut quote_components,
            &mut quote_add_ons,
            &mut pending_addon_materializations,
            &quote_new.currency,
        )?;

        let quote_coupons: Vec<QuoteCouponNew> = match quote.coupons {
            Some(coupons_proto) => coupons_proto
                .coupons
                .iter()
                .map(|c| {
                    CouponId::from_proto(&c.coupon_id).map(|coupon_id| QuoteCouponNew {
                        quote_id,
                        coupon_id,
                    })
                })
                .collect::<Result<_, _>>()?,
            None => vec![],
        };

        Ok(PreparedQuote {
            quote_new,
            components: quote_components,
            add_ons: quote_add_ons,
            coupons: quote_coupons,
            pending_addon_materializations,
            minimum,
            schedule,
            contract,
            creates_credit_product,
        })
    }

    /// A payment schedule other than the stored one needs `contract_terms_full`, naming another
    /// volume agreement `volume_agreements`; keeping or clearing them stays open.
    async fn ensure_contract_allowed(
        &self,
        organization_id: common_domain::ids::OrganizationId,
        tenant_id: common_domain::ids::TenantId,
        contract: &meteroid_domain::quotes::QuoteContractParts,
        stored: Option<&meteroid_domain::quotes::DetailedQuote>,
    ) -> Result<(), Status> {
        let milestones_changed = contract.milestones.as_ref().is_some_and(|milestones| {
            !milestones.is_empty()
                && stored.is_none_or(|stored| {
                    !meteroid_domain::subscription_phases::same_milestones(
                        milestones,
                        &stored.milestones,
                    )
                })
        });
        ensure_change_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            gates::CONTRACT_TERMS_FULL,
            milestones_changed,
            "Payment schedules are not available for your plan",
        )
        .await?;
        let agreement_changed = contract.volume_agreement.is_some_and(|agreement| {
            agreement.is_some()
                && agreement
                    != stored.and_then(|stored| stored.volume_agreement.as_ref().map(|a| a.id))
        });
        ensure_change_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            gates::VOLUME_AGREEMENTS,
            agreement_changed,
            "Volume agreements are not available for your plan",
        )
        .await
    }

    /// The gates a new quote passes, written or copied from another.
    #[allow(clippy::too_many_arguments)]
    async fn ensure_new_quote_allowed(
        &self,
        organization_id: common_domain::ids::OrganizationId,
        tenant_id: common_domain::ids::TenantId,
        quote: &meteroid_domain::quotes::QuoteNew,
        components: &[meteroid_domain::quotes::QuotePriceComponentNew],
        add_ons: &[meteroid_domain::quotes::QuoteAddOnNew],
        has_minimum: bool,
        schedule: Option<&meteroid_domain::quotes::QuoteSchedule>,
    ) -> Result<(), Status> {
        let resolver = self.feature_resolver.as_ref();
        ensure_quote_offer_allowed(resolver, organization_id, tenant_id, quote.offer, None).await?;
        super::v2::ensure_v2_allowed(
            resolver,
            organization_id,
            tenant_id,
            quote,
            components,
            add_ons,
            None,
        )
        .await?;
        if has_minimum && !minimum_commitments_open(resolver, organization_id, tenant_id).await {
            return Err(minimum_commitments_refused());
        }
        self.ensure_signers_allowed(organization_id, tenant_id, quote.recipients.len(), 1)
            .await?;
        meteroid_app::features::ensure_schedule_allowed(
            resolver,
            organization_id,
            tenant_id,
            schedule,
            &[],
        )
        .await
    }
}
