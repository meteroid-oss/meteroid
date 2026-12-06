use crate::enums::{TenantEnvironmentEnum, TenantStatusEnum};
use crate::errors::IntoDbResult;
use crate::tenants::{TenantRow, TenantRowNew, TenantRowPatch, TenantWithOrganizationRow};
use crate::{DbResult, PgConn};

use common_domain::ids::{OrganizationId, TenantId};
use diesel::prelude::{BoolExpressionMethods, ExpressionMethods, QueryDsl};
use diesel::{IntoSql, JoinOnDsl, SelectableHelper};
use error_stack::ResultExt;

impl TenantRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<TenantRow> {
        use crate::schema::tenant::dsl::tenant;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(tenant).values(self);
        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting tenant")
            .into_db_result()
    }
}

impl TenantRow {
    pub async fn find_by_id(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<TenantRow> {
        use crate::schema::tenant::dsl::{id, tenant};
        use diesel_models_core::run::RunQueryDsl;

        let query = tenant.filter(id.eq(tenant_id));
        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding tenant by id")
            .into_db_result()
    }

    pub async fn find_by_id_for_update(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<TenantRow> {
        use crate::schema::tenant::dsl::{id, tenant};
        use diesel_models_core::run::RunQueryDsl;

        let query = tenant.filter(id.eq(tenant_id)).for_update();
        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while locking tenant by id")
            .into_db_result()
    }

    pub async fn find_by_id_with_org(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<TenantWithOrganizationRow> {
        use crate::schema::organization::dsl as o_dsl;
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = t_dsl::tenant
            .inner_join(o_dsl::organization.on(t_dsl::organization_id.eq(o_dsl::id)))
            .filter(t_dsl::id.eq(tenant_id))
            .select(TenantWithOrganizationRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding tenant by id")
            .into_db_result()
    }

    pub async fn list_by_ids_with_org(
        conn: &mut PgConn,
        tenant_ids: &[TenantId],
    ) -> DbResult<Vec<TenantWithOrganizationRow>> {
        use crate::schema::organization::dsl as o_dsl;
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        if tenant_ids.is_empty() {
            return Ok(vec![]);
        }

        let query = t_dsl::tenant
            .inner_join(o_dsl::organization.on(t_dsl::organization_id.eq(o_dsl::id)))
            .filter(t_dsl::id.eq_any(tenant_ids))
            .select(TenantWithOrganizationRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing tenants by ids")
            .into_db_result()
    }

    pub async fn get_reporting_currency_by_id(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<String> {
        use crate::schema::tenant::dsl::{id, reporting_currency, tenant};
        use diesel_models_core::run::RunQueryDsl;

        let query = tenant.filter(id.eq(tenant_id)).select(reporting_currency);
        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding tenant by id")
            .into_db_result()
    }

    pub async fn find_keep_last_events_by_id(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<bool> {
        use crate::schema::tenant::dsl::{id, keep_last_events, tenant};
        use diesel_models_core::run::RunQueryDsl;

        let query = tenant.filter(id.eq(tenant_id)).select(keep_last_events);
        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding tenant keep-last flags")
            .into_db_result()
    }

    pub async fn find_by_id_and_organization_id(
        conn: &mut PgConn,
        tenant_id: TenantId,
        organization_id: OrganizationId,
    ) -> DbResult<TenantRow> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = t_dsl::tenant
            .filter(t_dsl::id.eq(tenant_id))
            .filter(t_dsl::organization_id.eq(organization_id));
        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding tenant by id")
            .into_db_result()
    }

    pub async fn find_by_slug_and_organization_slug(
        conn: &mut PgConn,
        param_tenant_slug: String,
        organization_slug: String,
    ) -> DbResult<TenantRow> {
        use crate::schema::organization::dsl as o_dsl;
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        // Tenants marked for deletion, or under an archived org, are not resolvable: blocks
        // access/login. A tenant pending deletion is, for the auth layer to open it read-only.
        let query = t_dsl::tenant
            .inner_join(o_dsl::organization.on(t_dsl::organization_id.eq(o_dsl::id)))
            .filter(t_dsl::slug.eq(param_tenant_slug))
            .filter(o_dsl::slug.eq(organization_slug))
            .filter(t_dsl::status.ne(TenantStatusEnum::MarkedForDeletion))
            .filter(o_dsl::archived_at.is_null())
            .select(TenantRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while finding tenant by slug")
            .into_db_result()
    }

    /// The tenants of `environment` the organization created since `since`, archived or not.
    pub async fn count_created_since(
        conn: &mut PgConn,
        organization_id: OrganizationId,
        environment: TenantEnvironmentEnum,
        since: chrono::NaiveDateTime,
    ) -> DbResult<i64> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = t_dsl::tenant
            .filter(t_dsl::organization_id.eq(organization_id))
            .filter(t_dsl::environment.eq(environment))
            .filter(t_dsl::created_at.ge(since))
            .count();
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while counting recent tenants")
            .into_db_result()
    }

    pub async fn list_by_organization_id(
        conn: &mut PgConn,
        organization_id: OrganizationId,
    ) -> DbResult<Vec<TenantRow>> {
        use crate::schema::organization::dsl as o_dsl;
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = t_dsl::tenant
            .inner_join(o_dsl::organization.on(t_dsl::organization_id.eq(o_dsl::id)))
            .filter(o_dsl::id.eq(organization_id))
            .filter(t_dsl::archived_at.is_null())
            .order(t_dsl::created_at.asc())
            .select(TenantRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching tenants by user_id")
            .into_db_result()
    }

    /// The organization's sandboxes that are neither archived nor pending deletion, but `except`.
    pub async fn list_active_sandboxes_by_organization_id(
        conn: &mut PgConn,
        organization_id: OrganizationId,
        except: Option<TenantId>,
    ) -> DbResult<Vec<TenantRow>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let mut query = t_dsl::tenant
            .filter(t_dsl::organization_id.eq(organization_id))
            .filter(t_dsl::environment.eq(TenantEnvironmentEnum::Sandbox))
            .filter(t_dsl::archived_at.is_null())
            .order(t_dsl::created_at.asc())
            .select(TenantRow::as_select())
            .into_boxed();
        if let Some(except) = except {
            query = query.filter(t_dsl::id.ne(except));
        }

        query
            .get_results(conn)
            .await
            .attach("Error while listing active sandboxes by organization")
            .into_db_result()
    }

    /// Every slug in the org, archived rows included — the slug unique index
    /// `(organization_id, slug)` covers archived tenants, so slug de-duplication
    /// must too.
    pub async fn list_slugs_by_organization_id(
        conn: &mut PgConn,
        organization_id: OrganizationId,
    ) -> DbResult<Vec<String>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = t_dsl::tenant
            .filter(t_dsl::organization_id.eq(organization_id))
            .select(t_dsl::slug);

        query
            .get_results(conn)
            .await
            .attach("Error while listing tenant slugs by organization")
            .into_db_result()
    }

    /// Every name in the org, archived rows included: the name unique index
    /// `(name, organization_id)` covers archived tenants too.
    pub async fn list_names_by_organization_id(
        conn: &mut PgConn,
        organization_id: OrganizationId,
    ) -> DbResult<Vec<String>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = t_dsl::tenant
            .filter(t_dsl::organization_id.eq(organization_id))
            .select(t_dsl::name);

        query
            .get_results(conn)
            .await
            .attach("Error while listing tenant names by organization")
            .into_db_result()
    }

    pub async fn list_by_environment(
        conn: &mut PgConn,
        environment: crate::enums::TenantEnvironmentEnum,
    ) -> DbResult<Vec<TenantRow>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = t_dsl::tenant
            .filter(t_dsl::environment.eq(environment))
            .filter(t_dsl::archived_at.is_null())
            .select(TenantRow::as_select());

        query
            .get_results(conn)
            .await
            .attach("Error while fetching tenants by environment")
            .into_db_result()
    }

    /// Non-Production tenants still in the worker's scope (ACTIVE or PAUSED) —
    /// the ones it may pause or archive. Production is excluded here AND in every
    /// mutation below.
    pub async fn list_lifecycle_managed(conn: &mut PgConn) -> DbResult<Vec<TenantRow>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = t_dsl::tenant
            .filter(t_dsl::environment.ne(TenantEnvironmentEnum::Production))
            .filter(t_dsl::status.eq_any([TenantStatusEnum::Active, TenantStatusEnum::Paused]))
            .select(TenantRow::as_select());

        query
            .get_results(conn)
            .await
            .attach("Error while fetching lifecycle-managed tenants")
            .into_db_result()
    }

    /// Set a non-prod tenant's lifecycle status. The `environment != Production`
    /// guard makes it impossible to change a production tenant's status even if
    /// called in error. Resuming also clears any `archived_at` marker.
    pub async fn set_status(
        conn: &mut PgConn,
        tenant_id: TenantId,
        status: TenantStatusEnum,
        at: chrono::NaiveDateTime,
    ) -> DbResult<usize> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        // Keep the legacy archived_at timestamp consistent with the status so
        // existing archived_at-based listings stay correct.
        let archived_at = match status {
            TenantStatusEnum::Archived
            | TenantStatusEnum::MarkedForDeletion
            | TenantStatusEnum::PendingDeletion => Some(at),
            TenantStatusEnum::Active | TenantStatusEnum::Paused => None,
        };

        diesel::update(
            t_dsl::tenant
                .filter(t_dsl::id.eq(tenant_id))
                .filter(t_dsl::environment.ne(TenantEnvironmentEnum::Production)),
        )
        .set((t_dsl::status.eq(status), t_dsl::archived_at.eq(archived_at)))
        .execute(conn)
        .await
        .attach("Error while updating tenant status")
        .into_db_result()
    }

    pub async fn rename(
        conn: &mut PgConn,
        tenant_id: TenantId,
        name: &str,
        slug: &str,
    ) -> DbResult<usize> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(t_dsl::tenant.filter(t_dsl::id.eq(tenant_id)))
            .set((t_dsl::name.eq(name), t_dsl::slug.eq(slug)))
            .execute(conn)
            .await
            .attach("Error while renaming tenant")
            .into_db_result()
    }

    /// Schedules the deletion of a non-production tenant, remembering its status for a restore.
    pub async fn mark_pending_deletion(
        conn: &mut PgConn,
        tenant_id: TenantId,
        at: chrono::NaiveDateTime,
    ) -> DbResult<usize> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel::NullableExpressionMethods;
        use diesel_models_core::run::RunQueryDsl;

        diesel::update(
            t_dsl::tenant
                .filter(t_dsl::id.eq(tenant_id))
                .filter(t_dsl::environment.ne(TenantEnvironmentEnum::Production))
                .filter(t_dsl::status.ne(TenantStatusEnum::PendingDeletion)),
        )
        .set((
            t_dsl::status_before_deletion.eq(t_dsl::status.nullable()),
            t_dsl::status.eq(TenantStatusEnum::PendingDeletion),
            t_dsl::archived_at.eq(Some(at)),
        ))
        .execute(conn)
        .await
        .attach("Error while scheduling the tenant deletion")
        .into_db_result()
    }

    /// Brings a tenant pending deletion back to the status it had before.
    pub async fn restore_from_deletion(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<usize> {
        use common_domain::ids::BaseId;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "UPDATE tenant SET status = COALESCE(status_before_deletion, 'ACTIVE'), \
               archived_at = CASE WHEN COALESCE(status_before_deletion, 'ACTIVE') IN ('ACTIVE', 'PAUSED') \
                 THEN NULL ELSE archived_at END, \
               status_before_deletion = NULL \
             WHERE id = $1 AND status = 'PENDING_DELETION' AND environment <> 'PRODUCTION'",
        )
        .bind::<diesel::sql_types::Uuid, _>(tenant_id.as_uuid())
        .execute(conn)
        .await
        .attach("Error while restoring a tenant")
        .into_db_result()
    }

    /// A production tenant with no customer nor invoice moved to development, its organization
    /// being deleted: from there the guards of a non-production tenant's deletion apply.
    pub async fn leave_empty_production(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<usize> {
        use common_domain::ids::BaseId;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "UPDATE tenant SET environment = 'DEVELOPMENT', documents_as_production = FALSE \
             WHERE id = $1 AND environment = 'PRODUCTION' \
               AND NOT EXISTS (SELECT 1 FROM customer WHERE tenant_id = $1) \
               AND NOT EXISTS (SELECT 1 FROM invoice WHERE tenant_id = $1)",
        )
        .bind::<diesel::sql_types::Uuid, _>(tenant_id.as_uuid())
        .execute(conn)
        .await
        .attach("Error while moving an empty production tenant out of production")
        .into_db_result()
    }

    /// Hard-delete a non-Production tenant. Every tenant-scoped row cascades
    /// away via the ON DELETE CASCADE foreign keys. Production is refused in the
    /// query layer as a last line of defense.
    pub async fn delete(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<usize> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::delete(
            t_dsl::tenant
                .filter(t_dsl::id.eq(tenant_id))
                .filter(t_dsl::environment.ne(TenantEnvironmentEnum::Production)),
        )
        .execute(conn)
        .await
        .attach("Error while deleting tenant")
        .into_db_result()
    }

    /// Hard-delete many non-Production tenants in one statement (the weekly
    /// cleanup worker). Cascades wipe each tenant's scoped rows.
    pub async fn delete_many(conn: &mut PgConn, ids: &[TenantId]) -> DbResult<usize> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        diesel::delete(
            t_dsl::tenant
                .filter(t_dsl::id.eq_any(ids))
                .filter(t_dsl::environment.ne(TenantEnvironmentEnum::Production)),
        )
        .execute(conn)
        .await
        .attach("Error while deleting tenants")
        .into_db_result()
    }

    /// Up to `limit` ids of tenants pending deletion since before `deleted_before` (the
    /// cleanup worker's work list). The worker drains in batches, re-querying until fewer
    /// than `limit` come back.
    pub async fn list_ids_pending_deletion(
        conn: &mut PgConn,
        deleted_before: chrono::NaiveDateTime,
        limit: i64,
    ) -> DbResult<Vec<TenantId>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        t_dsl::tenant
            .filter(t_dsl::status.eq(TenantStatusEnum::PendingDeletion))
            .filter(t_dsl::archived_at.lt(deleted_before))
            .select(t_dsl::id)
            .limit(limit)
            .get_results(conn)
            .await
            .attach("Error while listing tenants marked for deletion")
            .into_db_result()
    }

    /// The organization's tenants pending deletion since `deleted_after`.
    pub async fn list_pending_deletion_by_organization_id(
        conn: &mut PgConn,
        organization_id: OrganizationId,
        deleted_after: chrono::NaiveDateTime,
    ) -> DbResult<Vec<TenantRow>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        t_dsl::tenant
            .filter(t_dsl::organization_id.eq(organization_id))
            .filter(t_dsl::status.eq(TenantStatusEnum::PendingDeletion))
            .filter(t_dsl::archived_at.gt(deleted_after))
            .order(t_dsl::archived_at.desc())
            .select(TenantRow::as_select())
            .get_results(conn)
            .await
            .attach("Error while listing tenants pending deletion")
            .into_db_result()
    }

    /// Set `last_active_at = now`, but only if it is unset or older than
    /// `stale_before` — bounds writes to at most one per staleness window.
    pub async fn touch_activity(
        conn: &mut PgConn,
        tenant_id: TenantId,
        now: chrono::NaiveDateTime,
        stale_before: chrono::NaiveDateTime,
    ) -> DbResult<usize> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(t_dsl::tenant.filter(t_dsl::id.eq(tenant_id)))
            .filter(
                t_dsl::last_active_at
                    .is_null()
                    .or(t_dsl::last_active_at.lt(stale_before)),
            )
            .set(t_dsl::last_active_at.eq(now));

        query
            .execute(conn)
            .await
            .attach("Error while touching tenant activity")
            .into_db_result()
    }

    pub async fn list_tenant_currencies_with_customer_count(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Vec<(String, u64)>> {
        use crate::schema::customer::dsl as c_dsl;
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let currency_stats: Vec<(String, i64)> = c_dsl::customer
            .filter(c_dsl::tenant_id.eq(tenant_id))
            .filter(c_dsl::currency.is_not_null())
            .group_by(c_dsl::currency)
            .select((
                diesel::NullableExpressionMethods::assume_not_null(c_dsl::currency),
                diesel::dsl::count_star().into_sql::<diesel::sql_types::BigInt>(),
            ))
            .get_results(conn)
            .await
            .attach("Error while fetching tenants by user_id")
            .into_db_result()?;

        let available_currencies: Vec<Option<String>> = t_dsl::tenant
            .filter(t_dsl::id.eq(tenant_id))
            .select(t_dsl::available_currencies)
            .first(conn)
            .await
            .attach("Error while fetching tenants by user_id")
            .into_db_result()?;

        // merge the two lists
        let result: Vec<(String, u64)> = available_currencies
            .into_iter()
            .filter_map(|currency| {
                currency.map(|currency| {
                    let count = currency_stats
                        .iter()
                        .find(|(c, _)| c == &currency)
                        .map_or(0, |(_, count)| *count as u64);
                    (currency, count)
                })
            })
            .collect();

        Ok(result)
    }

    pub async fn list_tenant_currencies(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Vec<String>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let result: Vec<Option<String>> = t_dsl::tenant
            .filter(t_dsl::id.eq(tenant_id))
            .select(t_dsl::available_currencies)
            .first(conn)
            .await
            .attach("Error while fetching tenants by user_id")
            .into_db_result()?;

        Ok(result.into_iter().flatten().collect())
    }

    pub async fn update_available_currencies(
        conn: &mut PgConn,
        tenant_id: TenantId,
        new_currencies: Vec<String>,
    ) -> DbResult<Vec<String>> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        // TODO : commented out as we transition to invoicing-entity default currency
        // Get current currencies and their usage counts in a single query
        // let currency_stats: Vec<(String, i64)> = c_dsl::customer
        //     .filter(c_dsl::tenant_id.eq(tenant_id))
        //     .group_by(c_dsl::currency)
        //     .select((
        //         c_dsl::currency,
        //         diesel::dsl::count_star().into_sql::<diesel::sql_types::BigInt>(),
        //     ))
        //     .get_results(conn)
        //     .await
        //     .attach("Error while fetching tenant currency usage")
        //     .into_db_result()?;
        //
        // // Check if any currency in use is being removed
        // for (currency, count) in &currency_stats {
        //     if !new_currencies.contains(currency) {
        //         return Err(DatabaseErrorContainer::from(DatabaseError::CheckViolation(
        //             format!(
        //                 "Cannot remove currency {currency} as it is being used by {count} customers"
        //             ),
        //         )));
        //     }
        // }

        // Convert to expected format for available_currencies field
        let new_currencies_option: Vec<Option<String>> =
            new_currencies.clone().into_iter().map(Some).collect();

        // Update tenant record
        diesel::update(t_dsl::tenant.filter(t_dsl::id.eq(tenant_id)))
            .set(t_dsl::available_currencies.eq(&new_currencies_option))
            .execute(conn)
            .await
            .attach("Error while updating tenant currencies")
            .into_db_result()?;

        Ok(new_currencies)
    }

    pub async fn add_currency_if_missing(
        conn: &mut PgConn,
        tenant_id: TenantId,
        currency: String,
    ) -> DbResult<()> {
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        let current: Vec<Option<String>> = t_dsl::tenant
            .filter(t_dsl::id.eq(tenant_id))
            .select(t_dsl::available_currencies)
            .first(conn)
            .await
            .attach("Error while fetching tenant currencies")
            .into_db_result()?;

        if !current
            .iter()
            .any(|c| c.as_deref().is_some() && c.as_deref().unwrap() == currency)
        {
            let mut updated = current;
            updated.push(Some(currency));

            diesel::update(t_dsl::tenant.filter(t_dsl::id.eq(tenant_id)))
                .set(t_dsl::available_currencies.eq(&updated))
                .execute(conn)
                .await
                .attach("Error while updating tenant currencies")
                .into_db_result()?;
        }
        Ok(())
    }
}

impl TenantRowPatch {
    pub async fn update(&self, conn: &mut PgConn, tenant_id: TenantId) -> DbResult<TenantRow> {
        use crate::schema::tenant::dsl::{id, tenant};
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(tenant.filter(id.eq(tenant_id)))
            .set(self)
            .returning(TenantRow::as_select());

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while updating tenant")
            .into_db_result()
    }
}

#[derive(diesel::QueryableByName)]
struct DocumentTestModeRow {
    #[diesel(sql_type = diesel::sql_types::Bool)]
    test_mode: bool,
}

/// A tenant whose payment credentials don't match its environment.
#[derive(Debug, diesel::QueryableByName)]
pub struct GatewayEnvironmentMismatchRow {
    #[diesel(sql_type = diesel::sql_types::Uuid)]
    pub tenant_id: TenantId,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub tenant_name: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub environment: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub connectors: String,
}

impl TenantRow {
    /// Whether a document prints the test mark. A finalized invoice, and a credit note through
    /// its invoice, keep the environment the invoice was finalized in (none before the upgrade
    /// had a mark); anything else (drafts, previews, no invoice) follows the tenant as it is now.
    pub async fn document_test_mode(
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_id: Option<common_domain::ids::InvoiceId>,
    ) -> DbResult<bool> {
        use common_domain::ids::BaseId;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "SELECT NOT (t.documents_as_production OR COALESCE( \
                 (SELECT COALESCE(i.production_revenue, TRUE) \
                    FROM invoice i \
                   WHERE i.id = $2 AND i.tenant_id = t.id AND i.finalized_at IS NOT NULL), \
                 t.environment = 'PRODUCTION')) AS test_mode \
             FROM tenant t WHERE t.id = $1",
        )
        .bind::<diesel::sql_types::Uuid, _>(tenant_id.as_uuid())
        .bind::<diesel::sql_types::Nullable<diesel::sql_types::Uuid>, _>(
            invoice_id.map(|id| id.as_uuid()),
        )
        .get_result::<DocumentTestModeRow>(conn)
        .await
        .map(|row| row.test_mode)
        .attach("Error while reading the test mode of a document")
        .into_db_result()
    }

    /// Tenants of one kind of mismatch, for the startup log: non-production tenants kept on the
    /// previous document behaviour since the upgrade, with their live credentials if any (an empty
    /// `connectors`), and production tenants on test credentials.
    pub async fn list_gateway_environment_mismatches(
        conn: &mut PgConn,
        live_outside_production: bool,
    ) -> DbResult<Vec<GatewayEnvironmentMismatchRow>> {
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "SELECT t.id AS tenant_id, t.name AS tenant_name, t.environment::text AS environment, \
                    COALESCE(string_agg(c.alias, ', ' ORDER BY c.alias), '') AS connectors \
             FROM tenant t \
             LEFT JOIN connector c ON c.tenant_id = t.id \
              AND c.connector_type = 'PAYMENT_PROVIDER' AND c.provider <> 'MOCK' \
              AND c.status IN ('ACTIVE', 'DISABLED') \
              AND CASE WHEN $1 \
                    THEN COALESCE((c.account ->> 'livemode')::boolean, TRUE) \
                    ELSE (c.account ->> 'livemode')::boolean IS FALSE \
                  END \
             WHERE t.archived_at IS NULL \
               AND CASE WHEN $1 \
                     THEN t.documents_as_production AND t.environment <> 'PRODUCTION' \
                     ELSE t.environment = 'PRODUCTION' \
                   END \
             GROUP BY t.id, t.name, t.environment \
             HAVING $1 OR count(c.id) > 0 \
             ORDER BY t.name",
        )
        .bind::<diesel::sql_types::Bool, _>(live_outside_production)
        .load(conn)
        .await
        .attach("Error while listing tenants whose payment credentials don't match them")
        .into_db_result()
    }
}

#[derive(diesel::QueryableByName)]
struct CountRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    n: i64,
}

/// An invoicing entity numbering like one of another tenant of the organization issuing real
/// documents (production, or kept unmarked at the upgrade).
#[derive(Debug, diesel::QueryableByName)]
pub struct SharedNumberingRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub legal_name: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub invoice_number_pattern: String,
    #[diesel(sql_type = diesel::sql_types::Text)]
    pub other_tenant: String,
    /// Both carry this VAT number: the same seller for sure. Otherwise only their legal names
    /// match, as two entities left at their defaults do.
    #[diesel(sql_type = diesel::sql_types::Bool)]
    pub same_vat_number: bool,
}

impl TenantRow {
    /// The organization's live production tenants but `except`, counted with the organization
    /// row locked until the transaction ends: two promotions can't both pass on one count.
    pub async fn lock_and_count_production(
        conn: &mut PgConn,
        organization_id: OrganizationId,
        except: Option<TenantId>,
    ) -> DbResult<i64> {
        use common_domain::ids::BaseId;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query("SELECT 1 FROM organization WHERE id = $1 FOR NO KEY UPDATE")
            .bind::<diesel::sql_types::Uuid, _>(organization_id.as_uuid())
            .execute(conn)
            .await
            .attach("Error while locking the organization")
            .into_db_result()?;
        diesel::sql_query(
            "SELECT count(*) AS n FROM tenant \
             WHERE organization_id = $1 AND environment = 'PRODUCTION' AND archived_at IS NULL \
               AND id IS DISTINCT FROM $2",
        )
        .bind::<diesel::sql_types::Uuid, _>(organization_id.as_uuid())
        .bind::<diesel::sql_types::Nullable<diesel::sql_types::Uuid>, _>(
            except.map(|id| id.as_uuid()),
        )
        .get_result::<CountRow>(conn)
        .await
        .map(|row| row.n)
        .attach("Error while counting production tenants")
        .into_db_result()
    }

    /// As [`Self::lock_and_count_production`], for the development, QA, staging and demo tenants.
    pub async fn lock_and_count_workspace(
        conn: &mut PgConn,
        organization_id: OrganizationId,
        except: Option<TenantId>,
    ) -> DbResult<i64> {
        use common_domain::ids::BaseId;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query("SELECT 1 FROM organization WHERE id = $1 FOR NO KEY UPDATE")
            .bind::<diesel::sql_types::Uuid, _>(organization_id.as_uuid())
            .execute(conn)
            .await
            .attach("Error while locking the organization")
            .into_db_result()?;
        diesel::sql_query(
            "SELECT count(*) AS n FROM tenant \
             WHERE organization_id = $1 AND archived_at IS NULL \
               AND environment IN ('DEVELOPMENT', 'QA', 'STAGING', 'DEMO') \
               AND id IS DISTINCT FROM $2",
        )
        .bind::<diesel::sql_types::Uuid, _>(organization_id.as_uuid())
        .bind::<diesel::sql_types::Nullable<diesel::sql_types::Uuid>, _>(
            except.map(|id| id.as_uuid()),
        )
        .get_result::<CountRow>(conn)
        .await
        .map(|row| row.n)
        .attach("Error while counting workspace tenants")
        .into_db_result()
    }

    /// An invoicing entity of `tenant_id` issuing for the same seller (VAT number, else legal
    /// name) with the same invoice number pattern as one of another tenant of its organization
    /// issuing real documents: both would issue the same numbers. Same VAT number first.
    pub async fn shared_numbering(
        conn: &mut PgConn,
        tenant_id: TenantId,
    ) -> DbResult<Option<SharedNumberingRow>> {
        use common_domain::ids::BaseId;
        use diesel::OptionalExtension;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query(
            "SELECT e.legal_name, e.invoice_number_pattern, ot.name AS other_tenant, \
                    COALESCE(NULLIF(btrim(e.vat_number), '') = NULLIF(btrim(o.vat_number), ''), FALSE) \
                      AS same_vat_number \
             FROM invoicing_entity e \
             JOIN tenant t ON t.id = e.tenant_id \
             JOIN tenant ot ON ot.organization_id = t.organization_id AND ot.id <> t.id \
                           AND (ot.environment = 'PRODUCTION' OR ot.documents_as_production) \
                           AND ot.archived_at IS NULL \
             JOIN invoicing_entity o ON o.tenant_id = ot.id \
                           AND o.invoice_number_pattern = e.invoice_number_pattern \
                           AND COALESCE(NULLIF(btrim(o.vat_number), ''), o.legal_name) \
                             = COALESCE(NULLIF(btrim(e.vat_number), ''), e.legal_name) \
             WHERE e.tenant_id = $1 \
             ORDER BY same_vat_number DESC, e.legal_name LIMIT 1",
        )
        .bind::<diesel::sql_types::Uuid, _>(tenant_id.as_uuid())
        .get_result::<SharedNumberingRow>(conn)
        .await
        .optional()
        .attach("Error while comparing invoice numberings")
        .into_db_result()
    }
}
