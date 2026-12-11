//! What a finalized invoice billed of usage, per line and group of dimensions, against what
//! metering returns for the same reads now.

use crate::enums::InvoiceStatusEnum;
use crate::usage_attribution::UsageScope;
use chrono::{DateTime, NaiveDateTime, Utc};
use common_domain::ids::BillableMetricId;
use rust_decimal::Decimal;
use std::collections::{BTreeMap, HashMap};

/// The dimensions of one group of a usage read, as metering returned them.
pub type UsageGroup = BTreeMap<String, String>;

/// Whether the usage of `group` is billed by a line keyed by `line`: every dimension the line
/// keys has the group's value (a blank one, the group's lack of it); a line keying none bills all.
pub fn line_bills_group(line: Option<&HashMap<String, String>>, group: &UsageGroup) -> bool {
    line.is_none_or(|line| {
        line.iter().all(|(key, value)| match group.get(key) {
            Some(read) => read == value,
            None => value.is_empty(),
        })
    })
}

/// Each group of `stored` or `current` with its stored and current value, zero where absent.
pub fn pair_groups(
    stored: &[(UsageGroup, Decimal)],
    current: &[(UsageGroup, Decimal)],
) -> Vec<(UsageGroup, Decimal, Decimal)> {
    let mut paired: BTreeMap<UsageGroup, (Decimal, Decimal)> = BTreeMap::new();
    for (group, value) in stored {
        paired.entry(group.clone()).or_default().0 += value;
    }
    for (group, value) in current {
        paired.entry(group.clone()).or_default().1 += value;
    }
    paired
        .into_iter()
        .map(|(group, (stored, current))| (group, stored, current))
        .collect()
}

/// One metering read a usage line was priced from, as pricing made it: the window it queried, its
/// parameters beyond the metric's definition, and the groups of it the line billed, before unit
/// conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineUsageRead {
    pub line_id: String,
    pub metric_id: BillableMetricId,
    pub definition_hash: String,
    /// Sorted.
    pub rated_dimensions: Vec<String>,
    pub usage_scope: UsageScope,
    pub window_start: NaiveDateTime,
    pub window_end: NaiveDateTime,
    /// When metering answered it.
    pub read_at: DateTime<Utc>,
    pub groups: Vec<(UsageGroup, Decimal)>,
}

/// Why a finalized invoice's usage line keeps no snapshot of the reads it was priced from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageNotCaptured {
    /// Its lines were priced before the finalization (a draft paid, an adjustment, a checkout
    /// settled later), whose reads were not kept: drafts keep none.
    PricedBeforeFinalization,
    /// An operator edited the draft's lines.
    ManuallyEdited,
    /// A read it was priced from could not be attributed to it.
    NotAttributable,
    /// Finalized before usage snapshots were kept.
    NotRecorded,
}

impl UsageNotCaptured {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PricedBeforeFinalization => "priced_before_finalization",
            Self::ManuallyEdited => "manually_edited",
            Self::NotAttributable => "not_attributable",
            Self::NotRecorded => "not_recorded",
        }
    }

    pub fn parse(reason: &str) -> Option<Self> {
        [
            Self::PricedBeforeFinalization,
            Self::ManuallyEdited,
            Self::NotAttributable,
            Self::NotRecorded,
        ]
        .into_iter()
        .find(|known| known.as_str() == reason)
    }
}

/// One group of one read of a finalized invoice's usage line: the aggregate it was priced from and
/// the one metering returns now for the same read, before unit conversion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSnapshotDiff {
    pub line_id: String,
    pub metric_id: BillableMetricId,
    pub window_start: NaiveDateTime,
    pub window_end: NaiveDateTime,
    pub group: UsageGroup,
    pub stored: Decimal,
    pub current: Decimal,
    /// `current - stored`.
    pub delta: Decimal,
    /// The metric no longer computes what it did at finalization: the delta mixes late events
    /// with the redefinition.
    pub definition_changed: bool,
}

/// What became of one usage line of a finalized invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineUsageDrift {
    /// Each group of each read it was priced from, against metering now.
    Compared {
        line_id: String,
        metric_id: BillableMetricId,
        groups: Vec<UsageSnapshotDiff>,
    },
    /// Its reads were not kept: nothing can be said of its drift.
    NotCaptured {
        line_id: String,
        metric_id: BillableMetricId,
        reason: UsageNotCaptured,
    },
}

/// A finalized invoice's usage against metering now: one entry per usage line, none for an
/// invoice billing no usage. Its status and credited total let a reader set aside a voided or
/// credited invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceUsageDrift {
    pub invoice_status: InvoiceStatusEnum,
    /// The total of its finalized credit notes, in cents.
    pub credited_total: i64,
    pub lines: Vec<LineUsageDrift>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn group(pairs: &[(&str, &str)]) -> UsageGroup {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn a_line_bills_the_groups_of_its_dimensions() {
        let eu = group(&[("region", "eu"), ("tier", "pro")]);
        let none = group(&[]);
        assert!(line_bills_group(None, &eu));
        let line = HashMap::from([("region".to_owned(), "eu".to_owned())]);
        assert!(line_bills_group(Some(&line), &eu));
        assert!(!line_bills_group(Some(&line), &none));
        let us = HashMap::from([("region".to_owned(), "us".to_owned())]);
        assert!(!line_bills_group(Some(&us), &eu));
        let blank = HashMap::from([("region".to_owned(), String::new())]);
        assert!(line_bills_group(Some(&blank), &none));
        assert!(!line_bills_group(Some(&blank), &eu));
    }

    #[test]
    fn a_reason_reads_back() {
        for reason in [
            UsageNotCaptured::PricedBeforeFinalization,
            UsageNotCaptured::ManuallyEdited,
            UsageNotCaptured::NotAttributable,
            UsageNotCaptured::NotRecorded,
        ] {
            assert_eq!(UsageNotCaptured::parse(reason.as_str()), Some(reason));
        }
        assert_eq!(UsageNotCaptured::parse("other"), None);
    }

    #[test]
    fn groups_pair_up_with_zero_where_one_side_has_none() {
        let (eu, us, ap) = (
            group(&[("region", "eu")]),
            group(&[("region", "us")]),
            group(&[("region", "ap")]),
        );
        let paired = pair_groups(
            &[(eu.clone(), dec!(10)), (us.clone(), dec!(4))],
            &[(eu.clone(), dec!(12.5)), (ap.clone(), dec!(1))],
        );
        assert_eq!(
            paired,
            vec![
                (ap, dec!(0), dec!(1)),
                (eu, dec!(10), dec!(12.5)),
                (us, dec!(4), dec!(0)),
            ]
        );
    }
}
