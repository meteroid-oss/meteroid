//! Cursor pagination (ADR-0013 §3): `?limit=&after=&order=` answering `{data, next_cursor,
//! has_more}`.
//!
//! A list keyed by id reads newest first (`order=desc`, the default) or oldest first
//! (`order=asc`), by keyset over the id (UUIDv7, so in creation order): in SQL,
//! `id < cursor ORDER BY id DESC LIMIT limit + 1` (`>` and `ASC` oldest first), the page cut by
//! [`keyset`]; a list held whole is cut by [`page`]. A cursor is opaque to callers: the base64url
//! of the list's name, its order when oldest first, and the last id of the page, so a cursor of
//! another list, or read in the other order, is refused. A
//! history (credit grants, a ledger, deliveries, changes) reads newest first only, by keyset over
//! the columns it is ordered by, its cursor carrying the last item's key ([`KeyCursor`]).
use crate::v2::problem::Problem;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub const DEFAULT_LIMIT: u32 = 20;
pub const MAX_LIMIT: u32 = 100;

/// The paging of a history, newest first only: `?limit=&after=`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    /// How many items, 1 to 100; 20 by default.
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    pub after: Option<String>,
}

/// The order a list keyed by id reads in, by creation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// Newest first.
    #[default]
    Desc,
    /// Oldest first.
    Asc,
}

impl Order {
    pub fn newest_first(self) -> bool {
        self == Order::Desc
    }

    /// The name a cursor of `list` read in this order carries: the list's own newest first.
    fn list(self, list: &str) -> String {
        match self {
            Order::Desc => list.to_owned(),
            Order::Asc => format!("{list}:asc"),
        }
    }
}

/// The paging of a list keyed by id: `?limit=&after=&order=`.
#[derive(Debug, Clone, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// How many items, 1 to 100; 20 by default.
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    pub after: Option<String>,
    /// `desc`, newest first (the default), or `asc`, oldest first. Send the same one with each
    /// page's cursor.
    pub order: Option<Order>,
}

impl ListQuery {
    pub fn new(limit: Option<u32>, after: Option<String>, order: Option<Order>) -> Self {
        Self {
            limit,
            after,
            order,
        }
    }

    pub fn order(&self) -> Order {
        self.order.unwrap_or_default()
    }

    pub fn newest_first(&self) -> bool {
        self.order().newest_first()
    }

    pub fn limit(&self) -> Result<usize, Problem> {
        checked_limit(self.limit)
    }

    /// The item of `list` the page starts after, its cursor read in this order.
    pub fn cursor(&self, list: &str) -> Result<Option<Cursor>, Problem> {
        self.after
            .as_deref()
            .filter(|after| !after.trim().is_empty())
            .map(|after| Cursor::decode(after, &self.order().list(list)))
            .transpose()
    }

    /// The cursor of `list` after the item `id`, in this order.
    pub fn next_cursor(&self, id: Uuid, list: &str) -> String {
        Cursor(id).encode(&self.order().list(list))
    }
}

/// Where a page starts: after the item of this id, in the list's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor(pub Uuid);

impl Cursor {
    /// The cursor of `list` after this item.
    pub fn encode(&self, list: &str) -> String {
        KeyCursor::new(list, vec![self.0.to_string()]).encode()
    }

    pub fn decode(cursor: &str, list: &str) -> Result<Self, Problem> {
        let parts = KeyCursor::decode(cursor, list, 1)?;
        KeyCursor::parse_id(&parts[0]).map(Cursor)
    }
}

/// Where a page of a list ordered by several columns starts: after the item of this key, each
/// part the text of one column (a moment in microseconds, a number, an id). Its first part names
/// the list, so a cursor of another list is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCursor {
    pub parts: Vec<String>,
}

impl KeyCursor {
    const SEPARATOR: char = '|';

    /// The cursor of `list` after the item whose key is `parts`; no part holds the separator.
    pub fn new(list: &str, parts: Vec<String>) -> Self {
        let mut all = Vec::with_capacity(parts.len() + 1);
        all.push(list.to_owned());
        all.extend(parts);
        Self { parts: all }
    }

    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.parts.join(&Self::SEPARATOR.to_string()))
    }

    /// The key parts of a cursor of `list` with `arity` of them.
    pub fn decode(cursor: &str, list: &str, arity: usize) -> Result<Vec<String>, Problem> {
        let bytes = URL_SAFE_NO_PAD
            .decode(cursor.trim())
            .map_err(|_| refused_cursor())?;
        let text = String::from_utf8(bytes).map_err(|_| refused_cursor())?;
        let mut parts: Vec<String> = text.split(Self::SEPARATOR).map(str::to_owned).collect();
        if parts.len() != arity + 1 || parts[0] != list {
            return Err(refused_cursor());
        }
        Ok(parts.split_off(1))
    }

    /// A moment as a key part: microseconds since the epoch, Postgres' precision.
    pub fn moment(at: DateTime<Utc>) -> String {
        at.timestamp_micros().to_string()
    }

    pub fn parse_moment(part: &str) -> Result<DateTime<Utc>, Problem> {
        part.parse::<i64>()
            .ok()
            .and_then(DateTime::from_timestamp_micros)
            .ok_or_else(refused_cursor)
    }

    pub fn parse_id(part: &str) -> Result<Uuid, Problem> {
        Uuid::parse_str(part).map_err(|_| refused_cursor())
    }
}

/// A list taking both `status` and `include_archived` refuses them together: a status list says
/// itself whether archived items are read (`archived` among them).
pub fn archived_or_status<T>(
    status: &Option<Vec<T>>,
    include_archived: bool,
) -> Result<(), Problem> {
    if include_archived && status.is_some() {
        return Err(Problem::field(
            "include_archived",
            "invalid",
            "Send `status` or `include_archived`, not both: list `archived` among the statuses",
        ));
    }
    Ok(())
}

/// What a cursor that is not one of the list's answers.
pub fn refused_cursor() -> Problem {
    Problem::field(
        "after",
        "invalid",
        "Not a cursor of this list, read in this order",
    )
}

fn checked_limit(limit: Option<u32>) -> Result<usize, Problem> {
    match limit {
        None => Ok(DEFAULT_LIMIT as usize),
        Some(limit) if (1..=MAX_LIMIT).contains(&limit) => Ok(limit as usize),
        Some(_) => Err(Problem::field(
            "limit",
            "invalid",
            format!("limit is 1 to {MAX_LIMIT}"),
        )),
    }
}

impl PageQuery {
    /// The `after` of the query, none when left out or blank.
    pub fn after(&self) -> Option<&str> {
        self.after
            .as_deref()
            .filter(|after| !after.trim().is_empty())
    }

    pub fn limit(&self) -> Result<usize, Problem> {
        checked_limit(self.limit)
    }

    /// The item of `list` the page starts after.
    pub fn cursor(&self, list: &str) -> Result<Option<Cursor>, Problem> {
        self.after()
            .map(|after| Cursor::decode(after, list))
            .transpose()
    }
}

/// A page of a list, its next cursor when more follow.
#[derive(Debug, Clone)]
pub struct Paged<T> {
    pub data: Vec<T>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

impl<T> Paged<T> {
    pub fn map<U>(self, f: impl FnMut(T) -> U) -> Paged<U> {
        Paged {
            data: self.data.into_iter().map(f).collect(),
            next_cursor: self.next_cursor,
            has_more: self.has_more,
        }
    }
}

/// The page of `items` of `list` that `query` asks for, each keyed by its id (`key`).
pub fn page<T>(
    mut items: Vec<T>,
    key: impl Fn(&T) -> Uuid,
    query: &ListQuery,
    list: &str,
) -> Result<Paged<T>, Problem> {
    let limit = query.limit()?;
    let cursor = query.cursor(list)?;
    let newest_first = query.newest_first();
    items.sort_by_key(|item| key(item));
    if newest_first {
        items.reverse();
    }
    let rows: Vec<T> = items
        .into_iter()
        .filter(|item| {
            cursor.is_none_or(|Cursor(after)| {
                if newest_first {
                    key(item) < after
                } else {
                    key(item) > after
                }
            })
        })
        .take(limit + 1)
        .collect();
    Ok(keyset(rows, limit, list, key))
}

/// The page of rows of `list` a store read in SQL by keyset over their id, `limit + 1` of them:
/// the row past `limit` only tells that more follow. Its cursor carries the order the rows read
/// in (two rows at least when more follow).
pub fn keyset<T>(mut rows: Vec<T>, limit: usize, list: &str, key: impl Fn(&T) -> Uuid) -> Paged<T> {
    let has_more = rows.len() > limit;
    let order = match rows.as_slice() {
        [first, second, ..] if key(first) < key(second) => Order::Asc,
        _ => Order::Desc,
    };
    rows.truncate(limit);
    let next_cursor = if has_more {
        rows.last()
            .map(|row| Cursor(key(row)).encode(&order.list(list)))
    } else {
        None
    };
    Paged {
        data: rows,
        next_cursor,
        has_more,
    }
}

/// A list response type: `{data, next_cursor, has_more}` of `$item`.
#[macro_export]
macro_rules! v2_list {
    ($name:ident, $item:ty) => {
        #[derive(serde::Serialize, utoipa::ToSchema, Debug, Clone)]
        #[schema(description = concat!(
            "A page of `", stringify!($item), "` items, by cursor: pass `next_cursor` as `after` \
             for the next."
        ))]
        pub struct $name {
            /// The items of the page, in the list's order.
            pub data: Vec<$item>,
            /// Pass it as `after` for the next page; null on the last.
            #[schema(required)]
            pub next_cursor: Option<String>,
            /// Whether another page follows: `next_cursor` is set when it does.
            pub has_more: bool,
        }

        impl From<$crate::v2::pagination::Paged<$item>> for $name {
            fn from(page: $crate::v2::pagination::Paged<$item>) -> Self {
                $name {
                    data: page.data,
                    next_cursor: page.next_cursor,
                    has_more: page.has_more,
                }
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(limit: u32, after: Option<String>, order: Option<Order>) -> ListQuery {
        ListQuery::new(Some(limit), after, order)
    }

    #[test]
    fn pages_follow_each_other_newest_first_by_default() {
        let ids: Vec<Uuid> = (1..=5).map(Uuid::from_u128).collect();
        let newest: Vec<Uuid> = ids.iter().rev().copied().collect();
        let first = page(ids.clone(), |id| *id, &query(2, None, None), "items").unwrap();
        assert_eq!(first.data, newest[..2]);
        assert!(first.has_more);
        let second = page(
            ids.clone(),
            |id| *id,
            &query(2, first.next_cursor, None),
            "items",
        )
        .unwrap();
        assert_eq!(second.data, newest[2..4]);
        let last = page(
            ids.clone(),
            |id| *id,
            &query(2, second.next_cursor, None),
            "items",
        )
        .unwrap();
        assert_eq!(last.data, newest[4..]);
        assert!(!last.has_more);
        assert_eq!(last.next_cursor, None);
    }

    #[test]
    fn pages_read_oldest_first_with_asc() {
        let ids: Vec<Uuid> = (1..=5).map(Uuid::from_u128).collect();
        let asc = Some(Order::Asc);
        let first = page(ids.clone(), |id| *id, &query(2, None, asc), "items").unwrap();
        assert_eq!(first.data, ids[..2]);
        let second = page(
            ids.clone(),
            |id| *id,
            &query(2, first.next_cursor, asc),
            "items",
        )
        .unwrap();
        assert_eq!(second.data, ids[2..4]);
    }

    #[test]
    fn archived_ones_are_asked_by_status_or_include_archived_not_both() {
        assert!(archived_or_status::<u8>(&None, true).is_ok());
        assert!(archived_or_status(&Some(vec![1]), false).is_ok());
        let refused = archived_or_status(&Some(vec![1]), true).unwrap_err();
        assert_eq!(refused.errors[0].path, "include_archived");
    }

    #[test]
    fn a_cursor_reads_only_on_its_own_list() {
        let ids: Vec<Uuid> = (1..=5).map(Uuid::from_u128).collect();
        let first = page(ids.clone(), |id| *id, &query(2, None, None), "invoices").unwrap();
        let cursor = first.next_cursor.unwrap();
        assert!(Cursor::decode(&cursor, "invoices").is_ok());
        let refused = page(
            ids.clone(),
            |id| *id,
            &query(2, Some(cursor.clone()), None),
            "customers",
        )
        .unwrap_err();
        assert_eq!(refused.errors[0].path, "after");
        let reversed = page(
            ids.clone(),
            |id| *id,
            &query(2, Some(cursor), Some(Order::Asc)),
            "invoices",
        )
        .unwrap_err();
        assert_eq!(reversed.errors[0].path, "after", "a cursor keeps its order");
        let oldest = page(ids, |id| *id, &query(2, None, Some(Order::Asc)), "invoices").unwrap();
        let next = query(2, oldest.next_cursor.clone(), Some(Order::Asc));
        assert!(next.cursor("invoices").is_ok());
        assert_eq!(
            next.next_cursor(Uuid::from_u128(2), "invoices"),
            oldest.next_cursor.unwrap()
        );
        let bare = URL_SAFE_NO_PAD.encode(Uuid::from_u128(3).to_string());
        assert!(Cursor::decode(&bare, "invoices").is_err());
    }

    #[test]
    fn a_limit_out_of_range_is_refused() {
        assert!(page(Vec::<Uuid>::new(), |id| *id, &query(0, None, None), "items").is_err());
        assert!(Cursor::decode("not a cursor", "items").is_err());
    }

    #[test]
    fn a_key_cursor_reads_back_its_parts_and_names_its_list() {
        let at = DateTime::from_timestamp_micros(1_764_000_000_123_456).unwrap();
        let id = Uuid::from_u128(7);
        let cursor = KeyCursor::new(
            "ledger",
            vec![KeyCursor::moment(at), "1".to_owned(), id.to_string()],
        )
        .encode();
        let parts = KeyCursor::decode(&cursor, "ledger", 3).unwrap();
        assert_eq!(KeyCursor::parse_moment(&parts[0]).unwrap(), at);
        assert_eq!(parts[1], "1");
        assert_eq!(KeyCursor::parse_id(&parts[2]).unwrap(), id);
        assert!(KeyCursor::decode(&cursor, "grants", 3).is_err());
        assert!(KeyCursor::decode(&cursor, "ledger", 2).is_err());
        assert!(KeyCursor::decode(&Cursor(id).encode("ledger"), "ledger", 3).is_err());
    }
}
