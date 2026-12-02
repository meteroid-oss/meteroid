use chrono::NaiveDate;
use common_domain::ids::{InvoiceId, InvoicingEntityId};
use serde::{Deserialize, Serialize};

/// Parameters carried in the job's `input_params` (JSONB).
#[derive(Debug, Serialize, Deserialize)]
pub struct TaxReportExportParams {
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    #[serde(default)]
    pub invoicing_entity_id: Option<InvoicingEntityId>,
    /// Optional override for the per-chunk date-range width (days).
    #[serde(default)]
    pub bucket_days: Option<i64>,
}

/// What an invoices and credit notes register covers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InvoiceRegisterScope {
    /// Invoices issued and credit notes finalized over the days, both included.
    Period {
        period_start: NaiveDate,
        period_end: NaiveDate,
        #[serde(default)]
        invoicing_entity_id: Option<InvoicingEntityId>,
    },
    /// These invoices, whatever their date and status (a selection of the invoice list).
    Invoices { invoice_ids: Vec<InvoiceId> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InvoiceRegisterExportParams {
    pub scope: InvoiceRegisterScope,
    /// One row per line of each document instead of one per document.
    #[serde(default)]
    pub lines: bool,
}

/// Open receivables as of the end of `as_of`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ArAgingExportParams {
    pub as_of: NaiveDate,
    #[serde(default)]
    pub invoicing_entity_id: Option<InvoicingEntityId>,
}

/// Payments and refunds processed over the days, both included.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PaymentRegisterExportParams {
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    #[serde(default)]
    pub invoicing_entity_id: Option<InvoicingEntityId>,
}

/// The most invoices a selection export takes: a page of the invoice list.
pub const MAX_SELECTED_INVOICES: usize = 500;

/// The finance exports' jobs: read with invoices:read through `FinanceExportsService`, never
/// with the developers' batch jobs.
pub const FINANCE_EXPORT_JOB_TYPES: [meteroid_domain::enums::BatchJobTypeEnum; 3] = [
    meteroid_domain::enums::BatchJobTypeEnum::InvoiceRegisterExport,
    meteroid_domain::enums::BatchJobTypeEnum::ArAgingExport,
    meteroid_domain::enums::BatchJobTypeEnum::PaymentRegisterExport,
];

/// A sign-up plan backfill's `input_params`; its input file holds the customer ids, one a line
/// under a `customer_id` header.
#[derive(Debug, Serialize, Deserialize)]
pub struct SignupPlanBackfillParams {
    pub product_family_id: common_domain::ids::ProductFamilyId,
    /// The sign-up plan's version previewed: the job stops starting customers once it changed.
    pub plan_version_id: common_domain::ids::PlanVersionId,
}

pub const SIGNUP_PLAN_BACKFILL_HEADER: &str = "customer_id";
