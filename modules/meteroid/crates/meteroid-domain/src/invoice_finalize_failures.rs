//! Why a draft could not be issued: the reason told from the error of the failed attempt.
use crate::errors::StoreError;
use chrono::{DateTime, Utc};
use common_domain::ids::{BaseId, CustomerId, EventId, InvoiceId, SubscriptionId, TenantId};
use diesel_models::invoice_finalize_failures::InvoiceFinalizeFailureRow;
use error_stack::{AttachmentKind, FrameKind, Report};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InvoiceFinalizeFailureReason {
    Other,
    /// Usage could not be read or priced, or recomputed to nothing where lines were billed.
    Usage,
    Tax,
    /// Credit could not be settled against the invoice.
    Credit,
    /// Usage no rate prices: an automatic finalization waits for its rates.
    Unrated,
}

impl InvoiceFinalizeFailureReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Other => "OTHER",
            Self::Usage => "USAGE",
            Self::Tax => "TAX",
            Self::Credit => "CREDIT",
            Self::Unrated => "UNRATED",
        }
    }

    pub fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "OTHER" => Ok(Self::Other),
            "USAGE" => Ok(Self::Usage),
            "TAX" => Ok(Self::Tax),
            "CREDIT" => Ok(Self::Credit),
            "UNRATED" => Ok(Self::Unrated),
            other => Err(StoreError::InvalidArgument(format!(
                "unknown finalize failure reason {other:?}"
            ))),
        }
    }

    /// The reason of a failed attempt at issuing a draft, `None` when it is no failure of the
    /// draft (a scheduled wait, a refused request, metering not ready yet). The deepest frame
    /// that tells a reason names it: the cause, not what wrapped it.
    pub fn of(error: &Report<StoreError>) -> Option<Self> {
        let mut reason = Self::Other;
        for frame in error.frames() {
            if frame.downcast_ref::<NotAFinalizeFailure>().is_some() {
                return None;
            }
            if let Some(told) = frame.downcast_ref::<Self>() {
                reason = *told;
                continue;
            }
            match frame.downcast_ref::<StoreError>() {
                Some(StoreError::MeteringNotReady) => return None,
                Some(StoreError::TaxError) => reason = Self::Tax,
                Some(
                    StoreError::MeteringServiceError
                    | StoreError::UsageUnavailable
                    | StoreError::InvoiceComputationError,
                ) => reason = Self::Usage,
                _ => {}
            }
        }
        Some(reason)
    }
}

/// A draft that could not be issued, sent when it first fails (`invoice.finalize_failed`): a
/// retry failing again sends nothing until the draft is issued and fails anew.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InvoiceFinalizeFailedEvent {
    pub id: EventId,
    pub tenant_id: TenantId,
    pub invoice_id: InvoiceId,
    pub customer_id: CustomerId,
    pub subscription_id: Option<SubscriptionId>,
    pub reason: InvoiceFinalizeFailureReason,
    /// Fit for the user, e.g. the usage no rate prices.
    pub error: String,
    pub failed_at: DateTime<Utc>,
}

impl InvoiceFinalizeFailedEvent {
    pub const ROUTING_KEY: &'static str = "invoice.finalize_failed";

    /// One per failing streak of a draft.
    pub fn event_id(invoice_id: InvoiceId, first_failed_at: DateTime<Utc>) -> EventId {
        const NAMESPACE: uuid::Uuid =
            uuid::Uuid::from_u128(0x6f1c_2a8e_93d4_4b57_a0e2_5c71_d84b_19f3);
        let key = format!("{}:{}", invoice_id.as_uuid(), first_failed_at.to_rfc3339());
        EventId::from(uuid::Uuid::new_v5(&NAMESPACE, key.as_bytes()))
    }
}

/// Attached to an error that stops a finalization with nothing wrong with the draft (it waits
/// for a volume agreement's window, the request asked the impossible): it is not recorded.
#[derive(Debug, Clone, Copy)]
pub struct NotAFinalizeFailure;

/// Attached to the error of an attempt at issuing this draft, so the caller ending the failed
/// transaction can record it.
#[derive(Debug, Clone, Copy)]
pub struct FinalizeAttempt {
    pub tenant_id: TenantId,
    pub invoice_id: InvoiceId,
}

impl FinalizeAttempt {
    pub fn of(error: &Report<StoreError>) -> Option<Self> {
        error
            .frames()
            .find_map(|frame| frame.downcast_ref::<Self>())
            .copied()
    }
}

const ERROR_TEXT_MAX_CHARS: usize = 2000;

/// The error as stored: its contexts, outermost first, then what was attached to explain them.
pub fn failure_text(error: &Report<StoreError>) -> String {
    if let Some(hold) = crate::rate_cards::UsageUnrated::of(error) {
        return hold.0.clone();
    }
    let mut text = format!("{error:#}");
    for frame in error.frames() {
        if let FrameKind::Attachment(AttachmentKind::Printable(printable)) = frame.kind() {
            text.push_str("; ");
            text.push_str(&printable.to_string());
        }
    }
    match text.char_indices().nth(ERROR_TEXT_MAX_CHARS) {
        Some((end, _)) => {
            text.truncate(end);
            text.push('…');
            text
        }
        None => text,
    }
}

#[derive(Debug, Clone)]
pub struct InvoiceFinalizeFailure {
    pub invoice_id: InvoiceId,
    pub reason: InvoiceFinalizeFailureReason,
    pub error: String,
    pub attempts: i32,
    pub first_failed_at: DateTime<Utc>,
    pub last_failed_at: DateTime<Utc>,
}

impl TryFrom<InvoiceFinalizeFailureRow> for InvoiceFinalizeFailure {
    type Error = Report<StoreError>;

    fn try_from(row: InvoiceFinalizeFailureRow) -> Result<Self, Self::Error> {
        Ok(Self {
            invoice_id: row.invoice_id,
            reason: InvoiceFinalizeFailureReason::parse(&row.reason)?,
            error: row.error,
            attempts: row.attempts,
            first_failed_at: row.first_failed_at,
            last_failed_at: row.last_failed_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cause_names_the_reason_not_what_wrapped_it() {
        let tax =
            Report::new(StoreError::TaxError).change_context(StoreError::InvoiceComputationError);
        assert_eq!(
            InvoiceFinalizeFailureReason::of(&tax),
            Some(InvoiceFinalizeFailureReason::Tax)
        );
        let credit = Report::new(StoreError::BillingInvariantViolated("unbalanced".into()))
            .attach_opaque(InvoiceFinalizeFailureReason::Credit)
            .change_context(StoreError::InvoiceComputationError);
        assert_eq!(
            InvoiceFinalizeFailureReason::of(&credit),
            Some(InvoiceFinalizeFailureReason::Credit)
        );
        let usage = Report::new(StoreError::MeteringServiceError);
        assert_eq!(
            InvoiceFinalizeFailureReason::of(&usage),
            Some(InvoiceFinalizeFailureReason::Usage)
        );
        let other = Report::new(StoreError::InvalidArgument("no".into()));
        assert_eq!(
            InvoiceFinalizeFailureReason::of(&other),
            Some(InvoiceFinalizeFailureReason::Other)
        );
    }

    #[test]
    fn a_wait_is_no_failure() {
        let held = Report::new(StoreError::InvalidArgument("waits".into()))
            .attach_opaque(NotAFinalizeFailure);
        assert_eq!(InvoiceFinalizeFailureReason::of(&held), None);
        let not_ready = Report::new(StoreError::MeteringNotReady)
            .change_context(StoreError::InvoiceComputationError);
        assert_eq!(InvoiceFinalizeFailureReason::of(&not_ready), None);
    }

    #[test]
    fn a_long_error_is_cut_on_a_char() {
        let error = Report::new(StoreError::InvalidArgument("é".repeat(5000)));
        let text = failure_text(&error);
        assert_eq!(text.chars().count(), ERROR_TEXT_MAX_CHARS + 1);
        assert!(text.ends_with('…'));
    }
}
