use crate::pgmq::PgmqResult;
use crate::pgmq::error::PgmqError;
use crate::pgmq::outbox::{hubspot_from_outbox, native_or_outbox};
use crate::pgmq::processor::{HandleResult, PgmqHandler};
use cached::proc_macro::cached;
use common_domain::ids::{ConnectorId, CustomerId, TenantId};
use common_domain::pgmq::MessageId;
use common_logging::unwrapper::UnwrapLogger;
use error_stack::{Report, ResultExt};
use hubspot_client::associations::AssociationsApi;
use hubspot_client::client::HubspotClient;
use hubspot_client::companies::{CompaniesApi, CompanyActivation, CompanyAddress, NewCompany};
use hubspot_client::deals::{DealsApi, NewDeal};
use hubspot_client::model::CompanyId;
use hubspot_client::properties::{ObjectType, PropertiesApi, activation_company_properties};
use itertools::Itertools;
use meteroid_domain::ConnectorProviderEnum;
use meteroid_domain::connectors::{Connector, ConnectorConfig, HubspotPublicData};
use meteroid_domain::enums::QuoteStatusEnum;
use meteroid_domain::outbox_event::{CustomerEvent, SubscriptionEvent};
use meteroid_domain::pgmq::{
    HubspotSyncCustomerActivation, HubspotSyncCustomerDomain, HubspotSyncQuote,
    HubspotSyncRequestEvent, HubspotSyncSubscription, PgmqMessage,
};
use meteroid_oauth::model::{OAuthTokens, OauthProvider};
use meteroid_store::Store;
use meteroid_store::repositories::QuotesInterface;
use meteroid_store::repositories::connectors::ConnectorsInterface;
use meteroid_store::repositories::oauth::OauthInterface;
use meteroid_store::repositories::quote_signing::QuoteSigningInterface;
use meteroid_store::repositories::{CustomersInterface, SubscriptionInterface};
use moka::Expiry;
use moka::future::Cache;
use secrecy::SecretString;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(crate) struct HubspotSync {
    pub(crate) store: Arc<Store>,
    pub(crate) client: Arc<HubspotClient>,
    pub(crate) token_cache: Cache<ConnectorId, OAuthTokens>,
}

impl HubspotSync {
    pub(crate) fn new(store: Arc<Store>, client: Arc<HubspotClient>) -> Self {
        let token_cache = Cache::builder()
            .expire_after(OauthAccessTokenExpiry)
            .max_capacity(500)
            .build();

        Self {
            store,
            client,
            token_cache,
        }
    }

    async fn get_connected_tenants(
        &self,
        events: Vec<(HubspotSyncRequestEvent, MessageId)>,
    ) -> PgmqResult<(Vec<ConnectedTenant>, Vec<MessageId>)> {
        // One task per tenant, even when its messages are not contiguous in the batch.
        let by_tenant = events
            .into_iter()
            .into_group_map_by(|(evt, _)| evt.tenant_id());

        let mut tasks = vec![];

        for (tenant_id, events) in by_tenant {
            let store = self.store.clone();
            let cache = self.token_cache.clone();

            tasks.push((
                tenant_id,
                events,
                tokio::spawn(async move {
                    get_hubspot_connector(store.as_ref(), cache, tenant_id).await
                }),
            ));
        }

        let mut connected_tenants = vec![];

        // messages belonging to not connected tenants
        let mut orphan_msg_ids = vec![];

        for (tenant_id, events, task) in tasks {
            match task.await {
                Ok(Ok(Some(connector))) => {
                    connected_tenants.push(ConnectedTenant {
                        tenant_id,
                        connector,
                        events,
                    });
                }
                Ok(Ok(None)) => {
                    orphan_msg_ids.extend(events.into_iter().map(|(_, msg_id)| msg_id));
                    log::info!("No hubspot connector found for tenant {tenant_id}");
                }
                Ok(Err(e)) => {
                    log::warn!("Failed to get access token for tenant {tenant_id}: {e:?}");
                }
                Err(e) => {
                    log::warn!("Task failed: {e:?}");
                }
            }
        }

        Ok((connected_tenants, orphan_msg_ids))
    }

    #[tracing::instrument(skip_all, fields(tenant_id = %conn.tenant_id))]
    async fn sync_connected_tenant(&self, conn: ConnectedTenant) -> PgmqResult<Vec<MessageId>> {
        let mut custom_props_to_sync = vec![];
        let mut customer_domains_to_sync = vec![];
        let mut subscriptions_to_sync = vec![];
        let mut customer_outbox_to_sync = vec![];
        let mut subscription_outbox_to_sync = vec![];
        let mut quotes_to_sync = vec![];
        let mut activations_to_sync = vec![];
        let mut ignored_messages = vec![];

        for (evt, msg) in conn.events {
            match evt {
                HubspotSyncRequestEvent::CustomProperties(_) => {
                    custom_props_to_sync.push(msg);
                }
                HubspotSyncRequestEvent::CustomerDomain(data) => {
                    customer_domains_to_sync.push((data, msg));
                }
                HubspotSyncRequestEvent::Subscription(data) => {
                    subscriptions_to_sync.push((data, msg));
                }
                HubspotSyncRequestEvent::CustomerOutbox(data) => {
                    if conn.connector.data.auto_sync {
                        customer_outbox_to_sync.push((data, msg));
                    } else {
                        ignored_messages.push(msg);
                    }
                }
                HubspotSyncRequestEvent::SubscriptionOutbox(data) => {
                    if conn.connector.data.auto_sync {
                        subscription_outbox_to_sync.push((data, msg));
                    } else {
                        ignored_messages.push(msg);
                    }
                }
                // A quote is linked to a deal on purpose: it syncs whatever `auto_sync` says.
                HubspotSyncRequestEvent::Quote(data) => quotes_to_sync.push((data, msg)),
                HubspotSyncRequestEvent::CustomerActivation(data) => {
                    if conn.connector.data.auto_sync {
                        activations_to_sync.push((data, msg));
                    } else {
                        ignored_messages.push(msg);
                    }
                }
            }
        }

        let conn = conn.connector;

        let succeeded_props = self
            .sync_custom_props(&conn, custom_props_to_sync)
            .await
            .unwrap_to_default_warn(|e| format!("Failed to init properties: {e:?}"));
        let succeeded_domains = self
            .sync_customer_domains(&conn, customer_domains_to_sync)
            .await
            .unwrap_to_default_warn(|e| format!("Failed to sync customer domains: {e:?}"));
        let succeeded_subscriptions = self
            .sync_subscriptions(&conn, subscriptions_to_sync)
            .await
            .unwrap_to_default_warn(|e| format!("Failed to sync subscriptions: {e:?}"));
        let succeeded_cus_outbox = self
            .sync_customer_outbox(&conn, customer_outbox_to_sync)
            .await
            .unwrap_to_default_warn(|e| format!("Failed to sync customer outbox events: {e:?}"));
        let succeeded_sub_outbox = self
            .sync_subscription_outbox(&conn, subscription_outbox_to_sync)
            .await
            .unwrap_to_default_warn(|e| {
                format!("Failed to sync subscription outbox events: {e:?}")
            });

        let succeeded_quotes = self
            .sync_quotes(&conn, quotes_to_sync)
            .await
            .unwrap_to_default_warn(|e| format!("Failed to sync quotes: {e:?}"));
        let succeeded_activations = self
            .sync_activations(&conn, activations_to_sync)
            .await
            .unwrap_to_default_warn(|e| format!("Failed to sync activations: {e:?}"));

        Ok(succeeded_props
            .into_iter()
            .chain(succeeded_quotes)
            .chain(succeeded_activations)
            .chain(succeeded_domains)
            .chain(succeeded_subscriptions)
            .chain(succeeded_cus_outbox)
            .chain(succeeded_sub_outbox)
            .chain(ignored_messages)
            .collect_vec())
    }

    async fn sync_custom_props(
        &self,
        conn: &HubspotConnector,
        props: Vec<MessageId>,
    ) -> PgmqResult<Vec<MessageId>> {
        if props.is_empty() {
            return Ok(props);
        }

        self.client
            .create_meteroid_properties(&conn.access_token)
            .await
            .change_context(PgmqError::HandleMessages)?;

        Ok(props)
    }

    /// The activation properties are created first, for a portal connected before they existed;
    /// HubSpot refuses the ones it has, which is not a failure here.
    async fn sync_activations(
        &self,
        conn: &HubspotConnector,
        activations: Vec<(Box<HubspotSyncCustomerActivation>, MessageId)>,
    ) -> PgmqResult<Vec<MessageId>> {
        if activations.is_empty() {
            return Ok(Vec::new());
        }
        if let Err(e) = self
            .client
            .batch_create_properties(
                ObjectType::Companies,
                activation_company_properties(),
                &conn.access_token,
            )
            .await
        {
            log::debug!("HubSpot activation properties not created (likely present): {e:?}");
        }
        let msg_ids = activations.iter().map(|(_, id)| *id).collect_vec();
        let companies = activations
            .into_iter()
            .unique_by(|(a, _)| a.customer_id)
            .map(|(a, _)| CompanyActivation {
                customer_id: a.customer_id,
                name: a.name,
                status: a.status,
                stage: a.stage,
                activated_at: a.activated_at,
                first_paid_at: a.first_paid_at,
                stall_reason: a.stall_reason,
            })
            .collect_vec();
        self.client
            .upsert_company_activations(companies, &conn.access_token)
            .await
            .change_context(PgmqError::HandleMessages)?;
        Ok(msg_ids)
    }

    async fn sync_customer_domains(
        &self,
        conn: &HubspotConnector,
        domains: Vec<(Box<HubspotSyncCustomerDomain>, MessageId)>,
    ) -> PgmqResult<Vec<MessageId>> {
        if domains.is_empty() {
            return Ok(Vec::new());
        }

        let ids = domains
            .iter()
            .map(|(domain, _)| domain.id)
            .unique()
            .collect_vec();

        let customers = self
            .store
            .list_customers_by_ids_global(ids)
            .await
            .change_context(PgmqError::HandleMessages)?;

        let customer_events = customers
            .into_iter()
            .flat_map(|customer| {
                let cus_id = customer.id;
                let event: CustomerEvent = customer.into();
                domains.iter().filter_map(move |(domain, msg_id)| {
                    if domain.id == cus_id {
                        Some((Box::new(event.clone()), *msg_id))
                    } else {
                        None
                    }
                })
            })
            .collect_vec();

        let succeeded = self.sync_customer_outbox(conn, customer_events).await?;

        let customer_ids = succeeded
            .iter()
            .filter_map(|msg_id| {
                domains.iter().find_map(|(domain, dmsg_id)| {
                    if msg_id == dmsg_id {
                        Some(domain.id)
                    } else {
                        None
                    }
                })
            })
            .collect_vec();

        // enqueue subscriptions for the customers
        self.store
            .sync_customer_subscriptions_to_hubspot(conn.tenant_id, customer_ids)
            .await
            .change_context(PgmqError::HandleMessages)?;

        Ok(succeeded)
    }

    async fn sync_subscriptions(
        &self,
        conn: &HubspotConnector,
        subscriptions: Vec<(Box<HubspotSyncSubscription>, MessageId)>,
    ) -> PgmqResult<Vec<MessageId>> {
        if subscriptions.is_empty() {
            return Ok(Vec::new());
        }

        let ids = subscriptions
            .iter()
            .map(|(sub, _)| sub.id)
            .unique()
            .collect_vec();

        let subs = self
            .store
            .list_subscription_by_ids_global(ids)
            .await
            .change_context(PgmqError::HandleMessages)?;

        let sub_events = subs
            .into_iter()
            .flat_map(|sub| {
                let sub_id = sub.id;
                let event: SubscriptionEvent = sub.into();
                subscriptions.iter().filter_map(move |(sub_msg, msg_id)| {
                    if sub_msg.id == sub_id {
                        Some((Box::new(event.clone()), *msg_id))
                    } else {
                        None
                    }
                })
            })
            .collect_vec();

        self.sync_subscription_outbox(conn, sub_events).await
    }

    async fn sync_customer_outbox(
        &self,
        conn: &HubspotConnector,
        outboxes: Vec<(Box<CustomerEvent>, MessageId)>,
    ) -> PgmqResult<Vec<MessageId>> {
        if outboxes.is_empty() {
            return Ok(Vec::new());
        }

        let new_companies = outboxes
            .iter()
            .map(|(ce, _)| NewCompany {
                customer_id: ce.customer_id,
                name: ce.name.clone(),
                billing_email: ce.billing_email.clone(),
                billing_address: ce.billing_address.clone().map(|a| CompanyAddress {
                    line1: a.line1,
                    line2: a.line2,
                    country: a.country,
                    city: a.city,
                    state: a.state,
                    zip_code: a.zip_code,
                }),
            })
            .collect_vec();

        let response = self
            .client
            .upsert_companies(new_companies, &conn.access_token)
            .await
            .change_context(PgmqError::HandleMessages)?;

        let mut succeeded_msgs = vec![];

        for (customer, msg_id) in &outboxes {
            if let Some(company_id) = response.get_company_id(customer.customer_id) {
                let state_res = self
                    .store
                    .patch_customer_conn_meta(
                        conn.tenant_id,
                        customer.customer_id,
                        conn.id,
                        ConnectorProviderEnum::Hubspot,
                        company_id.0.as_str(),
                        conn.data.external_company_id.as_str(),
                    )
                    .await;

                if let Err(e) = state_res {
                    log::warn!(
                        "Failed to update customer {} hubspot connection metadata in DB: {:?}",
                        customer.customer_id,
                        e
                    );
                } else {
                    log::info!(
                        "Customer {} synced to hubspot company [id={}]",
                        customer.customer_id,
                        company_id.0
                    );
                    succeeded_msgs.push(*msg_id);
                }
            }
        }

        Ok(succeeded_msgs)
    }

    async fn sync_subscription_outbox(
        &self,
        conn: &HubspotConnector,
        outboxes: Vec<(Box<SubscriptionEvent>, MessageId)>,
    ) -> PgmqResult<Vec<MessageId>> {
        if outboxes.is_empty() {
            return Ok(Vec::new());
        }

        let customer_ids = outboxes
            .iter()
            .map(|(event, _)| event.customer_id)
            .unique()
            .collect_vec();

        let customers = self
            .store
            .list_customers_by_ids_global(customer_ids)
            .await
            .change_context(PgmqError::HandleMessages)?;

        let get_customer_external_id = |customer_id: CustomerId| -> Option<CompanyId> {
            customers
                .iter()
                .find(|customer| customer.id == customer_id)
                .and_then(|customer| {
                    customer
                        .conn_meta
                        .as_ref()
                        .and_then(|meta| meta.hubspot.as_ref())
                        .and_then(|hubspot| hubspot.first())
                        .map(|meta| CompanyId(meta.external_id.clone()))
                })
        };

        // The deal a quote was linked to becomes the subscription's, instead of a second deal.
        let linked = self
            .store
            .list_quote_deal_links(outboxes.iter().map(|(e, _)| e.subscription_id).collect())
            .await
            .change_context(PgmqError::HandleMessages)?;
        for (subscription_id, deal_id) in linked {
            if let Err(e) = self
                .client
                .update_deal(
                    &deal_id,
                    serde_json::json!({ "meteroid_subscription_id": subscription_id.to_string() }),
                    &conn.access_token,
                )
                .await
            {
                log::warn!(
                    "Failed to link deal {deal_id} to subscription {subscription_id}: {e:?}"
                );
            }
        }

        let new_deals = outboxes
            .iter()
            .filter_map(|(event, msg_id)| {
                get_customer_external_id(event.customer_id).map(|ext_id| {
                    (
                        NewDeal {
                            subscription_id: event.subscription_id,
                            customer_id: event.customer_id,
                            customer_name: event.customer_name.clone(),
                            plan_name: event.plan_name.clone(),
                            subscription_start_date: event.start_date,
                            subscription_end_date: event.end_date,
                            subscription_currency: event.currency.clone(),
                            subscription_mrr_cents: event.mrr_cents,
                            subscription_status: event.status.as_screaming_snake_case(),
                        },
                        ext_id,
                        *msg_id,
                    )
                })
            })
            .collect_vec();

        let upsert_response = self
            .client
            .upsert_deals(
                new_deals.into_iter().map(|x| x.0).collect_vec(),
                &conn.access_token,
            )
            .await
            .change_context(PgmqError::HandleMessages)?;

        let mut succeeded_msg_ids = vec![];
        let mut succeeded_hs_ids = vec![];

        for (subscription, msg_id) in &outboxes {
            let hs_ids = upsert_response
                .get_deal_id(subscription.subscription_id)
                .zip(get_customer_external_id(subscription.customer_id));

            if let Some((deal_id, company_id)) = hs_ids {
                let state_res = self
                    .store
                    .patch_subscription_conn_meta(
                        subscription.subscription_id,
                        conn.id,
                        ConnectorProviderEnum::Hubspot,
                        deal_id.0.as_str(),
                        conn.data.external_company_id.as_str(),
                    )
                    .await;

                if let Err(e) = state_res {
                    log::warn!(
                        "Failed to update subscription {} hubspot connection metadata in DB: {:?}",
                        subscription.subscription_id,
                        e
                    );
                } else {
                    log::info!(
                        "Subscription {} synced to hubspot deal [id={}]",
                        subscription.subscription_id,
                        deal_id.0
                    );
                    succeeded_msg_ids.push(*msg_id);
                    succeeded_hs_ids.push((deal_id, company_id));
                }
            }
        }

        if !succeeded_hs_ids.is_empty() {
            self.client
                .associate_deals_to_companies(succeeded_hs_ids, &conn.access_token)
                .await
                .change_context(PgmqError::HandleMessages)?;
        }

        Ok(succeeded_msg_ids)
    }
}

#[async_trait::async_trait]
impl PgmqHandler for HubspotSync {
    async fn handle(&self, msgs: &[PgmqMessage]) -> PgmqResult<HandleResult> {
        let decoded = native_or_outbox(msgs, hubspot_from_outbox);
        let events = decoded
            .events
            .into_iter()
            .map(|(id, evt)| (evt, id))
            .collect();
        let (connected_tenants, orphan_msg_ids) = self.get_connected_tenants(events).await?;

        // messages that are not connected to any tenant should be marked as success
        let mut result = HandleResult {
            succeeded: orphan_msg_ids,
            failed: decoded.failed,
        };

        let tasks = connected_tenants
            .into_iter()
            .map(|connected| {
                let tenant_id = connected.tenant_id;
                let msg_ids = connected.events.iter().map(|(_, id)| *id).collect_vec();
                let task = tokio::spawn({
                    let value = self.clone();
                    async move { value.sync_connected_tenant(connected).await }
                });
                (tenant_id, msg_ids, task)
            })
            .collect_vec();

        for (tenant_id, msg_ids, task) in tasks {
            match task.await {
                Ok(Ok(ids)) => {
                    result.succeeded.extend(ids);
                }
                Ok(Err(e)) => {
                    tracing::warn!(tenant_id = %tenant_id, "Failed to sync connected tenant: {e:?}");
                    result
                        .failed
                        .extend(msg_ids.into_iter().map(|id| HandleResult::fail(id, &e)));
                }
                Err(e) => {
                    tracing::warn!(tenant_id = %tenant_id, "Sync task failed: {e:?}");
                    result
                        .failed
                        .extend(msg_ids.into_iter().map(|id| HandleResult::fail(id, &e)));
                }
            }
        }

        Ok(result)
    }
}

#[allow(dead_code)]
struct ConnectedTenant {
    tenant_id: TenantId,
    connector: HubspotConnector,
    events: Vec<(HubspotSyncRequestEvent, MessageId)>,
}

async fn get_hubspot_connector(
    store: &Store,
    cache: Cache<ConnectorId, OAuthTokens>,
    tenant_id: TenantId,
) -> PgmqResult<Option<HubspotConnector>> {
    let connector = get_connector_cached(store, tenant_id).await?;

    if let Some(connector) = connector {
        if let ConnectorConfig::Hubspot {
            data: Some(public_data),
            sensitive: Some(data),
        } = &connector.config
        {
            let refresh_token = SecretString::from(data.refresh_token.clone());

            let tokens = cache
                .try_get_with(
                    connector.id,
                    store.oauth_exchange_refresh_token(OauthProvider::Hubspot, refresh_token),
                )
                .await
                .map_err(|x| {
                    if let Some(e) = Arc::into_inner(x) {
                        e.change_context(PgmqError::HandleMessages)
                    } else {
                        Report::new(PgmqError::HandleMessages)
                    }
                })?;

            return Ok(Some(HubspotConnector {
                id: connector.id,
                tenant_id: connector.tenant_id,
                data: public_data.clone(),
                access_token: tokens.access_token,
            }));
        }
        log::warn!("Misconfigured hubspot connector {}", connector.id);
    } else {
        log::info!("No hubspot connector found for tenant {tenant_id}");
    }

    Ok(None)
}

#[cached(
    result = true,
    size = 100,
    time = 60,
    key = "TenantId",
    convert = r#"{ tenant_id }"#,
    sync_writes = "default"
)]
pub(crate) async fn get_connector_cached(
    store: &Store,
    tenant_id: TenantId,
) -> PgmqResult<Option<Connector>> {
    store
        .get_hubspot_connector(tenant_id)
        .await
        .change_context(PgmqError::HandleMessages)
}

impl HubspotSync {
    async fn sync_quotes(
        &self,
        conn: &HubspotConnector,
        quotes: Vec<(Box<HubspotSyncQuote>, MessageId)>,
    ) -> PgmqResult<Vec<MessageId>> {
        let mut succeeded = vec![];
        for (event, msg_id) in quotes {
            let quote = self
                .store
                .get_quote_by_id(event.tenant_id, event.id)
                .await
                .change_context(PgmqError::HandleMessages)?;
            let Some(deal_id) = quote.hubspot_deal_id.clone() else {
                succeeded.push(msg_id);
                continue;
            };

            let mut properties = serde_json::json!({
                "meteroid_quote_id": quote.id.to_string(),
                "meteroid_quote_number": quote.quote_number,
                "meteroid_quote_status": format!("{:?}", quote.status).to_uppercase(),
                "meteroid_quote_revision": quote.revision,
                "meteroid_customer_id": quote.customer_id.to_string(),
            });
            // Stage ids are per pipeline: only the default pipeline's are known.
            let stage = match quote.status {
                QuoteStatusEnum::Accepted => Some("closedwon"),
                QuoteStatusEnum::Declined => Some("closedlost"),
                _ => None,
            };
            if let Some(stage) = stage
                && self
                    .client
                    .get_deal_pipeline(&deal_id, &conn.access_token)
                    .await
                    .ok()
                    .flatten()
                    .as_deref()
                    == Some("default")
            {
                properties["dealstage"] = stage.into();
            }

            let mut result = self
                .client
                .update_deal(&deal_id, properties.clone(), &conn.access_token)
                .await;
            if let Err(hubspot_client::error::HubspotError::ClientError { error, .. }) = &result
                && error.contains("PROPERTY_DOESNT_EXIST")
            {
                // Connected before the quote properties existed.
                let _ = self
                    .client
                    .create_meteroid_properties(&conn.access_token)
                    .await;
                result = self
                    .client
                    .update_deal(&deal_id, properties, &conn.access_token)
                    .await;
            }
            match result {
                Ok(()) => succeeded.push(msg_id),
                Err(e) => log::warn!("Failed to sync quote {} to deal {deal_id}: {e:?}", quote.id),
            }
        }
        Ok(succeeded)
    }
}

#[derive(Clone)]
struct HubspotConnector {
    id: ConnectorId,
    tenant_id: TenantId,
    data: HubspotPublicData,
    access_token: SecretString,
}

struct OauthAccessTokenExpiry;

impl Expiry<ConnectorId, OAuthTokens> for OauthAccessTokenExpiry {
    fn expire_after_create(
        &self,
        _key: &ConnectorId,
        value: &OAuthTokens,
        _created_at: Instant,
    ) -> Option<Duration> {
        value
            .expires_in
            .or(Some(Duration::from_secs(86400))) // 1 day by default
            .map(|x| x - Duration::from_secs(60)) // expire 1 minute earlier
    }
}
