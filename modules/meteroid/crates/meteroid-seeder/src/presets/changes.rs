//! A seeded subscription's changes (`Subscription::changes`), made through a customer's flows on
//! their day: the subscription is first billed up to it as the billing controller would have, so
//! what the change issues and its MRR movement carry its day.

use std::collections::HashMap;

use chrono::{Days, NaiveDate, Utc};
use common_domain::actor::Actor;
use common_domain::ids::{CreditUnitId, SubscriptionId, TenantId};
use meteroid_domain::errors::StoreError;
use meteroid_domain::managed_quantities::SeatChange;
use meteroid_domain::slot_transactions::{SeatCharge, SlotUpgradeBillingMode};
use meteroid_domain::subscription_amendment::{
    ComponentChanges, EditComponent, SubscriptionAmendment,
};
use meteroid_domain::subscription_changes::PlanChangeMode;
use meteroid_domain::subscription_components::{ComponentParameterization, ComponentParameters};
use meteroid_domain::subscription_phases::SubscriptionTermInput;
use meteroid_domain::{BillableMetric, FullPlan, StoreResult};
use meteroid_store::repositories::SubscriptionInterface;
use meteroid_store::repositories::subscriptions::SubscriptionInterfaceAuto;
use meteroid_store::services::InvoiceDelivery;
use meteroid_store::services::sandbox_replay::SandboxReplayInterface;
use meteroid_store::{Services, Store};

use crate::presets::scenarios::domain::{
    ChangeTiming, ChangeTo, Customer, PlannedChange, PriceComponent, Subscription, TermSpec,
};

/// How long before the renewal it waits for a change is asked, as a churn gives notice.
const ASKED_DAYS_AHEAD: u64 = 12;

pub(super) struct Changes<'a> {
    pub store: &'a Store,
    pub services: &'a Services,
    pub tenant_id: TenantId,
    pub plans: &'a HashMap<String, FullPlan>,
    pub metrics: &'a [BillableMetric],
    pub credit_units: &'a HashMap<String, CreditUnitId>,
    pub today: NaiveDate,
}

impl Changes<'_> {
    /// Makes `change` of `planned` on the subscription seeded from it: one between renewals at
    /// once on its day, one waiting for a renewal asked before it and applied with it. The
    /// subscription is billed up to it first.
    pub(super) async fn make(
        &self,
        customer: &Customer,
        planned: &Subscription,
        subscription_id: SubscriptionId,
        change: &PlannedChange,
        timing: ChangeTiming,
    ) -> StoreResult<()> {
        let on = change.on;
        let stored = match timing {
            ChangeTiming::Immediate => self.bill_until(subscription_id, on, true).await?,
            ChangeTiming::AtRenewal => {
                let stored = self.bill_until(subscription_id, on, false).await?;
                if stored.current_period_end != Some(on) {
                    return Err(StoreError::InvalidArgument(format!(
                        "{}'s change on {on} waits for a renewal, its period ends on {:?}",
                        customer.name, stored.current_period_end
                    ))
                    .into());
                }
                stored
            }
        };
        let timezone_history = stored.timezone_history;
        match &change.to {
            ChangeTo::Plan {
                plan_name,
                seats,
                term,
                ..
            } => {
                let target = self.plan(plan_name)?;
                let params = seat_params(target, *seats);
                match timing {
                    ChangeTiming::Immediate => {
                        Box::pin(self.services.change_plan_at(
                            Actor::System,
                            self.tenant_id,
                            subscription_id,
                            target.version.id.into(),
                            params,
                            timezone_history.start_of(on),
                        ))
                        .await?;
                    }
                    ChangeTiming::AtRenewal => {
                        self.services
                            .schedule_plan_change(
                                Actor::System,
                                subscription_id,
                                self.tenant_id,
                                target.version.id,
                                params,
                            )
                            .await?;
                    }
                }
                if let Some(term) = term {
                    self.sign(subscription_id, on, term).await?;
                }
            }
            ChangeTo::Seats(seats) => {
                let held = self.plan(planned.plan_on(on))?;
                let asked = match timing {
                    ChangeTiming::Immediate => timezone_history.start_of(on),
                    ChangeTiming::AtRenewal => timezone_history.start_of(
                        on.checked_sub_days(Days::new(ASKED_DAYS_AHEAD))
                            .unwrap_or(on)
                            .max(stored.current_period_start),
                    ),
                };
                Box::pin(self.services.update_subscription_slots_at(
                    Actor::System,
                    self.tenant_id,
                    subscription_id,
                    seat_charge(held)?,
                    SeatChange::To(*seats),
                    SlotUpgradeBillingMode::Optimistic,
                    asked,
                ))
                .await?;
            }
            ChangeTo::Prices(components) => {
                let amendment = self
                    .repricing(customer, subscription_id, components)
                    .await?;
                Box::pin(self.services.apply_amendment_immediate_at(
                    Actor::System,
                    subscription_id,
                    self.tenant_id,
                    amendment,
                    on,
                ))
                .await?;
            }
        }
        // Applied with its renewal, as the controller applies it on that day.
        if timing == ChangeTiming::AtRenewal {
            self.bill_until(subscription_id, on, true).await?;
        }
        Ok(())
    }

    /// Bills the subscription at each of its boundaries up to `until` (through it when `through`),
    /// as the controller would have, each document issued at its boundary.
    async fn bill_until(
        &self,
        subscription_id: SubscriptionId,
        until: NaiveDate,
        through: bool,
    ) -> StoreResult<meteroid_domain::Subscription> {
        let mut stepped: Option<NaiveDate> = None;
        loop {
            let stored = self
                .store
                .get_subscription(self.tenant_id, subscription_id)
                .await?;
            let next = stored
                .current_period_end
                .map_or(stored.start_date, |end| end.max(stored.start_date));
            if next > until || (next == until && !through) {
                return Ok(stored);
            }
            if stepped == Some(next) {
                return Err(StoreError::InvalidArgument(format!(
                    "subscription {subscription_id} is not billed past {next}"
                ))
                .into());
            }
            // Boxed: the billing chain under it is deeper than a worker thread's stack.
            Box::pin(self.services.bill_subscription_period_at(
                self.tenant_id,
                subscription_id,
                stored.timezone_history.start_of(next),
                InvoiceDelivery::Normal,
            ))
            .await?;
            stepped = Some(next);
        }
    }

    /// The contract signed with a plan change on `on`: its end on the billing grid, rolled past
    /// today while it renews.
    async fn sign(
        &self,
        subscription_id: SubscriptionId,
        on: NaiveDate,
        term: &TermSpec,
    ) -> StoreResult<()> {
        let stored = self
            .store
            .get_subscription(self.tenant_id, subscription_id)
            .await?;
        let today = self.today.max(stored.timezone_history.day_of(Utc::now()));
        let term_end = term
            .end_after(on, u32::from(stored.billing_day_anchor), today)
            .ok_or_else(|| {
                StoreError::InvalidArgument(format!("the term signed on {on} has no end"))
            })?;
        crate::schedules::write_subscription_term(
            self.services,
            Actor::System,
            self.tenant_id,
            subscription_id,
            SubscriptionTermInput {
                term_end,
                auto_renew: term.auto_renew,
                renewal_months: term.renewal_months,
                uplift_percent: term.uplift_percent,
                notice_days: term.notice_days,
                cancellation: None,
            },
        )
        .await?;
        Ok(())
    }

    /// The live components named like `components`, each priced as given in the customer's
    /// currency.
    async fn repricing(
        &self,
        customer: &Customer,
        subscription_id: SubscriptionId,
        components: &[PriceComponent],
    ) -> StoreResult<SubscriptionAmendment> {
        let details = self
            .store
            .get_subscription_details(self.tenant_id, subscription_id)
            .await?;
        let edited = components
            .iter()
            .map(|component| {
                let live = details
                    .price_components
                    .iter()
                    .find(|c| c.name == component.name && c.effective_to.is_none())
                    .ok_or_else(|| {
                        StoreError::ValueNotFound(format!(
                            "{} has no live component {}",
                            customer.name, component.name
                        ))
                    })?;
                let price_entry = component
                    .to_domain(self.metrics, &customer.currency, self.credit_units)?
                    .prices
                    .into_iter()
                    .next()
                    .ok_or_else(|| {
                        StoreError::InvalidArgument(format!("{} has no price", component.name))
                    })?;
                Ok(EditComponent {
                    subscription_component_id: live.id,
                    name: Some(component.name.clone()),
                    price_entry,
                })
            })
            .collect::<StoreResult<Vec<_>>>()?;
        Ok(SubscriptionAmendment {
            apply_mode: PlanChangeMode::Immediate,
            component_changes: ComponentChanges {
                edited,
                ..Default::default()
            },
            add_on_changes: Default::default(),
        })
    }

    fn plan(&self, name: &str) -> StoreResult<&FullPlan> {
        self.plans
            .get(name)
            .ok_or_else(|| StoreError::ValueNotFound(format!("Plan was not found : {name}")).into())
    }
}

fn seats_component(plan: &FullPlan) -> Option<&meteroid_domain::price_components::PriceComponent> {
    plan.price_components
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("Seats"))
}

fn seat_charge(plan: &FullPlan) -> StoreResult<SeatCharge> {
    seats_component(plan)
        .map(|c| SeatCharge::Component(c.id))
        .ok_or_else(|| {
            StoreError::ValueNotFound(format!("Plan {} sells no seats", plan.plan.name)).into()
        })
}

/// `seats` on the target plan's seat charge; none keeps the seats held.
fn seat_params(plan: &FullPlan, seats: Option<u32>) -> Vec<ComponentParameterization> {
    seats
        .and_then(|seats| {
            seats_component(plan).map(|c| ComponentParameterization {
                component_id: c.id,
                parameters: ComponentParameters {
                    initial_slot_count: Some(seats),
                    billing_period: None,
                    committed_capacity: None,
                },
            })
        })
        .into_iter()
        .collect()
}
