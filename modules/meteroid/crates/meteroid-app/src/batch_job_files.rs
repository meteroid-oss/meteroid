//! Signed links to a batch job's files, shared by the gRPC and REST APIs.

use crate::sharable::ShareableEntityClaims;
use common_domain::ids::BaseId;
use secrecy::{ExposeSecret, SecretString};

pub fn generate_input_file_token(
    job_id: common_domain::ids::BatchJobId,
    tenant_id: common_domain::ids::TenantId,
    jwt_secret: &SecretString,
) -> Result<String, jsonwebtoken::errors::Error> {
    let exp = (common_clock::wall() + chrono::Duration::days(7)).timestamp() as usize;
    let claims = ShareableEntityClaims {
        exp,
        sub: format!("input-{}", job_id),
        entity_id: job_id.as_uuid(),
        tenant_id,
    };
    meteroid_domain::jwt::encode(
        &jsonwebtoken::Header::default(),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(jwt_secret.expose_secret().as_bytes()),
    )
}

pub fn generate_error_csv_token(
    job_id: common_domain::ids::BatchJobId,
    tenant_id: common_domain::ids::TenantId,
    jwt_secret: &SecretString,
) -> Result<String, jsonwebtoken::errors::Error> {
    let exp = (common_clock::wall() + chrono::Duration::days(7)).timestamp() as usize;
    let claims = ShareableEntityClaims {
        exp,
        sub: job_id.to_string(),
        entity_id: job_id.as_uuid(),
        tenant_id,
    };
    meteroid_domain::jwt::encode(
        &jsonwebtoken::Header::default(),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(jwt_secret.expose_secret().as_bytes()),
    )
}

pub fn generate_error_csv_url(
    job_id: common_domain::ids::BatchJobId,
    tenant_id: common_domain::ids::TenantId,
    jwt_secret: &SecretString,
) -> Result<String, jsonwebtoken::errors::Error> {
    let token = generate_error_csv_token(job_id, tenant_id, jwt_secret)?;
    Ok(format!(
        "/files/v1/batch-job/errors/{}?token={}",
        job_id, token
    ))
}

pub fn generate_output_token(
    job_id: common_domain::ids::BatchJobId,
    tenant_id: common_domain::ids::TenantId,
    jwt_secret: &SecretString,
) -> Result<String, jsonwebtoken::errors::Error> {
    let exp = (common_clock::wall() + chrono::Duration::days(7)).timestamp() as usize;
    let claims = ShareableEntityClaims {
        exp,
        sub: format!("output-{}", job_id),
        entity_id: job_id.as_uuid(),
        tenant_id,
    };
    meteroid_domain::jwt::encode(
        &jsonwebtoken::Header::default(),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(jwt_secret.expose_secret().as_bytes()),
    )
}

pub fn generate_output_url(
    job_id: common_domain::ids::BatchJobId,
    tenant_id: common_domain::ids::TenantId,
    jwt_secret: &SecretString,
) -> Result<String, jsonwebtoken::errors::Error> {
    let token = generate_output_token(job_id, tenant_id, jwt_secret)?;
    Ok(format!(
        "/files/v1/tax-report/output/{}?token={}",
        job_id, token
    ))
}

/// The name a job's output file downloads under.
pub fn output_filename(job: &meteroid_domain::batch_jobs::BatchJob) -> String {
    use crate::workers::batch_jobs::{
        ArAgingExportParams, InvoiceRegisterExportParams, InvoiceRegisterScope,
        PaymentRegisterExportParams,
    };
    use meteroid_domain::batch_jobs::BatchJob;
    use meteroid_domain::enums::BatchJobTypeEnum;

    fn params<T: serde::de::DeserializeOwned>(job: &BatchJob) -> Option<T> {
        serde_json::from_value(job.input_params.clone()?).ok()
    }

    let named = match job.job_type {
        BatchJobTypeEnum::InvoiceRegisterExport => {
            params::<InvoiceRegisterExportParams>(job).map(|p| {
                let kind = if p.lines {
                    "invoice-lines"
                } else {
                    "invoices-credit-notes"
                };
                match p.scope {
                    InvoiceRegisterScope::Period {
                        period_start,
                        period_end,
                        ..
                    } => format!("{kind}-{period_start}-{period_end}.csv"),
                    InvoiceRegisterScope::Invoices { .. } => {
                        if p.lines {
                            "invoice-lines.csv".to_string()
                        } else {
                            "invoices.csv".to_string()
                        }
                    }
                }
            })
        }
        BatchJobTypeEnum::ArAgingExport => {
            params::<ArAgingExportParams>(job).map(|p| format!("ar-aging-{}.csv", p.as_of))
        }
        BatchJobTypeEnum::PaymentRegisterExport => params::<PaymentRegisterExportParams>(job)
            .map(|p| format!("payments-refunds-{}-{}.csv", p.period_start, p.period_end)),
        BatchJobTypeEnum::TaxReportExport => {
            Some(format!("tax-report-transactions-{}.csv", job.id))
        }
        BatchJobTypeEnum::EventCsvImport
        | BatchJobTypeEnum::CustomerCsvImport
        | BatchJobTypeEnum::SubscriptionCsvImport
        | BatchJobTypeEnum::SubscriptionPlanMigration
        | BatchJobTypeEnum::SignupPlanBackfill => None,
    };
    named.unwrap_or_else(|| format!("output-{}.csv", job.id))
}
