use super::context::SubscriptionCreationContext;
use crate::services::InvoiceBillingMode;
use crate::services::Services;
use crate::services::subscriptions::currency::{SubscriptionCurrency, add_on_term};
use crate::services::subscriptions::utils::{
    PendingMaterialization, creation_minimum_for_mrr, extract_billing_period,
    process_create_subscription_add_ons, process_create_subscription_components,
};
use crate::store::PgConn;
use chrono::{Datelike, NaiveDate};
use common_domain::ids::{BaseId, CouponId, QuoteId, SubscriptionId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use common_eventbus::{Event, EventBus};
use diesel_models::checkout_sessions::{CheckoutSessionRow, CheckoutSessionRowNew};
use diesel_models::slot_transactions::SlotTransactionRow;
use diesel_models::subscription_add_ons::{SubscriptionAddOnRow, SubscriptionAddOnRowNew};
use diesel_models::subscription_components::{
    SubscriptionComponentRow, SubscriptionComponentRowNew,
};
use diesel_models::subscription_events::SubscriptionEventRow;
use diesel_models::subscriptions::{SubscriptionRow, SubscriptionRowNew};
use error_stack::{Report, ResultExt};
use futures::TryFutureExt;
use meteroid_domain::StoreResult;
use meteroid_domain::checkout_sessions::{CheckoutType, CreateCheckoutSession};
use meteroid_domain::constants::{Currencies, Currency};
use meteroid_domain::coupons::Coupon;
use meteroid_domain::custom_property_definitions::CustomPropertyMode;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::enums::{CustomPropertyEntityType, SubscriptionEventType};
use meteroid_domain::errors::{StoreError, StoreErrorReport};
use meteroid_domain::outbox_event::{SubscriptionOrigin, SubscriptionUpdateType};
use meteroid_domain::slot_transactions::SlotTransactionNewInternal;
use meteroid_domain::subscriptions::PaymentSetupResult;
use meteroid_domain::utils::periods::{
    calculate_advance_period_range, find_period_containing_date,
};
use meteroid_domain::{
    CreateSubscription, CreateSubscriptionAddOns, CreateSubscriptionComponents,
    CreateSubscriptionFromQuote, CreatedSubscription, Customer, PaymentMethodsConfig,
    SubscriptionActivationCondition, SubscriptionAddOnNew, SubscriptionAddOnNewInternal,
    SubscriptionComponentNew, SubscriptionComponentNewInternal, SubscriptionNew,
    SubscriptionNewEnriched, SubscriptionStatusEnum,
};
use scoped_futures::ScopedFutureExt;
use std::collections::HashMap;
use std::sync::Arc;
use tracing::log;
use uuid::Uuid;
// PROCESS

#[derive(Debug)]
pub struct ProcessedSubscription {
    subscription: SubscriptionRowNew,
    /// Its customer's billing calendar.
    timezone_history: TimezoneHistory,
    /// Its trial, resolved once (R-153); recorded with its facts.
    trial: Option<meteroid_domain::trials::ResolvedTrial>,
    /// Its offer, resolved with its trial (R-170); recorded after its codes.
    offer: Option<meteroid_domain::offers::ResolvedOffer>,
    /// Its template's or quote's phases, offset 0 included, written with it (R-154, R-193).
    phases: Vec<meteroid_domain::trial_offers::PlanPhaseTemplate>,
    /// Its contract term, written with it; with whether it is its plan version's default.
    term: Option<(meteroid_domain::subscription_phases::QuoteTerm, bool)>,
    components: Vec<SubscriptionComponentRowNew>,
    add_ons: Vec<SubscriptionAddOnRowNew>,
    /// The coupons it is created with, in the order asked, each once: redeemed as it is
    /// persisted (`offers::codes`).
    codes: Vec<CouponId>,
    event: SubscriptionEventRow,
    /// Emitted (in addition to `event`) when the subscription is born already Completed
    /// (a migrated, already-ended subscription) so the analytics running total decrements
    /// it at its end_date. The +1 at start comes from the DB activation trigger.
    ended_event: Option<SubscriptionEventRow>,
    slot_transactions: Vec<(SubscriptionId, SlotTransactionNewInternal)>,
    /// Products/prices that need to be created inside the persist transaction (components).
    pending_materializations: Vec<PendingMaterialization>,
    /// Products/prices that need to be created inside the persist transaction (add-ons).
    pending_addon_materializations: Vec<PendingMaterialization>,
    /// When true, skip checkout session creation even if pending_checkout is true.
    /// Used for subscriptions created from checkout completion (SelfServe flow).
    skip_checkout_session: bool,
    /// When true, skip billing for this subscription (migration mode).
    skip_past_invoices: bool,
    entitlements: Vec<meteroid_domain::entitlements::EntitlementSpec>,
    excluded_components: Vec<common_domain::ids::PriceComponentId>,
    /// Snapshot of the plan minimum at subscription creation time. None when the plan has no minimum.
    minimum: Option<meteroid_domain::plan_minimums::PlanMinimum>,
    /// Operator-set minimum override. When present it supersedes `minimum` and is written as
    /// an `is_override = true` row.
    minimum_override: Option<(i64, meteroid_domain::plan_minimums::CreateMinimumScope)>,
    /// When true (and no override), the plan minimum snapshot is skipped entirely.
    drop_minimum: bool,
    /// Inserted not started: the lifecycle starts it and bills its first period.
    start_deferred: bool,
    /// Inserted only to be evaluated in a transaction rolled back: nothing billed, no checkout.
    dry_run: bool,
    /// The metrics its charges and add-ons price, for the warnings of its target.
    metric_ids: Vec<common_domain::ids::BillableMetricId>,
    /// Its own portal policy and changes, written with it; none: its plan's.
    portal: Option<meteroid_domain::portal_policy::PortalAssignment>,
}

impl ProcessedSubscription {
    pub(crate) fn with_portal(
        &mut self,
        portal: Option<meteroid_domain::portal_policy::PortalAssignment>,
    ) {
        self.portal = portal;
    }

    /// Inserts it not started whatever its start date, for the lifecycle to start it at its
    /// business time (`ActivateSubscription`): the first period is billed and what is owed at
    /// start is funded then, not when it is inserted.
    pub(crate) fn defer_start(&mut self) -> StoreResult<()> {
        let row = &mut self.subscription;
        if row.activation_condition
            != diesel_models::enums::SubscriptionActivationConditionEnum::OnStart
            || self.trial.is_some()
            || row.imported_at.is_some()
            || row.pending_checkout
        {
            return Err(Report::new(StoreError::InvalidArgument(
                "only a subscription that starts on its start date, without a trial, can be \
                 started later"
                    .to_string(),
            )));
        }
        row.status = diesel_models::enums::SubscriptionStatusEnum::PendingActivation;
        row.current_period_start = row.billing_start_date.unwrap_or(row.start_date);
        row.current_period_end = Some(row.start_date);
        self.start_deferred = true;
        Ok(())
    }

    /// For [`crate::services::quote_value`]: its facts are written, nothing is billed, and an
    /// unsaved quote it values has no row to link.
    pub(crate) fn dry_run(&mut self) {
        self.dry_run = true;
        self.subscription.quote_id = None;
    }

    pub(crate) fn currency(&self) -> &str {
        &self.subscription.currency
    }
}

pub struct DetailedSubscription {
    pub subscription: SubscriptionNew,
    components: Vec<SubscriptionComponentNewInternal>,
    add_ons: Vec<SubscriptionAddOnNewInternal>,
    coupons: Vec<Coupon>,
    pub customer: Customer,
    currency: Currency,
    /// Its currency is provisional (`SubscriptionCurrency::provisional`), unless it bills.
    currency_provisional: bool,
    /// The plan option bought.
    plan_option_id: Option<common_domain::ids::PlanOptionId>,
    pub slot_transactions: Vec<SlotTransactionNewInternal>,
    pub pending_materializations: Vec<PendingMaterialization>,
    pub pending_addon_materializations: Vec<PendingMaterialization>,
    pub entitlements: Vec<meteroid_domain::entitlements::EntitlementSpec>,
    /// Operator-set minimum override applied at creation. Replaces the plan snapshot when present.
    minimum_override: Option<(i64, meteroid_domain::plan_minimums::CreateMinimumScope)>,
    /// When true (and no override), the plan minimum snapshot is skipped entirely.
    drop_minimum: bool,
    /// The tax the quoted prices carry, resolved in the gather step. `None` for a
    /// tax-exclusive plan or an untaxed customer.
    tax_inclusive_rate: Option<rust_decimal::Decimal>,
    /// Components including a product with no price the request removes.
    excluded_components: Vec<common_domain::ids::PriceComponentId>,
    /// Its plan version's template's or its quote's phases, offset 0 included, written with it
    /// (R-154, R-155, R-193).
    phases: Vec<meteroid_domain::trial_offers::PlanPhaseTemplate>,
    term: Option<(meteroid_domain::subscription_phases::QuoteTerm, bool)>,
    /// Its trial, resolved with the context (R-153).
    pub trial: Option<meteroid_domain::trials::ResolvedTrial>,
    /// Its offer, resolved with its trial (R-170).
    pub offer: Option<meteroid_domain::offers::ResolvedOffer>,
}

impl DetailedSubscription {
    /// The metrics its charges and add-ons price.
    pub(crate) fn metric_ids(&self) -> Vec<common_domain::ids::BillableMetricId> {
        let mut metric_ids = self
            .components
            .iter()
            .map(|c| &c.fee)
            .chain(self.add_ons.iter().map(|a| &a.fee))
            .filter_map(|fee| fee.metric_id())
            .collect::<Vec<_>>();
        metric_ids.sort_by_key(|id| id.as_uuid());
        metric_ids.dedup();
        metric_ids
    }

    /// Whether it bills anything: a fee of its own, an add-on or a minimum commitment.
    pub(crate) fn charges(&self, plan_minimum: bool) -> bool {
        self.components
            .iter()
            .any(|component| component.fee.charges())
            || self.add_ons.iter().any(|add_on| add_on.fee.charges())
            || self.minimum_override.is_some()
            || (plan_minimum && !self.drop_minimum)
    }

    /// Phases at offsets from its billing start (a template's or a quote's): the one at offset 0
    /// prices its fees, and every one is written with it (R-154, R-155, R-193).
    pub(crate) fn with_phases(
        &mut self,
        phases: Vec<meteroid_domain::trial_offers::PlanPhaseTemplate>,
    ) -> meteroid_domain::StoreResult<()> {
        let mut phases = phases;
        let fees: Vec<_> = self
            .components
            .iter()
            .map(|component| (component.price_component_id, &component.fee))
            .collect();
        let precision = u32::from(self.currency.precision);
        meteroid_domain::subscription_phases::price_cells(
            &mut phases,
            self.plan_option_id,
            self.currency.code,
        )?;
        meteroid_domain::subscription_phases::price_list_rates(&mut phases, &fees, precision)?;
        let priced =
            meteroid_domain::subscription_phases::priced_at_start(&phases, &fees, precision)?;
        for (component, fee) in self.components.iter_mut().zip(priced) {
            if let Some(fee) = fee {
                component.fee = fee;
                component.price_id = None;
                component.is_override = true;
            }
        }
        self.phases = phases;
        Ok(())
    }

    /// Its contract term (ADR-0022 §2), on a renewal of each of its fees and in place of an end
    /// date. A plan version's default yields to an end date the creation sets.
    pub(crate) fn with_term(
        &mut self,
        term: Option<(meteroid_domain::subscription_phases::QuoteTerm, bool)>,
    ) -> StoreResult<()> {
        let Some((term, defaulted)) = term else {
            self.term = None;
            return Ok(());
        };
        if self.subscription.end_date.is_some() {
            if defaulted {
                self.term = None;
                return Ok(());
            }
            return Err(Report::new(StoreError::InvalidArgument(
                "a subscription with a contract term ends with it: remove its end date".to_string(),
            )));
        }
        let fees: Vec<(&str, Vec<u32>)> = self
            .components
            .iter()
            .map(|component| {
                let months = component.period.recurring_months();
                (component.name.as_str(), months.into_iter().collect())
            })
            .collect();
        term.check(fees.iter().map(|(name, months)| (*name, months.as_slice())))
            .map_err(|error| {
                let error = if defaulted {
                    format!("the plan's default term: {error}")
                } else {
                    error
                };
                Report::new(StoreError::InvalidArgument(error))
            })?;
        self.term = Some((term, defaulted));
        Ok(())
    }
}

impl Services {
    pub(crate) fn build_subscription_details(
        &self,
        batch: &[CreateSubscription],
        context: &SubscriptionCreationContext,
    ) -> StoreResult<Vec<DetailedSubscription>> {
        let mut results = Vec::new();

        for (idx, params) in batch.iter().enumerate() {
            let CreateSubscription {
                currency: _,
                subscription,
                option: _,
                price_components,
                add_ons,
                coupons,
                entitlements,
                minimum_override,
                drop_minimum,
                phases: _,
                term: _,
                portal: _,
            } = params;

            let customer = context
                .customers
                .iter()
                .find(|c| c.id == subscription.customer_id)
                .ok_or(Report::new(StoreError::InsertError))
                .attach("Customer not found")?;

            let plan = context
                .plans
                .iter()
                .find(|p| p.version_id == subscription.plan_version_id)
                .ok_or(Report::new(StoreError::ValueNotFound(
                    "Plan id not found".to_string(),
                )))?;

            let sold_in = context
                .currencies
                .get(idx)
                .ok_or(Report::new(StoreError::InsertError))
                .attach("Missing currency for batch index")?;
            let subscription_currency = sold_in.currency.clone();
            if !subscription_currency.eq_ignore_ascii_case(&plan.currency)
                && context
                    .minimums_by_plan_version
                    .contains_key(&subscription.plan_version_id)
                && minimum_override.is_none()
                && !*drop_minimum
            {
                return Err(Report::new(StoreError::InvalidArgument(format!(
                    "the plan's minimum commitment is in {}: a subscription in {} overrides or \
                     drops it",
                    plan.currency, subscription_currency
                ))));
            }

            let currency = Currencies::resolve_currency(&subscription_currency)
                .ok_or(StoreError::InsertError)
                .attach("Failed to resolve currency")?
                .clone();

            let resolved = context
                .resolved_custom_components
                .get(idx)
                .ok_or(Report::new(StoreError::InsertError))
                .attach("Missing resolved custom components for batch index")?;

            let (components, pending_materializations) = self.process_components(
                price_components,
                subscription,
                context,
                resolved,
                plan,
                sold_in,
            )?;
            let (subscription_add_ons, pending_addon_materializations) = self.process_add_ons(
                add_ons,
                subscription,
                context,
                plan,
                sold_in,
                add_on_term(None, &components),
            )?;

            let slot_transactions = process_slot_transactions(
                &customer.timezone_history,
                &components,
                &subscription_add_ons,
                subscription.start_date,
            )?;

            let coupons_resolved = if let Some(coupons) = coupons {
                // Preserve request order so applied_coupon UUIDs (and thus discount
                // application order) match the order the caller specified.
                coupons
                    .coupons
                    .iter()
                    .filter_map(|req| {
                        context
                            .all_coupons
                            .iter()
                            .find(|c| c.id == req.coupon_id)
                            .cloned()
                    })
                    .collect::<Vec<_>>()
            } else {
                vec![]
            };

            let excluded_components = price_components
                .as_ref()
                .zip(
                    context
                        .price_components_by_plan_version
                        .get(&subscription.plan_version_id),
                )
                .map(|(asked, plan)| {
                    plan.iter()
                        .filter(|c| c.is_included_only() && asked.remove_components.contains(&c.id))
                        .map(|c| c.id)
                        .collect()
                })
                .unwrap_or_default();
            results.push(DetailedSubscription {
                excluded_components,
                subscription: subscription.clone(),
                components,
                add_ons: subscription_add_ons,
                coupons: coupons_resolved,
                customer: customer.clone(),
                currency,
                currency_provisional: sold_in.provisional,
                plan_option_id: sold_in.option.as_ref().map(|option| option.id),
                slot_transactions,
                pending_materializations,
                pending_addon_materializations,
                entitlements: entitlements.clone(),
                minimum_override: minimum_override.clone(),
                drop_minimum: *drop_minimum,
                phases: vec![],
                term: None,
                tax_inclusive_rate: context.tax_inclusive_rates.get(idx).copied().flatten(),
                trial: context.trials.get(idx).cloned().flatten(),
                offer: context.offers.get(idx).cloned().flatten(),
            });
        }

        Ok(results)
    }

    pub(crate) fn build_subscription_details_from_quote(
        &self,
        params: &CreateSubscriptionFromQuote,
        context: &SubscriptionCreationContext,
    ) -> StoreResult<DetailedSubscription> {
        let subscription = &params.subscription;

        let customer = context
            .customers
            .iter()
            .find(|c| c.id == subscription.customer_id)
            .ok_or(Report::new(StoreError::InsertError))
            .attach("Customer not found")?;

        context
            .plans
            .iter()
            .find(|p| p.version_id == subscription.plan_version_id)
            .ok_or(Report::new(StoreError::ValueNotFound(
                "Plan id not found".to_string(),
            )))?;

        let sold_in = context
            .currencies
            .first()
            .ok_or(Report::new(StoreError::InsertError))
            .attach("Missing currency of the quote")?;
        let plan_option_id = sold_in.option.as_ref().map(|option| option.id);

        let currency = Currencies::resolve_currency(&sold_in.currency)
            .ok_or(StoreError::InsertError)
            .attach("Failed to resolve currency")?
            .clone();

        let components = params.components.clone();
        let add_ons = params.add_ons.clone();

        let slot_transactions = process_slot_transactions(
            &customer.timezone_history,
            &components,
            &add_ons,
            subscription.start_date,
        )?;

        let coupons: Vec<Coupon> = params
            .coupon_ids
            .iter()
            .filter_map(|id| context.all_coupons.iter().find(|c| c.id == *id).cloned())
            .collect();

        Ok(DetailedSubscription {
            excluded_components: Vec::new(),
            subscription: subscription.clone(),
            components,
            add_ons,
            coupons,
            customer: customer.clone(),
            currency,
            currency_provisional: sold_in.provisional,
            plan_option_id,
            slot_transactions,
            pending_materializations: vec![], // Quotes have pre-resolved products/prices
            pending_addon_materializations: vec![], // Quotes have pre-resolved add-on prices
            entitlements: params.entitlements.clone(),
            minimum_override: params.minimum_override.clone(),
            drop_minimum: false,
            phases: vec![],
            term: None,
            tax_inclusive_rate: context.tax_inclusive_rates.first().copied().flatten(),
            trial: context.trials.first().cloned().flatten(),
            offer: context.offers.first().cloned().flatten(),
        })
    }

    pub(crate) fn process_subscription(
        &self,
        sub: &DetailedSubscription,
        payment_setup_result: &PaymentSetupResult,
        context: &SubscriptionCreationContext,
        tenant_id: TenantId,
        quote_id: Option<QuoteId>,
    ) -> StoreResult<ProcessedSubscription> {
        let period = extract_billing_period(&sub.components, &sub.add_ons);

        let plan = context
            .plans
            .iter()
            .find(|p| p.version_id == sub.subscription.plan_version_id)
            .ok_or(Report::new(StoreError::ValueNotFound(
                "Plan id not found".to_string(),
            )))?;

        let subscription_id = SubscriptionId::new();

        let billing_start_date = sub
            .subscription
            .billing_start_date
            .unwrap_or(sub.subscription.start_date);

        let now = common_clock::now().naive_utc();
        let timezone_history = &sub.customer.timezone_history;
        let today = timezone_history.day_of(now.and_utc());

        // Validate: end_date must not be before start_date
        if let Some(end_date) = sub.subscription.end_date
            && end_date < sub.subscription.start_date
        {
            return Err(Report::new(StoreError::InvalidArgument(
                "end_date must not be before start_date".to_string(),
            )));
        }

        // Validate: skip_past_invoices only makes sense with a past start_date
        if sub.subscription.skip_past_invoices && sub.subscription.start_date >= today {
            return Err(Report::new(StoreError::InvalidArgument(
                "skip_past_invoices requires a past start_date".to_string(),
            )));
        }

        // Validate: skip_past_invoices only works with OnStart activation
        if sub.subscription.skip_past_invoices
            && sub.subscription.activation_condition != SubscriptionActivationCondition::OnStart
        {
            return Err(Report::new(StoreError::InvalidArgument(
                "skip_past_invoices requires activation_condition to be OnStart".to_string(),
            )));
        }

        let trial_is_free = sub.trial.as_ref().is_some_and(|trial| trial.free);
        let effective_trial_duration: Option<u32> = sub.trial.as_ref().map(|trial| trial.days);

        // Billing day anchor priority:
        // 1. Explicit anchor (fixed day billing)
        // 2. Trial end date day (anniversary billing with FREE trial - billing starts after trial)
        // 3. Billing start date day (paid trial or no trial - billing starts immediately)
        let billing_day_anchor = sub.subscription.billing_day_anchor.unwrap_or_else(|| {
            // For FREE trials, anchor to trial end date (billing starts after trial ends)
            // For PAID trials, anchor to billing start date (billing starts immediately)
            let has_free_trial_for_anchor = effective_trial_duration.is_some() && trial_is_free;
            if has_free_trial_for_anchor {
                let trial_days = effective_trial_duration.unwrap();
                let trial_end = billing_start_date + chrono::Duration::days(i64::from(trial_days));
                trial_end.day() as u16
            } else {
                billing_start_date.day() as u16
            }
        });

        let sells_credit = sub.components.iter().any(|c| c.fee.sells_credit())
            || sub.add_ons.iter().any(|a| a.fee.sells_credit());
        let net_terms = sub.subscription.net_terms.unwrap_or_else(|| {
            meteroid_domain::subscriptions::default_net_terms(
                sells_credit,
                u32::try_from(plan.net_terms).unwrap_or(0),
            )
        });

        let activated_at = match sub.subscription.activation_condition {
            SubscriptionActivationCondition::OnStart => Some(
                timezone_history
                    .start_of(sub.subscription.start_date)
                    .naive_utc(),
            ),
            _ => None,
        };

        let mut current_period_start = billing_start_date;
        let mut current_period_end = None;
        let mut status = SubscriptionStatusEnum::PendingActivation;
        let mut imported_at = None;

        // Handle trial: distinguish between free and paid trials
        // - Free trial: billing period = trial duration, no billing until trial ends
        // - Paid trial: billing period = full cycle (e.g., 30 days), billing immediately
        //   Trial only affects feature resolution (trialing_plan_id), not billing
        let has_free_trial = effective_trial_duration.is_some() && trial_is_free;
        let has_paid_trial = effective_trial_duration.is_some() && !trial_is_free;

        if sub.subscription.activation_condition == SubscriptionActivationCondition::OnStart {
            if sub.subscription.start_date <= today {
                // Migration mode: skip past billing, set up subscription at current point
                if sub.subscription.skip_past_invoices {
                    imported_at = Some(now);

                    // Calculate effective billing start (post-trial for free trials)
                    let effective_billing_start = if has_free_trial {
                        let trial_days = effective_trial_duration.unwrap();
                        billing_start_date + chrono::Duration::days(i64::from(trial_days))
                    } else {
                        billing_start_date
                    };

                    // Check if trial is still ongoing
                    let trial_end_date = if has_free_trial || has_paid_trial {
                        Some(
                            billing_start_date
                                + chrono::Duration::days(i64::from(
                                    effective_trial_duration.unwrap(),
                                )),
                        )
                    } else {
                        None
                    };
                    let trial_still_active = trial_end_date.map(|d| d > today).unwrap_or(false);

                    if let Some(end_date) = sub.subscription.end_date
                        && end_date < today
                    {
                        // end_date is already in the past: complete the subscription immediately.
                        // Checked before trial state — a subscription past its end_date is always
                        // Completed, regardless of whether a trial would otherwise still be active.
                        // No cycle worker involvement needed — billing was intentionally skipped
                        // (skip_past_invoices = true), and there is no current period to charge.
                        let last_period = find_period_containing_date(
                            effective_billing_start,
                            end_date,
                            &period,
                            billing_day_anchor as u32,
                        );
                        status = SubscriptionStatusEnum::Completed;
                        current_period_start = last_period.start;
                        current_period_end = Some(end_date);
                    } else if trial_still_active && has_free_trial {
                        // A free trial still running: its period is the trial, billed at its end.
                        let trial_days = effective_trial_duration.unwrap();
                        status = SubscriptionStatusEnum::TrialActive;
                        current_period_start = billing_start_date;
                        current_period_end = Some(
                            billing_start_date + chrono::Duration::days(i64::from(trial_days)),
                        );
                    } else {
                        // Trial has ended, is paid, or no trial: the current period on the grid
                        // its fees bill on, from the billing start or the free trial's end (R-084).
                        let grid = meteroid_domain::utils::periods::base_grid(
                            billing_start_date,
                            effective_billing_start,
                            u32::from(billing_day_anchor),
                            period.as_months(),
                        )
                        .ok_or_else(|| {
                            Report::new(StoreError::InvalidArgument(
                                "no billing period from the start date".to_string(),
                            ))
                        })?;
                        let on = |at| {
                            meteroid_domain::utils::periods::cycle_on(&grid, at).ok_or_else(|| {
                                Report::new(StoreError::InvalidArgument(
                                    "no billing period on the date".to_string(),
                                ))
                            })
                        };
                        let (current, elapsed) = on(today)?;

                        // A paid trial still running bills its cycles: its end only changes the
                        // status, as when it is created live.
                        status = if trial_still_active {
                            SubscriptionStatusEnum::TrialActive
                        } else {
                            SubscriptionStatusEnum::Active
                        };

                        // If today is exactly a renewal boundary (period starts today and at least
                        // one cycle has elapsed), use the ending period instead of the new one.
                        // This lets the automation pick it up and create the invoice for the
                        // completed period.
                        if current.start == today && elapsed > 0 {
                            let (prev, _) = on(today - chrono::Duration::days(1))?;
                            current_period_start = prev.start;
                            current_period_end = Some(prev.end);
                        } else {
                            current_period_start = current.start;
                            current_period_end = Some(current.end);
                        }
                    }
                } else if has_free_trial {
                    // Free trial: period = trial duration, no billing until trial ends
                    let trial_days = effective_trial_duration.unwrap();
                    status = SubscriptionStatusEnum::TrialActive;
                    current_period_start = billing_start_date;
                    current_period_end =
                        Some(current_period_start + chrono::Duration::days(i64::from(trial_days)));
                } else if has_paid_trial {
                    // Paid trial: period = full billing cycle, bill immediately
                    // Trial only affects feature resolution, not billing
                    // The trial's end, from its fact, only changes the status.
                    let range = calculate_advance_period_range(
                        billing_start_date,
                        u32::from(billing_day_anchor),
                        true,
                        &period,
                    );
                    status = SubscriptionStatusEnum::TrialActive;
                    current_period_start = range.start;
                    current_period_end = Some(range.end);
                } else {
                    // No trial: normal billing
                    let range = calculate_advance_period_range(
                        billing_start_date,
                        u32::from(billing_day_anchor),
                        true,
                        &period,
                    );

                    status = SubscriptionStatusEnum::Active;
                    current_period_start = range.start;
                    current_period_end = Some(range.end);
                }
            } else {
                current_period_end = Some(sub.subscription.start_date);
            }
        } else if sub.subscription.activation_condition
            == SubscriptionActivationCondition::OnCheckout
            && has_free_trial
        {
            // OnCheckout with free trial: start the trial immediately
            // Checkout will be required when trial ends
            if sub.subscription.start_date <= today {
                let trial_days = effective_trial_duration.unwrap(); // Safe: has_free_trial implies this
                status = SubscriptionStatusEnum::TrialActive;
                current_period_start = billing_start_date;
                current_period_end =
                    Some(current_period_start + chrono::Duration::days(i64::from(trial_days)));
            } else {
                current_period_end = Some(sub.subscription.start_date);
            }
        }
        // OnCheckout with paid trial: stays PendingActivation, checkout will handle billing

        // A period that renews stops at a fixed term's end inside it; a trial's or a pending
        // start's does not.
        let renews = status == SubscriptionStatusEnum::Active
            || (status == SubscriptionStatusEnum::TrialActive
                && has_paid_trial
                && imported_at.is_none());
        if renews {
            current_period_end = crate::services::subscriptions::start::cut_at_term_end(
                sub.subscription.end_date,
                current_period_end,
            );
        }

        let enriched = SubscriptionNewEnriched {
            subscription: &sub.subscription,
            subscription_id,
            tenant_id,
            period,
            plan,
            payment_setup_result,
            billing_day_anchor,
            billing_start_date,
            status,
            current_period_start,
            current_period_end,
            activated_at,
            net_terms,
            quote_id,
            imported_at,
            tax_inclusive_rate: sub.tax_inclusive_rate,
            currency: sub.currency.code,
            // A phase written ahead that bills fixes it when it applies (ADR-0028).
            currency_provisional: sub.currency_provisional
                && !sub.charges(
                    context
                        .minimums_by_plan_version
                        .contains_key(&sub.subscription.plan_version_id),
                ),
            plan_option_id: sub.plan_option_id,
        };

        let subscription_row = enriched.map_to_row(timezone_history)?;

        let codes: Vec<CouponId> =
            sub.coupons
                .iter()
                .map(|coupon| coupon.id)
                .fold(Vec::new(), |mut codes, id| {
                    if !codes.contains(&id) {
                        codes.push(id);
                    }
                    codes
                });

        let minimum_for_mrr = creation_minimum_for_mrr(
            &sub.components,
            context
                .minimums_by_plan_version
                .get(&sub.subscription.plan_version_id),
            sub.minimum_override.as_ref(),
            sub.drop_minimum,
        );

        let event = self.build_subscription_event(
            &subscription_row,
            &sub.components,
            &sub.add_ons,
            &context.all_coupons,
            sub.currency.precision,
            minimum_for_mrr.as_ref(),
            period,
        )?;

        // A subscription born already Completed (migration of an already-ended subscription) is
        // stamped activated_at = start_date (trigger emits +1 at start). Emit the matching Ended
        // (-1) at its end_date for the active-count curve. mrr_delta stays None: a migrated sub
        // skips invoices, so its Created event booked no MRR movement to churn.
        let ended_event = (subscription_row.status
            == diesel_models::enums::SubscriptionStatusEnum::Completed)
            .then(|| {
                let applies_to = subscription_row
                    .end_date
                    .or(subscription_row.current_period_end)
                    .unwrap_or(subscription_row.start_date);
                SubscriptionEventRow::ended(subscription_row.id, applies_to, None)
            });

        let components = sub
            .components
            .iter()
            .map(|c| {
                SubscriptionComponentNew {
                    subscription_id: subscription_row.id,
                    internal: c.clone(),
                }
                .try_into()
            })
            .collect::<std::result::Result<Vec<_>, StoreErrorReport>>()?;

        let subscription_add_ons = sub
            .add_ons
            .iter()
            .map(|internal| {
                SubscriptionAddOnNew {
                    subscription_id: subscription_row.id,
                    internal: internal.clone(),
                }
                .try_into()
            })
            .collect::<Result<Vec<_>, StoreErrorReport>>()?;

        let slot_transactions = sub
            .slot_transactions
            .iter()
            .map(|tx| {
                (
                    subscription_row.id,
                    SlotTransactionNewInternal {
                        id: tx.id,
                        unit: tx.unit.clone(),
                        quantity_id: tx.quantity_id,
                        delta: tx.delta,
                        prev_active_slots: tx.prev_active_slots,
                        effective_at: tx.effective_at,
                        transaction_at: tx.transaction_at,
                    },
                )
            })
            .collect::<Vec<_>>();

        let minimum = context
            .minimums_by_plan_version
            .get(&sub.subscription.plan_version_id)
            .cloned();

        let metric_ids = sub.metric_ids();

        Ok(ProcessedSubscription {
            subscription: subscription_row,
            timezone_history: timezone_history.clone(),
            trial: sub.trial.clone(),
            offer: sub.offer.clone(),
            phases: sub.phases.clone(),
            term: sub.term.clone(),
            components,
            add_ons: subscription_add_ons,
            codes,
            event,
            ended_event,
            slot_transactions,
            pending_materializations: sub.pending_materializations.clone(),
            pending_addon_materializations: sub.pending_addon_materializations.clone(),
            skip_checkout_session: sub.subscription.skip_checkout_session,
            skip_past_invoices: sub.subscription.skip_past_invoices,
            entitlements: sub.entitlements.clone(),
            excluded_components: sub.excluded_components.clone(),
            minimum,
            minimum_override: sub.minimum_override.clone(),
            drop_minimum: sub.drop_minimum,
            start_deferred: false,
            dry_run: false,
            metric_ids,
            portal: None,
        })
    }

    fn process_components(
        &self,
        components: &Option<CreateSubscriptionComponents>,
        subscription: &SubscriptionNew,
        context: &SubscriptionCreationContext,
        resolved: &super::context::ResolvedCustomComponents,
        plan: &meteroid_domain::PlanForSubscription,
        sold_in: &SubscriptionCurrency,
    ) -> Result<
        (
            Vec<SubscriptionComponentNewInternal>,
            Vec<PendingMaterialization>,
        ),
        StoreErrorReport,
    > {
        let effective_from = subscription
            .billing_start_date
            .unwrap_or(subscription.start_date);

        process_create_subscription_components(
            components,
            &context.price_components_by_plan_version,
            subscription,
            &context.credit_units,
            resolved,
            plan.product_family_id,
            sold_in,
            effective_from,
        )
    }

    fn process_add_ons(
        &self,
        add_ons: &Option<CreateSubscriptionAddOns>,
        subscription: &SubscriptionNew,
        context: &SubscriptionCreationContext,
        plan: &meteroid_domain::PlanForSubscription,
        sold_in: &SubscriptionCurrency,
        term: Option<BillingPeriodEnum>,
    ) -> Result<
        (
            Vec<SubscriptionAddOnNewInternal>,
            Vec<PendingMaterialization>,
        ),
        StoreErrorReport,
    > {
        let effective_from = subscription
            .billing_start_date
            .unwrap_or(subscription.start_date);

        process_create_subscription_add_ons(
            add_ons,
            &context.all_add_ons,
            &context.addon_prices_by_id,
            &context.credit_units,
            plan.product_family_id,
            sold_in,
            term,
            effective_from,
        )
    }

    fn build_subscription_event(
        &self,
        subscription: &SubscriptionRowNew,
        components: &[SubscriptionComponentNewInternal],
        add_ons: &[SubscriptionAddOnNewInternal],
        _coupons: &[Coupon],
        precision: u8,
        minimum: Option<&(i64, meteroid_domain::plan_minimums::MinimumScope)>,
        period: meteroid_domain::enums::BillingPeriodEnum,
    ) -> Result<SubscriptionEventRow, StoreErrorReport> {
        // Floor the MRR by the minimum commitment: a subscription whose line spend is below its
        // committed floor still recognizes the floor as recurring revenue (e.g. rate 80 / minimum
        // 90 ⇒ MRR 90), mirroring the invoice shortfall line.
        let mrr_delta =
            crate::services::subscriptions::utils::calculate_subscription_mrr_with_floor(
                components,
                add_ons,
                minimum,
                period,
                precision,
                subscription.tax_inclusive_rate,
            );

        let final_mrr = mrr_delta;

        Ok(SubscriptionEventRow {
            id: Uuid::now_v7(),
            subscription_id: subscription.id,
            event_type: SubscriptionEventType::Created.into(),
            details: None,
            created_at: common_clock::now().naive_utc(),
            mrr_delta: Some(final_mrr),
            bi_mrr_movement_log_id: None,
            applies_to: subscription.start_date,
        })
    }
}

/// Each new subscription for a resource names a stored, unarchived resource of its customer that
/// no other subscription sells over its period; returns, per subscription, what it is accepted
/// with: its plan sold for another target, metrics its resource never bills.
async fn ensure_resources(
    conn: &mut PgConn,
    tenant_id: TenantId,
    rows: &[SubscriptionRowNew],
    metric_ids: &HashMap<SubscriptionId, &[common_domain::ids::BillableMetricId]>,
) -> StoreResult<HashMap<SubscriptionId, meteroid_domain::SaleWarnings>> {
    use crate::repositories::subscriptions::usage_attribution::{
        ensure_resource_for, ensure_resource_unsold, sale_warnings,
    };
    let mut warnings = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let resource_type_id = match row.resource_id {
            Some(resource_id) => {
                let overlaps = |other: &SubscriptionRowNew| {
                    other.resource_id == Some(resource_id)
                        && other.end_date.is_none_or(|end| row.start_date < end)
                        && row.end_date.is_none_or(|end| other.start_date < end)
                };
                if rows[..i].iter().any(overlaps) {
                    return Err(crate::repositories::resources::resource_at_fault(
                        Report::new(StoreError::InvalidArgument(format!(
                            "resource {resource_id} is sold twice over one period"
                        ))),
                    ));
                }
                let resource =
                    ensure_resource_for(conn, tenant_id, row.customer_id, resource_id).await?;
                ensure_resource_unsold(
                    conn,
                    tenant_id,
                    resource_id,
                    row.start_date,
                    row.end_date,
                    None,
                )
                .await?;
                Some(resource.resource_type_id)
            }
            None => None,
        };
        let warned = sale_warnings(
            conn,
            tenant_id,
            row.plan_version_id,
            resource_type_id,
            metric_ids.get(&row.id).copied().unwrap_or_default(),
        )
        .await?;
        warnings.insert(row.id, warned);
    }
    Ok(warnings)
}

/// The seat counts a new subscription starts from: one per managed quantity, the first charge
/// counting it setting it (plan charges before add-ons). An add-on counting the plan's quantity
/// shares its count (R-137).
fn process_slot_transactions(
    timezone_history: &TimezoneHistory,
    components: &[SubscriptionComponentNewInternal],
    addons: &[SubscriptionAddOnNewInternal],
    start_date: NaiveDate,
) -> StoreResult<Vec<SlotTransactionNewInternal>> {
    let mut transactions: Vec<SlotTransactionNewInternal> = vec![];

    let fees = components
        .iter()
        .map(|component| &component.fee)
        .chain(addons.iter().map(|addon| &addon.fee));
    for fee in fees {
        if let Some(tx) = SlotTransactionNewInternal::from_fee(fee, timezone_history, start_date) {
            let seeded = transactions.iter().any(|other| match tx.quantity_id {
                Some(quantity) => other.quantity_id == Some(quantity),
                None => other.quantity_id.is_none() && other.unit == tx.unit,
            });
            if !seeded {
                transactions.push(tx);
            }
        }
    }

    Ok(transactions)
}

// PERSIST

/// The codes of subscriptions just inserted, checked and redeemed one subscription after the
/// other under their coupons' locks, taken first in id order (R-181, R-183): each sees what the
/// ones before it redeemed. `as_paid`: a paid checkout's (`Settlement`); a quote's are redeemed
/// as signed (`SignedQuote`), others as created (`Create`).
#[allow(clippy::too_many_arguments)]
async fn redeem_codes_tx(
    services: &Services,
    conn: &mut PgConn,
    actor: &Actor,
    processed: &[ProcessedSubscription],
    add_ons: &[SubscriptionAddOnRowNew],
    tenant_id: TenantId,
    as_paid: bool,
    at: chrono::DateTime<chrono::Utc>,
) -> StoreResult<()> {
    use crate::services::offers::codes::{self, CodeAsk, CodeContext, CodeUse};

    let all: Vec<CouponId> = processed
        .iter()
        .flat_map(|p| p.codes.iter().copied())
        .collect();
    if all.is_empty() {
        return Ok(());
    }
    diesel_models::coupons::CouponRow::list_by_ids_for_update(conn, &all, &tenant_id)
        .await
        .map_err(Into::<StoreErrorReport>::into)?;
    let versions: Vec<common_domain::ids::PlanVersionId> = processed
        .iter()
        .map(|p| p.subscription.plan_version_id)
        .collect();
    let plans =
        diesel_models::plan_versions::PlanVersionRow::get_plan_ids_by_version_ids(conn, &versions)
            .await
            .map_err(Into::<StoreErrorReport>::into)?;
    for proc in processed.iter().filter(|p| !p.codes.is_empty()) {
        let row = &proc.subscription;
        let add_on_ids: Vec<common_domain::ids::AddOnId> = add_ons
            .iter()
            .filter(|add_on| add_on.subscription_id == row.id)
            .map(|add_on| add_on.add_on_id)
            .collect();
        let use_ = if as_paid {
            CodeUse::Settlement
        } else if row.quote_id.is_some() {
            CodeUse::SignedQuote
        } else {
            CodeUse::Create
        };
        let ctx = CodeContext {
            tenant_id,
            customer: Some(row.customer_id),
            plan: plans
                .get(&row.plan_version_id)
                .map(|plan_id| (*plan_id, row.plan_version_id)),
            add_on_ids: &add_on_ids,
            currency: Some(row.currency.as_str()),
            at,
            use_,
        };
        let asks: Vec<CodeAsk<'_>> = proc.codes.iter().map(|id| CodeAsk::Id(*id)).collect();
        let mut checked = codes::check_or_refuse_tx(conn, &ctx, &asks, true).await?;
        if matches!(use_, CodeUse::SignedQuote)
            && let Some(quote_id) = row.quote_id
        {
            crate::services::quotes::give_frozen_coupon_offers_tx(
                conn,
                tenant_id,
                quote_id,
                &mut checked,
            )
            .await?;
        }
        // A code giving the offer the subscription is created with gives it once (R-173).
        if let Some(offer) = proc.offer.as_ref()
            && let Some(same) = checked.iter().find(|c| c.offer.id == offer.offer_id)
        {
            return Err(
                meteroid_domain::errors::OfferRefusal::AlreadyApplied.report(format!(
                    "coupon {} gives an offer already applied to this subscription",
                    same.coupon.code
                )),
            );
        }
        let redemptions: Vec<codes::Redemption<'_>> = checked
            .iter()
            .map(|checked| codes::Redemption {
                subscription_id: row.id,
                tenant_id,
                checked,
                source: meteroid_domain::offers::OfferSource::Coupon,
                anchoring: codes::Anchoring::Created,
            })
            .collect();
        codes::redeem_tx(services, conn, actor, &redemptions, at).await?;
    }
    Ok(())
}

impl Services {
    pub(crate) async fn persist_subscriptions(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        processed: &[ProcessedSubscription],
        tenant_id: TenantId,
        public_url: &String,
    ) -> StoreResult<Vec<CreatedSubscription>> {
        self.persist_subscriptions_from(conn, actor, processed, tenant_id, public_url, None)
            .await
    }

    /// `persist_subscriptions`, their `subscription.created` naming `origin`.
    pub(crate) async fn persist_subscriptions_from(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        processed: &[ProcessedSubscription],
        tenant_id: TenantId,
        public_url: &String,
        origin: Option<SubscriptionOrigin>,
    ) -> StoreResult<Vec<CreatedSubscription>> {
        self.persist_subscriptions_internal(
            conn, actor, processed, tenant_id, public_url, false, None, origin,
        )
        .await
    }

    /// Persist subscriptions whose coupons redeem as paid (`CodeUse::Settlement`): an async
    /// payment checked them before charging; only the same code twice is refused.
    pub(crate) async fn persist_subscriptions_skip_coupon_validation(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        processed: &[ProcessedSubscription],
        tenant_id: TenantId,
        public_url: &String,
    ) -> StoreResult<Vec<CreatedSubscription>> {
        self.persist_subscriptions_internal(
            conn, actor, processed, tenant_id, public_url, true, None, None,
        )
        .await
    }

    /// `persist_subscriptions` whose coupons are checked and redeemed as of `redeemed_at`, a
    /// sandbox replay's start of the subscriptions.
    pub(crate) async fn persist_subscriptions_at(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        processed: &[ProcessedSubscription],
        tenant_id: TenantId,
        public_url: &String,
        redeemed_at: chrono::DateTime<chrono::Utc>,
    ) -> StoreResult<Vec<CreatedSubscription>> {
        self.persist_subscriptions_internal(
            conn,
            actor,
            processed,
            tenant_id,
            public_url,
            false,
            Some(redeemed_at),
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn persist_subscriptions_internal(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        processed: &[ProcessedSubscription],
        tenant_id: TenantId,
        public_url: &String,
        skip_coupon_validation: bool,
        redeemed_at: Option<chrono::DateTime<chrono::Utc>>,
        origin: Option<SubscriptionOrigin>,
    ) -> StoreResult<Vec<CreatedSubscription>> {
        // A subscription billed at once is finalized under its customer's lock: its metering is
        // read first (outermost when inserted on a connection of its own).
        let res = self
            .transaction_reading_usage_first(conn, |services, conn| {
                async move {
                    // Materialize pending products/prices inside the transaction.
                    // Builds a map of (sub_idx, comp_idx) → (product_id, price_id) for patching.
                    let mut materialized: HashMap<
                        (usize, usize),
                        (
                            common_domain::ids::ProductId,
                            Option<common_domain::ids::PriceId>,
                        ),
                    > = HashMap::new();
                    for (sub_idx, proc) in processed.iter().enumerate() {
                        for mat in &proc.pending_materializations {
                            use meteroid_domain::price_components::PriceComponentNewInternal;
                            use crate::repositories::price_components::resolve_component_internal;

                            let internal = PriceComponentNewInternal {
                                name: mat.name.clone(),
                                product_ref: mat.product_ref.clone(),
                                fee_structure: mat.fee_structure.clone(),
                                prices: vec![mat.price_entry.clone()],
                            };
                            let charge = resolve_component_internal(
                                conn,
                                &internal,
                                tenant_id,
                                mat.product_family_id,
                                &mat.currency,
                                false,
                            )
                            .await?;

                            materialized.insert(
                                (sub_idx, mat.component_index),
                                (charge.product_id, charge.price_ids.into_iter().next()),
                            );
                        }
                    }

                    // Materialize pending add-on products/prices inside the transaction.
                    let mut materialized_addons: HashMap<
                        (usize, usize),
                        (
                            common_domain::ids::ProductId,
                            Option<common_domain::ids::PriceId>,
                        ),
                    > = HashMap::new();
                    for (sub_idx, proc) in processed.iter().enumerate() {
                        for mat in &proc.pending_addon_materializations {
                            use meteroid_domain::price_components::PriceComponentNewInternal;
                            use crate::repositories::price_components::resolve_component_internal;

                            let internal = PriceComponentNewInternal {
                                name: mat.name.clone(),
                                product_ref: mat.product_ref.clone(),
                                fee_structure: mat.fee_structure.clone(),
                                prices: vec![mat.price_entry.clone()],
                            };
                            let charge = resolve_component_internal(
                                conn,
                                &internal,
                                tenant_id,
                                mat.product_family_id,
                                &mat.currency,
                                false,
                            )
                            .await?;

                            materialized_addons.insert(
                                (sub_idx, mat.component_index),
                                (charge.product_id, charge.price_ids.into_iter().next()),
                            );
                        }
                    }

                    // Flatten collections for batch insertion, patching materialized components.
                    // Validate/normalize any user-supplied custom properties against the tenant's
                    // subscription definitions; a null bag (system/import flows) falls back to {}.
                    let mut owned_subscriptions: Vec<SubscriptionRowNew> =
                        Vec::with_capacity(processed.len());
                    for p in processed.iter() {
                        let mut row = p.subscription.clone();
                        row.custom_properties = self
                            .store
                            .internal
                            .validate_and_normalize_custom_properties(
                                conn,
                                tenant_id,
                                CustomPropertyEntityType::Subscription,
                                &row.custom_properties,
                                &serde_json::json!({}),
                                CustomPropertyMode::Replace,
                            )
                            .await?;
                        // A replay creates it at its start, not at the wall clock (R-215).
                        if let Some(at) = redeemed_at {
                            row.usage_from = (p.timezone_history.day_of(at) == row.start_date)
                                .then(|| at.naive_utc());
                        }
                        owned_subscriptions.push(row);
                    }
                    // Every customer of the batch first, in id order: the resource checks, the
                    // coupons (tenant rows) and the billing below all come after it.
                    let mut customers = owned_subscriptions
                        .iter()
                        .map(|row| row.customer_id)
                        .collect::<Vec<_>>();
                    customers.sort_by_key(|id| id.as_uuid());
                    customers.dedup();
                    let mut locks = Vec::with_capacity(customers.len());
                    for customer_id in customers {
                        locks.push(
                            crate::repositories::credit::customer_credit::lock_customer_tx(
                                conn,
                                tenant_id,
                                customer_id,
                            )
                            .await?,
                        );
                    }
                    diesel_models::query::credit_inputs::bump_customers(
                        conn,
                        &locks.iter().collect::<Vec<_>>(),
                    )
                    .await?;
                    // Its days were read in the customer's zones before the lock: a timezone
                    // change committed in between would leave them on the earlier zones.
                    for p in processed.iter() {
                        let lock = locks
                            .iter()
                            .find(|lock| lock.customer_id() == p.subscription.customer_id)
                            .ok_or(StoreError::InsertError)?;
                        if lock.timezone_history() != &p.timezone_history {
                            return Err(StoreError::Conflict(
                                "The customer's timezone changed while the subscription was being created. Try again.".to_owned(),
                            )
                            .into());
                        }
                    }
                    // A provisional currency is never adopted (ADR-0028).
                    let sold: std::collections::BTreeSet<_> = owned_subscriptions
                        .iter()
                        .filter(|row| !row.currency_provisional)
                        .map(|row| (row.customer_id.as_uuid(), row.currency.as_str()))
                        .collect();
                    for (customer_id, currency) in sold {
                        let lock = locks
                            .iter()
                            .find(|lock| lock.customer_id().as_uuid() == customer_id)
                            .ok_or(StoreError::InsertError)?;
                        crate::repositories::customers::bill_in_customer_currency(
                            conn,
                            &*self.store.hooks.credit,
                            lock,
                            currency,
                        )
                        .await?;
                    }
                    // One billing nothing takes the currency its customer holds by now, and
                    // stays provisional (ADR-0028).
                    for row in owned_subscriptions
                        .iter_mut()
                        .filter(|row| row.currency_provisional)
                    {
                        if let Some(held) = diesel_models::customers::CustomerRow::find_by_id(
                            conn,
                            &row.customer_id,
                            &tenant_id,
                        )
                        .await?
                        .currency
                        {
                            row.currency = held.trim().to_ascii_uppercase();
                        }
                    }
                    let metric_ids = processed
                        .iter()
                        .map(|p| (p.subscription.id, p.metric_ids.as_slice()))
                        .collect::<HashMap<_, _>>();
                    let mut warnings =
                        ensure_resources(conn, tenant_id, &owned_subscriptions, &metric_ids)
                            .await?;
                    let subscriptions: Vec<_> = owned_subscriptions.iter().collect();

                    let mut patched_components: Vec<SubscriptionComponentRowNew> = Vec::new();
                    for (sub_idx, proc) in processed.iter().enumerate() {
                        for (comp_idx, comp) in proc.components.iter().enumerate() {
                            if let Some((product_id, price_id)) =
                                materialized.get(&(sub_idx, comp_idx))
                            {
                                let mut patched = comp.clone();
                                patched.product_id = Some(*product_id);
                                patched.price_id = *price_id;
                                if patched.price_id.is_some() && patched.price_component_id.is_some()
                                {
                                    patched.legacy_fee = None;
                                }
                                patched_components.push(patched);
                            } else {
                                patched_components.push(comp.clone());
                            }
                        }
                    }
                    let components: Vec<_> = patched_components.iter().collect();

                    // Patch materialized add-on rows
                    let mut patched_add_ons: Vec<SubscriptionAddOnRowNew> = Vec::new();
                    for (sub_idx, proc) in processed.iter().enumerate() {
                        for (addon_idx, add_on) in proc.add_ons.iter().enumerate() {
                            if let Some((_product_id, price_id)) =
                                materialized_addons.get(&(sub_idx, addon_idx))
                            {
                                let mut patched = add_on.clone();
                                patched.price_id = *price_id;
                                if patched.price_id.is_some() {
                                    patched.legacy_fee = None;
                                }
                                patched_add_ons.push(patched);
                            } else {
                                patched_add_ons.push(add_on.clone());
                            }
                        }
                    }
                    let add_ons: Vec<_> = patched_add_ons.iter().collect();
                    let events: Vec<_> = processed
                        .iter()
                        .flat_map(|p| std::iter::once(&p.event).chain(p.ended_event.iter()))
                        .collect();
                    let slot_transactions = crate::repositories::subscriptions::slots::ledger_rows(
                        conn,
                        tenant_id,
                        processed.iter().flat_map(|p| &p.slot_transactions),
                    )
                    .await?;

                    // Perform batch insertions
                    let mut inserted: Vec<CreatedSubscription> =
                        SubscriptionRow::insert_subscription_batch(conn, subscriptions)
                            .await
                            .map(|v| v.into_iter().map(Into::into).collect())?;
                    for proc in processed.iter() {
                        if let Some(portal) = &proc.portal {
                            crate::repositories::portal_policies::assign_subscription_portal_tx(
                                conn,
                                tenant_id,
                                proc.subscription.id,
                                portal,
                            )
                            .await?;
                        }
                    }
                    for (created, proc) in inserted.iter_mut().zip(processed.iter()) {
                        created.trial_duration = proc
                            .trial
                            .as_ref()
                            .and_then(|trial| i32::try_from(trial.days).ok());
                        let warned = warnings.remove(&created.id).unwrap_or_default();
                        created.warnings = warned.codes;
                        created.metrics_not_attributed = warned.metrics_not_attributed;
                    }

                    // An import's past was billed elsewhere, its current period's advance too:
                    // its facts bill from its next renewal, that period's arrears and usage with it.
                    for proc in processed.iter() {
                        let row = &proc.subscription;
                        if row.imported_at.is_some()
                            && matches!(
                                row.status,
                                diesel_models::enums::SubscriptionStatusEnum::Active
                                    | diesel_models::enums::SubscriptionStatusEnum::TrialActive
                            )
                            && let Some(end) = row.current_period_end
                        {
                            SubscriptionRow::set_reconcile_from(
                                conn,
                                row.id,
                                Some(end),
                                Some(row.current_period_start),
                            )
                            .await
                            .map_err(Into::<StoreErrorReport>::into)?;
                        }
                    }

                    for (proc, created) in processed.iter().zip(inserted.iter()) {
                        if !proc.entitlements.is_empty() {
                            crate::repositories::entitlements::insert_entitlement_specs(
                                conn,
                                proc.entitlements.clone(),
                                common_domain::ids::EntitlementEntityId::Subscription(created.id),
                                tenant_id,
                            )
                            .await?;
                        }
                    }

                    SubscriptionComponentRow::insert_subscription_component_batch(conn, components)
                        .map_err(Into::<StoreErrorReport>::into)
                        .await?;

                    crate::services::facts::record_inserted_tx(
                        conn,
                        actor,
                        &processed
                            .iter()
                            .map(|p| crate::services::facts::Inserted {
                                row: &p.subscription,
                                trial: p.trial.as_ref(),
                                timezone_history: p.timezone_history.clone(),
                            })
                            .collect::<Vec<_>>(),
                    )
                    .await?;
                    crate::services::trials::eligibility::record_trials_tx(
                        services,
                        conn,
                        actor,
                        &processed
                            .iter()
                            .filter_map(|p| {
                                p.trial.as_ref().map(|trial| {
                                    crate::services::trials::eligibility::InsertedTrial {
                                        subscription: &p.subscription,
                                        trial,
                                        timezone_history: p.timezone_history.clone(),
                                    }
                                })
                            })
                            .collect::<Vec<_>>(),
                    )
                    .await?;
                    for proc in processed.iter().filter(|p| {
                        p.trial.is_some()
                            && p.subscription.status
                                == diesel_models::enums::SubscriptionStatusEnum::TrialActive
                    }) {
                        crate::services::customer_emails::trials::enqueue_trial_started_email_tx(
                            conn,
                            tenant_id,
                            proc.subscription.id,
                        )
                        .await?;
                    }
                    // Before the phases: a seat add-on a phase adds bills the seats held (R-137).
                    SlotTransactionRow::insert_batch(conn, slot_transactions.iter().collect())
                        .map_err(Into::<StoreErrorReport>::into)
                        .await?;

                    for proc in processed {
                        if !proc.phases.is_empty() {
                            crate::services::plan_phases::materialize_tx(
                                services,
                                conn,
                                actor,
                                &proc.subscription,
                                proc.trial.as_ref().filter(|trial| trial.free).map(|trial| trial.days),
                                &proc.phases,
                            )
                            .await?;
                        }
                    }

                    // Snapshot plan minimums onto subscriptions (mirrors the component snapshot).
                    {
                        use diesel_models::subscription_adjustments::{
                            SubscriptionAdjustmentComponentRowNew, SubscriptionAdjustmentRowNew,
                        };

                        let mut minimum_rows: Vec<SubscriptionAdjustmentRowNew> = Vec::new();
                        let mut minimum_component_rows: Vec<SubscriptionAdjustmentComponentRowNew> =
                            Vec::new();
                        for (sub_idx, proc) in processed.iter().enumerate() {
                            // A creation-time override supersedes the plan snapshot entirely;
                            // an explicit drop suppresses the plan snapshot (no floor at all).
                            //
                            // The override scope is unresolved: it may name inline new-product
                            // extras whose product ids only exist after materialization above.
                            // Resolve them here against this subscription's components (existing
                            // product ids + the freshly-minted ones in `materialized`).
                            let effective: Option<(
                                i64,
                                meteroid_domain::plan_minimums::MinimumScope,
                                bool,
                            )> = match &proc.minimum_override {
                                Some((amount_subunit, create_scope)) => {
                                    let scope = if create_scope.is_all_components() {
                                        meteroid_domain::plan_minimums::MinimumScope::AllComponents
                                    } else {
                                        // (name, product_id) for this sub's components (existing
                                        // product ids + the freshly-minted ones in `materialized`).
                                        // resolve() rejects names that are ambiguous across them.
                                        let named_products: Vec<(
                                            String,
                                            common_domain::ids::ProductId,
                                        )> = proc
                                            .components
                                            .iter()
                                            .enumerate()
                                            .filter_map(|(comp_idx, comp)| {
                                                materialized
                                                    .get(&(sub_idx, comp_idx))
                                                    .map(|(p, _)| *p)
                                                    .or(comp.product_id)
                                                    .map(|pid| (comp.name.clone(), pid))
                                            })
                                            .collect();
                                        create_scope.resolve(&named_products).map_err(|e| {
                                            Report::new(StoreError::InvalidArgument(e))
                                        })?
                                    };
                                    Some((*amount_subunit, scope, true))
                                }
                                None if proc.drop_minimum => None,
                                None => proc
                                    .minimum
                                    .as_ref()
                                    .map(|pm| (pm.amount_subunit, pm.scope.clone(), false)),
                            };

                            if let Some((amount_subunit, scope, is_override)) = effective {
                                let subscription_id = proc.subscription.id;
                                minimum_rows.push(SubscriptionAdjustmentRowNew {
                                    subscription_id,
                                    kind: diesel_models::enums::AdjustmentKindEnum::Minimum,
                                    amount_subunit,
                                    includes_all_components: matches!(
                                        scope,
                                        meteroid_domain::plan_minimums::MinimumScope::AllComponents
                                    ),
                                    is_override,
                                    effective_from: proc.subscription.start_date,
                                });
                                if let meteroid_domain::plan_minimums::MinimumScope::Products(ids) =
                                    &scope
                                {
                                    for &product_id in ids {
                                        minimum_component_rows.push(
                                            SubscriptionAdjustmentComponentRowNew {
                                                subscription_id,
                                                kind: diesel_models::enums::AdjustmentKindEnum::Minimum,
                                                product_id,
                                                effective_from: proc.subscription.start_date,
                                            },
                                        );
                                    }
                                }
                            }
                        }
                        use diesel_models::subscription_adjustments::SubscriptionAdjustmentComponentRow;
                        SubscriptionAdjustmentRowNew::insert_batch(conn, &minimum_rows)
                            .map_err(Into::<StoreErrorReport>::into)
                            .await?;
                        SubscriptionAdjustmentComponentRow::insert_batch(
                            conn,
                            &minimum_component_rows,
                        )
                        .map_err(Into::<StoreErrorReport>::into)
                        .await?;
                    }

                    SubscriptionAddOnRow::insert_batch(conn, add_ons)
                        .map_err(Into::<StoreErrorReport>::into)
                        .await?;
                    crate::repositories::credit_overage::ensure_subscription_overage_priced_tx(
                        conn,
                        tenant_id,
                        None,
                        patched_components
                            .iter()
                            .map(|row| (row.subscription_id, row.price_id))
                            .chain(
                                patched_add_ons
                                    .iter()
                                    .map(|row| (row.subscription_id, row.price_id)),
                            ),
                    )
                    .await?;

                    let excluded: Vec<(uuid::Uuid, uuid::Uuid)> = processed
                        .iter()
                        .flat_map(|p| {
                            p.excluded_components
                                .iter()
                                .map(|c| (p.subscription.id.as_uuid(), c.as_uuid()))
                        })
                        .collect();
                    diesel_models::query::subscription_components::exclude_included(conn, &excluded)
                        .await
                        .map_err(Into::<StoreErrorReport>::into)?;

                    crate::repositories::subscriptions::usage_attribution::ensure_claims_uninvoiced(
                        conn,
                        tenant_id,
                        &owned_subscriptions
                            .iter()
                            .filter(|row| row.resource_id.is_some())
                            .map(|row| (row.customer_id, row.id))
                            .collect::<Vec<_>>(),
                        &owned_subscriptions.iter().map(|row| row.id).collect::<Vec<_>>(),
                    )
                    .await?;

                    // One instant for the codes and the offers redeemed with the subscriptions.
                    let redeemed_at = redeemed_at.unwrap_or_else(common_clock::now);
                    redeem_codes_tx(
                        services,
                        conn,
                        actor,
                        processed,
                        &patched_add_ons,
                        tenant_id,
                        skip_coupon_validation,
                        redeemed_at,
                    )
                    .await?;

                    crate::services::offers::apply::record_tx(
                        services,
                        conn,
                        actor,
                        &processed
                            .iter()
                            .map(|p| crate::services::offers::apply::Created {
                                subscription: &p.subscription,
                                timezone_history: p.timezone_history.clone(),
                                trial: p.trial.as_ref(),
                                offer: p.offer.as_ref(),
                            })
                            .collect::<Vec<_>>(),
                        redeemed_at,
                    )
                    .await?;

                    for (sub, proc) in inserted.iter().zip(processed.iter()) {
                        if let Some((term, defaulted)) = &proc.term {
                            crate::services::subscriptions::terms::write_creation_term_tx(
                                services, conn, actor, &proc.timezone_history, sub, term, *defaulted,
                            )
                            .await?;
                        }
                    }

                    SubscriptionEventRow::insert_batch(conn, events)
                        .map_err(Into::<StoreErrorReport>::into)
                        .await?;

                    services.insert_created_outbox_events_tx(conn, actor, &inserted, tenant_id, origin)
                        .await?;

                    // For pending_checkout subscriptions, create checkout sessions inside the transaction
                    // so the FK constraint on subscription_id is satisfied.
                    // Skip if skip_checkout_session is true (subscription created from checkout completion).
                    for (sub, proc) in inserted.iter().zip(processed.iter()) {
                        if sub.pending_checkout && !proc.skip_checkout_session && !proc.dry_run {
                            // Deserialize payment_methods_config from the processed subscription
                            let payment_methods_config: Option<PaymentMethodsConfig> = proc
                                .subscription
                                .payment_methods_config
                                .as_ref()
                                .map(|v| serde_json::from_value(v.clone()))
                                .transpose()
                                .map_err(|e| {
                                    StoreError::SerdeError("payment_methods_config".to_string(), e)
                                })?;

                            let create_session = CreateCheckoutSession {
                                tenant_id,
                                customer_id: sub.customer_id,
                                plan_version_id: sub.plan_version_id,
                                // The subscription it activates holds its option.
                                option: None,
                                billing_start_date: sub.billing_start_date,
                                billing_day_anchor: Some(sub.billing_day_anchor),
                                net_terms: Some(sub.net_terms),
                                offer: meteroid_domain::offers::OfferRequest::None,
                                trial: proc.trial.as_ref().map_or(
                                    meteroid_domain::trials::TrialRequest::None,
                                    |trial| meteroid_domain::trials::TrialRequest::Custom {
                                        length: meteroid_domain::trials::TrialLength::Days(
                                            trial.days,
                                        ),
                                        free: Some(trial.free),
                                        trial_plan: Some(trial.trial_plan_id),
                                        at_end: Some(trial.end_action.clone()),
                                        without_card: Some(trial.without_card.clone()),
                                    },
                                ),
                                end_date: sub.end_date,
                                auto_advance_invoices: true,
                                charge_automatically: true,
                                invoice_memo: sub.invoice_memo.clone(),
                                purchase_order: sub.purchase_order.clone(),
                                payment_methods_config,
                                components: None,
                                add_ons: None,
                                coupon_code: None,
                                coupon_ids: vec![],
                                expires_in_hours: None,
                                metadata: None,
                                checkout_type: CheckoutType::SubscriptionActivation,
                                subscription_id: Some(sub.id),
                                change_date: None,
                                billing_cycle: None,
                                success_url: None,
                                cancel_url: None,
                                resource_id: sub.resource_id,
                            };

                            let session_row: CheckoutSessionRowNew =
                                create_session.try_into_row(&proc.timezone_history)?;
                            session_row
                                .insert(conn)
                                .await
                                .map_err(|e| StoreError::DatabaseError(e.error))?;
                        }
                    }

                    // A subscription created already started sends its `Activated` as every start
                    // does (see `start.rs`); an import or a dry run starts nothing.
                    for (sub, proc) in inserted.iter().zip(processed.iter()) {
                        let started = match sub.status {
                            SubscriptionStatusEnum::Active => true,
                            SubscriptionStatusEnum::TrialActive => !sub.pending_checkout,
                            _ => false,
                        };
                        if started && !proc.skip_past_invoices && !proc.dry_run {
                            services
                                .emit_subscription_updated_tx(
                                    conn,
                                    tenant_id,
                                    sub.id,
                                    SubscriptionUpdateType::Activated,
                                )
                                .await?;
                        }
                    }

                    for (sub, proc) in inserted.iter().zip(processed.iter()) {
                        // Skip billing if subscription is not activated or pending checkout
                        if sub.activated_at.is_none() || sub.pending_checkout {
                            continue;
                        }

                        // Skip billing for migration mode subscriptions.
                        // The subscription is set up with current_period_end = today,
                        // so the cycle processing worker will pick it up and generate
                        // the invoice for the next period.
                        if proc.skip_past_invoices || proc.start_deferred || proc.dry_run {
                            continue;
                        }

                        // A subscription starting later is invoiced when the lifecycle starts it,
                        // on its start date (Stripe subscription schedules, Lago pending).
                        if sub.status == SubscriptionStatusEnum::PendingActivation {
                            continue;
                        }

                        // For subscriptions with trials, check if it's a free trial
                        // Skip billing for free trials; a paid trial falls through to billing
                        if proc.trial.as_ref().is_some_and(|trial| trial.free) {
                            continue;
                        }

                        services.bill_subscription_tx(
                            conn,
                            actor,
                            tenant_id,
                            sub.id,
                            InvoiceBillingMode::Immediate,
                        )
                        .await?;
                        services.book_created_mrr_tx(conn, tenant_id, sub.id).await?;
                    }

                    Ok::<_, StoreErrorReport>(inserted)
                }
                .scope_boxed()
            })
            .await?;

        // For pending_checkout subscriptions, generate checkout URLs
        // (sessions were already created inside the transaction above). Inserted in a
        // transaction of its own, the subscriptions are committed by now: a link that cannot be
        // issued is left out (logged) rather than failing a create a retry would make again. The
        // session stays the subscription's, a link to it is issued again on asking.
        let mut inserted_with_checkout_urls = Vec::with_capacity(res.len());

        for mut sub in res {
            if sub.pending_checkout
                && let Some(session) =
                    CheckoutSessionRow::get_by_subscription(conn, tenant_id, sub.id)
                        .await
                        .ok()
                        .flatten()
            {
                // A savepoint when the caller's transaction holds the insert: a failure here
                // leaves that transaction whole.
                let issued = self
                    .store
                    .transaction_with(conn, |conn| {
                        let session = &session;
                        async move {
                            self.store
                                .checkout_portal_token_tx(conn, session, false)
                                .await
                        }
                        .scope_boxed()
                    })
                    .await;
                match issued {
                    Ok(token) => {
                        sub.checkout_url = Some(format!("{}/checkout?token={}", public_url, token));
                    }
                    Err(error) => log::error!(
                        "No checkout link was issued for subscription {}: {error:?}",
                        sub.id
                    ),
                }
            }
            inserted_with_checkout_urls.push(sub);
        }

        Ok(inserted_with_checkout_urls)
    }

    pub async fn handle_post_insertion(
        &self,
        actor: &Actor,
        event_bus: Arc<dyn EventBus<Event>>,
        inserted: &[CreatedSubscription],
    ) -> StoreResult<()> {
        // Publish events
        self.publish_subscription_events(actor, event_bus, inserted)
            .await?;

        Ok(())
    }

    async fn publish_subscription_events(
        &self,
        actor: &Actor,
        event_bus: Arc<dyn EventBus<Event>>,
        subscriptions: &[CreatedSubscription],
    ) -> StoreResult<()> {
        let results = futures::future::join_all(subscriptions.iter().map(|sub| {
            event_bus.publish(Event::subscription_created(
                actor.clone(),
                sub.id,
                sub.tenant_id,
            ))
        }))
        .await;

        for (idx, res) in results.into_iter().enumerate() {
            if let Err(e) = res {
                log::error!("Failed to publish subscription event for subscription {idx}: {e}");
            }
        }

        Ok(())
    }
}
