use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, CustomerId, PlanId, PlanVersionId, TenantId};
use common_domain::timezone::Timezone;
use csv::ReaderBuilder;
use meteroid_domain::CreateSubscription;
use meteroid_domain::batch_jobs::{BatchJob, BatchJobChunk};
use meteroid_domain::custom_property_definitions::CustomPropertyDefinition;
use meteroid_domain::enums::{BatchJobStatusEnum, CustomPropertyEntityType};
use meteroid_store::Services;
use meteroid_store::hooks::AnalyticsHook;
use meteroid_store::repositories::customers::CustomersInterfaceAuto;
use meteroid_store::repositories::{
    CustomPropertyDefinitionsInterface, CustomersInterface, PlansInterface, TenantInterface,
};

use crate::batch_jobs::engine::{
    BatchJobProcessor, ChunkDefinition, ChunkResult, CreatedEntity, ItemFailure,
};
use meteroid_app::features::Entitlements;
use meteroid_app::services::csv_ingest::normalize_csv_encoding;
use meteroid_app::services::custom_properties_csv::CustomPropertyColumns;
use meteroid_app::services::idempotency::IdempotencyService;
use meteroid_app::services::subscription_ingest::NewSubscriptionCsv;

use super::event_csv::parse_input_params;

const CHUNK_SIZE: i32 = 50;
const MAX_ROW_COUNT: usize = 5_000;
const IDEMPOTENCY_WINDOW: Duration = Duration::from_secs(24 * 3600);

const REQUIRED_HEADERS: &[&str] = &[
    "customer_id_or_alias",
    "plan_id",
    "start_date",
    "activation_condition",
    "auto_advance_invoices",
    "charge_automatically",
    "skip_past_invoices",
];

pub struct SubscriptionCsvProcessor {
    services: Services,
    idempotency: Arc<dyn IdempotencyService>,
    // Imported subscriptions are back-dated, so once the job completes analytics catch up
    // for the imported tenant (see `finalize_job`).
    analytics: Arc<dyn AnalyticsHook>,
    entitlements: Arc<dyn Entitlements>,
}

impl SubscriptionCsvProcessor {
    pub fn new(
        services: Services,
        idempotency: Arc<dyn IdempotencyService>,
        analytics: Arc<dyn AnalyticsHook>,
        entitlements: Arc<dyn Entitlements>,
    ) -> Self {
        Self {
            services,
            idempotency,
            entitlements,
            analytics,
        }
    }

    async fn load_definitions(
        &self,
        tenant_id: TenantId,
    ) -> Result<Vec<CustomPropertyDefinition>, String> {
        self.services
            .store()
            .list_custom_property_definitions(
                tenant_id,
                Some(CustomPropertyEntityType::Subscription),
                false,
            )
            .await
            .map_err(|e| format!("Failed to load custom property definitions: {e}"))
    }

    async fn backdate_days(&self, tenant_id: TenantId) -> Result<u32, String> {
        let tenant = self
            .services
            .store()
            .find_tenant_by_id(tenant_id)
            .await
            .map_err(|e| format!("Failed to load the tenant: {e}"))?;
        Ok(self
            .entitlements
            .resolve_tenant(tenant.organization.id, tenant_id)
            .await
            .subscription_backdate_days())
    }
}

fn build_csv_reader(data: &[u8], delimiter: u8) -> csv::Reader<&[u8]> {
    ReaderBuilder::new()
        .has_headers(true)
        .delimiter(delimiter)
        .from_reader(data)
}

fn validate_headers(headers: &csv::StringRecord) -> Result<(), String> {
    let header_set: std::collections::HashSet<&str> = headers.iter().collect();
    let missing: Vec<&str> = REQUIRED_HEADERS
        .iter()
        .filter(|h| !header_set.contains(**h))
        .copied()
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "Missing required CSV columns: {}",
            missing.join(", ")
        ));
    }
    Ok(())
}

struct ParsedRow {
    row_index: i32,
    csv: NewSubscriptionCsv,
}

struct CustomerValidatedRow {
    row_index: i32,
    csv: NewSubscriptionCsv,
    customer_id: CustomerId,
}

struct ValidatedRow {
    row_index: i32,
    csv: NewSubscriptionCsv,
    customer_id: CustomerId,
    plan_version_id: PlanVersionId,
}

/// Resolves `customer_id_or_alias` for each row, returning validated rows with a resolved
/// `CustomerId` and failures for any rows whose customer could not be found.
async fn validate_customers(
    store: &meteroid_store::Store,
    tenant_id: TenantId,
    rows: Vec<ParsedRow>,
) -> Result<(Vec<CustomerValidatedRow>, Vec<ItemFailure>), String> {
    let refs: Vec<String> = rows
        .iter()
        .map(|row| row.csv.customer_id_or_alias.to_string())
        .collect();
    let resolved = store
        .resolve_customer_refs(tenant_id, refs)
        .await
        .map_err(|e| format!("Failed to resolve customers: {e}"))?;

    let mut valid = Vec::new();
    let mut failures = Vec::new();

    for ParsedRow { row_index, csv } in rows {
        let named = csv.customer_id_or_alias.to_string();
        match resolved.get(&named) {
            Some(customer) => valid.push(CustomerValidatedRow {
                row_index,
                csv,
                customer_id: customer.id,
            }),
            None => failures.push(ItemFailure {
                item_index: row_index,
                item_identifier: None,
                reason: format!("Customer '{named}' not found"),
            }),
        }
    }

    Ok((valid, failures))
}

/// Refuses the rows whose start is too far from their customer's today, or bills a past longer
/// than the tenant's `subscription_backdate_days`.
async fn validate_starts(
    store: &meteroid_store::Store,
    tenant_id: TenantId,
    rows: Vec<CustomerValidatedRow>,
    backdate_days: u32,
) -> Result<(Vec<CustomerValidatedRow>, Vec<ItemFailure>), String> {
    let now = common_clock::now();
    let mut timezone_histories: HashMap<
        CustomerId,
        common_domain::timezone_history::TimezoneHistory,
    > = HashMap::new();
    let mut valid = Vec::new();
    let mut failures = Vec::new();
    for row in rows {
        let timezone_history = match timezone_histories.get(&row.customer_id) {
            Some(timezone_history) => timezone_history.clone(),
            None => {
                let timezone_history = store
                    .find_customer_by_id(row.customer_id, tenant_id)
                    .await
                    .map_err(|e| format!("Failed to load the customer: {e}"))?
                    .timezone_history;
                timezone_histories.insert(row.customer_id, timezone_history.clone());
                timezone_history
            }
        };
        match meteroid_domain::subscription_start::check_start(
            row.csv.start_date,
            None,
            row.csv.skip_past_invoices,
            timezone_history.day_of(now),
            backdate_days,
        ) {
            Ok(()) => valid.push(row),
            Err(reason) => failures.push(ItemFailure {
                item_index: row.row_index,
                item_identifier: None,
                reason,
            }),
        }
    }
    Ok((valid, failures))
}

/// Resolves `plan_version_id` for each row using a single batched DB call.
async fn validate_plan_versions(
    store: &meteroid_store::Store,
    tenant_id: TenantId,
    rows: Vec<CustomerValidatedRow>,
) -> Result<(Vec<ValidatedRow>, Vec<ItemFailure>), String> {
    let plan_ids: Vec<PlanId> = rows
        .iter()
        .map(|r| r.csv.plan_id)
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();

    let mut version_map: HashMap<PlanId, std::collections::BTreeMap<i32, PlanVersionId>> =
        HashMap::new();
    for pv in store
        .list_published_versions_by_plan_ids(plan_ids, tenant_id)
        .await
        .map_err(|e| format!("Failed to fetch plan versions: {e}"))?
    {
        version_map
            .entry(pv.plan_id)
            .or_default()
            .insert(pv.version, pv.id);
    }

    let mut valid = Vec::new();
    let mut failures = Vec::new();

    for CustomerValidatedRow {
        row_index,
        csv,
        customer_id,
    } in rows
    {
        let versions = version_map.get(&csv.plan_id);
        let resolved = match csv.plan_version {
            Some(v) => versions.and_then(|m| m.get(&(v as i32))).copied(),
            None => versions.and_then(|m| m.values().next_back()).copied(),
        };

        match resolved {
            Some(plan_version_id) => valid.push(ValidatedRow {
                row_index,
                plan_version_id,
                csv,
                customer_id,
            }),
            None => {
                let reason = match csv.plan_version {
                    Some(v) => format!(
                        "No published version {} found for plan '{}'",
                        v, csv.plan_id
                    ),
                    None => format!("No published version found for plan '{}'", csv.plan_id),
                };
                failures.push(ItemFailure {
                    item_index: row_index,
                    item_identifier: None,
                    reason,
                });
            }
        }
    }

    Ok((valid, failures))
}

fn map_to_domain(
    csv: NewSubscriptionCsv,
    customer_id: CustomerId,
    plan_version_id: PlanVersionId,
) -> CreateSubscription {
    use meteroid_domain::SubscriptionNew;

    CreateSubscription {
        currency: None,
        portal: None,
        option: None,
        subscription: SubscriptionNew {
            customer_id,
            plan_version_id,
            net_terms: csv.net_terms,
            invoice_memo: None,
            start_date: csv.start_date,
            end_date: csv.end_date,
            billing_start_date: None,
            activation_condition: csv.activation_condition.into(),
            offer: meteroid_domain::offers::OfferRequest::None,
            trial: Default::default(),
            billing_day_anchor: csv.billing_day_anchor,
            payment_methods_config: csv.payment_method.map(Into::into),
            auto_advance_invoices: csv.auto_advance_invoices,
            charge_automatically: csv.charge_automatically,
            purchase_order: csv.purchase_order.map(|s| s.0),
            backdate_invoices: csv.backdate_invoices.unwrap_or(false),
            skip_checkout_session: false,
            skip_past_invoices: csv.skip_past_invoices,
            resource_id: None,
            custom_properties: csv.custom_properties,
            external_id: None,
        },
        price_components: None,
        add_ons: None,
        coupons: None,
        entitlements: vec![],
        minimum_override: None,
        drop_minimum: false,
        phases: None,
        term: meteroid_domain::CreationTerm::None,
    }
}

#[async_trait]
impl BatchJobProcessor for SubscriptionCsvProcessor {
    async fn prepare_chunks(
        &self,
        job: &BatchJob,
        input_data: Option<Bytes>,
    ) -> Result<Vec<ChunkDefinition>, String> {
        let data = input_data.ok_or("No input data provided for CSV job")?;
        let params = parse_input_params(job)?;
        let normalized = normalize_csv_encoding(&data);
        let delimiter = params.delimiter as u8;

        let mut reader = build_csv_reader(&normalized, delimiter);

        let headers = reader
            .headers()
            .map_err(|e| format!("Failed to read CSV headers: {e}"))?
            .clone();

        validate_headers(&headers)?;

        // Fail the whole job upfront on a mistyped `custom_properties.*` header rather than
        // dropping those values row after row. Chunking is not retried, so a transient lookup
        // failure must not fail the job — `process_chunk` re-checks on a retryable path.
        match self.load_definitions(job.tenant_id).await {
            Ok(definitions) => {
                CustomPropertyColumns::from_headers(&headers, &definitions)?;
            }
            Err(e) => log::warn!("Skipping upfront custom-property header check: {e}"),
        }

        let row_count = reader.records().count();
        if row_count == 0 {
            return Err("CSV file contains no data rows".to_string());
        }
        if row_count > MAX_ROW_COUNT {
            return Err(format!(
                "Row count ({row_count}) exceeds maximum allowed ({MAX_ROW_COUNT})"
            ));
        }

        let row_count = row_count as i32;
        let mut chunks = Vec::new();
        let mut offset = 0;
        while offset < row_count {
            let count = (row_count - offset).min(CHUNK_SIZE);
            chunks.push(ChunkDefinition {
                item_offset: offset,
                item_count: count,
            });
            offset += count;
        }

        Ok(chunks)
    }

    async fn process_chunk(
        &self,
        job: &BatchJob,
        chunk: &BatchJobChunk,
        input_data: Option<Bytes>,
    ) -> Result<ChunkResult, String> {
        let data = input_data.ok_or("No input data provided for CSV chunk")?;
        let params = parse_input_params(job)?;
        let normalized = normalize_csv_encoding(&data);
        let delimiter = params.delimiter as u8;

        let mut reader = build_csv_reader(&normalized, delimiter);

        let headers = reader
            .headers()
            .map_err(|e| format!("Failed to read CSV headers: {e}"))?
            .clone();

        let definitions = self.load_definitions(job.tenant_id).await?;
        let custom_property_columns = CustomPropertyColumns::from_headers(&headers, &definitions)?;

        let offset = chunk.item_offset as usize;
        let count = chunk.item_count as usize;
        let backdate_days = self.backdate_days(job.tenant_id).await?;

        // Stage 1: Parse CSV rows for this chunk
        let mut parsed_rows = Vec::with_capacity(count);
        let mut failures: Vec<ItemFailure> = Vec::new();

        for (local_idx, result) in reader.records().enumerate().skip(offset).take(count) {
            let row_index = local_idx as i32;

            let record = match result {
                Ok(record) => record,
                Err(e) => {
                    failures.push(ItemFailure {
                        item_index: row_index,
                        item_identifier: None,
                        reason: format!("Failed to parse row: {e}"),
                    });
                    continue;
                }
            };

            match record.deserialize::<NewSubscriptionCsv>(Some(&headers)) {
                Ok(mut csv) => match custom_property_columns.parse_row(&record) {
                    Ok(custom_properties) => {
                        csv.custom_properties = custom_properties;
                        parsed_rows.push(ParsedRow { row_index, csv });
                    }
                    Err(reason) => {
                        failures.push(ItemFailure {
                            item_index: row_index,
                            item_identifier: None,
                            reason,
                        });
                    }
                },
                Err(e) => {
                    failures.push(ItemFailure {
                        item_index: row_index,
                        item_identifier: None,
                        reason: format!("Failed to parse row: {e}"),
                    });
                }
            }
        }

        if params.fail_on_error && !failures.is_empty() {
            return Ok(ChunkResult {
                processed: 0,
                failures,
                created_entities: vec![],
            });
        }

        if parsed_rows.is_empty() {
            return Ok(ChunkResult {
                processed: 0,
                failures,
                created_entities: vec![],
            });
        }

        let store = self.services.store();

        // Stage 2: Resolve customer IDs, and check each start on its customer's today
        let (customer_validated, customer_failures) =
            validate_customers(store, job.tenant_id, parsed_rows).await?;
        failures.extend(customer_failures);
        let (customer_validated, start_failures) =
            validate_starts(store, job.tenant_id, customer_validated, backdate_days).await?;
        failures.extend(start_failures);

        if params.fail_on_error && !failures.is_empty() {
            return Ok(ChunkResult {
                processed: 0,
                failures,
                created_entities: vec![],
            });
        }

        // Stage 3: Resolve plan versions
        let (validated, plan_failures) =
            validate_plan_versions(store, job.tenant_id, customer_validated).await?;
        failures.extend(plan_failures);

        if params.fail_on_error && !failures.is_empty() {
            return Ok(ChunkResult {
                processed: 0,
                failures,
                created_entities: vec![],
            });
        }

        // Stage 4: Check idempotency and map to domain types
        let mut to_insert: Vec<CreateSubscription> = Vec::new();
        let mut insert_row_indices: Vec<i32> = Vec::new();
        let mut insert_idempotency_keys: Vec<Option<String>> = Vec::new();
        let mut skipped_rows = 0i32;

        for row in validated {
            let idempotency_key = row
                .csv
                .idempotency_key
                .as_ref()
                .map(|k| format!("{}:{}", job.tenant_id, k));

            if let Some(ref key) = idempotency_key
                && self
                    .idempotency
                    .check_and_set(key.clone(), IDEMPOTENCY_WINDOW)
                    .await
            {
                skipped_rows += 1;
                continue;
            }

            insert_row_indices.push(row.row_index);
            insert_idempotency_keys.push(idempotency_key);
            to_insert.push(map_to_domain(row.csv, row.customer_id, row.plan_version_id));
        }

        // Stage 5: Insert subscriptions
        let mut successful_rows = skipped_rows;
        let mut created_entities: Vec<CreatedEntity> = Vec::new();

        if !to_insert.is_empty() {
            let mut conn = self
                .services
                .store()
                .get_conn()
                .await
                .map_err(|e| format!("Failed to get DB connection: {e}"))?;

            match self
                .services
                .insert_subscription_batch_tx(
                    Actor::User {
                        id: common_domain::ids::UserId::from(job.created_by),
                    },
                    &mut conn,
                    to_insert.clone(),
                    job.tenant_id,
                )
                .await
            {
                Ok(results) => {
                    successful_rows += results.len() as i32;
                    created_entities.extend(results.iter().map(|s| CreatedEntity {
                        entity_type: "subscription",
                        entity_id: s.id.as_uuid(),
                    }));
                }
                Err(e) if params.fail_on_error => {
                    drop(conn);
                    for key in insert_idempotency_keys.into_iter().flatten() {
                        self.idempotency.invalidate(key).await;
                    }
                    let reason = e.current_context().message();
                    for row_index in insert_row_indices {
                        failures.push(ItemFailure {
                            item_index: row_index,
                            item_identifier: None,
                            reason: reason.clone(),
                        });
                    }
                }
                Err(_) => {
                    // Batch failed in continue mode: retry individually for per-row errors
                    drop(conn);
                    let mut retry_conn = self
                        .services
                        .store()
                        .get_conn()
                        .await
                        .map_err(|e| format!("Failed to get DB connection for retry: {e}"))?;

                    let mut keys_to_invalidate: Vec<String> = Vec::new();
                    for (i, sub) in to_insert.into_iter().enumerate() {
                        match self
                            .services
                            .insert_subscription_batch_tx(
                                Actor::User {
                                    id: common_domain::ids::UserId::from(job.created_by),
                                },
                                &mut retry_conn,
                                vec![sub],
                                job.tenant_id,
                            )
                            .await
                        {
                            Ok(results) => {
                                successful_rows += 1;
                                created_entities.extend(results.iter().map(|s| CreatedEntity {
                                    entity_type: "subscription",
                                    entity_id: s.id.as_uuid(),
                                }));
                            }
                            Err(e) => {
                                if let Some(key) = insert_idempotency_keys[i].as_ref() {
                                    keys_to_invalidate.push(key.clone());
                                }
                                failures.push(ItemFailure {
                                    item_index: insert_row_indices[i],
                                    item_identifier: None,
                                    reason: e.current_context().message(),
                                });
                            }
                        }
                    }
                    drop(retry_conn);
                    for key in keys_to_invalidate {
                        self.idempotency.invalidate(key).await;
                    }
                }
            }
        }

        Ok(ChunkResult {
            processed: successful_rows,
            failures,
            created_entities,
        })
    }

    /// Imported subscriptions are back-dated, so derived analytics catch up on the tenant's
    /// last ~year (bounded). Only when some rows imported; best-effort, never fails the job.
    async fn finalize_job(&self, job: &BatchJob) -> Result<(), String> {
        if !matches!(
            job.status,
            BatchJobStatusEnum::Completed | BatchJobStatusEnum::CompletedWithErrors
        ) {
            return Ok(());
        }

        // Analytics history is kept in UTC days.
        let now = Timezone::UTC.day_of(common_clock::now());
        let from = now.checked_sub_days(chrono::Days::new(366)).unwrap_or(now);

        self.analytics
            .tenant_history_written(self.services.store(), job.tenant_id, from)
            .await;

        Ok(())
    }

    fn max_retries(&self) -> i32 {
        3
    }

    fn chunk_size(&self) -> i32 {
        CHUNK_SIZE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meteroid_app::services::custom_properties_csv::test_definition;
    use meteroid_domain::enums::CustomPropertyType;
    use serde_json::json;

    /// The `custom_properties` field on `NewSubscriptionCsv` is `#[serde(skip)]`ed and filled
    /// from the row's `custom_properties.*` columns — this guards both halves.
    #[test]
    fn parses_a_row_with_custom_properties() {
        let plan_id = PlanId::new();
        let csv = format!(
            "customer_id_or_alias,plan_id,start_date,activation_condition,auto_advance_invoices,charge_automatically,skip_past_invoices,custom_properties.tier,custom_properties.seats\n\
             acme,{plan_id},2026-01-01,ON_START_DATE,true,true,false,gold,12\n"
        );

        let mut reader = build_csv_reader(csv.as_bytes(), b',');
        let headers = reader.headers().unwrap().clone();
        validate_headers(&headers).unwrap();

        let definitions = vec![
            test_definition("tier", CustomPropertyType::Text),
            test_definition("seats", CustomPropertyType::Number),
        ];
        let columns = CustomPropertyColumns::from_headers(&headers, &definitions).unwrap();

        let record = reader.records().next().unwrap().unwrap();
        let mut row: NewSubscriptionCsv = record.deserialize(Some(&headers)).unwrap();
        row.custom_properties = columns.parse_row(&record).unwrap();

        assert_eq!(row.plan_id, plan_id);
        assert!(row.auto_advance_invoices);
        assert!(!row.skip_past_invoices);

        let created = map_to_domain(row, CustomerId::new(), PlanVersionId::new());
        assert_eq!(
            created.subscription.custom_properties,
            json!({ "tier": "gold", "seats": 12 })
        );
    }

    #[test]
    fn a_row_without_custom_property_columns_keeps_a_null_bag() {
        let plan_id = PlanId::new();
        let csv = format!(
            "customer_id_or_alias,plan_id,start_date,activation_condition,auto_advance_invoices,charge_automatically,skip_past_invoices\n\
             acme,{plan_id},2026-01-01,MANUAL,false,false,true\n"
        );

        let mut reader = build_csv_reader(csv.as_bytes(), b',');
        let headers = reader.headers().unwrap().clone();
        let columns = CustomPropertyColumns::from_headers(&headers, &[]).unwrap();

        let record = reader.records().next().unwrap().unwrap();
        let mut row: NewSubscriptionCsv = record.deserialize(Some(&headers)).unwrap();
        row.custom_properties = columns.parse_row(&record).unwrap();

        let created = map_to_domain(row, CustomerId::new(), PlanVersionId::new());
        assert_eq!(
            created.subscription.custom_properties,
            serde_json::Value::Null
        );
    }
}
