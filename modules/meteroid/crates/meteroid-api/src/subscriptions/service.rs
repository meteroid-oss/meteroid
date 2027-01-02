use common_domain::ids::{
    BaseId, BillableMetricId, CustomerId, OrganizationId, PlanId, PlanVersionId, PriceComponentId,
    SubscriptionId, TenantId,
};
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_app::features::{minimum_commitments_open, minimum_commitments_refused};
use meteroid_store::repositories::PortalPoliciesInterface;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;
use meteroid_store::repositories::subscriptions::slots::SubscriptionSlotsInterfaceAuto;
use tonic::{Request, Response, Status};

use meteroid_grpc::meteroid::api::subscriptions::v1::subscriptions_service_server::SubscriptionsService;

use meteroid_grpc::meteroid::api::subscriptions::v1::{
    ActivateSubscriptionRequest, ActivateSubscriptionResponse, ApplyAmendmentRequest,
    ApplyAmendmentResponse, CancelAmendmentRequest, CancelAmendmentResponse,
    CancelPlanChangeRequest, CancelPlanChangeResponse, CancelScheduledEventRequest,
    CancelScheduledEventResponse, CancelSlotTransactionRequest, CancelSlotTransactionResponse,
    CancelSubscriptionRequest, CancelSubscriptionResponse, CreateSubscriptionRequest,
    CreateSubscriptionResponse, CreateSubscriptionsRequest, CreateSubscriptionsResponse,
    GenerateCheckoutTokenRequest, GenerateCheckoutTokenResponse, GetPlanChangeOptionRequest,
    GetPlanChangeOptionResponse, GetPlanChangeSettingsRequest, GetPlanChangeSettingsResponse,
    GetSlotsValueRequest, GetSlotsValueResponse, GetSubscriptionComponentUsageRequest,
    GetSubscriptionComponentUsageResponse, GetSubscriptionMinimumProgressRequest,
    GetSubscriptionMinimumProgressResponse, GetSubscriptionReceivablesRequest,
    GetSubscriptionReceivablesResponse, GetSubscriptionUsageRequest, GetSubscriptionUsageResponse,
    GetUpcomingInvoiceRequest, GetUpcomingInvoiceResponse, ListCapacityLevelsRequest,
    ListCapacityLevelsResponse, ListSlotTransactionsRequest, ListSlotTransactionsResponse,
    ListSubscriptionsRequest, ListSubscriptionsResponse, ListUnattributedUsageRequest,
    ListUnattributedUsageResponse, MrrChange, PreviewAmendmentRequest, PreviewAmendmentResponse,
    PreviewCreateSubscriptionRequest, PreviewCreateSubscriptionResponse, PreviewPlanChangeRequest,
    PreviewPlanChangeResponse, PreviewSlotUpdateRequest, PreviewSlotUpdateResponse,
    SchedulePlanChangeRequest, SchedulePlanChangeResponse, SubscriptionDetails,
    SubscriptionMinimumProgress, SubscriptionReceivables, SyncToHubspotRequest,
    SyncToHubspotResponse, UpdatePlanChangeSettingsRequest, UpdatePlanChangeSettingsResponse,
    UpdateSlotsRequest, UpdateSlotsResponse, UpdateSubscriptionRequest, UpdateSubscriptionResponse,
};

use crate::subscriptions::error::SubscriptionApiError;
use crate::subscriptions::{SubscriptionServiceComponents, mapping};
use common_domain::rbac::Permission;
use meteroid_app::conversions::{AsProtoOpt, FromProtoOpt, ProtoConv};
use meteroid_domain::credit_outlook::UpcomingChange;
use meteroid_domain::subscription_changes::PlanTarget;
use meteroid_grpc::meteroid::api::subscriptions::v1::{
    OverdueInvoice, PendingInvoiceCredit, UnfilteredOverlap,
};
use meteroid_grpc_mapping::utils::PaginationExt;
use meteroid_grpc_mapping::utils::caller_permissions;
use meteroid_store::repositories::SubscriptionInterface;
use meteroid_store::repositories::plans::PlansInterfaceAuto;
use meteroid_store::repositories::subscriptions::{
    CancellationEffectiveAt, SubscriptionInterfaceAuto, SubscriptionListFilter,
};
use meteroid_store::services::plan_change_settings;

fn added_component_to_grpc(
    a: meteroid_domain::subscription_changes::AddedComponent,
) -> meteroid_grpc::meteroid::api::subscriptions::v1::PlanChangeAddedComponent {
    meteroid_grpc::meteroid::api::subscriptions::v1::PlanChangeAddedComponent {
        name: a.name,
        fee: Some(mapping::price_components::subscription_fee_to_grpc(
            &a.fee,
            a.period.as_billing_period_opt().unwrap_or_default(),
        )),
        period: mapping::price_components::subscription_fee_billing_period_to_grpc(a.period).into(),
        price_component_id: None,
    }
}

fn removed_component_to_grpc(
    r: meteroid_domain::subscription_changes::RemovedComponent,
) -> meteroid_grpc::meteroid::api::subscriptions::v1::PlanChangeRemovedComponent {
    meteroid_grpc::meteroid::api::subscriptions::v1::PlanChangeRemovedComponent {
        name: r.name,
        current_fee: Some(mapping::price_components::subscription_fee_to_grpc(
            &r.current_fee,
            r.current_period.as_billing_period_opt().unwrap_or_default(),
        )),
        current_period: mapping::price_components::subscription_fee_billing_period_to_grpc(
            r.current_period,
        )
        .into(),
    }
}

/// The charge a seat request names: an add-on of the subscription when `add_on_id` is set,
/// else its plan charge.
fn seat_charge_from_proto(
    price_component_id: String,
    add_on_id: Option<String>,
) -> Result<meteroid_domain::slot_transactions::SeatCharge, Status> {
    use meteroid_domain::slot_transactions::SeatCharge;
    match add_on_id.filter(|id| !id.is_empty()) {
        Some(id) => Ok(SeatCharge::AddOn(common_domain::ids::AddOnId::from_proto(
            id,
        )?)),
        None => Ok(SeatCharge::Component(PriceComponentId::from_proto(
            price_component_id,
        )?)),
    }
}

/// The most subscriptions one `CreateSubscriptions` call creates, as one transaction.
const MAX_CREATED_AT_ONCE: usize = 100;

impl SubscriptionServiceComponents {
    /// The managed quantity a seat request names: by id, else by code (a unit of a client
    /// predating quantity ids). None when neither is set or the code has no quantity.
    async fn requested_quantity(
        &self,
        tenant_id: common_domain::ids::TenantId,
        quantity_id: Option<String>,
        unit: Option<String>,
    ) -> Result<Option<common_domain::ids::ManagedQuantityId>, Status> {
        use meteroid_store::repositories::ManagedQuantitiesInterface;
        if let Some(id) = quantity_id.filter(|id| !id.is_empty()) {
            return Ok(Some(common_domain::ids::ManagedQuantityId::from_proto(id)?));
        }
        let Some(unit) = unit.filter(|unit| !unit.is_empty()) else {
            return Ok(None);
        };
        Ok(self
            .store
            .list_managed_quantities(tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?
            .into_iter()
            .find(|quantity| quantity.code == unit)
            .map(|quantity| quantity.id))
    }
    /// Taking the plan's minimum or dropping it stays open; an override or a phase's minimum
    /// introduces one.
    async fn ensure_minimum_overrides_allowed(
        &self,
        organization_id: OrganizationId,
        tenant_id: TenantId,
        creates: &[meteroid_domain::CreateSubscription],
    ) -> Result<(), Status> {
        if creates.iter().any(|c| c.minimum_override.is_some())
            && !minimum_commitments_open(self.feature_resolver.as_ref(), organization_id, tenant_id)
                .await
        {
            return Err(minimum_commitments_refused());
        }
        meteroid_app::features::ensure_phase_minimums_allowed(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            &creates
                .iter()
                .flat_map(|c| c.phases.iter().flatten().map(|phase| &phase.terms))
                .collect::<Vec<_>>(),
            &[],
        )
        .await?;
        let credit_products = creates.iter().any(|c| {
            c.price_components.as_ref().is_some_and(|components| {
                components.extra_components.iter().any(|e| {
                    e.fee_structure.as_ref().is_some_and(|fs| fs.is_credit())
                        || e.product_ref.creates_credit_product()
                })
            })
        });
        self.credit_policy
            .ensure_credit_pricing(organization_id, tenant_id, credit_products)
            .await
    }

    /// A creation's own phases and term are asked of the schedule port; the plan version's
    /// template and default term stay open.
    async fn ensure_schedule_allowed(
        &self,
        organization_id: OrganizationId,
        tenant_id: TenantId,
        creates: &[meteroid_domain::CreateSubscription],
    ) -> Result<(), Status> {
        let own = || {
            creates.iter().filter_map(|c| match &c.term {
                meteroid_domain::CreationTerm::Own(term) => Some(term),
                _ => None,
            })
        };
        let ask = meteroid_app::schedule_writes::ScheduleAsk {
            phases: creates
                .iter()
                .any(|c| c.phases.as_ref().is_some_and(|phases| !phases.is_empty())),
            term: own().next().is_some(),
            enforced: own().any(|term| !term.cancellation.is_anytime()),
        };
        self.schedule_writes
            .ensure_schedule(organization_id, tenant_id, ask)
            .await
    }

    /// A creation's own term is gated as setting one is (`contract_terms`, a lock-in or fee
    /// `enforced_terms`); the plan's default, or none, stays open.
    async fn ensure_starts_allowed(
        &self,
        organization_id: OrganizationId,
        tenant_id: TenantId,
        creates: &[meteroid_domain::CreateSubscription],
    ) -> Result<(), Status> {
        use meteroid_store::repositories::customers::CustomersInterfaceAuto;
        let mut starts = Vec::with_capacity(creates.len());
        for create in creates {
            let timezone_history = self
                .store
                .find_customer_by_id(create.subscription.customer_id, tenant_id)
                .await
                .map_err(Into::<SubscriptionApiError>::into)?
                .timezone_history;
            starts.push(meteroid_app::features::StartToCheck {
                subscription: &create.subscription,
                timezone_history,
            });
        }
        meteroid_app::features::check_subscription_starts(
            self.feature_resolver.as_ref(),
            organization_id,
            tenant_id,
            starts,
        )
        .await
        .map_err(Status::invalid_argument)
    }

    async fn subscription_timezone_history(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> Result<common_domain::timezone_history::TimezoneHistory, Status> {
        Ok(self
            .store
            .get_subscription(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?
            .timezone_history)
    }

    async fn customer_timezone_history(
        &self,
        tenant_id: TenantId,
        customer_id: &str,
    ) -> Result<common_domain::timezone_history::TimezoneHistory, Status> {
        use meteroid_store::repositories::customers::CustomersInterfaceAuto;
        let customer_id = common_domain::ids::CustomerId::from_proto(customer_id)?;
        Ok(self
            .store
            .find_customer_by_id(customer_id, tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?
            .timezone_history)
    }

    /// A customer without a currency buys in the one named: the app asks it, the plan selling
    /// several (a plan billing nothing excepted, ADR-0028). The customer's own needs no naming,
    /// and another is refused by the store.
    async fn ensure_currency_named(
        &self,
        tenant_id: TenantId,
        creates: &[meteroid_domain::CreateSubscription],
    ) -> Result<(), Status> {
        use meteroid_store::repositories::customers::CustomersInterfaceAuto;
        for create in creates.iter().filter(|c| c.currency.is_none()) {
            let customer = self
                .store
                .find_customer_by_id(create.subscription.customer_id, tenant_id)
                .await
                .map_err(Into::<SubscriptionApiError>::into)?;
            if customer.currency.is_some() {
                continue;
            }
            let free = self
                .store
                .plan_version_bills_nothing(create.subscription.plan_version_id, tenant_id)
                .await
                .map_err(Into::<SubscriptionApiError>::into)?;
            if !free {
                return Err(Status::invalid_argument(format!(
                    "{} has no currency yet: name the one this subscription is sold in",
                    customer.name
                )));
            }
        }
        Ok(())
    }

    async fn ensure_amendment_allowed(
        &self,
        organization_id: OrganizationId,
        tenant_id: TenantId,
        amendment: &meteroid_domain::subscription_amendment::SubscriptionAmendment,
    ) -> Result<(), Status> {
        self.credit_policy
            .ensure_credit_pricing(
                organization_id,
                tenant_id,
                amendment.component_changes.added.iter().any(|a| {
                    a.fee_structure.as_ref().is_some_and(|fs| fs.is_credit())
                        || a.product.creates_credit_product()
                }),
            )
            .await
    }
}

#[tonic::async_trait]
impl SubscriptionsService for SubscriptionServiceComponents {
    async fn create_subscription(
        &self,
        request: Request<CreateSubscriptionRequest>,
    ) -> Result<Response<CreateSubscriptionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let actor = request.actor_typed()?;

        let inner = request.into_inner();

        let subscription = inner
            .subscription
            .ok_or(SubscriptionApiError::InvalidArgument(
                "No subscription provided".to_string(),
            ))?;
        let portal = inner
            .portal
            .map(|portal| meteroid_grpc_mapping::portal_policy::assignment_from_proto(Some(portal)))
            .transpose()?;
        if let Some(portal) = &portal {
            self.self_service
                .ensure_restrictions(organization_id, tenant_id, true)
                .await?;
            self.store
                .check_portal_assignment(tenant_id, portal)
                .await
                .map_err(Into::<SubscriptionApiError>::into)?;
        }

        let timezone_history = self
            .customer_timezone_history(tenant_id, &subscription.customer_id)
            .await?;
        let mut subscription =
            mapping::subscriptions::create_proto_to_domain(subscription, &timezone_history)?;
        subscription.portal = portal;
        self.ensure_starts_allowed(
            organization_id,
            tenant_id,
            std::slice::from_ref(&subscription),
        )
        .await?;
        self.ensure_currency_named(tenant_id, std::slice::from_ref(&subscription))
            .await?;
        self.ensure_minimum_overrides_allowed(
            organization_id,
            tenant_id,
            std::slice::from_ref(&subscription),
        )
        .await?;
        self.ensure_schedule_allowed(
            organization_id,
            tenant_id,
            std::slice::from_ref(&subscription),
        )
        .await?;

        let created = self
            .services
            .insert_subscription(actor, subscription, tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        self.services
            .mark_sold_by_team(tenant_id, &[created.id])
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let res = mapping::subscriptions::created_domain_to_proto(created)?;

        Ok(Response::new(CreateSubscriptionResponse {
            subscription: Some(res),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn create_subscriptions(
        &self,
        request: Request<CreateSubscriptionsRequest>,
    ) -> Result<Response<CreateSubscriptionsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let actor = request.actor_typed()?;

        let inner = request.into_inner();
        if inner.subscriptions.len() > MAX_CREATED_AT_ONCE {
            return Err(Status::invalid_argument(format!(
                "{MAX_CREATED_AT_ONCE} subscriptions at most per call"
            )));
        }

        let mut subscriptions = Vec::with_capacity(inner.subscriptions.len());
        for subscription in inner.subscriptions {
            let timezone_history = self
                .customer_timezone_history(tenant_id, &subscription.customer_id)
                .await?;
            subscriptions.push(mapping::subscriptions::create_proto_to_domain(
                subscription,
                &timezone_history,
            )?);
        }
        self.ensure_starts_allowed(organization_id, tenant_id, &subscriptions)
            .await?;
        self.ensure_currency_named(tenant_id, &subscriptions)
            .await?;
        self.ensure_minimum_overrides_allowed(organization_id, tenant_id, &subscriptions)
            .await?;
        self.ensure_schedule_allowed(organization_id, tenant_id, &subscriptions)
            .await?;

        let inserted = self
            .services
            .insert_subscription_batch(actor, subscriptions, tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let ids: Vec<_> = inserted.iter().map(|s| s.id).collect();
        self.services
            .mark_sold_by_team(tenant_id, &ids)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let res = inserted
            .into_iter()
            .map(mapping::subscriptions::created_domain_to_proto)
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Response::new(CreateSubscriptionsResponse {
            subscriptions: res,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn preview_create_subscription(
        &self,
        request: Request<PreviewCreateSubscriptionRequest>,
    ) -> Result<Response<PreviewCreateSubscriptionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let organization_id = request.organization()?;
        let inner = request.into_inner();

        let subscription = inner
            .subscription
            .ok_or(SubscriptionApiError::InvalidArgument(
                "No subscription provided".to_string(),
            ))?;

        let timezone_history = self
            .customer_timezone_history(tenant_id, &subscription.customer_id)
            .await?;
        let create =
            mapping::subscriptions::create_proto_to_domain(subscription, &timezone_history)?;
        // The preview answers what the create would, refusal included.
        self.ensure_starts_allowed(organization_id, tenant_id, std::slice::from_ref(&create))
            .await?;
        self.ensure_currency_named(tenant_id, std::slice::from_ref(&create))
            .await?;
        self.ensure_minimum_overrides_allowed(
            organization_id,
            tenant_id,
            std::slice::from_ref(&create),
        )
        .await?;

        let start_offer_already_had = match create.subscription.offer {
            meteroid_domain::offers::OfferRequest::Plan => self
                .services
                .start_offer_already_had(
                    tenant_id,
                    create.subscription.plan_version_id,
                    create.subscription.customer_id,
                )
                .await
                .map_err(Into::<SubscriptionApiError>::into)?,
            _ => None,
        };

        let (content, details) = self
            .services
            .preview_create_subscription(&create, tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let overlaps = self
            .services
            .billing_overlaps(tenant_id, &details)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let mut unfiltered_overlaps = Vec::with_capacity(overlaps.len());
        for (subscription_id, metric_ids) in overlaps {
            let sibling = self
                .store
                .get_subscription(tenant_id, subscription_id)
                .await
                .map_err(Into::<SubscriptionApiError>::into)?;
            unfiltered_overlaps.push(UnfilteredOverlap {
                subscription_id: subscription_id.as_proto(),
                plan_name: sibling.plan_name,
                metric_ids: metric_ids.iter().map(|id| id.as_proto()).collect(),
            });
        }

        let warnings = self
            .services
            .sale_warnings(tenant_id, &details)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let invoice = mapping::upcoming::create_preview_to_upcoming_proto(content, &details);

        Ok(Response::new(PreviewCreateSubscriptionResponse {
            invoice: Some(invoice),
            unfiltered_overlaps,
            warnings: warnings.codes,
            metrics_not_attributed: warnings
                .metrics_not_attributed
                .into_iter()
                .map(|m| m.code)
                .collect(),
            start_offer_already_had,
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_details(
        &self,
        request: Request<
            meteroid_grpc::meteroid::api::subscriptions::v1::GetSubscriptionDetailsRequest,
        >,
    ) -> Result<Response<SubscriptionDetails>, Status> {
        let tenant_id = request.tenant()?;

        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;
        let subscription = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let warnings = self
            .store
            .get_subscription_warnings(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let trial = crate::subscriptions::trial::trial_config(
            &self.store,
            &self.services,
            tenant_id,
            &subscription,
        )
        .await?;
        // An applied coupon a grant wrote is listed as that grant, not as a code redeemed.
        let in_grants: std::collections::HashSet<String> = self
            .services
            .subscription_grants(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?
            .iter()
            .flat_map(|grant| &grant.targets)
            .filter_map(|target| match target {
                meteroid_domain::offers::GrantTarget::AppliedCoupon(id) => Some(id.as_proto()),
                _ => None,
            })
            .collect();
        let moves = self
            .services
            .version_move_amounts(&subscription)
            .await
            .unwrap_or_else(|error| {
                log::warn!("The version moves of {subscription_id} were not priced: {error:?}");
                Vec::new()
            });
        let plan_change_currency = self
            .services
            .plan_change_offer_currency(&subscription.subscription)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let checkout_url = self
            .store
            .pending_checkout_url(&subscription.subscription)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let mut subscription =
            mapping::subscriptions::details_domain_to_proto(subscription, checkout_url)?;
        subscription.plan_change_currency = plan_change_currency;
        for event in &mut subscription.pending_events {
            if let Some((_, amounts)) = moves.iter().find(|(id, _)| id.as_proto() == event.id) {
                event.current_amount = Some(amounts.current);
                event.new_amount = Some(amounts.new);
                event.amount_period_months = Some(amounts.period_months);
            }
        }
        // Where each price comes from, for display: a history that cannot be read leaves it unset.
        let sources: std::collections::HashMap<String, _> = match self
            .services
            .charge_history(tenant_id, subscription_id)
            .await
        {
            Ok(history) => history
                .into_iter()
                .map(|revision| {
                    let (id, _) = mapping::price_components::charge_revision_ids(&revision);
                    (id, revision.source)
                })
                .collect(),
            Err(error) => {
                log::warn!("The charge history of {subscription_id} was not read: {error:?}");
                std::collections::HashMap::new()
            }
        };
        for component in &mut subscription.price_components {
            component.source = sources
                .get(&component.id)
                .map(mapping::price_components::charge_source_to_grpc);
        }
        for add_on in &mut subscription.add_ons {
            add_on.source = sources
                .get(&add_on.id)
                .map(mapping::price_components::charge_source_to_grpc);
        }
        for applied in &mut subscription.applied_coupons {
            applied.in_grants = applied
                .applied_coupon
                .as_ref()
                .is_some_and(|coupon| in_grants.contains(&coupon.id));
        }
        subscription.trial_config = trial;
        subscription.warnings = warnings.codes;
        subscription.metrics_not_attributed = warnings
            .metrics_not_attributed
            .into_iter()
            .map(|m| m.code)
            .collect();

        Ok(Response::new(subscription))
    }

    #[tracing::instrument(skip_all, fields(customer_id = request.get_ref().customer_id.as_deref()))]
    async fn list_subscriptions(
        &self,
        request: Request<ListSubscriptionsRequest>,
    ) -> Result<Response<ListSubscriptionsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let reads_invoices = caller_permissions(&request).contains(Permission::InvoicesRead);
        let inner = request.into_inner();

        use meteroid_domain::trials::TrialListFilter;
        use meteroid_grpc::meteroid::api::subscriptions::v1::trial_list_filter::Kind;
        let customer_id = CustomerId::from_proto_opt(inner.customer_id.as_ref())?;
        let plan_id = PlanId::from_proto_opt(inner.plan_id)?;

        // A status no subscription holds any more (Errored) filters to none, never to all.
        let status_requested = !inner.status.is_empty();
        let status_filter: Vec<_> = inner
            .status
            .into_iter()
            .filter_map(|s| {
                meteroid_grpc::meteroid::api::subscriptions::v1::SubscriptionStatus::try_from(s)
                    .ok()
            })
            .flat_map(mapping::subscriptions::map_proto_status_to_domain)
            .collect();

        let trial = match inner.trial.and_then(|trial| trial.kind) {
            None => None,
            Some(Kind::EndingWithinDays(days)) => Some(TrialListFilter::EndingWithinDays(days)),
            Some(Kind::AwaitingDecision(_)) => Some(TrialListFilter::AwaitingDecision),
            Some(Kind::AwaitingPayment(_)) => Some(TrialListFilter::AwaitingPayment),
        };
        let res = self
            .store
            .list_subscriptions_filtered(
                tenant_id,
                SubscriptionListFilter {
                    customer_id,
                    plan_id,
                    status: (status_requested || !status_filter.is_empty())
                        .then_some(status_filter),
                    trial,
                    cancelling: inner.cancelling,
                    plan_change_scheduled: inner.plan_change_scheduled,
                    search: inner.search,
                    filters: meteroid_grpc_mapping::filters::map_filters(inner.filters)?,
                },
                inner.order_by,
                inner.pagination.into_domain(),
            )
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let ids: Vec<SubscriptionId> = res.items.iter().map(|s| s.id).collect();
        let mut trials = self
            .store
            .list_trial_summaries(tenant_id, &ids)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let now = common_clock::now();
        let days = res
            .items
            .iter()
            .map(|s| (s.id, s.timezone_history.day_of(now)))
            .collect();
        let contracts = meteroid_store::services::renewals::list_contract_terms_on(
            &self.store,
            tenant_id,
            &days,
        )
        .await
        .map_err(Into::<SubscriptionApiError>::into)?;
        // Invoice state follows the invoices area, as the receivables do.
        let past_due: std::collections::HashSet<SubscriptionId> = if reads_invoices {
            self.services
                .past_due_subscriptions(tenant_id, &ids, common_clock::now())
                .await
                .map_err(Into::<SubscriptionApiError>::into)?
                .into_iter()
                .collect()
        } else {
            Default::default()
        };
        let subscriptions: Vec<meteroid_grpc::meteroid::api::subscriptions::v1::Subscription> = res
            .items
            .into_iter()
            .map(|subscription| {
                let trial = trials.remove(&subscription.id);
                let contract = contracts.get(&subscription.id);
                let past_due = reads_invoices.then(|| past_due.contains(&subscription.id));
                mapping::subscriptions::domain_to_proto(subscription).map(|mut proto| {
                    proto.trial = trial.map(mapping::subscriptions::trial_summary_to_proto);
                    proto.contract = contract.map(mapping::subscriptions::contract_to_proto);
                    proto.past_due = past_due;
                    proto
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Response::new(ListSubscriptionsResponse {
            subscriptions,
            pagination_meta: inner.pagination.into_response(
                res.total_pages,
                res.total_results,
                res.total_is_lower_bound,
            ),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn update_slots(
        &self,
        request: Request<UpdateSlotsRequest>,
    ) -> Result<Response<UpdateSlotsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;

        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id.clone())?;
        let charge =
            seat_charge_from_proto(inner.price_component_id.clone(), inner.add_on_id.clone())?;

        use meteroid_domain::SlotUpgradeBillingMode;
        use meteroid_domain::managed_quantities::SeatChange;
        use meteroid_grpc::meteroid::api::subscriptions::v1::SlotUpgradeBillingMode as ProtoMode;

        // default to Optimistic
        let billing_mode = match inner.billing_mode() {
            ProtoMode::SlotOptimistic => SlotUpgradeBillingMode::Optimistic,
            ProtoMode::SlotOnCheckout => SlotUpgradeBillingMode::OnCheckout,
            ProtoMode::SlotOnInvoicePaid => SlotUpgradeBillingMode::OnInvoicePaid,
        };

        let result = self
            .services
            .update_subscription_slots(
                tenant_id,
                subscription_id,
                charge,
                match inner.target {
                    Some(target) if inner.delta == 0 => SeatChange::To(target),
                    Some(_) => {
                        return Err(Status::invalid_argument(
                            "a seat change has a delta or a target, not both",
                        ));
                    }
                    None => SeatChange::By(inner.delta),
                },
                billing_mode,
                actor,
            )
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(UpdateSlotsResponse {
            current_value: result.new_slot_count as u32,
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_slots_value(
        &self,
        request: Request<GetSlotsValueRequest>,
    ) -> Result<Response<GetSlotsValueResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;

        // A unit with no quantity holds no seats.
        let slots = match self
            .requested_quantity(tenant_id, inner.quantity_id, Some(inner.unit))
            .await?
        {
            Some(quantity) => self
                .store
                .get_active_slots_value(tenant_id, subscription_id, quantity, None)
                .await
                .map_err(Into::<SubscriptionApiError>::into)?,
            None => 0,
        };

        Ok(Response::new(GetSlotsValueResponse {
            current_value: slots,
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn cancel_subscription(
        &self,
        request: Request<CancelSubscriptionRequest>,
    ) -> Result<Response<CancelSubscriptionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor_typed = request.actor_typed()?;
        let inner = request.into_inner();

        use meteroid_grpc::meteroid::api::subscriptions::v1::cancel_subscription_request::EffectiveAt;

        let effective_at = match inner.effective_at {
            Some(EffectiveAt::Immediate(_)) => CancellationEffectiveAt::Immediate,
            Some(EffectiveAt::Date(date)) => {
                let date = chrono::NaiveDate::from_proto(date)?;
                CancellationEffectiveAt::Date(date)
            }
            Some(EffectiveAt::BillingPeriodEnd(_)) | None => {
                CancellationEffectiveAt::EndOfBillingPeriod
            }
        };

        let subscription = self
            .services
            .cancel_subscription(
                actor_typed,
                SubscriptionId::from_proto(inner.subscription_id)?,
                tenant_id,
                inner.reason,
                effective_at,
            )
            .await
            .map_err(|err| {
                SubscriptionApiError::StoreError(
                    "Failed to cancel subscription".to_string(),
                    Box::new(err.into_error()),
                )
            })?;

        mapping::subscriptions::domain_to_proto(subscription).map(|s| {
            Response::new(CancelSubscriptionResponse {
                subscription: Some(s),
            })
        })
    }

    #[tracing::instrument(skip_all)]
    async fn sync_to_hubspot(
        &self,
        request: Request<SyncToHubspotRequest>,
    ) -> Result<Response<SyncToHubspotResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let subscription_ids = req
            .subscription_ids
            .into_iter()
            .map(SubscriptionId::from_proto)
            .collect::<Result<Vec<_>, _>>()?;

        self.store
            .sync_subscriptions_to_hubspot(tenant_id, subscription_ids)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(SyncToHubspotResponse {}))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn generate_checkout_token(
        &self,
        request: Request<GenerateCheckoutTokenRequest>,
    ) -> Result<Response<GenerateCheckoutTokenResponse>, Status> {
        use meteroid_store::repositories::checkout_sessions::CheckoutSessionsInterface;

        let tenant_id = request.tenant()?;
        let delegated = request.delegated();

        let req = request.into_inner();
        let subscription_id = SubscriptionId::from_proto(req.subscription_id)?;

        // Find the CheckoutSession linked to this subscription
        let session = self
            .store
            .get_checkout_session_by_subscription(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let token = self
            .store
            .checkout_portal_token(tenant_id, session.id, delegated)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(GenerateCheckoutTokenResponse { token }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn list_slot_transactions(
        &self,
        request: Request<ListSlotTransactionsRequest>,
    ) -> Result<Response<ListSlotTransactionsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;

        let status = if let Some(status_int) = inner.status {
            use meteroid_domain::SlotTransactionStatusEnum;
            use meteroid_grpc::meteroid::api::subscriptions::v1::SlotTransactionStatus;

            let proto_status = SlotTransactionStatus::try_from(status_int)
                .map_err(|_| SubscriptionApiError::InvalidArgument("Invalid status".to_string()))?;

            Some(match proto_status {
                SlotTransactionStatus::SlotPending => SlotTransactionStatusEnum::Pending,
                SlotTransactionStatus::SlotActive => SlotTransactionStatusEnum::Active,
            })
        } else {
            None
        };

        let filtered = inner.quantity_id.is_some() || inner.unit.is_some();
        let quantity = self
            .requested_quantity(tenant_id, inner.quantity_id, inner.unit)
            .await?;
        let transactions = if filtered && quantity.is_none() {
            // A unit with no quantity has no ledger.
            Vec::new()
        } else {
            self.store
                .list_slot_transactions(tenant_id, subscription_id, quantity, status)
                .await
                .map_err(Into::<SubscriptionApiError>::into)?
        };

        let proto_transactions = transactions
            .into_iter()
            .map(|row| {
                let domain: meteroid_domain::slot_transactions::SlotTransaction = row.into();
                mapping::slot_transactions::domain_to_proto(domain)
            })
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Response::new(ListSlotTransactionsResponse {
            transactions: proto_transactions,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn cancel_slot_transaction(
        &self,
        request: Request<CancelSlotTransactionRequest>,
    ) -> Result<Response<CancelSlotTransactionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let transaction_id =
            common_domain::ids::SlotTransactionId::from_proto(inner.transaction_id)?;

        self.store
            .cancel_slot_transaction(tenant_id, transaction_id, actor)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(CancelSlotTransactionResponse {}))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn preview_slot_update(
        &self,
        request: Request<PreviewSlotUpdateRequest>,
    ) -> Result<Response<PreviewSlotUpdateResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;
        let charge = seat_charge_from_proto(inner.price_component_id, inner.add_on_id)?;

        let preview = self
            .services
            .preview_slot_update(tenant_id, subscription_id, charge, inner.delta)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(
            mapping::slot_transactions::preview_domain_to_proto(preview)?,
        ))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn activate_subscription(
        &self,
        request: Request<ActivateSubscriptionRequest>,
    ) -> Result<Response<ActivateSubscriptionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;

        // Activate the subscription
        let subscription = self
            .services
            .activate_subscription_manual(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let proto_subscription = mapping::subscriptions::domain_to_proto(subscription)?;

        Ok(Response::new(ActivateSubscriptionResponse {
            subscription: Some(proto_subscription),
            invoice_id: None, // Invoice creation happens asynchronously via worker
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn update_subscription(
        &self,
        request: Request<UpdateSubscriptionRequest>,
    ) -> Result<Response<UpdateSubscriptionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let patch = mapping::subscriptions::update_request_to_patch(subscription_id, &inner)?;

        let updated = self
            .store
            .patch_subscription(tenant_id, patch, actor)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let proto_subscription = mapping::subscriptions::domain_to_proto(updated)?;

        Ok(Response::new(UpdateSubscriptionResponse {
            subscription: Some(proto_subscription),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn schedule_plan_change(
        &self,
        request: Request<SchedulePlanChangeRequest>,
    ) -> Result<Response<SchedulePlanChangeResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor_typed = request.actor_typed()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;
        let target = PlanTarget {
            version: PlanVersionId::from_proto(inner.new_plan_version_id)?,
            option: crate::plans::mapping::plans::option_ref_from_proto(inner.option),
            prices: mapping::plan_change::map_target_prices(inner.prices)?,
            billing_cycle: mapping::plan_change::billing_cycle_from_proto(inner.billing_cycle)?,
        };
        let component_params =
            mapping::plan_change::map_component_parameterizations(inner.parameterized_components)?;
        let mode = mapping::plan_change::map_apply_mode(inner.apply_mode);
        mapping::plan_change::ensure_billing_cycle_applies(mode, target.billing_cycle)?;

        match mode {
            meteroid_domain::subscription_changes::PlanChangeMode::Immediate => {
                let result = self
                    .services
                    .apply_plan_change_immediate(
                        actor_typed.clone(),
                        subscription_id,
                        tenant_id,
                        target,
                        component_params,
                    )
                    .await
                    .map_err(Into::<SubscriptionApiError>::into)?;

                Ok(Response::new(SchedulePlanChangeResponse {
                    event_id: None,
                    effective_date: result.effective_date.to_string(),
                    invoice_id: result
                        .adjustment_invoice_id
                        .or(result.first_invoice_id)
                        .map(|id| id.to_string()),
                }))
            }
            meteroid_domain::subscription_changes::PlanChangeMode::EndOfPeriod => {
                let event = self
                    .services
                    .schedule_plan_change(
                        actor_typed,
                        subscription_id,
                        tenant_id,
                        target,
                        component_params,
                    )
                    .await
                    .map_err(Into::<SubscriptionApiError>::into)?;
                let timezone_history = self
                    .subscription_timezone_history(tenant_id, subscription_id)
                    .await?;

                Ok(Response::new(SchedulePlanChangeResponse {
                    event_id: Some(event.id.to_string()),
                    effective_date: timezone_history
                        .day_of(event.scheduled_time.and_utc())
                        .to_string(),
                    invoice_id: None,
                }))
            }
        }
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_plan_change_option(
        &self,
        request: Request<GetPlanChangeOptionRequest>,
    ) -> Result<Response<GetPlanChangeOptionResponse>, Status> {
        use meteroid_domain::plan_options::OptionChoice;
        use meteroid_grpc::meteroid::api::subscriptions::v1::get_plan_change_option_response::Reason;
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();
        let (currency, chosen) = self
            .services
            .plan_change_option_choice(
                tenant_id,
                SubscriptionId::from_proto(inner.subscription_id)?,
                PlanVersionId::from_proto(inner.new_plan_version_id)?,
                crate::plans::mapping::plans::option_ref_from_proto(inner.option),
            )
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let reason = match chosen.as_ref().map(|(_, choice)| *choice) {
            Some(OptionChoice::SamePeriod) => Reason::SamePeriod,
            Some(OptionChoice::First) => Reason::First,
            Some(OptionChoice::Named) => Reason::Named,
            Some(OptionChoice::Kept) | None => Reason::Kept,
        };
        Ok(Response::new(GetPlanChangeOptionResponse {
            alias: chosen.map(|(option, _)| option.alias),
            reason: reason as i32,
            currency,
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_plan_change_settings(
        &self,
        request: Request<GetPlanChangeSettingsRequest>,
    ) -> Result<Response<GetPlanChangeSettingsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let settings = plan_change_settings::get_settings(&self.store, tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        Ok(Response::new(GetPlanChangeSettingsResponse {
            settings: Some(mapping::plan_change::settings_to_proto(settings)),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn update_plan_change_settings(
        &self,
        request: Request<UpdatePlanChangeSettingsRequest>,
    ) -> Result<Response<UpdatePlanChangeSettingsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();
        let period_change_alignment = inner
            .period_change_alignment
            .map(mapping::plan_change::alignment_from_proto)
            .transpose()?;
        let settings =
            plan_change_settings::update_settings(&self.store, tenant_id, period_change_alignment)
                .await
                .map_err(Into::<SubscriptionApiError>::into)?;
        Ok(Response::new(UpdatePlanChangeSettingsResponse {
            settings: Some(mapping::plan_change::settings_to_proto(settings)),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn preview_plan_change(
        &self,
        request: Request<PreviewPlanChangeRequest>,
    ) -> Result<Response<PreviewPlanChangeResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;
        let target = PlanTarget {
            version: PlanVersionId::from_proto(inner.new_plan_version_id)?,
            option: crate::plans::mapping::plans::option_ref_from_proto(inner.option),
            prices: mapping::plan_change::map_target_prices(inner.prices)?,
            billing_cycle: mapping::plan_change::billing_cycle_from_proto(inner.billing_cycle)?,
        };
        let component_params =
            mapping::plan_change::map_component_parameterizations(inner.parameterized_components)?;
        let mode = mapping::plan_change::map_apply_mode(inner.apply_mode);
        mapping::plan_change::ensure_billing_cycle_applies(mode, target.billing_cycle)?;

        let result = self
            .services
            .preview_plan_change(
                subscription_id,
                tenant_id,
                target.clone(),
                component_params.clone(),
                Some(mode),
            )
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let timeline = self
            .services
            .plan_change_timeline_effect(
                actor,
                subscription_id,
                tenant_id,
                target,
                component_params,
                mode == meteroid_domain::subscription_changes::PlanChangeMode::Immediate,
            )
            .await
            .map_err(Into::<SubscriptionApiError>::into)?
            .map(mapping::timeline::effect_to_proto);

        let preview = result.preview;

        Ok(Response::new(PreviewPlanChangeResponse {
            matched: preview
                .matched
                .into_iter()
                .map(|m| {
                    meteroid_grpc::meteroid::api::subscriptions::v1::PlanChangeMatchedComponent {
                        product_id: m.product_id.as_base62(),
                        current_name: m.current_name,
                        new_name: m.new_name,
                        current_fee: Some(mapping::price_components::subscription_fee_to_grpc(
                            &m.current_fee,
                            m.current_period.as_billing_period_opt().unwrap_or_default(),
                        )),
                        current_period:
                            mapping::price_components::subscription_fee_billing_period_to_grpc(
                                m.current_period,
                            )
                            .into(),
                        new_fee: Some(mapping::price_components::subscription_fee_to_grpc(
                            &m.new_fee,
                            m.new_period.as_billing_period_opt().unwrap_or_default(),
                        )),
                        new_period:
                            mapping::price_components::subscription_fee_billing_period_to_grpc(
                                m.new_period,
                            )
                            .into(),
                        price_component_id: m.price_component_id.map(|id| id.as_proto()),
                    }
                })
                .collect(),
            added: preview
                .added
                .into_iter()
                .map(|a| {
                    meteroid_grpc::meteroid::api::subscriptions::v1::PlanChangeAddedComponent {
                        name: a.name,
                        fee: Some(mapping::price_components::subscription_fee_to_grpc(
                            &a.fee,
                            a.period.as_billing_period_opt().unwrap_or_default(),
                        )),
                        period: mapping::price_components::subscription_fee_billing_period_to_grpc(
                            a.period,
                        )
                        .into(),
                        price_component_id: a.price_component_id.map(|id| id.as_proto()),
                    }
                })
                .collect(),
            removed: preview
                .removed
                .into_iter()
                .map(|r| {
                    meteroid_grpc::meteroid::api::subscriptions::v1::PlanChangeRemovedComponent {
                        name: r.name,
                        current_fee: Some(mapping::price_components::subscription_fee_to_grpc(
                            &r.current_fee,
                            r.current_period.as_billing_period_opt().unwrap_or_default(),
                        )),
                        current_period:
                            mapping::price_components::subscription_fee_billing_period_to_grpc(
                                r.current_period,
                            )
                            .into(),
                    }
                })
                .collect(),
            effective_date: preview.effective_date.to_string(),
            proration: result
                .proration
                .as_ref()
                .map(mapping::plan_change::proration_summary_to_grpc),
            change_direction: mapping::plan_change::change_direction_to_string(
                result.change_direction,
            ),
            immediate_allowed: result.immediate_allowed,
            timeline,
            currency: result.currency,
            default_billing_cycle: result
                .default_billing_cycle
                .map(|alignment| mapping::plan_change::alignment_to_proto(alignment) as i32),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn cancel_plan_change(
        &self,
        request: Request<CancelPlanChangeRequest>,
    ) -> Result<Response<CancelPlanChangeResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;

        self.services
            .cancel_plan_change(actor, subscription_id, tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(CancelPlanChangeResponse {}))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn cancel_scheduled_event(
        &self,
        request: Request<CancelScheduledEventRequest>,
    ) -> Result<Response<CancelScheduledEventResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let event_id = common_domain::ids::ScheduledEventId::from_proto(inner.event_id)?;
        let subscription_id =
            common_domain::ids::SubscriptionId::from_proto(inner.subscription_id)?;

        self.services
            .cancel_scheduled_event(actor, event_id, subscription_id, tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(CancelScheduledEventResponse {}))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn preview_amendment(
        &self,
        request: Request<PreviewAmendmentRequest>,
    ) -> Result<Response<PreviewAmendmentResponse>, Status> {
        let tenant_id = request.tenant()?;
        let request_organization = request.organization()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;
        let amendment = mapping::amendment::map_amendment(
            inner.apply_mode,
            inner.component_changes,
            inner.add_on_changes,
        )?;
        self.ensure_amendment_allowed(request_organization, tenant_id, &amendment)
            .await?;

        let result = self
            .services
            .preview_amendment(subscription_id, tenant_id, amendment.clone())
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        let timeline = self
            .services
            .amendment_timeline_effect(actor, subscription_id, tenant_id, amendment)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?
            .map(mapping::timeline::effect_to_proto);

        // Needed to render the invoice previews (currency, period, plan name, net terms).
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let preview = result.preview;

        Ok(Response::new(PreviewAmendmentResponse {
            added_components: preview
                .component_added
                .into_iter()
                .map(added_component_to_grpc)
                .collect(),
            removed_components: preview
                .component_removed
                .into_iter()
                .map(removed_component_to_grpc)
                .collect(),
            added_add_ons: preview
                .addon_added
                .into_iter()
                .map(added_component_to_grpc)
                .collect(),
            removed_add_ons: preview
                .addon_removed
                .into_iter()
                .map(removed_component_to_grpc)
                .collect(),
            effective_date: preview.effective_date.to_string(),
            proration: result
                .proration
                .as_ref()
                .map(mapping::plan_change::proration_summary_to_grpc),
            change_direction: mapping::plan_change::change_direction_to_string(
                result.change_direction,
            ),
            adjustment_invoice: result.adjustment_invoice.map(|c| {
                let period = result
                    .adjustment_period
                    .clone()
                    .unwrap_or(meteroid_domain::Period {
                        start: preview.effective_date,
                        end: preview.effective_date,
                    });
                mapping::upcoming::computed_content_to_dated_proto(
                    c,
                    &details,
                    period.start,
                    (period.start, period.end),
                )
            }),
            credit_note: result
                .credit_note
                .map(|c| mapping::upcoming::computed_content_to_upcoming_proto(c, &details)),
            next_invoice: result.next_invoice.map(|c| {
                let after = meteroid_domain::SubscriptionDetails {
                    subscription: result.subscription_after.clone(),
                    ..details.clone()
                };
                mapping::upcoming::computed_content_to_upcoming_proto(c, &after)
            }),
            mrr: Some(MrrChange {
                before_cents: result.mrr_before_cents,
                after_cents: result.mrr_after_cents,
                delta_cents: result.mrr_after_cents - result.mrr_before_cents,
            }),
            timeline,
            later_phases: result
                .later_phases
                .into_iter()
                .map(mapping::amendment::later_phase_charge_to_grpc)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn list_charge_history(
        &self,
        request: Request<meteroid_grpc::meteroid::api::subscriptions::v1::ListChargeHistoryRequest>,
    ) -> Result<
        Response<meteroid_grpc::meteroid::api::subscriptions::v1::ListChargeHistoryResponse>,
        Status,
    > {
        let tenant_id = request.tenant()?;
        let subscription_id = SubscriptionId::from_proto(request.into_inner().subscription_id)?;
        let revisions = self
            .services
            .charge_history(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        Ok(Response::new(
            meteroid_grpc::meteroid::api::subscriptions::v1::ListChargeHistoryResponse {
                revisions: revisions
                    .iter()
                    .map(mapping::price_components::charge_revision_to_grpc)
                    .collect(),
            },
        ))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn apply_amendment(
        &self,
        request: Request<ApplyAmendmentRequest>,
    ) -> Result<Response<ApplyAmendmentResponse>, Status> {
        let tenant_id = request.tenant()?;
        let request_organization = request.organization()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;
        let amendment = mapping::amendment::map_amendment(
            inner.apply_mode,
            inner.component_changes,
            inner.add_on_changes,
        )?;
        self.ensure_amendment_allowed(request_organization, tenant_id, &amendment)
            .await?;

        match amendment.apply_mode {
            meteroid_domain::subscription_changes::PlanChangeMode::Immediate => {
                let result = self
                    .services
                    .apply_amendment_immediate(actor, subscription_id, tenant_id, amendment)
                    .await
                    .map_err(Into::<SubscriptionApiError>::into)?;

                Ok(Response::new(ApplyAmendmentResponse {
                    event_id: None,
                    effective_date: result.effective_date.to_string(),
                    invoice_id: result.adjustment_invoice_id.map(|id| id.to_string()),
                }))
            }
            meteroid_domain::subscription_changes::PlanChangeMode::EndOfPeriod => {
                let event = self
                    .services
                    .schedule_amendment(actor, subscription_id, tenant_id, amendment)
                    .await
                    .map_err(Into::<SubscriptionApiError>::into)?;
                let timezone_history = self
                    .subscription_timezone_history(tenant_id, subscription_id)
                    .await?;

                Ok(Response::new(ApplyAmendmentResponse {
                    event_id: Some(event.id.to_string()),
                    effective_date: timezone_history
                        .day_of(event.scheduled_time.and_utc())
                        .to_string(),
                    invoice_id: None,
                }))
            }
        }
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn cancel_amendment(
        &self,
        request: Request<CancelAmendmentRequest>,
    ) -> Result<Response<CancelAmendmentResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;

        self.services
            .cancel_amendment(actor, subscription_id, tenant_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(CancelAmendmentResponse {}))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn list_capacity_levels(
        &self,
        request: Request<ListCapacityLevelsRequest>,
    ) -> Result<Response<ListCapacityLevelsResponse>, Status> {
        use meteroid_grpc::meteroid::api::subscriptions::v1::{
            CapacityLevel, ComponentCapacityLevels,
        };

        let tenant_id = request.tenant()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;

        let components = self
            .services
            .list_capacity_levels(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?
            .into_iter()
            .map(|component| ComponentCapacityLevels {
                subscription_component_id: component.subscription_component_id.as_proto(),
                price_component_id: component.price_component_id.as_proto(),
                name: component.name,
                period: mapping::price_components::subscription_fee_billing_period_to_grpc(
                    component.period,
                )
                .into(),
                included: component.included,
                levels: component
                    .levels
                    .into_iter()
                    .map(|level| CapacityLevel {
                        price_id: level.price_id.as_proto(),
                        included: level.included,
                        rate: level.rate.to_string(),
                        overage_rate: level.overage_rate.to_string(),
                        current: level.current,
                    })
                    .collect(),
            })
            .collect();

        Ok(Response::new(ListCapacityLevelsResponse { components }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_upcoming_invoice(
        &self,
        request: Request<GetUpcomingInvoiceRequest>,
    ) -> Result<Response<GetUpcomingInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let forecast = self
            .services
            .upcoming_invoice_forecast(&details)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let target = match &forecast.change {
            Some(UpcomingChange::PlanChange { plan_version_id }) => Some(
                self.store
                    .get_plan_by_version_id(*plan_version_id, tenant_id)
                    .await
                    .map_err(Into::<SubscriptionApiError>::into)?,
            ),
            _ => None,
        };
        let new_plan_version = target
            .as_ref()
            .filter(|target| target.plan.id == details.subscription.plan_id)
            .and_then(|target| target.version.as_ref())
            .and_then(|version| u32::try_from(version.version).ok());
        let mut invoice = mapping::upcoming::forecast_to_upcoming_proto(
            forecast,
            &details,
            target.map(|target| target.plan.name),
        )?;
        invoice.new_plan_version = new_plan_version;

        Ok(Response::new(GetUpcomingInvoiceResponse {
            invoice: Some(invoice),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_usage(
        &self,
        request: Request<GetSubscriptionUsageRequest>,
    ) -> Result<Response<GetSubscriptionUsageResponse>, Status> {
        let tenant_id = request.tenant()?;
        let subscription_id = SubscriptionId::from_proto(request.into_inner().subscription_id)?;

        let usage = self
            .services
            .get_subscription_usage(tenant_id, subscription_id, common_clock::now().naive_utc())
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(mapping::usage::usage_to_server(&usage)))
    }

    #[tracing::instrument(skip_all, fields(customer_id = %request.get_ref().customer_id))]
    async fn list_unattributed_usage(
        &self,
        request: Request<ListUnattributedUsageRequest>,
    ) -> Result<Response<ListUnattributedUsageResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();
        let customer_id = CustomerId::from_proto(&inner.customer_id)?;
        let timezone_history = self
            .customer_timezone_history(tenant_id, &inner.customer_id)
            .await?;
        let (default_from, default_to) = meteroid_domain::unattributed_default_range(
            timezone_history.day_of(common_clock::now()),
        );
        let from = chrono::NaiveDate::from_proto_opt(inner.from)?.unwrap_or(default_from);
        let to = chrono::NaiveDate::from_proto_opt(inner.to)?.unwrap_or(default_to);

        let usage = self
            .services
            .unattributed_usage(
                tenant_id,
                customer_id,
                timezone_history.start_of(from).naive_utc(),
                timezone_history.start_of(to).naive_utc(),
            )
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(ListUnattributedUsageResponse {
            from: from.as_proto(),
            to: to.as_proto(),
            usage: usage
                .into_iter()
                .map(mapping::subscriptions::unattributed_usage_to_proto)
                .collect(),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_component_usage(
        &self,
        request: Request<GetSubscriptionComponentUsageRequest>,
    ) -> Result<Response<GetSubscriptionComponentUsageResponse>, Status> {
        let tenant_id = request.tenant()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(inner.subscription_id)?;
        let metric_id = BillableMetricId::from_proto(inner.metric_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        let period = meteroid_grpc_mapping::shared::usage::resolve_usage_period(
            inner.start_date.as_ref(),
            inner.end_date.as_ref(),
            &details.subscription,
        )?;

        let usage = self
            .services
            .get_subscription_component_usage(&details, metric_id, period)
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;

        Ok(Response::new(mapping::upcoming::windowed_usage_to_proto(
            usage,
        )))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_minimum_progress(
        &self,
        request: Request<GetSubscriptionMinimumProgressRequest>,
    ) -> Result<Response<GetSubscriptionMinimumProgressResponse>, Status> {
        let tenant_id = request.tenant()?;
        let subscription_id = SubscriptionId::from_proto(request.into_inner().subscription_id)?;
        let progress = self
            .services
            .subscription_minimum_progress(
                tenant_id,
                subscription_id,
                common_clock::now().naive_utc(),
            )
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        Ok(Response::new(GetSubscriptionMinimumProgressResponse {
            progress: progress.map(|p| SubscriptionMinimumProgress {
                currency: p.currency,
                period_start: p.period_start.format("%Y-%m-%d").to_string(),
                period_end: p.period_end.format("%Y-%m-%d").to_string(),
                minimum: p.minimum_minor,
                counted_to_date: p.counted_to_date_minor,
                projected: p.projected_minor,
                projected_shortfall: p.projected_shortfall_minor,
                elapsed: p.elapsed,
                scope_product_names: p.scope_product_names,
            }),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_receivables(
        &self,
        request: Request<GetSubscriptionReceivablesRequest>,
    ) -> Result<Response<GetSubscriptionReceivablesResponse>, Status> {
        let tenant_id = request.tenant()?;
        // Invoice amounts follow the invoices area, as on the customer summary.
        if !caller_permissions(&request).contains(Permission::InvoicesRead) {
            return Ok(Response::new(GetSubscriptionReceivablesResponse {
                receivables: None,
            }));
        }
        let subscription_id = SubscriptionId::from_proto(request.into_inner().subscription_id)?;
        let r = self
            .services
            .subscription_receivables(tenant_id, subscription_id, common_clock::now().naive_utc())
            .await
            .map_err(Into::<SubscriptionApiError>::into)?;
        Ok(Response::new(GetSubscriptionReceivablesResponse {
            receivables: Some(SubscriptionReceivables {
                processing_amount: r.processing_minor,
                processing_count: r.processing_count,
                currency: r.currency,
                open_amount: r.open_minor,
                open_count: r.open_count,
                overdue_amount: r.overdue_minor,
                overdue_count: r.overdue_count,
                next_due_at: r.next_due_at.as_proto(),
                oldest_overdue: r.oldest_overdue.map(|o| OverdueInvoice {
                    invoice_id: o.invoice_id.as_proto(),
                    invoice_number: o.invoice_number,
                    amount_due: o.amount_due_minor,
                    due_at: o.due_at.as_proto(),
                    days_past_due: o.days_past_due,
                    last_failure_at: o.last_failure_at.as_proto(),
                    last_failure_reason: o.last_failure_reason,
                    next_retry_at: o.next_retry_at.as_proto(),
                }),
                last_failure_at: r.last_failure_at.as_proto(),
                last_failure_reason: r.last_failure_reason,
                last_failure_invoice_id: r.last_failure_invoice_id.map(|id| id.as_proto()),
                next_retry_at: r.next_retry_at.as_proto(),
                pending_credit: r
                    .pending_credit
                    .into_iter()
                    .map(|c| PendingInvoiceCredit {
                        invoice_id: c.invoice_id.as_proto(),
                        invoice_number: c.invoice_number,
                        currency: c.denomination,
                        credit_unit_id: c.credit_unit_id.map(|id| id.as_proto()),
                        amount: c.amount_minor,
                    })
                    .collect(),
            }),
        }))
    }
}
