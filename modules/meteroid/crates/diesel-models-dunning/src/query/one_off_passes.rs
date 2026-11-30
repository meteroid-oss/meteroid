//! The passes the workers run once per install, by name (`one_off_pass`).
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

pub async fn completed(conn: &mut PgConn, name: &str) -> DbResult<bool> {
    use crate::schema::one_off_pass::dsl;

    dsl::one_off_pass
        .filter(dsl::name.eq(name))
        .select(dsl::name)
        .first::<String>(conn)
        .await
        .optional()
        .attach("Error while reading a one-off pass")
        .into_db_result()
        .map(|found| found.is_some())
}

pub async fn record_completed(conn: &mut PgConn, name: &str) -> DbResult<()> {
    use crate::schema::one_off_pass::dsl;

    diesel::insert_into(dsl::one_off_pass)
        .values(dsl::name.eq(name))
        .on_conflict(dsl::name)
        .do_nothing()
        .execute(conn)
        .await
        .attach("Error while recording a one-off pass")
        .into_db_result()
        .map(|_| ())
}
