//! Webhook payloads in API v2's model (ADR-0013 §15), sent to an endpoint whose `api_version` is
//! `V2_WEBHOOK_PAYLOADS` or later: the envelope `{id, type, created_at, api_version, data}`.
//!
//! An event about a resource carries the resource as its v2 GET reads it, rendered by the GET's own
//! renderers ([`data`]): one deleted before the event is fanned out (always the draft of
//! `invoice.deleted`) is named by its `id` alone. A notification (a payment's outcome, credit
//! moving, a balance crossing a threshold, an alert) carries what it observed, in v2's conventions
//! (references, snake_case enums, amounts in minor units), beside the resources it is about as
//! their GETs read them: a wallet's notice its `Wallet`, credit moving its `LedgerEntry` and
//! `CustomerCreditGrant` too, a checkout kept as credit its `CheckoutSession`, a payment's outcome
//! its `InvoicePayment`, a retention notice its `Subscription`, a quote's event the quote's
//! number, status, totals and properties. A cancel flow's session, which v2 does not read, is
//! named by its id.
//!
//! The worker renders `data` once per event when it fans the event out, and each version's
//! envelope once ([`envelope`]); what it stores is what every delivery and retry sends.
use crate::v2::Reader;
use crate::v2::checkout_sessions::CheckoutSession;
use crate::v2::customers::credits::{CustomerCreditGrant, GrantSource, LedgerEntry, Wallet};
use crate::v2::entitlements::model::{LevelKind, LevelResource};
use crate::v2::invoices::model::InvoicePayment;
use crate::v2::offers::{GrantSourceType, OfferRef, offer_ref, unread_offer_ref};
use crate::v2::price_changes::PriceChange;
use crate::v2::problem::{Problem, ProblemCode};
use crate::v2::refs::{
    CouponRef, CreditNoteRef, CreditUnitRef, CustomerRef, FeatureRef, InvoiceRef, PlanRef,
    ReferenceIds, Refs, ResourceRef, SubscriptionRef,
};
use crate::v2::subscriptions::model::{Money, Subscription};
use crate::webhooks::out_model::{
    CreditGrantLapseReason, WebhookOutActor, WebhookOutActorType,
    WebhookOutAutoTopUpCapReachedEventData, WebhookOutAutoTopUpConsentChangedEventData,
    WebhookOutAutoTopUpEventData, WebhookOutCreditGrantExpiredEventData,
    WebhookOutEntitlementAlertEventData, WebhookOutEntitlementAlertLevel, WebhookOutEventTypeEnum,
    WebhookOutInvoiceFinalizeFailedEventData, WebhookOutSpendLimitAlertEventData,
    WebhookOutTooManyGroupsEventData, WebhookOutWalletBalanceLowEventData,
    WebhookOutWalletCreditRecoveredEventData, WebhookOutWalletCreditUnrecoveredEventData,
    WebhookOutWalletDebitedEventData, WebhookOutWalletFundedEventData,
    WebhookOutWalletRecoveredEventData,
};
use chrono::NaiveDate;
use common_domain::ids::{
    AlertId, CreditGrantId, CustomerId, InvoiceId, LedgerEntryId, OfferGrantId, OfferId,
    PaymentTransactionId, QuoteId, RetentionSessionId, SpendLimitId, SqlQueryId, SqlQueryRunId,
    SqlQueryScheduleId, SubscriptionId, TenantId,
};
use http::StatusCode;
use meteroid_app::rest::denomination::{Denomination, Denominations};
use meteroid_domain::outbox_event::{OutboxEvent, PaymentTransactionEvent};
use meteroid_domain::workflow_events::WorkflowRunTransition;
use meteroid_domain::{renewals, retention_events, usage_alert_events};
use meteroid_rest_common::datetime::ApiDateTime;
use meteroid_store::repositories::CreditNoteInterface;
use meteroid_store::repositories::CustomerCreditWalletsInterface;
use meteroid_store::repositories::PlansInterface;
use meteroid_store::repositories::add_ons::AddOnInterface;
use meteroid_store::repositories::billable_metrics::BillableMetricInterface;
use meteroid_store::repositories::coupons::CouponInterfaceAuto;
use meteroid_store::repositories::customers::CustomersInterfaceAuto;
use meteroid_store::repositories::payment_transactions::PaymentTransactionInterface;
use meteroid_store::repositories::products::ProductInterface;
use meteroid_store::{Services, Store};
use serde::Serialize;
use serde_json::{Value, json};
use utoipa::{OpenApi, ToSchema};

/// What the webhook worker renders `data` with: the store and its services, as a request's
/// `AppState` holds them.
pub struct Renderer {
    pub store: Store,
    pub services: Services,
}

impl Reader for Renderer {
    fn store(&self) -> &Store {
        &self.store
    }

    fn services(&self) -> &Services {
        &self.services
    }
}

pub use meteroid_rest_common::api_versions::webhook_envelope as envelope;

/// What a v2 read refusing for good answers in place of the resource: one gone (deleted since
/// the event) is named by its id.
fn resource_or_id<T: Serialize>(
    read: Result<T, Problem>,
    id: impl ToString,
) -> Result<Value, Problem> {
    match read {
        Ok(resource) => to_value(&resource),
        Err(problem) if problem.status == StatusCode::NOT_FOUND.as_u16() => {
            Ok(json!({ "id": id.to_string() }))
        }
        Err(problem) => Err(problem),
    }
}

fn to_value<T: Serialize>(value: &T) -> Result<Value, Problem> {
    serde_json::to_value(value).map_err(|error| {
        Problem::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ProblemCode::InternalError,
            format!("a webhook payload does not serialize: {error}"),
        )
    })
}

/// The `data` of the v2 payload of `event`, an event that has a webhook. The resource is read when
/// the event is fanned out; a refusal that is not the resource being gone is the caller's to retry.
pub async fn data(reader: &impl Reader, event: &OutboxEvent) -> Result<Value, Problem> {
    let store = reader.store();
    let tenant_id = event.tenant_id();
    match event {
        OutboxEvent::CustomerCreated(e) | OutboxEvent::CustomerUpdated(e) => resource_or_id(
            crate::v2::customers::read::render(reader, tenant_id, e.customer_id).await,
            e.customer_id,
        ),
        OutboxEvent::SubscriptionCreated(e)
        | OutboxEvent::SubscriptionUpdated(e)
        | OutboxEvent::SubscriptionCancelled(e)
        | OutboxEvent::SubscriptionEnded(e) => {
            subscription(reader, tenant_id, e.subscription_id).await
        }
        OutboxEvent::InvoiceCreated(e)
        | OutboxEvent::InvoiceFinalized(e)
        | OutboxEvent::InvoicePaid(e)
        | OutboxEvent::InvoiceVoided(e)
        | OutboxEvent::InvoiceClosed(e)
        | OutboxEvent::InvoiceMarkedUncollectible(e)
        | OutboxEvent::InvoiceConsolidated(e) => resource_or_id(
            crate::v2::invoices::read::invoice(reader, tenant_id, e.invoice_id).await,
            e.invoice_id,
        ),
        OutboxEvent::InvoiceAccountingPdfGenerated(e) => resource_or_id(
            crate::v2::invoices::read::invoice(reader, tenant_id, e.invoice_id).await,
            e.invoice_id,
        ),
        OutboxEvent::InvoiceDeleted(e) => to_value(&DeletedInvoice { id: e.invoice_id }),
        OutboxEvent::CreditNoteCreated(e)
        | OutboxEvent::CreditNoteFinalized(e)
        | OutboxEvent::CreditNoteVoided(e) => {
            let read = match store
                .get_credit_note_by_id(tenant_id, e.credit_note_id)
                .await
            {
                Ok(note) => crate::v2::credit_notes::detailed(reader, tenant_id, &note).await,
                Err(error) => Err(error.into()),
            };
            resource_or_id(read, e.credit_note_id)
        }
        OutboxEvent::PlanCreated(e)
        | OutboxEvent::PlanPublished(e)
        | OutboxEvent::PlanArchived(e) => {
            // The version the event is about, as `GET /plans/{id}?version=` reads it; the plan
            // without it when v2 cannot express that version, as its subscriptions fall back too.
            let version = e.version.to_string();
            let read =
                match crate::v2::plans::full_plan(reader, tenant_id, e.plan_id, Some(&version))
                    .await
                {
                    Ok(plan) => {
                        match crate::v2::plans::render_plan(reader, tenant_id, &plan, true).await {
                            Err(problem) if problem.code == ProblemCode::NotExpressible => {
                                crate::v2::plans::render_plan(reader, tenant_id, &plan, false).await
                            }
                            rendered => rendered,
                        }
                    }
                    Err(problem) => Err(problem),
                };
            resource_or_id(read, e.plan_id)
        }
        OutboxEvent::ProductCreated(e)
        | OutboxEvent::ProductUpdated(e)
        | OutboxEvent::ProductArchived(e) => {
            let read = match store.find_product_by_id(e.product_id, tenant_id).await {
                Ok(product) => {
                    let families =
                        crate::v2::product_families::family_codes(reader, tenant_id).await?;
                    let mut entitlements =
                        crate::v2::products::product_entitlements(reader, tenant_id, &[product.id])
                            .await?;
                    Ok(crate::v2::products::to_api(
                        product,
                        &families,
                        &mut entitlements,
                    ))
                }
                Err(error) => Err(error.into()),
            };
            resource_or_id(read, e.product_id)
        }
        OutboxEvent::BillableMetricCreated(e)
        | OutboxEvent::BillableMetricUpdated(e)
        | OutboxEvent::BillableMetricArchived(e) => {
            let read = match store
                .find_billable_metric_by_id(e.metric_id, tenant_id)
                .await
            {
                Ok(metric) => crate::v2::metrics::one(reader, tenant_id, metric).await,
                Err(error) => Err(error.into()),
            };
            resource_or_id(read, e.metric_id)
        }
        OutboxEvent::CouponCreated(e)
        | OutboxEvent::CouponUpdated(e)
        | OutboxEvent::CouponArchived(e) => {
            let read = match store.get_coupon_by_id(tenant_id, e.coupon_id).await {
                Ok(coupon) => crate::v2::coupons::one(reader, tenant_id, coupon).await,
                Err(error) => Err(error.into()),
            };
            resource_or_id(read, e.coupon_id)
        }
        OutboxEvent::AddOnCreated(e)
        | OutboxEvent::AddOnUpdated(e)
        | OutboxEvent::AddOnArchived(e) => {
            let read = match store.get_add_on_by_id(tenant_id, e.add_on_id).await {
                Ok(add_on) => crate::v2::add_ons::one(reader, tenant_id, add_on).await,
                Err(error) => Err(error.into()),
            };
            resource_or_id(read, e.add_on_id)
        }
        OutboxEvent::RefundIssued(e)
        | OutboxEvent::RefundSettled(e)
        | OutboxEvent::RefundFailed(e)
        | OutboxEvent::PaymentReversed(e)
        | OutboxEvent::PaymentReinstated(e)
        | OutboxEvent::PaymentTransactionSaved(e) => {
            to_value(&payment(reader, tenant_id, e).await?)
        }
        OutboxEvent::QuoteSent(e)
        | OutboxEvent::QuoteDeclined(e)
        | OutboxEvent::QuoteCancelled(e)
        | OutboxEvent::QuoteExpired(e)
        | OutboxEvent::QuoteConversionFailed(e) => to_value(
            &quote_event(
                reader,
                tenant_id,
                QuoteObserved {
                    quote_id: e.quote_id,
                    customer_id: e.customer_id,
                    subscription_id: None,
                    reason: e.reason.clone(),
                },
            )
            .await?,
        ),
        OutboxEvent::QuoteAccepted(e) => to_value(
            &quote_event(
                reader,
                tenant_id,
                QuoteObserved {
                    quote_id: e.quote_id,
                    customer_id: e.customer_id,
                    subscription_id: None,
                    reason: None,
                },
            )
            .await?,
        ),
        OutboxEvent::QuoteConverted(e) => to_value(
            &quote_event(
                reader,
                tenant_id,
                QuoteObserved {
                    quote_id: e.quote_id,
                    customer_id: e.customer_id,
                    subscription_id: Some(e.subscription_id),
                    reason: None,
                },
            )
            .await?,
        ),
        OutboxEvent::WalletFunded(e) => {
            let v1 = WebhookOutWalletFundedEventData::from((**e).clone());
            let credit = movement(
                reader,
                tenant_id,
                e.customer_id,
                &e.currency,
                e.ledger_entry_id,
                e.credit_grant_id,
            )
            .await?;
            to_value(&WalletFundedEventData {
                customer: credit.customer,
                wallet: credit.wallet,
                ledger_entry: credit.ledger_entry,
                credit_grant: credit.credit_grant,
                source: v1.source.into(),
            })
        }
        OutboxEvent::WalletDebited(e) => {
            let v1 = WebhookOutWalletDebitedEventData::from((**e).clone());
            let credit = movement(
                reader,
                tenant_id,
                e.customer_id,
                &e.currency,
                e.ledger_entry_id,
                e.credit_grant_id,
            )
            .await?;
            to_value(&WalletDebitedEventData {
                customer: credit.customer,
                wallet: credit.wallet,
                ledger_entry: credit.ledger_entry,
                credit_grant: credit.credit_grant,
                reason: v1.reason,
                actor: v1.actor.map(Into::into),
            })
        }
        OutboxEvent::CreditGrantExpired(e) => {
            let v1 = WebhookOutCreditGrantExpiredEventData::from((**e).clone());
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&CreditGrantExpiredEventData {
                customer: refs.customer(e.customer_id),
                credit_grant: grant(reader, tenant_id, e.customer_id, e.credit_grant_id).await?,
                ledger_entry: entry(
                    reader,
                    tenant_id,
                    e.customer_id,
                    &e.currency,
                    e.ledger_entry_id,
                )
                .await?,
                expired_amount: v1.expired_amount,
                expired_at: v1.expired_at,
                reason: v1.reason.into(),
            })
        }
        OutboxEvent::CreditGrantUpdated(e) => {
            let (customer, wallet) =
                customer_wallet(reader, tenant_id, e.customer_id, &e.currency).await?;
            to_value(&CreditGrantUpdatedEventData {
                customer,
                wallet,
                credit_grant: grant(reader, tenant_id, e.customer_id, e.credit_grant_id).await?,
                effective_at: ApiDateTime::utc(e.effective_at),
                expires_at: e.expires_at.map(ApiDateTime::utc),
            })
        }
        OutboxEvent::WalletBalanceLow(e) => {
            let v1 = WebhookOutWalletBalanceLowEventData::from((**e).clone());
            let (customer, wallet) =
                customer_wallet(reader, tenant_id, e.customer_id, &e.currency).await?;
            to_value(&WalletBalanceLowEventData {
                customer,
                wallet,
                balance: v1.balance,
                threshold: v1.threshold,
                shared_balance: v1.shared_balance,
            })
        }
        OutboxEvent::WalletDepleted(e) => {
            let (customer, wallet) =
                customer_wallet(reader, tenant_id, e.customer_id, &e.currency).await?;
            to_value(&WalletDepletedEventData { customer, wallet })
        }
        OutboxEvent::WalletRecovered(e) => {
            let v1 = WebhookOutWalletRecoveredEventData::from((**e).clone());
            let (customer, wallet) =
                customer_wallet(reader, tenant_id, e.customer_id, &e.currency).await?;
            to_value(&WalletRecoveredEventData {
                customer,
                wallet,
                balance: v1.balance,
            })
        }
        OutboxEvent::WalletCreditUnrecovered(e) => {
            let v1 = WebhookOutWalletCreditUnrecoveredEventData::from((**e).clone());
            let refs = refs(reader, tenant_id, |ids| {
                ids.customers.push(v1.customer_id);
                ids.invoices.extend(v1.invoice_id);
                ids.credit_notes.extend(v1.credit_note_id);
            })
            .await?;
            to_value(&WalletCreditUnrecoveredEventData {
                customer: refs.customer(v1.customer_id),
                wallet: wallet(reader, tenant_id, e.customer_id, &e.currency).await?,
                invoice: v1.invoice_id.map(|id| refs.invoice(id)),
                payment: v1.payment_id,
                credit_note: v1.credit_note_id.map(|id| refs.credit_note(id)),
                cause: v1.cause,
                credit_taken_back: v1.credit_taken_back,
                credit_unrecovered: v1.credit_unrecovered,
                credit_unrecovered_total: v1.credit_unrecovered_total,
            })
        }
        OutboxEvent::WalletCreditRecovered(e) => {
            let v1 = WebhookOutWalletCreditRecoveredEventData::from((**e).clone());
            let refs = refs(reader, tenant_id, |ids| {
                ids.customers.push(v1.customer_id);
                ids.invoices.extend(v1.invoice_id);
                ids.credit_notes.extend(v1.credit_note_id);
            })
            .await?;
            to_value(&WalletCreditRecoveredEventData {
                customer: refs.customer(v1.customer_id),
                wallet: wallet(reader, tenant_id, e.customer_id, &e.currency).await?,
                invoice: v1.invoice_id.map(|id| refs.invoice(id)),
                payment: v1.payment_id,
                credit_note: v1.credit_note_id.map(|id| refs.credit_note(id)),
                cause: v1.cause,
                credit_recovered: v1.credit_recovered,
                credit_unrecovered_total: v1.credit_unrecovered_total,
            })
        }
        OutboxEvent::WalletAutoTopUpFailed(e) | OutboxEvent::WalletAutoTopUpSuspended(e) => {
            let v1 = WebhookOutAutoTopUpEventData::from((**e).clone());
            let (customer, wallet) =
                customer_wallet(reader, tenant_id, e.customer_id, &e.currency).await?;
            to_value(&AutoTopUpFailedEventData {
                customer,
                wallet,
                currency: v1.currency,
                amount: v1.amount,
                consecutive_failures: v1.consecutive_failures,
                suspended_at: v1.suspended_at,
                error: v1.error,
            })
        }
        OutboxEvent::WalletAutoTopUpConsentChanged(e) => {
            let v1 = WebhookOutAutoTopUpConsentChangedEventData::from((**e).clone());
            let (customer, wallet) =
                customer_wallet(reader, tenant_id, e.customer_id, &e.currency).await?;
            to_value(&AutoTopUpConsentChangedEventData {
                customer,
                wallet,
                currency: v1.currency,
                enabled: v1.enabled,
                previous_configuration_revision: v1.previous_configuration_revision,
                configuration_revision: v1.configuration_revision,
                actor: v1.actor.into(),
                changed_at: v1.changed_at,
                consent_attested_by: v1.consent_attested_by.map(Into::into),
                consent_attested_at: v1.consent_attested_at,
            })
        }
        OutboxEvent::WalletAutoTopUpCapReached(e) => {
            let v1 = WebhookOutAutoTopUpCapReachedEventData::from((**e).clone());
            // `currency` is the money the cap counts, not the wallet's: the wallet names its own.
            let code = store
                .customer_credit_wallet(tenant_id, e.wallet_id)
                .await?
                .map_or_else(|| e.currency.clone(), |wallet| wallet.currency);
            let (customer, wallet) =
                customer_wallet(reader, tenant_id, e.customer_id, &code).await?;
            to_value(&AutoTopUpCapReachedEventData {
                customer,
                wallet,
                currency: v1.currency,
                // v1's `DAILY`, in v2's snake_case.
                period: v1.period.to_ascii_lowercase(),
                cap: v1.cap,
                attempted_amount: v1.attempted_amount,
                period_start: v1.period_start,
                period_end: v1.period_end,
            })
        }
        OutboxEvent::EntitlementUsageThresholdReached(e)
        | OutboxEvent::EntitlementLimitReached(e) => {
            let v1 = WebhookOutEntitlementAlertEventData::from((**e).clone());
            let refs = refs(reader, tenant_id, |ids| {
                ids.customers.push(v1.customer_id);
                ids.features.push(v1.feature_id);
                ids.subscriptions.extend(v1.subscription_id);
            })
            .await?;
            to_value(&EntitlementAlertEventData {
                customer: refs.customer_or(
                    v1.customer_id,
                    v1.customer_alias.as_deref(),
                    &v1.customer_id.to_string(),
                ),
                feature: refs.feature(v1.feature_id),
                subscription: v1.subscription_id.map(|id| refs.subscription(id)),
                metric_code: v1.metric_code,
                level: v1.level.map(|level| match level {
                    WebhookOutEntitlementAlertLevel::Customer => LevelKind::Customer,
                    WebhookOutEntitlementAlertLevel::ResourceType => LevelKind::ResourceType,
                }),
                resource: v1.resource.map(|resource| LevelResource {
                    resource_type: resource.resource_type,
                    key: resource.key,
                }),
                threshold_pct: v1.threshold_pct,
                used: v1.used,
                limit: v1.limit,
                period: AlertPeriod {
                    start: v1.period.start,
                    end: v1.period.end,
                },
                as_of: v1.as_of,
                exact: v1.exact,
            })
        }
        OutboxEvent::EntitlementTooManyGroups(e) => {
            let v1 = WebhookOutTooManyGroupsEventData::from((**e).clone());
            let refs = refs(reader, tenant_id, |ids| {
                ids.customers.push(v1.customer_id);
                ids.features.extend(v1.feature_id);
                ids.subscriptions.extend(v1.subscription_id);
            })
            .await?;
            to_value(&TooManyGroupsEventData {
                customer: refs.customer_or(
                    v1.customer_id,
                    v1.customer_alias.as_deref(),
                    &v1.customer_id.to_string(),
                ),
                feature: v1.feature_id.map(|id| refs.feature(id)),
                subscription: v1.subscription_id.map(|id| refs.subscription(id)),
                metric_code: v1.metric_code,
                group_by: v1.group_by,
                max_groups: v1.max_groups,
                period: AlertPeriod {
                    start: v1.period.start,
                    end: v1.period.end,
                },
                as_of: v1.as_of,
            })
        }
        OutboxEvent::CheckoutPaymentKeptAsCredit(e) => {
            let version = match e.plan_version_id {
                Some(id) => Some(store.get_plan_version_by_id(id, tenant_id).await?),
                None => None,
            };
            let refs = refs(reader, tenant_id, |ids| {
                ids.customers.push(e.customer_id);
                ids.plans
                    .extend(version.as_ref().map(|version| version.plan_id));
            })
            .await?;
            let resources =
                crate::v2::customers::resources::resource_refs(reader, tenant_id, e.resource_id)
                    .await?;
            // The session is cancelled or expired as the payment is kept: it has no page to read.
            let session = resource_or_id(
                crate::v2::checkout_sessions::session_without_page(
                    reader,
                    tenant_id,
                    e.checkout_session_id,
                )
                .await,
                e.checkout_session_id,
            )?;
            to_value(&CheckoutPaymentKeptAsCreditEventData {
                customer: refs.customer(e.customer_id),
                checkout_session: session,
                payment: e.payment_transaction_id,
                plan: version
                    .map(|version| refs.plan(version.plan_id, Some(version.version), None)),
                resource: e.resource_id.map(|id| {
                    resources
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| ResourceRef::of_id(id))
                }),
                amount: e.amount,
                currency: e.currency.clone(),
                reason: e.reason.clone(),
            })
        }
        OutboxEvent::RetentionSessionCompleted(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&RetentionSessionCompletedEventData {
                customer: refs.customer(e.customer_id),
                subscription: subscription(reader, tenant_id, e.subscription_id).await?,
                session: e.session_id,
                outcome: e.outcome.into(),
                reason: e.reason.clone(),
                comment: e.comment.clone(),
                retention_offer: e.offer_kind.map(|kind| RetentionOffer {
                    kind: kind.into(),
                    title: e.offer_title.clone(),
                }),
                effective_date: e.effective_date,
                completed_at: ApiDateTime::utc(e.completed_at),
            })
        }
        OutboxEvent::RetentionContactRequested(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&RetentionContactRequestedEventData {
                customer: refs.customer(e.customer_id),
                subscription: subscription(reader, tenant_id, e.subscription_id).await?,
                session: e.session_id,
                reason: e.reason.clone(),
                comment: e.comment.clone(),
                retention_offer: RetentionOffer {
                    kind: RetentionOfferKind::Contact,
                    title: e.offer_title.clone(),
                },
                mrr: Money {
                    amount: e.mrr_cents,
                    currency: e.currency.clone(),
                },
                requested_at: ApiDateTime::utc(e.requested_at),
            })
        }
        OutboxEvent::FeatureRequestCreated(e) | OutboxEvent::FeatureRequestResolved(e) => {
            resource_or_id(
                crate::v2::feature_requests::render(reader, tenant_id, e.feature_request_id).await,
                e.feature_request_id,
            )
        }
        OutboxEvent::AlertTriggered(e) => to_value(&AlertTriggeredEventData {
            alert: e.alert_id,
            name: e.name.clone(),
            kind: e.kind.clone(),
            severity: e.severity.clone(),
            summary: e.summary.clone(),
            metric_key: e.metric_key.clone(),
            window_date: e.window_date,
            value: e.value,
            customers: e.customer_ids.clone(),
            triggered_at: ApiDateTime::utc(e.triggered_at),
        }),
        OutboxEvent::CustomerMilestoneReached(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&CustomerMilestoneReachedEventData {
                customer: refs.customer(e.customer_id),
                code: e.code.clone(),
                name: e.name.clone(),
                kind: e.kind.to_ascii_lowercase(),
                occurred_at: ApiDateTime::utc(e.occurred_at),
            })
        }
        OutboxEvent::CustomerActivated(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&CustomerActivatedEventData {
                customer: refs.customer(e.customer_id),
                step: e.step.clone(),
                activated_at: ApiDateTime::utc(e.activated_at),
                definition_version: e.definition_version,
            })
        }
        OutboxEvent::CustomerActivationStalled(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&CustomerActivationStalledEventData {
                customer: refs.customer(e.customer_id),
                reason: e.reason.to_ascii_lowercase(),
                next_step: e.next_step.clone(),
                stalled_since: ApiDateTime::utc(e.stalled_since),
                mrr: Money {
                    amount: e.mrr_cents,
                    currency: e.currency.clone(),
                },
            })
        }
        OutboxEvent::SqlScheduledRunCompleted(e) => to_value(&SqlScheduledRunCompletedEventData {
            schedule: e.schedule_id,
            saved_query: e.saved_query_id,
            query_name: e.query_name.clone(),
            run: e.run_id,
            succeeded: e.succeeded,
            error: e.error.clone(),
            row_count: e.row_count,
            truncated: e.truncated,
            period_start: e.period_start,
            period_end: e.period_end,
            ran_at: ApiDateTime::utc(e.ran_at),
            result_url: e.result_url.clone(),
        }),
        OutboxEvent::InvoiceFinalizeFailed(e) => {
            let v1 = WebhookOutInvoiceFinalizeFailedEventData::from((**e).clone());
            let refs = refs(reader, tenant_id, |ids| {
                ids.customers.push(v1.customer_id);
                ids.invoices.push(v1.invoice_id);
                ids.subscriptions.extend(v1.subscription_id);
            })
            .await?;
            to_value(&InvoiceFinalizeFailedEventData {
                invoice: refs.invoice(v1.invoice_id),
                customer: refs.customer(v1.customer_id),
                subscription: v1.subscription_id.map(|id| refs.subscription(id)),
                reason: v1.reason,
                error: v1.error,
                failed_at: v1.failed_at,
            })
        }
        OutboxEvent::SubscriptionRenewalUpcoming(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&RenewalUpcomingEventData {
                customer: refs.customer(e.customer_id),
                subscription: subscription(reader, tenant_id, e.subscription_id).await?,
                renewal_date: e.renewal_date,
                mode: e.mode.into(),
                source: e.source.into(),
                days_before: e.days_before,
                opt_out_deadline: e.opt_out_deadline,
                term: e.term.clone().map(|term| RenewalTerm {
                    auto_renew: term.auto_renew,
                    renewal_months: term.renewal_months,
                    uplift_percent: term.uplift_percent,
                    notice_days: term.notice_days,
                }),
                mrr: Money {
                    amount: e.mrr_cents,
                    currency: e.currency.clone(),
                },
                notified_at: ApiDateTime::utc(e.notified_at),
            })
        }
        OutboxEvent::EntitlementOverrideEndingSoon(e)
        | OutboxEvent::EntitlementOverrideEnded(e) => {
            let refs = refs(reader, tenant_id, |ids| {
                ids.customers.push(e.customer_id);
                ids.features.push(e.feature_id);
            })
            .await?;
            to_value(&OverrideEndingEventData {
                customer: refs.customer(e.customer_id),
                feature: refs.feature(e.feature_id),
                entitlement_override: e.override_id.into(),
                resource: e.resource_id,
                effect: e.effect.to_ascii_lowercase(),
                value: e.value.clone(),
                valid_until: ApiDateTime::utc(e.valid_until),
                reason: e.reason.clone(),
            })
        }
        OutboxEvent::SubscriptionTrialEndingSoon(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            let (subscription, trial) =
                subscription_and_trial(reader, tenant_id, e.subscription_id).await?;
            let converts = converting_trial_billing_start(reader, tenant_id, e.subscription_id)
                .await?
                .or(e.billing_starts_on);
            to_value(&TrialEndingEventData {
                customer: refs.customer(e.customer_id),
                subscription,
                end_date: e.trial_end,
                billing_start_date: converts,
                has_payment_method: trial
                    .as_ref()
                    .and_then(|trial| trial.has_payment_method)
                    .or(e.has_payment_method)
                    .unwrap_or(false),
                first_charge_estimate: trial.and_then(|trial| trial.first_charge_estimate),
            })
        }
        OutboxEvent::WorkflowRunStarted(e)
        | OutboxEvent::WorkflowRunSucceeded(e)
        | OutboxEvent::WorkflowRunFailed(e) => to_value(&WorkflowRunEventData {
            run: WorkflowRunSummary {
                id: e.run_id,
                workflow: e.workflow_id,
                status: match e.transition {
                    WorkflowRunTransition::Started => WorkflowRunState::Running,
                    WorkflowRunTransition::Succeeded => WorkflowRunState::Succeeded,
                    WorkflowRunTransition::Failed => WorkflowRunState::Failed,
                },
                error: e.error_code.clone().map(|code| WorkflowRunError {
                    code,
                    message: e.error_message.clone().unwrap_or_default(),
                    step: e.failed_step.clone(),
                }),
                started_at: ApiDateTime::utc(e.started_at),
                finished_at: e.finished_at.map(ApiDateTime::utc),
            },
        }),
        OutboxEvent::CustomerSignalRaised(e)
        | OutboxEvent::CustomerSignalEscalated(e)
        | OutboxEvent::CustomerSignalResolved(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            let text = |value: Value| value.as_str().map(str::to_owned);
            to_value(&CustomerSignalEventData {
                customer: refs.customer(e.customer_id),
                signal: CustomerSignalSummary {
                    id: e.signal_id.to_string(),
                    code: e.code.clone(),
                    name: e.name.clone(),
                    category: e.category.clone(),
                    severity: serde_json::to_value(e.severity)
                        .ok()
                        .and_then(text)
                        .unwrap_or_default(),
                    peak_severity: e
                        .peak_severity
                        .and_then(|s| serde_json::to_value(s).ok())
                        .and_then(text),
                    impact: e.impact_cents,
                    impact_currency: e.impact_currency.clone(),
                    window_date: e.window_date,
                    fired_at: ApiDateTime::utc(e.fired_at),
                    occurred_at: ApiDateTime::utc(e.occurred_at),
                    evidence: e.evidence.clone(),
                },
            })
        }
        OutboxEvent::SubscriptionTrialEnded(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&TrialEndedEventData {
                customer: refs.customer(e.customer_id),
                subscription: subscription(reader, tenant_id, e.subscription_id).await?,
                end_date: e.trial_end,
                ended_at: ApiDateTime::utc(e.ended_at),
                status: e.outcome.into(),
            })
        }
        OutboxEvent::OfferApplied(e) => {
            let refs = refs(reader, tenant_id, |ids| {
                ids.customers.push(e.customer_id);
                ids.coupons.extend(e.coupon_id);
            })
            .await?;
            let source = GrantSourceType::named(&e.source).ok_or_else(|| {
                log::error!("offer.applied {} names no known source", e.id);
                Problem::internal()
            })?;
            let grants = grants_of(reader, tenant_id, e.subscription_id, &e.grant_ids).await?;
            to_value(&OfferAppliedEventData {
                customer: refs.customer(e.customer_id),
                subscription: subscription(reader, tenant_id, e.subscription_id).await?,
                offer: offer_named(reader, tenant_id, e.offer_id).await,
                coupon: e.coupon_id.map(|id| refs.coupon(id)),
                source,
                grants: e
                    .grant_ids
                    .iter()
                    .filter_map(|id| grants.get(id).cloned())
                    .collect(),
                applied_at: ApiDateTime::utc(e.applied_at),
            })
        }
        OutboxEvent::OfferGrantEnded(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            let mut grants = grants_of(reader, tenant_id, e.subscription_id, &[e.grant_id]).await?;
            to_value(&OfferGrantEndedEventData {
                customer: refs.customer(e.customer_id),
                subscription: subscription(reader, tenant_id, e.subscription_id).await?,
                offer: offer_named(reader, tenant_id, e.offer_id).await,
                grant: grants
                    .remove(&e.grant_id)
                    .unwrap_or_else(|| json!({"id": e.grant_id.to_string()})),
                reason: e.reason.into(),
                ended_at: ApiDateTime::utc(e.ended_at),
            })
        }
        OutboxEvent::SubscriptionPriceChangeScheduled(e)
        | OutboxEvent::SubscriptionPriceChangeApplied(e)
        | OutboxEvent::SubscriptionPriceChangeWithdrawn(e) => {
            let refs = refs(reader, tenant_id, |ids| ids.customers.push(e.customer_id)).await?;
            to_value(&PriceChangeEventData {
                customer: refs.customer(e.customer_id),
                subscription: subscription(reader, tenant_id, e.subscription_id).await?,
                price_change: PriceChange::from(&**e),
                occurred_at: ApiDateTime::utc(e.occurred_at),
            })
        }
        OutboxEvent::SpendLimitThresholdReached(e)
        | OutboxEvent::SpendLimitReached(e)
        | OutboxEvent::SpendLimitCleared(e) => {
            let v1 = WebhookOutSpendLimitAlertEventData::from((**e).clone());
            let refs = wallet_refs(reader, tenant_id, v1.customer_id, &None, |_| {}).await?;
            to_value(&SpendLimitAlertEventData {
                customer: refs.customer_or(
                    v1.customer_id,
                    v1.customer_alias.as_deref(),
                    &v1.customer_id.to_string(),
                ),
                spend_limit: v1.spend_limit_id,
                currency: v1.currency,
                threshold_pct: v1.threshold_pct,
                spend: v1.used,
                amount: v1.amount,
                action: v1.action,
                set_by: v1.set_by,
                resets_at: v1.resets_at,
                as_of: v1.as_of,
                exact: v1.exact,
            })
        }
    }
}

/// The subscription as `GET /subscriptions/{id}` reads it: its id alone when a charge v2 cannot
/// express refuses the whole read, never a partial one.
async fn subscription(
    reader: &impl Reader,
    tenant_id: TenantId,
    id: SubscriptionId,
) -> Result<Value, Problem> {
    match crate::v2::subscriptions::render::subscription(reader, tenant_id, id).await {
        Err(problem) if problem.code == ProblemCode::NotExpressible => {
            Ok(json!({ "id": id.to_string() }))
        }
        read => resource_or_id(read, id),
    }
}

/// The subscription as `subscription` reads it, and its trial read whole when it reads whole.
async fn subscription_and_trial(
    reader: &impl Reader,
    tenant_id: TenantId,
    id: SubscriptionId,
) -> Result<
    (
        Value,
        Option<crate::v2::subscriptions::model::SubscriptionTrial>,
    ),
    Problem,
> {
    match crate::v2::subscriptions::render::subscription(reader, tenant_id, id).await {
        Ok(read) => {
            let trial = read.summary.trial.clone();
            Ok((resource_or_id(Ok(read), id)?, trial))
        }
        Err(_) => Ok((subscription(reader, tenant_id, id).await?, None)),
    }
}

/// The day billing starts after the subscription's trial, read when the event is processed: none
/// when its end cancels the subscription, switches plan or waits for a decision.
async fn converting_trial_billing_start(
    reader: &impl Reader,
    tenant_id: TenantId,
    id: SubscriptionId,
) -> Result<Option<NaiveDate>, Problem> {
    use meteroid_domain::trials::TrialEnd;
    Ok(reader
        .services()
        .subscription_trial(tenant_id, id)
        .await?
        .filter(|(trial, _)| trial.end_action == TrialEnd::Convert)
        .map(|(trial, offer)| {
            crate::v2::trials::RecordedTrial { trial, offer }.billing_starts_on()
        }))
}

/// The offer by its code and name; by its id alone when it cannot be read.
async fn offer_named(reader: &impl Reader, tenant_id: TenantId, id: OfferId) -> OfferRef {
    match reader.services().find_offer(tenant_id, id).await {
        Ok(offer) => offer_ref(offer.id, offer.code, offer.name),
        Err(error) => {
            log::warn!("Offer {id} is named by its id in a webhook payload: {error:?}");
            unread_offer_ref(id)
        }
    }
}

/// The grants `ids` of the subscription, as its `grants` read them, by id.
async fn grants_of(
    reader: &impl Reader,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    ids: &[OfferGrantId],
) -> Result<std::collections::HashMap<OfferGrantId, Value>, Problem> {
    let wanted: std::collections::HashMap<String, OfferGrantId> =
        ids.iter().map(|id| (id.to_string(), *id)).collect();
    let grants = crate::v2::offers::subscriptions_grants(reader, tenant_id, &[subscription_id])
        .await?
        .remove(&subscription_id)
        .unwrap_or_default();
    let mut found = std::collections::HashMap::with_capacity(ids.len());
    for grant in grants {
        let value = serde_json::to_value(&grant).map_err(|_| Problem::internal())?;
        if let Some(id) = value["id"].as_str().and_then(|id| wanted.get(id)) {
            found.insert(*id, value);
        }
    }
    Ok(found)
}

/// The keys of what `name` collects, read in one round.
async fn refs(
    reader: &impl Reader,
    tenant_id: TenantId,
    name: impl FnOnce(&mut ReferenceIds),
) -> Result<Refs, Problem> {
    let mut ids = ReferenceIds::default();
    name(&mut ids);
    Refs::load(reader.store(), tenant_id, &ids).await
}

/// The keys a wallet's notification names: its customer, its credit unit, and what `name` adds.
async fn wallet_refs(
    reader: &impl Reader,
    tenant_id: TenantId,
    customer_id: CustomerId,
    credit_unit: &Option<String>,
    name: impl FnOnce(&mut ReferenceIds),
) -> Result<Refs, Problem> {
    refs(reader, tenant_id, |ids| {
        ids.customers.push(customer_id);
        ids.credit_unit_codes.extend(credit_unit.clone());
        name(ids);
    })
    .await
}

/// What a movement of credit names: its customer, its wallet after it, the movement and its
/// grant, each read as its v2 GET reads it.
struct Movement {
    customer: CustomerRef,
    wallet: Value,
    ledger_entry: Value,
    credit_grant: Value,
}

async fn movement(
    reader: &impl Reader,
    tenant_id: TenantId,
    customer_id: CustomerId,
    code: &str,
    ledger_entry_id: LedgerEntryId,
    credit_grant_id: CreditGrantId,
) -> Result<Movement, Problem> {
    let (customer, wallet) = customer_wallet(reader, tenant_id, customer_id, code).await?;
    Ok(Movement {
        customer,
        wallet,
        ledger_entry: entry(reader, tenant_id, customer_id, code, ledger_entry_id).await?,
        credit_grant: grant(reader, tenant_id, customer_id, credit_grant_id).await?,
    })
}

/// The customer's reference and its wallet in `code` (a currency or a credit unit code).
async fn customer_wallet(
    reader: &impl Reader,
    tenant_id: TenantId,
    customer_id: CustomerId,
    code: &str,
) -> Result<(CustomerRef, Value), Problem> {
    let refs = refs(reader, tenant_id, |ids| ids.customers.push(customer_id)).await?;
    Ok((
        refs.customer(customer_id),
        wallet(reader, tenant_id, customer_id, code).await?,
    ))
}

/// The customer's wallet in `code` as `GET /customers/{id}/wallets/{code}` reads it; named by
/// its currency or credit unit alone (a wallet has no id) once the customer is gone.
async fn wallet(
    reader: &impl Reader,
    tenant_id: TenantId,
    customer_id: CustomerId,
    code: &str,
) -> Result<Value, Problem> {
    let read = match reader
        .store()
        .find_customer_by_id(customer_id, tenant_id)
        .await
    {
        Ok(customer) => {
            crate::v2::customers::credits::wallet_in(reader, tenant_id, &customer, code).await
        }
        Err(error) => Err(error.into()),
    };
    match read {
        Ok(wallet) => to_value(&wallet),
        Err(problem) if problem.status == StatusCode::NOT_FOUND.as_u16() => {
            let denomination = Denominations::load(reader.store(), tenant_id, [code])
                .await?
                .of(code)
                .unwrap_or_else(|_| Denomination {
                    currency: None,
                    credit_unit: Some(code.to_owned()),
                    credit_unit_precision: None,
                });
            let refs = refs(reader, tenant_id, |ids| {
                ids.credit_unit_codes
                    .extend(denomination.credit_unit.clone());
            })
            .await?;
            to_value(&CreditDenomination::new(
                &refs,
                denomination.currency.map(|currency| currency.to_string()),
                denomination.credit_unit,
                denomination.credit_unit_precision,
            ))
        }
        Err(problem) => Err(problem),
    }
}

/// The grant as `GET /customers/{id_or_external_id}/credit-grants/{id}` reads it.
async fn grant(
    reader: &impl Reader,
    tenant_id: TenantId,
    customer_id: CustomerId,
    grant_id: CreditGrantId,
) -> Result<Value, Problem> {
    resource_or_id(
        crate::v2::customers::credits::credit_grant(reader, tenant_id, customer_id, grant_id).await,
        grant_id,
    )
}

/// The movement as `GET /customers/{id}/credit-ledger` lists it in the wallet of `code`.
async fn entry(
    reader: &impl Reader,
    tenant_id: TenantId,
    customer_id: CustomerId,
    code: &str,
    entry_id: LedgerEntryId,
) -> Result<Value, Problem> {
    resource_or_id(
        crate::v2::customers::credits::ledger_entry(reader, tenant_id, customer_id, code, entry_id)
            .await,
        entry_id,
    )
}

/// The payment as `GET /invoices/{id}` lists it, read now.
async fn payment(
    reader: &impl Reader,
    tenant_id: TenantId,
    event: &PaymentTransactionEvent,
) -> Result<PaymentEventData, Problem> {
    let tx = reader
        .store()
        .get_payment_tx_by_id(tenant_id, event.payment_transaction_id)
        .await?;
    let refs = refs(reader, tenant_id, |ids| {
        ids.invoices.extend(tx.invoice_id);
        ids.credit_notes.extend(tx.credit_note_id);
    })
    .await?;
    Ok(PaymentEventData {
        invoice: tx.invoice_id.map(|id| refs.invoice(id)),
        payment: crate::v2::invoices::read::payment(tx, &refs),
    })
}

/// What a wallet counts: a currency, or a credit unit with its precision.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CreditDenomination {
    /// Absent for a credit unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// Absent for a currency.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_unit: Option<CreditUnitRef>,
    /// Decimal places of `credit_unit`: amounts are integers of 10^-precision credit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_unit_precision: Option<u8>,
}

impl CreditDenomination {
    fn new(
        refs: &Refs,
        currency: Option<String>,
        credit_unit: Option<String>,
        credit_unit_precision: Option<u8>,
    ) -> Self {
        CreditDenomination {
            currency,
            credit_unit: credit_unit
                .as_deref()
                .and_then(|code| refs.credit_unit_coded(code)),
            credit_unit_precision,
        }
    }
}

/// The draft invoice `invoice.deleted` is about: it is gone, so only its id is known.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct DeletedInvoice {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: InvoiceId,
}

/// A payment's outcome (refunded, reversed, reinstated, failed): the payment as its invoice lists
/// it, and the invoice when it pays one.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct PaymentEventData {
    pub payment: InvoicePayment,
    /// Absent for a payment of no invoice (a top-up, a checkout).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invoice: Option<InvoiceRef>,
}

/// A quote's event: what it observed beside the quote as it reads when the event is processed.
/// A quote gone by then is named by its id and customer alone.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct QuoteEventData {
    /// The quote's id.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub quote: QuoteId,
    pub customer: CustomerRef,
    /// The subscription it created (`quote.converted`), or converted to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<crate::v2::quotes::model::QuoteStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totals: Option<crate::v2::quotes::model::QuoteTotals>,
    /// Values of the tenant's quote properties, by key.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<HashMap<String, Value>>)]
    pub custom_properties: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hubspot_deal_id: Option<String>,
    /// The decline's or the cancellation's reason, or why the conversion failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What a quote's event observed.
pub struct QuoteObserved {
    pub quote_id: QuoteId,
    pub customer_id: CustomerId,
    pub subscription_id: Option<SubscriptionId>,
    pub reason: Option<String>,
}

/// The `data` of a quote's event.
pub async fn quote_event(
    reader: &impl Reader,
    tenant_id: TenantId,
    observed: QuoteObserved,
) -> Result<QuoteEventData, Problem> {
    use meteroid_store::repositories::QuotesInterface;
    let detailed = match reader
        .store()
        .get_detailed_quote_by_id(tenant_id, observed.quote_id)
        .await
    {
        Ok(detailed) => Some(detailed),
        Err(error) => {
            let problem = Problem::from(error);
            if problem.status != StatusCode::NOT_FOUND.as_u16() {
                return Err(problem);
            }
            None
        }
    };
    let quote = detailed.as_ref().map(|detailed| &detailed.quote);
    let subscription_id = observed
        .subscription_id
        .or_else(|| quote.and_then(|quote| quote.converted_to_subscription_id));
    let refs = refs(reader, tenant_id, |ids| {
        ids.customers.push(observed.customer_id);
        ids.subscriptions.extend(subscription_id);
    })
    .await?;
    let totals = match &detailed {
        Some(detailed) => crate::v2::quotes::render::totals(reader, tenant_id, detailed).await,
        None => None,
    };
    let reason = observed.reason.or_else(|| {
        let detailed = detailed.as_ref()?;
        match detailed.quote.status {
            meteroid_domain::enums::QuoteStatusEnum::Declined => {
                detailed.quote.decline_reason.clone()
            }
            _ => detailed
                .conversion_failure
                .as_ref()
                .map(|failure| failure.error.clone()),
        }
    });
    Ok(QuoteEventData {
        quote: observed.quote_id,
        customer: refs.customer(observed.customer_id),
        subscription: subscription_id.map(|id| refs.subscription(id)),
        number: quote.map(|quote| quote.quote_number.clone()),
        status: quote.map(|quote| quote.status.into()),
        totals,
        custom_properties: quote.map(|quote| {
            if quote.custom_properties.is_null() {
                json!({})
            } else {
                quote.custom_properties.clone()
            }
        }),
        hubspot_deal_id: quote.and_then(|quote| quote.hubspot_deal_id.clone()),
        reason,
    })
}

/// Who changed something: a user, the customer, an API key, an OAuth app, or Meteroid itself.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventActorType {
    User,
    Customer,
    System,
    ApiKey,
    OauthApp,
    Workflow,
}

/// Who made the change an event tells of.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct EventActor {
    #[serde(rename = "type")]
    pub actor_type: EventActorType,
    /// Its prefixed id; absent for `system`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(format = "MeteroidId")]
    pub id: Option<String>,
}

impl From<WebhookOutActor> for EventActor {
    fn from(actor: WebhookOutActor) -> Self {
        EventActor {
            actor_type: match actor.actor_type {
                WebhookOutActorType::User => EventActorType::User,
                WebhookOutActorType::Customer => EventActorType::Customer,
                WebhookOutActorType::System
                    if actor.id.as_deref().is_some_and(|id| {
                        id.starts_with(
                            <common_domain::ids::WorkflowId as common_domain::ids::BaseId>::PREFIX,
                        )
                    }) =>
                {
                    EventActorType::Workflow
                }
                WebhookOutActorType::System => EventActorType::System,
                WebhookOutActorType::ApiKey => EventActorType::ApiKey,
                WebhookOutActorType::OauthApp => EventActorType::OauthApp,
            },
            id: actor.id,
        }
    }
}

/// Credit added to a wallet: a purchase, a top-up, a plan's credit, a coupon, a credit note, a
/// grant by hand, or what a voided invoice gave back.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WalletFundedEventData {
    pub customer: CustomerRef,
    /// The wallet after the movement, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    /// The movement, as `GET /customers/{id}/credit-ledger` lists it.
    #[schema(value_type = LedgerEntry)]
    pub ledger_entry: Value,
    /// The grant credited, as `GET /customers/{id_or_external_id}/credit-grants/{id}` reads it.
    #[schema(value_type = CustomerCreditGrant)]
    pub credit_grant: Value,
    /// Why the credit came in: the grant's source, or what gave a draw back (`credit_note`;
    /// `adjustment` for a voided invoice, or a usage settlement returning what it drew).
    pub source: GrantSource,
}

/// Credit leaving a wallet: applied to an invoice, taken back by a credit note, or removed by hand.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WalletDebitedEventData {
    pub customer: CustomerRef,
    /// The wallet after the movement, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    /// The movement, as `GET /customers/{id}/credit-ledger` lists it.
    #[schema(value_type = LedgerEntry)]
    pub ledger_entry: Value,
    /// The grant the credit left, as `GET /customers/{id_or_external_id}/credit-grants/{id}` reads it.
    #[schema(value_type = CustomerCreditGrant)]
    pub credit_grant: Value,
    /// Why the credit left, as it was recorded.
    pub reason: String,
    /// Who removed it by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<EventActor>,
}

/// Why a grant's credit lapsed.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GrantLapseReason {
    Expired,
    SubscriptionEnded,
}

impl From<CreditGrantLapseReason> for GrantLapseReason {
    fn from(reason: CreditGrantLapseReason) -> Self {
        match reason {
            CreditGrantLapseReason::Expired => GrantLapseReason::Expired,
            CreditGrantLapseReason::SubscriptionEnded => GrantLapseReason::SubscriptionEnded,
        }
    }
}

/// What was left of a grant lapsed: it expired, or the subscription it was for ended.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CreditGrantExpiredEventData {
    pub customer: CustomerRef,
    /// The grant, as `GET /customers/{id_or_external_id}/credit-grants/{id}` reads it.
    #[schema(value_type = CustomerCreditGrant)]
    pub credit_grant: Value,
    /// The lapse, as `GET /customers/{id}/credit-ledger` lists it.
    #[schema(value_type = LedgerEntry)]
    pub ledger_entry: Value,
    /// In minor units of the wallet.
    pub expired_amount: i64,
    pub expired_at: ApiDateTime,
    pub reason: GrantLapseReason,
}

/// A grant not in effect yet was dated again, as the trial its offer counts from moved; no credit
/// moved.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CreditGrantUpdatedEventData {
    pub customer: CustomerRef,
    /// The wallet, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    /// The grant, as `GET /customers/{id_or_external_id}/credit-grants/{id}` reads it.
    #[schema(value_type = CustomerCreditGrant)]
    pub credit_grant: Value,
    /// When its credit becomes usable, as dated again.
    pub effective_at: ApiDateTime,
    /// When its credit expires, as dated again; absent when it never does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<ApiDateTime>,
}

/// A wallet's balance (credit on account net of usage not invoiced yet) fell below one of its
/// low-balance thresholds. Amounts in minor units of the wallet.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WalletBalanceLowEventData {
    pub customer: CustomerRef,
    /// The wallet, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    /// The balance that crossed the threshold.
    pub balance: i64,
    pub threshold: i64,
    /// The balance any subscription can use, when only part of `balance` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_balance: Option<i64>,
}

/// A wallet's balance reached zero.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WalletDepletedEventData {
    pub customer: CustomerRef,
    /// The wallet, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
}

/// A wallet's balance came back above zero.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WalletRecoveredEventData {
    pub customer: CustomerRef,
    /// The wallet, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    /// The balance it came back to, in minor units of the wallet.
    pub balance: i64,
}

/// Credit bought was spent when its money came back (a reversed payment, a refund): part of it
/// could not be taken back. Amounts in minor units of the wallet.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WalletCreditUnrecoveredEventData {
    pub customer: CustomerRef,
    /// The wallet, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invoice: Option<InvoiceRef>,
    #[serde(
        serialize_with = "common_domain::ids::string_serde_opt::serialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub payment: Option<PaymentTransactionId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_note: Option<CreditNoteRef>,
    pub cause: String,
    pub credit_taken_back: i64,
    pub credit_unrecovered: i64,
    /// What stays unrecovered of this money, every notice of it counted.
    pub credit_unrecovered_total: i64,
}

/// Credit left unrecovered was taken back since. Amounts in minor units of the wallet.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WalletCreditRecoveredEventData {
    pub customer: CustomerRef,
    /// The wallet, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invoice: Option<InvoiceRef>,
    #[serde(
        serialize_with = "common_domain::ids::string_serde_opt::serialize",
        skip_serializing_if = "Option::is_none"
    )]
    pub payment: Option<PaymentTransactionId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_note: Option<CreditNoteRef>,
    pub cause: String,
    pub credit_recovered: i64,
    pub credit_unrecovered_total: i64,
}

/// An automatic top-up's charge failed (`wallet.auto_top_up_failed`), or failed often enough to
/// suspend it (`wallet.auto_top_up_suspended`).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct AutoTopUpFailedEventData {
    pub customer: CustomerRef,
    /// The wallet, with its automatic top-up, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    /// The wallet's currency, or its credit unit's code.
    pub currency: String,
    /// The credit the charge would have bought, in minor units of the wallet.
    pub amount: i64,
    pub consecutive_failures: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suspended_at: Option<ApiDateTime>,
    pub error: String,
}

/// An automatic top-up was turned on or off, or its terms changed.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct AutoTopUpConsentChangedEventData {
    pub customer: CustomerRef,
    /// The wallet, with its automatic top-up as changed, as `GET
    /// /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    /// The wallet's currency, or its credit unit's code.
    pub currency: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_configuration_revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configuration_revision: Option<String>,
    pub actor: EventActor,
    pub changed_at: ApiDateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consent_attested_by: Option<EventActor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consent_attested_at: Option<ApiDateTime>,
}

/// A spending cap held back an automatic top-up. Amounts in minor units of `currency`.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct AutoTopUpCapReachedEventData {
    pub customer: CustomerRef,
    /// The wallet, with its automatic top-up, as `GET /customers/{id}/wallets/{wallet}` reads it.
    #[schema(value_type = Wallet)]
    pub wallet: Value,
    /// The money the cap counts (ISO 4217): the customer's currency for a credit unit wallet.
    pub currency: String,
    /// The cap's period: `daily` or `monthly`.
    pub period: String,
    pub cap: i64,
    pub attempted_amount: i64,
    pub period_start: ApiDateTime,
    pub period_end: ApiDateTime,
}

/// The period an alert was measured over; `end` absent for one that never ends.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct AlertPeriod {
    pub start: ApiDateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<ApiDateTime>,
}

/// A feature's usage reached a percentage of its limit (`entitlement.usage_threshold_reached`),
/// or the limit itself (`entitlement.limit_reached`).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct EntitlementAlertEventData {
    pub customer: CustomerRef,
    pub feature: FeatureRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    /// The metric counting the usage; absent for a limit your app counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metric_code: Option<String>,
    /// Where the threshold was crossed: across the customer, or for one of its resources (`resource`).
    /// Absent on an alert recorded before resources.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<LevelKind>,
    /// With `level: resource_type`: the resource whose limit the usage crossed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<LevelResource>,
    /// The percent of the limit crossed, `"100"` the limit itself. Rely on it rather than on
    /// the order of arrival.
    #[serde(
        rename = "threshold_percent",
        serialize_with = "crate::v2::vocab::percent_str::serialize"
    )]
    #[schema(value_type = String, format = "decimal", example = "80")]
    pub threshold_pct: u32,
    #[serde(with = "rust_decimal::serde::str")]
    #[schema(value_type = String, format = "decimal")]
    pub used: rust_decimal::Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    #[schema(value_type = String, format = "decimal")]
    pub limit: rust_decimal::Decimal,
    pub period: AlertPeriod,
    pub as_of: ApiDateTime,
    /// Always false: usage is aggregated asynchronously.
    pub exact: bool,
}

/// A grouped limit holds as many groups as it may: callers of another group are refused until
/// the period ends.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct TooManyGroupsEventData {
    pub customer: CustomerRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<FeatureRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    pub metric_code: String,
    pub group_by: String,
    pub max_groups: u32,
    pub period: AlertPeriod,
    pub as_of: ApiDateTime,
}

/// A checkout was paid but its subscription or plan change did not go through: the payment is
/// kept as the customer's credit, and the checkout is cancelled unless it had already expired.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CheckoutPaymentKeptAsCreditEventData {
    pub customer: CustomerRef,
    /// The checkout session, cancelled or expired, as `GET /checkout-sessions/{id}` reads it.
    #[schema(value_type = CheckoutSession)]
    pub checkout_session: Value,
    /// The payment kept as credit.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub payment: PaymentTransactionId,
    /// The plan the session sold, with its version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<PlanRef>,
    /// The resource the subscription was for; absent for the whole customer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceRef>,
    /// Credited to the customer, in minor units of `currency`.
    pub amount: i64,
    pub currency: String,
    /// Why the subscription or the plan change did not go through.
    pub reason: String,
}

/// How a portal cancel flow ended.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RetentionOutcome {
    /// An offer kept the subscription.
    Saved,
    /// The customer asked to be contacted; the subscription is kept.
    ContactRequested,
    /// The customer cancelled, at the end of the period.
    Cancelled,
}

impl From<retention_events::RetentionOutcome> for RetentionOutcome {
    fn from(outcome: retention_events::RetentionOutcome) -> Self {
        match outcome {
            retention_events::RetentionOutcome::Saved => RetentionOutcome::Saved,
            retention_events::RetentionOutcome::ContactRequested => {
                RetentionOutcome::ContactRequested
            }
            retention_events::RetentionOutcome::Cancelled => RetentionOutcome::Cancelled,
        }
    }
}

#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RetentionOfferKind {
    Coupon,
    PlanChange,
    Contact,
    CatalogOffer,
}

impl From<retention_events::RetentionOfferKind> for RetentionOfferKind {
    fn from(kind: retention_events::RetentionOfferKind) -> Self {
        match kind {
            retention_events::RetentionOfferKind::Coupon => RetentionOfferKind::Coupon,
            retention_events::RetentionOfferKind::PlanChange => RetentionOfferKind::PlanChange,
            retention_events::RetentionOfferKind::Contact => RetentionOfferKind::Contact,
            retention_events::RetentionOfferKind::CatalogOffer => RetentionOfferKind::CatalogOffer,
        }
    }
}

/// An offer of the cancel flow, as the customer was shown it.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct RetentionOffer {
    pub kind: RetentionOfferKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// A customer finished the portal cancel flow: kept by an offer, asking to be contacted, or
/// cancelled.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct RetentionSessionCompletedEventData {
    pub customer: CustomerRef,
    /// The subscription, as `GET /subscriptions/{id}` reads it.
    #[schema(value_type = Subscription)]
    pub subscription: Value,
    /// The cancel flow's session.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub session: RetentionSessionId,
    pub outcome: RetentionOutcome,
    /// The reason the customer picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// The cancel flow's offer accepted, or the one declined before cancelling.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retention_offer: Option<RetentionOffer>,
    /// When the accepted offer or the cancellation takes effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_date: Option<NaiveDate>,
    pub completed_at: ApiDateTime,
}

/// A customer in the portal cancel flow asked to be contacted instead of cancelling: the
/// subscription is kept.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct RetentionContactRequestedEventData {
    pub customer: CustomerRef,
    /// The subscription, as `GET /subscriptions/{id}` reads it.
    #[schema(value_type = Subscription)]
    pub subscription: Value,
    /// The cancel flow's session.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub session: RetentionSessionId,
    /// The reason the customer picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// The contact offer the customer took, as shown.
    pub retention_offer: RetentionOffer,
    /// The subscription's monthly recurring revenue when the contact was requested.
    pub mrr: Money,
    pub requested_at: ApiDateTime,
}

/// A monitor crossed its condition, or customers entered a signal's segment.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct AlertTriggeredEventData {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub alert: AlertId,
    pub name: String,
    /// `monitor` or `signal`.
    pub kind: String,
    /// `INFO`, `WARNING` or `CRITICAL`.
    pub severity: String,
    pub summary: String,
    pub metric_key: String,
    pub window_date: NaiveDate,
    /// The monitor's value; absent for a signal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The customers a signal flagged, at most 100.
    #[serde(serialize_with = "common_domain::ids::string_serde_vec::serialize")]
    pub customers: Vec<CustomerId>,
    pub triggered_at: ApiDateTime,
}

/// A customer reached an activation milestone for the first time.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CustomerMilestoneReachedEventData {
    pub customer: CustomerRef,
    /// A built-in milestone (`FIRST_INVOICE_PAID`) or one of the tenant's by its code.
    pub code: String,
    pub name: String,
    /// `built_in`, `usage` or `reported`.
    pub kind: String,
    pub occurred_at: ApiDateTime,
}

/// A customer reached the step the activation definition calls Activated.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CustomerActivatedEventData {
    pub customer: CustomerRef,
    pub step: String,
    pub activated_at: ApiDateTime,
    /// The definition the customer's state was computed under.
    pub definition_version: i32,
}

/// A customer on its way to its first payment stalled, once per reason.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CustomerActivationStalledEventData {
    pub customer: CustomerRef,
    /// `payment_failed`, `invoice_overdue`, `checkout_abandoned`, `signed_not_billing`,
    /// `quote_idle`, `no_usage` or `no_progress`.
    pub reason: String,
    /// The step not reached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    pub stalled_since: ApiDateTime,
    /// Contracted monthly recurring revenue of its live subscriptions, tax excluded.
    pub mrr: Money,
}

/// A scheduled SQL query ran: a signed link to its CSV, or why it did not run.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SqlScheduledRunCompletedEventData {
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub schedule: SqlQueryScheduleId,
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub saved_query: SqlQueryId,
    pub query_name: String,
    /// Absent when the run was refused before it started (a plan limit, an invalid query).
    /// `GET /api/v1/sql/query_runs/{run}` gives a fresh link to its CSV once `result_url` expired.
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "common_domain::ids::string_serde_opt::serialize"
    )]
    pub run: Option<SqlQueryRunId>,
    pub succeeded: bool,
    /// Why the run produced no file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_count: Option<u64>,
    /// More rows matched than the file holds (1,000,000).
    pub truncated: bool,
    /// The period `[start, end)` the run reports on, when the query takes `start` and `end`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_start: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_end: Option<NaiveDate>,
    pub ran_at: ApiDateTime,
    /// The CSV, behind a signed link valid for a day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_url: Option<String>,
}

/// What the date of a renewal notice is.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RenewalMode {
    /// The subscription renews on the date: its term auto-renews, or an annual or semiannual
    /// period ends.
    Renewing,
    /// The subscription ends on the date: a term not renewing, or an end date.
    Ending,
    /// The subscription is set to cancel on the date.
    Cancelling,
}

impl From<renewals::RenewalMode> for RenewalMode {
    fn from(mode: renewals::RenewalMode) -> Self {
        match mode {
            renewals::RenewalMode::Renewing => RenewalMode::Renewing,
            renewals::RenewalMode::Ending => RenewalMode::Ending,
            renewals::RenewalMode::Cancelling => RenewalMode::Cancelling,
        }
    }
}

/// What dates a renewal: the contract term, an annual or semiannual period, an end date, or a
/// scheduled cancellation.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RenewalSource {
    Term,
    Period,
    EndDate,
    Cancellation,
}

impl From<renewals::RenewalSource> for RenewalSource {
    fn from(source: renewals::RenewalSource) -> Self {
        match source {
            renewals::RenewalSource::Term => RenewalSource::Term,
            renewals::RenewalSource::Period => RenewalSource::Period,
            renewals::RenewalSource::EndDate => RenewalSource::EndDate,
            renewals::RenewalSource::Cancellation => RenewalSource::Cancellation,
        }
    }
}

/// How the contract term renews.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct RenewalTerm {
    pub auto_renew: bool,
    pub renewal_months: u32,
    /// Percent added at the renewal to each fee priced by one amount.
    #[serde(
        with = "rust_decimal::serde::str_option",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, format = "decimal")]
    pub uplift_percent: Option<rust_decimal::Decimal>,
    /// Days before the term's end an opt-out is still taken.
    pub notice_days: u32,
}

/// A draft could not be issued automatically (`invoice.finalize_failed`), sent once as it starts
/// failing: it is retried, and issued once what failed it is fixed.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct InvoiceFinalizeFailedEventData {
    pub invoice: InvoiceRef,
    pub customer: CustomerRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subscription: Option<SubscriptionRef>,
    pub reason: crate::webhooks::out_model::WebhookOutInvoiceFinalizeFailureReason,
    /// What to fix, fit to show a user.
    pub error: String,
    pub failed_at: ApiDateTime,
}

/// A subscription reached a notice checkpoint before it renews, its term ends or it cancels
/// (`subscription.renewal_upcoming`, R-157).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct RenewalUpcomingEventData {
    pub customer: CustomerRef,
    /// The subscription, as `GET /subscriptions/{id}` reads it.
    #[schema(value_type = Subscription)]
    pub subscription: Value,
    /// The day the subscription renews, ends or cancels.
    pub renewal_date: NaiveDate,
    pub mode: RenewalMode,
    pub source: RenewalSource,
    /// The checkpoint reached: how many days before the opt-out deadline, else the date.
    pub days_before: u32,
    /// The last day the renewal can be opted out of, for a term renewing with notice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opt_out_deadline: Option<NaiveDate>,
    /// The contract term, for a subscription under one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<RenewalTerm>,
    /// The subscription's monthly recurring revenue when the notice was made, tax excluded.
    pub mrr: Money,
    pub notified_at: ApiDateTime,
}

/// A customer or resource override with an end ends within a week
/// (`entitlement.override_ending_soon`) or has ended (`entitlement.override_ended`), once per end.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct OverrideEndingEventData {
    pub customer: CustomerRef,
    pub feature: FeatureRef,
    /// The override, as `/customers/{id}/entitlement-overrides/{id}` names it across its edits.
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub entitlement_override: common_domain::ids::EntitlementId,
    /// The stored resource it overrides; absent for the whole customer.
    #[serde(
        serialize_with = "common_domain::ids::string_serde_opt::serialize",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub resource: Option<common_domain::ids::ResourceId>,
    pub effect: String,
    #[schema(value_type = Object)]
    pub value: Value,
    pub valid_until: ApiDateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A subscription's trial ends within 7 days, once per trial end (at its start when it is
/// shorter).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct TrialEndingEventData {
    pub customer: CustomerRef,
    /// The subscription, as `GET /subscriptions/{id}` reads it.
    #[schema(value_type = Subscription)]
    pub subscription: Value,
    /// The trial's end, exclusive.
    pub end_date: NaiveDate,
    /// When billing starts, the trial converting at its end; absent when its end cancels the
    /// subscription, switches plan or waits for a decision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub billing_start_date: Option<NaiveDate>,
    /// Whether the subscription has a payment method it is charged or invoiced with.
    pub has_payment_method: bool,
    /// What the trial's end is estimated to charge first, when it converts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_charge_estimate: Option<crate::v2::trials::FirstChargeEstimate>,
}

/// A subscription's trial ended, and where it stands (`status`). Sent again when a trial
/// awaiting a payment or a decision resolves.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct TrialEndedEventData {
    pub customer: CustomerRef,
    /// The subscription, as `GET /subscriptions/{id}` reads it.
    #[schema(value_type = Subscription)]
    pub subscription: Value,
    /// The trial's end, exclusive.
    pub end_date: NaiveDate,
    /// When it ended.
    pub ended_at: ApiDateTime,
    /// Where it stands once ended.
    pub status: crate::v2::trials::TrialStatus,
}

/// An offer was applied to a subscription: its plan's start offer or a catalog offer at its
/// creation, one a coupon's code, the cancel flow or a signed quote gives, or one applied to the
/// running subscription. Sent once per application.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct OfferAppliedEventData {
    pub customer: CustomerRef,
    /// The subscription, as `GET /subscriptions/{id}` reads it.
    #[schema(value_type = Subscription)]
    pub subscription: Value,
    /// The offer applied.
    pub offer: OfferRef,
    /// The coupon whose code gave it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coupon: Option<CouponRef>,
    /// How it came to the subscription.
    pub source: GrantSourceType,
    /// The grants it gives, as the subscription's `grants` read them.
    #[schema(value_type = Vec<crate::v2::offers::SubscriptionGrant>)]
    pub grants: Vec<Value>,
    pub applied_at: ApiDateTime,
}

/// Why a grant ended: `withdrawn` its subscription never started; `subscription_ended` its
/// subscription ended; `window_ended` its window is over; `revoked` ended early on request;
/// `plan_changed` its subscription moved off the plans its coupon is restricted to.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OfferGrantEndReason {
    Withdrawn,
    SubscriptionEnded,
    WindowEnded,
    Revoked,
    PlanChanged,
}

impl From<usage_alert_events::GrantEndReason> for OfferGrantEndReason {
    fn from(reason: usage_alert_events::GrantEndReason) -> Self {
        match reason {
            usage_alert_events::GrantEndReason::Withdrawn => OfferGrantEndReason::Withdrawn,
            usage_alert_events::GrantEndReason::SubscriptionEnded => {
                OfferGrantEndReason::SubscriptionEnded
            }
            usage_alert_events::GrantEndReason::WindowEnded => OfferGrantEndReason::WindowEnded,
            usage_alert_events::GrantEndReason::Revoked => OfferGrantEndReason::Revoked,
            usage_alert_events::GrantEndReason::PlanChanged => OfferGrantEndReason::PlanChanged,
        }
    }
}

/// A grant of an offer applied to a subscription ended: its window over, its subscription
/// ended or never started, or ended early on request.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct OfferGrantEndedEventData {
    pub customer: CustomerRef,
    /// The subscription, as `GET /subscriptions/{id}` reads it.
    #[schema(value_type = Subscription)]
    pub subscription: Value,
    /// The offer that gave it.
    pub offer: OfferRef,
    /// The grant, as the subscription's `grants` read it.
    #[schema(value_type = crate::v2::offers::SubscriptionGrant)]
    pub grant: Value,
    pub reason: OfferGrantEndReason,
    /// When it ended.
    pub ended_at: ApiDateTime,
}

/// A rollout's price change on a subscription: written on it to apply on its date
/// (`subscription.price_change.scheduled`), in force (`.applied`), or withdrawn before it
/// (`.withdrawn`; a ramp withdrawn after its first step stays at that step's prices).
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct PriceChangeEventData {
    pub customer: CustomerRef,
    /// The subscription, as `GET /subscriptions/{id}` reads it.
    #[schema(value_type = Subscription)]
    pub subscription: Value,
    pub price_change: PriceChange,
    pub occurred_at: ApiDateTime,
}

/// A customer's usage charges reached a percentage of a spend limit
/// (`spend_limit.threshold_reached`), the limit itself (`spend_limit.reached`), or fell back under
/// it (`spend_limit.cleared`). Amounts in minor units of `currency`. Meteroid never stops usage:
/// `action` says what the limit's owner wants your product to do.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct SpendLimitAlertEventData {
    pub customer: CustomerRef,
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub spend_limit: SpendLimitId,
    pub currency: String,
    /// The percent of the limit reached, `"100"` the limit itself.
    #[serde(
        rename = "threshold_percent",
        serialize_with = "crate::v2::vocab::percent_str::serialize"
    )]
    #[schema(value_type = String, format = "decimal", example = "80")]
    pub threshold_pct: u32,
    /// Usage charges of the current billing periods, usage not invoiced yet included.
    pub spend: i64,
    pub amount: i64,
    #[schema(value_type = String, example = "stop")]
    pub action: crate::webhooks::out_model::WebhookOutSpendLimitAction,
    #[schema(value_type = String, example = "customer")]
    pub set_by: crate::webhooks::out_model::WebhookOutSpendLimitSetBy,
    /// When the earliest current billing period ends; absent without an active subscription.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<chrono::NaiveDate>,
    pub as_of: ApiDateTime,
    pub exact: bool,
}

/// A workflow run as its notification reads it: the run starting, or how it ended.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WorkflowRunEventData {
    pub run: WorkflowRunSummary,
}

#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WorkflowRunSummary {
    #[schema(value_type = String)]
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub id: common_domain::ids::WorkflowRunId,
    /// The workflow's id.
    #[schema(value_type = String)]
    #[serde(serialize_with = "common_domain::ids::string_serde::serialize")]
    pub workflow: common_domain::ids::WorkflowId,
    pub status: WorkflowRunState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<WorkflowRunError>,
    pub started_at: ApiDateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<ApiDateTime>,
}

#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowRunState {
    Running,
    Succeeded,
    Failed,
}

/// Why a run failed, and at which step.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct WorkflowRunError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// A customer's built-in signal raised, escalated or resolved.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CustomerSignalEventData {
    pub customer: CustomerRef,
    pub signal: CustomerSignalSummary,
}

#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct CustomerSignalSummary {
    /// One per customer and window, raised then resolved.
    pub id: String,
    /// The built-in signal, e.g. `payment_failing` or `usage_collapse`.
    pub code: String,
    pub name: String,
    /// expansion, risk, contracts or billing.
    pub category: String,
    /// info, warning or critical.
    pub severity: String,
    /// The highest severity it reached.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_severity: Option<String>,
    /// The revenue at stake, signed, in `impact_currency`'s minor units.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact_currency: Option<String>,
    pub window_date: NaiveDate,
    pub fired_at: ApiDateTime,
    /// When it was raised, escalated or resolved.
    pub occurred_at: ApiDateTime,
    /// What it measured, by signal.
    #[schema(value_type = Option<Object>)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
}

/// What the change behind an `*.updated` event replaced, beside its `data`.
#[derive(Serialize, ToSchema, Debug, Clone, PartialEq)]
pub struct PreviousAttributes {
    /// The previous value of each custom property the change set, replaced or removed (`null`
    /// where it was unset).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub custom_properties: Option<serde_json::Map<String, Value>>,
}

pub fn previous_attributes(event: &OutboxEvent) -> Option<PreviousAttributes> {
    let custom_properties = match event {
        OutboxEvent::CustomerUpdated(e) => e.previous_custom_properties.clone(),
        OutboxEvent::SubscriptionUpdated(e) => e.previous_custom_properties.clone(),
        _ => None,
    };
    custom_properties.map(|custom_properties| PreviousAttributes {
        custom_properties: Some(custom_properties),
    })
}

/// `envelope` with the event's `previous_attributes`, when its change replaced any.
pub fn with_previous_attributes(mut envelope: Value, event: &OutboxEvent) -> Value {
    if let (Some(previous), Some(fields)) = (previous_attributes(event), envelope.as_object_mut()) {
        fields.insert(
            "previous_attributes".to_owned(),
            serde_json::to_value(previous).unwrap_or(Value::Null),
        );
    }
    envelope
}

/// The schema of an event type's `data`: a resource's own for an event about one, else the
/// notification's.
pub fn data_schema(event: WebhookOutEventTypeEnum) -> &'static str {
    use WebhookOutEventTypeEnum as E;
    match event {
        E::CustomerCreated | E::CustomerUpdated => "Customer",
        E::SubscriptionCreated
        | E::SubscriptionUpdated
        | E::SubscriptionCancelled
        | E::SubscriptionEnded => "Subscription",
        E::InvoiceCreated
        | E::InvoiceFinalized
        | E::InvoicePaid
        | E::InvoiceVoided
        | E::InvoiceClosed
        | E::InvoiceMarkedUncollectible
        | E::InvoiceConsolidated
        | E::InvoiceAccountingPdfGenerated => "Invoice",
        E::InvoiceDeleted => "DeletedInvoice",
        E::CreditNoteCreated | E::CreditNoteFinalized | E::CreditNoteVoided => "CreditNote",
        E::PlanCreated | E::PlanPublished | E::PlanArchived => "Plan",
        E::ProductCreated | E::ProductUpdated | E::ProductArchived => "Product",
        E::BillableMetricCreated | E::BillableMetricUpdated | E::BillableMetricArchived => "Metric",
        E::CouponCreated | E::CouponUpdated | E::CouponArchived => "Coupon",
        E::AddOnCreated | E::AddOnUpdated | E::AddOnArchived => "AddOn",
        E::RefundIssued
        | E::RefundSettled
        | E::RefundFailed
        | E::PaymentReversed
        | E::PaymentReinstated
        | E::PaymentFailed
        | E::PaymentSucceeded => "PaymentEventData",
        E::QuoteAccepted
        | E::QuoteConverted
        | E::QuoteSent
        | E::QuoteDeclined
        | E::QuoteCancelled
        | E::QuoteExpired
        | E::QuoteConversionFailed => "QuoteEventData",
        E::WalletFunded => "WalletFundedEventData",
        E::WalletDebited => "WalletDebitedEventData",
        E::CreditGrantExpired => "CreditGrantExpiredEventData",
        E::CreditGrantUpdated => "CreditGrantUpdatedEventData",
        E::WalletBalanceLow => "WalletBalanceLowEventData",
        E::WalletDepleted => "WalletDepletedEventData",
        E::WalletRecovered => "WalletRecoveredEventData",
        E::WalletCreditUnrecovered => "WalletCreditUnrecoveredEventData",
        E::WalletCreditRecovered => "WalletCreditRecoveredEventData",
        E::AutoTopUpFailed | E::AutoTopUpSuspended => "AutoTopUpFailedEventData",
        E::AutoTopUpConsentChanged => "AutoTopUpConsentChangedEventData",
        E::AutoTopUpCapReached => "AutoTopUpCapReachedEventData",
        E::EntitlementUsageThresholdReached | E::EntitlementLimitReached => {
            "EntitlementAlertEventData"
        }
        E::EntitlementTooManyGroups => "TooManyGroupsEventData",
        E::CheckoutPaymentKeptAsCredit => "CheckoutPaymentKeptAsCreditEventData",
        E::SpendLimitThresholdReached | E::SpendLimitReached | E::SpendLimitCleared => {
            "SpendLimitAlertEventData"
        }
        E::RetentionSessionCompleted => "RetentionSessionCompletedEventData",
        E::RetentionContactRequested => "RetentionContactRequestedEventData",
        E::FeatureRequestCreated | E::FeatureRequestResolved => "FeatureRequest",
        E::SqlScheduledRunCompleted => "SqlScheduledRunCompletedEventData",
        E::AlertTriggered => "AlertTriggeredEventData",
        E::CustomerMilestoneReached => "CustomerMilestoneReachedEventData",
        E::CustomerActivated => "CustomerActivatedEventData",
        E::CustomerActivationStalled => "CustomerActivationStalledEventData",
        E::SubscriptionRenewalUpcoming => "RenewalUpcomingEventData",
        E::InvoiceFinalizeFailed => "InvoiceFinalizeFailedEventData",
        E::EntitlementOverrideEndingSoon | E::EntitlementOverrideEnded => "OverrideEndingEventData",
        E::SubscriptionTrialEndingSoon => "TrialEndingEventData",
        E::WorkflowRunStarted | E::WorkflowRunSucceeded | E::WorkflowRunFailed => {
            "WorkflowRunEventData"
        }
        E::CustomerSignalRaised | E::CustomerSignalEscalated | E::CustomerSignalResolved => {
            "CustomerSignalEventData"
        }
        E::SubscriptionTrialEnded => "TrialEndedEventData",
        E::OfferApplied => "OfferAppliedEventData",
        E::OfferGrantEnded => "OfferGrantEndedEventData",
        E::SubscriptionPriceChangeScheduled
        | E::SubscriptionPriceChangeApplied
        | E::SubscriptionPriceChangeWithdrawn => "PriceChangeEventData",
    }
}

/// The GET whose answer an event about a resource carries in `data`; none for a notification.
pub fn read_as(event: WebhookOutEventTypeEnum) -> Option<&'static str> {
    match data_schema(event) {
        "Customer" => Some("GET /api/v2/customers/{id_or_external_id}"),
        "Subscription" => Some("GET /api/v2/subscriptions/{id_or_external_id}"),
        "Invoice" => Some("GET /api/v2/invoices/{id}"),
        "CreditNote" => Some("GET /api/v2/credit-notes/{id}"),
        "Plan" => Some("GET /api/v2/plans/{id_or_code}?version=<the event's version>"),
        "Product" => Some("GET /api/v2/products/{id_or_code}"),
        "Metric" => Some("GET /api/v2/metrics/{id_or_code}"),
        "Coupon" => Some("GET /api/v2/coupons/{id_or_code}"),
        "AddOn" => Some("GET /api/v2/add-ons/{id_or_code}"),
        "FeatureRequest" => Some("GET /api/v2/feature-requests/{id}"),
        _ => None,
    }
}

/// What the `Webhooks` tag says of payload versions, a paragraph of its own.
pub const VERSIONS_NOTE: &str = "**Payload versions.** An endpoint's `api_version` pins its \
     payloads. At a v2 version, each event is `{id, type, created_at, api_version, data}`, \
     `data` being the resource as its v2 GET returns it. An endpoint takes the creating \
     request's `Meteroid-Version`, or the latest; one created through v1 gets v1 payloads. Only \
     a `PATCH` of its `api_version` changes it. A resource deleted before its event is processed \
     comes as its `id` alone.";

/// What the `Webhooks` tag says of ordering and recovery, a paragraph of its own.
pub const DELIVERY_NOTE: &str = "**Ordering and retries.** Events arrive out of order, several \
     at once. A failed delivery is retried after 5 seconds, 5 and 30 minutes, 2, 5, 10 and 10 \
     hours (8 attempts in all) while later events go through. Order by `created_at`, deduplicate \
     by `id`, and compare `data.updated_at` with what you hold. `GET /api/v2/webhooks/events` \
     lists 30 days of payloads, to catch up after an outage.";

/// The schema of an event type's whole payload, named after it (`invoice.paid` is
/// `InvoicePaidEvent`), its `type` that one value: a member of the `WebhookEvent` union.
pub fn envelope_schema(event: WebhookOutEventTypeEnum) -> String {
    let mut name = String::new();
    for part in event.to_string().split(['.', '_']) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            name.extend(first.to_uppercase());
            name.push_str(chars.as_str());
        }
    }
    name.push_str("Event");
    name
}

/// The event types whose payload carries `previous_attributes`.
pub const PREVIOUS_ATTRIBUTES_EVENTS: [&str; 2] = ["customer.updated", "subscription.updated"];

/// The notifications' `data` schemas, which the v2 document holds beside the resources' for the
/// webhooks it publishes (`document::attach_webhooks`).
#[derive(OpenApi)]
#[openapi(components(schemas(
    PreviousAttributes,
    DeletedInvoice,
    PaymentEventData,
    QuoteEventData,
    WalletFundedEventData,
    WalletDebitedEventData,
    CreditGrantExpiredEventData,
    CreditGrantUpdatedEventData,
    WalletBalanceLowEventData,
    WalletDepletedEventData,
    WalletRecoveredEventData,
    WalletCreditUnrecoveredEventData,
    WalletCreditRecoveredEventData,
    AutoTopUpFailedEventData,
    AutoTopUpConsentChangedEventData,
    AutoTopUpCapReachedEventData,
    EntitlementAlertEventData,
    TooManyGroupsEventData,
    SpendLimitAlertEventData,
    CheckoutPaymentKeptAsCreditEventData,
    RetentionSessionCompletedEventData,
    RetentionContactRequestedEventData,
    SqlScheduledRunCompletedEventData,
    AlertTriggeredEventData,
    CustomerMilestoneReachedEventData,
    CustomerActivatedEventData,
    CustomerActivationStalledEventData,
    RenewalUpcomingEventData,
    InvoiceFinalizeFailedEventData,
    WorkflowRunEventData,
    CustomerSignalEventData,
    OverrideEndingEventData,
    TrialEndingEventData,
    TrialEndedEventData,
    OfferAppliedEventData,
    OfferGrantEndedEventData,
    PriceChangeEventData,
    crate::v2::feature_requests::FeatureRequest,
)))]
pub struct WebhookPayloadsDoc;

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::{BaseId, EventId};
    use strum::IntoEnumIterator;

    #[test]
    fn a_workflow_is_system_on_v1_and_workflow_on_v2() {
        let workflow = common_domain::ids::WorkflowId::new().as_base62();
        let v1 = WebhookOutActor {
            actor_type: WebhookOutActorType::System,
            id: Some(workflow.clone()),
        };
        assert_eq!(
            EventActor::from(v1),
            EventActor {
                actor_type: EventActorType::Workflow,
                id: Some(workflow),
            }
        );
        let system = EventActor::from(WebhookOutActor {
            actor_type: WebhookOutActorType::System,
            id: None,
        });
        assert_eq!(system.actor_type, EventActorType::System);
    }

    #[test]
    fn every_event_type_names_its_schemas() {
        let documented = serde_json::to_value(WebhookPayloadsDoc::openapi()).unwrap();
        let schemas = documented["components"]["schemas"].as_object().unwrap();
        for event in WebhookOutEventTypeEnum::iter() {
            let data = data_schema(event);
            let envelope = envelope_schema(event);
            assert!(envelope.ends_with("Event"), "{event}: {envelope}");
            assert_ne!(envelope, data, "{event}");
            if data.ends_with("EventData") || data == "DeletedInvoice" {
                assert!(schemas.contains_key(data), "{event}: {data} is documented");
            }
        }
        assert_eq!(
            envelope_schema(WebhookOutEventTypeEnum::InvoicePaid),
            "InvoicePaidEvent"
        );
        assert_eq!(
            envelope_schema(WebhookOutEventTypeEnum::WalletFunded),
            "WalletFundedEvent"
        );
        assert_eq!(
            envelope_schema(WebhookOutEventTypeEnum::SqlScheduledRunCompleted),
            "SqlScheduledRunCompletedEvent"
        );
        let names: std::collections::BTreeSet<String> = WebhookOutEventTypeEnum::iter()
            .map(envelope_schema)
            .collect();
        assert_eq!(names.len(), WebhookOutEventTypeEnum::iter().count());
    }

    /// `offer.applied`, `offer.grant_ended` and the trial events carry refs, the grants as a
    /// subscription reads them and v2's date names; nothing kept "for one release".
    #[test]
    fn offer_and_trial_payloads_read_as_v2_names_them() {
        use common_domain::ids::BaseId;
        let customer = CustomerRef {
            id: CustomerId::new(),
            external_id: Some("northwind".to_owned()),
            name: "Northwind".to_owned(),
        };
        let offer = offer_ref(OfferId::new(), "winter-2026", "Winter 2026");
        let grant = json!({"type": "discount", "id": OfferGrantId::new().to_string()});
        let keys = |value: &Value| -> Vec<String> {
            let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            keys
        };

        let applied = serde_json::to_value(OfferAppliedEventData {
            customer: customer.clone(),
            subscription: json!({"id": "sub_1"}),
            offer: offer.clone(),
            coupon: None,
            source: GrantSourceType::Retention,
            grants: vec![grant.clone()],
            applied_at: ApiDateTime::default(),
        })
        .unwrap();
        assert_eq!(
            applied["offer"],
            json!({"id": offer.id.to_string(), "code": "winter-2026", "name": "Winter 2026"})
        );
        assert_eq!(applied["source"], "retention");
        assert_eq!(applied["grants"], json!([grant]));
        assert!(applied.get("coupon").is_none());

        let ended = serde_json::to_value(OfferGrantEndedEventData {
            customer: customer.clone(),
            subscription: json!({"id": "sub_1"}),
            offer,
            grant: grant.clone(),
            reason: usage_alert_events::GrantEndReason::Revoked.into(),
            ended_at: ApiDateTime::default(),
        })
        .unwrap();
        assert_eq!(
            keys(&ended),
            [
                "customer",
                "ended_at",
                "grant",
                "offer",
                "reason",
                "subscription"
            ]
        );
        assert_eq!(ended["reason"], "revoked");
        assert_eq!(ended["grant"], grant);

        let day = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        let ending = serde_json::to_value(TrialEndingEventData {
            customer: customer.clone(),
            subscription: json!({"id": "sub_1"}),
            end_date: day,
            billing_start_date: Some(day),
            has_payment_method: true,
            first_charge_estimate: None,
        })
        .unwrap();
        assert_eq!(
            keys(&ending),
            [
                "billing_start_date",
                "customer",
                "end_date",
                "has_payment_method",
                "subscription"
            ]
        );
        let trial_ended = serde_json::to_value(TrialEndedEventData {
            customer,
            subscription: json!({"id": "sub_1"}),
            end_date: day,
            ended_at: ApiDateTime::default(),
            status: meteroid_domain::trials::TrialOutcome::AwaitingDecision.into(),
        })
        .unwrap();
        assert_eq!(trial_ended["status"], "awaiting_decision");
        assert!(trial_ended.get("outcome").is_none());
        assert_eq!(
            data_schema(WebhookOutEventTypeEnum::OfferGrantEnded),
            "OfferGrantEndedEventData"
        );
        assert_eq!(
            envelope_schema(WebhookOutEventTypeEnum::OfferGrantEnded),
            "OfferGrantEndedEvent"
        );
    }

    #[test]
    fn a_catalog_offer_reads_as_its_kind() {
        let offer = RetentionOffer {
            kind: retention_events::RetentionOfferKind::CatalogOffer.into(),
            title: Some("Stay with credit".to_owned()),
        };
        assert_eq!(
            serde_json::to_value(offer).unwrap(),
            json!({"kind": "catalog_offer", "title": "Stay with credit"})
        );
    }

    #[test]
    fn a_contact_request_carries_its_offer_and_mrr() {
        use common_domain::ids::BaseId;
        let session = RetentionSessionId::new();
        let data = serde_json::to_value(RetentionContactRequestedEventData {
            customer: CustomerRef {
                id: CustomerId::new(),
                external_id: None,
                name: "Northwind".to_owned(),
            },
            subscription: json!({"id": "sub_1"}),
            session,
            reason: Some("Too expensive".to_owned()),
            comment: None,
            retention_offer: RetentionOffer {
                kind: RetentionOfferKind::Contact,
                title: Some("Talk to us".to_owned()),
            },
            mrr: Money {
                amount: 4_900,
                currency: "EUR".to_owned(),
            },
            requested_at: ApiDateTime::default(),
        })
        .unwrap();
        assert_eq!(data["session"], session.to_string());
        assert_eq!(data["reason"], "Too expensive");
        assert!(data.get("comment").is_none(), "{data:#}");
        assert_eq!(
            data["retention_offer"],
            json!({"kind": "contact", "title": "Talk to us"})
        );
        assert_eq!(data["mrr"], json!({"amount": 4_900, "currency": "EUR"}));
        assert!(data["requested_at"].is_string());
        assert_eq!(
            data_schema(WebhookOutEventTypeEnum::RetentionContactRequested),
            "RetentionContactRequestedEventData"
        );
        assert_eq!(
            envelope_schema(WebhookOutEventTypeEnum::RetentionContactRequested),
            "RetentionContactRequestedEvent"
        );
    }

    #[test]
    fn an_envelope_carries_its_version_and_data() {
        let id = EventId::default();
        let payload = envelope(
            id,
            "invoice.paid",
            ApiDateTime::default(),
            "2026-12-04",
            &json!({"id": "inv_1"}),
        );
        assert_eq!(
            payload,
            json!({
                "id": id.to_string(),
                "type": "invoice.paid",
                "created_at": "1970-01-01T00:00:00.000Z",
                "api_version": "2026-12-04",
                "data": {"id": "inv_1"},
            })
        );
    }
}
