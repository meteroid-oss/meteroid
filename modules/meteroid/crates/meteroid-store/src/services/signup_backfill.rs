//! Starts the customers of a product line with no plan there on its free sign-up plan.
use std::collections::BTreeSet;

use crate::repositories::credit::customer_credit::lock_customer_tx;
use crate::repositories::customers::CustomersInterfaceAuto;
use crate::services::ServicesEdge;
use crate::services::signup::SignupPlan;
use common_domain::actor::Actor;
use common_domain::ids::{
    BaseId, BatchJobId, CustomerId, PlanVersionId, ProductFamilyId, SubscriptionId, TenantId,
};
use diesel_models::batch_jobs::BatchJobEntityRowNew;
use diesel_models::query::product_family_journeys::{
    PlanlessCandidates, count_planless, count_unfinished, is_planless, planless_customer_facts,
    planless_customer_ids, planless_customers_page,
};
use error_stack::Report;
use meteroid_domain::Address;
use meteroid_domain::StoreResult;
use meteroid_domain::eligibility::{self, CustomerFacts};
use meteroid_domain::errors::StoreError;
use meteroid_domain::outbox_event::SubscriptionOrigin;
use scoped_futures::ScopedFutureExt;

/// Who a backfill would start on the sign-up plan, and who it leaves off, as counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignupBackfillPreview {
    pub plan_name: String,
    /// Started on the plan.
    pub customers: u32,
    /// A subscription of theirs in the product line ended: started only when asked for.
    pub churned: u32,
    /// Left off: they pay in a currency the plan is not sold in.
    pub not_sold: u32,
    /// The plan has an eligibility rule: the backfill skips the customers it leaves off.
    pub eligibility_rule: bool,
    /// Left off by the plan's eligibility rule.
    pub not_eligible: u32,
    /// Left off: their start here is unfinished (pending activation, or a trial whose checkout
    /// never settled), so they hold a plan already.
    pub unfinished: u32,
}

/// The customers a backfill review lists, as the preview counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackfillGroup {
    /// Started: no plan in the product line and none ended there.
    ToStart,
    /// Their plan in the product line ended: started only when asked for, unless left off.
    Ended,
    /// Never had a plan there and left off, or with an unfinished start there.
    LeftOff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOffReason {
    /// A subscription pending its activation or a trial's checkout, none active.
    Unfinished,
    /// They pay in a currency the plan is not sold in.
    NotSold,
    NotEligible,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackfillCustomer {
    pub id: CustomerId,
    pub name: String,
    pub email: Option<String>,
    /// Upper-case; empty for none yet.
    pub currency: String,
    pub left_off: Option<LeftOffReason>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackfillCustomers {
    pub customers: Vec<BackfillCustomer>,
    pub has_more: bool,
}

pub const BACKFILL_CUSTOMERS_MAX: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackfillOutcome {
    Subscribed(SubscriptionId),
    /// Archived, or on a plan of the product line, since the preview.
    Skipped,
    /// Left off by the plan's eligibility rule.
    NotEligible,
}

/// The currency `plan` is offered in to the customers counted in `currency`: the one a customer
/// without one signs up in (`SignupPlan::plan_currency`) for those counted in the empty currency.
fn offered_in<'a>(plan: &'a SignupPlan, currency: &'a str) -> &'a str {
    if currency.is_empty() {
        plan.plan_currency()
    } else {
        currency
    }
}

/// Whether `rule` lets in a customer, on what the backfill reads of them.
fn eligible(
    rule: &eligibility::Eligibility,
    billing_address: Option<&serde_json::Value>,
    custom_properties: &serde_json::Value,
) -> bool {
    let country = billing_address
        .cloned()
        .and_then(|address| serde_json::from_value::<Address>(address).ok())
        .and_then(|address| address.country)
        .map(|country| country.code.clone());
    eligibility::check(rule, &CustomerFacts::new(country, custom_properties)).is_ok()
}

impl ServicesEdge {
    /// The currencies of the customers with no plan in `product_family_id` that `plan` is sold in.
    async fn sold_currencies(
        conn: &mut diesel_models::PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        plan: &SignupPlan,
    ) -> StoreResult<Vec<String>> {
        Ok(count_planless(conn, tenant_id, product_family_id)
            .await?
            .into_iter()
            .map(|count| count.currency)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|currency| plan.offer(offered_in(plan, currency), &[]).is_ok())
            .collect())
    }

    async fn free_signup_plan(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<SignupPlan> {
        let plan = self.signup_plan(tenant_id, Some(product_family_id)).await?;
        if !plan.free() {
            return Err(Report::new(StoreError::InvalidArgument(
                "Only a free sign-up plan can start existing customers: this one charges, grants \
                 credit, reads usage or has a minimum commitment"
                    .to_owned(),
            )));
        }
        Ok(plan)
    }

    /// How many customers of `product_family_id` with no plan there a backfill would start on its
    /// free sign-up plan; with `include_churned`, those whose subscription there ended too.
    pub async fn signup_backfill_preview(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        include_churned: bool,
    ) -> StoreResult<SignupBackfillPreview> {
        let plan = self.free_signup_plan(tenant_id, product_family_id).await?;
        let mut conn = self.store.get_conn().await?;
        let counts = count_planless(&mut conn, tenant_id, product_family_id).await?;
        let mut preview = SignupBackfillPreview {
            plan_name: plan.plan_name.clone(),
            customers: 0,
            churned: 0,
            not_sold: 0,
            eligibility_rule: plan.eligibility.is_some(),
            not_eligible: 0,
            unfinished: u32::try_from(
                count_unfinished(&mut conn, tenant_id, product_family_id).await?,
            )
            .unwrap_or(u32::MAX),
        };
        let mut sold = BTreeSet::new();
        for count in counts {
            let customers = u32::try_from(count.customers).unwrap_or(u32::MAX);
            if count.churned {
                preview.churned += customers;
                if !include_churned {
                    continue;
                }
            }
            if plan.offer(offered_in(&plan, &count.currency), &[]).is_err() {
                preview.not_sold += customers;
            } else {
                preview.customers += customers;
                sold.insert(count.currency);
            }
        }
        // The rule is checked as the backfill checks it, on what it reads of each customer.
        if let Some(rule) = plan.eligibility.as_ref() {
            let sold: Vec<String> = sold.into_iter().collect();
            let facts = planless_customer_facts(
                &mut conn,
                tenant_id,
                product_family_id,
                &sold,
                include_churned,
            )
            .await?;
            let not_eligible = facts
                .iter()
                .filter(|facts| {
                    !eligible(
                        rule,
                        facts.billing_address.as_ref(),
                        &facts.custom_properties,
                    )
                })
                .count();
            preview.not_eligible = u32::try_from(not_eligible).unwrap_or(u32::MAX);
            preview.customers = preview.customers.saturating_sub(preview.not_eligible);
        }
        Ok(preview)
    }

    /// The customers `signup_backfill_preview` counts, by id, and the plan version they start on.
    pub async fn signup_backfill_customers(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        include_churned: bool,
    ) -> StoreResult<(PlanVersionId, Vec<CustomerId>)> {
        let plan = self.free_signup_plan(tenant_id, product_family_id).await?;
        let mut conn = self.store.get_conn().await?;
        let sold = Self::sold_currencies(&mut conn, tenant_id, product_family_id, &plan).await?;
        let customers = planless_customer_ids(
            &mut conn,
            tenant_id,
            product_family_id,
            &sold,
            include_churned,
        )
        .await?;
        Ok((plan.plan_version_id(), customers))
    }

    /// The first `limit` customers of `group` by name (at most `BACKFILL_CUSTOMERS_MAX`), each
    /// left off as the backfill would leave them off.
    pub async fn signup_backfill_customer_list(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        group: BackfillGroup,
        limit: usize,
    ) -> StoreResult<BackfillCustomers> {
        const BATCH: usize = 200;
        let limit = limit.clamp(1, BACKFILL_CUSTOMERS_MAX);
        let plan = self.free_signup_plan(tenant_id, product_family_id).await?;
        let rule = plan.eligibility.as_ref();
        let mut conn = self.store.get_conn().await?;
        let sold = Self::sold_currencies(&mut conn, tenant_id, product_family_id, &plan).await?;
        let candidates = match group {
            BackfillGroup::ToStart => PlanlessCandidates::Never,
            BackfillGroup::Ended => PlanlessCandidates::Ended,
            // Those in a sold currency are left off only by the rule, read here.
            BackfillGroup::LeftOff => PlanlessCandidates::LeftOff {
                all_currencies: rule.is_some(),
            },
        };
        let mut customers = Vec::new();
        let mut after: Option<(String, CustomerId)> = None;
        // The rule is checked here, not in SQL: read in batches until the page is full.
        loop {
            let rows = planless_customers_page(
                &mut conn,
                tenant_id,
                product_family_id,
                candidates,
                &sold,
                after.as_ref().map(|(name, id)| (name.as_str(), *id)),
                (BATCH.max(limit + 1)) as i64,
            )
            .await?;
            let exhausted = rows.len() < BATCH.max(limit + 1);
            after = rows.last().map(|row| (row.name.clone(), row.id));
            for row in rows {
                let left_off = if row.unfinished {
                    Some(LeftOffReason::Unfinished)
                } else if !sold.contains(&row.currency) {
                    Some(LeftOffReason::NotSold)
                } else if rule.is_some_and(|rule| {
                    !eligible(rule, row.billing_address.as_ref(), &row.custom_properties)
                }) {
                    Some(LeftOffReason::NotEligible)
                } else {
                    None
                };
                let listed = match group {
                    BackfillGroup::ToStart => left_off.is_none(),
                    BackfillGroup::Ended => true,
                    BackfillGroup::LeftOff => left_off.is_some(),
                };
                if listed {
                    customers.push(BackfillCustomer {
                        id: row.id,
                        name: row.name,
                        email: row.billing_email,
                        currency: row.currency,
                        left_off,
                    });
                }
            }
            if exhausted || customers.len() > limit {
                break;
            }
        }
        let has_more = customers.len() > limit;
        customers.truncate(limit);
        Ok(BackfillCustomers {
            customers,
            has_more,
        })
    }

    /// Starts `customer_id` on the free sign-up plan of `product_family_id`, `plan_version_id`
    /// still, unless archived, on a plan there by now, or left off by its rule. The plan writes no
    /// document, so nothing is sent. The subscription is recorded as `batch_job`'s with it.
    pub async fn backfill_signup_plan(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
        plan_version_id: PlanVersionId,
        batch_job: Option<BatchJobId>,
        customer_id: CustomerId,
    ) -> StoreResult<BackfillOutcome> {
        let plan = self.free_signup_plan(tenant_id, product_family_id).await?;
        if plan.plan_version_id() != plan_version_id {
            return Err(Report::new(StoreError::InvalidArgument(
                "The sign-up plan changed since these customers were previewed".to_owned(),
            )));
        }
        let customer = self
            .store
            .find_customer_by_id(customer_id, tenant_id)
            .await?;
        if plan
            .eligibility
            .as_ref()
            .is_some_and(|rule| eligibility::check(rule, &CustomerFacts::of(&customer)).is_err())
        {
            return Ok(BackfillOutcome::NotEligible);
        }
        let currency = customer
            .currency
            .clone()
            .unwrap_or_else(|| plan.plan_currency().to_owned());
        let offer = plan.offer(&currency, &[])?;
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
                    let inserted = self
                        .subscribe_on_signup_tx(
                            conn,
                            actor,
                            tenant_id,
                            customer,
                            offer,
                            Some(SubscriptionOrigin::SignupPlanBackfill),
                        )
                        .await?;
                    if let Some(batch_job_id) = batch_job {
                        let entities: Vec<_> = inserted
                            .iter()
                            .map(|created| BatchJobEntityRowNew {
                                batch_job_id,
                                tenant_id,
                                entity_type: "subscription".to_owned(),
                                entity_id: created.id.as_uuid(),
                            })
                            .collect();
                        BatchJobEntityRowNew::insert_batch(conn, &entities).await?;
                    }
                    Ok(inserted)
                }
                .scope_boxed()
            })
            .await?;
        let Some(created) = inserted.first() else {
            return Ok(BackfillOutcome::Skipped);
        };
        let id = created.id;
        self.services
            .handle_post_insertion(&actor, self.store.eventbus.clone(), &inserted)
            .await?;
        Ok(BackfillOutcome::Subscribed(id))
    }
}
