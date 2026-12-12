//! A customer whose subscription was cancelled returns to its product line's free sign-up plan,
//! when the journey takes cancelled customers back (`returns_cancelled`).
use crate::repositories::credit::customer_credit::lock_customer_tx;
use crate::repositories::customers::CustomersInterfaceAuto;
use crate::services::ServicesEdge;
use crate::services::signup::SignupPlan;
use common_domain::actor::Actor;
use common_domain::ids::{CustomerId, PlanId, ProductFamilyId, TenantId};
use diesel_models::plans::PlanRow;
use diesel_models::product_family_journeys::ProductFamilyJourneyRow;
use diesel_models::query::product_family_journeys::{families_returning, is_planless};
use meteroid_domain::StoreResult;
use meteroid_domain::eligibility::{self, CustomerFacts};
use meteroid_domain::errors::StoreError;
use meteroid_domain::outbox_event::SubscriptionOrigin;
use scoped_futures::ScopedFutureExt;

impl ServicesEdge {
    /// The name of the free plan a cancellation of a subscription to `plan_id` returns its
    /// customer to; none when its product line takes no cancelled customer back, or when it is
    /// that plan already.
    pub async fn cancel_returns_to(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
    ) -> StoreResult<Option<String>> {
        let family = {
            let mut conn = self.store.get_conn().await?;
            let family = PlanRow::find_by_id(&mut conn, plan_id, tenant_id)
                .await?
                .product_family_id;
            let journey = ProductFamilyJourneyRow::find(&mut conn, tenant_id, family).await?;
            match journey {
                Some(journey)
                    if journey.cancelled_return_since.is_some()
                        && journey
                            .signup_plan_id
                            .is_some_and(|signup| signup != plan_id) =>
                {
                    family
                }
                _ => return Ok(None),
            }
        };
        Ok(self
            .signup_plan(tenant_id, Some(family))
            .await
            .ok()
            .filter(SignupPlan::free)
            .map(|plan| plan.plan_name))
    }

    /// Starts the customer on the free sign-up plan of each product line that takes it back
    /// (`families_returning`). A plan that can no longer take it (no longer free, not sold in its
    /// currency, its rule leaving it off) leaves it on none, logged.
    pub(crate) async fn return_cancelled_customer(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<()> {
        let families = {
            let mut conn = self.store.get_conn().await?;
            families_returning(&mut conn, tenant_id, customer_id).await?
        };
        for family in families {
            match self
                .return_to_signup_plan(tenant_id, family, customer_id)
                .await
            {
                Ok(()) => {}
                Err(error) if matches!(error.current_context(), StoreError::InvalidArgument(_)) => {
                    log::warn!(
                        "Cancelled customer {customer_id} not returned to the sign-up plan of \
                         product line {family}: {error}"
                    );
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    async fn return_to_signup_plan(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        customer_id: CustomerId,
    ) -> StoreResult<()> {
        let plan = self.signup_plan(tenant_id, Some(product_family_id)).await?;
        if !plan.free() {
            return Err(error_stack::Report::new(StoreError::InvalidArgument(
                "the sign-up plan is no longer free".to_owned(),
            )));
        }
        let customer = self
            .store
            .find_customer_by_id(customer_id, tenant_id)
            .await?;
        if let Some(rule) = plan.eligibility.as_ref() {
            eligibility::check(rule, &CustomerFacts::of(&customer)).map_err(|why| {
                error_stack::Report::new(StoreError::InvalidArgument(why.message()))
            })?;
        }
        let currency = customer
            .currency
            .clone()
            .unwrap_or_else(|| plan.plan_currency().to_owned());
        let offer = plan.offer(&currency, &[])?;
        let actor = Actor::System;
        let inserted = self
            .store
            .transaction(|conn| {
                let (actor, customer, offer) = (&actor, &customer, &offer);
                async move {
                    // The lock every subscription insert takes: none commits for the customer
                    // between the check and this one.
                    lock_customer_tx(conn, tenant_id, customer.id).await?;
                    if !is_planless(conn, tenant_id, product_family_id, customer.id).await? {
                        return Ok(Vec::new());
                    }
                    self.subscribe_on_signup_tx(
                        conn,
                        actor,
                        tenant_id,
                        customer,
                        offer,
                        Some(SubscriptionOrigin::CancelledReturn),
                    )
                    .await
                }
                .scope_boxed()
            })
            .await?;
        if inserted.is_empty() {
            return Ok(());
        }
        self.services
            .handle_post_insertion(&actor, self.store.eventbus.clone(), &inserted)
            .await
    }
}
