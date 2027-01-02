use chrono::{NaiveDate, NaiveDateTime};
use common_domain::ids::{BatchJobId, InvoiceId, InvoicingEntityId};
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_app::batch_job_files::{generate_output_token, output_filename};
use meteroid_app::features::ensure_finance_exports;
use meteroid_app::workers::batch_jobs::{
    ArAgingExportParams, FINANCE_EXPORT_JOB_TYPES, InvoiceRegisterExportParams,
    InvoiceRegisterScope, MAX_SELECTED_INVOICES, PaymentRegisterExportParams,
};
use meteroid_domain::batch_jobs::{BatchJob, BatchJobNew};
use meteroid_domain::enums::{BatchJobStatusEnum, BatchJobTypeEnum};
use meteroid_domain::errors::StoreError;
use meteroid_grpc::meteroid::api::financeexports::v1::export_invoice_register_request::Scope;
use meteroid_grpc::meteroid::api::financeexports::v1::finance_exports_service_server::FinanceExportsService;
use meteroid_grpc::meteroid::api::financeexports::v1::{
    DateRange, ExportArAgingRequest, ExportArAgingResponse, ExportInvoiceRegisterRequest,
    ExportInvoiceRegisterResponse, ExportPaymentRegisterRequest, ExportPaymentRegisterResponse,
    FinanceExport, FinanceExportStatus, GetFinanceExportRequest, GetFinanceExportResponse,
};
use meteroid_store::repositories::batch_jobs::BatchJobsInterface;
use tonic::{Request, Response, Status};

use super::FinanceExportsServiceComponents;

/// A completed export whose file is still missing this long after: its assembly failed.
const ASSEMBLY_GRACE_MINUTES: i64 = 10;

impl FinanceExportsServiceComponents {
    async fn authorize<T>(&self, request: &Request<T>) -> Result<(), Status> {
        ensure_finance_exports(
            self.feature_resolver.as_ref(),
            request.organization()?,
            request.tenant()?,
        )
        .await
    }

    async fn queue<T>(
        &self,
        request: &Request<T>,
        job_type: BatchJobTypeEnum,
        params: impl serde::Serialize,
    ) -> Result<FinanceExport, Status> {
        let input_params = serde_json::to_value(params)
            .map_err(|e| Status::internal(format!("failed to serialize export params: {e}")))?;
        let job = self
            .store
            .create_batch_job(BatchJobNew {
                tenant_id: request.tenant()?,
                job_type,
                input_source_key: None,
                input_params: Some(input_params),
                file_hash: None,
                created_by: request.actor()?,
                input_file_name: None,
            })
            .await
            .map_err(|e| Status::internal(e.to_string()))?;
        Ok(self.export_of(&job))
    }

    fn export_of(&self, job: &BatchJob) -> FinanceExport {
        let status = export_status(job, common_clock::wall().naive_utc());
        let download_token = (status == FinanceExportStatus::Ready)
            .then(|| generate_output_token(job.id, job.tenant_id, &self.jwt_secret).ok())
            .flatten();
        let error_message = (status == FinanceExportStatus::Failed).then(|| {
            job.error_message
                .clone()
                .unwrap_or_else(|| "The export failed".to_string())
        });
        FinanceExport {
            id: job.id.as_proto(),
            status: status as i32,
            filename: output_filename(job),
            download_token,
            error_message,
        }
    }
}

/// Running until its file is assembled; a completion with rows that failed exports nothing.
fn export_status(job: &BatchJob, now: NaiveDateTime) -> FinanceExportStatus {
    match job.status {
        BatchJobStatusEnum::Pending
        | BatchJobStatusEnum::Chunking
        | BatchJobStatusEnum::Processing => FinanceExportStatus::Running,
        BatchJobStatusEnum::Completed if job.output_key.is_some() => FinanceExportStatus::Ready,
        BatchJobStatusEnum::Completed => {
            let since = job.completed_at.unwrap_or(job.updated_at);
            if now - since > chrono::Duration::minutes(ASSEMBLY_GRACE_MINUTES) {
                FinanceExportStatus::Failed
            } else {
                FinanceExportStatus::Running
            }
        }
        BatchJobStatusEnum::CompletedWithErrors
        | BatchJobStatusEnum::Failed
        | BatchJobStatusEnum::Cancelled => FinanceExportStatus::Failed,
    }
}

fn parse_day(value: &str, field: &str) -> Result<NaiveDate, Status> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| Status::invalid_argument(format!("`{field}` must be YYYY-MM-DD")))
}

fn parse_range(range: Option<&DateRange>) -> Result<(NaiveDate, NaiveDate), Status> {
    let range = range.ok_or_else(|| Status::invalid_argument("a period is required"))?;
    let from = parse_day(&range.from, "from")?;
    let to = parse_day(&range.to, "to")?;
    if to < from {
        return Err(Status::invalid_argument("the period ends before it starts"));
    }
    Ok((from, to))
}

/// Absent or empty means every invoicing entity.
fn parse_entity(value: Option<&str>) -> Result<Option<InvoicingEntityId>, Status> {
    value
        .filter(|s| !s.is_empty())
        .map(InvoicingEntityId::from_proto)
        .transpose()
}

fn parse_selection(ids: &[String]) -> Result<Vec<InvoiceId>, Status> {
    let mut parsed: Vec<InvoiceId> = Vec::with_capacity(ids.len());
    for id in ids {
        let id = InvoiceId::from_proto(id)?;
        if !parsed.contains(&id) {
            parsed.push(id);
        }
    }
    if parsed.is_empty() || parsed.len() > MAX_SELECTED_INVOICES {
        return Err(Status::invalid_argument(format!(
            "select between 1 and {MAX_SELECTED_INVOICES} invoices"
        )));
    }
    Ok(parsed)
}

#[tonic::async_trait]
impl FinanceExportsService for FinanceExportsServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn export_invoice_register(
        &self,
        request: Request<ExportInvoiceRegisterRequest>,
    ) -> Result<Response<ExportInvoiceRegisterResponse>, Status> {
        self.authorize(&request).await?;
        let req = request.get_ref();
        let invoicing_entity_id = parse_entity(req.invoicing_entity_id.as_deref())?;
        let scope = match &req.scope {
            Some(Scope::Period(range)) => {
                let (period_start, period_end) = parse_range(Some(range))?;
                InvoiceRegisterScope::Period {
                    period_start,
                    period_end,
                    invoicing_entity_id,
                }
            }
            Some(Scope::Invoices(selection)) => {
                if invoicing_entity_id.is_some() {
                    return Err(Status::invalid_argument(
                        "an invoicing entity narrows a period, not a selection",
                    ));
                }
                InvoiceRegisterScope::Invoices {
                    invoice_ids: parse_selection(&selection.invoice_ids)?,
                }
            }
            None => {
                return Err(Status::invalid_argument(
                    "a period or invoices are required",
                ));
            }
        };
        let params = InvoiceRegisterExportParams {
            scope,
            lines: req.lines,
        };
        let export = self
            .queue(&request, BatchJobTypeEnum::InvoiceRegisterExport, params)
            .await?;
        Ok(Response::new(ExportInvoiceRegisterResponse {
            export: Some(export),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn export_ar_aging(
        &self,
        request: Request<ExportArAgingRequest>,
    ) -> Result<Response<ExportArAgingResponse>, Status> {
        self.authorize(&request).await?;
        let req = request.get_ref();
        let as_of = parse_day(&req.as_of, "as_of")?;
        if as_of > common_domain::timezone::Timezone::UTC.day_of(common_clock::now()) {
            return Err(Status::invalid_argument("the as-of date is in the future"));
        }
        let params = ArAgingExportParams {
            as_of,
            invoicing_entity_id: parse_entity(req.invoicing_entity_id.as_deref())?,
        };
        let export = self
            .queue(&request, BatchJobTypeEnum::ArAgingExport, params)
            .await?;
        Ok(Response::new(ExportArAgingResponse {
            export: Some(export),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn export_payment_register(
        &self,
        request: Request<ExportPaymentRegisterRequest>,
    ) -> Result<Response<ExportPaymentRegisterResponse>, Status> {
        self.authorize(&request).await?;
        let req = request.get_ref();
        let (period_start, period_end) = parse_range(req.period.as_ref())?;
        let params = PaymentRegisterExportParams {
            period_start,
            period_end,
            invoicing_entity_id: parse_entity(req.invoicing_entity_id.as_deref())?,
        };
        let export = self
            .queue(&request, BatchJobTypeEnum::PaymentRegisterExport, params)
            .await?;
        Ok(Response::new(ExportPaymentRegisterResponse {
            export: Some(export),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn get_finance_export(
        &self,
        request: Request<GetFinanceExportRequest>,
    ) -> Result<Response<GetFinanceExportResponse>, Status> {
        self.authorize(&request).await?;
        let tenant_id = request.tenant()?;
        let id = BatchJobId::from_proto(&request.get_ref().id)?;
        let detail = self.store.get_batch_job(id, tenant_id).await.map_err(|e| {
            match e.current_context() {
                StoreError::ValueNotFound(_) => Status::not_found("export not found"),
                _ => Status::internal(e.to_string()),
            }
        })?;
        // Other batch jobs are the developers'.
        if !FINANCE_EXPORT_JOB_TYPES.contains(&detail.job.job_type) {
            return Err(Status::not_found("export not found"));
        }
        Ok(Response::new(GetFinanceExportResponse {
            export: Some(self.export_of(&detail.job)),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::{BaseId, TenantId};
    use common_domain::timezone::UtcDay;

    fn job(
        status: BatchJobStatusEnum,
        output: bool,
        completed_at: Option<NaiveDateTime>,
    ) -> BatchJob {
        let now = NaiveDate::from_ymd_opt(2026, 6, 1)
            .unwrap()
            .utc_and_hms_opt(12, 0, 0)
            .unwrap();
        BatchJob {
            id: BatchJobId::new(),
            tenant_id: TenantId::new(),
            job_type: BatchJobTypeEnum::ArAgingExport,
            status,
            input_source_key: None,
            input_params: None,
            total_items: Some(1),
            processed_items: 1,
            failed_items: 0,
            file_hash: None,
            locked_at: None,
            created_by: uuid::Uuid::nil(),
            created_at: now,
            updated_at: now,
            completed_at,
            error_message: None,
            error_output_key: None,
            input_file_name: None,
            output_key: output.then(|| "doc".to_string()),
        }
    }

    #[test]
    fn an_export_is_ready_once_its_file_is_assembled() {
        let done = NaiveDate::from_ymd_opt(2026, 6, 1)
            .unwrap()
            .utc_and_hms_opt(12, 0, 0)
            .unwrap();
        let soon = done + chrono::Duration::minutes(1);
        let late = done + chrono::Duration::minutes(11);
        use BatchJobStatusEnum as S;
        use FinanceExportStatus as E;
        assert_eq!(
            export_status(&job(S::Processing, false, None), soon),
            E::Running
        );
        assert_eq!(
            export_status(&job(S::Completed, false, Some(done)), soon),
            E::Running
        );
        assert_eq!(
            export_status(&job(S::Completed, false, Some(done)), late),
            E::Failed
        );
        assert_eq!(
            export_status(&job(S::Completed, true, Some(done)), late),
            E::Ready
        );
        assert_eq!(
            export_status(&job(S::CompletedWithErrors, false, Some(done)), soon),
            E::Failed
        );
    }

    #[test]
    fn a_selection_takes_distinct_invoices_up_to_a_page() {
        let id = InvoiceId::new().as_proto();
        assert_eq!(parse_selection(&[id.clone(), id]).unwrap().len(), 1);
        assert!(parse_selection(&[]).is_err());
        let many: Vec<String> = (0..=MAX_SELECTED_INVOICES)
            .map(|_| InvoiceId::new().as_proto())
            .collect();
        assert!(parse_selection(&many).is_err());
    }
}
