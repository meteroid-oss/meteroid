use crate::currencies;
use crate::entitlements::mapping::entitlement_to_rest;
use crate::subscriptions::model::{
    AppliedCoupon, AppliedCouponDetailed, Coupon, CreateSubscriptionAddOn,
    CreateSubscriptionComponents, PendingScheduledEvent, ScheduledEventType, Subscription,
    SubscriptionAddOnCustomization, SubscriptionCreateRequest, SubscriptionDetails,
    SubscriptionUpdateRequest,
};
use chrono::NaiveDate;
use common_domain::ids::{
    AliasOr, CouponId, CustomerId, PlanOptionId, PlanVersionId, ResourceId, SubscriptionId,
};
use meteroid_app::errors::RestApiError;
use meteroid_store::domain;
use meteroid_store::domain::enums::ScheduledEventTypeEnum;
use meteroid_store::domain::{CreateSubscription, SubscriptionNew, SubscriptionPatch};

pub fn domain_to_rest(s: domain::Subscription) -> Result<Subscription, RestApiError> {
    Ok(Subscription {
        id: s.id,
        customer_id: s.customer_id,
        customer_name: s.customer_name,
        customer_alias: s.customer_alias,
        billing_day_anchor: s.billing_day_anchor as i16,
        currency: currencies::mapping::from_str(s.currency.as_str())?,
        plan_id: s.plan_id,
        plan_name: s.plan_name,
        plan_description: s.plan_description,
        plan_version_id: s.plan_version_id,
        plan_version: s.version,
        status: s.status.into(),
        start_date: s.start_date,
        end_date: s.end_date,
        billing_start_date: s.billing_start_date,
        current_period_start: s.current_period_start,
        current_period_end: s.current_period_end,
        trial_duration: s.trial_duration,
        net_terms: s.net_terms,
        invoice_memo: s.invoice_memo,
        mrr_cents: s.mrr_cents,
        period: s.period.into(),
        created_at: s.created_at.into(),
        activated_at: s.activated_at.map(Into::into),
        purchase_order: s.purchase_order,
        tax_inclusive: s.tax_inclusive,
        auto_advance_invoices: s.auto_advance_invoices,
        charge_automatically: s.charge_automatically,
        payment_methods_config: s.payment_methods_config.map(Into::into),
        custom_properties: s.custom_properties,
        plan_option_id: s.plan_option_id,
        resource_id: s.resource_id,
        usage_filter: None,
        usage_filter_effective_from: None,
    })
}

pub fn domain_to_rest_details(
    s: domain::SubscriptionDetails,
) -> Result<SubscriptionDetails, RestApiError> {
    let components = s.price_components.into_iter().map(|c| c.into()).collect();

    let add_ons = s.add_ons.into_iter().map(|a| a.into()).collect();

    let applied_coupons = s
        .applied_coupons
        .into_iter()
        .filter(|applied| !applied.coupon.is_grant_definition())
        .map(domain_applied_coupon_to_rest)
        .collect::<Result<Vec<_>, _>>()?;

    let minimum_commitment = s.minimum.as_ref().map(|m| {
        crate::plans::mapping::subscription_minimum_to_rest(m, s.subscription.currency.as_str())
    });

    let pending_events = pending_events_to_rest(s.pending_events);
    let scheduled_cancellation_date = scheduled_cancellation_date(&pending_events);

    Ok(SubscriptionDetails {
        id: s.subscription.id,
        customer_id: s.subscription.customer_id,
        customer_name: s.subscription.customer_name,
        customer_alias: s.subscription.customer_alias,
        billing_day_anchor: s.subscription.billing_day_anchor as i16,
        currency: currencies::mapping::from_str(s.subscription.currency.as_str())?,
        plan_id: s.subscription.plan_id,
        plan_name: s.subscription.plan_name,
        plan_version_id: s.subscription.plan_version_id,
        plan_version: s.subscription.version,
        plan_option_id: s.subscription.plan_option_id,
        status: s.subscription.status.into(),
        start_date: s.subscription.start_date,
        end_date: s.subscription.end_date,
        billing_start_date: s.subscription.billing_start_date,
        current_period_start: s.subscription.current_period_start,
        current_period_end: s.subscription.current_period_end,
        trial_duration: s.subscription.trial_duration,
        net_terms: s.subscription.net_terms,
        invoice_memo: s.subscription.invoice_memo,
        mrr_cents: s.subscription.mrr_cents,
        period: s.subscription.period.into(),
        created_at: s.subscription.created_at.into(),
        activated_at: s.subscription.activated_at.map(Into::into),
        purchase_order: s.subscription.purchase_order,
        tax_inclusive: s.subscription.tax_inclusive,
        auto_advance_invoices: s.subscription.auto_advance_invoices,
        charge_automatically: s.subscription.charge_automatically,
        payment_methods_config: s.subscription.payment_methods_config.map(Into::into),
        components,
        add_ons,
        applied_coupons,
        checkout_url: s.checkout_url,
        entitlements: s
            .entitlements
            .into_iter()
            .map(entitlement_to_rest)
            .collect(),
        minimum_commitment,
        custom_properties: s.subscription.custom_properties,
        resource_id: s.subscription.resource_id,
        usage_filter: None,
        usage_filter_effective_from: None,
        warnings: Vec::new(),
        metrics_not_attributed: Vec::new(),
        pending_events,
        scheduled_cancellation_date,
    })
}

/// `details` with what the subscription is sold with, by the metrics' event codes.
pub fn with_warnings(
    details: SubscriptionDetails,
    warnings: domain::SaleWarnings,
) -> SubscriptionDetails {
    SubscriptionDetails {
        warnings: warnings.codes,
        metrics_not_attributed: warnings
            .metrics_not_attributed
            .into_iter()
            .map(|m| m.code)
            .collect(),
        ..details
    }
}

pub fn pending_events_to_rest(
    events: Vec<domain::subscriptions::PendingScheduledEvent>,
) -> Vec<PendingScheduledEvent> {
    events
        .into_iter()
        .map(|e| PendingScheduledEvent {
            id: e.id,
            event_type: match e.event_type {
                ScheduledEventTypeEnum::ApplyPlanChange => ScheduledEventType::PlanChange,
                ScheduledEventTypeEnum::CancelSubscription => ScheduledEventType::Cancel,
                ScheduledEventTypeEnum::ApplyAmendment => ScheduledEventType::Amendment,
                // v1 names a phase's dated terms as the amendment they are (v2: `phase`).
                ScheduledEventTypeEnum::ApplyPhase => ScheduledEventType::Amendment,
            },
            scheduled_date: e.scheduled_date,
            cancel_reason: e.cancel_reason,
            customer_initiated: e.customer_initiated,
            new_plan_name: e.new_plan_name,
            new_plan_version_id: e.new_plan_version_id,
        })
        .collect()
}

pub fn scheduled_cancellation_date(events: &[PendingScheduledEvent]) -> Option<NaiveDate> {
    events
        .iter()
        .find(|e| e.event_type == ScheduledEventType::Cancel)
        .map(|e| e.scheduled_date)
}

fn domain_applied_coupon_to_rest(
    ac: domain::AppliedCouponDetailed,
) -> Result<AppliedCouponDetailed, RestApiError> {
    let coupon = domain_coupon_to_rest(ac.coupon)?;
    let applied_coupon = AppliedCoupon {
        id: ac.applied_coupon.id,
        coupon_id: ac.applied_coupon.coupon_id,
        is_active: ac.applied_coupon.is_active,
        applied_amount: ac.applied_coupon.applied_amount,
        applied_count: ac.applied_coupon.applied_count,
        last_applied_at: ac.applied_coupon.last_applied_at.map(Into::into),
        created_at: ac.applied_coupon.created_at.into(),
    };

    Ok(AppliedCouponDetailed {
        coupon,
        applied_coupon,
    })
}

fn domain_coupon_to_rest(c: domain::coupons::Coupon) -> Result<Coupon, RestApiError> {
    // I39: an applied coupon always names a coupon with its own discount.
    let discount = crate::coupons::mapping::coupon_discount_to_rest(
        c.discount.as_ref().ok_or(RestApiError::StoreError)?,
    );

    Ok(Coupon {
        id: c.id,
        code: c.code,
        description: c.description,
        discount,
        expires_at: c.expires_at.map(Into::into),
        redemption_limit: c.redemption_limit,
        recurring_value: c.recurring_value,
        duration_months: c.duration_months,
        reusable: c.reusable,
        disabled: c.disabled,
    })
}

/// An option named by id when the text is one, else by alias; blank: none asked.
pub fn option_ref_from_rest(option: Option<String>) -> Option<domain::plan_options::PlanOptionRef> {
    use domain::plan_options::PlanOptionRef;
    let option = option?.trim().to_string();
    if option.is_empty() {
        return None;
    }
    Some(match option.parse::<AliasOr<PlanOptionId>>() {
        Ok(AliasOr::Id(id)) => PlanOptionRef::Id(id),
        _ => PlanOptionRef::Alias(option),
    })
}

pub fn rest_to_domain_create_request(
    resolved_plan_version_id: PlanVersionId,
    resolved_customer_id: CustomerId,
    resolved_coupon_ids: Option<Vec<CouponId>>,
    sub: SubscriptionCreateRequest,
) -> Result<CreateSubscription, RestApiError> {
    if sub.usage_filter.is_some() {
        return Err(usage_filter_replaced());
    }
    let converted = CreateSubscription {
        subscription: SubscriptionNew {
            plan_version_id: resolved_plan_version_id,
            customer_id: resolved_customer_id,
            // v1's days: the plan's trial when absent, none at 0, else its days with the plan's
            // trial's freeness and features.
            offer: Default::default(),
            trial: meteroid_store::domain::trials::TrialRequest::from_days(sub.trial_days, None),
            start_date: sub.start_date,
            end_date: sub.end_date,
            billing_day_anchor: sub.billing_day_anchor,
            net_terms: sub.net_terms,
            invoice_memo: sub.invoice_memo,
            activation_condition: sub.activation_condition.into(),
            purchase_order: sub.purchase_order,
            auto_advance_invoices: sub.auto_advance_invoices.unwrap_or(true),
            charge_automatically: sub.charge_automatically.unwrap_or(true),
            backdate_invoices: sub.backdate_invoices.unwrap_or(false),
            skip_checkout_session: false,
            skip_past_invoices: sub.skip_past_invoices.unwrap_or(false),
            resource_id: sub.resource_id,
            custom_properties: sub.custom_properties.unwrap_or(serde_json::Value::Null),

            payment_methods_config: sub.payment_methods_config.map(Into::into),
            invoice_threshold: None,
            billing_start_date: None,
            external_id: None,
        },
        price_components: sub.price_components.map(Into::into),
        add_ons: sub.add_ons.map(map_add_ons),
        coupons: resolved_coupon_ids.map(|ids| domain::CreateSubscriptionCoupons {
            coupons: ids
                .into_iter()
                .map(|coupon_id| domain::CreateSubscriptionCoupon { coupon_id })
                .collect(),
        }),
        entitlements: vec![],
        minimum_override: None,
        drop_minimum: false,
        phases: None,
        option: option_ref_from_rest(sub.option),
    };

    Ok(converted)
}

impl From<CreateSubscriptionComponents> for domain::CreateSubscriptionComponents {
    fn from(pc: CreateSubscriptionComponents) -> Self {
        Self {
            parameterized_components: pc
                .parameterized_components
                .unwrap_or_default()
                .into_iter()
                .map(Into::into)
                .collect(),
            overridden_components: pc
                .overridden_components
                .unwrap_or_default()
                .into_iter()
                .map(Into::into)
                .collect(),
            extra_components: pc
                .extra_components
                .unwrap_or_default()
                .into_iter()
                .map(Into::into)
                .collect(),
            remove_components: pc.remove_components.unwrap_or_default(),
        }
    }
}

impl From<CreateSubscriptionAddOn> for domain::CreateSubscriptionAddOn {
    fn from(add_on: CreateSubscriptionAddOn) -> Self {
        Self {
            add_on_id: add_on.add_on_id,
            customization: match add_on.customization {
                None => domain::SubscriptionAddOnCustomization::None,
                Some(SubscriptionAddOnCustomization::Parameterization(p)) => {
                    domain::SubscriptionAddOnCustomization::Parameterization(p.into())
                }
                Some(SubscriptionAddOnCustomization::PriceOverride(o)) => {
                    domain::SubscriptionAddOnCustomization::PriceOverride {
                        name: o.name,
                        price_entry: o.price_entry.into(),
                    }
                }
            },
            quantity: if add_on.quantity == 0 {
                1
            } else {
                add_on.quantity.min(i32::MAX as u32) as i32
            },
        }
    }
}

pub fn map_add_ons(add_ons: Vec<CreateSubscriptionAddOn>) -> domain::CreateSubscriptionAddOns {
    domain::CreateSubscriptionAddOns {
        add_ons: add_ons.into_iter().map(Into::into).collect(),
    }
}

pub fn usage_filter_replaced() -> RestApiError {
    RestApiError::InvalidInput(
        "`usage_filter` is replaced by `resource_id`: subscribe for a resource of the customer \
         instead"
            .to_string(),
    )
}

/// `usage_filter: null` asked v1 to bill the whole customer: accepted when that holds already
/// (or `resource_id: null` asks for it), refused when the subscription stays for a resource.
pub fn check_usage_filter_update(
    req: &SubscriptionUpdateRequest,
    current_resource_id: Option<ResourceId>,
) -> Result<(), RestApiError> {
    match (&req.usage_filter, &req.resource_id) {
        (None, _) | (Some(None), Some(None)) => Ok(()),
        (Some(Some(_)), _) | (Some(None), Some(Some(_))) => Err(usage_filter_replaced()),
        (Some(None), None) => match current_resource_id {
            None => Ok(()),
            Some(resource_id) => Err(RestApiError::InvalidInput(format!(
                "`usage_filter` is replaced by `resource_id`: this subscription is for resource \
                 {resource_id}; send `resource_id: null` to subscribe it for the whole customer"
            ))),
        },
    }
}

pub fn rest_to_domain_update_request(
    subscription_id: SubscriptionId,
    req: SubscriptionUpdateRequest,
) -> Result<SubscriptionPatch, RestApiError> {
    Ok(SubscriptionPatch {
        id: subscription_id,
        charge_automatically: req.charge_automatically,
        auto_advance_invoices: req.auto_advance_invoices,
        net_terms: req.net_terms,
        invoice_memo: req
            .invoice_memo
            .map(|m| if m.is_empty() { None } else { Some(m) }),
        purchase_order: req
            .purchase_order
            .map(|p| if p.is_empty() { None } else { Some(p) }),
        payment_methods_config: req.payment_methods_config.map(|c| Some(c.into())),
        resource_id: req.resource_id,
        custom_properties: req.custom_properties,
    })
}
