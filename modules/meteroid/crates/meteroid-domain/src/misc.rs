use chrono::{NaiveDate, NaiveDateTime};
use common_domain::timezone_history::TimezoneHistory;
use uuid::Uuid;

pub struct PaginationRequest {
    pub per_page: Option<u32>,
    pub page: u32,
    /// Count every match instead of stopping past the page, for callers that promised exact totals.
    pub exact_total: bool,
}

impl From<PaginationRequest> for diesel_models::extend::pagination::PaginationRequest {
    fn from(val: PaginationRequest) -> Self {
        diesel_models::extend::pagination::PaginationRequest {
            per_page: val.per_page,
            page: val.page,
            exact_total: val.exact_total,
        }
    }
}

pub struct PaginatedVec<T> {
    pub items: Vec<T>,
    pub total_pages: u32,
    pub total_results: u64,
    /// `total_results` stopped counting: at least that many match.
    pub total_is_lower_bound: bool,
}

impl<T> From<diesel_models::extend::pagination::PaginatedVec<T>> for PaginatedVec<T> {
    fn from(val: diesel_models::extend::pagination::PaginatedVec<T>) -> Self {
        PaginatedVec {
            items: val.items.into_iter().collect(),
            total_pages: val.total_pages,
            total_results: val.total_results,
            total_is_lower_bound: val.total_is_lower_bound,
        }
    }
}

pub struct CursorPaginationRequest {
    pub limit: Option<u32>,
    pub cursor: Option<Uuid>,
}

impl From<CursorPaginationRequest>
    for diesel_models::extend::cursor_pagination::CursorPaginationRequest
{
    fn from(val: CursorPaginationRequest) -> Self {
        diesel_models::extend::cursor_pagination::CursorPaginationRequest {
            limit: val.limit,
            cursor: val.cursor,
        }
    }
}

pub struct CursorPaginatedVec<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<Uuid>,
}

impl<T> From<diesel_models::extend::cursor_pagination::CursorPaginatedVec<T>>
    for CursorPaginatedVec<T>
{
    fn from(val: diesel_models::extend::cursor_pagination::CursorPaginatedVec<T>) -> Self {
        CursorPaginatedVec {
            items: val.items,
            next_cursor: val.next_cursor,
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct Period {
    pub start: NaiveDate,
    pub end: NaiveDate,
}

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct UsagePeriod {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
}

impl UsagePeriod {
    /// The instants `period`'s days span in `calendar`.
    pub fn of(timezone_history: &TimezoneHistory, period: &Period) -> Self {
        UsagePeriod {
            start: timezone_history.start_of(period.start).naive_utc(),
            end: timezone_history.start_of(period.end).naive_utc(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ComponentPeriods {
    pub arrear: Option<Period>,
    pub advance: Option<Period>,
    /// Proration factor applied to the advance-billed line (first partial period).
    pub proration_factor: Option<billing_core::DayFraction>,
    /// The same share as whole days (partial, full), for amounts prorated exactly.
    pub proration_days: Option<(i64, i64)>,
    /// Proration factor applied to the arrears-billed line when its window was
    /// shrunk by a temporal bound (e.g. a fixed-rate arrears component added or
    /// removed mid-period). Kept separate from `proration_factor` so it never
    /// affects the advance line of a component billed on the same period.
    pub arrear_proration_factor: Option<billing_core::DayFraction>,
    /// The share of its period's days the arrear window holds when a fee billed whole would be
    /// prorated over it (cut short, or started after its period does): a capacity's allowance.
    pub arrear_share: Option<billing_core::DayFraction>,
}
