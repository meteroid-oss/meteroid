//! The connection types, errors and query helpers every area shares, and the rows that most areas read (customers, plan versions).
#![recursion_limit = "256"]

/// Logs a query's SQL and binds at debug level, only with the `debug-sql` feature: binds include
/// secrets (tokens, password hashes). Without it, it still proves `query` a Pg `QueryFragment`
/// first, which halves the type checking of a query met for the first time. By value: a borrowed
/// query would stay in the state of the future awaiting it.
#[inline(always)]
pub fn debug_sql<Q: diesel::query_builder::QueryFragment<diesel::pg::Pg>>(query: Q) -> Q {
    #[cfg(feature = "debug-sql")]
    log::debug!("{}", diesel::debug_query::<diesel::pg::Pg, _>(&query));
    query
}

pub mod calendar;
pub mod credit_inputs;
pub mod customer_acquisition;
pub mod customers;
pub use diesel_schema::enums;
pub mod errors;
pub mod lock;
pub mod plan_change_settings;
pub mod plan_versions;
pub mod production_revenue;
pub mod query;
pub use diesel_schema::schema;

pub mod dead_letter;
pub mod extend;
pub mod outbox_event;
pub mod pgmq;
pub mod renewals;
pub mod run;

use diesel_async::pooled_connection::deadpool::Object;

use crate::errors::DatabaseErrorContainer;
use diesel_async::AsyncPgConnection;

pub type DbResult<T> = Result<T, DatabaseErrorContainer>;

pub type PgConn = Object<AsyncPgConnection>;

pub mod aliases {}
