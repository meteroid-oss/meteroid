//! What needs the operator on Home: money owed, blocked billing, pending decisions, customers
//! about to change. Amounts are in the reporting currency, minor units, at current rates.

use chrono::NaiveDateTime;
use common_domain::ids::WebhookEndpointId;
use common_domain::rbac::Permission;

use crate::home_rows::HomeRow;
use crate::invoice_finalize_failures::InvoiceFinalizeFailureReason;

pub const TRIALS_ENDING_WITHIN_DAYS: u32 = 7;

/// Whole days past due, `max_days` included; the last bucket is open-ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgeBound {
    pub min_days: u32,
    pub max_days: Option<u32>,
}

/// An invoice past due by less than a day falls in the first bucket.
pub const OVERDUE_AGE_BUCKETS: [AgeBound; 3] = [
    AgeBound {
        min_days: 1,
        max_days: Some(30),
    },
    AgeBound {
        min_days: 31,
        max_days: Some(60),
    },
    AgeBound {
        min_days: 61,
        max_days: None,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AttentionRow {
    AtStake,
    FailedPayments,
    Overdue,
    BlockedDrafts,
    RejectedEvents,
    FailingWebhooks,
    QuotesAwaitingSignature,
    TrialsEnding,
    Cancelling,
}

impl HomeRow for AttentionRow {
    const ALL: &'static [Self] = &[
        AttentionRow::AtStake,
        AttentionRow::FailedPayments,
        AttentionRow::Overdue,
        AttentionRow::BlockedDrafts,
        AttentionRow::RejectedEvents,
        AttentionRow::FailingWebhooks,
        AttentionRow::QuotesAwaitingSignature,
        AttentionRow::TrialsEnding,
        AttentionRow::Cancelling,
    ];

    fn permission(self) -> Permission {
        match self {
            AttentionRow::AtStake
            | AttentionRow::FailedPayments
            | AttentionRow::Overdue
            | AttentionRow::BlockedDrafts => Permission::InvoicesRead,
            AttentionRow::RejectedEvents => Permission::EventsRead,
            AttentionRow::FailingWebhooks => Permission::DevelopersRead,
            AttentionRow::QuotesAwaitingSignature => Permission::QuotesRead,
            AttentionRow::TrialsEnding | AttentionRow::Cancelling => Permission::SubscriptionsRead,
        }
    }
}

/// Everything but the rejected usage events, which metering holds. `None`: a row not computed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HomeAttention {
    /// Unpaid on the invoices overdue or in payment recovery, each counted once.
    pub at_stake: Option<i64>,
    pub failed_payments: Option<FailedPayments>,
    pub overdue: Option<Overdue>,
    pub blocked_drafts: Option<BlockedDrafts>,
    pub failing_webhooks: Option<FailingWebhooks>,
    pub quotes_awaiting_signature: Option<QuotesAwaitingSignature>,
    pub trials_ending: Option<TrialsEnding>,
    pub cancelling: Option<Cancelling>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FailedPayments {
    pub invoices: i64,
    pub amount: i64,
    pub next_retry_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OverdueBucket {
    pub bound: AgeBound,
    pub invoices: i64,
    pub amount: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Overdue {
    pub invoices: i64,
    pub amount: i64,
    /// One per [`OVERDUE_AGE_BUCKETS`], in order.
    pub buckets: Vec<OverdueBucket>,
}

impl Default for Overdue {
    fn default() -> Self {
        Overdue {
            invoices: 0,
            amount: 0,
            buckets: OVERDUE_AGE_BUCKETS
                .iter()
                .map(|bound| OverdueBucket {
                    bound: *bound,
                    invoices: 0,
                    amount: 0,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockedDrafts {
    pub invoices: i64,
    /// Most frequent first.
    pub reasons: Vec<(InvoiceFinalizeFailureReason, i64)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FailingWebhooks {
    pub endpoints: i64,
    pub oldest: Option<FailingEndpoint>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FailingEndpoint {
    pub id: WebhookEndpointId,
    pub url: String,
    pub failing_since: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QuotesAwaitingSignature {
    pub quotes: i64,
    pub arr: i64,
    pub oldest_sent_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrialsEnding {
    pub within_days: u32,
    pub subscriptions: i64,
    pub without_payment_method: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cancelling {
    pub subscriptions: i64,
    pub mrr: i64,
}
