use crate::repositories::SubscriptionInterface;
use crate::repositories::add_ons::AddOnInterface;
use crate::repositories::customers::CustomersInterface;
use crate::repositories::plans::PlansInterface;
use crate::repositories::price_components::PriceComponentInterface;
use crate::services::Services;
use crate::services::offers::codes::{CodeAsk, CodeContext, CodeRefusal, CodeUse};
use crate::services::subscriptions::currency::{
    SubscriptionCurrency, asked_cadences, plan_options_of,
};
use crate::services::subscriptions::plan_change::PreparedPlanChange;
use crate::services::subscriptions::utils::billing_period_of;
use crate::store::PgConn;
use chrono::{Datelike, NaiveDate};
use common_domain::ids::{
    AddOnId, AppliedCouponId, BaseId, CheckoutSessionId, CouponId, PlanVersionId,
    SubscriptionAddOnId, SubscriptionId, SubscriptionPriceComponentId, TenantId,
};
use diesel_models::invoicing_entities::InvoicingEntityProvidersRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::coupons::CouponShape;
use meteroid_domain::errors::{NotApplicable, OfferRefusal, StoreError};
use meteroid_domain::invoice_lines::ComputedInvoiceContent;
use meteroid_domain::plan_minimums::{CreateMinimumScope, MinimumScope};
use meteroid_domain::subscription_add_ons::SubscriptionAddOn;
use meteroid_domain::subscription_coupons::AppliedCoupon;
use meteroid_domain::utils::periods::calculate_advance_period_range;
use meteroid_domain::{
    AppliedCouponDetailed, CheckoutSession, CheckoutType, CreateSubscription,
    CreateSubscriptionAddOns, CreateSubscriptionComponents, InvoicingEntity, PriceComponent,
    Subscription, SubscriptionActivationCondition, SubscriptionComponent, SubscriptionDetails,
    SubscriptionMinimum, SubscriptionNew, SubscriptionStatusEnum, TrialConfig,
};
use std::collections::HashMap;

impl Services {
    /// Builds a virtual SubscriptionDetails from a checkout session for invoice preview.
    /// This is used in the self-serve checkout flow where there's no subscription yet.
    pub async fn build_preview_subscription_details(
        &self,
        conn: &mut PgConn,
        session: &CheckoutSession,
        tenant_id: TenantId,
        coupon_code: Option<&str>,
    ) -> StoreResult<SubscriptionDetails> {
        // For subscription activation, we should use the actual subscription
        if session.checkout_type == CheckoutType::SubscriptionActivation {
            return Err(Report::new(StoreError::InvalidArgument(
                "Cannot build preview for subscription activation sessions. Use the linked subscription instead."
                    .to_string(),
            )));
        }

        let plan_with_version = self
            .store
            .get_plan_by_version_id_with_conn(
                conn,
                session.subscription_plan_version_id()?,
                tenant_id,
            )
            .await?;

        // Ensure we have version info
        let plan_version = plan_with_version.version.as_ref().ok_or_else(|| {
            Report::new(StoreError::ValueNotFound(
                "Plan version not found".to_string(),
            ))
        })?;

        let mut price_components = self
            .store
            .list_price_components_with_conn(
                conn,
                session.subscription_plan_version_id()?,
                tenant_id,
            )
            .await?;
        let customer = self
            .store
            .find_customer_by_id_with_conn(conn, session.customer_id, tenant_id)
            .await?;
        let today = customer.timezone_history.day_of(common_clock::now());
        let free = crate::services::subscriptions::currency::free_sale_tx(
            conn,
            tenant_id,
            session.subscription_plan_version_id()?,
            &price_components,
            crate::services::subscriptions::currency::adds_charge(
                session.components.as_ref(),
                session.add_ons.as_ref(),
            ),
        )
        .await?;
        let sold_in = SubscriptionCurrency::for_new_subscription(
            customer.currency.as_deref(),
            None,
            &plan_version.currency,
            &plan_version.options,
            &price_components,
            session.option_ref().as_ref(),
            &asked_cadences(session.components.as_ref()),
            free,
        )?;
        sold_in.price_components(&mut price_components, |component| {
            replaced(session.components.as_ref(), component)
        })?;
        let currency = sold_in.currency.clone();
        let plan_option = sold_in.option.clone();

        let invoicing_entity_providers = InvoicingEntityProvidersRow::resolve_providers_by_id(
            conn,
            customer.invoicing_entity_id,
            tenant_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        let invoicing_entity: InvoicingEntity = invoicing_entity_providers.entity.clone().into();

        // Resolve overrides and extras (read-only fee computation, no row creation)
        let resolved_custom = self
            .resolve_preview_custom_components(
                conn,
                session.components.as_ref(),
                &price_components,
                tenant_id,
            )
            .await?;

        // Note: This builds subscription details for invoice computation only.
        // Payment method resolution is handled separately in build_checkout_response.
        let units = crate::repositories::credit_units::load_credit_units(
            conn,
            tenant_id,
            price_components
                .iter()
                .flat_map(PriceComponent::credit_unit_ids)
                .collect::<Vec<_>>(),
        )
        .await?;
        let subscription_components = self.build_preview_components(
            &price_components,
            session.components.as_ref(),
            &units,
            &resolved_custom,
            today,
        )?;

        let subscription_add_ons = self
            .build_preview_add_ons(
                conn,
                tenant_id,
                session.add_ons.as_ref(),
                &sold_in,
                shortest_period(&subscription_components),
                today,
            )
            .await?;

        // The cadence creating the subscription settles on.
        let billing_period = billing_period_of(
            subscription_components
                .iter()
                .map(|c| &c.period)
                .chain(subscription_add_ons.iter().map(|a| &a.period)),
        );

        let billing_start_date = session.start_on(today);

        // As creation resolves it (R-153).
        let plan =
            crate::services::trials::PlanRef::of_version_tx(conn, tenant_id, plan_version.id)
                .await?;
        let (trial, offer) = crate::services::offers::resolve_tx(
            conn,
            tenant_id,
            &plan,
            billing_start_date,
            &currency,
            Some(session.customer_id),
            session.offer_request(),
            &session.trial_request(),
            false,
        )
        .await?;
        let trial_is_free = trial.as_ref().is_some_and(|trial| trial.free);
        let trialing_plan_id = trial.as_ref().and_then(|trial| trial.trial_plan_id);
        let effective_trial_duration: Option<u32> = trial.as_ref().map(|trial| trial.days);

        let billing_day_anchor =
            session
                .billing_day_anchor
                .map(|a| a as u16)
                .unwrap_or_else(|| match effective_trial_duration {
                    Some(days) if trial_is_free => {
                        (billing_start_date + chrono::Duration::days(i64::from(days))).day() as u16
                    }
                    _ => billing_start_date.day() as u16,
                });

        let net_terms = session
            .net_terms
            .map(|n| n as u32)
            .unwrap_or(plan_version.net_terms as u32);

        let trial_config = if let Some(trial_days) = effective_trial_duration {
            let trialing_plan_name = if let Some(trialing_plan_id) = &trialing_plan_id {
                diesel_models::plans::PlanRow::get_overview_by_id(
                    conn,
                    *trialing_plan_id,
                    tenant_id,
                )
                .await
                .ok()
                .map(|p| p.name)
            } else {
                None
            };

            // Its card default reads from it (`card_required`).
            let offer = match trial.as_ref().and_then(|trial| trial.offer) {
                Some(id) => {
                    Some(crate::services::trials::catalog::find_tx(conn, tenant_id, id).await?)
                }
                None => None,
            };
            Some(TrialConfig {
                duration_days: trial_days,
                is_free: trial_is_free,
                starts_on: billing_start_date,
                // The preview prices the plan from the billing start, as it bills after the trial.
                ends_on: None,
                trialing_plan_id,
                trialing_plan_name,
                offer,
                end_action: trial
                    .as_ref()
                    .map_or(meteroid_domain::trials::TrialEnd::Convert, |trial| {
                        trial.end_action.kind()
                    }),
            })
        } else {
            None
        };

        let version = plan_version.version as u32;

        let virtual_subscription = Subscription {
            id: SubscriptionId::new(),
            customer_id: session.customer_id,
            customer_alias: customer.alias.clone(),
            customer_name: customer.name.clone(),
            timezone_history: customer.timezone_history.clone(),
            billing_day_anchor,
            tenant_id,
            currency,
            trial_duration: effective_trial_duration,
            start_date: billing_start_date,
            end_date: session.end_date,
            billing_start_date: Some(billing_start_date),
            plan_id: plan_with_version.plan.id,
            plan_name: plan_with_version.plan.name.clone(),
            plan_description: plan_with_version.plan.description.clone(),
            plan_version_id: session.subscription_plan_version_id()?,
            plan_option_id: plan_option.as_ref().map(|option| option.id),
            version,
            created_at: common_clock::now().naive_utc(),
            net_terms,
            invoice_memo: session.invoice_memo.clone(),
            activated_at: None,
            activation_condition: SubscriptionActivationCondition::OnCheckout,
            mrr_cents: 0,
            period: billing_period,
            pending_checkout: true,
            conn_meta: None,
            invoicing_entity_id: customer.invoicing_entity_id,
            current_period_start: billing_start_date,
            current_period_end: None,
            cycle_index: Some(0),
            status: SubscriptionStatusEnum::PendingActivation,
            auto_advance_invoices: session.auto_advance_invoices,
            charge_automatically: session.charge_automatically,
            purchase_order: session.purchase_order.clone(),
            error_count: 0,
            last_error: None,
            next_retry: None,
            billing_hold: None,
            quote_id: None,
            payment_methods_config: session.payment_methods_config.clone(),
            custom_properties: serde_json::json!({}),
            terminated_at: None,
            tax_inclusive: plan_version.tax_inclusive,
            // A preview books no MRR, so it needs no snapshot of the embedded rate.
            tax_inclusive_rate: None,
            resource_id: session.resource_id,
            sold_via: None,
            currency_provisional: sold_in.provisional,
        };

        let mut applied_coupons = Vec::new();
        let add_on_ids: Vec<AddOnId> = subscription_add_ons.iter().map(|a| a.add_on_id).collect();

        // The same coupons, by the same precedence, as `resolve_coupon_ids_for_checkout_tx` gives
        // the payment, checked as it checks them: a coupon it would refuse is refused here too.
        let code = super::checkout_coupon_code(session, coupon_code.map(str::to_owned));
        let asks: Vec<CodeAsk<'_>> = if session.coupon_ids.is_empty() {
            code.as_deref().map(CodeAsk::Code).into_iter().collect()
        } else {
            session
                .coupon_ids
                .iter()
                .map(|id| CodeAsk::Id(*id))
                .collect()
        };
        applied_coupons.extend(
            self.preview_codes_tx(
                conn,
                &asks,
                &virtual_subscription,
                &add_on_ids,
                CodeUse::Checkout {
                    session: Some(session.id),
                    subscription: None,
                },
            )
            .await?
            .into_iter()
            .map(|previewed| previewed.map_err(|refused| refused.report()))
            .collect::<StoreResult<Vec<_>>>()?
            .into_iter()
            .flatten(),
        );

        applied_coupons.extend(
            self.preview_offer_coupons(conn, tenant_id, offer.as_ref(), &virtual_subscription)
                .await?,
        );

        let minimum = crate::repositories::plans::load_plan_minimum(
            conn,
            session.subscription_plan_version_id()?,
        )
        .await?
        .map(|pm| meteroid_domain::SubscriptionMinimum {
            subscription_id: virtual_subscription.id,
            amount_subunit: pm.amount_subunit,
            scope: pm.scope,
            is_override: false,
        });

        Ok(rows_from(
            SubscriptionDetails {
                subscription: virtual_subscription,
                invoicing_entity,
                customer,
                price_components: subscription_components,
                add_ons: subscription_add_ons,
                applied_coupons,
                metrics: Vec::new(),
                usage_scopes: Default::default(),
                trial_config,
                pending_events: Vec::new(),
                entitlements: Vec::new(),
                minimum,
                plan_option,
                unpriced_rows: Vec::new(),
            },
            billing_start_date,
        ))
    }

    /// Computes the first invoice a `CreateSubscription` request would produce — including the
    /// minimum-commitment floor — without persisting anything. Powers the create-subscription
    /// wizard's "Subscription Summary": it builds a virtual `SubscriptionDetails` for the first
    /// billing period (mirroring the period derivation in `process_subscription`) and runs the
    /// same `compute_invoice` pipeline used at billing time, so the preview matches what creation
    /// will bill.
    pub async fn preview_create_subscription(
        &self,
        conn: &mut PgConn,
        create: &CreateSubscription,
        tenant_id: TenantId,
    ) -> StoreResult<(ComputedInvoiceContent, SubscriptionDetails)> {
        let details = self
            .virtual_subscription_details(conn, create, tenant_id)
            .await?;
        let content = self
            .preview_new_subscription_invoice(conn, &details)
            .await?;
        Ok((content, details))
    }

    /// The `SubscriptionDetails` a `CreateSubscription` would record, built in memory: nothing
    /// is persisted, its rows start on its billing start.
    pub async fn virtual_subscription_details(
        &self,
        conn: &mut PgConn,
        create: &CreateSubscription,
        tenant_id: TenantId,
    ) -> StoreResult<SubscriptionDetails> {
        let sub = &create.subscription;

        let mut price_components = self
            .store
            .list_price_components_with_conn(conn, sub.plan_version_id, tenant_id)
            .await?;
        let version_currency =
            diesel_models::plan_versions::PlanVersionRow::find_by_id_and_tenant_id(
                conn,
                sub.plan_version_id,
                tenant_id,
            )
            .await?
            .currency;
        let customer =
            diesel_models::customers::CustomerRow::find_by_id(conn, &sub.customer_id, &tenant_id)
                .await?;
        let today = customer.timezone_history()?.day_of(common_clock::now());
        let customer_currency = customer.currency;
        let options = plan_options_of(conn, tenant_id, &[sub.plan_version_id])
            .await?
            .remove(&sub.plan_version_id)
            .unwrap_or_default();
        let free = crate::services::subscriptions::currency::free_sale_tx(
            conn,
            tenant_id,
            sub.plan_version_id,
            &price_components,
            crate::services::subscriptions::currency::adds_charge(
                create.price_components.as_ref(),
                create.add_ons.as_ref(),
            ) || create.minimum_override.is_some()
                || create
                    .phases
                    .as_ref()
                    .is_some_and(|phases| !phases.is_empty()),
        )
        .await?;
        let sold_in = SubscriptionCurrency::for_new_subscription(
            customer_currency.as_deref(),
            create.currency.as_deref(),
            &version_currency,
            &options,
            &price_components,
            create.option.as_ref(),
            &asked_cadences(create.price_components.as_ref()),
            free,
        )?;
        sold_in.price_components(&mut price_components, |component| {
            replaced(create.price_components.as_ref(), component)
        })?;
        crate::repositories::bank_accounts::check_transfer_account_tx(
            conn,
            tenant_id,
            sub.payment_methods_config.as_ref(),
            &sold_in.currency,
        )
        .await?;
        let offer_currency = Some(sold_in.currency.clone());
        let plan_option = sold_in.option.clone();

        let resolved_custom = self
            .resolve_preview_custom_components(
                conn,
                create.price_components.as_ref(),
                &price_components,
                tenant_id,
            )
            .await?;

        let units = crate::repositories::credit_units::load_credit_units(
            conn,
            tenant_id,
            price_components
                .iter()
                .flat_map(PriceComponent::credit_unit_ids)
                .collect::<Vec<_>>(),
        )
        .await?;

        let subscription_components = self.build_preview_components(
            &price_components,
            create.price_components.as_ref(),
            &units,
            &resolved_custom,
            today,
        )?;

        let subscription_add_ons = self
            .build_preview_add_ons(
                conn,
                tenant_id,
                create.add_ons.as_ref(),
                &sold_in,
                shortest_period(&subscription_components),
                today,
            )
            .await?;

        let start = crate::services::plan_phases::creation_phases_tx(
            conn,
            tenant_id,
            sub.plan_version_id,
            create.phases.clone(),
            false,
        )
        .await?;
        self.previewed_details(
            conn,
            tenant_id,
            PreviewedSubscription {
                start,
                subscription: sub,
                offer_currency,
                currency_provisional: sold_in.provisional,
                plan_option,
                components: subscription_components,
                add_ons: subscription_add_ons,
                minimum_override: create.minimum_override.as_ref(),
                drop_minimum: create.drop_minimum,
                coupon_ids: create
                    .coupons
                    .iter()
                    .flat_map(|c| c.coupons.iter().map(|c| c.coupon_id))
                    .collect(),
            },
        )
        .await
    }

    async fn previewed_details(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        preview: PreviewedSubscription<'_>,
    ) -> StoreResult<SubscriptionDetails> {
        let PreviewedSubscription {
            start,
            subscription: sub,
            offer_currency,
            currency_provisional,
            plan_option,
            components: mut subscription_components,
            add_ons: subscription_add_ons,
            minimum_override,
            drop_minimum,
            coupon_ids,
        } = preview;
        let plan_with_version = self
            .store
            .get_plan_by_version_id_with_conn(conn, sub.plan_version_id, tenant_id)
            .await?;

        let plan_version = plan_with_version.version.as_ref().ok_or_else(|| {
            Report::new(StoreError::ValueNotFound(
                "Plan version not found".to_string(),
            ))
        })?;

        // Priced as creation prices them: the phase at offset 0 of the plan's template or quote.
        let fees: Vec<_> = subscription_components
            .iter()
            .map(|component| (component.price_component_id, &component.fee))
            .collect();
        let precision = meteroid_domain::subscription_phases::precision_of(
            offer_currency
                .as_deref()
                .unwrap_or(plan_version.currency.as_str()),
        );
        let priced =
            meteroid_domain::subscription_phases::priced_at_start(&start, &fees, precision)?;
        for (component, fee) in subscription_components.iter_mut().zip(priced) {
            if let Some(fee) = fee {
                component.fee = fee;
                component.price_id = None;
            }
        }

        let customer = self
            .store
            .find_customer_by_id_with_conn(conn, sub.customer_id, tenant_id)
            .await?;

        let invoicing_entity_providers = InvoicingEntityProvidersRow::resolve_providers_by_id(
            conn,
            customer.invoicing_entity_id,
            tenant_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        let invoicing_entity: InvoicingEntity = invoicing_entity_providers.entity.clone().into();

        // The cadence creating the subscription settles on.
        let billing_period = billing_period_of(
            subscription_components
                .iter()
                .map(|c| &c.period)
                .chain(subscription_add_ons.iter().map(|a| &a.period)),
        );

        // Mirror process_subscription's first-period derivation. The summary always shows the
        // first *billable* period: for a free trial that is the post-trial period (the in-trial
        // invoice is zero), so billing starts after the trial. Paid/no trial bill immediately.
        let plan =
            crate::services::trials::PlanRef::of_version_tx(conn, tenant_id, plan_version.id)
                .await?;
        let (trial, offer) = crate::services::offers::resolve_tx(
            conn,
            tenant_id,
            &plan,
            sub.billing_start_date.unwrap_or(sub.start_date),
            offer_currency
                .as_deref()
                .unwrap_or(plan_version.currency.as_str()),
            Some(sub.customer_id),
            sub.offer.clone(),
            &sub.trial,
            false,
        )
        .await?;
        let (effective_trial_duration, billing_start_date) =
            trial_and_billing_start(sub, trial.as_ref());
        let contract_start = sub.start_date;

        let billing_day_anchor = sub
            .billing_day_anchor
            .unwrap_or_else(|| billing_start_date.day() as u16);

        let net_terms = sub.net_terms.unwrap_or(plan_version.net_terms as u32);

        let range = calculate_advance_period_range(
            billing_start_date,
            u32::from(billing_day_anchor),
            true,
            &billing_period,
        );
        let current_period_start = range.start;
        let current_period_end = Some(range.end);

        let currency = offer_currency.unwrap_or_else(|| plan_version.currency.clone());
        let version = plan_version.version as u32;
        let subscription_id = SubscriptionId::new();

        // Resolve the minimum the same way creation does: an operator override wins, an explicit
        // drop removes the floor, otherwise the plan snapshot applies. Scope resolution is
        // best-effort for preview — new-product extras have no product id yet (their lines carry
        // product_id = None and never count toward a product-scoped floor anyway).
        let minimum = if let Some((amount_subunit, scope)) = minimum_override {
            Some(SubscriptionMinimum {
                subscription_id,
                amount_subunit: *amount_subunit,
                scope: preview_minimum_scope(scope, &subscription_components),
                is_override: true,
            })
        } else if drop_minimum {
            None
        } else {
            crate::repositories::plans::load_plan_minimum(conn, sub.plan_version_id)
                .await?
                .map(|pm| SubscriptionMinimum {
                    subscription_id,
                    amount_subunit: pm.amount_subunit,
                    scope: pm.scope,
                    is_override: false,
                })
        };

        let virtual_subscription = Subscription {
            id: subscription_id,
            customer_id: sub.customer_id,
            customer_alias: customer.alias.clone(),
            customer_name: customer.name.clone(),
            timezone_history: customer.timezone_history.clone(),
            billing_day_anchor,
            tenant_id,
            currency,
            trial_duration: effective_trial_duration,
            start_date: contract_start,
            end_date: sub.end_date,
            billing_start_date: Some(billing_start_date),
            plan_id: plan_with_version.plan.id,
            plan_name: plan_with_version.plan.name.clone(),
            plan_description: plan_with_version.plan.description.clone(),
            plan_version_id: sub.plan_version_id,
            plan_option_id: plan_option.as_ref().map(|option| option.id),
            version,
            created_at: common_clock::now().naive_utc(),
            net_terms,
            invoice_memo: sub.invoice_memo.clone(),
            activated_at: None,
            activation_condition: sub.activation_condition.clone(),
            mrr_cents: 0,
            period: billing_period,
            pending_checkout: false,
            conn_meta: None,
            invoicing_entity_id: customer.invoicing_entity_id,
            current_period_start,
            current_period_end,
            cycle_index: Some(0),
            // Active (not TrialActive): the minimum floor must show in the summary even for trials.
            status: SubscriptionStatusEnum::Active,
            auto_advance_invoices: sub.auto_advance_invoices,
            charge_automatically: sub.charge_automatically,
            purchase_order: sub.purchase_order.clone(),
            error_count: 0,
            last_error: None,
            next_retry: None,
            billing_hold: None,
            quote_id: None,
            payment_methods_config: sub.payment_methods_config.clone(),
            custom_properties: serde_json::json!({}),
            terminated_at: None,
            tax_inclusive: plan_version.tax_inclusive,
            // A preview books no MRR, so it needs no snapshot of the embedded rate.
            tax_inclusive_rate: None,
            resource_id: sub.resource_id,
            sold_via: None,
            currency_provisional,
        };

        let mut applied_coupons = Vec::new();
        let add_on_ids: Vec<AddOnId> = subscription_add_ons.iter().map(|a| a.add_on_id).collect();
        // A code its creation would refuse shows no discount.
        let asks: Vec<CodeAsk<'_>> = coupon_ids.iter().map(|id| CodeAsk::Id(*id)).collect();
        applied_coupons.extend(
            self.preview_codes_tx(
                conn,
                &asks,
                &virtual_subscription,
                &add_on_ids,
                CodeUse::Preview,
            )
            .await?
            .into_iter()
            .filter_map(Result::ok)
            .flatten(),
        );
        applied_coupons.extend(
            self.preview_offer_coupons(conn, tenant_id, offer.as_ref(), &virtual_subscription)
                .await?,
        );

        let details = rows_from(
            SubscriptionDetails {
                subscription: virtual_subscription,
                invoicing_entity,
                customer,
                price_components: subscription_components,
                add_ons: subscription_add_ons,
                applied_coupons,
                metrics: Vec::new(),
                usage_scopes: Default::default(),
                trial_config: None,
                pending_events: Vec::new(),
                entitlements: Vec::new(),
                minimum,
                plan_option,
                unpriced_rows: Vec::new(),
            },
            sub.billing_start_date.unwrap_or(contract_start),
        );

        Ok(details)
    }

    /// Builds a SubscriptionComponent from a PriceComponent for preview purposes.
    fn build_subscription_component_from_price_component(
        &self,
        pc: meteroid_domain::PriceComponent,
        units: &meteroid_domain::credit_units::CreditUnitsById,
        today: NaiveDate,
    ) -> StoreResult<SubscriptionComponent> {
        let resolved = pc.resolve_fee(units, None).map_err(Report::new)?;
        Ok(SubscriptionComponent {
            id: SubscriptionPriceComponentId::new(),
            name: pc.name,
            subscription_id: SubscriptionId::new(),
            price_component_id: Some(pc.id),
            product_id: pc.product_id,
            fee: resolved.fee,
            period: resolved.period,
            price_id: resolved.price_id,
            effective_from: today,
            effective_to: None,
            lineage_id: None,
            added_by_amendment: false,
        })
    }

    /// Builds subscription components from price components, applying session customizations.
    fn build_preview_components(
        &self,
        price_components: &[PriceComponent],
        components: Option<&CreateSubscriptionComponents>,
        units: &meteroid_domain::credit_units::CreditUnitsById,
        resolved_custom: &crate::services::subscriptions::insert::context::ResolvedCustomComponents,
        today: NaiveDate,
    ) -> StoreResult<Vec<SubscriptionComponent>> {
        let mut processed_components = Vec::new();

        let (parameterized, remove) = if let Some(pc) = components {
            (&pc.parameterized_components, &pc.remove_components)
        } else {
            (&Vec::new(), &Vec::new())
        };

        for pc in price_components {
            let component_id = pc.id;

            if remove.contains(&component_id)
                || (pc.is_included_only() && !resolved_custom.overrides.contains_key(&component_id))
            {
                continue;
            }

            // An override comes first, as at creation: a seat count sent beside it applies to
            // the custom price, not to the plan's.
            if let Some(resolved_override) = resolved_custom.overrides.get(&component_id) {
                let mut component =
                    self.resolved_to_subscription_component(resolved_override, today);
                if let Some(param) = parameterized
                    .iter()
                    .find(|p| p.component_id == component_id)
                {
                    component.fee.apply_parameters(&param.parameters);
                }
                processed_components.push(component);
                continue;
            }

            if let Some(param) = parameterized
                .iter()
                .find(|p| p.component_id == component_id)
            {
                use meteroid_domain::price_components::ComponentParameters;
                let params = ComponentParameters {
                    initial_slot_count: param.parameters.initial_slot_count,
                    billing_period: param.parameters.billing_period,
                    committed_capacity: param.parameters.committed_capacity,
                };
                let resolved = pc.resolve_fee(units, Some(&params)).map_err(Report::new)?;
                processed_components.push(SubscriptionComponent {
                    id: SubscriptionPriceComponentId::new(),
                    name: pc.name.clone(),
                    subscription_id: SubscriptionId::new(),
                    price_component_id: Some(pc.id),
                    product_id: pc.product_id,
                    fee: resolved.fee,
                    period: resolved.period,
                    price_id: resolved.price_id,
                    effective_from: today,
                    effective_to: None,
                    lineage_id: None,
                    added_by_amendment: false,
                });
                continue;
            }

            let comp =
                self.build_subscription_component_from_price_component(pc.clone(), units, today)?;
            processed_components.push(comp);
        }

        for extra in &resolved_custom.extras {
            processed_components.push(self.resolved_to_subscription_component(extra, today));
        }

        Ok(processed_components)
    }

    /// Converts a ResolvedCustomComponent to a SubscriptionComponent for preview.
    fn resolved_to_subscription_component(
        &self,
        resolved: &crate::services::subscriptions::insert::context::ResolvedCustomComponent,
        today: NaiveDate,
    ) -> SubscriptionComponent {
        SubscriptionComponent {
            id: SubscriptionPriceComponentId::new(),
            name: resolved.name.clone(),
            subscription_id: SubscriptionId::new(),
            price_component_id: resolved.price_component_id,
            product_id: resolved.existing_product_id(),
            fee: resolved.fee.clone(),
            period: resolved.period,
            price_id: resolved.existing_price_id(),
            effective_from: today,
            effective_to: None,
            lineage_id: None,
            added_by_amendment: false,
        }
    }

    /// Resolves override and extra component fees for checkout preview (read-only, no row creation).
    async fn resolve_preview_custom_components(
        &self,
        conn: &mut PgConn,
        components: Option<&CreateSubscriptionComponents>,
        price_components: &[PriceComponent],
        tenant_id: TenantId,
    ) -> StoreResult<crate::services::subscriptions::insert::context::ResolvedCustomComponents>
    {
        use crate::services::subscriptions::insert::context::{
            ResolvedCustomComponent, ResolvedCustomComponents, resolve_fee_read_only,
        };
        use meteroid_domain::price_components::{PriceEntry, ProductRef};

        let mut overrides = HashMap::new();
        let mut extras = Vec::new();

        if let Some(components) = components {
            for ov in &components.overridden_components {
                let plan_comp = price_components
                    .iter()
                    .find(|c| c.id == ov.component_id)
                    .ok_or_else(|| {
                        Report::new(StoreError::InvalidArgument(format!(
                            "Override component {} not found in plan",
                            ov.component_id
                        )))
                    })?;

                let product_id = plan_comp.product_id.ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(format!(
                        "Cannot override component {} — it has no product_id",
                        plan_comp.id
                    )))
                })?;

                let fee_structure = plan_comp.structure().cloned().ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(format!(
                        "Cannot override component {}: it includes its product with no charge",
                        plan_comp.id
                    )))
                })?;

                let (fee, period) = resolve_fee_read_only(
                    conn,
                    &fee_structure,
                    &ov.price_entry,
                    tenant_id,
                    Some(product_id),
                    None,
                )
                .await?;

                overrides.insert(
                    ov.component_id,
                    ResolvedCustomComponent {
                        name: ov.name.clone(),
                        fee,
                        period,
                        price_component_id: Some(plan_comp.id),
                        product_ref: ProductRef::Existing(product_id),
                        price_entry: ov.price_entry.clone(),
                        fee_structure,
                    },
                );
            }

            for extra in &components.extra_components {
                let fee_structure = crate::repositories::price_components::extra_charge_structure(
                    conn,
                    tenant_id,
                    &extra.product_ref,
                    &extra.price_entry,
                    extra.fee_structure.as_ref(),
                )
                .await?;

                if matches!(extra.product_ref, ProductRef::New { .. })
                    && matches!(extra.price_entry, PriceEntry::Existing(_))
                {
                    return Err(Report::new(StoreError::InvalidArgument(
                        "Cannot use existing price with a new product".to_string(),
                    )));
                }

                let (fee, period) = resolve_fee_read_only(
                    conn,
                    &fee_structure,
                    &extra.price_entry,
                    tenant_id,
                    extra.product_ref.existing_product_id(),
                    None,
                )
                .await?;

                extras.push(ResolvedCustomComponent {
                    name: extra.name.clone(),
                    fee,
                    period,
                    price_component_id: None,
                    product_ref: extra.product_ref.clone(),
                    price_entry: extra.price_entry.clone(),
                    fee_structure,
                });
            }
        }

        Ok(ResolvedCustomComponents { overrides, extras })
    }

    /// Builds add-ons from session.add_ons if present, each at its price in `sold_in` on `term`.
    async fn build_preview_add_ons(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        add_ons: Option<&CreateSubscriptionAddOns>,
        sold_in: &SubscriptionCurrency,
        term: Option<meteroid_domain::enums::BillingPeriodEnum>,
        today: NaiveDate,
    ) -> StoreResult<Vec<SubscriptionAddOn>> {
        let Some(create_add_ons) = add_ons else {
            return Ok(Vec::new());
        };

        if create_add_ons.add_ons.is_empty() {
            return Ok(Vec::new());
        }

        let add_on_ids: Vec<AddOnId> = create_add_ons.add_ons.iter().map(|a| a.add_on_id).collect();

        let add_ons = self
            .store
            .list_add_ons_by_ids_with_conn(conn, tenant_id, add_on_ids)
            .await?;

        // Load prices referenced by add-ons

        let ao_price_ids: Vec<common_domain::ids::PriceId> =
            add_ons.iter().flat_map(|a| a.price_ids()).collect();
        let ao_prices_map: HashMap<common_domain::ids::PriceId, meteroid_domain::prices::Price> =
            if ao_price_ids.is_empty() {
                HashMap::new()
            } else {
                diesel_models::prices::PriceRow::list_by_ids(conn, &ao_price_ids, tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?
                    .into_iter()
                    .map(|row| {
                        let id = row.id;
                        meteroid_domain::prices::Price::try_from(row).map(|p| (id, p))
                    })
                    .collect::<Result<HashMap<_, _>, _>>()?
            };

        let units = crate::repositories::credit_units::load_add_on_credit_units(
            conn,
            tenant_id,
            &ao_prices_map,
            &create_add_ons.add_ons,
        )
        .await?;

        let mut result = Vec::new();

        for create_ao in &create_add_ons.add_ons {
            let add_on = add_ons
                .iter()
                .find(|a| a.id == create_ao.add_on_id)
                .ok_or_else(|| {
                    Report::new(StoreError::ValueNotFound(format!(
                        "Add-on {} not found",
                        create_ao.add_on_id
                    )))
                })?;

            let resolved = crate::services::subscriptions::utils::resolve_add_on_sold_in(
                add_on,
                &ao_prices_map,
                &units,
                &create_ao.customization,
                sold_in,
                term,
            )?;

            result.push(SubscriptionAddOn {
                id: SubscriptionAddOnId::new(),
                subscription_id: SubscriptionId::new(),
                add_on_id: add_on.id,
                name: resolved.name,
                period: resolved.period,
                fee: resolved.fee,
                product_id: resolved.product_id,
                price_id: resolved.price_id,
                created_at: common_clock::now().naive_utc(),
                quantity: create_ao.quantity,
                effective_from: today,
                effective_to: None,
                lineage_id: None,
                added_by_amendment: false,
            });
        }

        Ok(result)
    }

    /// The coupons `asks` give a plan change, checked on the plan moved to and dated from the
    /// change's day as `redeem_on_plan_change_tx` writes them: its first invoice when it starts
    /// billing, else its own adjustment, takes them (R-089).
    pub(crate) async fn plan_change_coupons_tx(
        &self,
        conn: &mut PgConn,
        prepared: &PreparedPlanChange,
        new_plan_version_id: PlanVersionId,
        asks: &[CodeAsk<'_>],
        session: Option<CheckoutSessionId>,
        lock: bool,
    ) -> StoreResult<Vec<AppliedCouponDetailed>> {
        if asks.is_empty() {
            return Ok(Vec::new());
        }
        let mut subscription = prepared.subscription_details.subscription.clone();
        subscription.plan_id =
            diesel_models::plan_versions::PlanVersionRow::get_plan_ids_by_version_ids(
                conn,
                &[new_plan_version_id],
            )
            .await?
            .remove(&new_plan_version_id)
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!(
                    "plan version {new_plan_version_id}"
                )))
            })?;
        subscription.plan_version_id = new_plan_version_id;
        let add_on_ids: Vec<AddOnId> = prepared
            .subscription_details
            .add_ons
            .iter()
            .filter(|a| {
                !prepared
                    .ending_add_ons
                    .iter()
                    .any(|ending| ending.id == a.id)
            })
            .map(|a| a.add_on_id)
            .collect();
        let change_date = prepared.change_date();
        Self::checkout_change_coupons_tx(
            conn,
            &subscription,
            &add_on_ids,
            asks,
            session,
            lock,
            change_date,
        )
        .await
    }

    /// The coupons `asks` give a checkout bought add-ons with (`rows`), checked on the
    /// subscription and dated from `on` as `redeem_on_plan_change_tx` writes them: the
    /// purchase's own invoice takes them (R-089).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn add_on_purchase_coupons_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        rows: &[diesel_models::subscription_add_ons::SubscriptionAddOnRowNew],
        asks: &[CodeAsk<'_>],
        session: Option<CheckoutSessionId>,
        lock: bool,
        on: NaiveDate,
    ) -> StoreResult<Vec<AppliedCouponDetailed>> {
        if asks.is_empty() {
            return Ok(Vec::new());
        }
        let details = self
            .store
            .get_subscription_details_minimal_with_conn(conn, tenant_id, subscription_id)
            .await?;
        let add_on_ids: Vec<AddOnId> = details
            .add_ons
            .iter()
            .map(|a| a.add_on_id)
            .chain(rows.iter().map(|row| row.add_on_id))
            .collect();
        Self::checkout_change_coupons_tx(
            conn,
            &details.subscription,
            &add_on_ids,
            asks,
            session,
            lock,
            on,
        )
        .await
    }

    /// `asks` checked as a checkout changing `subscription` (its plan and `add_on_ids` as the
    /// change leaves them) checks them, each priced as the redemption on `on` writes it. A code
    /// giving an offer is refused: its grants are written only at creation.
    async fn checkout_change_coupons_tx(
        conn: &mut PgConn,
        subscription: &Subscription,
        add_on_ids: &[AddOnId],
        asks: &[CodeAsk<'_>],
        session: Option<CheckoutSessionId>,
        lock: bool,
        on: NaiveDate,
    ) -> StoreResult<Vec<AppliedCouponDetailed>> {
        let ctx = CodeContext {
            tenant_id: subscription.tenant_id,
            customer: Some(subscription.customer_id),
            plan: Some((subscription.plan_id, subscription.plan_version_id)),
            add_on_ids,
            currency: Some(subscription.currency.as_str()),
            at: common_clock::now(),
            use_: CodeUse::Checkout {
                session,
                subscription: Some(subscription.id),
            },
        };
        crate::services::offers::codes::check_or_refuse_tx(conn, &ctx, asks, lock)
            .await?
            .into_iter()
            .map(|checked| {
                if checked.coupon.shape() == CouponShape::Offer {
                    return Err(
                        OfferRefusal::NotApplicable(NotApplicable::Plan).report(format!(
                            "Coupon code '{}' cannot be used on a plan change or an add-on purchase",
                            checked.coupon.code
                        )),
                    );
                }
                let mut applied = Self::create_preview_applied_coupon(checked.coupon, subscription, on);
                applied.applied_coupon.discounts_from =
                    (!applied.coupon.is_credit()).then_some(on);
                Ok(applied)
            })
            .collect()
    }

    /// What each code would write on `subscription`, checked as `use_` checks it (R-181), nothing
    /// locked nor written: its own applied coupon, or its offer's discount and credit grants'.
    async fn preview_codes_tx(
        &self,
        conn: &mut PgConn,
        asks: &[CodeAsk<'_>],
        subscription: &Subscription,
        add_on_ids: &[AddOnId],
        use_: CodeUse<'_>,
    ) -> StoreResult<Vec<Result<Vec<AppliedCouponDetailed>, CodeRefusal>>> {
        if asks.is_empty() {
            return Ok(Vec::new());
        }
        let ctx = CodeContext {
            tenant_id: subscription.tenant_id,
            customer: Some(subscription.customer_id),
            plan: Some((subscription.plan_id, subscription.plan_version_id)),
            add_on_ids,
            currency: Some(subscription.currency.as_str()),
            at: common_clock::now(),
            use_,
        };
        let checked =
            crate::services::offers::codes::check_explained_tx(conn, &ctx, asks, false).await?;
        let effective_from =
            crate::services::subscriptions::coupon_months_from_tx(conn, subscription).await?;
        let mut previewed = Vec::with_capacity(checked.len());
        for checked in checked {
            previewed.push(match checked {
                Err(refused) => Err(refused),
                Ok(checked) if checked.coupon.shape() == CouponShape::Offer => {
                    let grants = meteroid_domain::offers::ResolvedOffer {
                        offer_id: checked.offer.id,
                        source: meteroid_domain::offers::OfferSource::Coupon,
                        grants: checked.offer.grants,
                    };
                    Ok(self
                        .preview_offer_coupons(
                            conn,
                            subscription.tenant_id,
                            Some(&grants),
                            subscription,
                        )
                        .await?)
                }
                Ok(checked) => Ok(vec![Self::create_preview_applied_coupon(
                    checked.coupon,
                    subscription,
                    effective_from,
                )]),
            });
        }
        Ok(previewed)
    }

    /// A code the customer typed at checkout, priced on `subscription` with the checks the payment
    /// runs, so a code that would be refused there is refused here; `session`, the checkout asking.
    pub(crate) async fn preview_checkout_coupon(
        &self,
        tenant_id: TenantId,
        code: &str,
        subscription: &Subscription,
        add_on_ids: &[AddOnId],
        session: Option<CheckoutSessionId>,
    ) -> StoreResult<Vec<AppliedCouponDetailed>> {
        if subscription.tenant_id != tenant_id {
            return Err(Report::new(StoreError::ValueNotFound(format!(
                "subscription {}",
                subscription.id
            ))));
        }
        let mut conn = self.store.get_conn().await?;
        self.preview_codes_tx(
            &mut conn,
            &[CodeAsk::Code(code)],
            subscription,
            add_on_ids,
            CodeUse::Checkout {
                session,
                subscription: Some(subscription.id),
            },
        )
        .await?
        .pop()
        .unwrap_or_else(|| Ok(Vec::new()))
        .map_err(|refused| refused.report())
    }

    /// The applied coupons the offer's discount and credit grants write when the subscription is
    /// created (`offers::apply`), unchecked as there: no code is redeemed.
    async fn preview_offer_coupons(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        offer: Option<&meteroid_domain::offers::ResolvedOffer>,
        subscription: &Subscription,
    ) -> StoreResult<Vec<AppliedCouponDetailed>> {
        use crate::repositories::coupons::CouponInterface;
        let coupon_ids: Vec<CouponId> = offer
            .into_iter()
            .flat_map(|offer| offer.grants.iter())
            .filter(|grant| {
                matches!(
                    grant.definition,
                    meteroid_domain::offers::GrantDefinition::Discount(_)
                        | meteroid_domain::offers::GrantDefinition::Credit(_)
                )
            })
            .filter_map(|grant| grant.coupon_id)
            .collect();
        if coupon_ids.is_empty() {
            return Ok(Vec::new());
        }
        let effective_from =
            crate::services::subscriptions::coupon_months_from_tx(conn, subscription).await?;
        let mut coupons = Vec::with_capacity(coupon_ids.len());
        for coupon_id in coupon_ids {
            let coupon = self
                .store
                .get_coupon_by_id_with_conn(conn, tenant_id, coupon_id)
                .await?;
            coupons.push(Self::create_preview_applied_coupon(
                coupon,
                subscription,
                effective_from,
            ));
        }
        Ok(coupons)
    }

    /// Creates a preview AppliedCouponDetailed (not persisted) for invoice computation, its months
    /// counted from `effective_from` as the redemption will record them.
    fn create_preview_applied_coupon(
        coupon: meteroid_domain::Coupon,
        subscription: &Subscription,
        effective_from: NaiveDate,
    ) -> AppliedCouponDetailed {
        let now = common_clock::now().naive_utc();

        let preview_applied = AppliedCoupon {
            id: AppliedCouponId::new(),
            coupon_id: coupon.id,
            customer_id: subscription.customer_id,
            subscription_id: subscription.id,
            is_active: true,
            applied_amount: None,
            applied_count: Some(0),
            last_applied_at: None,
            created_at: now,
            effective_from,
            discounts_from: None,
            discounts_until: None,
            off_plan: Vec::new(),
        };

        AppliedCouponDetailed {
            coupon,
            applied_coupon: preview_applied,
        }
    }
}

/// The trial a new subscription gets, and when its billing starts: after the trial when it is
/// free, counted from its billing start as creation counts it.
fn trial_and_billing_start(
    sub: &SubscriptionNew,
    resolved: Option<&meteroid_domain::trials::ResolvedTrial>,
) -> (Option<u32>, NaiveDate) {
    let billing_start = sub.billing_start_date.unwrap_or(sub.start_date);
    let start = match resolved {
        Some(trial) if trial.free => trial.until(billing_start),
        _ => billing_start,
    };
    (resolved.map(|trial| trial.days), start)
}

/// A subscription about to be created, its lines resolved.
struct PreviewedSubscription<'a> {
    /// The phases of the plan's template or the quote: the one at offset 0 prices the start.
    start: Vec<meteroid_domain::trial_offers::PlanPhaseTemplate>,
    subscription: &'a SubscriptionNew,
    /// The customer's; none: its plan version's.
    offer_currency: Option<String>,
    /// The currency is provisional (`SubscriptionCurrency::provisional`).
    currency_provisional: bool,
    /// The plan option bought.
    plan_option: Option<meteroid_domain::plan_options::PlanOption>,
    components: Vec<SubscriptionComponent>,
    add_ons: Vec<SubscriptionAddOn>,
    minimum_override: Option<&'a (i64, CreateMinimumScope)>,
    drop_minimum: bool,
    coupon_ids: Vec<CouponId>,
}

/// Best-effort resolution of an override minimum scope for preview, against the resolved preview
/// components. Unlike `CreateMinimumScope::resolve`, this never errors on by-name extras: a
/// new-product extra has no product id yet (its preview line carries `product_id = None` and is
/// excluded from a product-scoped floor anyway), so unmatched names are simply dropped.
fn preview_minimum_scope(
    scope: &CreateMinimumScope,
    components: &[SubscriptionComponent],
) -> MinimumScope {
    match scope {
        CreateMinimumScope::AllComponents => MinimumScope::AllComponents,
        CreateMinimumScope::Products {
            product_ids,
            extra_product_names,
        } => {
            let mut ids = product_ids.clone();
            for name in extra_product_names {
                if let Some(pid) = components
                    .iter()
                    .find(|c| &c.name == name)
                    .and_then(|c| c.product_id)
                {
                    ids.push(pid);
                }
            }
            MinimumScope::Products(ids)
        }
    }
}

/// The preview's rows live from `from`, as the rows creating the subscription inserts do.
fn rows_from(mut details: SubscriptionDetails, from: NaiveDate) -> SubscriptionDetails {
    for component in &mut details.price_components {
        component.effective_from = from;
    }
    for add_on in &mut details.add_ons {
        add_on.effective_from = from;
    }
    details
}

/// The cadence a request asks for `component`, if any.
/// Whether the request removes or overrides `component`: then it sells none of its prices.
fn replaced(
    components: Option<&CreateSubscriptionComponents>,
    component: &common_domain::ids::PriceComponentId,
) -> bool {
    components.is_some_and(|c| {
        c.remove_components.contains(component)
            || c.overridden_components
                .iter()
                .any(|o| o.component_id == *component)
    })
}

/// The term add-ons join a new subscription on, as its creation reads it: the shortest
/// recurring period of its charges (`currency::add_on_term`).
fn shortest_period(
    components: &[SubscriptionComponent],
) -> Option<meteroid_domain::enums::BillingPeriodEnum> {
    components
        .iter()
        .filter_map(|c| c.period.as_billing_period_opt())
        .min()
}
