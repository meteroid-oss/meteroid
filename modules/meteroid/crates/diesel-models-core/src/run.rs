//! `diesel_async::RunQueryDsl` returning boxed futures. Its own futures name the query type
//! (`Q::LoadFuture<'conn>`), so every `async fn` awaiting one normalized and borrow-checked that
//! type again; behind a box, only the `LoadQuery` bound is proven at the call site.

use std::future::Future;
use std::pin::Pin;

use diesel::QueryResult;
use diesel::query_dsl::methods::LimitDsl;
use diesel_async::AsyncPgConnection;
use diesel_async::methods::{ExecuteDsl, LoadQuery};

pub type QueryFuture<'a, T> = Pin<Box<dyn Future<Output = QueryResult<T>> + Send + 'a>>;

/// A pooled or bare connection, without the deref coercion a turbofish call does not apply.
pub trait PgConnection {
    fn pg(&mut self) -> &mut AsyncPgConnection;
}

impl PgConnection for AsyncPgConnection {
    fn pg(&mut self) -> &mut AsyncPgConnection {
        self
    }
}

impl PgConnection for crate::PgConn {
    fn pg(&mut self) -> &mut AsyncPgConnection {
        self
    }
}

pub trait RunQueryDsl: diesel_async::RunQueryDsl<AsyncPgConnection> {
    fn execute<'a>(self, conn: &'a mut impl PgConnection) -> QueryFuture<'a, usize>
    where
        Self: ExecuteDsl<AsyncPgConnection> + 'a,
    {
        diesel_async::RunQueryDsl::execute(self, conn.pg())
    }

    fn load<'a, U>(self, conn: &'a mut impl PgConnection) -> QueryFuture<'a, Vec<U>>
    where
        U: Send + 'a,
        Self: LoadQuery<'a, AsyncPgConnection, U> + 'a,
    {
        Box::pin(diesel_async::RunQueryDsl::load(self, conn.pg()))
    }

    fn get_results<'a, U>(self, conn: &'a mut impl PgConnection) -> QueryFuture<'a, Vec<U>>
    where
        U: Send + 'a,
        Self: LoadQuery<'a, AsyncPgConnection, U> + 'a,
    {
        Box::pin(diesel_async::RunQueryDsl::load(self, conn.pg()))
    }

    fn get_result<'a, U>(self, conn: &'a mut impl PgConnection) -> QueryFuture<'a, U>
    where
        U: Send + 'a,
        Self: LoadQuery<'a, AsyncPgConnection, U> + 'a,
    {
        Box::pin(diesel_async::RunQueryDsl::get_result(self, conn.pg()))
    }

    fn first<'a, U>(self, conn: &'a mut impl PgConnection) -> QueryFuture<'a, U>
    where
        U: Send + 'a,
        Self: LimitDsl,
        diesel::dsl::Limit<Self>: LoadQuery<'a, AsyncPgConnection, U> + Send + 'a,
    {
        Box::pin(diesel_async::RunQueryDsl::first(self, conn.pg()))
    }
}

impl<T: diesel_async::RunQueryDsl<AsyncPgConnection>> RunQueryDsl for T {}
