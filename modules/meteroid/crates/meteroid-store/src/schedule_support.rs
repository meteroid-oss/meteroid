//! The kernel billing writes schedules through, for a writer outside the store: a subscription's,
//! a quote's or a plan version's schedule, checked as billing reads it.

pub use crate::services::schedule_support::*;
