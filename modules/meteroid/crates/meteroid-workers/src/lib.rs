use crate::pgmq::processors;
use hubspot_client::client::HubspotClient;
use meteroid_app::config::Config;
use meteroid_app::services::credit_note_rendering::CreditNotePdfRenderingService;
use meteroid_app::services::currency_rates::CurrencyRatesService;
use meteroid_app::services::egress::Egress;
use meteroid_app::services::idempotency::IdempotencyService;
use meteroid_app::services::instance_telemetry::InstanceTelemetryService;
use meteroid_app::services::invoice_rendering::PdfRenderingService;
use meteroid_app::services::storage::S3Storage;
use meteroid_domain::enums::BatchJobTypeEnum;
use meteroid_domain::pgmq::{PgmqQueue, QueueConsumer};
use meteroid_kit::{Modules, WorkerContext};
use meteroid_mailer::service::MailerService;
use meteroid_store::Services;
use pennylane_client::client::PennylaneClient;
use std::sync::Arc;
use strum::IntoEnumIterator;

pub mod batch_jobs;
pub mod billing;

pub mod misc;
pub mod pgmq;
pub mod run;
pub use meteroid_app::workers::utils;
pub mod webhook_delivery;

//
// #[derive(Debug, Clone, Envconfig)]
// struct WorkerConfig {
//     #[envconfig(from = "ENABLE_OUTBOX_WORKER", default = "true")]
//     enable_outbox_worker: bool,
//
//     #[envconfig(from = "ENABLE_PDF_WORKER", default = "true")]
//     enable_pdf_worker: bool,
//
//     #[envconfig(from = "ENABLE_WEBHOOK_WORKER", default = "true")]
//     enable_webhook_worker: bool,
//
//     #[envconfig(from = "ENABLE_LIFECYCLE_WORKER", default = "true")]
//     enable_lifecycle_worker: bool,
//
//     #[envconfig(from = "ENABLE_SCHEDULED_WORKER", default = "true")]
//     enable_scheduled_worker: bool,
//
//     #[envconfig(from = "WORKER_CONCURRENCY", default = "1")]
//     worker_concurrency: usize,
// }

#[allow(clippy::too_many_arguments)]
pub async fn spawn_workers(
    store: Arc<meteroid_store::Store>,
    services: Arc<Services>,
    metering: Arc<meteroid_app::clients::usage::MeteringUsageClient>,
    object_store_service: Arc<S3Storage>,
    currency_rates_service: Arc<dyn CurrencyRatesService>,
    pdf_rendering_service: Arc<PdfRenderingService>,
    credit_note_pdf_rendering_service: Arc<CreditNotePdfRenderingService>,
    mailer_service: Arc<dyn MailerService>,
    idempotency: Arc<dyn IdempotencyService>,
    config: &Config,
    modules: &Modules,
    egress: &Egress,
) -> Result<(), egress_http::EgressError> {
    let hubspot_client = Arc::new(HubspotClient::default());
    let pennylane_client = Arc::new(PennylaneClient::default());

    // TODO add config to only spawn some
    let mut join_set = tokio::task::JoinSet::new();
    let mut consumed: Vec<PgmqQueue> = Vec::new();

    let public_url = config.public_url.clone();
    let rest_api_external_url = config.rest_api_external_url.clone();
    let entitlements = modules.entitlements(&store);
    let analytics = modules.analytics_hook(&store, config, egress);

    {
        let (store, services, analytics) = (store.clone(), services.clone(), analytics.clone());
        let modules = modules.clone();
        let concurrency = config.workers.sandbox_seed_concurrency;
        join_set.spawn(async move {
            meteroid_kit::run_sandbox_seed_queue(store, services, analytics, modules, concurrency)
                .await;
        });
    }

    // Outbox fan-out is done at publish time via pgmq topic routing
    // (producers call send_batch_topic in-tx), so there is no dispatcher worker.

    {
        let store = store.clone();
        consumed.push(PgmqQueue::InvoicePdfRequest);
        join_set.spawn(async move {
            processors::run_pdf_render(store, pdf_rendering_service).await;
        });
    }
    {
        let store = store.clone();
        consumed.push(PgmqQueue::CreditNotePdfRequest);
        join_set.spawn(async move {
            processors::run_credit_note_pdf_render(store, credit_note_pdf_rendering_service).await;
        });
    }
    {
        let delivery_worker = webhook_delivery::WebhookDeliveryWorker::new(store.clone(), egress)?;

        {
            let store = store.clone();
            let services = services.clone();
            let entitlements = entitlements.clone();
            consumed.push(PgmqQueue::WebhookOut);
            join_set.spawn(async move {
                processors::run_webhook_out(store, services, entitlements).await;
            });
        }

        join_set.spawn(async move {
            delivery_worker.run().await;
        });
    }
    {
        if config.oauth.hubspot.is_enabled() {
            let store = store.clone();
            consumed.push(PgmqQueue::HubspotSync);
            join_set.spawn(async move {
                processors::run_hubspot_sync(store, hubspot_client).await;
            });
        } else {
            log::debug!("Hubspot OAuth is not configured: its sync queue is drained.");
        }
    }
    {
        if config.oauth.pennylane.is_enabled() {
            let store = store.clone();
            let object_store_service = object_store_service.clone();
            consumed.push(PgmqQueue::PennylaneSync);
            join_set.spawn(async move {
                processors::run_pennylane_sync(store, pennylane_client, object_store_service).await;
            });
        } else {
            log::debug!("Pennylane OAuth is not configured: its sync queue is drained.");
        }
    }
    {
        let store = store.clone();
        let services = services.clone();
        consumed.push(PgmqQueue::InvoiceOrchestration);
        join_set.spawn(async move {
            processors::run_invoice_orchestration(store, services).await;
        });
    }
    {
        let store = store.clone();
        consumed.push(PgmqQueue::VatValidation);
        join_set.spawn(async move {
            processors::run_vat_validation(store).await;
        });
    }
    {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        let usage_client = services.usage_clients();
        let analytics = analytics.clone();
        let object_store_service = object_store_service.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::TenantDeletionCleanup,
        ));
        let schedule = config.workers.tenant_deletion_cleanup_cron.clone();
        join_set.spawn(async move {
            misc::tenant_deletion_cleanup::run_tenant_deletion_cleanup_worker(
                store,
                usage_client,
                analytics,
                object_store_service,
                elector,
                schedule,
            )
            .await;
        });
    }
    {
        let store = store.clone();
        let services = services.clone();
        consumed.push(PgmqQueue::PaymentRequest);
        join_set.spawn(async move {
            processors::run_payment_request(store, services).await;
        });
    }
    {
        let store = store.clone();
        let services = services.clone();
        let object_store_service = object_store_service.clone();
        consumed.push(PgmqQueue::WebhookIn);
        join_set.spawn(async move {
            processors::run_webhook_in(store, services, object_store_service).await;
        });
    }
    {
        let store = store.clone();
        let services = services.clone();
        let object_store_service = object_store_service.clone();
        let email_footer = modules.email_footer(&store, &entitlements);
        let quote_documents = modules.quote_documents(&meteroid_kit::QuoteDocumentsDeps {
            config: config.clone(),
            store: (*store).clone(),
            object_store: object_store_service.clone(),
            feature_resolver: entitlements.clone(),
        });
        consumed.push(PgmqQueue::SendEmailRequest);
        join_set.spawn(async move {
            processors::run_email_sender(
                store,
                services,
                mailer_service,
                object_store_service,
                public_url,
                rest_api_external_url,
                email_footer,
                quote_documents,
            )
            .await;
        });
    }
    {
        let store = store.clone();
        let services = services.clone();
        consumed.push(PgmqQueue::QuoteConversion);
        join_set.spawn(async move {
            processors::run_quote_conversion(store, services).await;
        });
    }

    {
        let store = store.clone();
        join_set.spawn(async move {
            misc::checkout_session_cleanup::run_checkout_session_cleanup_worker(store).await;
        });
    }

    {
        let store = store.clone();
        join_set.spawn(async move {
            misc::portal_token_cleanup::run_portal_token_cleanup_worker(store).await;
        });
    }

    {
        let store = store.clone();
        join_set.spawn(async move {
            misc::quote_expiry::run_quote_expiry_worker(store).await;
        });
    }

    {
        use meteroid_store::leader_lock::{LeaderLock, PgLeaderElection};

        let store = store.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::IdempotencyKeyCleanup,
        ));
        join_set.spawn(async move {
            misc::idempotency_key_cleanup::run_idempotency_key_cleanup_worker(store, elector).await;
        });
    }

    {
        use meteroid_store::leader_lock::{LeaderLock, PgLeaderElection};

        let store = store.clone();
        let entitlements = entitlements.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::RenewalNotices,
        ));
        join_set.spawn(async move {
            misc::renewal_notices::run_renewal_notices_worker(store, entitlements, elector).await;
        });
    }

    {
        use meteroid_store::leader_lock::{LeaderLock, PgLeaderElection};

        let store = store.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::LifecycleNotices,
        ));
        join_set.spawn(async move {
            misc::lifecycle_notices::run_lifecycle_notices_worker(store, elector).await;
        });
    }

    {
        let store = store.clone();
        join_set.spawn(async move {
            misc::customer_credit::run_customer_credit_worker(store).await;
        });
    }

    {
        let services = services.clone();
        join_set.spawn(async move {
            misc::customer_credit::run_wallet_purchase_worker(services).await;
        });
    }

    {
        let services = services.clone();
        join_set.spawn(async move {
            misc::contract_milestones::run_contract_milestones_worker(services).await;
        });
    }

    {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::CreditInputFeed,
        ));
        join_set.spawn(async move {
            misc::credit_input_feed::run_credit_input_feed_worker(store, elector).await;
        });
    }

    {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::AbandonedPurchaseCleanup,
        ));
        join_set.spawn(async move {
            misc::abandoned_purchase_cleanup::run_abandoned_purchase_cleanup_worker(store, elector)
                .await;
        });
    }

    {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::VatRevalidation,
        ));
        let schedule = config.workers.vat_revalidation_cron.clone();
        join_set.spawn(async move {
            misc::vat_revalidation_worker::run_vat_revalidation_worker(store, elector, schedule)
                .await;
        });
    }

    {
        use meteroid_store::leader_lock::{LeaderLock, PgLeaderElection};

        let store = store.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::EntitlementValidityScan,
        ));
        let schedule = config.workers.entitlement_validity_scan_cron.clone();
        join_set.spawn(async move {
            misc::entitlement_validity_scan::run_entitlement_validity_scan_worker(
                store, elector, schedule,
            )
            .await;
        });
    }

    if config.workers.payment_reminders_enabled {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let services = services.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::PaymentReminderSweep,
        ));
        let schedule = config.workers.payment_reminder_sweep_cron.clone();
        join_set.spawn(async move {
            misc::payment_reminder_sweeper::run_payment_reminder_sweeper(
                services, elector, schedule,
            )
            .await;
        });
    }

    if config.workers.card_expiry_notices_enabled {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let services = services.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::CardExpirySweep,
        ));
        let schedule = config.workers.card_expiry_sweep_cron.clone();
        join_set.spawn(async move {
            misc::card_expiry_sweeper::run_card_expiry_sweeper(services, elector, schedule).await;
        });
    }

    {
        let ctx = WorkerContext {
            config: config.clone(),
            store: store.clone(),
            services: services.clone(),
            feature_resolver: entitlements.clone(),
            analytics: analytics.clone(),
            pending_usage: metering,
            egress: egress.clone(),
            object_store: object_store_service.clone(),
            saved_sql: modules.saved_sql_queries(&store, config, entitlements.clone()),
            team_channels: modules.team_channels(&store, egress),
            portal_policies: modules.portal_policies(&store),
            usage_costs: modules.usage_cost_hooks(&entitlements),
            credit_policy: modules.credit_policy(&store, &entitlements),
            portal_self_service: modules.portal_self_service(&store, &services, &entitlements),
            schedule_writes: modules.schedule_writes(&entitlements),
            feature_requests: modules.feature_request_intake(&store),
        };
        for module in &modules.workers {
            module.spawn(&ctx, &mut join_set);
        }
    }
    for queue in queues_to_drain(&consumed, |q| modules.consumes(q)) {
        let store = store.clone();
        join_set.spawn(async move {
            processors::run_noop(store, queue).await;
        });
    }

    // Batch job worker
    {
        let store = store.clone();
        let object_store_service = object_store_service.clone();
        let services = services.clone();
        let usage_client = services.usage_clients();
        let idempotency = idempotency.clone();
        let analytics = analytics.clone();
        let entitlements = entitlements.clone();
        join_set.spawn(async move {
            // Captured before the worker takes ownership of them below: the export processors
            // write their files through their own object-store handle.
            let export_object_store = object_store_service.clone();
            let export_store = store.clone();

            let mut worker =
                batch_jobs::worker::BatchJobWorker::new(store.clone(), object_store_service);

            worker.register_processor(
                BatchJobTypeEnum::EventCsvImport,
                Arc::new(batch_jobs::processors::EventCsvProcessor::new(
                    usage_client,
                    store.clone(),
                )),
            );
            worker.register_processor(
                BatchJobTypeEnum::CustomerCsvImport,
                Arc::new(batch_jobs::processors::CustomerCsvProcessor::new(store)),
            );
            worker.register_processor(
                BatchJobTypeEnum::SubscriptionCsvImport,
                Arc::new(batch_jobs::processors::SubscriptionCsvProcessor::new(
                    (*services).clone(),
                    idempotency,
                    analytics,
                    entitlements,
                )),
            );
            worker.register_processor(
                BatchJobTypeEnum::SignupPlanBackfill,
                Arc::new(batch_jobs::processors::SignupPlanBackfillProcessor::new(
                    (*services).clone(),
                )),
            );
            worker.register_processor(
                BatchJobTypeEnum::TaxReportExport,
                Arc::new(batch_jobs::processors::TaxReportExportProcessor::new(
                    export_store.clone(),
                    export_object_store.clone(),
                )),
            );
            worker.register_processor(
                BatchJobTypeEnum::InvoiceRegisterExport,
                Arc::new(batch_jobs::processors::InvoiceRegisterExportProcessor::new(
                    export_store.clone(),
                    export_object_store.clone(),
                )),
            );
            worker.register_processor(
                BatchJobTypeEnum::ArAgingExport,
                Arc::new(batch_jobs::processors::ArAgingExportProcessor::new(
                    export_store.clone(),
                    export_object_store.clone(),
                )),
            );
            worker.register_processor(
                BatchJobTypeEnum::PaymentRegisterExport,
                Arc::new(batch_jobs::processors::PaymentRegisterExportProcessor::new(
                    export_store,
                    export_object_store,
                )),
            );

            let worker = Arc::new(worker);
            worker.run().await;
        });
    }

    {
        let store = store.clone();
        join_set.spawn(async move {
            misc::currency_rates_worker::run_currency_rates_worker(&store, &currency_rates_service)
                .await;
        });
    }

    {
        use meteroid_store::leader_lock::{LeaderLock, PgLeaderElection};

        let telemetry = Arc::new(InstanceTelemetryService::new(
            (*store).clone(),
            config.instance_telemetry.clone(),
            config.object_store_uri.clone(),
            modules.ids(),
        ));
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::TelemetryReport,
        ));
        join_set.spawn(async move {
            misc::instance_telemetry_worker::run(telemetry, elector).await;
        });
    }

    {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        let services = services.clone();
        // Lost-return backstop for hosted in-flow captures on webhook-less
        // (`PollingRequired`) providers. Single replica, same kill switch as
        // reconciliation.
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::HostedPaymentSweep,
        ));
        let enabled = config.workers.reconciliation_enabled;
        join_set.spawn(async move {
            misc::hosted_payment_sweeper::run_hosted_payment_sweeper(services, elector, enabled)
                .await;
        });
    }

    {
        use meteroid_store::repositories::connectors::ConnectorsInterface;

        use distributed_lock::LeaderElection;
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        // Endpoints registered by an older release only know that release's event types. One
        // replica is enough: the others would only replay the same idempotent provider calls.
        let elector =
            PgLeaderElection::new(store.pool.clone(), LeaderLock::WebhookSubscriptionSync);
        join_set.spawn(async move {
            let guard = match elector.try_acquire().await {
                Ok(Some(guard)) => guard,
                Ok(None) => return,
                Err(e) => {
                    log::warn!("Webhook subscription sync skipped, leader election failed: {e:?}");
                    return;
                }
            };
            match store.sync_all_webhook_subscriptions().await {
                Ok(n) => {
                    log::info!("Synced webhook subscriptions on {n} self-registered endpoints")
                }
                Err(e) => log::warn!("Webhook subscription sync failed: {e:?}"),
            }
            guard.release().await;
        });
    }
    {
        use distributed_lock::LeaderElection;
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        let elector = PgLeaderElection::new(store.pool.clone(), LeaderLock::SecretsReencryption);
        join_set.spawn(async move {
            let guard = match elector.try_acquire().await {
                Ok(Some(guard)) => guard,
                Ok(None) => return,
                Err(e) => {
                    log::warn!("Secrets re-encryption skipped, leader election failed: {e:?}");
                    return;
                }
            };
            match store.reencrypt_legacy_secrets().await {
                Ok(report) if report == Default::default() => {}
                Ok(report) => log::info!("Re-encrypted legacy secrets: {report:?}"),
                Err(e) => log::warn!("Secrets re-encryption failed: {e:?}"),
            }
            guard.release().await;
        });
    }
    {
        use distributed_lock::LeaderElection;
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        let elector = PgLeaderElection::new(store.pool.clone(), LeaderLock::LegacyPlanUpgrade);
        join_set.spawn(async move {
            let guard = match elector.try_acquire().await {
                Ok(Some(guard)) => guard,
                Ok(None) => return,
                Err(e) => {
                    log::warn!("v1 plan upgrade skipped, leader election failed: {e:?}");
                    return;
                }
            };
            match store.upgrade_legacy_plan_versions().await {
                Ok(report) if report == Default::default() => {}
                Ok(report) => log::info!("Upgraded v1 plan versions: {report:?}"),
                Err(e) => log::warn!("v1 plan upgrade failed: {e:?}"),
            }
            guard.release().await;
        });
    }
    {
        use distributed_lock::LeaderElection;
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        // Debts carried before the upgrade that no invoice takes any more reopen, once (B12).
        let services = services.clone();
        let elector = PgLeaderElection::new(store.pool.clone(), LeaderLock::StrandedDebtsReopen);
        join_set.spawn(async move {
            let guard = match elector.try_acquire().await {
                Ok(Some(guard)) => guard,
                Ok(None) => return,
                Err(e) => {
                    log::warn!(
                        "Stranded carried debts not reopened, leader election failed: {e:?}"
                    );
                    return;
                }
            };
            match services.reopen_stranded_debts().await {
                Ok(0) => {}
                Ok(reopened) => {
                    log::info!("Reopened {reopened} invoices of stranded carried debts")
                }
                Err(e) => log::warn!("Stranded carried debts not reopened: {e:?}"),
            }
            guard.release().await;
        });
    }
    {
        let services = services.clone();
        join_set.spawn(async move {
            billing::controller::run_worker(services).await;
        });
    }
    {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let services = services.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::BillingControllerSweep,
        ));
        let schedule = config.workers.billing_controller_sweep_cron.clone();
        join_set.spawn(async move {
            // The origins the migration left pending are decided at start, not at the first sweep.
            let mut left = i64::MAX;
            loop {
                match services.decide_pending_window_origins().await {
                    Ok(pending) if pending > 0 && pending < left => left = pending,
                    Ok(pending) => {
                        if pending > 0 {
                            log::warn!("{pending} plan windows still have no cadence origin");
                        }
                        break;
                    }
                    Err(error) => {
                        log::error!("cadence origins not decided at start: {error:?}");
                        break;
                    }
                }
            }
            meteroid_app::workers::misc::run_scheduled(
                "billing_controller_sweep",
                schedule,
                elector,
                || async {
                    let sweep = services.sweep_billing_controller().await?;
                    log::info!(
                        "billing controller sweep: {} customers, {} lost wakeups, {} enrolled, \
                         {} plan windows of undecided origin",
                        sweep.customers,
                        sweep.lost,
                        sweep.enrolled,
                        sweep.pending_origins
                    );
                    Ok(())
                },
            )
            .await;
        });
    }
    {
        use meteroid_store::leader_lock::LeaderLock;
        use meteroid_store::leader_lock::PgLeaderElection;

        let store = store.clone();
        let services = services.clone();
        let elector = Arc::new(PgLeaderElection::new(
            store.pool.clone(),
            LeaderLock::Reconciliation,
        ));
        let enabled = config.workers.reconciliation_enabled;
        join_set.spawn(async move {
            misc::reconciliation_worker::run_reconciliation_worker(
                store, services, elector, enabled,
            )
            .await;
        });
    }
    while let Some(res) = join_set.join_next().await {
        match res {
            Ok(_) => log::info!("Worker completed successfully"),
            Err(e) if e.is_panic() => log::error!("Worker panicked: {:?}", e),
            Err(e) if e.is_cancelled() => log::warn!("Worker was cancelled: {:?}", e),
            Err(e) => log::error!("Worker failed: {:?}", e),
        }
    }

    Ok(())
}

/// The queues no worker of this process reads, which are drained. A core queue without a core
/// consumer is a bug: draining it would drop work, so the workers refuse to start.
fn queues_to_drain(
    consumed: &[PgmqQueue],
    module_consumes: impl Fn(PgmqQueue) -> bool,
) -> Vec<PgmqQueue> {
    PgmqQueue::iter()
        .filter(|queue| !consumed.contains(queue) && !module_consumes(*queue))
        .filter(|queue| match queue.consumer() {
            None => false,
            Some(QueueConsumer::Core) => panic!("core queue {} has no consumer", queue.as_str()),
            Some(QueueConsumer::Integration | QueueConsumer::Module) => true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core_queues() -> Vec<PgmqQueue> {
        PgmqQueue::iter()
            .filter(|q| q.consumer() == Some(QueueConsumer::Core))
            .collect()
    }

    #[test]
    fn absent_integrations_and_modules_are_drained_retired_queues_are_not() {
        assert_eq!(
            queues_to_drain(&core_queues(), |_| false),
            vec![
                PgmqQueue::HubspotSync,
                PgmqQueue::PennylaneSync,
                PgmqQueue::DogfoodingSync,
                PgmqQueue::CreditRecompute,
                PgmqQueue::WorkflowEngine,
            ]
        );
        let mut all = core_queues();
        all.extend([PgmqQueue::HubspotSync, PgmqQueue::PennylaneSync]);
        assert!(
            queues_to_drain(&all, |q| matches!(
                q,
                PgmqQueue::DogfoodingSync | PgmqQueue::CreditRecompute | PgmqQueue::WorkflowEngine
            ))
            .is_empty()
        );
    }

    #[test]
    #[should_panic(expected = "core queue webhook_out has no consumer")]
    fn a_core_queue_without_consumer_refuses_to_start() {
        let consumed: Vec<_> = core_queues()
            .into_iter()
            .filter(|q| *q != PgmqQueue::WebhookOut)
            .collect();
        queues_to_drain(&consumed, |_| false);
    }
}
