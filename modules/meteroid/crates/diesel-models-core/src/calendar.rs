//! A customer's calendar in SQL (ADR-0029).

diesel::define_sql_function! {
    /// The day holding `at` on the calendar of the zone `tz`.
    fn billing_day(
        tz: diesel::sql_types::Text,
        at: diesel::sql_types::Timestamptz,
    ) -> diesel::sql_types::Date;
}

diesel::define_sql_function! {
    /// The customer's zone at `at`, from `customer.timezone` and `customer.timezone_history`:
    /// the one way SQL reads a customer's zone.
    fn customer_zone_at(
        timezone: diesel::sql_types::Text,
        history: diesel::sql_types::Nullable<diesel::sql_types::Jsonb>,
        at: diesel::sql_types::Timestamptz,
    ) -> diesel::sql_types::Text;
}
