//! The integration-test harness: containers, seeds and clients, shared by core and module tests.

pub mod annex_templates;
pub mod corpus;
pub mod custom_properties;
pub mod data;
pub mod editions;
pub mod halyard;
pub mod harness;
pub mod helpers;
pub mod mailer;
pub mod metering_it;
pub mod meteroid_it;
pub mod release;
pub mod revenue;
pub mod schedules;

/// Diesel's blocking connection API over the async driver, so tests need no libpq.
pub type BlockingPgConnection =
    diesel_async::async_connection_wrapper::AsyncConnectionWrapper<diesel_async::AsyncPgConnection>;
