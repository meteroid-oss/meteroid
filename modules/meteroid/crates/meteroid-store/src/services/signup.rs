//! A customer created asking for it starts on its product family's sign-up plan.
use crate::repositories::ProductFamilyJourneysInterface;
use crate::repositories::customers::CustomersInterfaceAuto;
use crate::repositories::price_components::PriceComponentInterface;
use crate::services::ServicesEdge;
use common_domain::actor::Actor;
use common_domain::ids::{CustomerId, PlanVersionId, ProductFamilyId, TenantId};
use common_eventbus::Event;
use diesel_models::invoicing_entities::InvoicingEntityProvidersRow;
use diesel_models::plan_versions::PlanVersionFilter;
use diesel_models::plans::PlanRow;
use diesel_models::product_family_journeys::ProductFamilyJourneyRow;
use error_stack::Report;
use meteroid_domain::PaymentMethodsConfig;
use meteroid_domain::StoreResult;
use meteroid_domain::customer_acquisition::Arrival;
use meteroid_domain::eligibility::{self, CustomerFacts, Eligibility};
use meteroid_domain::enums::SubscriptionActivationCondition;
use meteroid_domain::errors::StoreError;
use meteroid_domain::outbox_event::SubscriptionOrigin;
use meteroid_domain::plan_options::{PlanOption, PlanOptionRef};
use meteroid_domain::price_cells::{resolve_option, sold_options};
use meteroid_domain::price_components::PriceComponent;
use meteroid_domain::usage_levels::{ChosenLevel, starting_levels};
use meteroid_domain::{
    ComponentParameterization, CreateSubscription, CreateSubscriptionComponents,
    CreatedSubscription, SubscriptionNew,
};
use meteroid_domain::{Customer, CustomerNew};
use scoped_futures::ScopedFutureExt;

/// What a sign-up subscribes to, resolved before the customer is created.
#[derive(Clone, Debug)]
pub struct SignupOffer {
    pub product_family_id: ProductFamilyId,
    pub plan_version_id: PlanVersionId,
    /// The plan option it starts on.
    pub option: Option<PlanOption>,
    /// The customer's.
    pub currency: String,
    /// Who may get the plan; checked on the customer it subscribes.
    pub eligibility: Option<Eligibility>,
    /// The level each usage-levels charge starts on (`starting_levels`).
    pub levels: Vec<ComponentParameterization>,
}

fn invalid(message: String) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message))
}

/// A product line's sign-up plan, as a customer created by hand can start on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignupPlanSummary {
    pub product_family_id: ProductFamilyId,
    pub plan_name: String,
    /// Writes no document: billing nothing, granting no credit, reading no usage.
    pub free: bool,
}

/// Bills nothing, grants no credit and reads no usage, with no minimum commitment to fill: a
/// subscription to a plan of `components` writes no document.
pub(crate) fn writes_no_document(components: &[PriceComponent], has_minimum: bool) -> bool {
    meteroid_domain::price_components::bills_nothing(components, has_minimum)
        && !components.iter().any(|component| {
            component
                .fee_structure
                .as_ref()
                .or(component
                    .legacy_pricing
                    .as_ref()
                    .map(|legacy| &legacy.fee_structure))
                .is_some_and(|structure| structure.metric_id().is_some())
        })
}

/// A product line's sign-up plan, before the currency of the customer it signs up.
pub(crate) struct SignupPlan {
    pub product_family_id: ProductFamilyId,
    pub plan_name: String,
    plan_version_id: PlanVersionId,
    plan_currency: String,
    /// The tenant's: a customer without a currency signs up in it to a plan billing nothing.
    tenant_currency: String,
    signup_option: Option<String>,
    pub eligibility: Option<Eligibility>,
    components: Vec<PriceComponent>,
    options: Vec<PlanOption>,
    has_minimum: bool,
}

impl SignupPlan {
    /// Bills nothing, grants no credit and reads no usage, in any option and currency, with no
    /// minimum commitment to fill: a subscription to it writes no document.
    pub fn free(&self) -> bool {
        writes_no_document(&self.components, self.has_minimum)
    }

    pub fn plan_version_id(&self) -> PlanVersionId {
        self.plan_version_id
    }

    /// It bills nothing (`bills_nothing`): offered in every currency (ADR-0028).
    fn bills_nothing(&self) -> bool {
        meteroid_domain::price_components::bills_nothing(&self.components, self.has_minimum)
    }

    /// The currency a customer without one signs up in: the plan's, else for a plan billing
    /// nothing the tenant's, which the subscription takes provisionally (ADR-0028).
    pub fn plan_currency(&self) -> &str {
        if self.bills_nothing() {
            &self.tenant_currency
        } else {
            &self.plan_currency
        }
    }

    /// As a customer in `currency` takes it: on the journey's option, else the first sold in
    /// that currency. Refused when that option is not sold in it. Its usage-levels charges
    /// start on `levels`, else their lowest.
    pub fn offer(&self, currency: &str, levels: &[ChosenLevel]) -> StoreResult<SignupOffer> {
        let components = &self.components;
        let options = &self.options;
        let currency = currency.trim().to_ascii_uppercase();
        // A plan billing nothing is offered in every currency, its first public option by default.
        let unpriced = self.bills_nothing();
        // Never a hidden option unless the journey names it: sign-up is public.
        let default = || {
            sold_options(options, components, &currency)
                .into_iter()
                .find(|option| !option.hidden)
        };
        let option = match self.signup_option.as_deref() {
            // An alias the version lost falls back to its default, as at a plan change.
            Some(alias) => resolve_option(options, Some(&PlanOptionRef::Alias(alias.into())))
                .ok()
                .or_else(default),
            None => default(),
        }
        .or_else(|| {
            unpriced
                .then(|| {
                    options
                        .iter()
                        .find(|option| !option.hidden)
                        .or(options.first())
                })
                .flatten()
        })
        .cloned();
        let sold = unpriced
            || option.as_ref().is_some_and(|option| {
                crate::services::subscriptions::currency::pricing(option, &currency)
                    .sells(components)
            });
        if !sold {
            return Err(invalid(format!(
                "The sign-up plan is not offered in {currency}"
            )));
        }
        if !unpriced && !currency.eq_ignore_ascii_case(&self.plan_currency) && self.has_minimum {
            return Err(invalid(format!(
                "The sign-up plan's minimum commitment is in {}: it cannot sign up customers in {currency}",
                self.plan_currency
            )));
        }
        let mut sold_cells = components.clone();
        if let Some(option) = option.as_ref() {
            crate::services::subscriptions::currency::pricing(option, &currency)
                .narrow(&mut sold_cells);
        }
        let levels = starting_levels(&sold_cells, levels).map_err(Report::new)?;
        Ok(SignupOffer {
            product_family_id: self.product_family_id,
            plan_version_id: self.plan_version_id,
            option,
            currency,
            eligibility: self.eligibility.clone(),
            levels,
        })
    }
}

impl ServicesEdge {
    /// The sign-up plan of `product_family_id`, or of the only family that has one, as a customer
    /// in `currency` takes it: on the journey's option, else the first sold in that currency.
    /// Refused when that option is not sold in it. Its usage-levels charges start on their lowest.
    pub async fn signup_offer(
        &self,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        currency: &str,
    ) -> StoreResult<SignupOffer> {
        self.signup_offer_at_levels(tenant_id, product_family_id, currency, &[])
            .await
    }

    /// `signup_offer`, each usage-levels charge on the level `levels` picks for it, else its
    /// lowest: the level the pricing page reads the plan's price from. A level not of the cell
    /// sold is refused.
    pub async fn signup_offer_at_levels(
        &self,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        currency: &str,
        levels: &[ChosenLevel],
    ) -> StoreResult<SignupOffer> {
        self.signup_offer_for(tenant_id, product_family_id, Some(currency), levels)
            .await
    }

    /// `signup_offer_at_levels` for a customer in `currency`, else in the one a customer without
    /// one signs up in (`SignupPlan::plan_currency`).
    pub async fn signup_offer_for(
        &self,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
        currency: Option<&str>,
        levels: &[ChosenLevel],
    ) -> StoreResult<SignupOffer> {
        let plan = self.signup_plan(tenant_id, product_family_id).await?;
        let currency = currency.unwrap_or(plan.plan_currency()).to_owned();
        plan.offer(&currency, levels)
    }

    /// The sign-up plans that can sign a customer up, one a product line.
    pub async fn list_signup_plans(
        &self,
        tenant_id: TenantId,
    ) -> StoreResult<Vec<SignupPlanSummary>> {
        let journeys = {
            let mut conn = self.store.get_conn().await?;
            ProductFamilyJourneyRow::list(&mut conn, tenant_id).await?
        };
        let mut plans = Vec::new();
        for journey in journeys.into_iter().filter(|j| j.signup_plan_id.is_some()) {
            match self
                .signup_plan(tenant_id, Some(journey.product_family_id))
                .await
            {
                Ok(plan) => plans.push(SignupPlanSummary {
                    product_family_id: plan.product_family_id,
                    free: plan.free(),
                    plan_name: plan.plan_name,
                }),
                Err(report)
                    if matches!(report.current_context(), StoreError::InvalidArgument(_)) => {}
                Err(report) => return Err(report),
            }
        }
        Ok(plans)
    }

    /// The sign-up plan of `product_family_id`, or of the only family that has one, whatever
    /// the currency: refused when it cannot sign anyone up.
    pub(crate) async fn signup_plan(
        &self,
        tenant_id: TenantId,
        product_family_id: Option<ProductFamilyId>,
    ) -> StoreResult<SignupPlan> {
        let mut conn = self.store.get_conn().await?;
        let journey = match product_family_id {
            Some(id) => self.store.get_product_family_journey(tenant_id, id).await?,
            None => {
                let mut with_plan: Vec<_> = ProductFamilyJourneyRow::list(&mut conn, tenant_id)
                    .await?
                    .into_iter()
                    .filter(|journey| journey.signup_plan_id.is_some())
                    .collect();
                match (with_plan.pop(), with_plan.is_empty()) {
                    (Some(only), true) => only.into(),
                    (Some(_), false) => {
                        return Err(invalid(
                            "Several product lines have a sign-up plan: name the product line"
                                .to_owned(),
                        ));
                    }
                    (None, _) => {
                        return Err(invalid("No product line has a sign-up plan".to_owned()));
                    }
                }
            }
        };
        let plan_id = journey
            .signup_plan_id
            .ok_or_else(|| invalid("This product line has no sign-up plan".to_owned()))?;
        let plan = PlanRow::get_with_version_by_id(
            &mut conn,
            plan_id,
            tenant_id,
            PlanVersionFilter::Active,
        )
        .await?;
        if plan.plan.pricing_sales_led {
            return Err(invalid(
                "The sign-up plan is sold by contacting sales".to_owned(),
            ));
        }
        let eligibility = Eligibility::from_row(plan.plan.eligibility.clone());
        let version = plan
            .version
            .ok_or_else(|| invalid("Publish the sign-up plan first".to_owned()))?;
        let components = self
            .store
            .list_price_components_with_conn(&mut conn, version.id, tenant_id)
            .await?;
        let has_minimum = crate::repositories::plans::load_plan_minimum(&mut conn, version.id)
            .await?
            .is_some();
        crate::repositories::product_family_journeys::signup_ready(
            plan.plan.plan_type.clone(),
            crate::services::trials::resolve::starts_free_tx(&mut conn, tenant_id, version.plan_id)
                .await?,
            &components,
            has_minimum,
        )
        .map_err(|message| invalid(message.to_owned()))?;
        let options = crate::services::subscriptions::currency::plan_options_of(
            &mut conn,
            tenant_id,
            &[version.id],
        )
        .await?
        .remove(&version.id)
        .unwrap_or_default();
        let tenant_currency = diesel_models::tenants::TenantRow::find_by_id(&mut conn, tenant_id)
            .await?
            .reporting_currency;
        Ok(SignupPlan {
            product_family_id: journey.product_family_id,
            tenant_currency,
            plan_name: plan.plan.name,
            plan_version_id: version.id,
            plan_currency: version.currency,
            signup_option: journey.signup_option,
            eligibility,
            components,
            options,
            has_minimum,
        })
    }

    /// Creates the customer on the sign-up `offer`, both or neither, with how it arrived.
    pub async fn create_customer_on_signup(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        customer: CustomerNew,
        offer: SignupOffer,
        arrival: Option<Arrival>,
    ) -> StoreResult<Customer> {
        let customer = self.store.prepare_customer(customer, tenant_id).await?;
        let (customer, inserted) = self
            .store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    let customer = self
                        .store
                        .insert_customer_tx(conn, actor, tenant_id, customer, arrival)
                        .await?;
                    let inserted = self
                        .subscribe_on_signup_tx(conn, actor, tenant_id, &customer, &offer, None)
                        .await?;
                    Ok((customer, inserted))
                }
                .scope_boxed()
            })
            .await?;
        let _ = self
            .store
            .eventbus
            .publish(Event::customer_created(
                actor.clone(),
                customer.id,
                tenant_id,
            ))
            .await;
        self.services
            .handle_post_insertion(&actor, self.store.eventbus.clone(), &inserted)
            .await?;
        Ok(customer)
    }

    /// Subscribes an existing customer to `offer`.
    pub async fn subscribe_to_signup_plan(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        customer_id: CustomerId,
        offer: SignupOffer,
    ) -> StoreResult<CreatedSubscription> {
        let customer = self
            .store
            .find_customer_by_id(customer_id, tenant_id)
            .await?;
        let inserted = self
            .store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    self.subscribe_on_signup_tx(conn, actor, tenant_id, &customer, &offer, None)
                        .await
                }
                .scope_boxed()
            })
            .await?;
        self.services
            .handle_post_insertion(&actor, self.store.eventbus.clone(), &inserted)
            .await?;
        inserted
            .into_iter()
            .next()
            .ok_or_else(|| Report::new(StoreError::InsertError))
    }

    /// The subscription from today, charged automatically when the customer's invoicing entity
    /// takes cards or direct debits, else invoiced. With the plan's trial unless started in bulk
    /// (`origin`), and its start offer likewise; a trial asking a card hands off to checkout when
    /// charged automatically.
    pub(super) async fn subscribe_on_signup_tx(
        &self,
        conn: &mut crate::store::PgConn,
        actor: &Actor,
        tenant_id: TenantId,
        customer: &Customer,
        offer: &SignupOffer,
        origin: Option<SubscriptionOrigin>,
    ) -> StoreResult<Vec<CreatedSubscription>> {
        let providers = InvoicingEntityProvidersRow::resolve_providers_by_id(
            conn,
            customer.invoicing_entity_id,
            tenant_id,
        )
        .await?;
        let online = providers.card_provider.is_some() || providers.direct_debit_provider.is_some();
        if let Some(held) = customer.currency.as_deref()
            && !held.eq_ignore_ascii_case(&offer.currency)
        {
            return Err(invalid(format!(
                "The sign-up plan is offered in {}, the customer pays in {held}",
                offer.currency
            )));
        }
        if let Some(rule) = offer.eligibility.as_ref() {
            eligibility::check(rule, &CustomerFacts::of(customer))
                .map_err(|why| invalid(why.message()))?;
        }
        let today = customer.timezone_history.day_of(common_clock::now());
        // A trial asking a card starts once the customer gives one at checkout.
        let activation_condition = if online
            && origin.is_none()
            && crate::services::trials::resolve::signup_needs_card_tx(
                conn,
                tenant_id,
                offer.plan_version_id,
                customer.id,
                today,
            )
            .await?
        {
            SubscriptionActivationCondition::OnCheckout
        } else {
            SubscriptionActivationCondition::OnStart
        };
        let batch = vec![CreateSubscription {
            currency: None,
            portal: None,
            option: offer
                .option
                .as_ref()
                .map(|option| PlanOptionRef::Id(option.id)),
            subscription: SubscriptionNew {
                customer_id: customer.id,
                plan_version_id: offer.plan_version_id,
                net_terms: None,
                invoice_memo: None,
                start_date: today,
                end_date: None,
                billing_start_date: None,
                activation_condition,
                offer: if origin.is_some() {
                    meteroid_domain::offers::OfferRequest::None
                } else {
                    Default::default()
                },
                trial: if origin.is_some() {
                    meteroid_domain::trials::TrialRequest::None
                } else {
                    meteroid_domain::trials::TrialRequest::Default
                },
                billing_day_anchor: None,
                payment_methods_config: (!online).then_some(PaymentMethodsConfig::External),
                auto_advance_invoices: true,
                charge_automatically: online,
                purchase_order: None,
                backdate_invoices: false,
                skip_checkout_session: false,
                skip_past_invoices: false,
                resource_id: None,
                custom_properties: serde_json::Value::Null,
                external_id: None,
            },
            price_components: (!offer.levels.is_empty()).then(|| CreateSubscriptionComponents {
                parameterized_components: offer.levels.clone(),
                overridden_components: vec![],
                extra_components: vec![],
                remove_components: vec![],
            }),
            add_ons: None,
            coupons: None,
            entitlements: vec![],
            minimum_override: None,
            drop_minimum: false,
            phases: None,
            term: meteroid_domain::CreationTerm::None,
        }];
        let context = self
            .services
            .gather_subscription_context(conn, &batch, tenant_id, &self.store.settings.crypt_key)
            .await?;
        let mut processed = Vec::new();
        for sub in self.services.build_subscription_details(&batch, &context)? {
            let payment = self.services.setup_payment_provider(&sub, &context)?;
            processed.push(
                self.services
                    .process_subscription(&sub, &payment, &context, tenant_id, None)?,
            );
        }
        let self_serve = origin.is_none();
        let created = self
            .services
            .persist_subscriptions_from(
                conn,
                actor,
                &processed,
                tenant_id,
                &self.store.settings.public_url,
                origin,
            )
            .await?;
        if self_serve {
            let ids: Vec<_> = created.iter().map(|c| c.id).collect();
            diesel_models::subscriptions::SubscriptionRow::mark_sold_via(
                conn,
                tenant_id,
                &ids,
                "SELF_SERVE",
            )
            .await?;
        }
        Ok(created)
    }
}
