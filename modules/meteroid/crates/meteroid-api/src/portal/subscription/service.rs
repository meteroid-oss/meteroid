use crate::portal::subscription::PortalSubscriptionServiceComponents;
use crate::portal::subscription::error::PortalSubscriptionApiError;
use common_domain::ids::{BillableMetricId, SubscriptionId};
use common_domain::timezone_history::TimezoneHistory;
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_app::conversions::ProtoConv;
use meteroid_domain::enums::ScheduledEventTypeEnum;
use meteroid_domain::portal_policy::PortalAction;
use meteroid_domain::subscription_components::{SubscriptionComponent, SubscriptionFee};
use meteroid_grpc::meteroid::api::subscriptions::v1 as sub_proto;
use meteroid_grpc::meteroid::portal::subscription::v1::portal_subscription_service_server::PortalSubscriptionService;
use meteroid_grpc::meteroid::portal::subscription::v1::*;
use meteroid_grpc_mapping::portal_subscription::{fee_to_proto as map_fee, scheduled_seats};
use meteroid_store::repositories::CreditUnitsInterface;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use tonic::{Request, Response, Status};

fn fee_type_priority(fee: &SubscriptionFee) -> Option<u8> {
    match fee {
        SubscriptionFee::Rate { .. } => Some(0),
        SubscriptionFee::Slot { .. } => Some(1),
        SubscriptionFee::Capacity { .. } => Some(2),
        _ => None,
    }
}

fn pick_headline_fee(components: &[SubscriptionComponent]) -> Option<ComponentFee> {
    components
        .iter()
        .filter_map(|c| fee_type_priority(&c.fee).map(|p| (p, c)))
        .min_by_key(|(p, _)| *p)
        .map(|(_, c)| map_fee(&c.fee, &c.period))
}

#[tonic::async_trait]
impl PortalSubscriptionService for PortalSubscriptionServiceComponents {
    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_details(
        &self,
        request: Request<GetSubscriptionDetailsRequest>,
    ) -> Result<Response<GetSubscriptionDetailsResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // Verify customer owns this subscription
        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let policy = self.policies.of(tenant_id, details.subscription.id).await?;
        let can_change_plan = self
            .self_service
            .access(tenant_id, &details, &policy)
            .await?
            .change_plan;
        let price_changes = meteroid_store::services::rollouts::pending_price_changes(
            &self.store,
            tenant_id,
            subscription_id,
        )
        .await
        .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let mut headline_fee = pick_headline_fee(&details.price_components);
        self.label_fee_units(tenant_id, headline_fee.iter_mut().collect())
            .await?;

        let online_payment_enabled = self.collects_online(tenant_id, &details).await?;

        let plan_inputs = self
            .services
            .portal_plan_inputs(tenant_id, &[subscription_id])
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?
            .remove(&subscription_id)
            .unwrap_or_default();
        let credit_units = self
            .store
            .get_credit_units_by_ids(
                tenant_id,
                crate::portal::pricing::plan_credit_unit_ids(&plan_inputs),
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        let plan_price = crate::portal::pricing::subscription_plan_price(
            &details.subscription.currency,
            details.subscription.period,
            details.subscription.current_period_start,
            &plan_inputs,
            &credit_units,
        )?;

        let trial = self
            .services
            .customer_trial(tenant_id, &details)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?
            .map(|trial| portal_trial_to_proto(trial, &details.subscription.timezone_history));

        let contract_ends_on = self
            .services
            .contract_ends_on(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?
            .map(|date| date.as_proto());

        let contract = self
            .services
            .get_subscription_term(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;
        let contract = match contract {
            None => None,
            Some(term) => {
                use meteroid_domain::subscription_phases::{MilestoneDue, MilestoneState};
                let milestones = self
                    .services
                    .list_subscription_milestones(tenant_id, subscription_id)
                    .await
                    .map_err(Into::<PortalSubscriptionApiError>::into)?
                    .into_iter()
                    .filter(|m| !matches!(m.state, MilestoneState::Waived { .. }))
                    .map(|m| PortalMilestone {
                        label: m.label,
                        amount_subunit: m.amount_subunit,
                        due_on: match m.due {
                            MilestoneDue::Date { date } => Some(date.as_proto()),
                            MilestoneDue::Signature | MilestoneDue::Event => None,
                        },
                        billed: matches!(m.state, MilestoneState::Billed { .. }),
                    })
                    .collect();
                Some(PortalContract {
                    term_end: term.term_end.as_proto(),
                    auto_renew: term.auto_renew,
                    opt_out_deadline: (term.auto_renew && term.notice_days > 0)
                        .then(|| term.notice_cutoff.as_proto()),
                    milestones,
                })
            }
        };

        let cancel_returns_to = self
            .services
            .cancel_returns_to(tenant_id, details.subscription.plan_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let subscription = SubscriptionDetails {
            cancel_returns_to,
            permissions: Some(meteroid_grpc_mapping::portal_policy::actions_to_proto(
                policy.actions(),
            )),
            contract,
            contract_ends_on,
            trial,
            id: details.subscription.id.as_proto(),
            plan_name: details.subscription.plan_name.clone(),
            plan_id: details.subscription.plan_id.as_proto(),
            plan_version_id: details.subscription.plan_version_id.as_proto(),
            status: format!("{:?}", details.subscription.status),
            current_period_end: details
                .subscription
                .current_period_end
                .map(|d| d.as_proto()),
            headline_fee,
            currency: details.subscription.currency.clone(),
            can_change_plan,
            pending_event: match price_changes.into_iter().next() {
                // A rollout's change reads as the new prices it sets.
                Some(change)
                    if details
                        .pending_events
                        .first()
                        .is_none_or(|e| change.change_ids.contains(&e.id)) =>
                {
                    Some(PendingEvent {
                        id: change
                            .change_ids
                            .first()
                            .map(|id| id.as_proto())
                            .unwrap_or_default(),
                        event_type: PendingEventType::PriceChange.into(),
                        scheduled_date: change.on.as_proto(),
                        new_plan_name: change.plan_name,
                        cancel_reason: None,
                        customer_cancellable: false,
                        amendment_summary: None,
                        price_changes: change
                            .lines
                            .into_iter()
                            .map(|line| PriceChangeLine {
                                name: line.name,
                                current: line.current.map(|d| d.normalize().to_string()),
                                new: line.new.map(|d| d.normalize().to_string()),
                                usage: line.usage,
                            })
                            .collect(),
                    })
                }
                _ => details.pending_events.into_iter().next().map(|e| {
                    let event_type = match e.event_type {
                        ScheduledEventTypeEnum::ApplyPlanChange => PendingEventType::PlanChange,
                        ScheduledEventTypeEnum::CancelSubscription => PendingEventType::Cancel,
                        ScheduledEventTypeEnum::ApplyAmendment
                        | ScheduledEventTypeEnum::ApplyPhase => PendingEventType::Amendment,
                    };
                    let customer_cancellable = e.customer_initiated;
                    let amendment_summary =
                        e.amendment_summary.map(|s| sub_proto::AmendmentSummary {
                            added_component_names: s.added_component_names,
                            removed_component_names: s.removed_component_names,
                            added_add_on_names: s.added_add_on_names,
                            removed_add_on_names: s.removed_add_on_names,
                        });
                    PendingEvent {
                        id: e.id.as_proto(),
                        event_type: event_type.into(),
                        scheduled_date: e.scheduled_date.as_proto(),
                        new_plan_name: e.new_plan_name,
                        cancel_reason: e.cancel_reason,
                        customer_cancellable,
                        amendment_summary,
                        price_changes: Vec::new(),
                    }
                }),
            },
            online_payment_enabled,
            plan_price: Some(plan_price),
            option_name: details.plan_option.as_ref().map(|o| o.name.clone()),
        };

        Ok(Response::new(GetSubscriptionDetailsResponse {
            subscription: Some(subscription),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn cancel_scheduled_event(
        &self,
        request: Request<CancelScheduledEventRequest>,
    ) -> Result<Response<CancelScheduledEventResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let event_id = common_domain::ids::ScheduledEventId::from_proto(&inner.event_id)?;

        // Verify ownership
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        self.services
            .cancel_scheduled_event(
                common_domain::actor::Actor::Customer { id: customer_id },
                event_id,
                subscription_id,
                tenant_id,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(Response::new(CancelScheduledEventResponse {}))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn cancel_subscription(
        &self,
        request: Request<CancelSubscriptionRequest>,
    ) -> Result<Response<CancelSubscriptionResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        // Verify ownership
        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }
        self.policies
            .ensure(tenant_id, details.subscription.id, PortalAction::Cancel)
            .await?;

        let effective_at = if inner.at_contract_end {
            let ends_on = self
                .services
                .contract_ends_on(tenant_id, subscription_id)
                .await
                .map_err(Into::<PortalSubscriptionApiError>::into)?
                .ok_or_else(|| {
                    Status::failed_precondition(
                        "The subscription can be cancelled at the end of its billing period",
                    )
                })?;
            CancellationEffectiveAt::Date(ends_on)
        } else {
            CancellationEffectiveAt::EndOfBillingPeriod
        };

        self.services
            .cancel_subscription(
                common_domain::actor::Actor::Customer { id: customer_id },
                subscription_id,
                tenant_id,
                inner.reason,
                effective_at,
            )
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        // Surface the resulting effective date and, for end-of-period
        // cancellations, the scheduled event id so the customer can un-cancel.
        let refreshed = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let cancel_event = refreshed
            .pending_events
            .into_iter()
            .find(|e| e.event_type == ScheduledEventTypeEnum::CancelSubscription);

        let (effective_date, scheduled_event_id) = match cancel_event {
            Some(e) => (e.scheduled_date.as_proto(), Some(e.id.to_string())),
            None => (
                refreshed
                    .subscription
                    .timezone_history
                    .day_of(common_clock::now())
                    .as_proto(),
                None,
            ),
        };

        Ok(Response::new(CancelSubscriptionResponse {
            effective_date,
            scheduled_event_id,
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_upcoming_invoice(
        &self,
        request: Request<GetUpcomingInvoiceRequest>,
    ) -> Result<Response<GetUpcomingInvoiceResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let forecast = self
            .services
            .upcoming_invoice_forecast(&details)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let invoice = crate::portal::upcoming::upcoming_invoice_view(
            &self.store,
            &details,
            forecast.invoice_date,
            forecast.content,
            forecast.credit_estimate_shared,
            &forecast.billed_first,
        )
        .await?;

        Ok(Response::new(GetUpcomingInvoiceResponse {
            invoice: Some(invoice),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn get_subscription_component_usage(
        &self,
        request: Request<GetSubscriptionComponentUsageRequest>,
    ) -> Result<Response<GetSubscriptionComponentUsageResponse>, Status> {
        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;
        let metric_id = BillableMetricId::from_proto(&inner.metric_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let period = meteroid_grpc_mapping::shared::usage::resolve_usage_period(
            inner.start_date.as_ref(),
            inner.end_date.as_ref(),
            &details.subscription,
        )?;

        let usage = self
            .services
            .get_subscription_component_usage(&details, metric_id, period)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        Ok(Response::new(GetSubscriptionComponentUsageResponse {
            data_points: usage
                .data
                .into_iter()
                .map(|point| PortalUsageDataPoint {
                    window_start: point.window_start.to_string(),
                    window_end: point.window_end.to_string(),
                    value: point.value.to_string(),
                    dimensions: point.dimensions,
                })
                .collect(),
            period_start: usage.period.start.as_proto(),
            period_end: usage.period.end.as_proto(),
        }))
    }

    #[tracing::instrument(skip_all, fields(subscription_id = %request.get_ref().subscription_id))]
    async fn list_adjustable_components(
        &self,
        request: Request<ListAdjustableComponentsRequest>,
    ) -> Result<Response<ListAdjustableComponentsResponse>, Status> {
        use meteroid_store::repositories::subscriptions::slots::SubscriptionSlotsInterfaceAuto;

        let tenant_id = request.tenant()?;
        let customer_id = request.portal_resource()?.customer()?;
        let inner = request.into_inner();

        let subscription_id = SubscriptionId::from_proto(&inner.subscription_id)?;

        let details = self
            .store
            .get_subscription_details(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        if details.subscription.customer_id != customer_id {
            return Err(PortalSubscriptionApiError::Unauthorized.into());
        }

        let policy = self.policies.of(tenant_id, details.subscription.id).await?;
        let access = self
            .self_service
            .access(tenant_id, &details, &policy)
            .await?;
        let mut levels = self
            .services
            .list_capacity_levels(tenant_id, subscription_id)
            .await
            .map_err(Into::<PortalSubscriptionApiError>::into)?;

        let currency = details.subscription.currency.clone();

        let mut components: Vec<AdjustableComponent> = Vec::new();
        // Charges counting one quantity share its count: it is listed once, by its first charge.
        let mut listed_quantities: Vec<common_domain::ids::ManagedQuantityId> = Vec::new();
        for component in &details.price_components {
            let Some(price_component_id) = component.price_component_id else {
                continue;
            };
            match &component.fee {
                SubscriptionFee::Slot {
                    unit,
                    quantity_id,
                    min_slots,
                    max_slots,
                    initial_slots,
                    ..
                } => {
                    if let Some(quantity) = quantity_id {
                        if listed_quantities.contains(quantity) {
                            continue;
                        }
                        listed_quantities.push(*quantity);
                    }
                    // Live seat count of its quantity; fall back to the fee's initial_slots when
                    // no transactions exist yet.
                    let current = match quantity_id {
                        Some(quantity) => self
                            .store
                            .get_active_slots_value(tenant_id, subscription_id, *quantity, None)
                            .await
                            .map(|v| v as i64)
                            .unwrap_or(*initial_slots as i64),
                        None => *initial_slots as i64,
                    };

                    let scheduled = match quantity_id {
                        Some(quantity) => {
                            scheduled_seats(
                                &self.store,
                                tenant_id,
                                subscription_id,
                                *quantity,
                                current,
                                &details.subscription.timezone_history,
                            )
                            .await?
                        }
                        None => None,
                    };
                    components.push(AdjustableComponent {
                        component_id: price_component_id.as_proto(),
                        name: component.name.clone(),
                        kind: "seats".to_string(),
                        current,
                        min: min_slots.map(|m| m as i64),
                        max: max_slots.map(|m| m as i64),
                        unit: Some(unit.clone()),
                        currency: currency.clone(),
                        unit_fee: Some(map_fee(&component.fee, &component.period)),
                        levels: vec![],
                        add_on_id: None,
                        scheduled,
                        counts_money: false,
                    });
                }
                SubscriptionFee::Capacity {
                    included,
                    metric_id,
                    ..
                } => {
                    // What its units count, as its metric names them.
                    let metric = details
                        .metrics
                        .iter()
                        .find(|metric| metric.id == *metric_id);
                    let unit = metric.and_then(|metric| metric.unit_plural.clone());
                    let counts_money = metric.is_some_and(|metric| metric.measure.is_money());
                    // Its levels, when the plan sells several: the customer moves between them
                    // with ChangeLevel (R-135).
                    let cell = levels
                        .iter()
                        .position(|l| l.subscription_component_id == component.id)
                        .map(|i| levels.swap_remove(i))
                        .filter(|cell| cell.levels.len() > 1)
                        .map(|cell| cell.levels)
                        .unwrap_or_default();
                    components.push(AdjustableComponent {
                        component_id: price_component_id.as_proto(),
                        name: component.name.clone(),
                        kind: "capacity".to_string(),
                        current: *included as i64,
                        min: None,
                        max: None,
                        unit,
                        currency: currency.clone(),
                        unit_fee: Some(map_fee(&component.fee, &component.period)),
                        levels: cell
                            .iter()
                            .map(|level| CapacityLevel {
                                price_id: level.price_id.as_proto(),
                                included: level.included,
                                fee: Some(map_fee(
                                    &level_fee(&component.fee, level),
                                    &component.period,
                                )),
                                overage_rate: level.overage_rate.to_string(),
                                current: level.current,
                            })
                            .collect(),
                        add_on_id: None,
                        scheduled: None,
                        counts_money,
                    });
                }
                _ => continue,
            }
        }

        // Add-ons charging per seat, their quantity not listed by a plan charge already.
        for add_on in &details.add_ons {
            let SubscriptionFee::Slot {
                unit,
                quantity_id: Some(quantity),
                min_slots,
                max_slots,
                initial_slots,
                ..
            } = &add_on.fee
            else {
                continue;
            };
            if listed_quantities.contains(quantity) {
                continue;
            }
            listed_quantities.push(*quantity);
            let current = self
                .store
                .get_active_slots_value(tenant_id, subscription_id, *quantity, None)
                .await
                .map(|v| v as i64)
                .unwrap_or(*initial_slots as i64);
            let scheduled = scheduled_seats(
                &self.store,
                tenant_id,
                subscription_id,
                *quantity,
                current,
                &details.subscription.timezone_history,
            )
            .await?;
            components.push(AdjustableComponent {
                component_id: String::new(),
                name: add_on.name.clone(),
                kind: "seats".to_string(),
                current,
                min: min_slots.map(|m| m as i64),
                max: max_slots.map(|m| m as i64),
                unit: Some(unit.clone()),
                currency: currency.clone(),
                unit_fee: Some(map_fee(&add_on.fee, &add_on.period)),
                levels: vec![],
                add_on_id: Some(add_on.add_on_id.as_proto()),
                scheduled,
                counts_money: false,
            });
        }

        self.label_fee_units(
            tenant_id,
            components
                .iter_mut()
                .flat_map(|component| {
                    component.unit_fee.as_mut().into_iter().chain(
                        component
                            .levels
                            .iter_mut()
                            .filter_map(|level| level.fee.as_mut()),
                    )
                })
                .collect(),
        )
        .await?;

        Ok(Response::new(ListAdjustableComponentsResponse {
            components,
            can_self_serve: access.change_quantities,
            // Reserved for a future per-plan policy flag; downgrades are always
            // allowed (deferred to period end) for now.
            allow_downgrade: true,
            level_downgrade: access.level_downgrade,
            invoices_reviewed: !details.subscription.auto_advance_invoices,
            can_change_level: access.change_level,
        }))
    }
}

/// A usage-levels charge's fee at `level`: its current fee, repriced.
fn level_fee(
    current: &SubscriptionFee,
    level: &meteroid_domain::subscription_amendment::CapacityLevel,
) -> SubscriptionFee {
    match current {
        SubscriptionFee::Capacity {
            metric_id,
            credit_unit,
            ..
        } => SubscriptionFee::Capacity {
            rate: level.rate,
            included: level.included,
            overage_rate: level.overage_rate,
            metric_id: *metric_id,
            credit_unit: credit_unit.clone(),
        },
        other => other.clone(),
    }
}

impl PortalSubscriptionServiceComponents {
    /// Whether the subscription's payment can be taken online now: checkout is offered only then.
    async fn collects_online(
        &self,
        tenant_id: common_domain::ids::TenantId,
        details: &meteroid_domain::SubscriptionDetails,
    ) -> Result<bool, Status> {
        self.services
            .collects_online(
                tenant_id,
                details.subscription.payment_methods_config.as_ref(),
                &details.customer,
            )
            .await
            .map_err(|e| PortalSubscriptionApiError::from(e).into())
    }

    async fn label_fee_units(
        &self,
        tenant_id: common_domain::ids::TenantId,
        fees: Vec<&mut ComponentFee>,
    ) -> Result<(), Status> {
        meteroid_grpc_mapping::portal_subscription::label_fee_units(&self.store, tenant_id, fees)
            .await
    }
}

fn portal_trial_to_proto(
    trial: meteroid_domain::trials::CustomerTrial,
    timezone_history: &TimezoneHistory,
) -> meteroid_grpc::meteroid::portal::subscription::v1::PortalTrial {
    use meteroid_grpc::meteroid::portal::subscription::v1::{
        PortalAfterTrial, PortalAfterTrialAmount, PortalTrial, PortalTrialInvoice,
    };
    PortalTrial {
        ends_on: trial.ends_on.as_proto(),
        status: crate::subscriptions::trial::status_to_proto(trial.status) as i32,
        after_trial: trial.after_trial.map(|after| PortalAfterTrial {
            currency: after.currency,
            starts_on: after.starts_on.as_proto(),
            recurring: after
                .recurring
                .into_iter()
                .map(|entry| PortalAfterTrialAmount {
                    amount: entry.amount,
                    interval: crate::domain_mapping::billing_period::to_proto(entry.period) as i32,
                })
                .collect(),
        }),
        has_payment_method: trial.has_payment_method,
        payment_method: trial.payment_method,
        ended_on: trial.ended_on.map(|on| on.as_proto()),
        invoice_to_pay: trial.invoice_to_pay.map(|invoice| PortalTrialInvoice {
            invoice_id: invoice.invoice_id.as_proto(),
            invoice_number: invoice.invoice_number,
            amount_due: invoice.amount_due,
            currency: invoice.currency,
            due_date: invoice
                .due_at
                .map(|at| timezone_history.day_of(at.and_utc()).as_proto()),
        }),
    }
}
