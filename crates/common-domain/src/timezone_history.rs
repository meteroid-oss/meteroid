//! A customer's zones over time (ADR-0029, changing a timezone): the calendar its billing days
//! are counted in, across every switch.
#![allow(clippy::disallowed_methods)] // Instants and days meet here, as in `timezone`.

use crate::timezone::Timezone;
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime, Offset, TimeDelta, TimeZone, Utc};
use std::fmt;
use std::sync::Arc;

/// A zone the customer was on before, until the instant its next one began.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct EarlierTimezone {
    pub timezone: Timezone,
    pub valid_until: DateTime<Utc>,
}

/// A switch to `timezone` whose first day there is `effective_on`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimezoneSwitch {
    pub timezone: Timezone,
    pub effective_on: NaiveDate,
}

/// The zone of each instant of a customer's life: `latest` from the last switch onward, and each
/// earlier zone until its `valid_until`. Every instant has exactly one zone.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TimezoneHistory {
    latest: Timezone,
    /// `None` for a customer that never moved, so the common case holds no list.
    earlier: Option<Arc<[EarlierTimezone]>>,
}

impl From<Timezone> for TimezoneHistory {
    fn from(zone: Timezone) -> Self {
        Self {
            latest: zone,
            earlier: None,
        }
    }
}

impl TimezoneHistory {
    /// A customer that was always on UTC.
    pub const UTC: Self = Self {
        latest: Timezone::UTC,
        earlier: None,
    };

    fn with(latest: Timezone, earlier: Vec<EarlierTimezone>) -> Self {
        Self {
            latest,
            earlier: (!earlier.is_empty()).then(|| earlier.into()),
        }
    }

    /// The history as stored: `customer.timezone` and `customer.timezone_history`.
    pub fn new(
        latest: Timezone,
        earlier: Vec<EarlierTimezone>,
    ) -> Result<Self, InvalidTimezoneHistory> {
        let ordered = earlier
            .windows(2)
            .all(|pair| pair[0].valid_until < pair[1].valid_until);
        if !ordered {
            return Err(InvalidTimezoneHistory::OutOfOrder);
        }
        let zones = earlier
            .iter()
            .map(|entry| entry.timezone)
            .chain([latest])
            .collect::<Vec<_>>();
        if zones.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(InvalidTimezoneHistory::RepeatedZone);
        }
        Ok(Self::with(latest, earlier))
    }

    /// The history as read from `customer.timezone` and `customer.timezone_history`.
    pub fn stored(
        latest: Timezone,
        earlier: Option<serde_json::Value>,
    ) -> Result<Self, InvalidTimezoneHistory> {
        let earlier = match earlier {
            Some(json) => {
                serde_json::from_value(json).map_err(|_| InvalidTimezoneHistory::Unreadable)?
            }
            None => Vec::new(),
        };
        Self::new(latest, earlier)
    }

    /// `customer.timezone_history` to write: null for a customer that never moved.
    pub fn earlier_to_store(&self) -> Option<serde_json::Value> {
        self.earlier
            .as_deref()
            .map(|earlier| serde_json::to_value(earlier).expect("zones and instants serialize"))
    }

    /// The zone from the last switch onward: the upcoming one while a switch is scheduled.
    pub fn latest(&self) -> Timezone {
        self.latest
    }

    /// The earlier zones, oldest first; empty for a customer that never moved.
    pub fn earlier(&self) -> &[EarlierTimezone] {
        self.earlier.as_deref().unwrap_or_default()
    }

    pub fn zone_at(&self, at: DateTime<Utc>) -> Timezone {
        self.earlier()
            .iter()
            .find(|entry| entry.valid_until > at)
            .map_or(self.latest, |entry| entry.timezone)
    }

    /// The day `at` falls on, in the zone of that instant.
    pub fn day_of(&self, at: DateTime<Utc>) -> NaiveDate {
        self.zone_at(at).day_of(at)
    }

    /// `at` in the offset of the zone in effect at that instant: its date part is `day_of(at)`.
    pub fn local(&self, at: DateTime<Utc>) -> DateTime<FixedOffset> {
        self.zone_at(at).local(at)
    }

    /// The first instant of `day`. A day that runs across a switch starts in the zone it started
    /// in: a move west lengthens the day of the switch, a move east shortens the day before it.
    pub fn start_of(&self, day: NaiveDate) -> DateTime<Utc> {
        self.at(day, NaiveTime::MIN)
    }

    /// The first instant the customer's clocks read `local` on `day`. Where a switch jumps the
    /// clocks past it, the switch itself, as a gap in one zone is read where the clocks jump.
    pub fn at(&self, day: NaiveDate, local: NaiveTime) -> DateTime<Utc> {
        self.periods()
            .filter_map(|period| {
                let candidate = period.zone.at(day, local);
                let before_end = period.until.is_none_or(|until| candidate < until);
                before_end.then(|| period.from.map_or(candidate, |from| candidate.max(from)))
            })
            .min()
            .expect("the latest zone has no end")
    }

    /// The switch scheduled after `now`, if any.
    pub fn scheduled_switch(&self, now: DateTime<Utc>) -> Option<TimezoneSwitch> {
        let pending = self
            .earlier()
            .last()
            .filter(|entry| entry.valid_until > now)?;
        Some(TimezoneSwitch {
            timezone: self.latest,
            effective_on: self.latest.day_of(pending.valid_until),
        })
    }

    /// The history without the switch scheduled after `now`.
    pub fn without_scheduled_switch(&self, now: DateTime<Utc>) -> Self {
        match self.earlier().split_last() {
            Some((pending, before)) if pending.valid_until > now => {
                Self::with(pending.timezone, before.to_vec())
            }
            _ => self.clone(),
        }
    }

    /// The first day a switch to `to` can take effect: tomorrow in both zones, so no day already
    /// begun anywhere moves.
    pub fn earliest_switch_day(&self, now: DateTime<Utc>, to: Timezone) -> NaiveDate {
        let from = self.zone_at(now);
        from.day_of(now).max(to.day_of(now)) + TimeDelta::days(1)
    }

    /// The history with `switch` scheduled, in place of any switch already scheduled.
    pub fn schedule(
        &self,
        now: DateTime<Utc>,
        switch: TimezoneSwitch,
    ) -> Result<Self, RefusedTimezoneSwitch> {
        let base = self.without_scheduled_switch(now);
        let from = base.latest;
        if switch.timezone == from {
            return Err(RefusedTimezoneSwitch::SameZone);
        }
        let earliest = base.earliest_switch_day(now, switch.timezone);
        if switch.effective_on < earliest {
            return Err(RefusedTimezoneSwitch::TooEarly { earliest });
        }
        let starts = switch.timezone.start_of(switch.effective_on);
        if offset_at(switch.timezone, starts).abs_diff(offset_at(from, starts)) >= SECONDS_A_DAY {
            return Err(RefusedTimezoneSwitch::ADayOrMoreApart);
        }
        let mut earlier = base.earlier().to_vec();
        earlier.push(EarlierTimezone {
            timezone: from,
            valid_until: starts,
        });
        Ok(Self::with(switch.timezone, earlier))
    }

    /// `[from, until)` cut where the zone changes, in order.
    pub fn zone_spans(&self, from: DateTime<Utc>, until: DateTime<Utc>) -> Vec<ZoneSpan> {
        self.periods()
            .filter_map(|period| {
                let start = period.from.map_or(from, |start| start.max(from));
                let end = period.until.map_or(until, |end| end.min(until));
                (start < end).then_some(ZoneSpan {
                    timezone: period.zone,
                    from: start,
                    until: end,
                })
            })
            .collect()
    }

    /// `[from, until)` as metering reads it by day: runs of whole days in one zone, which it
    /// buckets at that zone's midnights, and a day running across a switch, read whole.
    pub fn day_pieces(&self, from: DateTime<Utc>, until: DateTime<Utc>) -> Vec<DayPiece> {
        let mut pieces = Vec::new();
        let mut cursor = from;
        for span in self.zone_spans(from, until) {
            if cursor >= span.until {
                continue;
            }
            let switch = span.until;
            let day = self.day_of(switch);
            let day_start = self.start_of(day);
            let crosses = switch < until && day_start < switch;
            let runs_until = if crosses {
                day_start.max(cursor)
            } else {
                switch
            };
            if cursor < runs_until {
                pieces.push(DayPiece::InZone(ZoneSpan {
                    timezone: span.timezone,
                    from: cursor,
                    until: runs_until,
                }));
            }
            cursor = runs_until;
            if crosses {
                let day_end = self.start_of(day + TimeDelta::days(1)).min(until);
                pieces.push(DayPiece::Whole {
                    day,
                    from: cursor,
                    until: day_end,
                });
                cursor = day_end;
            }
        }
        pieces
    }

    /// The first instant `self` and `other` read in different zones, the earliest a change from
    /// one to the other moves anything; `DateTime::MIN_UTC` when they differ from the start, and
    /// none when they agree on every instant.
    pub fn first_difference(&self, other: &Self) -> Option<DateTime<Utc>> {
        let mut boundaries: Vec<DateTime<Utc>> = self
            .earlier()
            .iter()
            .chain(other.earlier())
            .map(|entry| entry.valid_until)
            .collect();
        boundaries.sort();
        boundaries.dedup();
        std::iter::once(DateTime::<Utc>::MIN_UTC)
            .chain(boundaries)
            .find(|at| self.zone_at(*at) != other.zone_at(*at))
    }

    /// `at` read as `local` on one of this history's days, moved to the same local time of that
    /// day in `other`. None when `at` is no such time, or `other` reads that day's `local` at the
    /// same instant: an instant derived from a day moves, any other instant stays.
    pub fn moved_local(
        &self,
        other: &Self,
        at: DateTime<Utc>,
        local: NaiveTime,
    ) -> Option<DateTime<Utc>> {
        let day = self.day_of(at);
        if self.at(day, local) != at {
            return None;
        }
        let moved = other.at(day, local);
        (moved != at).then_some(moved)
    }

    /// `at` when it starts one of this history's days, moved to that day's start in `other`.
    pub fn moved_day_start(&self, other: &Self, at: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.moved_local(other, at, NaiveTime::MIN)
    }

    /// `at` moved to the same day and clock time in `other`, for an instant set by the customer's
    /// clock (a send slot, a grace period after a day's start). None when it does not move.
    pub fn moved_wall_clock(&self, other: &Self, at: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let local = at.with_timezone(&self.zone_at(at).zone()).time();
        self.moved_local(other, at, local)
    }

    fn periods(&self) -> impl Iterator<Item = Period> + '_ {
        let starts =
            std::iter::once(None).chain(self.earlier().iter().map(|e| Some(e.valid_until)));
        let zones = self
            .earlier()
            .iter()
            .map(|entry| (entry.timezone, Some(entry.valid_until)))
            .chain([(self.latest, None)]);
        starts
            .zip(zones)
            .map(|(from, (zone, until))| Period { zone, from, until })
    }
}

/// A customer that never moved, on UTC: every customer's zone before ADR-0029.
impl Default for TimezoneHistory {
    fn default() -> Self {
        Self::UTC
    }
}

/// `UTC until 2027-03-01T00:00:00Z, then Asia/Tokyo`.
impl fmt::Display for TimezoneHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for entry in self.earlier() {
            write!(
                f,
                "{} until {}, then ",
                entry.timezone,
                entry
                    .valid_until
                    .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
            )?;
        }
        write!(f, "{}", self.latest)
    }
}

/// A stretch of time in one zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneSpan {
    pub timezone: Timezone,
    pub from: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

/// A part of a range read by day: `InZone` days start at its zone's midnights, `Whole` is one
/// day across a switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayPiece {
    InZone(ZoneSpan),
    Whole {
        day: NaiveDate,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
    },
}

struct Period {
    zone: Timezone,
    from: Option<DateTime<Utc>>,
    until: Option<DateTime<Utc>>,
}

const SECONDS_A_DAY: u32 = 24 * 60 * 60;

fn offset_at(zone: Timezone, at: DateTime<Utc>) -> i32 {
    zone.zone()
        .offset_from_utc_datetime(&at.naive_utc())
        .fix()
        .local_minus_utc()
}

/// A stored history that breaks its rules: read as an error, never guessed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidTimezoneHistory {
    Unreadable,
    OutOfOrder,
    RepeatedZone,
}

impl fmt::Display for InvalidTimezoneHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unreadable => "the timezone history is not a list of zones and instants",
            Self::OutOfOrder => "the timezone history is not ordered by valid_until",
            Self::RepeatedZone => "the timezone history switches to the zone it is already on",
        })
    }
}

impl std::error::Error for InvalidTimezoneHistory {}

/// A switch the customer's calendar cannot take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusedTimezoneSwitch {
    /// The customer is already on this zone.
    SameZone,
    /// A day that has already begun in either zone would move.
    TooEarly { earliest: NaiveDate },
    /// The two zones are 24 hours or more apart at the switch: a day would be skipped or repeated.
    ADayOrMoreApart,
}

impl fmt::Display for RefusedTimezoneSwitch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SameZone => f.write_str("The customer is already on this timezone."),
            Self::TooEarly { earliest } => write!(
                f,
                "A timezone change can take effect on {earliest} at the earliest, once today is \
                 over in both timezones."
            ),
            Self::ADayOrMoreApart => f.write_str(
                "These timezones are a day or more apart, so a billing day would be skipped or \
                 repeated. Change in two steps through a timezone in between.",
            ),
        }
    }
}

impl std::error::Error for RefusedTimezoneSwitch {}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn zone(name: &str) -> Timezone {
        name.parse().unwrap()
    }

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn switched(from: &str, to: &str, effective_on: NaiveDate) -> TimezoneHistory {
        TimezoneHistory::from(zone(from))
            .schedule(
                zone(from).start_of(effective_on - TimeDelta::days(3)),
                TimezoneSwitch {
                    timezone: zone(to),
                    effective_on,
                },
            )
            .unwrap()
    }

    #[test]
    fn an_instant_reads_in_the_zone_in_effect_at_it() {
        let history = switched("America/New_York", "Asia/Tokyo", day(2027, 3, 1));
        let before = utc("2027-02-28T12:00:00Z");
        let after = history.start_of(day(2027, 3, 2));
        assert_eq!(
            history.local(before).to_rfc3339(),
            "2027-02-28T07:00:00-05:00"
        );
        assert_eq!(
            history.local(after).to_rfc3339(),
            "2027-03-02T00:00:00+09:00"
        );
        assert_eq!(history.local(after).date_naive(), history.day_of(after));
    }

    #[test]
    fn a_scheduled_switch_moves_the_day_starts_after_it_and_nothing_else() {
        let before = TimezoneHistory::from(zone("America/New_York"));
        let after = switched("America/New_York", "Asia/Tokyo", day(2027, 3, 1));
        assert_eq!(
            before.first_difference(&after),
            Some(utc("2027-02-28T15:00:00Z"))
        );
        assert_eq!(after.first_difference(&after), None);
        assert_eq!(
            TimezoneHistory::UTC.first_difference(&TimezoneHistory::from(zone("Asia/Tokyo"))),
            Some(DateTime::<Utc>::MIN_UTC)
        );
        // March 10 starts at 05:00 UTC in New York, at 15:00 UTC the day before in Tokyo.
        assert_eq!(
            before.moved_day_start(&after, utc("2027-03-10T05:00:00Z")),
            Some(utc("2027-03-09T15:00:00Z"))
        );
        // An instant that starts no day stays, and so does a day before the switch.
        assert_eq!(
            before.moved_day_start(&after, utc("2027-03-10T05:00:01Z")),
            None
        );
        assert_eq!(
            before.moved_day_start(&after, utc("2027-02-20T05:00:00Z")),
            None
        );
        // A send slot keeps its local hour: 9:00 in New York, then 9:00 in Tokyo.
        assert_eq!(
            before.moved_wall_clock(&after, utc("2027-03-10T14:00:00Z")),
            Some(utc("2027-03-10T00:00:00Z"))
        );
        // Cancelling the switch moves them back.
        assert_eq!(
            after.moved_day_start(&before, utc("2027-03-09T15:00:00Z")),
            Some(utc("2027-03-10T05:00:00Z"))
        );
    }

    #[test]
    fn a_move_east_starts_its_first_day_at_midnight_there_and_shortens_the_day_before() {
        let history = switched("UTC", "Asia/Tokyo", day(2027, 7, 10));
        assert_eq!(
            history.start_of(day(2027, 7, 9)),
            utc("2027-07-09T00:00:00Z")
        );
        assert_eq!(
            history.start_of(day(2027, 7, 10)),
            utc("2027-07-09T15:00:00Z")
        );
        assert_eq!(
            history.start_of(day(2027, 7, 11)),
            utc("2027-07-10T15:00:00Z")
        );
        assert_eq!(history.day_of(utc("2027-07-09T14:59:59Z")), day(2027, 7, 9));
        assert_eq!(
            history.day_of(utc("2027-07-09T15:00:00Z")),
            day(2027, 7, 10)
        );
        assert_eq!(
            history.earlier()[0].valid_until,
            utc("2027-07-09T15:00:00Z")
        );
    }

    #[test]
    fn a_move_west_lengthens_the_first_day_there() {
        let history = switched("Asia/Tokyo", "UTC", day(2027, 7, 10));
        assert_eq!(
            history.start_of(day(2027, 7, 10)),
            utc("2027-07-09T15:00:00Z")
        );
        assert_eq!(
            history.start_of(day(2027, 7, 11)),
            utc("2027-07-11T00:00:00Z")
        );
        assert_eq!(
            history.day_of(utc("2027-07-09T23:59:59Z")),
            day(2027, 7, 10)
        );
        assert_eq!(
            history.day_of(utc("2027-07-10T00:00:00Z")),
            day(2027, 7, 10)
        );
        assert_eq!(
            history.day_of(utc("2027-07-10T23:59:59Z")),
            day(2027, 7, 10)
        );
    }

    #[test]
    fn earlier_days_keep_their_midnight_across_several_moves() {
        let first = switched("UTC", "Europe/Istanbul", day(2027, 3, 1));
        let history = first
            .schedule(
                utc("2027-06-01T00:00:00Z"),
                TimezoneSwitch {
                    timezone: zone("America/New_York"),
                    effective_on: day(2027, 7, 10),
                },
            )
            .unwrap();
        assert_eq!(
            history.start_of(day(2027, 2, 1)),
            utc("2027-02-01T00:00:00Z")
        );
        assert_eq!(
            history.start_of(day(2027, 5, 1)),
            utc("2027-04-30T21:00:00Z")
        );
        assert_eq!(
            history.start_of(day(2027, 8, 1)),
            utc("2027-08-01T04:00:00Z")
        );
        assert_eq!(history.zone_at(utc("2027-01-01T00:00:00Z")), zone("UTC"));
        assert_eq!(history.latest(), zone("America/New_York"));
    }

    #[test]
    fn a_local_time_the_switch_jumps_past_is_read_at_the_switch() {
        let history = switched("UTC", "Asia/Tokyo", day(2027, 7, 10));
        // UTC 20:00 on Jul 9 is after the switch, Tokyo 20:00 on Jul 9 before it.
        let eight_pm = NaiveTime::from_hms_opt(20, 0, 0).unwrap();
        assert_eq!(
            history.at(day(2027, 7, 9), eight_pm),
            utc("2027-07-09T15:00:00Z")
        );
    }

    #[test]
    fn a_switch_takes_effect_tomorrow_in_both_zones_at_the_earliest() {
        // 22:00 UTC on Jul 1 is already Jul 2 in Tokyo.
        let now = utc("2027-07-01T22:00:00Z");
        let history = TimezoneHistory::UTC;
        assert_eq!(
            history.earliest_switch_day(now, zone("Asia/Tokyo")),
            day(2027, 7, 3)
        );
        let switch = |effective_on| TimezoneSwitch {
            timezone: zone("Asia/Tokyo"),
            effective_on,
        };
        assert_eq!(
            history.schedule(now, switch(day(2027, 7, 2))),
            Err(RefusedTimezoneSwitch::TooEarly {
                earliest: day(2027, 7, 3)
            })
        );
        assert!(history.schedule(now, switch(day(2027, 7, 3))).is_ok());
    }

    #[test]
    fn zones_a_day_or_more_apart_are_refused() {
        let history = TimezoneHistory::from(zone("Pacific/Kiritimati"));
        let refused = history.schedule(
            utc("2027-07-01T00:00:00Z"),
            TimezoneSwitch {
                timezone: zone("Pacific/Pago_Pago"),
                effective_on: day(2027, 7, 10),
            },
        );
        assert_eq!(refused, Err(RefusedTimezoneSwitch::ADayOrMoreApart));
    }

    #[test]
    fn a_scheduled_switch_is_replaced_or_cancelled_and_a_past_one_stays() {
        let now = utc("2027-07-01T00:00:00Z");
        let history = switched("UTC", "Asia/Tokyo", day(2027, 7, 10));
        assert_eq!(
            history.scheduled_switch(now),
            Some(TimezoneSwitch {
                timezone: zone("Asia/Tokyo"),
                effective_on: day(2027, 7, 10)
            })
        );
        let replaced = history
            .schedule(
                now,
                TimezoneSwitch {
                    timezone: zone("Europe/Paris"),
                    effective_on: day(2027, 7, 20),
                },
            )
            .unwrap();
        assert_eq!(replaced.earlier().len(), 1);
        assert_eq!(replaced.latest(), zone("Europe/Paris"));
        assert_eq!(history.without_scheduled_switch(now), TimezoneHistory::UTC);
        let later = utc("2027-08-01T00:00:00Z");
        assert_eq!(history.scheduled_switch(later), None);
        assert_eq!(history.without_scheduled_switch(later), history);
        assert_eq!(
            history.schedule(
                now,
                TimezoneSwitch {
                    timezone: Timezone::UTC,
                    effective_on: day(2027, 7, 20)
                }
            ),
            Err(RefusedTimezoneSwitch::SameZone)
        );
    }

    #[test]
    fn a_stored_history_out_of_order_or_repeating_a_zone_is_refused() {
        let entry = |name: &str, at: &str| EarlierTimezone {
            timezone: zone(name),
            valid_until: utc(at),
        };
        assert_eq!(
            TimezoneHistory::new(
                zone("UTC"),
                vec![
                    entry("Asia/Tokyo", "2027-07-01T00:00:00Z"),
                    entry("Europe/Paris", "2027-03-01T00:00:00Z")
                ]
            ),
            Err(InvalidTimezoneHistory::OutOfOrder)
        );
        assert_eq!(
            TimezoneHistory::new(zone("UTC"), vec![entry("UTC", "2027-07-01T00:00:00Z")]),
            Err(InvalidTimezoneHistory::RepeatedZone)
        );
        let json = serde_json::to_string(&entry("Asia/Tokyo", "2027-07-01T00:00:00Z")).unwrap();
        assert_eq!(
            json,
            r#"{"timezone":"Asia/Tokyo","valid_until":"2027-07-01T00:00:00Z"}"#
        );
    }

    #[test]
    fn a_range_is_read_by_day_in_each_zone_and_a_day_across_a_move_west_whole() {
        let west = switched("Asia/Tokyo", "UTC", day(2027, 7, 10));
        let pieces = west.day_pieces(utc("2027-07-08T15:00:00Z"), utc("2027-07-12T00:00:00Z"));
        assert_eq!(
            pieces,
            vec![
                DayPiece::InZone(ZoneSpan {
                    timezone: zone("Asia/Tokyo"),
                    from: utc("2027-07-08T15:00:00Z"),
                    until: utc("2027-07-09T15:00:00Z"),
                }),
                DayPiece::Whole {
                    day: day(2027, 7, 10),
                    from: utc("2027-07-09T15:00:00Z"),
                    until: utc("2027-07-11T00:00:00Z"),
                },
                DayPiece::InZone(ZoneSpan {
                    timezone: zone("UTC"),
                    from: utc("2027-07-11T00:00:00Z"),
                    until: utc("2027-07-12T00:00:00Z"),
                }),
            ]
        );
        let east = switched("UTC", "Asia/Tokyo", day(2027, 7, 10));
        let pieces = east.day_pieces(utc("2027-07-08T00:00:00Z"), utc("2027-07-11T15:00:00Z"));
        assert_eq!(
            pieces,
            vec![
                DayPiece::InZone(ZoneSpan {
                    timezone: zone("UTC"),
                    from: utc("2027-07-08T00:00:00Z"),
                    until: utc("2027-07-09T15:00:00Z"),
                }),
                DayPiece::InZone(ZoneSpan {
                    timezone: zone("Asia/Tokyo"),
                    from: utc("2027-07-09T15:00:00Z"),
                    until: utc("2027-07-11T15:00:00Z"),
                }),
            ]
        );
        let never_moved = TimezoneHistory::UTC;
        assert_eq!(
            never_moved
                .day_pieces(utc("2027-07-08T00:00:00Z"), utc("2027-07-09T00:00:00Z"))
                .len(),
            1
        );
    }

    /// Across moves between a spread of zones, on either side of their offset changes: days
    /// around the switch follow each other, each starts on itself, and the second before it is
    /// on the day before.
    #[test]
    fn every_day_around_a_switch_starts_on_itself() {
        let zones = chrono_tz::TZ_VARIANTS
            .iter()
            .step_by(11)
            .filter_map(|tz| tz.name().parse::<Timezone>().ok())
            .collect::<Vec<_>>();
        let mut checked = 0;
        for effective_on in [day(2027, 3, 28), day(2027, 7, 10), day(2027, 10, 31)] {
            let now = Timezone::UTC.start_of(effective_on - TimeDelta::days(5));
            for from in &zones {
                for to in &zones {
                    let Ok(history) = TimezoneHistory::from(*from).schedule(
                        now,
                        TimezoneSwitch {
                            timezone: *to,
                            effective_on,
                        },
                    ) else {
                        continue;
                    };
                    checked += 1;
                    let mut previous = None;
                    for offset in -3..=3 {
                        let d = effective_on + TimeDelta::days(offset);
                        let start = history.start_of(d);
                        assert_eq!(history.day_of(start), d, "{from} -> {to}: {d}");
                        assert!(
                            history.day_of(start - TimeDelta::seconds(1)) < d,
                            "{from} -> {to}: the second before {d} is on it"
                        );
                        if let Some(previous) = previous {
                            assert!(previous < start, "{from} -> {to}: {d} out of order");
                        }
                        previous = Some(start);
                    }
                }
            }
        }
        assert!(checked > 5_000, "{checked} switches checked");
    }
}
