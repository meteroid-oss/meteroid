use chrono::{DateTime, Utc};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct Passkey {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

impl From<diesel_models::passkeys::UserPasskeyRow> for Passkey {
    fn from(row: diesel_models::passkeys::UserPasskeyRow) -> Self {
        Passkey {
            id: row.id,
            name: row.name,
            created_at: row.created_at,
            last_used_at: row.last_used_at,
        }
    }
}

/// A started WebAuthn ceremony: the browser answers `options_json`, and the answer is sent back
/// with `challenge_id`.
#[derive(Clone, Debug)]
pub struct PasskeyCeremony {
    pub challenge_id: Uuid,
    /// `PublicKeyCredentialCreationOptionsJSON` or `PublicKeyCredentialRequestOptionsJSON`.
    pub options_json: String,
}

#[derive(Clone, Debug)]
pub struct PasskeyRegistered {
    pub passkey: Passkey,
    /// Issued with the first second factor of the account, shown once.
    pub recovery_codes: Vec<String>,
}

/// How a pending MFA challenge can be answered.
#[derive(Clone, Debug)]
pub struct MfaChallengeMethods {
    pub totp_enabled: bool,
    pub passkey: Option<PasskeyCeremony>,
}

pub const PASSKEY_NAME_MAX_LEN: usize = 64;

pub fn normalize_passkey_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && name.chars().count() <= PASSKEY_NAME_MAX_LEN).then(|| name.to_string())
}
