use crate::repositories::credit_units::load_credit_units;
use chrono::NaiveDate;
use common_domain::ids::{
    BaseId, ConnectorId, CreditUnitId, CustomerId, EntitlementEntityId, PlanId, PriceId,
    SubscriptionId, TenantId,
};
use common_domain::timezone::Timezone;
use common_domain::timezone_history::TimezoneHistory;
use meteroid_domain::StoreResult;
use meteroid_domain::credit_units::CreditUnitsById;
use meteroid_domain::entity_activity::{Activity, ActivityType, Actor, AuditInput, EntityType};
use meteroid_domain::enums::SubscriptionFeeBillingPeriod;
use meteroid_domain::outbox_event::{
    OutboxEvent, SubscriptionEvent, SubscriptionUpdateType, replaced_custom_properties,
};
use meteroid_domain::prices::{
    FeeStructure, Price, fee_type_billing_period, resolve_subscription_fee,
};
use meteroid_domain::subscriptions::{
    AmendmentSummary, PaymentMethodsConfig, PendingScheduledEvent,
};
use meteroid_domain::{
    BillableMetric, ConnectorProviderEnum, Customer, InvoicingEntity, PaginatedVec,
    PaginationRequest, Subscription, SubscriptionComponent, SubscriptionDetails, SubscriptionPatch,
    TrialConfig,
};
use std::collections::HashMap;

use crate::services::validate_charge_automatically_with_provider_ids;
use crate::store::Store;
use error_stack::{Report, bail};
use itertools::Itertools;
use meteroid_domain::errors::StoreError;

use diesel_models::applied_coupons::AppliedCouponDetailedRow;
use diesel_models::billable_metrics::BillableMetricRow;
use diesel_models::entitlements::EntitlementRow;
use diesel_models::prices::PriceRow;
use meteroid_domain::entitlements::Entitlement;
use meteroid_domain::subscription_add_ons::SubscriptionAddOn;

use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
use diesel_models::subscription_components::SubscriptionComponentRow;
use diesel_models::subscriptions::{SubscriptionRow, SubscriptionRowPatch};
// TODO we need to always pass the tenant id and match it with the resource, if not within the resource.
// and even within it's probably still unsafe no ? Ex: creating components against a wrong subscription within a different tenant
use crate::repositories::connectors::ConnectorsInterface;
use crate::repositories::pgmq::PgmqInterface;
use diesel_models::PgConn;
use diesel_models::customers::CustomerRow;
use diesel_models::invoicing_entities::InvoicingEntityRow;
use diesel_models::plans::PlanRow;
use meteroid_domain::pgmq::{HubspotSyncRequestEvent, HubspotSyncSubscription, PgmqQueue};
use meteroid_store_macros::with_conn_delegate;

pub mod slots;
pub(crate) mod usage_attribution;
use diesel_models::subscription_changes::SubscriptionChangeRow;
use diesel_models::subscription_facts::SubscriptionEndingRow;
use meteroid_domain::scheduled_events::{ScheduledEvent, ScheduledEventData};
pub use slots::SubscriptionSlotsInterface;

pub enum CancellationEffectiveAt {
    EndOfBillingPeriod,
    Date(NaiveDate),
    /// Terminate now: settles the current period through the actual instant, so usage consumed on
    /// the termination day is billed rather than dropped by the date-granular midnight window.
    Immediate,
}

/// What the subscription list is narrowed to.
#[derive(Debug, Clone, Default)]
pub struct SubscriptionListFilter {
    pub customer_id: Option<CustomerId>,
    pub plan_id: Option<PlanId>,
    pub status: Option<Vec<meteroid_domain::enums::SubscriptionStatusEnum>>,
    pub trial: Option<meteroid_domain::trials::TrialListFilter>,
    /// Live, with a cancellation at a later date.
    pub cancelling: bool,
    /// Live, with a scheduled plan change not yet applied.
    pub plan_change_scheduled: bool,
    pub search: Option<String>,
    pub filters: Vec<meteroid_domain::filters::Filter>,
}

#[with_conn_delegate]
pub trait SubscriptionInterface {
    #[delegated]
    async fn get_subscription_details(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<SubscriptionDetails>;

    #[delegated]
    async fn get_subscription_details_minimal(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<SubscriptionDetails>;

    async fn get_subscription(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Subscription>;

    /// What the subscription is sold with as it stands (`plan_sold_for_mismatch`,
    /// `metric_not_attributed`): read with one subscription, never with lists.
    async fn get_subscription_warnings(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<meteroid_domain::SaleWarnings>;

    async fn list_subscriptions(
        &self,
        tenant_id: TenantId,
        customer_id: Option<CustomerId>,
        plan_id: Option<PlanId>,
        status: Option<Vec<meteroid_domain::enums::SubscriptionStatusEnum>>,
        search: Option<String>,
        filters: Vec<meteroid_domain::filters::Filter>,
        order_by: Option<String>,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<Subscription>>;

    /// `list_subscriptions` narrowed to those whose trial `trial` matches.
    #[allow(clippy::too_many_arguments)]
    async fn list_subscriptions_by_trial(
        &self,
        tenant_id: TenantId,
        customer_id: Option<CustomerId>,
        plan_id: Option<PlanId>,
        status: Option<Vec<meteroid_domain::enums::SubscriptionStatusEnum>>,
        trial: Option<meteroid_domain::trials::TrialListFilter>,
        search: Option<String>,
        filters: Vec<meteroid_domain::filters::Filter>,
        order_by: Option<String>,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<Subscription>>;

    async fn list_subscriptions_filtered(
        &self,
        tenant_id: TenantId,
        filter: SubscriptionListFilter,
        order_by: Option<String>,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<Subscription>>;

    /// The trial of each of `subscription_ids` that has one, as a list reads it.
    async fn list_trial_summaries(
        &self,
        tenant_id: TenantId,
        subscription_ids: &[SubscriptionId],
    ) -> StoreResult<HashMap<SubscriptionId, meteroid_domain::trials::TrialSummary>>;

    /// Map of subscription_id -> next scheduled cancellation date, for the given subscriptions.
    /// Only subscriptions with a pending cancellation are present in the map.
    async fn list_pending_cancellations(
        &self,
        tenant_id: TenantId,
        subscription_ids: &[SubscriptionId],
    ) -> StoreResult<HashMap<SubscriptionId, NaiveDate>>;

    async fn patch_subscription_conn_meta(
        &self,
        subscription_id: SubscriptionId,
        connector_id: ConnectorId,
        provider: ConnectorProviderEnum,
        external_id: &str,
        external_company_id: &str,
    ) -> StoreResult<()>;

    async fn sync_subscriptions_to_hubspot(
        &self,
        tenant_id: TenantId,
        subscription_ids: Vec<SubscriptionId>,
    ) -> StoreResult<()>;

    async fn sync_customer_subscriptions_to_hubspot(
        &self,
        tenant_id: TenantId,
        customer_ids: Vec<CustomerId>,
    ) -> StoreResult<()>;

    async fn list_subscription_by_ids_global(
        &self,
        subscription_ids: Vec<SubscriptionId>,
    ) -> StoreResult<Vec<Subscription>>;

    async fn patch_subscription(
        &self,
        tenant_id: TenantId,
        patch: SubscriptionPatch,
        actor: Actor,
    ) -> StoreResult<Subscription>;
}

#[async_trait::async_trait]
impl SubscriptionInterface for Store {
    async fn get_subscription(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Subscription> {
        let mut conn = self.get_conn().await?;

        let db_subscription =
            SubscriptionRow::get_subscription_by_id(&mut conn, &tenant_id, subscription_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

        db_subscription.try_into()
    }

    async fn get_subscription_warnings(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<meteroid_domain::SaleWarnings> {
        let mut conn = self.get_conn().await?;
        usage_attribution::subscription_sale_warnings(&mut conn, tenant_id, subscription_id).await
    }

    async fn get_subscription_details_minimal_with_conn(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<SubscriptionDetails> {
        let subscription: Subscription =
            SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .try_into()?;

        let customer: Customer =
            CustomerRow::find_by_id(conn, &subscription.customer_id, &tenant_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .try_into()?;

        let invoicing_entity: InvoicingEntity =
            InvoicingEntityRow::get_invoicing_entity_by_id_and_tenant(
                conn,
                customer.invoicing_entity_id,
                tenant_id,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into();

        let usage_scopes =
            usage_attribution::subscription_usage_scopes(conn, &subscription).await?;

        Ok(SubscriptionDetails {
            subscription,
            customer,
            invoicing_entity,
            price_components: vec![],
            add_ons: vec![],
            applied_coupons: vec![],
            metrics: vec![],
            usage_scopes,
            trial_config: None,
            pending_events: vec![],
            entitlements: vec![],
            minimum: None,
            plan_option: None,
            unpriced_rows: vec![],
        })
    }

    /// todo optimize db calls
    async fn get_subscription_details_with_conn(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<SubscriptionDetails> {
        // Today, held inside the stored period: the rows a change wrote for its end are the next
        // period's, read once the renewal advances it.
        let row = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let end = row.subscription.current_period_end;
        let today = row.timezone_history()?.day_of(common_clock::now());
        let day = end
            .and_then(|end| end.pred_opt())
            .map_or(today, |last| today.min(last));
        self.subscription_details_as_of(conn, tenant_id, subscription_id, day)
            .await
    }

    async fn list_subscriptions(
        &self,
        tenant_id: TenantId,
        customer_id: Option<CustomerId>,
        plan_id: Option<PlanId>,
        status: Option<Vec<meteroid_domain::enums::SubscriptionStatusEnum>>,
        search: Option<String>,
        filters: Vec<meteroid_domain::filters::Filter>,
        order_by: Option<String>,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<Subscription>> {
        self.list_subscriptions_by_trial(
            tenant_id,
            customer_id,
            plan_id,
            status,
            None,
            search,
            filters,
            order_by,
            pagination,
        )
        .await
    }

    async fn list_subscriptions_by_trial(
        &self,
        tenant_id: TenantId,
        customer_id: Option<CustomerId>,
        plan_id: Option<PlanId>,
        status: Option<Vec<meteroid_domain::enums::SubscriptionStatusEnum>>,
        trial: Option<meteroid_domain::trials::TrialListFilter>,
        search: Option<String>,
        filters: Vec<meteroid_domain::filters::Filter>,
        order_by: Option<String>,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<Subscription>> {
        self.list_subscriptions_filtered(
            tenant_id,
            SubscriptionListFilter {
                customer_id,
                plan_id,
                status,
                trial,
                search,
                filters,
                ..Default::default()
            },
            order_by,
            pagination,
        )
        .await
    }

    async fn list_subscriptions_filtered(
        &self,
        tenant_id: TenantId,
        filter: SubscriptionListFilter,
        order_by: Option<String>,
        pagination: PaginationRequest,
    ) -> StoreResult<PaginatedVec<Subscription>> {
        let SubscriptionListFilter {
            customer_id,
            plan_id,
            status,
            trial,
            cancelling,
            plan_change_scheduled,
            search,
            filters,
        } = filter;
        let mut conn = self.get_conn().await?;

        let status_filter = status.map(|s| s.into_iter().map(|x| x.into()).collect());
        let now = common_clock::now();
        let trial_filter = trial.map(|trial| trial.row_filter(now));
        let scheduled = diesel_models::query::subscriptions::ScheduledListFilter {
            cancelling_after: cancelling.then_some(now.naive_utc()),
            plan_change_scheduled,
        };

        let cp_filters = if filters.is_empty() {
            vec![]
        } else {
            let definitions = self
                .internal
                .custom_property_definitions
                .load_active(
                    &mut conn,
                    tenant_id,
                    meteroid_domain::enums::CustomPropertyEntityType::Subscription,
                )
                .await?;
            crate::repositories::filter_resolution::resolve_list_filters(
                crate::repositories::filter_resolution::ListEntity::Subscription,
                definitions.as_slice(),
                filters,
            )?
        };

        let db_subscriptions = SubscriptionRow::list_subscriptions(
            &mut conn,
            &tenant_id,
            customer_id,
            plan_id,
            status_filter,
            trial_filter,
            scheduled,
            search,
            cp_filters,
            order_by.as_deref(),
            pagination.into(),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        let res: PaginatedVec<Subscription> = PaginatedVec {
            items: db_subscriptions
                .items
                .into_iter()
                .map(std::convert::TryInto::try_into)
                .collect::<Result<Vec<_>, _>>()?,
            total_pages: db_subscriptions.total_pages,
            total_results: db_subscriptions.total_results,
            total_is_lower_bound: db_subscriptions.total_is_lower_bound,
        };

        Ok(res)
    }

    async fn list_trial_summaries(
        &self,
        tenant_id: TenantId,
        subscription_ids: &[SubscriptionId],
    ) -> StoreResult<HashMap<SubscriptionId, meteroid_domain::trials::TrialSummary>> {
        use crate::repositories::customer_payment_methods::CustomerPaymentMethodsInterface;
        use meteroid_domain::customer_payment_methods::ResolvedPaymentMethod;
        use meteroid_domain::trials::{SubscriptionTrial, TrialStatus, TrialSummary};
        let rows = {
            let mut conn = self.get_conn().await?;
            diesel_models::subscription_facts::SubscriptionTrialRow::list_of(
                &mut conn,
                tenant_id,
                subscription_ids,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?
        };
        let mut summaries = HashMap::with_capacity(rows.len());
        for row in rows {
            let id = row.subscription_id;
            let trial = SubscriptionTrial::from(row);
            let status = trial.status();
            // Only a trial still to bill reads its payment method: bounded by the page.
            let resolved = match status {
                TrialStatus::Active | TrialStatus::AwaitingPayment => Some(
                    self.resolve_payment_method_for_subscription(tenant_id, id)
                        .await?,
                ),
                _ => None,
            };
            let payment_method = match &resolved {
                Some(ResolvedPaymentMethod::CustomerPaymentMethod(method)) => Some(
                    self.get_payment_method_by_id(&tenant_id, method)
                        .await?
                        .label(),
                ),
                _ => None,
            };
            summaries.insert(
                id,
                TrialSummary {
                    ends_on: trial.until,
                    status,
                    has_payment_method: resolved
                        .map(|resolved| !matches!(resolved, ResolvedPaymentMethod::NotConfigured)),
                    payment_method,
                },
            );
        }
        Ok(summaries)
    }

    async fn list_pending_cancellations(
        &self,
        tenant_id: TenantId,
        subscription_ids: &[SubscriptionId],
    ) -> StoreResult<HashMap<SubscriptionId, NaiveDate>> {
        if subscription_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut conn = self.get_conn().await?;

        let rows = SubscriptionEndingRow::list_pending_cancellations(
            &mut conn,
            tenant_id,
            subscription_ids,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
        let timezone_histories =
            timezone_histories_of(&mut conn, tenant_id, subscription_ids).await?;

        let mut map = HashMap::new();
        for row in rows {
            let Some(timezone_history) = timezone_histories.get(&row.subscription_id) else {
                continue;
            };
            map.entry(row.subscription_id)
                .or_insert_with(|| timezone_history.day_of(row.at.and_utc()));
        }

        Ok(map)
    }

    async fn patch_subscription_conn_meta(
        &self,
        subscription_id: SubscriptionId,
        connector_id: ConnectorId,
        provider: ConnectorProviderEnum,
        external_id: &str,
        external_company_id: &str,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;

        SubscriptionRow::upsert_conn_meta(
            &mut conn,
            provider.into(),
            subscription_id,
            connector_id,
            external_id,
            external_company_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)
    }

    async fn sync_subscriptions_to_hubspot(
        &self,
        tenant_id: TenantId,
        subscription_ids: Vec<SubscriptionId>,
    ) -> StoreResult<()> {
        let connector = self.get_hubspot_connector(tenant_id).await?;

        if connector.is_none() {
            bail!(StoreError::InvalidArgument(
                "No Hubspot connector found".to_string()
            ));
        }

        let mut conn = self.get_conn().await?;

        let db_subscriptions =
            SubscriptionRow::list_subscriptions_by_ids(&mut conn, &tenant_id, &subscription_ids)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

        self.pgmq_send_batch(
            PgmqQueue::HubspotSync,
            db_subscriptions
                .into_iter()
                .map(|subscription| {
                    HubspotSyncRequestEvent::Subscription(Box::new(HubspotSyncSubscription {
                        id: subscription.subscription.id,
                        tenant_id,
                    }))
                    .try_into()
                })
                .collect::<Result<Vec<_>, _>>()?,
        )
        .await
    }

    async fn list_subscription_by_ids_global(
        &self,
        subscription_ids: Vec<SubscriptionId>,
    ) -> StoreResult<Vec<Subscription>> {
        let mut conn = self.get_conn().await?;

        SubscriptionRow::list_by_ids(&mut conn, &subscription_ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(std::convert::TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()
    }

    async fn sync_customer_subscriptions_to_hubspot(
        &self,
        tenant_id: TenantId,
        customer_ids: Vec<CustomerId>,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;

        let req = SubscriptionRow::list_by_customer_ids(&mut conn, tenant_id, &customer_ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|subscription| {
                HubspotSyncRequestEvent::Subscription(Box::new(HubspotSyncSubscription {
                    id: subscription.subscription.id,
                    tenant_id: subscription.subscription.tenant_id,
                }))
                .try_into()
            })
            .collect::<Result<Vec<_>, _>>()?;

        self.pgmq_send_batch(PgmqQueue::HubspotSync, req).await
    }

    async fn patch_subscription(
        &self,
        tenant_id: TenantId,
        patch: SubscriptionPatch,
        actor: Actor,
    ) -> StoreResult<Subscription> {
        // Patch and the resulting `subscription.updated` webhook must commit atomically:
        // the transactional outbox guarantees the event is published iff the row changed.
        use scoped_futures::ScopedFutureExt;
        self.transaction(|conn| {
            let actor = &actor;
            async move {
                self.patch_subscription_tx(conn, tenant_id, patch, actor)
                    .await
            }
            .scope_boxed()
        })
        .await
    }
}

impl Store {
    /// [`SubscriptionInterface::patch_subscription`] in the caller's transaction, as a patch
    /// writing other fields beside it takes it: refused on an ended subscription, automatic
    /// charging checked against the invoicing entity's providers, custom properties validated and
    /// merged.
    pub(crate) async fn patch_subscription_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        patch: SubscriptionPatch,
        actor: &Actor,
    ) -> StoreResult<Subscription> {
        use meteroid_domain::SubscriptionStatusEnum;

        let existing = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, patch.id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        let status: SubscriptionStatusEnum = existing.subscription.status.into();
        if matches!(
            status,
            SubscriptionStatusEnum::Cancelled | SubscriptionStatusEnum::Completed
        ) {
            bail!(StoreError::InvalidArgument(
                "Cannot update subscription in terminal state".to_string()
            ));
        }

        let effective_charge_automatically = patch
            .charge_automatically
            .unwrap_or(existing.subscription.charge_automatically);

        let existing_payment_methods_config: Option<PaymentMethodsConfig> = existing
            .subscription
            .payment_methods_config
            .as_ref()
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|e| {
                StoreError::SerdeError(format!("Failed to parse payment_methods_config: {}", e), e)
            })?;

        // Snapshot pre-patch values so the entity.updated audit row records only the
        // fields whose value actually changes — clients round-trip the whole form.
        let before_charge_automatically = existing.subscription.charge_automatically;
        let before_auto_advance_invoices = existing.subscription.auto_advance_invoices;
        let before_net_terms = existing.subscription.net_terms;
        let before_invoice_memo = existing.subscription.invoice_memo.clone();
        let before_purchase_order = existing.subscription.purchase_order.clone();
        let before_payment_methods_config = existing_payment_methods_config.clone();

        let effective_payment_methods_config = match &patch.payment_methods_config {
            Some(new_config) => new_config.clone(),
            None => existing_payment_methods_config,
        };
        if let Some(new_config) = &patch.payment_methods_config {
            crate::repositories::bank_accounts::check_transfer_account_tx(
                conn,
                tenant_id,
                new_config.as_ref(),
                &existing.subscription.currency,
            )
            .await?;
        }

        if effective_charge_automatically {
            let invoicing_entity = InvoicingEntityRow::get_invoicing_entity_by_id_and_tenant(
                conn,
                existing.invoicing_entity_id,
                tenant_id,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

            validate_charge_automatically_with_provider_ids(
                effective_charge_automatically,
                effective_payment_methods_config.as_ref(),
                invoicing_entity.card_provider_id,
                invoicing_entity.direct_debit_provider_id,
            )?;
        }

        // Read under the customer's lock: two patches of the subscription's custom properties
        // merge one after the other, and each event reports what it really replaced.
        let previous_properties = if patch.custom_properties.is_some() {
            let _lock = crate::repositories::credit::customer_credit::lock_customer_tx(
                conn,
                tenant_id,
                existing.subscription.customer_id,
            )
            .await?;
            SubscriptionRow::get_subscription_by_id(conn, &tenant_id, patch.id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .subscription
                .custom_properties
        } else {
            existing.subscription.custom_properties.clone()
        };
        let custom_properties = match &patch.custom_properties {
            Some(provided) => Some(
                self.internal
                    .validate_and_normalize_custom_properties(
                        conn,
                        tenant_id,
                        meteroid_domain::enums::CustomPropertyEntityType::Subscription,
                        provided,
                        &previous_properties,
                        meteroid_domain::custom_property_definitions::CustomPropertyMode::Merge,
                    )
                    .await?,
            ),
            None => None,
        };

        let row_patch = SubscriptionRowPatch {
            charge_automatically: patch.charge_automatically,
            auto_advance_invoices: patch.auto_advance_invoices,
            // Checked, never wrapped: 4294967295 days would store as -1.
            net_terms: patch
                .net_terms
                .map(|n| {
                    i32::try_from(n).map_err(|_| {
                        Report::new(StoreError::InvalidArgument(
                            "net terms are too many days".to_owned(),
                        ))
                    })
                })
                .transpose()?,
            invoice_memo: patch.invoice_memo,
            purchase_order: patch.purchase_order,
            payment_methods_config: patch
                .payment_methods_config
                .map(|opt| {
                    opt.map(serde_json::to_value).transpose().map_err(|e| {
                        StoreError::SerdeError(
                            "Failed to serialize payment_methods_config".to_string(),
                            e,
                        )
                    })
                })
                .transpose()?,
            custom_properties,
            usage_filter_property: None,
            usage_filter_value: None,
            usage_filter_since: None,
        };

        let subscription_id = patch.id;
        let customer_id = existing.subscription.customer_id;
        let before_resource_id = existing.subscription.resource_id;
        let resource_change = patch.resource_id.filter(|new| *new != before_resource_id);

        // Serializes with the customer's other resource changes and creations.
        let lock = crate::repositories::credit::customer_credit::lock_customer_tx(
            conn,
            tenant_id,
            customer_id,
        )
        .await?;
        diesel_models::query::credit_inputs::bump_customer(conn, &lock).await?;
        if let Some(new) = resource_change {
            // Read again under the lock: the subscription may have activated since.
            let row = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .subscription;
            let current: SubscriptionStatusEnum = row.status.into();
            if current != SubscriptionStatusEnum::PendingActivation {
                return Err(crate::repositories::resources::resource_at_fault(
                    Report::new(StoreError::InvalidArgument(
                        "the resource of a subscription is fixed once it is active".to_string(),
                    )),
                ));
            }
            if let Some(resource_id) = new {
                usage_attribution::ensure_resource_for(conn, tenant_id, customer_id, resource_id)
                    .await?;
                usage_attribution::ensure_resource_unsold(
                    conn,
                    tenant_id,
                    resource_id,
                    row.start_date,
                    row.end_date,
                    Some(subscription_id),
                )
                .await?;
            }
            usage_attribution::ensure_claim_releasable(
                conn,
                tenant_id,
                subscription_id,
                "Changing this subscription's resource",
            )
            .await?;
            usage_attribution::set_resource(conn, tenant_id, subscription_id, new).await?;
            if new.is_some() {
                usage_attribution::ensure_claims_uninvoiced(
                    conn,
                    tenant_id,
                    &[(customer_id, subscription_id)],
                    &[],
                )
                .await?;
            }
        }
        if !row_patch.is_empty() {
            SubscriptionRow::patch(conn, &tenant_id, subscription_id, &row_patch)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
        }

        let updated: Subscription =
            SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .try_into()?;

        let mut changed_fields: Vec<&'static str> = Vec::new();
        if before_charge_automatically != updated.charge_automatically {
            changed_fields.push("charge_automatically");
        }
        if before_auto_advance_invoices != updated.auto_advance_invoices {
            changed_fields.push("auto_advance_invoices");
        }
        if before_net_terms != updated.net_terms as i32 {
            changed_fields.push("net_terms");
        }
        if before_invoice_memo != updated.invoice_memo {
            changed_fields.push("invoice_memo");
        }
        if before_purchase_order != updated.purchase_order {
            changed_fields.push("purchase_order");
        }
        if before_payment_methods_config != updated.payment_methods_config {
            changed_fields.push("payment_methods_config");
        }
        if before_resource_id != updated.resource_id {
            changed_fields.push("resource_id");
        }

        if !changed_fields.is_empty() {
            let activity = Activity::new(
                ActivityType::EntityUpdated,
                EntityType::Subscription,
                subscription_id.as_uuid(),
            )
            .agg_customer(updated.customer_id)
            .with_metadata(serde_json::json!({
                "changes": changed_fields
                    .iter()
                    .map(|f| serde_json::json!({ "field": f }))
                    .collect::<Vec<_>>(),
            }));
            self.internal
                .record_audit_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                .await?;
        }

        let mut event: SubscriptionEvent = updated.clone().into();
        event.change_type = Some(SubscriptionUpdateType::BillingConfigurationUpdated);
        event.previous_custom_properties =
            replaced_custom_properties(&previous_properties, &event.custom_properties);
        self.internal
            .record_outbox_batch_tx(
                conn,
                tenant_id,
                actor,
                vec![OutboxEvent::subscription_updated(event)],
            )
            .await?;

        Ok(updated)
    }
}

impl Store {
    /// The subscription as its rows in force just before `at` read, held inside the stored period
    /// like `get_subscription_details_with_conn`: what usage up to `at` is priced on, so a past
    /// month is priced on the subscription as it was then.
    pub(crate) async fn subscription_details_before(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        at: chrono::DateTime<chrono::Utc>,
    ) -> StoreResult<SubscriptionDetails> {
        let row = SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let end = row.subscription.current_period_end;
        let day = in_force_before(&row.timezone_history()?, at);
        let day = end
            .and_then(|end| end.pred_opt())
            .map_or(day, |last| day.min(last));
        self.subscription_details_priced_on(
            conn,
            tenant_id,
            subscription_id,
            day,
            PricedOn::Day(day),
        )
        .await
    }

    /// The subscription as its rows in force on `as_of` read: today's, or a renewal's ahead.
    pub(crate) async fn subscription_details_as_of(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        as_of: chrono::NaiveDate,
    ) -> StoreResult<SubscriptionDetails> {
        self.subscription_details_priced_on(
            conn,
            tenant_id,
            subscription_id,
            as_of,
            PricedOn::Today,
        )
        .await
    }

    /// The subscription as its rows in force on `as_of` read, priced as on `prices_on`.
    async fn subscription_details_priced_on(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        as_of: chrono::NaiveDate,
        prices_on: PricedOn,
    ) -> StoreResult<SubscriptionDetails> {
        let db_subscription =
            SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;

        let subscription: Subscription = db_subscription.try_into()?;
        let timezone_history = subscription.timezone_history.clone();
        let prices_on = match prices_on {
            PricedOn::Today => timezone_history.day_of(common_clock::now()),
            PricedOn::Day(day) => day,
        };

        // The components and add-ons in force on `as_of`: a change dated later shows from its date.
        let day = as_of;
        let as_of = Some(as_of);
        let subscription_component_rows =
            SubscriptionComponentRow::list_subscription_components_by_subscription(
                conn,
                &tenant_id,
                &subscription.id,
                as_of,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        let subscription_add_on_rows = SubscriptionAddOnRow::list_by_subscription_id_active(
            conn,
            &tenant_id,
            &subscription.id,
            as_of,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        // Rows with no price first, as they always listed.
        let (priced, unpriced): (Vec<_>, Vec<_>) = subscription_component_rows
            .into_iter()
            .partition(|row| row.price_id.is_some());
        let component_rows = unpriced.into_iter().chain(priced).collect();
        let (priced, unpriced): (Vec<_>, Vec<_>) = subscription_add_on_rows
            .into_iter()
            .partition(|row| row.price_id.is_some());
        let add_on_rows = unpriced.into_iter().chain(priced).collect();
        let (mut subscription_components, mut subscription_add_ons, unpriced_rows) =
            resolve_rows_readable_on(conn, tenant_id, component_rows, add_on_rows, prices_on)
                .await?;
        subscription_components.sort_by_key(SubscriptionComponent::order_key);
        subscription_add_ons.sort_by_key(|add_on| add_on.id.as_uuid());

        // Seats are counted by quantity: a fee recorded before quantities were named gets its own.
        slots::name_seat_quantities(
            conn,
            tenant_id,
            subscription_components
                .iter_mut()
                .map(|c| &mut c.fee)
                .chain(subscription_add_ons.iter_mut().map(|a| &mut a.fee))
                .collect(),
        )
        .await?;

        let mut metric_ids = subscription_components
            .iter()
            .filter_map(SubscriptionComponent::metric_id)
            .collect::<Vec<_>>();

        metric_ids.extend(
            subscription_add_ons
                .iter()
                .filter_map(|sa| sa.fee.metric_id())
                .collect::<Vec<_>>(),
        );

        metric_ids = metric_ids.into_iter().unique().collect::<Vec<_>>();

        let applied_coupons =
            AppliedCouponDetailedRow::list_by_subscription_id(conn, &subscription.id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into_iter()
                .map(std::convert::TryInto::try_into)
                .collect::<Result<Vec<_>, Report<_>>>()?;

        let usage_scopes =
            usage_attribution::subscription_usage_scopes(conn, &subscription).await?;
        let billable_metrics: Vec<BillableMetric> =
            BillableMetricRow::get_by_ids(conn, &metric_ids, &subscription.tenant_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into_iter()
                .map(|row| {
                    TryInto::<BillableMetric>::try_into(row)
                        .map(|metric| usage_scopes.apply(metric))
                })
                .collect::<Result<Vec<_>, Report<_>>>()?;

        let customer: Customer =
            CustomerRow::find_by_id(conn, &subscription.customer_id, &tenant_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .try_into()?;

        let invoicing_entity: InvoicingEntity =
            InvoicingEntityRow::get_invoicing_entity_by_id_and_tenant(
                conn,
                customer.invoicing_entity_id,
                tenant_id,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into();

        // Its trial fact, the one record of its trial (I29).
        let trial_config = match crate::services::trials::trial_of_tx(conn, subscription.id).await?
        {
            Some(trial) => {
                let trialing_plan_name = match trial.trial_plan_id {
                    Some(id) => PlanRow::get_overview_by_id(conn, id, tenant_id)
                        .await
                        .ok()
                        .map(|p| p.name),
                    None => None,
                };
                let offer = match trial.offer_id {
                    Some(id) => {
                        diesel_models::trial_offers::TrialOfferRow::find(conn, &tenant_id, id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?
                            .map(meteroid_domain::trials::TrialOffer::try_from)
                            .transpose()?
                    }
                    None => None,
                };
                Some(TrialConfig {
                    duration_days: trial.days(),
                    is_free: trial.free,
                    starts_on: trial.from,
                    ends_on: Some(trial.until),
                    trialing_plan_id: trial.trial_plan_id,
                    trialing_plan_name,
                    offer,
                    end_action: trial.end_action,
                })
            }
            None => None,
        };

        // The changes written ahead and the cancellation still to apply.
        let pending_events = {
            let event_rows =
                SubscriptionChangeRow::list_pending_user_visible(conn, subscription.id, &tenant_id)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;

            let mut events = Vec::new();
            for cancellation in SubscriptionEndingRow::list_pending_cancellations(
                conn,
                tenant_id,
                &[subscription.id],
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            {
                events.push(PendingScheduledEvent {
                    id: common_domain::ids::ScheduledEventId::from(cancellation.id),
                    event_type: meteroid_domain::enums::ScheduledEventTypeEnum::CancelSubscription,
                    scheduled_date: timezone_history.day_of(cancellation.at.and_utc()),
                    new_plan_name: None,
                    new_plan_version_id: None,
                    new_plan_id: None,
                    new_plan_version: None,
                    new_plan_option: None,
                    cancel_reason: cancellation.reason,
                    customer_initiated: cancellation.actor_type
                        == diesel_models::enums::ActorTypeEnum::Customer,
                    amendment_summary: None,
                    timeline: false,
                });
            }
            for row in event_rows {
                let timeline = crate::services::subscriptions::phases::is_timeline_change(&row);
                let event: ScheduledEvent = row.try_into()?;
                let mut pending = PendingScheduledEvent {
                    id: event.id,
                    event_type: event.event_type.clone(),
                    scheduled_date: timezone_history.day_of(event.scheduled_time.and_utc()),
                    new_plan_name: None,
                    new_plan_version_id: None,
                    new_plan_id: None,
                    new_plan_version: None,
                    new_plan_option: None,
                    cancel_reason: None,
                    customer_initiated: event.created_by_customer,
                    amendment_summary: None,
                    timeline,
                };

                match &event.event_data {
                    ScheduledEventData::ApplyPlanChange {
                        new_plan_version_id,
                        new_plan_option_id,
                        ..
                    } => {
                        let plan_with_version =
                            PlanRow::get_with_version(conn, *new_plan_version_id, tenant_id)
                                .await
                                .map_err(Into::<Report<StoreError>>::into)?;
                        pending.new_plan_id = Some(plan_with_version.plan.id);
                        pending.new_plan_version =
                            plan_with_version.version.as_ref().map(|v| v.version);
                        pending.new_plan_name = Some(plan_with_version.plan.name);
                        pending.new_plan_version_id = Some(*new_plan_version_id);
                        if let Some(option) = new_plan_option_id {
                            pending.new_plan_option = Some(
                                diesel_models::plan_version_options::PlanVersionOptionRow::find_by_id(
                                    conn, tenant_id, *option,
                                )
                                .await
                                .map_err(Into::<Report<StoreError>>::into)?
                                .alias,
                            );
                        }
                    }
                    ScheduledEventData::ApplyPhase {
                        component_close,
                        component_insert,
                        ..
                    } => {
                        pending.amendment_summary = Some(AmendmentSummary {
                            added_component_names: component_insert
                                .iter()
                                .map(|c| c.name.clone())
                                .collect(),
                            removed_component_names: component_close
                                .iter()
                                .filter_map(|id| {
                                    subscription_components
                                        .iter()
                                        .find(|c| &c.id == id)
                                        .map(|c| c.name.clone())
                                })
                                .collect(),
                            added_add_on_names: vec![],
                            removed_add_on_names: vec![],
                        });
                    }
                    ScheduledEventData::ApplyAmendment {
                        component_close,
                        component_insert,
                        addon_close,
                        addon_insert,
                    } => {
                        let added_component_names =
                            component_insert.iter().map(|c| c.name.clone()).collect();
                        let added_add_on_names =
                            addon_insert.iter().map(|a| a.name.clone()).collect();

                        // Resolve removed names from the subscription's currently-loaded
                        // components/add-ons (in scope here), avoiding extra DB queries.
                        let removed_component_names = component_close
                            .iter()
                            .filter_map(|id| {
                                subscription_components
                                    .iter()
                                    .find(|c| &c.id == id)
                                    .map(|c| c.name.clone())
                            })
                            .collect();
                        let removed_add_on_names = addon_close
                            .iter()
                            .filter_map(|id| {
                                subscription_add_ons
                                    .iter()
                                    .find(|a| &a.id == id)
                                    .map(|a| a.name.clone())
                            })
                            .collect();

                        pending.amendment_summary = Some(AmendmentSummary {
                            added_component_names,
                            removed_component_names,
                            added_add_on_names,
                            removed_add_on_names,
                        });
                    }
                }

                events.push(pending);
            }
            events.sort_by_key(|event| event.scheduled_date);
            events
        };

        let entitlement_rows = EntitlementRow::list_by_entity(
            conn,
            tenant_id,
            EntitlementEntityId::Subscription(subscription.id),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        let entitlements: Vec<Entitlement> = entitlement_rows
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()?;

        let minimum = load_subscription_minimum_on(conn, subscription.id, day).await?;
        let plan_option = plan_option_of(conn, &subscription).await?;

        Ok(SubscriptionDetails {
            subscription,
            price_components: subscription_components,
            add_ons: subscription_add_ons,
            applied_coupons,
            metrics: billable_metrics,
            usage_scopes,
            customer,
            invoicing_entity,
            trial_config,
            pending_events,
            entitlements,
            minimum,
            plan_option,
            unpriced_rows,
        })
    }
}

/// The plan option `subscription` bought, while its version still has it.
pub(crate) async fn plan_option_of(
    conn: &mut PgConn,
    subscription: &Subscription,
) -> StoreResult<Option<meteroid_domain::plan_options::PlanOption>> {
    let Some(id) = subscription.plan_option_id else {
        return Ok(None);
    };
    Ok(
        diesel_models::plan_version_options::PlanVersionOptionRow::list_by_plan_version_id(
            conn,
            subscription.tenant_id,
            subscription.plan_version_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .find(|row| row.id == id)
        .map(Into::into),
    )
}

/// Each price of `price_ids` as its lineage prices today in `calendar` (R-097), keyed by its
/// lineage's root: the customer's calendar when one is billed, UTC for the catalog alone.
pub(crate) async fn fetch_prices(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    price_ids: impl Iterator<Item = PriceId>,
) -> StoreResult<HashMap<PriceId, Price>> {
    let today = timezone_history.day_of(common_clock::now());
    fetch_prices_on(conn, tenant_id, price_ids, today).await
}

/// The structures subscription rows' fees are priced in: a row's charge (its plan component,
/// its add-on) owns it. An ad hoc component (no charge) keeps the one its stored fee recorded,
/// which every structure field is on.
#[derive(Debug, Default)]
pub struct ChargeShapes {
    components: HashMap<common_domain::ids::PriceComponentId, FeeStructure>,
    add_ons: HashMap<common_domain::ids::AddOnId, FeeStructure>,
}

impl ChargeShapes {
    pub async fn load(
        conn: &mut PgConn,
        tenant_id: TenantId,
        components: &[SubscriptionComponentRow],
        add_ons: &[SubscriptionAddOnRow],
    ) -> StoreResult<Self> {
        let component_ids: Vec<_> = components
            .iter()
            .filter_map(|row| row.price_component_id)
            .unique()
            .collect();
        let add_on_ids: Vec<_> = add_ons.iter().map(|row| row.add_on_id).unique().collect();
        Self::load_ids(conn, tenant_id, &component_ids, &add_on_ids).await
    }

    pub async fn load_ids(
        conn: &mut PgConn,
        tenant_id: TenantId,
        component_ids: &[common_domain::ids::PriceComponentId],
        add_on_ids: &[common_domain::ids::AddOnId],
    ) -> StoreResult<Self> {
        let (components, add_ons) =
            diesel_models::query::price_components::charge_structures_by_ids(
                conn,
                tenant_id,
                component_ids,
                add_on_ids,
            )
            .await?;
        let read = |json: serde_json::Value| {
            serde_json::from_value::<FeeStructure>(json).map_err(|e| {
                Report::new(StoreError::SerdeError(
                    "Failed to deserialize FeeStructure".to_string(),
                    e,
                ))
            })
        };
        Ok(ChargeShapes {
            components: components
                .into_iter()
                .map(|(id, json)| read(json).map(|s| (id, s)))
                .collect::<StoreResult<_>>()?,
            add_ons: add_ons
                .into_iter()
                .map(|(id, json)| read(json).map(|s| (id, s)))
                .collect::<StoreResult<_>>()?,
        })
    }

    /// A component row's structure: its charge's, else its stored fee's.
    pub fn of_component(&self, row: &SubscriptionComponentRow) -> Option<FeeStructure> {
        self.of_charge(row.price_component_id, None, row.legacy_fee.as_ref())
    }

    /// An add-on row's structure: its add-on's, else its stored fee's.
    pub fn of_add_on(&self, row: &SubscriptionAddOnRow) -> Option<FeeStructure> {
        self.of_charge(None, Some(row.add_on_id), row.legacy_fee.as_ref())
    }

    /// The structure of a row of the plan component or the add-on it names, else the one its
    /// stored fee keeps.
    pub fn of_charge(
        &self,
        component: Option<common_domain::ids::PriceComponentId>,
        add_on: Option<common_domain::ids::AddOnId>,
        stored: Option<&serde_json::Value>,
    ) -> Option<FeeStructure> {
        component
            .and_then(|id| self.components.get(&id).cloned())
            .or_else(|| add_on.and_then(|id| self.add_ons.get(&id).cloned()))
            .or_else(|| stored_structure(stored))
    }
}

/// The structure a stored fee was resolved from.
fn stored_structure(legacy_fee: Option<&serde_json::Value>) -> Option<FeeStructure> {
    let fee: meteroid_domain::SubscriptionFee = serde_json::from_value(legacy_fee?.clone()).ok()?;
    Some(FeeStructure::of_fee(&fee))
}

/// Each lineage root of `roots` with its dated successors, in the order they take over (R-097).
pub(crate) async fn fetch_price_lineages(
    conn: &mut PgConn,
    tenant_id: TenantId,
    roots: &[PriceId],
) -> StoreResult<HashMap<PriceId, Vec<PriceRow>>> {
    let mut lineages: HashMap<PriceId, Vec<PriceRow>> = HashMap::new();
    for row in PriceRow::list_by_ids(conn, roots, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
    {
        lineages.entry(row.id).or_default().insert(0, row);
    }
    for row in PriceRow::successors_of(conn, roots, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
    {
        if let Some(root) = row.supersedes {
            lineages.entry(root).or_default().push(row);
        }
    }
    Ok(lineages)
}

/// The member of a lineage (root first, successors in order) whose rates are in force on `on`.
pub(crate) fn price_in_force(lineage: &[PriceRow], on: NaiveDate) -> Option<&PriceRow> {
    lineage
        .iter()
        .rev()
        .find(|row| row.effective_from.is_none_or(|from| from <= on))
}

/// [`fetch_prices`] with each price's lineage read on `on`, keyed by the root.
pub(crate) async fn fetch_prices_on(
    conn: &mut PgConn,
    tenant_id: TenantId,
    price_ids: impl Iterator<Item = PriceId>,
    on: NaiveDate,
) -> StoreResult<HashMap<PriceId, Price>> {
    let price_ids: Vec<PriceId> = price_ids.unique().collect();

    let lineages = fetch_price_lineages(conn, tenant_id, &price_ids).await?;
    let mut prices_by_id: HashMap<PriceId, Price> = HashMap::new();
    for (root, lineage) in lineages {
        let Some(row) = price_in_force(&lineage, on) else {
            continue;
        };
        let mut price = Price::try_from(row.clone())?;
        price.id = root;
        prices_by_id.insert(root, price);
    }

    Ok(prices_by_id)
}

/// The credit units the prices are expressed in, or their credit packs grant, by id.
pub(crate) async fn fetch_price_credit_units(
    conn: &mut PgConn,
    tenant_id: TenantId,
    prices_by_id: &HashMap<PriceId, Price>,
) -> StoreResult<CreditUnitsById> {
    load_credit_units(
        conn,
        tenant_id,
        prices_by_id.values().flat_map(Price::credit_unit_ids),
    )
    .await
}

/// Gives a stored fee (a closed component's or add-on's) the credit unit of its price when it was
/// stored without it, so its credits are never billed as money. Fees already carrying their unit,
/// and fees of prices without one, are left as stored.
pub(crate) async fn restore_stored_fee_credit_units(
    conn: &mut PgConn,
    tenant_id: TenantId,
    fees: Vec<(Option<PriceId>, &mut meteroid_domain::SubscriptionFee)>,
) -> StoreResult<()> {
    use meteroid_domain::SubscriptionFee;
    let unresolved: Vec<(PriceId, &mut SubscriptionFee)> = fees
        .into_iter()
        .filter_map(|(price_id, fee)| {
            let unresolved = matches!(
                fee,
                SubscriptionFee::Usage {
                    credit_unit: None,
                    ..
                } | SubscriptionFee::Capacity {
                    credit_unit: None,
                    ..
                } | SubscriptionFee::Credit {
                    credit_unit: None,
                    ..
                }
            );
            Some((price_id?, fee)).filter(|_| unresolved)
        })
        .collect();
    if unresolved.is_empty() {
        return Ok(());
    }
    let price_ids: Vec<PriceId> = unresolved.iter().map(|(id, _)| *id).unique().collect();
    let prices: HashMap<PriceId, Price> = PriceRow::list_by_ids(conn, &price_ids, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .map(|row| Price::try_from(row).map(|price| (price.id, price)))
        .collect::<StoreResult<_>>()?;
    let units = fetch_price_credit_units(conn, tenant_id, &prices).await?;
    let unit = |unit_id: &CreditUnitId| {
        units
            .get(unit_id)
            .ok_or_else(|| Report::new(StoreError::ValueNotFound(format!("credit unit {unit_id}"))))
    };
    for (price_id, fee) in unresolved {
        let Some(price) = prices.get(&price_id) else {
            continue;
        };
        match (fee, &price.credit_unit, &price.pricing) {
            (
                SubscriptionFee::Usage { credit_unit, .. }
                | SubscriptionFee::Capacity { credit_unit, .. },
                Some(priced_in),
                _,
            ) => {
                let unit = unit(&priced_in.unit_id)?;
                *credit_unit = Some(meteroid_domain::credit_units::FeeCreditUnit {
                    unit_id: unit.id,
                    code: unit.code.as_str().to_owned(),
                    precision: unit.precision,
                    rate: priced_in.rate,
                });
            }
            (
                SubscriptionFee::Credit { credit_unit, .. },
                _,
                meteroid_domain::prices::Pricing::Credit {
                    credit_unit_id: Some(unit_id),
                    ..
                },
            ) => *credit_unit = Some(unit(unit_id)?.reference()),
            _ => {}
        }
    }
    Ok(())
}

/// `None` when the price, the structure of its charge or the credit unit it is expressed in is
/// missing.
pub(crate) fn resolve_fee_from_maps(
    price_id: Option<PriceId>,
    fee_structure: Option<&FeeStructure>,
    prices_by_id: &HashMap<PriceId, Price>,
    units: &CreditUnitsById,
) -> Option<(
    SubscriptionFeeBillingPeriod,
    meteroid_domain::SubscriptionFee,
)> {
    let price = prices_by_id.get(&price_id?)?;
    let fee_structure = fee_structure?;
    let fee = resolve_subscription_fee(
        fee_structure,
        &price.pricing,
        price.credit_unit.as_ref(),
        units,
        None,
    )
    .ok()?;
    let period = fee_type_billing_period(fee_structure)
        .unwrap_or_else(|| price.cadence.as_subscription_billing_period());
    Some((period, fee))
}

/// Rows as their fees read on `on`: a priced row's from its price in force and its charge's
/// structure, a row with no price as its stored fee. A priced row whose price no longer resolves
/// is an error, as billing it is (`UnpricedFee`): never its stale stored fee.
pub(crate) async fn resolve_rows_on(
    conn: &mut PgConn,
    tenant_id: TenantId,
    components: Vec<SubscriptionComponentRow>,
    add_ons: Vec<SubscriptionAddOnRow>,
    on: NaiveDate,
) -> StoreResult<(Vec<SubscriptionComponent>, Vec<SubscriptionAddOn>)> {
    let (components, add_ons) = each_row_on(conn, tenant_id, components, add_ons, on).await?;
    Ok((
        components.into_iter().collect::<StoreResult<_>>()?,
        add_ons.into_iter().collect::<StoreResult<_>>()?,
    ))
}

/// [`resolve_rows_on`] for reading a subscription: a priced row whose price no longer resolves
/// is kept at its stored fee and named among the unpriced rows returned, which billing refuses.
pub(crate) async fn resolve_rows_readable_on(
    conn: &mut PgConn,
    tenant_id: TenantId,
    components: Vec<SubscriptionComponentRow>,
    add_ons: Vec<SubscriptionAddOnRow>,
    on: NaiveDate,
) -> StoreResult<(
    Vec<SubscriptionComponent>,
    Vec<SubscriptionAddOn>,
    Vec<uuid::Uuid>,
)> {
    let (component_rows, add_on_rows) = (components.clone(), add_ons.clone());
    let (components, add_ons) = each_row_on(conn, tenant_id, components, add_ons, on).await?;
    let mut unpriced = Vec::new();
    let mut read_components = Vec::with_capacity(components.len());
    for (read, row) in components.into_iter().zip(component_rows) {
        read_components.push(match read {
            Ok(component) => component,
            Err(error) if row.price_id.is_some() => {
                log::warn!(
                    "Subscription {} shows row {} at its stored fee: {error:?}",
                    row.subscription_id,
                    row.id.as_uuid()
                );
                unpriced.push(row.id.as_uuid());
                shown_unpriced_component(row)?
            }
            Err(error) => return Err(error),
        });
    }
    let mut read_add_ons = Vec::with_capacity(add_ons.len());
    for (read, row) in add_ons.into_iter().zip(add_on_rows) {
        read_add_ons.push(match read {
            Ok(add_on) => add_on,
            Err(error) if row.price_id.is_some() => {
                log::warn!(
                    "Subscription {} shows add-on row {} at its stored fee: {error:?}",
                    row.subscription_id,
                    row.id.as_uuid()
                );
                unpriced.push(row.id.as_uuid());
                shown_unpriced_add_on(row)?
            }
            Err(error) => return Err(error),
        });
    }
    Ok((read_components, read_add_ons, unpriced))
}

/// A priced row whose price no longer resolves, as a read shows it: at its stored fee, or a zero
/// rate when it stores none (a row its charge and price read).
fn shown_unpriced_component(row: SubscriptionComponentRow) -> StoreResult<SubscriptionComponent> {
    if row.legacy_fee.is_some() {
        return row.try_into();
    }
    Ok(SubscriptionComponent {
        id: row.id,
        price_component_id: row.price_component_id,
        product_id: row.product_id,
        subscription_id: row.subscription_id,
        name: row.name,
        period: row.period.into(),
        fee: meteroid_domain::SubscriptionFee::Rate {
            rate: rust_decimal::Decimal::ZERO,
        },
        price_id: row.price_id,
        effective_from: row.effective_from,
        effective_to: row.effective_to,
        lineage_id: row.lineage_id,
        added_by_amendment: row.added_by_amendment,
    })
}

/// [`shown_unpriced_component`] of an add-on row.
fn shown_unpriced_add_on(row: SubscriptionAddOnRow) -> StoreResult<SubscriptionAddOn> {
    if row.legacy_fee.is_some() {
        return row.try_into();
    }
    Ok(SubscriptionAddOn {
        id: row.id,
        subscription_id: row.subscription_id,
        add_on_id: row.add_on_id,
        name: row.name,
        period: row.period.into(),
        fee: meteroid_domain::SubscriptionFee::Rate {
            rate: rust_decimal::Decimal::ZERO,
        },
        created_at: row.created_at,
        product_id: row.product_id,
        price_id: row.price_id,
        quantity: row.quantity,
        effective_from: row.effective_from,
        effective_to: row.effective_to,
        lineage_id: row.lineage_id,
        added_by_amendment: row.added_by_amendment,
    })
}

/// The error of a priced row of `subscription` whose price does not resolve: billing's own.
pub(crate) fn unpriced_row(
    subscription: common_domain::ids::SubscriptionId,
    row: uuid::Uuid,
) -> Report<StoreError> {
    Report::new(crate::services::evaluate::load::FactsError::UnpricedFee { subscription, row })
        .change_context(StoreError::InvoiceComputationError)
}

/// [`resolve_rows_on`], each row on its own: a row with no fee to read is an error of its own.
pub(crate) async fn each_row_on(
    conn: &mut PgConn,
    tenant_id: TenantId,
    components: Vec<SubscriptionComponentRow>,
    add_ons: Vec<SubscriptionAddOnRow>,
    on: NaiveDate,
) -> StoreResult<(
    Vec<StoreResult<SubscriptionComponent>>,
    Vec<StoreResult<SubscriptionAddOn>>,
)> {
    let shapes = ChargeShapes::load(conn, tenant_id, &components, &add_ons).await?;
    let price_ids: Vec<PriceId> = components
        .iter()
        .filter_map(|r| r.price_id)
        .chain(add_ons.iter().filter_map(|r| r.price_id))
        .collect();
    let prices = fetch_prices_on(conn, tenant_id, price_ids.into_iter(), on).await?;
    let units = fetch_price_credit_units(conn, tenant_id, &prices).await?;
    let components = components
        .into_iter()
        .map(|row| {
            match resolve_fee_from_maps(
                row.price_id,
                shapes.of_component(&row).as_ref(),
                &prices,
                &units,
            ) {
                Some((period, fee)) => Ok(SubscriptionComponent {
                    id: row.id,
                    price_component_id: row.price_component_id,
                    product_id: row.product_id,
                    subscription_id: row.subscription_id,
                    name: row.name,
                    period,
                    fee,
                    price_id: row.price_id,
                    effective_from: row.effective_from,
                    effective_to: row.effective_to,
                    lineage_id: row.lineage_id,
                    added_by_amendment: row.added_by_amendment,
                }),
                None if row.price_id.is_some() => {
                    Err(unpriced_row(row.subscription_id, row.id.as_uuid()))
                }
                None => row.try_into(),
            }
        })
        .collect::<Vec<_>>();
    let add_ons = add_ons
        .into_iter()
        .map(|row| {
            match resolve_fee_from_maps(
                row.price_id,
                shapes.of_add_on(&row).as_ref(),
                &prices,
                &units,
            ) {
                Some((period, fee)) => Ok(SubscriptionAddOn {
                    id: row.id,
                    subscription_id: row.subscription_id,
                    add_on_id: row.add_on_id,
                    name: row.name,
                    period,
                    fee,
                    created_at: row.created_at,
                    product_id: row.product_id,
                    price_id: row.price_id,
                    quantity: row.quantity,
                    effective_from: row.effective_from,
                    effective_to: row.effective_to,
                    lineage_id: row.lineage_id,
                    added_by_amendment: row.added_by_amendment,
                }),
                None if row.price_id.is_some() => {
                    Err(unpriced_row(row.subscription_id, row.id.as_uuid()))
                }
                None => row.try_into(),
            }
        })
        .collect::<Vec<_>>();
    Ok((components, add_ons))
}

/// The minimum in force on `on`, from the dated minimums.
pub(crate) async fn load_subscription_minimum_on(
    conn: &mut PgConn,
    subscription_id: common_domain::ids::SubscriptionId,
    on: chrono::NaiveDate,
) -> StoreResult<Option<meteroid_domain::subscription_minimums::SubscriptionMinimum>> {
    use diesel_models::subscription_adjustments::{
        SubscriptionAdjustmentComponentRow, SubscriptionAdjustmentRow,
    };

    let Some(row) = SubscriptionAdjustmentRow::list_minimum_facts(conn, subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .find(|row| row.effective_from <= on && row.effective_to.is_none_or(|to| on < to))
    else {
        return Ok(None);
    };
    let components = if row.includes_all_components {
        vec![]
    } else {
        SubscriptionAdjustmentComponentRow::list_minimum_fact_scopes(conn, subscription_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .filter(|scope| scope.effective_from == row.effective_from)
            .collect()
    };
    Ok(Some(
        meteroid_domain::subscription_minimums::SubscriptionMinimum::from_rows(row, components),
    ))
}

pub(crate) async fn load_subscription_minimum(
    conn: &mut PgConn,
    subscription_id: common_domain::ids::SubscriptionId,
) -> StoreResult<Option<meteroid_domain::subscription_minimums::SubscriptionMinimum>> {
    use diesel_models::subscription_adjustments::{
        SubscriptionAdjustmentComponentRow, SubscriptionAdjustmentRow,
    };

    let Some(row) = SubscriptionAdjustmentRow::find_by_subscription_id(conn, &subscription_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
    else {
        return Ok(None);
    };

    let components = if row.includes_all_components {
        vec![]
    } else {
        SubscriptionAdjustmentComponentRow::list_by_subscription_id(conn, &subscription_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
    };

    Ok(Some(
        meteroid_domain::subscription_minimums::SubscriptionMinimum::from_rows(row, components),
    ))
}

/// What a subscription's rows are priced as on: today in its customer's calendar, or a given day.
enum PricedOn {
    Today,
    Day(NaiveDate),
}

/// The zones of the customers of `subscription_ids`.
async fn timezone_histories_of(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_ids: &[SubscriptionId],
) -> StoreResult<HashMap<SubscriptionId, TimezoneHistory>> {
    use diesel::{ExpressionMethods, JoinOnDsl, QueryDsl};
    use diesel_models::errors::IntoDbResult;
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::{customer, subscription};
    let rows: Vec<(SubscriptionId, Timezone, Option<serde_json::Value>)> = subscription::table
        .inner_join(customer::table.on(customer::id.eq(subscription::customer_id)))
        .filter(subscription::tenant_id.eq(tenant_id))
        .filter(subscription::id.eq_any(subscription_ids.to_vec()))
        .select((
            subscription::id,
            customer::timezone,
            customer::timezone_history,
        ))
        .load(conn)
        .await
        .into_db_result()
        .map_err(Into::<Report<StoreError>>::into)?;
    rows.into_iter()
        .map(|(id, latest, earlier)| {
            Ok((
                id,
                diesel_models::customers::stored_history(latest, earlier)?,
            ))
        })
        .collect()
}

/// The day of `calendar` whose rows price what happened before `at`: the day before when `at` is
/// that day's start.
fn in_force_before(
    timezone_history: &TimezoneHistory,
    at: chrono::DateTime<chrono::Utc>,
) -> NaiveDate {
    let day = timezone_history.day_of(at);
    if at == timezone_history.start_of(day) {
        day.pred_opt().unwrap_or(day)
    } else {
        day
    }
}

#[cfg(test)]
mod in_force_tests {
    use super::in_force_before;
    use chrono::{NaiveDate, TimeZone, Utc};
    use common_domain::timezone::Timezone;

    #[test]
    fn a_month_closed_at_midnight_is_priced_on_its_last_day() {
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        let midnight = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        assert_eq!(
            in_force_before(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                midnight
            ),
            day(11, 30)
        );
        let later = Utc.with_ymd_and_hms(2026, 12, 1, 9, 30, 0).unwrap();
        assert_eq!(
            in_force_before(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                later
            ),
            day(12, 1),
            "live: today"
        );
        let istanbul: Timezone = "Europe/Istanbul".parse().unwrap();
        let local_midnight = Utc.with_ymd_and_hms(2026, 11, 30, 21, 0, 0).unwrap();
        assert_eq!(
            in_force_before(
                &common_domain::timezone_history::TimezoneHistory::from(istanbul),
                local_midnight
            ),
            day(11, 30)
        );
    }
}
