use crate::errors::IntoDbResult;
use crate::organizations::{OrganizationRow, OrganizationRowNew};
use common_domain::ids::{OrganizationId, TenantId, UserId};

use crate::{DbResult, PgConn};

use diesel::{ExpressionMethods, JoinOnDsl, QueryDsl, SelectableHelper};
use error_stack::ResultExt;
use tap::TapFallible;

impl OrganizationRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<OrganizationRow> {
        use crate::schema::organization::dsl::organization;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(organization).values(self);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting organization")
            .into_db_result()
    }
}

#[derive(diesel::QueryableByName)]
struct CreatedCount {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    n: i64,
}

impl OrganizationRow {
    /// The live organizations `user_id` created, counted with the user's row locked until the
    /// transaction ends: two creations can't both pass on one count.
    pub async fn lock_and_count_created_by(conn: &mut PgConn, user_id: UserId) -> DbResult<i64> {
        use common_domain::ids::BaseId;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(r#"SELECT 1 FROM "user" WHERE id = $1 FOR NO KEY UPDATE"#)
            .bind::<diesel::sql_types::Uuid, _>(user_id.as_uuid())
            .execute(conn)
            .await
            .attach("Error while locking the user")
            .into_db_result()?;
        diesel::sql_query(
            "SELECT count(*) AS n FROM organization WHERE created_by = $1 AND archived_at IS NULL",
        )
        .bind::<diesel::sql_types::Uuid, _>(user_id.as_uuid())
        .get_result::<CreatedCount>(conn)
        .await
        .map(|row| row.n)
        .attach("Error while counting the organizations a user created")
        .into_db_result()
    }

    pub async fn exists(conn: &mut PgConn) -> DbResult<bool> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::dsl::select(diesel::dsl::exists(o_dsl::organization.limit(1)));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while counting all organizations")
            .into_db_result()
    }

    pub async fn count(conn: &mut PgConn) -> DbResult<i64> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        o_dsl::organization
            .count()
            .get_result(conn)
            .await
            .attach("Error while counting organizations")
            .into_db_result()
    }

    pub async fn get_by_id(conn: &mut PgConn, id: OrganizationId) -> DbResult<OrganizationRow> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = o_dsl::organization.filter(o_dsl::id.eq(id));

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding organization by id")
            .into_db_result()
    }

    /// Locked until the transaction ends: serializes the changes to which sandboxes are active.
    pub async fn get_by_id_for_no_key_update(
        conn: &mut PgConn,
        id: OrganizationId,
    ) -> DbResult<OrganizationRow> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = o_dsl::organization
            .filter(o_dsl::id.eq(id))
            .for_no_key_update();

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while locking organization by id")
            .into_db_result()
    }

    pub async fn get_by_tenant_id(conn: &mut PgConn, id: &TenantId) -> DbResult<OrganizationRow> {
        use crate::schema::organization::dsl as o_dsl;
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = o_dsl::organization
            .inner_join(t_dsl::tenant.on(o_dsl::id.eq(t_dsl::organization_id)))
            .filter(t_dsl::id.eq(id))
            .select(OrganizationRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding organization by id")
            .into_db_result()
    }

    pub async fn find_by_slug(conn: &mut PgConn, slug: String) -> DbResult<OrganizationRow> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        // Archived (pending-deletion) organizations are not resolvable — this
        // blocks access/login to them.
        let query = o_dsl::organization
            .filter(o_dsl::slug.eq(slug))
            .filter(o_dsl::archived_at.is_null());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding organization by slug")
            .into_db_result()
    }

    pub async fn update_trade_name(
        conn: &mut PgConn,
        param_id: OrganizationId,
        new_trade_name: &String,
    ) -> DbResult<usize> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(o_dsl::organization)
            .filter(o_dsl::id.eq(param_id))
            .set(o_dsl::trade_name.eq(new_trade_name));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .tap_err(|e| log::error!("Error while updating organization: {e:?}"))
            .attach("Error while updating organization")
            .into_db_result()
    }

    pub async fn update_mfa_required(
        conn: &mut PgConn,
        param_id: OrganizationId,
        required: bool,
    ) -> DbResult<usize> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(o_dsl::organization)
            .filter(o_dsl::id.eq(param_id))
            .set(o_dsl::mfa_required.eq(required));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .tap_err(|e| log::error!("Error while updating organization mfa_required: {e:?}"))
            .attach("Error while updating organization mfa_required")
            .into_db_result()
    }

    /// Organizations the user is an admin of, those archived since `archived_after` included.
    pub async fn count_administered_by_user(
        conn: &mut PgConn,
        user_id: UserId,
        archived_after: chrono::NaiveDateTime,
    ) -> DbResult<i64> {
        use crate::enums::OrganizationUserRole;
        use crate::schema::organization::dsl as o_dsl;
        use crate::schema::organization_member::dsl as om_dsl;
        use diesel::BoolExpressionMethods;
        use diesel_models_core::run::RunQueryDsl;

        let query = o_dsl::organization
            .inner_join(om_dsl::organization_member.on(o_dsl::id.eq(om_dsl::organization_id)))
            .filter(om_dsl::user_id.eq(user_id))
            .filter(om_dsl::role.eq(OrganizationUserRole::Admin))
            .filter(
                o_dsl::archived_at
                    .is_null()
                    .or(o_dsl::archived_at.gt(archived_after)),
            )
            .count();

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while counting the organizations a user administers")
            .into_db_result()
    }

    pub async fn list_by_user_id(
        conn: &mut PgConn,
        user_id: UserId,
    ) -> DbResult<Vec<OrganizationRow>> {
        use crate::schema::organization::dsl as o_dsl;
        use crate::schema::organization_member::dsl as om_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = o_dsl::organization
            .inner_join(om_dsl::organization_member.on(o_dsl::id.eq(om_dsl::organization_id)))
            .filter(om_dsl::user_id.eq(user_id))
            // Hide organizations that are archived / pending deletion.
            .filter(o_dsl::archived_at.is_null())
            .select(OrganizationRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing organizations by user id")
            .into_db_result()
    }

    /// Hard-delete an organization. Every tenant- and organization-scoped row
    /// cascades away via the ON DELETE CASCADE foreign keys.
    pub async fn delete(conn: &mut PgConn, id: OrganizationId) -> DbResult<usize> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::delete(o_dsl::organization).filter(o_dsl::id.eq(id));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .tap_err(|e| log::error!("Error while deleting organization: {e:?}"))
            .attach("Error while deleting organization")
            .into_db_result()
    }

    pub async fn list_by_ids(
        conn: &mut PgConn,
        ids: &[OrganizationId],
    ) -> DbResult<Vec<OrganizationRow>> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = o_dsl::organization
            .filter(o_dsl::id.eq_any(ids))
            .select(OrganizationRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing organizations by ids")
            .into_db_result()
    }

    /// Mark an organization as archived / pending deletion.
    pub async fn set_archived_at(
        conn: &mut PgConn,
        id: OrganizationId,
        at: chrono::NaiveDateTime,
    ) -> DbResult<usize> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(o_dsl::organization.filter(o_dsl::id.eq(id)))
            .set(o_dsl::archived_at.eq(Some(at)))
            .execute(conn)
            .await
            .attach("Error while archiving organization")
            .into_db_result()
    }

    pub async fn clear_archived_at(conn: &mut PgConn, id: OrganizationId) -> DbResult<usize> {
        use crate::schema::organization::dsl as o_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(o_dsl::organization.filter(o_dsl::id.eq(id)))
            .set(o_dsl::archived_at.eq(None::<chrono::NaiveDateTime>))
            .execute(conn)
            .await
            .attach("Error while restoring organization")
            .into_db_result()
    }

    /// Hard-delete every archived organization that no longer has any tenant —
    /// the final step once its tenants have all been purged.
    pub async fn delete_empty_archived(conn: &mut PgConn) -> DbResult<usize> {
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "DELETE FROM organization o \
             WHERE o.archived_at IS NOT NULL \
             AND NOT EXISTS (SELECT 1 FROM tenant t WHERE t.organization_id = o.id)",
        )
        .execute(conn)
        .await
        .attach("Error while deleting empty archived organizations")
        .into_db_result()
    }
}

/// The organization that has proven ownership of `domain` (at most one: partial unique index).
pub async fn verified_domain_owner(
    conn: &mut PgConn,
    domain: &str,
) -> DbResult<Option<OrganizationId>> {
    use crate::schema::organization_domain::dsl as d;
    use diesel::OptionalExtension;
    use diesel_models_core::run::RunQueryDsl;

    let query = d::organization_domain
        .filter(d::domain.eq(domain))
        .filter(d::verified_at.is_not_null())
        .select(d::organization_id);
    let query = crate::debug_sql(query);

    query
        .first(conn)
        .await
        .optional()
        .attach("Error while resolving verified domain owner")
        .into_db_result()
}
