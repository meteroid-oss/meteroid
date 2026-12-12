use crate::run::RunQueryDsl;
use diesel::{
    QueryId, QueryResult,
    pg::Pg,
    query_builder::{AstPass, Query, QueryFragment},
    sql_types::{BigInt, Nullable},
};
use diesel_async::{AsyncPgConnection, methods::LoadQuery};

#[derive(Default)]
pub struct PaginationRequest {
    pub per_page: Option<u32>,
    pub page: u32,
    /// Count every match instead of stopping [`COUNT_CAP`] rows past the page.
    pub exact_total: bool,
}

pub struct PaginatedVec<T> {
    pub items: Vec<T>,
    pub total_pages: u32,
    pub total_results: u64,
    /// The count stopped at the cap: at least `total_results` rows match.
    pub total_is_lower_bound: bool,
}

/// How many rows past the page a total counts before it stops, so a list costs the same
/// whatever the tenant's size.
pub const COUNT_CAP: i64 = 1000;

/// The LIMIT a count stops at for a page at `offset`; `None` counts everything.
pub fn count_limit(offset: i64, exact: bool) -> Option<i64> {
    (!exact).then_some(offset + COUNT_CAP + 1)
}

/// `(total_results, total_is_lower_bound)` from a count bounded by [`count_limit`].
pub fn bounded_total(counted: i64, offset: i64, exact: bool) -> (u64, bool) {
    match count_limit(offset, exact) {
        Some(limit) if counted >= limit => ((limit - 1) as u64, true),
        _ => (counted.max(0) as u64, false),
    }
}

pub trait Paginate: Sized {
    fn paginate(self, page: PaginationRequest) -> Paginated<Self>;
    fn paginate_opt(self, page: Option<PaginationRequest>) -> Paginated<Self>;
}

impl<T> Paginate for T {
    fn paginate(self, page: PaginationRequest) -> Paginated<Self> {
        let per_page = i64::from(page.per_page.unwrap_or(DEFAULT_PER_PAGE));

        let offset = i64::from(page.page) * per_page;
        Paginated {
            query: self,
            per_page,
            page: i64::from(page.page),
            offset,
            count_limit: count_limit(offset, page.exact_total),
        }
    }

    fn paginate_opt(self, page: Option<PaginationRequest>) -> Paginated<Self> {
        self.paginate(page.unwrap_or_default())
    }
}

const DEFAULT_PER_PAGE: u32 = 25;

#[derive(Debug, Clone, Copy, QueryId)]
pub struct Paginated<T> {
    query: T,
    page: i64,
    per_page: i64,
    offset: i64,
    count_limit: Option<i64>,
}

impl<T> Paginated<T> {
    pub fn per_page(self, per_page: u32) -> Self {
        let offset = self.page.max(0) * i64::from(per_page);
        Paginated {
            per_page: i64::from(per_page),
            offset,
            count_limit: count_limit(offset, self.count_limit.is_none()),
            ..self
        }
    }

    // We manually "type" the Future instead of declaring this method as async because the
    // lifetime of the returned Future is tied to the lifetime of the connection and need
    // to be Send, and the compiler cannot infer that by itself.
    pub fn load_and_count_pages<'a, U>(
        self,
        conn: &'a mut AsyncPgConnection,
    ) -> impl std::future::Future<Output = QueryResult<PaginatedVec<U>>> + Send + 'a
    where
        Self: LoadQuery<'a, AsyncPgConnection, (U, i64)> + 'a,
        U: Send + 'a,
        T: 'a,
    {
        // Ignore those linting errors. `get(0)` cannot be replaced with `first()`.
        #![allow(clippy::get_first)]

        let per_page = self.per_page.max(1);
        let offset = self.offset;
        let exact = self.count_limit.is_none();

        let results = self.get_results::<(U, i64)>(conn);

        async move {
            let results = results.await?;
            let counted = results.get(0).map_or(0, |x| x.1);
            let (total, total_is_lower_bound) = bounded_total(counted, offset, exact);
            let records = results.into_iter().map(|x| x.0).collect();
            Ok(PaginatedVec {
                items: records,
                total_pages: total.div_ceil(per_page as u64) as u32,
                total_results: total,
                total_is_lower_bound,
            })
        }
    }
}

impl<T: Query> Query for Paginated<T> {
    type SqlType = (T::SqlType, BigInt);
}

impl<T> diesel::RunQueryDsl<AsyncPgConnection> for Paginated<T> {}

impl<T> QueryFragment<Pg> for Paginated<T>
where
    T: QueryFragment<Pg>,
{
    /// The page is read first, so only its rows are sorted and enriched; the count walks the
    /// query again (boxed queries can't be cloned) and stops at `count_limit`.
    fn walk_ast<'b>(&'b self, mut out: AstPass<'_, 'b, Pg>) -> QueryResult<()> {
        out.push_sql("SELECT t.*, (SELECT count(*) FROM (SELECT 1 FROM (");
        self.query.walk_ast(out.reborrow())?;
        out.push_sql(") q LIMIT ");
        out.push_bind_param::<Nullable<BigInt>, _>(&self.count_limit)?;
        out.push_sql(") c) FROM (");
        self.query.walk_ast(out.reborrow())?;
        out.push_sql(") t LIMIT ");
        out.push_bind_param::<BigInt, _>(&self.per_page)?;
        out.push_sql(" OFFSET ");
        out.push_bind_param::<BigInt, _>(&self.offset)?;
        Ok(())
    }
}
