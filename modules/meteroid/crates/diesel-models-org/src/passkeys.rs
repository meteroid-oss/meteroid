use chrono::{DateTime, Utc};
use common_domain::ids::UserId;
use diesel::{Insertable, Queryable, Selectable};
use uuid::Uuid;

#[derive(Queryable, Selectable, Insertable, Debug, Clone)]
#[diesel(table_name = crate::schema::user_passkey)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct UserPasskeyRow {
    pub id: Uuid,
    pub user_id: UserId,
    pub name: String,
    pub credential_id: Vec<u8>,
    pub credential: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

#[derive(Queryable, Selectable, Insertable, Debug, Clone)]
#[diesel(table_name = crate::schema::webauthn_challenge)]
#[cfg_attr(diesel_backend_check, diesel(check_for_backend(diesel::pg::Pg)))]
pub struct WebauthnChallengeRow {
    pub id: Uuid,
    pub user_id: Option<UserId>,
    pub kind: String,
    pub state: serde_json::Value,
    pub expires_at: DateTime<Utc>,
}
