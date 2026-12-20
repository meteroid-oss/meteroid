//! A card's rows summed up by the value of its first dimension (a model), for a card too large to
//! list row by row. Linear in the entries.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use rust_decimal::Decimal;

use crate::rate_cards::{RateCardEntry, rates_at};

/// The rows of one value of the card's first dimension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardLine {
    pub value: String,
    /// Its keys rated now or from a later day.
    pub rows: usize,
    /// Its lowest and highest rate in force, by currency (none on a credit card).
    pub ranges: BTreeMap<Option<String>, RateRange>,
    /// The first day after `on` one of its rates changes.
    pub next_change: Option<NaiveDate>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateRange {
    pub low: Decimal,
    pub high: Decimal,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RateCardLines {
    /// By value, the rows the search left.
    pub lines: Vec<RateCardLine>,
    /// Each dimension's patterns over every row, searched or not, with their rows.
    pub patterns: Vec<BTreeMap<String, usize>>,
    /// The currencies of the card's rates (none on a credit card).
    pub currencies: Vec<Option<String>>,
    /// Every row of the card, searched or not.
    pub rows: usize,
}

#[derive(Default)]
struct Row {
    label: Option<String>,
    next_change: Option<NaiveDate>,
    /// Left by the search.
    kept: bool,
}

/// The card's rows on `on` as lines. `search` (any case) keeps the rows whose pattern or label
/// holds it; empty keeps every row.
pub fn rate_card_lines(
    entries: &[RateCardEntry],
    dimensions: usize,
    on: NaiveDate,
    search: &str,
) -> RateCardLines {
    let search = search.trim().to_lowercase();
    let in_force = rates_at(entries, on);
    let mut rows: BTreeMap<Vec<String>, Row> = BTreeMap::new();
    let mut currencies = BTreeSet::new();
    for entry in &in_force {
        let row = rows.entry(entry.key_text()).or_default();
        row.label = row.label.take().or_else(|| entry.label.clone());
        currencies.insert(entry.currency.clone());
    }
    // A removal ahead changes a row in force; alone it is no row, as the sheet reads it.
    for entry in entries.iter().filter(|entry| entry.effective_from > on) {
        let key = entry.key_text();
        if entry.rate.is_none() && !rows.contains_key(&key) {
            continue;
        }
        let row = rows.entry(key).or_default();
        row.label = row.label.take().or_else(|| entry.label.clone());
        row.next_change = row.next_change.map_or(Some(entry.effective_from), |day| {
            Some(day.min(entry.effective_from))
        });
        currencies.insert(entry.currency.clone());
    }

    let mut patterns = vec![BTreeMap::<String, usize>::new(); dimensions];
    let mut lines: BTreeMap<String, RateCardLine> = BTreeMap::new();
    for (key, row) in rows.iter_mut() {
        for (at, pattern) in key.iter().enumerate().take(dimensions) {
            *patterns[at].entry(pattern.clone()).or_default() += 1;
        }
        row.kept = search.is_empty()
            || key
                .iter()
                .any(|pattern| pattern.to_lowercase().contains(&search))
            || row
                .label
                .as_deref()
                .is_some_and(|label| label.to_lowercase().contains(&search));
        if !row.kept {
            continue;
        }
        let value = key.first().cloned().unwrap_or_default();
        let line = lines.entry(value.clone()).or_insert_with(|| RateCardLine {
            value,
            rows: 0,
            ranges: BTreeMap::new(),
            next_change: None,
        });
        line.rows += 1;
        if let Some(day) = row.next_change {
            line.next_change = Some(line.next_change.map_or(day, |known| known.min(day)));
        }
    }
    // The ranges, from the rates in force of the rows kept.
    for entry in &in_force {
        let (Some(value), Some(rate)) = (entry.key.first(), entry.rate) else {
            continue;
        };
        let Some(line) = lines.get_mut(&value.as_text()) else {
            continue;
        };
        if !rows.get(&entry.key_text()).is_some_and(|row| row.kept) {
            continue;
        }
        line.ranges
            .entry(entry.currency.clone())
            .and_modify(|range| {
                range.low = range.low.min(rate);
                range.high = range.high.max(rate);
            })
            .or_insert(RateRange {
                low: rate,
                high: rate,
            });
    }

    RateCardLines {
        lines: lines.into_values().collect(),
        patterns,
        currencies: currencies.into_iter().collect(),
        rows: rows.len(),
    }
}

#[cfg(test)]
mod tests {
    use billing_core::rate_card::Pattern;
    use common_domain::ids::{BaseId, RateCardEntryId};
    use rust_decimal_macros::dec;

    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn entry(
        key: &[&str],
        from: &str,
        rate: Option<Decimal>,
        label: Option<&str>,
    ) -> RateCardEntry {
        RateCardEntry {
            id: RateCardEntryId::new(),
            key: key.iter().map(|part| Pattern::parse(part)).collect(),
            currency: Some("USD".into()),
            effective_from: day(from),
            rate,
            label: label.map(str::to_owned),
        }
    }

    fn card() -> Vec<RateCardEntry> {
        vec![
            entry(
                &["gpt-4.1", "input", "*"],
                "2026-01-01",
                Some(dec!(2.4)),
                Some("gpt-4.1 · Input"),
            ),
            entry(
                &["gpt-4.1", "output", "*"],
                "2026-01-01",
                Some(dec!(9.6)),
                None,
            ),
            entry(
                &["gpt-4.1", "input", "batch"],
                "2026-01-01",
                Some(dec!(1.2)),
                None,
            ),
            entry(
                &["gpt-4.1", "input", "*"],
                "2027-01-01",
                Some(dec!(3)),
                None,
            ),
            entry(&["claude", "input", "*"], "2026-01-01", Some(dec!(3)), None),
            // Removed: no longer a row.
            entry(
                &["claude", "output", "*"],
                "2026-01-01",
                Some(dec!(15)),
                None,
            ),
            entry(&["claude", "output", "*"], "2026-06-01", None, None),
            // Announced: a row from its day.
            entry(&["gemini", "input", "*"], "2027-03-01", Some(dec!(1)), None),
        ]
    }

    #[test]
    fn a_line_per_first_value_with_its_rows_ranges_and_next_change() {
        let lines = rate_card_lines(&card(), 3, day("2026-12-20"), "");
        assert_eq!(lines.rows, 5);
        assert_eq!(
            lines
                .lines
                .iter()
                .map(|line| (line.value.as_str(), line.rows))
                .collect::<Vec<_>>(),
            vec![("claude", 1), ("gemini", 1), ("gpt-4.1", 3)]
        );
        let gpt = &lines.lines[2];
        assert_eq!(
            gpt.ranges[&Some("USD".to_owned())],
            RateRange {
                low: dec!(1.2),
                high: dec!(9.6)
            }
        );
        assert_eq!(gpt.next_change, Some(day("2027-01-01")));
        assert!(lines.lines[1].ranges.is_empty(), "nothing in force yet");
        assert_eq!(
            lines.patterns[1],
            BTreeMap::from([("input".to_owned(), 4), ("output".to_owned(), 1)])
        );
        assert_eq!(
            lines.patterns[2],
            BTreeMap::from([("*".to_owned(), 4), ("batch".to_owned(), 1)])
        );
    }

    #[test]
    fn a_removal_ahead_changes_a_row_and_is_no_row_alone() {
        let entries = vec![
            entry(
                &["gpt-4.1", "input", "*"],
                "2026-01-01",
                Some(dec!(2)),
                None,
            ),
            entry(&["gpt-4.1", "input", "*"], "2027-01-01", None, None),
            // Removed already, and again ahead.
            entry(
                &["gpt-4.1", "output", "*"],
                "2026-01-01",
                Some(dec!(8)),
                None,
            ),
            entry(&["gpt-4.1", "output", "*"], "2026-06-01", None, None),
            entry(&["gpt-4.1", "output", "*"], "2027-02-01", None, None),
        ];
        let lines = rate_card_lines(&entries, 3, day("2026-12-20"), "");
        assert_eq!(lines.rows, 1);
        assert_eq!(lines.lines[0].rows, 1);
        assert_eq!(lines.lines[0].next_change, Some(day("2027-01-01")));
    }

    #[test]
    fn a_search_keeps_the_rows_whose_pattern_or_label_holds_it() {
        let by_tier = rate_card_lines(&card(), 3, day("2026-12-20"), "BATCH");
        assert_eq!(by_tier.lines.len(), 1);
        assert_eq!(by_tier.lines[0].rows, 1);
        assert_eq!(
            by_tier.lines[0].ranges[&Some("USD".to_owned())],
            RateRange {
                low: dec!(1.2),
                high: dec!(1.2)
            }
        );
        assert_eq!(by_tier.rows, 5, "the card's rows, searched or not");

        let by_label = rate_card_lines(&card(), 3, day("2026-12-20"), "gpt-4.1 · input");
        assert_eq!(by_label.lines.len(), 1);
        assert_eq!(by_label.lines[0].rows, 1);
    }
}
