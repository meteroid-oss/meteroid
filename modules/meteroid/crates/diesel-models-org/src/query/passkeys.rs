use crate::errors::IntoDbResult;
use crate::passkeys::{UserPasskeyRow, WebauthnChallengeRow};
use crate::{DbResult, PgConn};

use chrono::{DateTime, Utc};
use common_domain::ids::UserId;
use diesel::prelude::ExpressionMethods;
use diesel::{OptionalExtension, QueryDsl, SelectableHelper};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;
use uuid::Uuid;

impl UserPasskeyRow {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<UserPasskeyRow> {
        use crate::schema::user_passkey::dsl as d;

        let query = diesel::insert_into(d::user_passkey)
            .values(self)
            .returning(UserPasskeyRow::as_returning());
        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .attach("Error while inserting passkey")
            .into_db_result()
    }

    pub async fn list_by_user(conn: &mut PgConn, user_id: UserId) -> DbResult<Vec<UserPasskeyRow>> {
        use crate::schema::user_passkey::dsl as d;

        let query = d::user_passkey
            .filter(d::user_id.eq(user_id))
            .order(d::created_at.asc())
            .select(UserPasskeyRow::as_select());
        let query = crate::debug_sql(query);

        query
            .get_results(conn)
            .await
            .attach("Error while listing passkeys")
            .into_db_result()
    }

    pub async fn find_by_credential_id(
        conn: &mut PgConn,
        credential_id: &[u8],
    ) -> DbResult<Option<UserPasskeyRow>> {
        use crate::schema::user_passkey::dsl as d;

        let query = d::user_passkey
            .filter(d::credential_id.eq(credential_id))
            .select(UserPasskeyRow::as_select());
        let query = crate::debug_sql(query);

        query
            .first(conn)
            .await
            .optional()
            .attach("Error while finding passkey by credential id")
            .into_db_result()
    }

    pub async fn record_use(
        conn: &mut PgConn,
        id: Uuid,
        credential: serde_json::Value,
        now: DateTime<Utc>,
    ) -> DbResult<()> {
        use crate::schema::user_passkey::dsl as d;

        let query = diesel::update(d::user_passkey)
            .filter(d::id.eq(id))
            .set((d::credential.eq(credential), d::last_used_at.eq(now)));
        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while recording passkey use")
            .into_db_result()
    }

    pub async fn rename(
        conn: &mut PgConn,
        user_id: UserId,
        id: Uuid,
        name: &str,
    ) -> DbResult<Option<UserPasskeyRow>> {
        use crate::schema::user_passkey::dsl as d;

        let query = diesel::update(d::user_passkey)
            .filter(d::id.eq(id))
            .filter(d::user_id.eq(user_id))
            .set(d::name.eq(name))
            .returning(UserPasskeyRow::as_returning());
        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .optional()
            .attach("Error while renaming passkey")
            .into_db_result()
    }

    pub async fn delete(
        conn: &mut PgConn,
        user_id: UserId,
        id: Uuid,
    ) -> DbResult<Option<UserPasskeyRow>> {
        use crate::schema::user_passkey::dsl as d;

        let query = diesel::delete(d::user_passkey)
            .filter(d::id.eq(id))
            .filter(d::user_id.eq(user_id))
            .returning(UserPasskeyRow::as_returning());
        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .optional()
            .attach("Error while deleting passkey")
            .into_db_result()
    }

    pub async fn delete_all_for_user(conn: &mut PgConn, user_id: UserId) -> DbResult<usize> {
        use crate::schema::user_passkey::dsl as d;

        let query = diesel::delete(d::user_passkey).filter(d::user_id.eq(user_id));
        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while deleting passkeys")
            .into_db_result()
    }
}

impl WebauthnChallengeRow {
    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<()> {
        use crate::schema::webauthn_challenge::dsl as d;

        let query = diesel::insert_into(d::webauthn_challenge).values(self);
        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .map(|_| ())
            .attach("Error while inserting webauthn challenge")
            .into_db_result()
    }

    /// Deletes the challenge and returns it if it is still open. Of concurrent callers only one
    /// gets it back.
    pub async fn consume(
        conn: &mut PgConn,
        id: Uuid,
        kind: &str,
        now: DateTime<Utc>,
    ) -> DbResult<Option<WebauthnChallengeRow>> {
        use crate::schema::webauthn_challenge::dsl as d;

        let query = diesel::delete(d::webauthn_challenge)
            .filter(d::id.eq(id))
            .filter(d::kind.eq(kind))
            .filter(d::expires_at.gt(now))
            .returning(WebauthnChallengeRow::as_returning());
        let query = crate::debug_sql(query);

        query
            .get_result(conn)
            .await
            .optional()
            .attach("Error while consuming webauthn challenge")
            .into_db_result()
    }

    pub async fn delete_expired(conn: &mut PgConn, now: DateTime<Utc>) -> DbResult<usize> {
        use crate::schema::webauthn_challenge::dsl as d;

        let query = diesel::delete(d::webauthn_challenge).filter(d::expires_at.le(now));
        let query = crate::debug_sql(query);

        query
            .execute(conn)
            .await
            .attach("Error while deleting expired webauthn challenges")
            .into_db_result()
    }
}
