//! A rate card kept in sync with a price source, such as the LLM model catalog: each key's rate
//! is the source's per unit, times the card's unit size, its markup (or the key's override) and
//! each currency's rate per unit of the source's: the exchange rate, re-anchored once the market
//! moves past [`FX_DRIFT`], or a fixed one. A credit card converts through its unit's price. The
//! sync never removes a rate, and leaves pinned keys (those set by hand) and keys the source does
//! not name alone.
use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use common_domain::ids::{RateCardId, TenantId, UserId};
use diesel_models::rate_cards::{RateCardSyncApprovalRow, RateCardSyncRow};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::errors::StoreError;
use crate::rate_cards::{
    RateCard, RateCardDenomination, RateCardEntry, RateCardPurpose, RateCardRateInput,
    RateCardRatesSet, currency_code,
};

/// The places a synced rate is rounded to.
const RATE_DP: u32 = 10;

/// The key of a credit card's one conversion: credits per unit of the source's currency.
pub const CREDITS: &str = "credits";

/// A conversion following the exchange rate keeps its anchor until the market moves past 2% of
/// it: prices do not change with each day's rate.
pub const FX_DRIFT: Decimal = Decimal::from_parts(2, 0, 0, false, 2);

/// How a currency (or a credit card's credits) is reached from the source's currency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredCurrency")]
pub struct SyncCurrency {
    /// Per unit of the source's currency. Following the exchange rate: the rate last anchored,
    /// zero until the first sync.
    pub rate: Decimal,
    #[serde(rename = "fx")]
    pub follows_fx: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredCurrency {
    Fixed(Decimal),
    Anchored {
        rate: Decimal,
        #[serde(default)]
        fx: bool,
    },
}

impl From<StoredCurrency> for SyncCurrency {
    fn from(stored: StoredCurrency) -> Self {
        match stored {
            StoredCurrency::Fixed(rate) => SyncCurrency::fixed(rate),
            StoredCurrency::Anchored { rate, fx } => SyncCurrency {
                rate,
                follows_fx: fx,
            },
        }
    }
}

impl SyncCurrency {
    pub fn fixed(rate: Decimal) -> Self {
        Self {
            rate,
            follows_fx: false,
        }
    }

    pub fn fx() -> Self {
        Self {
            rate: Decimal::ZERO,
            follows_fx: true,
        }
    }

    /// Anchored at `market` when it never was, or once the market moved past [`FX_DRIFT`].
    pub fn anchored(self, market: Decimal) -> Self {
        let drifted =
            self.rate <= Decimal::ZERO || ((market - self.rate) / self.rate).abs() > FX_DRIFT;
        if self.follows_fx && drifted {
            Self {
                rate: market,
                ..self
            }
        } else {
            self
        }
    }
}

/// What a sync does to the keys an override matches. A key segment `*` matches any value, `x*`
/// any value starting with `x`.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SyncOverride {
    pub key: Vec<String>,
    /// Replaces the card's markup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markup: Option<Decimal>,
    /// The sync never writes these keys.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// The keys follow the source's rates of this key instead of their own: `["fast", "*"]`
    /// following `["gpt-4.1-mini", "*"]` takes each token class of `gpt-4.1-mini`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_key: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardSync {
    pub rate_card_id: RateCardId,
    pub tenant_id: TenantId,
    pub source: String,
    pub markup: Decimal,
    /// Each currency written; a credit card's one conversion is [`CREDITS`].
    pub currencies: BTreeMap<String, SyncCurrency>,
    /// The source's subsets followed; all when empty.
    pub scope: Vec<String>,
    pub overrides: Vec<SyncOverride>,
    pub paused: bool,
    /// The card whose markup, currencies and pause this one takes on each sync.
    pub follows: Option<RateCardId>,
    pub synced_at: Option<DateTime<Utc>>,
    pub source_version: Option<String>,
}

/// What a sync is set to, written by [`crate::repositories::RateCardSyncInterface`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardSyncSettings {
    pub source: String,
    pub markup: Decimal,
    /// A money card's currencies; a credit card's are its unit's, converted at sync.
    pub currencies: BTreeMap<String, SyncCurrency>,
    pub scope: Vec<String>,
    pub overrides: Vec<SyncOverride>,
    pub paused: bool,
    /// The card whose markup, currencies and pause this one takes on each sync.
    pub follows: Option<RateCardId>,
}

impl RateCardSyncSettings {
    /// Codes upper-cased and known, fixed rates positive, and a card the sync can write.
    pub fn checked(mut self, card: &RateCard) -> Result<Self, StoreError> {
        let invalid = |message: &str| Err(StoreError::InvalidArgument(message.to_owned()));
        if self.source.trim().is_empty() {
            return invalid("a synced card names its source");
        }
        if self.markup <= Decimal::ZERO {
            return invalid("a markup is positive");
        }
        if self.follows == Some(card.id) {
            return invalid("a synced card can't follow itself");
        }
        if card.denomination == RateCardDenomination::Money {
            if self.currencies.is_empty() {
                return invalid("a synced card writes at least one currency");
            }
            let mut currencies = BTreeMap::new();
            for (code, currency) in self.currencies {
                if currency.rate < Decimal::ZERO
                    || (!currency.follows_fx && currency.rate == Decimal::ZERO)
                {
                    return invalid("a fixed currency rate is positive");
                }
                currencies.insert(currency_code(&code)?, currency);
            }
            self.currencies = currencies;
        } else {
            self.currencies = BTreeMap::from([(CREDITS.to_owned(), SyncCurrency::fx())]);
        }
        for item in &self.overrides {
            if item.key.len() != card.dimensions.len()
                || item
                    .source_key
                    .as_ref()
                    .is_some_and(|key| key.len() != card.dimensions.len())
            {
                return invalid("an override's key names one value per dimension of the card");
            }
            if item.markup.is_some_and(|markup| markup <= Decimal::ZERO) {
                return invalid("a markup is positive");
            }
        }
        self.scope = self
            .scope
            .into_iter()
            .map(|subset| subset.trim().to_owned())
            .filter(|subset| !subset.is_empty())
            .collect();
        Ok(self)
    }
}

/// A source's rate of one key per unit of usage, in the source's currency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceRate {
    pub key: Vec<String>,
    pub rate: Decimal,
    pub label: Option<String>,
    /// The day the source starts charging it: a price it announced ahead. None: in force now.
    pub from: Option<NaiveDate>,
}

/// One key of a card in one currency (none on a credit card).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Slot {
    key: Vec<String>,
    currency: Option<String>,
}

/// A slot's rates by the day each starts; none: removed from that day.
type History = BTreeMap<NaiveDate, Option<Decimal>>;

/// The rate in force on `day` among one key's rates: the latest started by then.
pub fn rate_on(rates: &[SourceRate], day: NaiveDate) -> Option<&SourceRate> {
    rates
        .iter()
        .filter(|rate| rate.from.is_none_or(|from| from <= day))
        .max_by_key(|rate| rate.from)
}

fn segment_matches(pattern: &str, value: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => value.starts_with(prefix),
        None => pattern == value,
    }
}

pub fn key_matches(pattern: &[String], key: &[String]) -> bool {
    pattern.len() == key.len()
        && pattern
            .iter()
            .zip(key)
            .all(|(pattern, value)| segment_matches(pattern, value))
}

/// Exact segments first: the override naming more of the key wins.
fn specificity(pattern: &[String]) -> usize {
    pattern
        .iter()
        .filter(|segment| !segment.ends_with('*'))
        .count()
}

impl RateCardSync {
    pub fn is_pinned(&self, key: &[String]) -> bool {
        self.overrides
            .iter()
            .any(|item| item.pinned && key_matches(&item.key, key))
    }

    /// The markup of `key`: its most specific override's, else the card's.
    pub fn markup_for(&self, key: &[String]) -> Decimal {
        self.overrides
            .iter()
            .filter(|item| item.markup.is_some() && key_matches(&item.key, key))
            .max_by_key(|item| specificity(&item.key))
            .and_then(|item| item.markup)
            .unwrap_or(self.markup)
    }

    /// The source rates of each key the card follows, the one in force now and those announced
    /// ahead: the source's own keys, then those an override makes follow another, which replace
    /// them.
    pub fn followed(&self, source: &[SourceRate]) -> BTreeMap<Vec<String>, Vec<SourceRate>> {
        let mut followed: BTreeMap<Vec<String>, Vec<SourceRate>> = BTreeMap::new();
        for rate in source {
            followed
                .entry(rate.key.clone())
                .or_default()
                .push(rate.clone());
        }
        for item in &self.overrides {
            let Some(source_key) = &item.source_key else {
                continue;
            };
            let mut redirected: BTreeMap<Vec<String>, Vec<SourceRate>> = BTreeMap::new();
            for rate in source
                .iter()
                .filter(|rate| key_matches(source_key, &rate.key))
            {
                let key: Vec<String> = item
                    .key
                    .iter()
                    .zip(&rate.key)
                    .map(|(target, value)| {
                        if target.ends_with('*') {
                            value.clone()
                        } else {
                            target.clone()
                        }
                    })
                    .collect();
                // A label names the source's key: another key following its rates takes none.
                let label = (key == rate.key).then(|| rate.label.clone()).flatten();
                redirected.entry(key).or_default().push(SourceRate {
                    key: rate.key.clone(),
                    rate: rate.rate,
                    label,
                    from: rate.from,
                });
            }
            followed.extend(redirected);
        }
        followed
    }

    /// The rate `key` takes in each currency (none on a credit card) from its source rate per
    /// unit, as a sync writes it; a conversion not anchored yet writes none.
    pub fn written_rates(
        &self,
        card: &RateCard,
        key: &[String],
        source_rate: Decimal,
    ) -> Vec<(Option<String>, Decimal)> {
        let base = source_rate * card.unit_size * self.markup_for(key);
        self.currencies
            .iter()
            .filter(|(_, conversion)| conversion.rate > Decimal::ZERO)
            .map(|(code, conversion)| {
                let currency = match card.denomination {
                    RateCardDenomination::Money => Some(code.clone()),
                    RateCardDenomination::CreditUnit(_) => None,
                };
                (
                    currency,
                    (base * conversion.rate).round_dp(RATE_DP).normalize(),
                )
            })
            .collect()
    }

    /// The rates the card takes from `source`, each followed key not pinned in each currency
    /// unless the rate in force is already it: a key's first rate from `first_from` (today, or the
    /// day a newly mapped model was first used), a change of a price card's from tomorrow (so no
    /// usage already rated today is rated anew), of a cost card's from today, and a price the
    /// source announced ahead from its day. A day the card holds a rate of the key from, later
    /// than that, which the source no longer names, takes the source's rate of then: the price
    /// it announced and withdrew is withdrawn. One batch per day, the earliest first.
    pub fn plan(
        &self,
        card: &RateCard,
        existing: &[RateCardEntry],
        source: &[SourceRate],
        today: NaiveDate,
        first_from: NaiveDate,
    ) -> Vec<RateCardRatesSet> {
        self.plan_followed(card, existing, self.followed(source), today, first_from)
    }

    /// Each key is planned on its own, so planning a few keys needs only their own entries.
    pub fn plan_followed(
        &self,
        card: &RateCard,
        existing: &[RateCardEntry],
        followed: BTreeMap<Vec<String>, Vec<SourceRate>>,
        today: NaiveDate,
        first_from: NaiveDate,
    ) -> Vec<RateCardRatesSet> {
        let change_from = match card.purpose {
            RateCardPurpose::Price => today.succ_opt().unwrap_or(today),
            RateCardPurpose::Cost => today,
        };
        let first_from = first_from.min(today);
        let mut held: BTreeMap<Slot, History> = BTreeMap::new();
        for entry in existing {
            held.entry(Slot {
                key: entry.key_text(),
                currency: entry.currency.clone(),
            })
            .or_default()
            .insert(entry.effective_from, entry.rate);
        }
        let mut batches: BTreeMap<NaiveDate, Vec<RateCardRateInput>> = BTreeMap::new();
        for (key, rates) in followed {
            if self.is_pinned(&key) {
                continue;
            }
            let written_on =
                |day: NaiveDate| -> BTreeMap<Option<String>, (Decimal, Option<String>)> {
                    rate_on(&rates, day)
                        .map(|rate| {
                            self.written_rates(card, &key, rate.rate)
                                .into_iter()
                                .map(|(currency, written)| {
                                    (currency, (written, rate.label.clone()))
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                };
            let announced: Vec<NaiveDate> = rates.iter().filter_map(|rate| rate.from).collect();
            let currencies: std::collections::BTreeSet<Option<String>> =
                std::iter::once(change_from)
                    .chain(announced.iter().copied())
                    .flat_map(|day| written_on(day).into_keys())
                    .collect();
            for currency in currencies {
                let slot = Slot {
                    key: key.clone(),
                    currency: currency.clone(),
                };
                let start = if held.contains_key(&slot) {
                    change_from
                } else {
                    first_from
                };
                // The key's history in the currency, as the batches before leave it.
                let mut history = held.get(&slot).cloned().unwrap_or_default();
                let mut days: std::collections::BTreeSet<NaiveDate> = announced
                    .iter()
                    .copied()
                    .filter(|day| *day > start)
                    .chain(history.keys().copied().filter(|day| *day > start))
                    .collect();
                days.insert(start);
                for day in days {
                    let Some((rate, label)) = written_on(day).remove(&currency) else {
                        continue;
                    };
                    let in_force = history
                        .range(..=day)
                        .next_back()
                        .and_then(|(_, rate)| *rate);
                    if in_force == Some(rate) {
                        continue;
                    }
                    history.insert(day, Some(rate));
                    batches.entry(day).or_default().push(RateCardRateInput {
                        key: key.clone(),
                        currency: currency.clone(),
                        rate,
                        label,
                    });
                }
            }
        }
        batches
            .into_iter()
            .map(|(effective_from, rates)| RateCardRatesSet {
                effective_from: Some(effective_from),
                rates,
                remove: vec![],
            })
            .collect()
    }

    /// The overrides once `keys` are pinned: a key already pinned is left as it is.
    pub fn pinning(&self, keys: &[Vec<String>]) -> Option<Vec<SyncOverride>> {
        let mut overrides = self.overrides.clone();
        let mut changed = false;
        for key in keys {
            if overrides
                .iter()
                .any(|item| item.pinned && key_matches(&item.key, key))
            {
                continue;
            }
            overrides.push(SyncOverride {
                key: key.clone(),
                pinned: true,
                ..SyncOverride::default()
            });
            changed = true;
        }
        changed.then_some(overrides)
    }
}

impl TryFrom<RateCardSyncRow> for RateCardSync {
    type Error = StoreError;

    fn try_from(row: RateCardSyncRow) -> Result<Self, Self::Error> {
        let currencies = serde_json::from_value(row.currencies)
            .map_err(|e| StoreError::SerdeError("Failed to read a sync's currencies".into(), e))?;
        let overrides = serde_json::from_value(row.overrides)
            .map_err(|e| StoreError::SerdeError("Failed to read a sync's overrides".into(), e))?;
        Ok(RateCardSync {
            rate_card_id: row.rate_card_id,
            tenant_id: row.tenant_id,
            source: row.source,
            markup: row.markup,
            currencies,
            scope: row.scope.into_iter().flatten().collect(),
            overrides,
            paused: row.paused,
            follows: row.follows_rate_card_id,
            synced_at: row.synced_at,
            source_version: row.source_version,
        })
    }
}

/// The source's prices a price card was last approved at, which its sync prices it from: what
/// the source changed since is held as pending until a user approves it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardSyncApproval {
    pub rate_card_id: RateCardId,
    pub tenant_id: TenantId,
    /// In the source's own format, kept as it is.
    pub source_rates: serde_json::Value,
    pub source_version: String,
    pub approved_at: DateTime<Utc>,
    /// None when the sync took the source as it was.
    pub approved_by: Option<UserId>,
    pub pending_since: Option<DateTime<Utc>>,
    pub pending_version: Option<String>,
}

impl From<RateCardSyncApprovalRow> for RateCardSyncApproval {
    fn from(row: RateCardSyncApprovalRow) -> Self {
        Self {
            rate_card_id: row.rate_card_id,
            tenant_id: row.tenant_id,
            source_rates: row.source_rates,
            source_version: row.source_version,
            approved_at: row.approved_at,
            approved_by: row.approved_by,
            pending_since: row.pending_since,
            pending_version: row.pending_version,
        }
    }
}

/// The metadata of a `rate_card.source_changes_approved` activity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceChangesApproved {
    pub source: String,
    pub source_version: String,
    /// The rates the approval changes or adds.
    pub changes: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rate_cards::RateCardUnmatched;
    use billing_core::rate_card::Pattern;
    use common_domain::ids::{BaseId, BillableMetricId, RateCardEntryId};
    use rust_decimal_macros::dec;

    fn card(purpose: RateCardPurpose) -> RateCard {
        RateCard {
            id: RateCardId::new(),
            tenant_id: TenantId::new(),
            code: "llm".to_owned(),
            name: "LLM".to_owned(),
            metric_id: BillableMetricId::new(),
            dimensions: vec!["model".to_owned(), "token_class".to_owned()],
            denomination: RateCardDenomination::Money,
            unit_size: dec!(1000000),
            on_unmatched: RateCardUnmatched::Hold,
            purpose,
            created_at: common_clock::now(),
            archived_at: None,
        }
    }

    fn sync(card: &RateCard, overrides: Vec<SyncOverride>) -> RateCardSync {
        RateCardSync {
            rate_card_id: card.id,
            tenant_id: card.tenant_id,
            source: "llm_models".to_owned(),
            markup: dec!(1.2),
            currencies: BTreeMap::from([
                ("USD".to_owned(), SyncCurrency::fixed(dec!(1))),
                ("EUR".to_owned(), SyncCurrency::fixed(dec!(0.9))),
            ]),
            scope: vec![],
            overrides,
            paused: false,
            follows: None,
            synced_at: None,
            source_version: None,
        }
    }

    fn key(model: &str, class: &str) -> Vec<String> {
        vec![model.to_owned(), class.to_owned()]
    }

    fn source() -> Vec<SourceRate> {
        vec![
            SourceRate {
                key: key("gpt-4.1", "input"),
                rate: dec!(0.000002),
                label: None,
                from: None,
            },
            SourceRate {
                key: key("gpt-4.1", "output"),
                rate: dec!(0.000008),
                label: None,
                from: None,
            },
            SourceRate {
                key: key("gpt-4.1-mini", "input"),
                rate: dec!(0.0000004),
                label: None,
                from: None,
            },
        ]
    }

    fn rate_of(
        sets: &[RateCardRatesSet],
        model: &str,
        class: &str,
        currency: &str,
    ) -> Option<Decimal> {
        sets.iter()
            .flat_map(|set| &set.rates)
            .find(|rate| {
                rate.key == key(model, class) && rate.currency.as_deref() == Some(currency)
            })
            .map(|rate| rate.rate)
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 29).unwrap()
    }

    #[test]
    fn rates_are_the_source_per_unit_size_times_markup_in_each_currency() {
        let card = card(RateCardPurpose::Price);
        let sets = sync(&card, vec![]).plan(&card, &[], &source(), today(), today());
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].effective_from, Some(today()));
        assert_eq!(rate_of(&sets, "gpt-4.1", "input", "USD"), Some(dec!(2.4)));
        assert_eq!(rate_of(&sets, "gpt-4.1", "output", "EUR"), Some(dec!(8.64)));
        assert_eq!(sets[0].rates.len(), 6);
    }

    #[test]
    fn a_price_change_starts_tomorrow_a_cost_change_today() {
        let existing = vec![RateCardEntry {
            id: RateCardEntryId::new(),
            key: vec![Pattern::parse("gpt-4.1"), Pattern::parse("input")],
            currency: Some("USD".to_owned()),
            effective_from: today(),
            rate: Some(dec!(3)),
            label: None,
        }];
        let price = card(RateCardPurpose::Price);
        let sets = sync(&price, vec![]).plan(&price, &existing, &source(), today(), today());
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[1].effective_from, today().succ_opt());
        assert_eq!(sets[1].rates.len(), 1);
        let cost = card(RateCardPurpose::Cost);
        let sets = sync(&cost, vec![]).plan(&cost, &existing, &source(), today(), today());
        assert!(sets.iter().all(|set| set.effective_from == Some(today())));
    }

    #[test]
    fn overrides_pin_mark_up_and_follow() {
        let card = card(RateCardPurpose::Price);
        let overrides = vec![
            SyncOverride {
                key: key("gpt-4.1", "*"),
                markup: Some(dec!(2)),
                ..SyncOverride::default()
            },
            SyncOverride {
                key: key("gpt-4.1", "output"),
                markup: Some(dec!(1)),
                ..SyncOverride::default()
            },
            SyncOverride {
                key: key("gpt-4.1-mini", "input"),
                pinned: true,
                ..SyncOverride::default()
            },
            SyncOverride {
                key: key("fast", "*"),
                source_key: Some(key("gpt-4.1-mini", "*")),
                ..SyncOverride::default()
            },
        ];
        let set = sync(&card, overrides).plan(&card, &[], &source(), today(), today());
        assert_eq!(rate_of(&set, "gpt-4.1", "input", "USD"), Some(dec!(4)));
        assert_eq!(rate_of(&set, "gpt-4.1", "output", "USD"), Some(dec!(8)));
        assert_eq!(rate_of(&set, "gpt-4.1-mini", "input", "USD"), None);
        assert_eq!(rate_of(&set, "fast", "input", "USD"), Some(dec!(0.48)));
    }

    #[test]
    fn a_rate_already_in_force_is_left_out() {
        let card = card(RateCardPurpose::Price);
        let existing = vec![RateCardEntry {
            id: RateCardEntryId::new(),
            key: vec![Pattern::parse("gpt-4.1"), Pattern::parse("input")],
            currency: Some("USD".to_owned()),
            effective_from: today(),
            rate: Some(dec!(2.4)),
            label: None,
        }];
        let set = sync(&card, vec![]).plan(&card, &existing, &source(), today(), today());
        assert_eq!(rate_of(&set, "gpt-4.1", "input", "USD"), None);
        assert_eq!(rate_of(&set, "gpt-4.1", "input", "EUR"), Some(dec!(2.16)));
    }

    fn entry(class: &str, day: NaiveDate, rate: Decimal) -> RateCardEntry {
        RateCardEntry {
            id: RateCardEntryId::new(),
            key: vec![Pattern::parse("gpt-4.1"), Pattern::parse(class)],
            currency: Some("USD".to_owned()),
            effective_from: day,
            rate: Some(rate),
            label: None,
        }
    }

    fn input_from(day: NaiveDate, rate: Decimal) -> SourceRate {
        SourceRate {
            key: key("gpt-4.1", "input"),
            rate,
            label: None,
            from: Some(day),
        }
    }

    fn usd_input(sets: &[RateCardRatesSet], day: NaiveDate) -> Option<Decimal> {
        sets.iter()
            .filter(|set| set.effective_from == Some(day))
            .flat_map(|set| &set.rates)
            .find(|rate| {
                rate.key == key("gpt-4.1", "input") && rate.currency.as_deref() == Some("USD")
            })
            .map(|rate| rate.rate)
    }

    #[test]
    fn a_price_announced_ahead_is_written_from_its_day() {
        let new_year = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let mut announced = source();
        announced.push(input_from(new_year, dec!(0.000003)));
        for purpose in [RateCardPurpose::Price, RateCardPurpose::Cost] {
            let card = card(purpose);
            let existing = vec![entry("input", today(), dec!(2.4))];
            let sets = sync(&card, vec![]).plan(&card, &existing, &announced, today(), today());
            assert_eq!(usd_input(&sets, new_year), Some(dec!(3.6)), "{purpose:?}");
            assert_eq!(sets.last().unwrap().effective_from, Some(new_year));
            // Already written: nothing more.
            let written = vec![
                entry("input", today(), dec!(2.4)),
                entry("input", new_year, dec!(3.6)),
            ];
            let again = sync(&card, vec![]).plan(&card, &written, &announced, today(), today());
            assert_eq!(usd_input(&again, new_year), None);
        }
    }

    #[test]
    fn a_price_announced_for_a_day_already_passed_is_the_rate_in_force() {
        let card = card(RateCardPurpose::Cost);
        let mut announced = source();
        announced.push(input_from(today() - chrono::Days::new(3), dec!(0.000003)));
        let sets = sync(&card, vec![]).plan(&card, &[], &announced, today(), today());
        assert_eq!(sets.len(), 1);
        assert_eq!(usd_input(&sets, today()), Some(dec!(3.6)));
    }

    #[test]
    fn a_price_announced_then_withdrawn_is_withdrawn() {
        let card = card(RateCardPurpose::Price);
        let new_year = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let existing = vec![
            entry("input", today(), dec!(2.4)),
            entry("input", new_year, dec!(3.6)),
        ];
        let sets = sync(&card, vec![]).plan(&card, &existing, &source(), today(), today());
        // The rate of then is written on its day: the announced one is replaced by it.
        assert_eq!(usd_input(&sets, new_year), Some(dec!(2.4)));
    }

    #[test]
    fn a_price_announced_back_to_the_old_one_follows_a_change_before_it() {
        let card = card(RateCardPurpose::Price);
        let new_year = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let mut changed = vec![SourceRate {
            rate: dec!(0.0000025),
            ..source()[0].clone()
        }];
        changed.push(input_from(new_year, dec!(0.000002)));
        let existing = vec![entry("input", today(), dec!(2.4))];
        let sets = sync(&card, vec![]).plan(&card, &existing, &changed, today(), today());
        assert_eq!(usd_input(&sets, today().succ_opt().unwrap()), Some(dec!(3)));
        assert_eq!(usd_input(&sets, new_year), Some(dec!(2.4)));
    }

    #[test]
    fn a_key_the_source_prices_from_a_later_day_only_starts_then() {
        let card = card(RateCardPurpose::Price);
        let new_year = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let ultrafast = SourceRate {
            key: key("gpt-4.1", "ultrafast"),
            rate: dec!(0.00001),
            label: None,
            from: Some(new_year),
        };
        let sets = sync(&card, vec![]).plan(&card, &[], &[ultrafast], today(), today());
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].effective_from, Some(new_year));
        assert_eq!(
            rate_of(&sets, "gpt-4.1", "ultrafast", "USD"),
            Some(dec!(12))
        );
    }

    #[test]
    fn pinning_adds_each_key_once() {
        let card = card(RateCardPurpose::Price);
        let pinned = sync(
            &card,
            vec![SyncOverride {
                key: key("gpt-4.1", "*"),
                pinned: true,
                ..SyncOverride::default()
            }],
        );
        assert_eq!(pinned.pinning(&[key("gpt-4.1", "input")]), None);
        let overrides = pinned.pinning(&[key("o3", "input")]).unwrap();
        assert_eq!(overrides.len(), 2);
        assert!(overrides[1].pinned);
    }

    #[test]
    fn settings_check_rates_and_give_a_credit_card_its_conversion() {
        let mut credit = card(RateCardPurpose::Price);
        credit.denomination =
            RateCardDenomination::CreditUnit(common_domain::ids::CreditUnitId::new());
        let settings = RateCardSyncSettings {
            source: "llm_models".to_owned(),
            markup: dec!(1),
            currencies: BTreeMap::from([("usd".to_owned(), SyncCurrency::fixed(dec!(1)))]),
            scope: vec![],
            overrides: vec![],
            paused: false,
            follows: None,
        };
        let checked = settings.clone().checked(&credit).unwrap();
        assert_eq!(
            checked.currencies,
            BTreeMap::from([(CREDITS.to_owned(), SyncCurrency::fx())])
        );
        let money = card(RateCardPurpose::Price);
        assert!(
            settings
                .clone()
                .checked(&money)
                .unwrap()
                .currencies
                .contains_key("USD")
        );
        let fixed_zero = RateCardSyncSettings {
            currencies: BTreeMap::from([("EUR".to_owned(), SyncCurrency::fixed(dec!(0)))]),
            ..settings.clone()
        };
        assert!(fixed_zero.checked(&money).is_err());
        let fx = RateCardSyncSettings {
            currencies: BTreeMap::from([("EUR".to_owned(), SyncCurrency::fx())]),
            ..settings.clone()
        };
        assert!(fx.checked(&money).is_ok());
        let zero = RateCardSyncSettings {
            markup: dec!(0),
            ..settings
        };
        assert!(zero.checked(&money).is_err());
    }

    #[test]
    fn an_fx_rate_is_anchored_until_the_market_drifts_past_two_percent() {
        let anchored = SyncCurrency::fx().anchored(dec!(0.92));
        assert_eq!(anchored.rate, dec!(0.92));
        assert_eq!(anchored.anchored(dec!(0.935)).rate, dec!(0.92));
        assert_eq!(anchored.anchored(dec!(0.95)).rate, dec!(0.95));
        assert_eq!(
            SyncCurrency::fixed(dec!(0.9)).anchored(dec!(1.2)).rate,
            dec!(0.9)
        );
    }

    #[test]
    fn currencies_read_a_plain_rate_as_fixed() {
        let read: BTreeMap<String, SyncCurrency> = serde_json::from_value(
            serde_json::json!({"USD": "1", "EUR": {"rate": "0.9", "fx": true}}),
        )
        .unwrap();
        assert_eq!(read["USD"], SyncCurrency::fixed(dec!(1)));
        assert!(read["EUR"].follows_fx);
        let written = serde_json::to_value(&read).unwrap();
        assert_eq!(written["EUR"]["fx"], true);
    }

    #[test]
    fn a_credit_card_writes_its_rates_in_its_unit() {
        let mut credit = card(RateCardPurpose::Price);
        credit.denomination =
            RateCardDenomination::CreditUnit(common_domain::ids::CreditUnitId::new());
        let mut synced = sync(&credit, vec![]);
        synced.currencies = BTreeMap::from([(CREDITS.to_owned(), SyncCurrency::fixed(dec!(100)))]);
        let sets = synced.plan(&credit, &[], &source(), today(), today());
        let input = sets[0]
            .rates
            .iter()
            .find(|rate| rate.key == key("gpt-4.1", "input"))
            .unwrap();
        assert_eq!(input.currency, None);
        assert_eq!(input.rate, dec!(240));
    }
}
