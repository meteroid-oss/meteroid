use crate::enums::SandboxSeedStatusEnum;
use crate::errors::IntoDbResult;
use crate::sandbox_seed::SandboxSeedRow;
use crate::{DbResult, PgConn};
use common_domain::ids::{OrganizationId, TenantId};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl SandboxSeedRow {
    /// Marks the seed of `tenant_id` from `template` at `version` started by the caller; a re-run
    /// starts it over.
    pub async fn start(
        conn: &mut PgConn,
        tenant_id: TenantId,
        template: &str,
        version: i32,
    ) -> DbResult<()> {
        Self::upsert(conn, tenant_id, template, version, true).await
    }

    /// Queues the seed of `tenant_id` from `template` at `version`, for a worker to claim.
    pub async fn queue(
        conn: &mut PgConn,
        tenant_id: TenantId,
        template: &str,
        version: i32,
    ) -> DbResult<()> {
        Self::upsert(conn, tenant_id, template, version, false).await
    }

    async fn upsert(
        conn: &mut PgConn,
        tenant_id: TenantId,
        template: &str,
        version: i32,
        claimed: bool,
    ) -> DbResult<()> {
        use crate::schema::sandbox_seed::dsl as s;

        let now = common_clock::wall().naive_utc();
        let claimed_at = claimed.then_some(now);
        let query = diesel::insert_into(s::sandbox_seed)
            .values((
                s::tenant_id.eq(tenant_id),
                s::status.eq(SandboxSeedStatusEnum::InProgress),
                s::template.eq(template),
                s::template_version.eq(version),
                s::claimed_at.eq(claimed_at),
            ))
            .on_conflict(s::tenant_id)
            .do_update()
            .set((
                s::status.eq(SandboxSeedStatusEnum::InProgress),
                s::failure_reason.eq(None::<String>),
                s::started_at.eq(now),
                s::finished_at.eq(None::<chrono::NaiveDateTime>),
                s::template.eq(template),
                s::template_version.eq(version),
                s::claimed_at.eq(claimed_at),
            ));
        let query = crate::debug_sql(query);
        query
            .execute(conn)
            .await
            .attach("Error while starting a sandbox seed")
            .into_db_result()
            .map(|_| ())
    }

    /// Claims up to `limit` queued seeds, oldest first, for the caller to run. Returns each
    /// tenant with the template to seed it from.
    pub async fn claim_queued(
        conn: &mut PgConn,
        limit: i64,
    ) -> DbResult<Vec<(TenantId, Option<String>)>> {
        #[derive(diesel::QueryableByName)]
        struct Claimed {
            #[diesel(sql_type = diesel::sql_types::Uuid)]
            tenant_id: TenantId,
            #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
            template: Option<String>,
        }

        let rows = diesel::sql_query(
            "UPDATE sandbox_seed SET claimed_at = $1 \
             WHERE tenant_id IN ( \
                 SELECT tenant_id FROM sandbox_seed \
                 WHERE status = 'IN_PROGRESS' AND claimed_at IS NULL \
                 ORDER BY started_at \
                 FOR UPDATE SKIP LOCKED LIMIT $2 \
             ) \
             RETURNING tenant_id, template",
        )
        .bind::<diesel::sql_types::Timestamp, _>(common_clock::wall().naive_utc())
        .bind::<diesel::sql_types::BigInt, _>(limit)
        .load::<Claimed>(conn)
        .await
        .attach("Error while claiming queued sandbox seeds")
        .into_db_result()?;
        Ok(rows
            .into_iter()
            .map(|r| (r.tenant_id, r.template))
            .collect())
    }

    /// Closes the running seed of `tenant_id`: completed, or failed with a reason. False when no
    /// seed of it was running.
    pub async fn finish(
        conn: &mut PgConn,
        tenant_id: TenantId,
        failure_reason: Option<String>,
    ) -> DbResult<bool> {
        use crate::schema::sandbox_seed::dsl as s;

        let status = if failure_reason.is_some() {
            SandboxSeedStatusEnum::Failed
        } else {
            SandboxSeedStatusEnum::Completed
        };
        let query = diesel::update(s::sandbox_seed)
            .filter(s::tenant_id.eq(tenant_id))
            .filter(s::status.eq(SandboxSeedStatusEnum::InProgress))
            .set((
                s::status.eq(status),
                s::failure_reason.eq(failure_reason),
                s::finished_at.eq(common_clock::wall().naive_utc()),
            ));
        let query = crate::debug_sql(query);
        query
            .execute(conn)
            .await
            .attach("Error while finishing a sandbox seed")
            .into_db_result()
            .map(|updated| updated > 0)
    }

    /// Fails every seed still running an hour after it was claimed, far longer than any seed takes:
    /// the process running it is gone. Queued seeds wait. Returns their tenants.
    pub async fn fail_interrupted(
        conn: &mut PgConn,
        failure_reason: &str,
    ) -> DbResult<Vec<TenantId>> {
        use crate::schema::sandbox_seed::dsl as s;

        let query = diesel::update(s::sandbox_seed)
            .filter(s::status.eq(SandboxSeedStatusEnum::InProgress))
            .filter(s::claimed_at.lt(common_clock::wall().naive_utc() - chrono::Duration::hours(1)))
            .set((
                s::status.eq(SandboxSeedStatusEnum::Failed),
                s::failure_reason.eq(failure_reason),
                s::finished_at.eq(common_clock::wall().naive_utc()),
            ))
            .returning(s::tenant_id);
        let query = crate::debug_sql(query);
        query
            .get_results(conn)
            .await
            .attach("Error while failing interrupted sandbox seeds")
            .into_db_result()
    }

    /// The tenants among `tenant_ids` whose seed is still running.
    pub async fn seeding_among(
        conn: &mut PgConn,
        tenant_ids: &[TenantId],
    ) -> DbResult<Vec<TenantId>> {
        use crate::schema::sandbox_seed::dsl as s;

        if tenant_ids.is_empty() {
            return Ok(Vec::new());
        }
        let query = s::sandbox_seed
            .filter(s::tenant_id.eq_any(tenant_ids))
            .filter(s::status.eq(SandboxSeedStatusEnum::InProgress))
            .select(s::tenant_id);
        let query = crate::debug_sql(query);
        query
            .load(conn)
            .await
            .attach("Error while listing seeding sandboxes")
            .into_db_result()
    }

    /// Whether an active tenant of the organization was seeded from `template` at `version`.
    pub async fn organization_has_edition(
        conn: &mut PgConn,
        organization_id: OrganizationId,
        template: &str,
        version: i32,
    ) -> DbResult<bool> {
        use crate::schema::sandbox_seed::dsl as s;
        use crate::schema::tenant::dsl as t;

        let query = diesel::select(diesel::dsl::exists(
            s::sandbox_seed
                .inner_join(t::tenant)
                .filter(t::organization_id.eq(organization_id))
                .filter(t::archived_at.is_null())
                .filter(s::template.eq(template))
                .filter(s::template_version.eq(version)),
        ));
        let query = crate::debug_sql(query);
        query
            .get_result(conn)
            .await
            .attach("Error while looking for a sandbox edition")
            .into_db_result()
    }

    pub async fn find(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<Option<SandboxSeedRow>> {
        use crate::schema::sandbox_seed::dsl as s;

        let query = s::sandbox_seed
            .filter(s::tenant_id.eq(tenant_id))
            .select(SandboxSeedRow::as_select());
        let query = crate::debug_sql(query);
        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a sandbox seed")
            .into_db_result()
    }
}

/// A seeded Sandbox's signatures dated before what they started: a subscription signed a week
/// before it started, a pending cancellation given twelve days' notice, never later than now.
pub async fn backdate_sandbox_signatures(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<()> {
    use diesel::sql_types;

    diesel::sql_query(
        r#"
        UPDATE subscription
        SET created_at = LEAST(created_at, (COALESCE(billing_start_date, start_date) - 7)::timestamp)
        WHERE tenant_id = $1
        "#,
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .execute(conn)
    .await
    .attach("Error while backdating sandbox subscriptions")
    .into_db_result()?;
    diesel::sql_query(
        r#"
        UPDATE subscription_ending e
        SET created_at = LEAST(e.created_at, e.at - interval '12 days'),
            requested_at = LEAST(e.requested_at, e.at - interval '12 days')
        FROM subscription s
        WHERE e.tenant_id = $1 AND e.kind = 'CANCEL' AND s.id = e.subscription_id
          AND s.status NOT IN ('CANCELLED', 'COMPLETED', 'ABORTED')
        "#,
    )
    .bind::<sql_types::Uuid, _>(tenant_id)
    .execute(conn)
    .await
    .attach("Error while backdating sandbox cancellations")
    .into_db_result()
    .map(|_| ())
}
