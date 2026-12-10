//! The counters support reads to see what reconcile billed nothing for. Pricing returns what it
//! found; its callers record it here.

use common_domain::ids::TenantId;
use opentelemetry::metrics::Counter;
use std::sync::LazyLock;

/// Issued lines past the watermark that bill no charge the facts evaluate (or more than one):
/// they bill nothing, and each is counted for support to look at.
static RECONCILE_UNMATCHED: LazyLock<Counter<u64>> = LazyLock::new(|| {
    common_logging::GLOBAL_METER
        .u64_counter("billing_reconcile_unmatched_lines")
        .with_description(
            "Issued lines past the reconcile watermark that bill no charge of the facts",
        )
        .build()
});

/// What the facts put on a document written before them that no document billed: never added to
/// it (R-077), counted so a charge left unbilled shows.
static RECONCILE_UNBILLED: LazyLock<Counter<u64>> = LazyLock::new(|| {
    common_logging::GLOBAL_METER
        .u64_counter("billing_reconcile_unbilled_minor")
        .with_description(
            "What the facts put on a written document that no document billed, in minor units",
        )
        .build()
});

/// What the documents billed of a charge beyond what the facts owe it, found by a period invoice:
/// given back by a change's notes only, counted so a charge billed too much shows.
static RECONCILE_OVERBILLED: LazyLock<Counter<u64>> = LazyLock::new(|| {
    common_logging::GLOBAL_METER
        .u64_counter("billing_reconcile_overbilled_minor")
        .with_description(
            "What the documents billed of a charge beyond what the facts owe it, in minor units",
        )
        .build()
});

/// What reconcile owes back beyond what a charge's lines have left (R-085): settled by the notes
/// that took it first, counted so support sees why a refund is below proration.
static RECONCILE_SHORT: LazyLock<Counter<u64>> = LazyLock::new(|| {
    common_logging::GLOBAL_METER
        .u64_counter("billing_reconcile_short_minor")
        .with_description(
            "What reconcile owes back beyond what a charge's lines have left, in minor units",
        )
        .build()
});

/// What a period invoice's reconcile found that it bills nothing for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReconcileFindings {
    /// Issued lines past the watermark that bill no charge of the facts, or more than one.
    pub unmatched_lines: u64,
    /// What the facts owe that no document billed, in minor units.
    pub unbilled_minor: u64,
    /// What the documents billed beyond what the facts owe, in minor units.
    pub overbilled_minor: u64,
}

/// Adds a period invoice's findings to the tenant's counters.
pub(in crate::services) fn record_reconcile(tenant: TenantId, findings: &ReconcileFindings) {
    let tenant = [common_logging::KeyValue::new("tenant", tenant.to_string())];
    add_found(&RECONCILE_UNMATCHED, findings.unmatched_lines, &tenant);
    add_found(&RECONCILE_UNBILLED, findings.unbilled_minor, &tenant);
    add_found(&RECONCILE_OVERBILLED, findings.overbilled_minor, &tenant);
}

fn add_found(counter: &Counter<u64>, amount: u64, tenant: &[common_logging::KeyValue]) {
    if amount > 0 {
        counter.add(amount, tenant);
    }
}

/// Adds what a change owes back beyond a charge's lines to the tenant's counter.
pub(in crate::services) fn record_short(tenant: TenantId, change: &'static str, amount: i64) {
    RECONCILE_SHORT.add(
        u64::try_from(amount).unwrap_or(0),
        &[
            common_logging::KeyValue::new("tenant", tenant.to_string()),
            common_logging::KeyValue::new("change", change),
        ],
    );
}
