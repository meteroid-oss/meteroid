//! A customer's billing calendar (ADR-0029): the one place a billing day meets an instant.
#![allow(clippy::disallowed_methods)] // The conversions every other billing path goes through.

use chrono::{
    DateTime, FixedOffset, LocalResult, NaiveDate, NaiveTime, Offset, TimeDelta, TimeZone, Utc,
};
use chrono_tz::Tz;
use std::fmt;
use std::str::FromStr;

/// The calendar a customer's billing days are counted in: days start at midnight in its zone.
/// Stored as its IANA name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "diesel",
    derive(diesel::expression::AsExpression, diesel::deserialize::FromSqlRow)
)]
#[cfg_attr(feature = "diesel", diesel(sql_type = diesel::sql_types::Text))]
pub struct Timezone(Tz);

impl Timezone {
    /// Days starting at UTC midnight: every customer's calendar before ADR-0029, and the one
    /// reports and tenant-wide dates are counted in.
    pub const UTC: Self = Self(chrono_tz::UTC);

    pub fn new(zone: Tz) -> Self {
        Self(zone)
    }

    /// Every zone a calendar can be stored as: the timezone database this build carries, less
    /// its legacy names, its fixed offsets and the other names of UTC.
    pub fn all() -> impl Iterator<Item = Self> {
        chrono_tz::TZ_VARIANTS
            .into_iter()
            .filter(|zone| zone.name().parse::<Self>() == Ok(Self(*zone)))
            .map(Self)
    }

    pub fn zone(self) -> Tz {
        self.0
    }

    /// The IANA name, as stored on the customer.
    pub fn name(self) -> &'static str {
        self.0.name()
    }

    /// The day `at` falls on; at the ends of time, where the zone's day is past the calendar's
    /// range, the calendar's first or last day.
    pub fn day_of(self, at: DateTime<Utc>) -> NaiveDate {
        let offset = self.0.offset_from_utc_datetime(&at.naive_utc()).fix();
        at.naive_utc().checked_add_offset(offset).map_or_else(
            || {
                if at < DateTime::<Utc>::UNIX_EPOCH {
                    NaiveDate::MIN
                } else {
                    NaiveDate::MAX
                }
            },
            |local| local.date(),
        )
    }

    /// `at` as the zone's clocks read it, with their UTC offset at that instant: its date part is
    /// the day `at` falls on.
    pub fn local(self, at: DateTime<Utc>) -> DateTime<FixedOffset> {
        at.with_timezone(&self.0.offset_from_utc_datetime(&at.naive_utc()).fix())
    }

    /// The first instant of `day`: its local midnight, the first of the two where clocks go back
    /// over midnight, and the end of the gap where they jump past it. A day the zone skipped
    /// whole starts where the next one does.
    pub fn start_of(self, day: NaiveDate) -> DateTime<Utc> {
        self.at(day, NaiveTime::MIN)
    }

    /// The instant the clocks read `local` on `day`: the first of the two where clocks go back
    /// over it, and the end of the gap where they jump past it.
    pub fn at(self, day: NaiveDate, local: NaiveTime) -> DateTime<Utc> {
        let local = day.and_time(local);
        match self.0.from_local_datetime(&local) {
            LocalResult::Single(at) | LocalResult::Ambiguous(at, _) => at.with_timezone(&Utc),
            LocalResult::None => self.first_instant_past(local),
        }
    }

    /// The first instant whose local time is at or after `local`, which falls in a gap: the
    /// instant the clocks jump. Found to the second between two instants a day either side,
    /// further from `local` than any offset.
    fn first_instant_past(self, local: chrono::NaiveDateTime) -> DateTime<Utc> {
        let instant = |second: i64| DateTime::from_timestamp(second, 0).expect("in range");
        let reaches = |second: i64| instant(second).with_timezone(&self.0).naive_local() >= local;
        let mut before = (local - TimeDelta::days(1)).and_utc().timestamp();
        let mut after = (local + TimeDelta::days(1)).and_utc().timestamp();
        while after - before > 1 {
            let middle = before + (after - before) / 2;
            if reaches(middle) {
                after = middle;
            } else {
                before = middle;
            }
        }
        instant(after)
    }
}

/// Days and instants in UTC, said out loud: what tests and UTC reports mean where the plain
/// chrono call is banned for hiding its calendar. Each returns what the call it names does.
pub trait UtcDayOf {
    /// The UTC day of an instant.
    fn utc_day(self) -> NaiveDate;
}

impl UtcDayOf for DateTime<Utc> {
    fn utc_day(self) -> NaiveDate {
        self.date_naive()
    }
}

impl UtcDayOf for chrono::NaiveDateTime {
    fn utc_day(self) -> NaiveDate {
        self.date()
    }
}

/// The moments of a UTC day, as naive UTC date-times.
pub trait UtcDay {
    fn utc_and_time(self, time: NaiveTime) -> chrono::NaiveDateTime;
    fn utc_and_hms_opt(self, hour: u32, min: u32, sec: u32) -> Option<chrono::NaiveDateTime>;
    fn utc_and_hms_milli_opt(
        self,
        hour: u32,
        min: u32,
        sec: u32,
        milli: u32,
    ) -> Option<chrono::NaiveDateTime>;
}

impl UtcDay for NaiveDate {
    fn utc_and_time(self, time: NaiveTime) -> chrono::NaiveDateTime {
        self.and_time(time)
    }
    fn utc_and_hms_opt(self, hour: u32, min: u32, sec: u32) -> Option<chrono::NaiveDateTime> {
        self.and_hms_opt(hour, min, sec)
    }
    fn utc_and_hms_milli_opt(
        self,
        hour: u32,
        min: u32,
        sec: u32,
        milli: u32,
    ) -> Option<chrono::NaiveDateTime> {
        self.and_hms_milli_opt(hour, min, sec, milli)
    }
}

impl Default for Timezone {
    fn default() -> Self {
        Self::UTC
    }
}

impl fmt::Display for Timezone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A name refused as a timezone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InvalidTimezone {
    /// Not a timezone the IANA database names.
    Unknown(String),
    /// A fixed offset from UTC (`Etc/GMT+3`, `+03:00`): it never follows a place's daylight
    /// saving, and the `Etc/GMT` signs are the reverse of what they read as (`Etc/GMT+3` is
    /// UTC−3).
    FixedOffset(String),
}

impl fmt::Display for InvalidTimezone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => write!(
                f,
                "`{name}` is not a timezone. Pick a city's timezone, like Europe/Istanbul."
            ),
            Self::FixedOffset(name) => write!(
                f,
                "`{name}` is a fixed offset. Pick a city's timezone, like Europe/Istanbul: fixed \
                 offsets don't follow daylight saving."
            ),
        }
    }
}

impl std::error::Error for InvalidTimezone {}

/// Names of UTC itself, all stored as `UTC`.
const UTC_NAMES: &[&str] = &[
    "Etc/GMT",
    "Etc/GMT+0",
    "Etc/GMT-0",
    "Etc/GMT0",
    "Etc/Greenwich",
    "Etc/UCT",
    "Etc/Universal",
    "Etc/UTC",
    "Etc/Zulu",
    "GMT",
    "GMT+0",
    "GMT-0",
    "GMT0",
    "Greenwich",
    "UCT",
    "Universal",
    "UTC",
    "Zulu",
];

/// Every `Etc/` zone left once UTC's names are taken out is `Etc/GMT±N`; an offset written out
/// (`+03:00`, `GMT+3`, `UTC-05:00`) is refused the same way, rather than as unknown.
fn is_fixed_offset(name: &str) -> bool {
    if name.starts_with("Etc/") {
        return true;
    }
    let offset = ["GMT", "UTC", "UT"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .unwrap_or(name);
    let mut chars = offset.chars();
    matches!(chars.next(), Some('+' | '-' | '\u{2212}'))
        && chars.next().is_some_and(|c| c.is_ascii_digit())
}

/// Old names the IANA database keeps only as legacy links, which timezone data shipped without
/// them (Debian's `tzdata` without `tzdata-legacy`, so our Postgres) does not know. Accepted, and
/// stored as the zone they link to, so SQL reads every stored name. Other links (`Europe/Oslo`)
/// are kept as given, and UTC's names are stored as `UTC`.
const LEGACY_LINKS: &[(&str, &str)] = &[
    ("Africa/Asmera", "Africa/Nairobi"),
    (
        "America/Argentina/ComodRivadavia",
        "America/Argentina/Catamarca",
    ),
    ("America/Buenos_Aires", "America/Argentina/Buenos_Aires"),
    ("America/Catamarca", "America/Argentina/Catamarca"),
    ("America/Cordoba", "America/Argentina/Cordoba"),
    ("America/Fort_Wayne", "America/Indiana/Indianapolis"),
    ("America/Godthab", "America/Nuuk"),
    ("America/Indianapolis", "America/Indiana/Indianapolis"),
    ("America/Jujuy", "America/Argentina/Jujuy"),
    ("America/Knox_IN", "America/Indiana/Knox"),
    ("America/Louisville", "America/Kentucky/Louisville"),
    ("America/Mendoza", "America/Argentina/Mendoza"),
    ("America/Rosario", "America/Argentina/Cordoba"),
    ("Antarctica/South_Pole", "Pacific/Auckland"),
    ("Asia/Ashkhabad", "Asia/Ashgabat"),
    ("Asia/Calcutta", "Asia/Kolkata"),
    ("Asia/Choibalsan", "Asia/Ulaanbaatar"),
    ("Asia/Chungking", "Asia/Shanghai"),
    ("Asia/Dacca", "Asia/Dhaka"),
    ("Asia/Katmandu", "Asia/Kathmandu"),
    ("Asia/Macao", "Asia/Macau"),
    ("Asia/Rangoon", "Asia/Yangon"),
    ("Asia/Saigon", "Asia/Ho_Chi_Minh"),
    ("Asia/Thimbu", "Asia/Thimphu"),
    ("Asia/Ujung_Pandang", "Asia/Makassar"),
    ("Asia/Ulan_Bator", "Asia/Ulaanbaatar"),
    ("Atlantic/Faeroe", "Atlantic/Faroe"),
    ("Australia/ACT", "Australia/Sydney"),
    ("Australia/LHI", "Australia/Lord_Howe"),
    ("Australia/North", "Australia/Darwin"),
    ("Australia/NSW", "Australia/Sydney"),
    ("Australia/Queensland", "Australia/Brisbane"),
    ("Australia/South", "Australia/Adelaide"),
    ("Australia/Tasmania", "Australia/Hobart"),
    ("Australia/Victoria", "Australia/Melbourne"),
    ("Australia/West", "Australia/Perth"),
    ("Brazil/Acre", "America/Rio_Branco"),
    ("Brazil/DeNoronha", "America/Noronha"),
    ("Brazil/East", "America/Sao_Paulo"),
    ("Brazil/West", "America/Manaus"),
    ("Canada/Atlantic", "America/Halifax"),
    ("Canada/Central", "America/Winnipeg"),
    ("Canada/Eastern", "America/Toronto"),
    ("Canada/Mountain", "America/Edmonton"),
    ("Canada/Newfoundland", "America/St_Johns"),
    ("Canada/Pacific", "America/Vancouver"),
    ("Canada/Saskatchewan", "America/Regina"),
    ("Canada/Yukon", "America/Whitehorse"),
    ("CET", "Europe/Brussels"),
    ("Chile/Continental", "America/Santiago"),
    ("Chile/EasterIsland", "Pacific/Easter"),
    ("CST6CDT", "America/Chicago"),
    ("Cuba", "America/Havana"),
    ("EET", "Europe/Athens"),
    ("Egypt", "Africa/Cairo"),
    ("Eire", "Europe/Dublin"),
    ("EST", "America/Panama"),
    ("EST5EDT", "America/New_York"),
    ("Europe/Kiev", "Europe/Kyiv"),
    ("Europe/Uzhgorod", "Europe/Kyiv"),
    ("Europe/Zaporozhye", "Europe/Kyiv"),
    ("GB", "Europe/London"),
    ("GB-Eire", "Europe/London"),
    ("Hongkong", "Asia/Hong_Kong"),
    ("HST", "Pacific/Honolulu"),
    ("Iceland", "Africa/Abidjan"),
    ("Iran", "Asia/Tehran"),
    ("Israel", "Asia/Jerusalem"),
    ("Jamaica", "America/Jamaica"),
    ("Japan", "Asia/Tokyo"),
    ("Kwajalein", "Pacific/Kwajalein"),
    ("Libya", "Africa/Tripoli"),
    ("MET", "Europe/Brussels"),
    ("Mexico/BajaNorte", "America/Tijuana"),
    ("Mexico/BajaSur", "America/Mazatlan"),
    ("Mexico/General", "America/Mexico_City"),
    ("MST", "America/Phoenix"),
    ("MST7MDT", "America/Denver"),
    ("Navajo", "America/Denver"),
    ("NZ", "Pacific/Auckland"),
    ("NZ-CHAT", "Pacific/Chatham"),
    ("Pacific/Enderbury", "Pacific/Kanton"),
    ("Pacific/Ponape", "Pacific/Guadalcanal"),
    ("Pacific/Truk", "Pacific/Port_Moresby"),
    ("Poland", "Europe/Warsaw"),
    ("Portugal", "Europe/Lisbon"),
    ("PRC", "Asia/Shanghai"),
    ("PST8PDT", "America/Los_Angeles"),
    ("ROC", "Asia/Taipei"),
    ("ROK", "Asia/Seoul"),
    ("Singapore", "Asia/Singapore"),
    ("Turkey", "Europe/Istanbul"),
    ("US/Alaska", "America/Anchorage"),
    ("US/Aleutian", "America/Adak"),
    ("US/Arizona", "America/Phoenix"),
    ("US/Central", "America/Chicago"),
    ("US/East-Indiana", "America/Indiana/Indianapolis"),
    ("US/Eastern", "America/New_York"),
    ("US/Hawaii", "Pacific/Honolulu"),
    ("US/Indiana-Starke", "America/Indiana/Knox"),
    ("US/Michigan", "America/Detroit"),
    ("US/Mountain", "America/Denver"),
    ("US/Pacific", "America/Los_Angeles"),
    ("US/Samoa", "Pacific/Pago_Pago"),
    ("W-SU", "Europe/Moscow"),
    ("WET", "Europe/Lisbon"),
];

/// The canonical spelling of `name` among the zone names and legacy links, case ignored; a name
/// spelled so already, as every stored one is, is found without a scan.
fn canonical(name: &str) -> &str {
    let exact = name.parse::<Tz>().is_ok()
        || UTC_NAMES.contains(&name)
        || LEGACY_LINKS.iter().any(|(legacy, _)| *legacy == name);
    if exact {
        return name;
    }
    UTC_NAMES
        .iter()
        .copied()
        .chain(LEGACY_LINKS.iter().map(|(legacy, _)| *legacy))
        .chain(chrono_tz::TZ_VARIANTS.iter().map(|zone| zone.name()))
        .find(|known| known.eq_ignore_ascii_case(name))
        .unwrap_or(name)
}

/// Real places only: a fixed offset is refused, and every name of UTC reads as `UTC`. A name is
/// read trimmed and whatever its case, and kept in its canonical spelling.
impl FromStr for Timezone {
    type Err = InvalidTimezone;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let given = name.trim();
        let name = canonical(given);
        if UTC_NAMES.contains(&name) {
            return Ok(Self::UTC);
        }
        if is_fixed_offset(name) {
            return Err(InvalidTimezone::FixedOffset(given.to_owned()));
        }
        let zone = LEGACY_LINKS
            .iter()
            .find(|(legacy, _)| *legacy == name)
            .map_or(name, |(_, zone)| zone);
        zone.parse::<Tz>()
            .map(Self)
            .map_err(|_| InvalidTimezone::Unknown(given.to_owned()))
    }
}

impl serde::Serialize for Timezone {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> serde::Deserialize<'de> for Timezone {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        name.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "diesel")]
impl<B: diesel::backend::Backend> diesel::serialize::ToSql<diesel::sql_types::Text, B> for Timezone
where
    str: diesel::serialize::ToSql<diesel::sql_types::Text, B>,
{
    fn to_sql<'b>(
        &'b self,
        out: &mut diesel::serialize::Output<'b, '_, B>,
    ) -> diesel::serialize::Result {
        <str as diesel::serialize::ToSql<diesel::sql_types::Text, B>>::to_sql(self.name(), out)
    }
}

/// An unknown name fails the read: billing a customer on a calendar it does not have is never
/// right, so there is no fallback to UTC.
#[cfg(feature = "diesel")]
impl<B: diesel::backend::Backend> diesel::deserialize::FromSql<diesel::sql_types::Text, B>
    for Timezone
where
    String: diesel::deserialize::FromSql<diesel::sql_types::Text, B>,
{
    fn from_sql(bytes: B::RawValue<'_>) -> diesel::deserialize::Result<Self> {
        let name =
            <String as diesel::deserialize::FromSql<diesel::sql_types::Text, B>>::from_sql(bytes)?;
        Ok(name.parse()?)
    }
}

#[cfg(feature = "utoipa")]
impl utoipa::PartialSchema for Timezone {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::Schema> {
        utoipa::openapi::schema::Object::builder()
            .schema_type(utoipa::openapi::schema::SchemaType::Type(
                utoipa::openapi::Type::String,
            ))
            .description(Some(
                "An IANA timezone name. The customer's billing days start at midnight there.",
            ))
            .examples(["UTC", "Europe/Istanbul", "America/New_York"])
            .into()
    }
}

#[cfg(feature = "utoipa")]
impl utoipa::ToSchema for Timezone {}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn calendar(name: &str) -> Timezone {
        name.parse().unwrap()
    }

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn an_instant_reads_in_the_offset_of_its_own_season() {
        let paris = calendar("Europe/Paris");
        assert_eq!(
            paris.local(utc("2027-01-14T23:30:00Z")).to_rfc3339(),
            "2027-01-15T00:30:00+01:00"
        );
        assert_eq!(
            paris.local(utc("2027-07-14T22:30:00Z")).to_rfc3339(),
            "2027-07-15T00:30:00+02:00"
        );
        let new_york = calendar("America/New_York");
        let at = utc("2027-03-10T02:00:00Z");
        assert_eq!(new_york.local(at).date_naive(), new_york.day_of(at));
        assert_eq!(new_york.local(at).to_utc(), at);
    }

    #[test]
    fn a_payment_at_half_past_midnight_in_istanbul_is_on_its_local_day() {
        let istanbul = calendar("Europe/Istanbul");
        let paid = utc("2027-06-01T21:30:00Z");
        assert_eq!(Timezone::UTC.day_of(paid), day(2027, 6, 1));
        assert_eq!(istanbul.day_of(paid), day(2027, 6, 2));
        assert_eq!(
            istanbul.start_of(day(2027, 7, 2)),
            utc("2027-07-01T21:00:00Z")
        );
    }

    #[test]
    fn a_local_time_in_a_gap_is_read_when_the_clocks_jump_and_a_doubled_one_at_its_first() {
        let time = |h: u32, m: u32| NaiveTime::from_hms_opt(h, m, 0).unwrap();
        let new_york = calendar("America/New_York");
        assert_eq!(
            new_york.at(day(2026, 12, 10), time(9, 0)),
            utc("2026-12-10T14:00:00Z")
        );
        // Mar 8, 2026: 02:00 jumps to 03:00, so 02:30 is first read at 03:00 EDT.
        assert_eq!(
            new_york.at(day(2026, 3, 8), time(2, 30)),
            utc("2026-03-08T07:00:00Z")
        );
        // Nov 1, 2026: 01:30 comes twice, first in EDT.
        assert_eq!(
            new_york.at(day(2026, 11, 1), time(1, 30)),
            utc("2026-11-01T05:30:00Z")
        );
        assert_eq!(
            new_york.at(day(2026, 3, 8), time(9, 0)),
            utc("2026-03-08T13:00:00Z")
        );
    }

    #[test]
    fn a_day_starts_after_the_gap_where_clocks_jump_past_midnight() {
        // Santiago jumped from 00:00 to 01:00 on 2022-09-11.
        let santiago = calendar("America/Santiago");
        let start = santiago.start_of(day(2022, 9, 11));
        assert_eq!(start, utc("2022-09-11T04:00:00Z"));
        assert_eq!(santiago.day_of(start), day(2022, 9, 11));
        assert_eq!(
            santiago.day_of(start - TimeDelta::seconds(1)),
            day(2022, 9, 10)
        );
    }

    #[test]
    fn a_day_whose_midnight_comes_twice_starts_at_the_first() {
        // Havana went back from 01:00 to 00:00 on 2022-11-06: midnight came twice.
        let havana = calendar("America/Havana");
        let start = havana.start_of(day(2022, 11, 6));
        assert_eq!(start, utc("2022-11-06T04:00:00Z"));
        assert_eq!(
            havana.day_of(start - TimeDelta::seconds(1)),
            day(2022, 11, 5)
        );
    }

    #[test]
    fn a_skipped_day_starts_where_the_next_one_does() {
        // Samoa skipped 2011-12-30 whole.
        let apia = calendar("Pacific/Apia");
        assert_eq!(
            apia.start_of(day(2011, 12, 30)),
            apia.start_of(day(2011, 12, 31))
        );
        assert_eq!(
            apia.day_of(apia.start_of(day(2011, 12, 30))),
            day(2011, 12, 31)
        );
    }

    #[test]
    fn utc_days_start_at_utc_midnight() {
        assert_eq!(
            Timezone::UTC.start_of(day(2026, 3, 1)),
            utc("2026-03-01T00:00:00Z")
        );
        assert_eq!(Timezone::default(), Timezone::UTC);
    }

    #[test]
    fn a_name_round_trips_and_an_unknown_one_is_refused() {
        assert_eq!(calendar("Asia/Kathmandu").to_string(), "Asia/Kathmandu");
        assert_eq!(
            "Mars/Olympus".parse::<Timezone>(),
            Err(InvalidTimezone::Unknown("Mars/Olympus".into()))
        );
        let json = serde_json::to_string(&calendar("America/St_Johns")).unwrap();
        assert_eq!(json, "\"America/St_Johns\"");
        assert_eq!(
            serde_json::from_str::<Timezone>(&json).unwrap(),
            calendar("America/St_Johns")
        );
    }

    #[test]
    fn the_ends_of_time_fall_on_the_calendars_ends() {
        let west = calendar("America/New_York");
        let east = calendar("Pacific/Kiritimati");
        assert_eq!(west.day_of(DateTime::<Utc>::MIN_UTC), NaiveDate::MIN);
        assert_eq!(east.day_of(DateTime::<Utc>::MAX_UTC), NaiveDate::MAX);
        assert_eq!(east.day_of(DateTime::<Utc>::MIN_UTC), NaiveDate::MIN);
    }

    #[test]
    fn a_name_is_read_trimmed_whatever_its_case() {
        assert_eq!(calendar(" europe/paris "), calendar("Europe/Paris"));
        assert_eq!(calendar("AMERICA/ST_JOHNS").to_string(), "America/St_Johns");
        assert_eq!(calendar("zulu"), Timezone::UTC);
        assert_eq!(
            "etc/gmt+3".parse::<Timezone>(),
            Err(InvalidTimezone::FixedOffset("etc/gmt+3".into()))
        );
    }

    #[test]
    fn a_fixed_offset_is_refused_whatever_its_spelling() {
        for name in [
            "Etc/GMT+3",
            "Etc/GMT-14",
            "GMT+3",
            "UTC+03:00",
            "UTC-5",
            "+03:00",
            "-0500",
        ] {
            assert_eq!(
                name.parse::<Timezone>(),
                Err(InvalidTimezone::FixedOffset(name.into())),
                "{name}"
            );
        }
        let message = "Etc/GMT+3".parse::<Timezone>().unwrap_err().to_string();
        assert!(message.contains("Europe/Istanbul"), "{message}");
    }

    #[test]
    fn every_name_of_utc_is_stored_as_utc() {
        for name in UTC_NAMES {
            assert_eq!(calendar(name).name(), "UTC", "{name}");
        }
        for name in ["Etc/UTC", "Zulu", "Etc/GMT-0", "Greenwich"] {
            assert_eq!(calendar(name), Timezone::UTC);
        }
    }

    #[test]
    fn every_stored_zone_is_a_place_or_utc() {
        for calendar in Timezone::all() {
            let name = calendar.name();
            assert!(!name.starts_with("Etc/"), "{name}");
            assert_eq!(name.parse::<Timezone>(), Ok(calendar));
        }
        assert!(Timezone::all().any(|calendar| calendar == Timezone::UTC));
    }

    #[test]
    fn a_legacy_name_is_stored_as_the_zone_it_links_to_with_the_same_clock() {
        assert_eq!(calendar("US/Eastern"), calendar("America/New_York"));
        assert_eq!(calendar("US/Eastern").name(), "America/New_York");
        assert_eq!(calendar("UTC").name(), "UTC");
        assert_eq!(calendar("Europe/Oslo").name(), "Europe/Oslo");
        for (legacy, zone) in LEGACY_LINKS {
            let legacy_zone: Tz = legacy.parse().expect("a name this build knows");
            let target = calendar(zone);
            assert_eq!(target.name(), *zone, "{legacy} links to a legacy name");
            let mut d = day(1970, 1, 1);
            while d < day(2040, 1, 1) {
                assert_eq!(
                    Timezone::new(legacy_zone).start_of(d),
                    target.start_of(d),
                    "{legacy} and {zone} start {d} apart"
                );
                d += TimeDelta::days(29);
            }
        }
    }

    /// In every zone, around every change of offset from 1970 to 2040: a day starts on itself (or
    /// on the next, for a skipped day), the instant before it is on an earlier day, and days start
    /// in order.
    #[test]
    fn every_zone_starts_every_day_on_that_day() {
        for zone in chrono_tz::TZ_VARIANTS {
            let calendar = Timezone::new(zone);
            let mut previous: Option<DateTime<Utc>> = None;
            let mut d = day(1970, 1, 1);
            let mut offset = offset_at(zone, d);
            while d < day(2040, 1, 1) {
                let next = d.succ_opt().unwrap();
                let next_offset = offset_at(zone, next);
                // Only days next to a change of offset can go wrong; the rest are checked by the
                // ordering of their neighbours.
                if offset != next_offset || previous.is_none() {
                    for around in [d.pred_opt().unwrap(), d, next] {
                        check_day(calendar, around);
                    }
                }
                let start = calendar.start_of(d);
                if let Some(previous) = previous {
                    assert!(
                        previous <= start,
                        "{zone}: {d} starts before the day before it"
                    );
                }
                previous = Some(start);
                offset = next_offset;
                d = next;
            }
        }
    }

    fn offset_at(zone: Tz, d: NaiveDate) -> i32 {
        use chrono::Offset;
        zone.offset_from_utc_date(&d).fix().local_minus_utc()
    }

    fn check_day(calendar: Timezone, d: NaiveDate) {
        let start = calendar.start_of(d);
        let on = calendar.day_of(start);
        assert!(on >= d, "{calendar}: {d} starts on {on}");
        assert!(
            calendar.day_of(start - TimeDelta::seconds(1)) < d,
            "{calendar}: the second before {d} starts is on it"
        );
    }
}
