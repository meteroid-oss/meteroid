use crate::Store;
use crate::adapters::payment::initialize_payment_connector;
use crate::repositories::connectors::ConnectorsInterface;
use crate::repositories::customer_connection::CustomerConnectionInterface;
use crate::services::orchestration::payment_transaction_failed::rearm_refreshed_card_retries;
use common_domain::actor::Actor;
use common_domain::ids::{
    ConnectorId, CustomerConnectionId, CustomerId, CustomerPaymentMethodId, SubscriptionId,
    TenantId,
};
use diesel_models::connectors::ConnectorRow;
use diesel_models::customer_payment_methods::{
    CustomerPaymentMethodRow, CustomerPaymentMethodRowNew,
};
use diesel_models::customers::CustomerRow;
use diesel_models::enums::PaymentMethodTypeEnum as DieselPaymentMethodTypeEnum;
use diesel_models::enums::{DeclineKindEnum, PaymentStatusEnum};
use diesel_models::payments::PaymentTransactionRow;
use diesel_models::query::credit_inputs;
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::ResultExt;
use meteroid_domain::StoreResult;
use meteroid_domain::customer_payment_methods::{CustomerPaymentMethod, card_expired};
use meteroid_domain::errors::StoreError;
use meteroid_domain::subscriptions::PaymentMethodsConfig;
use meteroid_domain::{CustomerPaymentMethodNew, ResolvedPaymentMethod};
use scoped_futures::ScopedFutureExt;

#[async_trait::async_trait]
pub trait CustomerPaymentMethodsInterface {
    async fn list_payment_methods_by_connection(
        &self,
        tenant_id: &TenantId,
        connection_id: &CustomerConnectionId,
    ) -> StoreResult<Vec<CustomerPaymentMethod>>;

    /// The customer's live methods: an archived one can no longer be charged.
    async fn list_payment_methods_by_customer(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
    ) -> StoreResult<Vec<CustomerPaymentMethod>>;

    async fn get_payment_method_by_id(
        &self,
        tenant_id: &TenantId,
        id: &CustomerPaymentMethodId,
    ) -> StoreResult<CustomerPaymentMethod>;

    /// Inserts, or merges into the existing row for the same instrument (same provider id, or same
    /// active fingerprint under a new provider id).
    async fn upsert_payment_method(
        &self,
        method: CustomerPaymentMethodNew,
    ) -> StoreResult<CustomerPaymentMethod>;

    async fn insert_payment_method_if_not_exist(
        &self,
        method: CustomerPaymentMethodNew,
    ) -> StoreResult<CustomerPaymentMethod>;

    async fn resolve_payment_method_for_subscription(
        &self,
        tenant_id: TenantId,
        id: SubscriptionId,
    ) -> StoreResult<ResolvedPaymentMethod>;

    /// Refresh stored card brand/last4/expiry from a `payment_method.updated`
    /// webhook, keyed by the provider's payment-method id.
    async fn update_payment_method_card_details(
        &self,
        tenant_id: TenantId,
        external_payment_method_id: &str,
        card_brand: Option<String>,
        card_last4: Option<String>,
        card_exp_month: Option<i32>,
        card_exp_year: Option<i32>,
    ) -> StoreResult<()>;

    /// The provider revoked a method (mandate cancelled/expired/failed): archive the local row
    /// and repoint a customer default on it, atomically and idempotently. Returns the method's
    /// id, or None if unknown locally.
    async fn detach_payment_method_by_external_id(
        &self,
        tenant_id: TenantId,
        external_payment_method_id: &str,
    ) -> StoreResult<Option<CustomerPaymentMethodId>>;

    /// Detaches the method at its provider, then archives it and repoints the customer's default
    /// on it. `guarded` refuses to leave an automatically charged live subscription with nothing
    /// to charge, as the customer portal does. Removing a removed method is a no-op.
    async fn remove_payment_method(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        customer_id: CustomerId,
        id: CustomerPaymentMethodId,
        guarded: bool,
    ) -> StoreResult<()>;
}

#[async_trait::async_trait]
impl CustomerPaymentMethodsInterface for Store {
    async fn list_payment_methods_by_connection(
        &self,
        tenant_id: &TenantId,
        connection_id: &CustomerConnectionId,
    ) -> StoreResult<Vec<CustomerPaymentMethod>> {
        let mut conn = self.get_conn().await?;

        let customer_payment_methods =
            CustomerPaymentMethodRow::list_by_connection_id(&mut conn, tenant_id, connection_id)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?
                .into_iter()
                .map(Into::into)
                .collect();

        Ok(customer_payment_methods)
    }

    async fn list_payment_methods_by_customer(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
    ) -> StoreResult<Vec<CustomerPaymentMethod>> {
        let mut conn = self.get_conn().await?;

        let customer_payment_methods =
            CustomerPaymentMethodRow::list_by_customer_id(&mut conn, tenant_id, customer_id)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?
                .into_iter()
                .filter(|method| method.archived_at.is_none())
                .map(Into::into)
                .collect();

        Ok(customer_payment_methods)
    }

    async fn get_payment_method_by_id(
        &self,
        tenant_id: &TenantId,
        id: &CustomerPaymentMethodId,
    ) -> StoreResult<CustomerPaymentMethod> {
        let mut conn = self.get_conn().await?;

        let customer_payment_method = CustomerPaymentMethodRow::get_by_id(&mut conn, tenant_id, id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?
            .into();

        Ok(customer_payment_method)
    }

    async fn upsert_payment_method(
        &self,
        method: CustomerPaymentMethodNew,
    ) -> StoreResult<CustomerPaymentMethod> {
        self.transaction(|conn| {
            async move {
                let saved_for_payment = method.saved_for_payment;
                self.persist_payment_method(conn, method.into(), true, saved_for_payment)
                    .await
            }
            .scope_boxed()
        })
        .await
    }

    async fn insert_payment_method_if_not_exist(
        &self,
        method: CustomerPaymentMethodNew,
    ) -> StoreResult<CustomerPaymentMethod> {
        self.transaction(|conn| {
            async move {
                let saved_for_payment = method.saved_for_payment;
                self.persist_payment_method(conn, method.into(), false, saved_for_payment)
                    .await
            }
            .scope_boxed()
        })
        .await
    }

    async fn update_payment_method_card_details(
        &self,
        tenant_id: TenantId,
        external_payment_method_id: &str,
        card_brand: Option<String>,
        card_last4: Option<String>,
        card_exp_month: Option<i32>,
        card_exp_year: Option<i32>,
    ) -> StoreResult<()> {
        let external_id = external_payment_method_id.to_string();
        self.transaction(|conn| {
            async move {
                let Some(method) =
                    CustomerPaymentMethodRow::get_by_external_id(conn, &tenant_id, &external_id)
                        .await
                        .map_err(|err| StoreError::DatabaseError(err.error))?
                else {
                    log::warn!("payment_method.updated for unknown external id {external_id}");
                    return Ok(());
                };
                // Unchanged details are a no-op; a new number or expiry stamps `card_refreshed_at`.
                let card_changed = (
                    method.card_last4.as_deref(),
                    method.card_exp_month,
                    method.card_exp_year,
                ) != (card_last4.as_deref(), card_exp_month, card_exp_year);
                if !card_changed && method.card_brand == card_brand {
                    return Ok(());
                }
                CustomerPaymentMethodRow::update_card_details(
                    conn,
                    tenant_id,
                    &external_id,
                    card_brand,
                    card_last4,
                    card_exp_month,
                    card_exp_year,
                    card_changed,
                )
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?;
                if card_changed && method.archived_at.is_none() {
                    rearm_refreshed_card_retries(
                        self,
                        conn,
                        tenant_id,
                        method.customer_id,
                        method.id,
                    )
                    .await?;
                }
                Ok(())
            }
            .scope_boxed()
        })
        .await
    }

    async fn detach_payment_method_by_external_id(
        &self,
        tenant_id: TenantId,
        external_payment_method_id: &str,
    ) -> StoreResult<Option<CustomerPaymentMethodId>> {
        let external_id = external_payment_method_id.to_string();
        self.transaction(|conn| {
            async move {
                let Some(method) =
                    CustomerPaymentMethodRow::get_by_external_id(conn, &tenant_id, &external_id)
                        .await
                        .map_err(|err| StoreError::DatabaseError(err.error))?
                else {
                    return Ok(None);
                };
                let lock = CustomerRow::lock(conn, tenant_id, method.customer_id).await?;
                self.archive_and_repoint_tx(conn, &lock, &Actor::System, method.id)
                    .await?;
                Ok(Some(method.id))
            }
            .scope_boxed()
        })
        .await
    }

    async fn remove_payment_method(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        customer_id: CustomerId,
        id: CustomerPaymentMethodId,
        guarded: bool,
    ) -> StoreResult<()> {
        let method = self.get_payment_method_by_id(&tenant_id, &id).await?;
        if method.customer_id != customer_id {
            return Err(StoreError::ValueNotFound("payment method".to_string()).into());
        }
        if method.archived_at.is_some() {
            return Ok(());
        }
        if guarded {
            self.ensure_removable(tenant_id, customer_id, id).await?;
        }
        self.detach_at_provider(tenant_id, &method).await?;

        self.transaction(|conn| {
            let actor = &actor;
            async move {
                let lock = CustomerRow::lock(conn, tenant_id, customer_id).await?;
                self.archive_and_repoint_tx(conn, &lock, actor, id).await
            }
            .scope_boxed()
        })
        .await
    }

    async fn resolve_payment_method_for_subscription(
        &self,
        tenant_id: TenantId,
        id: SubscriptionId,
    ) -> StoreResult<ResolvedPaymentMethod> {
        let mut conn = self.get_conn().await?;
        self.resolve_payment_method_for_subscription_tx(&mut conn, tenant_id, id)
            .await
    }
}

impl Store {
    /// `resolve_payment_method_for_subscription` on the caller's connection, so a caller inside a
    /// transaction holds one pooled connection, not two.
    pub(crate) async fn resolve_payment_method_for_subscription_tx(
        &self,
        conn: &mut crate::store::PgConn,
        tenant_id: TenantId,
        id: SubscriptionId,
    ) -> StoreResult<ResolvedPaymentMethod> {
        let context =
            CustomerPaymentMethodRow::get_subscription_payment_context(conn, tenant_id, id)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?;

        let config: Option<PaymentMethodsConfig> = context
            .payment_methods_config
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| {
                StoreError::SerdeError(format!("Failed to parse payment_methods_config: {}", e), e)
            })?;

        let config = config.unwrap_or_else(PaymentMethodsConfig::online);

        match config {
            // External = NEVER auto-charge
            PaymentMethodsConfig::External => Ok(ResolvedPaymentMethod::NotConfigured),

            PaymentMethodsConfig::BankTransfer { account_id } => {
                let bank_account_id = account_id.or(context.invoicing_entity_bank_account_id);
                match bank_account_id {
                    Some(id) => Ok(ResolvedPaymentMethod::BankTransfer(id)),
                    None => Ok(ResolvedPaymentMethod::NotConfigured),
                }
            }

            PaymentMethodsConfig::Online {
                config: online_config,
            } => {
                self.resolve_online_payment_method(
                    conn,
                    &tenant_id,
                    &context.customer_id,
                    context.current_payment_method_id,
                    context.card_provider_id,
                    context.direct_debit_provider_id,
                    online_config.as_ref(),
                    None,
                )
                .await
            }
        }
    }
}

impl Store {
    /// Whether a subscription charged automatically online, through a provider its invoicing entity
    /// routes, resolves no payment method, in the caller's transaction (R-179). One paid by invoice
    /// (bank transfer, external, no online provider) lacks none.
    pub(crate) async fn lacks_payment_method_tx(
        &self,
        conn: &mut crate::store::PgConn,
        tenant_id: TenantId,
        id: SubscriptionId,
        charge_automatically: bool,
    ) -> StoreResult<bool> {
        self.lacks_payment_method_without_tx(conn, tenant_id, id, charge_automatically, None)
            .await
    }

    /// As [`Self::lacks_payment_method_tx`], as if `without` were already removed.
    async fn lacks_payment_method_without_tx(
        &self,
        conn: &mut crate::store::PgConn,
        tenant_id: TenantId,
        id: SubscriptionId,
        charge_automatically: bool,
        without: Option<CustomerPaymentMethodId>,
    ) -> StoreResult<bool> {
        if !charge_automatically {
            return Ok(false);
        }
        let context =
            CustomerPaymentMethodRow::get_subscription_payment_context(conn, tenant_id, id)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?;
        let config: Option<PaymentMethodsConfig> = context
            .payment_methods_config
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| {
                StoreError::SerdeError(format!("Failed to parse payment_methods_config: {}", e), e)
            })?;
        let PaymentMethodsConfig::Online {
            config: online_config,
        } = config.unwrap_or_else(PaymentMethodsConfig::online)
        else {
            return Ok(false);
        };
        let enabled = |method: Option<&meteroid_domain::subscriptions::OnlineMethodConfig>| {
            method.is_none_or(|m| m.enabled)
        };
        let routed: Vec<ConnectorId> = [
            context
                .card_provider_id
                .filter(|_| enabled(online_config.as_ref().and_then(|c| c.card.as_ref()))),
            context
                .direct_debit_provider_id
                .filter(|_| enabled(online_config.as_ref().and_then(|c| c.direct_debit.as_ref()))),
        ]
        .into_iter()
        .flatten()
        .collect();
        if routed.is_empty()
            || ConnectorRow::filter_active_ids(conn, tenant_id, &routed)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?
                .is_empty()
        {
            return Ok(false);
        }
        let resolved = self
            .resolve_online_payment_method(
                conn,
                &tenant_id,
                &context.customer_id,
                context.current_payment_method_id,
                context.card_provider_id,
                context.direct_debit_provider_id,
                online_config.as_ref(),
                without,
            )
            .await?;
        Ok(matches!(resolved, ResolvedPaymentMethod::NotConfigured))
    }

    /// The customer portal never leaves a live subscription it charges automatically with
    /// nothing to charge: the customer adds another method first.
    async fn ensure_removable(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        id: CustomerPaymentMethodId,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        let subscriptions =
            SubscriptionRow::find_active_by_customer(&mut conn, customer_id, tenant_id)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?;
        for subscription in subscriptions.iter().filter(|s| s.charge_automatically) {
            let lacks_after = self
                .lacks_payment_method_without_tx(
                    &mut conn,
                    tenant_id,
                    subscription.id,
                    true,
                    Some(id),
                )
                .await?;
            if lacks_after
                && !self
                    .lacks_payment_method_tx(&mut conn, tenant_id, subscription.id, true)
                    .await?
            {
                return Err(StoreError::FailedPrecondition(
                    "This payment method pays an active subscription: add another one before removing it"
                        .to_string(),
                )
                .into());
            }
        }
        Ok(())
    }

    /// A connector no longer active charges nothing: the method is only archived.
    async fn detach_at_provider(
        &self,
        tenant_id: TenantId,
        method: &CustomerPaymentMethod,
    ) -> StoreResult<()> {
        let connection = self
            .get_connection_by_id(&tenant_id, &method.connection_id)
            .await?;
        let connector = self
            .get_connector_with_data(connection.connector_id, tenant_id)
            .await?;
        if connector.status != meteroid_domain::enums::ConnectorStatusEnum::Active {
            log::info!(
                "Payment method {} removed without detaching it: connector {} is not active",
                method.id,
                connector.id
            );
            return Ok(());
        }
        initialize_payment_connector(&connector)
            .change_context(StoreError::PaymentProviderError)?
            .detach_payment_method(
                &method.external_payment_method_id,
                &connection.external_customer_id,
            )
            .await
            .change_context(StoreError::PaymentProviderError)
    }

    /// Soft-archives (payment transactions keep pointing at it) and, when it was the default,
    /// promotes the customer's newest usable method, or clears the default when none is left.
    async fn archive_and_repoint_tx(
        &self,
        conn: &mut crate::store::PgConn,
        lock: &diesel_models::lock::CustomerLock,
        actor: &Actor,
        id: CustomerPaymentMethodId,
    ) -> StoreResult<()> {
        let tenant_id = lock.tenant_id();
        CustomerPaymentMethodRow::archive(conn, &tenant_id, &id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;
        let customer = CustomerRow::find_by_id(conn, &lock.customer_id(), &tenant_id).await?;
        if customer.current_payment_method_id == Some(id) {
            let today = common_domain::timezone::Timezone::UTC.day_of(common_clock::now());
            let successor = CustomerPaymentMethodRow::list_promotable_by_customer(
                conn,
                tenant_id,
                lock.customer_id(),
            )
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?
            .into_iter()
            .find(|m| !card_expired(m.card_exp_month, m.card_exp_year, today));
            let updated = match successor {
                Some(successor) => {
                    CustomerRow::adopt_current_payment_method(conn, lock, successor.id, true)
                        .await
                        .map_err(|err| StoreError::DatabaseError(err.error))?
                }
                None => {
                    CustomerRow::clear_current_payment_method(conn, tenant_id, &id)
                        .await
                        .map_err(|err| StoreError::DatabaseError(err.error))?;
                    Some(CustomerRow::find_by_id(conn, &lock.customer_id(), &tenant_id).await?)
                }
            };
            if let Some(updated) = updated {
                let updated: meteroid_domain::Customer = updated.try_into()?;
                self.internal
                    .record_outbox_batch_tx(
                        conn,
                        tenant_id,
                        actor,
                        vec![
                            meteroid_domain::outbox_event::OutboxEvent::customer_updated(
                                updated.into(),
                            ),
                        ],
                    )
                    .await?;
            }
        }
        credit_inputs::bump_customer(conn, lock).await?;
        Ok(())
    }

    /// Merges a re-added instrument into its existing row: by provider id, else by active
    /// fingerprint (adopting the new provider id). Concurrent writers converge via ON CONFLICT.
    async fn persist_payment_method(
        &self,
        conn: &mut crate::store::PgConn,
        row: CustomerPaymentMethodRowNew,
        overwrite_existing: bool,
        saved_for_payment: bool,
    ) -> StoreResult<CustomerPaymentMethod> {
        // A top-up waits on a missing payment method: the customer's methods are a credit input.
        let lock = CustomerRow::lock(conn, row.tenant_id, row.customer_id).await?;
        let existing = CustomerPaymentMethodRow::get_by_external_id(
            conn,
            &row.tenant_id,
            &row.external_payment_method_id,
        )
        .await
        .map_err(|err| StoreError::DatabaseError(err.error))?
        .filter(|existing| existing.connection_id == row.connection_id);

        let saved = match existing {
            Some(existing) if !overwrite_existing => {
                // The provider's webhook can record a method before the portal reports it.
                self.mark_saved_for_payment(conn, &existing, saved_for_payment)
                    .await?;
                return Ok(existing.into());
            }
            Some(_) => row.upsert(conn).await,
            None if row.fingerprint.is_some() => row.upsert_by_fingerprint(conn).await,
            None => row.upsert(conn).await,
        }
        .map_err(|err| StoreError::DatabaseError(err.error))?;
        self.mark_saved_for_payment(conn, &saved, saved_for_payment)
            .await?;
        credit_inputs::bump_customer(conn, &lock).await?;

        Ok(saved.into())
    }

    async fn mark_saved_for_payment(
        &self,
        conn: &mut crate::store::PgConn,
        method: &CustomerPaymentMethodRow,
        saved_for_payment: bool,
    ) -> StoreResult<()> {
        if saved_for_payment {
            CustomerPaymentMethodRow::mark_saved_for_payment(conn, method.tenant_id, method.id)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?;
        }
        Ok(())
    }

    /// Prefers card over direct debit, and the customer's default method within each.
    async fn resolve_online_payment_method(
        &self,
        conn: &mut crate::store::PgConn,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        default_method_id: Option<CustomerPaymentMethodId>,
        card_provider_id: Option<ConnectorId>,
        direct_debit_provider_id: Option<ConnectorId>,
        online_config: Option<&meteroid_domain::subscriptions::OnlineMethodsConfig>,
        without: Option<CustomerPaymentMethodId>,
    ) -> StoreResult<ResolvedPaymentMethod> {
        let default_method_id = default_method_id.filter(|id| Some(*id) != without);
        let card_enabled = online_config
            .and_then(|c| c.card.as_ref())
            .map(|m| m.enabled)
            .unwrap_or(true);

        let direct_debit_enabled = online_config
            .and_then(|c| c.direct_debit.as_ref())
            .map(|m| m.enabled)
            .unwrap_or(true);

        // A routed connector that isn't active (disabled, deleted) collects nothing: resolve as
        // if the rail weren't routed, so billing leaves the invoice for manual payment.
        let routed: Vec<ConnectorId> = card_provider_id
            .into_iter()
            .chain(direct_debit_provider_id)
            .collect();
        let active = if routed.is_empty() {
            routed
        } else {
            ConnectorRow::filter_active_ids(conn, *tenant_id, &routed)
                .await
                .map_err(|err| StoreError::DatabaseError(err.error))?
        };
        let card_provider_id = card_provider_id.filter(|id| active.contains(id));
        let direct_debit_provider_id = direct_debit_provider_id.filter(|id| active.contains(id));

        let mut valid_provider_ids: Vec<ConnectorId> = Vec::new();

        if card_enabled && let Some(provider_id) = card_provider_id {
            valid_provider_ids.push(provider_id);
        }

        if direct_debit_enabled
            && let Some(provider_id) = direct_debit_provider_id
            && !valid_provider_ids.contains(&provider_id)
        {
            valid_provider_ids.push(provider_id);
        }

        if valid_provider_ids.is_empty() {
            return Ok(ResolvedPaymentMethod::NotConfigured);
        }

        let matching_methods =
            CustomerPaymentMethodRow::list_customer_payment_methods_by_providers(
                conn,
                tenant_id,
                customer_id,
                &valid_provider_ids,
            )
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;

        // Newest first. The default wins whatever its type; otherwise the newest card, then the
        // newest direct debit. An expired card is never picked.
        let today = common_domain::timezone::Timezone::UTC.day_of(common_clock::now());
        let usable: Vec<_> = matching_methods
            .iter()
            .filter(|method| Some(method.id) != without)
            .filter(|method| {
                let is_direct_debit = matches!(
                    method.payment_method_type,
                    DieselPaymentMethodTypeEnum::DirectDebitSepa
                        | DieselPaymentMethodTypeEnum::DirectDebitAch
                        | DieselPaymentMethodTypeEnum::DirectDebitBacs
                );
                if method.payment_method_type == DieselPaymentMethodTypeEnum::Card {
                    card_enabled
                        && card_provider_id == Some(method.connector_id)
                        && !card_expired(method.card_exp_month, method.card_exp_year, today)
                } else {
                    is_direct_debit
                        && direct_debit_enabled
                        && direct_debit_provider_id == Some(method.connector_id)
                }
            })
            .collect();

        let chosen = usable
            .iter()
            .find(|method| default_method_id == Some(method.id))
            .or_else(|| {
                usable
                    .iter()
                    .find(|method| method.payment_method_type == DieselPaymentMethodTypeEnum::Card)
            })
            .or_else(|| usable.first());

        match chosen {
            Some(method) => Ok(ResolvedPaymentMethod::CustomerPaymentMethod(method.id)),
            None => Ok(ResolvedPaymentMethod::NotConfigured),
        }
    }
}

/// A card the customer saved to pay with is not kept when that payment is declined, as a provider
/// keeps no card whose first payment failed. Only an on-session attempt decides, never a renewal.
pub(crate) async fn discard_card_declined_on_first_payment_tx(
    conn: &mut crate::store::PgConn,
    payment: &PaymentTransactionRow,
) -> StoreResult<bool> {
    let declined = matches!(
        payment.status,
        PaymentStatusEnum::Failed | PaymentStatusEnum::Cancelled
    ) && payment.decline_kind != Some(DeclineKindEnum::Unconfirmed);
    let on_session =
        payment.initiated_by_customer_id.is_some() || payment.checkout_session_id.is_some();
    match payment.payment_method_id {
        Some(method_id) if declined && on_session => {
            discard_card_declined_before_paying_tx(
                conn,
                payment.tenant_id,
                method_id,
                payment.created_at,
            )
            .await
        }
        _ => Ok(false),
    }
}

/// Archives the card if it was saved for a payment started at `payment_started_at` and never paid.
pub(crate) async fn discard_card_declined_before_paying_tx(
    conn: &mut crate::store::PgConn,
    tenant_id: TenantId,
    payment_method_id: CustomerPaymentMethodId,
    payment_started_at: chrono::DateTime<chrono::Utc>,
) -> StoreResult<bool> {
    let method = CustomerPaymentMethodRow::get_by_id(conn, &tenant_id, &payment_method_id)
        .await
        .map_err(|err| StoreError::DatabaseError(err.error))?;
    if method.archived_at.is_some() || method.saved_for_payment_at.is_none() {
        return Ok(false);
    }
    let Some(lock) = CustomerRow::lock_many(conn, tenant_id, &[method.customer_id])
        .await
        .map_err(|err| StoreError::DatabaseError(err.error))?
        .pop()
    else {
        return Ok(false);
    };
    let archived = CustomerPaymentMethodRow::archive_card_declined_before_paying(
        conn,
        tenant_id,
        payment_method_id,
        payment_started_at,
    )
    .await
    .map_err(|err| StoreError::DatabaseError(err.error))?;
    if archived {
        log::info!("Card {payment_method_id} was declined before it ever paid: not kept");
        CustomerRow::clear_current_payment_method(conn, tenant_id, &payment_method_id)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;
        credit_inputs::bump_customer(conn, &lock)
            .await
            .map_err(|err| StoreError::DatabaseError(err.error))?;
    }
    Ok(archived)
}
