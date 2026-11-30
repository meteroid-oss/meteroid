use crate::api_tokens::{ApiTokenRow, ApiTokenRowNew, ApiTokenValidationRow, PublishableKeyRow};
use crate::enums::{ApiTokenKindEnum, TenantStatusEnum};
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};
use common_domain::ids::{ApiTokenId, BaseId, TenantId};
use diesel::{ExpressionMethods, JoinOnDsl, QueryDsl, SelectableHelper};
use error_stack::ResultExt;

impl ApiTokenRowNew {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<ApiTokenRow> {
        use crate::schema::api_token::dsl::api_token;
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::insert_into(api_token).values(self);

        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting api token")
            .into_db_result()
    }
}

impl ApiTokenRow {
    pub async fn find_by_ids(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
        ids: &[ApiTokenId],
    ) -> DbResult<Vec<ApiTokenRow>> {
        use crate::schema::api_token::dsl::{api_token, id, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        if ids.is_empty() {
            return Ok(vec![]);
        }
        api_token
            .filter(tenant_id.eq(param_tenant_id))
            .filter(id.eq_any(ids))
            .get_results(conn)
            .await
            .attach("Error while fetching api tokens by ids")
            .into_db_result()
    }

    /// The key of this id, whatever its tenant.
    pub async fn find_by_id(
        conn: &mut PgConn,
        param_id: ApiTokenId,
    ) -> DbResult<Option<ApiTokenRow>> {
        use crate::schema::api_token::dsl::{api_token, id};
        use diesel::OptionalExtension;
        use diesel_models_core::run::RunQueryDsl;

        api_token
            .filter(id.eq(param_id))
            .first(conn)
            .await
            .optional()
            .attach("Error while fetching an api token by id")
            .into_db_result()
    }

    pub async fn find_by_tenant_id(
        conn: &mut PgConn,
        param_tenant_id: TenantId,
    ) -> DbResult<Vec<ApiTokenRow>> {
        use crate::schema::api_token::dsl::{api_token, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        let query = api_token.filter(tenant_id.eq(param_tenant_id));

        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while fetching api tokens by tenant id")
            .into_db_result()
    }

    /// Stamps usage timestamps; debounced by the auth-layer validation caches.
    pub async fn record_usage(
        conn: &mut PgConn,
        param_id: &ApiTokenId,
        used_at: chrono::NaiveDateTime,
    ) -> DbResult<usize> {
        use crate::schema::api_token::dsl::{api_token, first_used_at, id, last_used_at};
        use diesel::NullableExpressionMethods;
        use diesel_models_core::run::RunQueryDsl;

        diesel::define_sql_function! {
            #[sql_name = "COALESCE"]
            fn coalesce_ts(x: diesel::sql_types::Nullable<diesel::sql_types::Timestamp>, y: diesel::sql_types::Timestamp) -> diesel::sql_types::Timestamp;
        }

        let query = diesel::update(api_token.filter(id.eq(param_id))).set((
            last_used_at.eq(used_at),
            first_used_at.eq(coalesce_ts(first_used_at, used_at).nullable()),
        ));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while recording api token usage")
            .into_db_result()
    }

    /// Expires a rolled key at `old_expires_at` and points it at the key replacing it; 0 when it
    /// was already replaced.
    pub async fn mark_replaced(
        conn: &mut PgConn,
        param_id: &ApiTokenId,
        param_tenant_id: TenantId,
        new_id: ApiTokenId,
        old_expires_at: chrono::NaiveDateTime,
    ) -> DbResult<usize> {
        use crate::schema::api_token::dsl::{api_token, expires_at, id, replaced_by_id, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::update(
            api_token
                .filter(id.eq(param_id))
                .filter(tenant_id.eq(param_tenant_id))
                .filter(replaced_by_id.is_null()),
        )
        .set((expires_at.eq(old_expires_at), replaced_by_id.eq(new_id)));

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while marking api token replaced")
            .into_db_result()
    }

    /// Tells every process to forget the tenant's cached keys once the transaction commits.
    pub async fn notify_changed(
        conn: &mut PgConn,
        channel: &str,
        param_tenant_id: TenantId,
    ) -> DbResult<()> {
        use diesel::sql_types::Text;
        use diesel_models_core::run::RunQueryDsl;

        diesel::sql_query("SELECT pg_notify($1, $2)")
            .bind::<Text, _>(channel)
            .bind::<Text, _>(param_tenant_id.as_uuid().to_string())
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while notifying an api token change")
            .into_db_result()
    }

    pub async fn delete_by_id(
        conn: &mut PgConn,
        param_id: &ApiTokenId,
        param_tenant_id: TenantId,
    ) -> DbResult<usize> {
        use crate::schema::api_token::dsl::{api_token, id, tenant_id};
        use diesel_models_core::run::RunQueryDsl;

        let query = diesel::delete(
            api_token
                .filter(id.eq(param_id))
                .filter(tenant_id.eq(param_tenant_id)),
        );

        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while deleting api token by id")
            .into_db_result()
    }
}

impl ApiTokenValidationRow {
    pub async fn find_by_id(
        conn: &mut PgConn,
        api_token_id: &ApiTokenId,
    ) -> DbResult<ApiTokenValidationRow> {
        use crate::schema::api_token::dsl as at_dsl;
        use crate::schema::tenant::dsl as t_dsl;
        use diesel_models_core::run::RunQueryDsl;

        // A publishable key never validates as a secret one, whatever the path reading it.
        let query = at_dsl::api_token
            .inner_join(t_dsl::tenant.on(t_dsl::id.eq(at_dsl::tenant_id)))
            .filter(at_dsl::id.eq(api_token_id))
            .filter(at_dsl::kind.eq(ApiTokenKindEnum::Secret))
            .filter(t_dsl::status.ne_all([
                TenantStatusEnum::MarkedForDeletion,
                TenantStatusEnum::PendingDeletion,
            ]))
            .select(ApiTokenValidationRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .attach("Error while fetching api token by id")
            .into_db_result()
    }
}

impl PublishableKeyRow {
    /// The publishable key of this id, none for a secret key, an unknown id or a tenant being
    /// deleted.
    pub async fn find_by_id(
        conn: &mut PgConn,
        api_token_id: &ApiTokenId,
    ) -> DbResult<Option<PublishableKeyRow>> {
        use crate::schema::api_token::dsl as at_dsl;
        use crate::schema::tenant::dsl as t_dsl;
        use diesel::OptionalExtension;
        use diesel_models_core::run::RunQueryDsl;

        let query = at_dsl::api_token
            .inner_join(t_dsl::tenant.on(t_dsl::id.eq(at_dsl::tenant_id)))
            .filter(at_dsl::id.eq(api_token_id))
            .filter(at_dsl::kind.eq(ApiTokenKindEnum::Publishable))
            .filter(t_dsl::status.ne_all([
                TenantStatusEnum::MarkedForDeletion,
                TenantStatusEnum::PendingDeletion,
            ]))
            .select(PublishableKeyRow::as_select());

        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .optional()
            .attach("Error while fetching publishable key by id")
            .into_db_result()
    }
}
