//! The finance exports of Finance › Exports: the invoices and credit notes register, AR aging as
//! of a day and the payments register, each run through its processor as the worker runs it,
//! then read back from its file and its download link.
use std::sync::Arc;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, InvoiceId};
use meteroid::workers::batch_jobs::engine::BatchJobProcessor;
use meteroid::workers::batch_jobs::processors::{
    ArAgingExportProcessor, InvoiceRegisterExportProcessor, PaymentRegisterExportProcessor,
};
use meteroid_app::services::storage;
use meteroid_app::workers::batch_jobs::{
    ArAgingExportParams, InvoiceRegisterExportParams, InvoiceRegisterScope,
    PaymentRegisterExportParams,
};
use meteroid_domain::Invoice;
use meteroid_domain::batch_jobs::{BatchJob, BatchJobNew};
use meteroid_domain::enums::{BatchJobStatusEnum, BatchJobTypeEnum};
use meteroid_grpc::meteroid::api::batchjobs::v1::GetBatchJobRequest;
use meteroid_grpc::meteroid::api::financeexports::v1::export_invoice_register_request::Scope;
use meteroid_grpc::meteroid::api::financeexports::v1::{
    DateRange, ExportArAgingRequest, ExportInvoiceRegisterRequest, FinanceExportStatus,
    GetFinanceExportRequest, InvoiceSelection,
};
use meteroid_store::repositories::CreditNoteInterface;
use meteroid_store::repositories::batch_jobs::BatchJobsInterface;
use meteroid_store::repositories::credit_notes::{CreateCreditNoteParams, CreditType};

use crate::data::ids::{CUST_UBER_ID, TENANT_ID, USER_ID};
use crate::helpers::invoices::{finalize, pay_amount, setup, taxed, taxed_draft};
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::MeteroidSetup;
use common_domain::timezone::UtcDayOf;

type Rows = Vec<Vec<String>>;

fn today() -> NaiveDate {
    common_clock::now().utc_day()
}

/// The CSV's rows, header first; no value these tests read is quoted.
fn rows(csv: &str) -> Rows {
    csv.lines()
        .map(|line| line.split(',').map(str::to_string).collect())
        .collect()
}

async fn issued(setup: &MeteroidSetup, name: &str, net: i64) -> Invoice {
    let draft = taxed_draft(setup, vec![taxed(name, net)], false)
        .await
        .unwrap();
    finalize(setup, draft.id).await.unwrap().invoice
}

/// Moves an invoice's finalization and due date, as if issued earlier.
async fn backdate(
    setup: &MeteroidSetup,
    invoice: InvoiceId,
    finalized: NaiveDateTime,
    due: NaiveDateTime,
) {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query("UPDATE invoice SET finalized_at = $1, due_at = $2 WHERE id = $3")
        .bind::<diesel::sql_types::Timestamp, _>(finalized)
        .bind::<diesel::sql_types::Timestamp, _>(due)
        .bind::<diesel::sql_types::Uuid, _>(invoice.as_uuid())
        .execute(&mut setup.store.get_conn().await.unwrap())
        .await
        .unwrap();
}

/// Queues the job and runs it as the batch job worker does: chunks, each chunk, the finalization
/// and the file's assembly. Returns the finished job.
async fn run(
    setup: &MeteroidSetup,
    processor: &dyn BatchJobProcessor,
    job_type: BatchJobTypeEnum,
    params: impl serde::Serialize,
) -> BatchJob {
    let store = &setup.store;
    store
        .create_batch_job(BatchJobNew {
            tenant_id: TENANT_ID,
            job_type,
            input_source_key: None,
            input_params: Some(serde_json::to_value(params).unwrap()),
            file_hash: None,
            created_by: USER_ID.as_uuid(),
            input_file_name: None,
        })
        .await
        .unwrap();
    let job = store
        .claim_pending_job()
        .await
        .unwrap()
        .expect("a pending job");
    let chunks = processor.prepare_chunks(&job, None).await.unwrap();
    let total: i32 = chunks.iter().map(|c| c.item_count).sum();
    store
        .complete_chunking(
            job.id,
            TENANT_ID,
            chunks
                .iter()
                .map(|c| (c.item_offset, c.item_count))
                .collect(),
            total,
            processor.max_retries(),
        )
        .await
        .unwrap();
    while let Some(chunk) = store.claim_pending_chunk().await.unwrap() {
        let job = store
            .get_batch_job(chunk.job_id, TENANT_ID)
            .await
            .unwrap()
            .job;
        let result = processor.process_chunk(&job, &chunk, None).await.unwrap();
        assert!(
            store
                .complete_chunk(chunk.id, job.id, TENANT_ID, result.processed, 0, vec![])
                .await
                .unwrap()
        );
    }
    assert_eq!(
        store.try_finalize_job(job.id).await.unwrap(),
        Some(BatchJobStatusEnum::Completed)
    );
    let job = store.get_batch_job(job.id, TENANT_ID).await.unwrap().job;
    processor.finalize_job(&job).await.unwrap();
    store.get_batch_job(job.id, TENANT_ID).await.unwrap().job
}

async fn output(setup: &MeteroidSetup, job: &BatchJob) -> Rows {
    let id = job
        .output_key
        .as_ref()
        .expect("an assembled file")
        .parse()
        .unwrap();
    let bytes = storage::read(setup.object_store.as_ref(), &setup.store, id)
        .await
        .unwrap();
    rows(std::str::from_utf8(&bytes).unwrap())
}

fn processors(
    setup: &MeteroidSetup,
) -> (
    InvoiceRegisterExportProcessor,
    ArAgingExportProcessor,
    PaymentRegisterExportProcessor,
) {
    let store = Arc::new(setup.store.clone());
    (
        InvoiceRegisterExportProcessor::new(store.clone(), setup.object_store.clone()),
        ArAgingExportProcessor::new(store.clone(), setup.object_store.clone()),
        PaymentRegisterExportProcessor::new(store, setup.object_store.clone()),
    )
}

#[tokio::test]
async fn the_register_lists_each_issued_document_with_what_paid_it() {
    let setup = setup().await;
    let (register, _, _) = processors(&setup);

    let paid = issued(&setup, "Seats", 10_000).await;
    pay_amount(&setup, paid.id, paid.total).await.unwrap();
    let open = issued(&setup, "Support", 5_000).await;
    let credited = issued(&setup, "Setup", 2_000).await;
    let note = setup
        .store
        .create_and_finalize_credit_note(
            Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: credited.id,
                line_items: Vec::new(),
                reason: None,
                memo: None,
                credit_type: CreditType::DebtCancellation,
                custom_properties: None,
            },
        )
        .await
        .unwrap();
    // A draft is no issued document.
    taxed_draft(&setup, vec![taxed("Draft", 1_000)], false)
        .await
        .unwrap();

    let period = InvoiceRegisterScope::Period {
        period_start: today(),
        period_end: today(),
        invoicing_entity_id: None,
    };
    let job = run(
        &setup,
        &register,
        BatchJobTypeEnum::InvoiceRegisterExport,
        InvoiceRegisterExportParams {
            scope: period.clone(),
            lines: false,
        },
    )
    .await;
    let documents = output(&setup, &job).await;
    assert_eq!(documents[0][0], "Document type");
    assert_eq!(documents.len(), 1 + 3 + 1, "{documents:?}");
    // Invoices first, then the credit notes.
    assert!(documents[1..4].iter().all(|r| r[0] == "invoice"));
    let row = |number: &str| {
        documents
            .iter()
            .find(|r| r[1] == number)
            .unwrap_or_else(|| panic!("{number}: no row"))
            .clone()
    };
    let paid_row = row(&paid.invoice_number);
    assert_eq!(paid_row[4], CUST_UBER_ID.to_string());
    assert_eq!(paid_row[9], "EUR");
    assert_eq!(
        (paid_row[10].as_str(), paid_row[11].as_str()),
        ("100.00", "20.00")
    );
    assert_eq!(
        (paid_row[12].as_str(), paid_row[14].as_str()),
        ("120.00", "120.00")
    );
    assert_eq!(paid_row[15], "0.00");
    assert_eq!(paid_row[17], "paid");
    assert!(!paid_row[18].is_empty(), "paid at");
    let open_row = row(&open.invoice_number);
    assert_eq!(
        (open_row[14].as_str(), open_row[15].as_str()),
        ("0.00", "60.00")
    );
    let note_row = row(&note.credit_note_number);
    assert_eq!(note_row[0], "credit_note");
    assert_eq!(note_row[12], "-24.00");
    assert_eq!(note_row[19], credited.invoice_number);
    assert_eq!(note_row[20], "debt_cancellation");

    let job = run(
        &setup,
        &register,
        BatchJobTypeEnum::InvoiceRegisterExport,
        InvoiceRegisterExportParams {
            scope: period,
            lines: true,
        },
    )
    .await;
    let lines = output(&setup, &job).await;
    assert_eq!(lines[0][1], "Document number");
    assert_eq!(
        lines.len(),
        1 + 4,
        "one line per invoice and the note's {lines:?}"
    );
    let seats = lines.iter().find(|r| r[4] == "Seats").unwrap();
    assert_eq!(seats[1], paid.invoice_number);
    assert_eq!(
        (seats[11].as_str(), seats[12].as_str(), seats[13].as_str()),
        ("100.00", "20", "20.00")
    );

    // A selection of the list, whatever its period.
    let job = run(
        &setup,
        &register,
        BatchJobTypeEnum::InvoiceRegisterExport,
        InvoiceRegisterExportParams {
            scope: InvoiceRegisterScope::Invoices {
                invoice_ids: vec![open.id, InvoiceId::new()],
            },
            lines: false,
        },
    )
    .await;
    let selected = output(&setup, &job).await;
    assert_eq!(selected.len(), 2, "{selected:?}");
    assert_eq!(selected[1][1], open.invoice_number);
    assert_eq!(
        meteroid_app::batch_job_files::output_filename(&job),
        "invoices.csv"
    );

    // Downloaded under its name with the job's output token.
    let token = meteroid_app::batch_job_files::generate_output_token(
        job.id,
        TENANT_ID,
        &setup.config.jwt_secret,
    )
    .unwrap();
    let response = http_client_tracing::client()
        .get(format!(
            "{}/files/v1/batch-job/output/{}?token={token}",
            setup.config.rest_api_external_url, job.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.headers()["content-disposition"],
        "attachment; filename=\"invoices.csv\""
    );
    assert_eq!(rows(&response.text().await.unwrap()), selected);
}

/// An invoice paid after the as-of date was open then; as of today, only the unpaid one is.
#[tokio::test]
async fn aging_reads_what_was_open_at_the_end_of_the_day() {
    let setup = setup().await;
    let (_, aging, _) = processors(&setup);

    let now = common_clock::now().naive_utc();
    let paid = issued(&setup, "Seats", 10_000).await;
    let open = issued(&setup, "Support", 5_000).await;
    let not_yet_due = issued(&setup, "Setup", 1_000).await;
    for invoice in [paid.id, open.id] {
        backdate(
            &setup,
            invoice,
            now - Duration::days(45),
            now - Duration::days(40),
        )
        .await;
    }
    backdate(
        &setup,
        not_yet_due.id,
        now - Duration::days(5),
        now + Duration::days(25),
    )
    .await;
    pay_amount(&setup, paid.id, paid.total).await.unwrap();

    let yesterday = today().pred_opt().unwrap();
    let job = run(
        &setup,
        &aging,
        BatchJobTypeEnum::ArAgingExport,
        ArAgingExportParams {
            as_of: yesterday,
            invoicing_entity_id: None,
        },
    )
    .await;
    let then = output(&setup, &job).await;
    assert_eq!(then[0][4], "Current");
    assert_eq!(then.len(), 2, "one customer, one currency: {then:?}");
    let uber = &then[1];
    assert_eq!(uber[0], CUST_UBER_ID.to_string());
    assert_eq!(uber[3], "EUR");
    // Current, 1-30, 31-60, 61-90, over 90, total, invoices.
    assert_eq!(
        uber[4..].to_vec(),
        ["12.00", "0.00", "180.00", "0.00", "0.00", "192.00", "3"]
    );

    let job = run(
        &setup,
        &aging,
        BatchJobTypeEnum::ArAgingExport,
        ArAgingExportParams {
            as_of: today(),
            invoicing_entity_id: None,
        },
    )
    .await;
    let now_open = output(&setup, &job).await;
    assert_eq!(
        now_open[1][4..].to_vec(),
        ["12.00", "0.00", "60.00", "0.00", "0.00", "72.00", "2"]
    );
}

#[tokio::test]
async fn the_payments_register_lists_the_money_moved_over_the_period() {
    let setup = setup().await;
    let (_, _, payments) = processors(&setup);

    let paid = issued(&setup, "Seats", 10_000).await;
    pay_amount(&setup, paid.id, paid.total).await.unwrap();
    issued(&setup, "Support", 5_000).await;

    let job = run(
        &setup,
        &payments,
        BatchJobTypeEnum::PaymentRegisterExport,
        PaymentRegisterExportParams {
            period_start: today(),
            period_end: today(),
            invoicing_entity_id: None,
        },
    )
    .await;
    let register = output(&setup, &job).await;
    assert_eq!(register[0][0], "Processed at");
    assert_eq!(register.len(), 2, "{register:?}");
    let payment = &register[1];
    assert_eq!(
        (payment[2].as_str(), payment[3].as_str()),
        ("payment", "settled")
    );
    assert_eq!(payment[4], CUST_UBER_ID.to_string());
    assert_eq!(payment[7], paid.invoice_number);
    assert_eq!(payment[9], "manual");
    assert_eq!(
        (payment[12].as_str(), payment[13].as_str()),
        ("EUR", "120.00")
    );
    assert_eq!(payment[14], "0.00");

    let yesterday = today().pred_opt().unwrap();
    let job = run(
        &setup,
        &payments,
        BatchJobTypeEnum::PaymentRegisterExport,
        PaymentRegisterExportParams {
            period_start: yesterday,
            period_end: yesterday,
            invoicing_entity_id: None,
        },
    )
    .await;
    assert_eq!(output(&setup, &job).await.len(), 1, "only the header");
}

#[tokio::test]
async fn the_exports_are_queued_with_their_parameters_checked() {
    let setup = setup().await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let mut clients =
        AllClients::from_channel(setup.channel.clone(), &auth.token, "TESTORG", "testslug");

    let bad_period = clients
        .finance_exports
        .export_invoice_register(ExportInvoiceRegisterRequest {
            scope: Some(Scope::Period(DateRange {
                from: "2026-02-01".to_string(),
                to: "2026-01-31".to_string(),
            })),
            invoicing_entity_id: None,
            lines: false,
        })
        .await
        .unwrap_err();
    assert_eq!(bad_period.code(), tonic::Code::InvalidArgument);
    let empty_selection = clients
        .finance_exports
        .export_invoice_register(ExportInvoiceRegisterRequest {
            scope: Some(Scope::Invoices(InvoiceSelection {
                invoice_ids: vec![],
            })),
            invoicing_entity_id: None,
            lines: false,
        })
        .await
        .unwrap_err();
    assert_eq!(empty_selection.code(), tonic::Code::InvalidArgument);
    let tomorrow = today().succ_opt().unwrap().to_string();
    let future = clients
        .finance_exports
        .export_ar_aging(ExportArAgingRequest {
            as_of: tomorrow,
            invoicing_entity_id: None,
        })
        .await
        .unwrap_err();
    assert_eq!(future.code(), tonic::Code::InvalidArgument);

    let queued = clients
        .finance_exports
        .export_ar_aging(ExportArAgingRequest {
            as_of: today().to_string(),
            invoicing_entity_id: None,
        })
        .await
        .unwrap()
        .into_inner()
        .export
        .unwrap();
    assert_eq!(queued.status(), FinanceExportStatus::Running);
    assert_eq!(queued.filename, format!("ar-aging-{}.csv", today()));
    assert!(queued.download_token.is_none());
    let read = clients
        .finance_exports
        .get_finance_export(GetFinanceExportRequest {
            id: queued.id.clone(),
        })
        .await
        .unwrap()
        .into_inner()
        .export
        .unwrap();
    assert_eq!(read.id, queued.id);
    // The export is no developers' batch job.
    let hidden = clients
        .batch_jobs
        .get_batch_job(GetBatchJobRequest {
            job_id: queued.id.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(hidden.code(), tonic::Code::NotFound);

    // Another kind of batch job is the developers', not an export.
    let import = setup
        .store
        .create_batch_job(BatchJobNew {
            tenant_id: TENANT_ID,
            job_type: BatchJobTypeEnum::CustomerCsvImport,
            input_source_key: None,
            input_params: None,
            file_hash: None,
            created_by: USER_ID.as_uuid(),
            input_file_name: None,
        })
        .await
        .unwrap();
    let not_an_export = clients
        .finance_exports
        .get_finance_export(GetFinanceExportRequest {
            id: import.id.as_proto(),
        })
        .await
        .unwrap_err();
    assert_eq!(not_an_export.code(), tonic::Code::NotFound);
}
