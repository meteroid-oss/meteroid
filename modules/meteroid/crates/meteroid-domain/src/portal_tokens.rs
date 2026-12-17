use crate::StoreResult;
use crate::errors::StoreError;
use crate::jwt_claims::{ClientClaims, PortalScope, ResourceAccess};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use common_domain::ids::{BaseId, PortalTokenId, TenantId};
use diesel_models::enums::PortalResourceKindEnum;
use diesel_models::portal_tokens::PortalTokenRow;
use hmac::{Hmac, KeyInit, Mac};
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The portal tells an expired link (recoverable) from an invalid one by this message.
pub const PORTAL_LINK_EXPIRED: &str = "Portal link expired";
const DERIVATION_LABEL: &[u8] = b"meteroid.portal-token.v1:";
const TOKEN_LEN: usize = 32;

/// A link handed out (minted or reused) stays usable at least this long.
pub fn min_link_validity() -> Duration {
    Duration::days(10)
}

/// Told apart from legacy JWTs by shape: those are longer and carry dots.
pub fn is_portal_token(token: &str) -> bool {
    token.len() == TOKEN_LEN
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The secret is re-derivable from the row id, so a live link can be handed out again
/// without storing it. After a key rotation old links still resolve (by stored hash) but
/// stop being reused.
pub fn derive_portal_token(key: &SecretString, id: PortalTokenId) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.expose_secret().as_bytes()).expect("any key length");
    mac.update(DERIVATION_LABEL);
    mac.update(id.as_uuid().as_bytes());
    let digest = mac.finalize().into_bytes();
    URL_SAFE_NO_PAD.encode(&digest[..TOKEN_LEN * 3 / 4])
}

const MERCHANT_RETURN_LABEL: &[u8] = b"meteroid.merchant-return.v1:";
/// Set on a hosted flow's return page: the merchant page to go on to, and its MAC.
pub const MERCHANT_RETURN_PARAM: &str = "return_to";
pub const MERCHANT_RETURN_MAC_PARAM: &str = "return_mac";

fn merchant_return_hmac(key: &SecretString, url: &str) -> Hmac<Sha256> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(key.expose_secret().as_bytes()).expect("any key length");
    mac.update(MERCHANT_RETURN_LABEL);
    mac.update(url.as_bytes());
    mac
}

/// Where a hosted flow opened from an embedded portal returns: the tab reports back to the embed
/// and closes, so it never goes on to a merchant return URL.
pub const EMBED_HOSTED_COMPLETE_PATH: &str = "/portal/hosted-complete";

/// `page` with the token's merchant return URL and its MAC, so the return handler can redirect
/// off the portal's origin to that URL only. An embed's page stays as it is.
pub fn with_merchant_return(key: &SecretString, page: &str, merchant_url: &str) -> Option<String> {
    let mut url = url::Url::parse(page).ok()?;
    if url.path() == EMBED_HOSTED_COMPLETE_PATH {
        return Some(page.to_string());
    }
    let mac = URL_SAFE_NO_PAD.encode(
        merchant_return_hmac(key, merchant_url)
            .finalize()
            .into_bytes(),
    );
    url.query_pairs_mut()
        .append_pair(MERCHANT_RETURN_PARAM, merchant_url)
        .append_pair(MERCHANT_RETURN_MAC_PARAM, &mac);
    Some(url.into())
}

/// The merchant return URL `page` carries, when its MAC is ours.
pub fn verified_merchant_return(key: &SecretString, page: &str) -> Option<String> {
    let url = url::Url::parse(page).ok()?;
    let param = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let target = param(MERCHANT_RETURN_PARAM)?;
    let mac = URL_SAFE_NO_PAD
        .decode(param(MERCHANT_RETURN_MAC_PARAM)?)
        .ok()?;
    merchant_return_hmac(key, &target)
        .verify_slice(&mac)
        .ok()
        .map(|()| target)
}

pub fn hash_portal_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// `Manage` implies the others and `PaymentMethods` implies `Read`, so a scope set is full,
/// payment methods, or read-only.
pub fn canonical_scopes(scopes: Option<&[PortalScope]>) -> Vec<PortalScope> {
    match scopes {
        Some(scopes) if scopes.contains(&PortalScope::Manage) => PortalScope::ALL.to_vec(),
        Some(scopes) if scopes.contains(&PortalScope::PaymentMethods) => {
            vec![PortalScope::PaymentMethods]
        }
        Some(_) => vec![PortalScope::Read],
        None => PortalScope::ALL.to_vec(),
    }
}

fn scope_name(scope: PortalScope) -> &'static str {
    match scope {
        PortalScope::Read => "read",
        PortalScope::Manage => "manage",
        PortalScope::PaymentMethods => "payment_methods",
    }
}

pub fn scope_names(scopes: &[PortalScope]) -> Vec<Option<String>> {
    scopes
        .iter()
        .map(|s| Some(scope_name(*s).to_string()))
        .collect()
}

fn parse_scopes(names: &[Option<String>]) -> StoreResult<Vec<PortalScope>> {
    names
        .iter()
        .map(|name| match name.as_deref() {
            Some("read") => Ok(PortalScope::Read),
            Some("manage") => Ok(PortalScope::Manage),
            Some("payment_methods") => Ok(PortalScope::PaymentMethods),
            other => {
                Err(StoreError::InvalidArgument(format!("unknown portal scope {other:?}")).into())
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct IssuedPortalToken {
    pub token: String,
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalTokenStatus {
    Active,
    Expired,
    Revoked,
}

#[derive(Debug, Clone)]
pub struct PortalToken {
    pub id: PortalTokenId,
    pub tenant_id: TenantId,
    pub resource: ResourceAccess,
    /// Set on customer tokens only.
    pub scopes: Option<Vec<PortalScope>>,
    /// Minted with delegated or express credentials.
    pub delegated: bool,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    /// Customer tokens only; empty names the customer only.
    pub client: ClientClaims,
    /// Customer tokens only: the merchant page a payment provider's page sends the customer back to.
    pub return_url: Option<String>,
}

/// Stored as NULL when empty, so a token without claims only matches others without.
pub fn client_claims_column(client: &ClientClaims) -> StoreResult<Option<serde_json::Value>> {
    if client.is_empty() {
        return Ok(None);
    }
    serde_json::to_value(client)
        .map(Some)
        .map_err(|e| StoreError::SerdeError("portal token claims".into(), e).into())
}

impl PortalToken {
    pub fn status(&self, now: DateTime<Utc>) -> PortalTokenStatus {
        if self.revoked_at.is_some() {
            PortalTokenStatus::Revoked
        } else if self.expires_at.is_some_and(|exp| exp <= now) {
            PortalTokenStatus::Expired
        } else {
            PortalTokenStatus::Active
        }
    }
}

impl TryFrom<PortalTokenRow> for PortalToken {
    type Error = error_stack::Report<StoreError>;

    fn try_from(row: PortalTokenRow) -> StoreResult<Self> {
        let id = row.resource_id;
        let scopes = (row.resource_kind == PortalResourceKindEnum::Customer)
            .then(|| parse_scopes(&row.scopes))
            .transpose()?;
        let resource = match row.resource_kind {
            PortalResourceKindEnum::Invoice => ResourceAccess::Invoice(id.into()),
            PortalResourceKindEnum::Customer => ResourceAccess::Customer(id.into()),
            PortalResourceKindEnum::CheckoutSession => ResourceAccess::CheckoutSession(id.into()),
            PortalResourceKindEnum::Dashboard => ResourceAccess::Dashboard(id.into()),
            PortalResourceKindEnum::Quote => ResourceAccess::Quote {
                quote_id: id.into(),
                recipient_email: row.recipient_email.ok_or_else(|| {
                    StoreError::InvalidArgument("quote portal token without recipient".into())
                })?,
            },
        };
        let client = row
            .client_claims
            .map(serde_json::from_value)
            .transpose()
            .map_err(|e| StoreError::SerdeError("portal token claims".into(), e))?
            .unwrap_or_default();
        Ok(Self {
            id: row.id,
            tenant_id: row.tenant_id,
            resource,
            scopes,
            delegated: row.delegated,
            expires_at: row.expires_at,
            revoked_at: row.revoked_at,
            last_used_at: row.last_used_at,
            client,
            return_url: row.return_url,
        })
    }
}

pub struct ResourceKey {
    pub kind: PortalResourceKindEnum,
    pub id: Uuid,
    pub recipient_email: Option<String>,
}

impl From<&ResourceAccess> for ResourceKey {
    fn from(resource: &ResourceAccess) -> Self {
        let (kind, id, recipient_email) = match resource {
            ResourceAccess::Invoice(id) => (PortalResourceKindEnum::Invoice, id.as_uuid(), None),
            ResourceAccess::Customer(id) => (PortalResourceKindEnum::Customer, id.as_uuid(), None),
            ResourceAccess::CheckoutSession(id) => {
                (PortalResourceKindEnum::CheckoutSession, id.as_uuid(), None)
            }
            ResourceAccess::Dashboard(id) => {
                (PortalResourceKindEnum::Dashboard, id.as_uuid(), None)
            }
            ResourceAccess::Quote {
                quote_id,
                recipient_email,
            } => (
                PortalResourceKindEnum::Quote,
                quote_id.as_uuid(),
                Some(recipient_email.clone()),
            ),
        };
        Self {
            kind,
            id,
            recipient_email,
        }
    }
}

/// Due date (else finalization) + 30 days, never more than 120 days past finalization.
pub fn invoice_link_expiry(
    finalized_at: Option<NaiveDateTime>,
    due_at: Option<NaiveDateTime>,
    now: DateTime<Utc>,
) -> DateTime<Utc> {
    let issued = finalized_at.map(|d| d.and_utc()).unwrap_or(now);
    let scheduled = (due_at.map(|d| d.and_utc()).unwrap_or(issued) + Duration::days(30))
        .min(issued + Duration::days(120));
    scheduled.max(now + min_link_validity())
}

/// Quote expiry + 30 days so a late reader still sees its outcome; 90 days without one.
pub fn quote_link_expiry(
    quote_expires_at: Option<NaiveDateTime>,
    now: DateTime<Utc>,
) -> DateTime<Utc> {
    quote_expires_at
        .map(|d| d.and_utc() + Duration::days(30))
        .unwrap_or(now + Duration::days(90))
        .max(now + min_link_validity())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use common_domain::ids::{InvoiceId, QuoteId};

    fn at(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
    }

    #[test]
    fn derived_tokens_are_stable_per_id_and_key() {
        let key = SecretString::from("secret-a");
        let id = PortalTokenId::new();
        let token = derive_portal_token(&key, id);

        assert!(is_portal_token(&token));
        assert_eq!(token.len(), 32);
        assert_eq!(token, derive_portal_token(&key, id));
        assert_ne!(token, derive_portal_token(&key, PortalTokenId::new()));
        assert_ne!(
            token,
            derive_portal_token(&SecretString::from("secret-b"), id)
        );
        assert_ne!(hash_portal_token(&token), token);
    }

    #[test]
    fn jwts_are_not_portal_tokens() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ4In0.c2lnbmF0dXJlLXNpZ25hdHVyZQ";
        assert!(!is_portal_token(jwt));
        assert!(!is_portal_token("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ4In0"));
        assert!(!is_portal_token("not-a-token"));
        assert!(is_portal_token("abcdefghijklmnopqrstuvwxyz012-_9"));
    }

    #[test]
    fn scopes_collapse_to_read_only_payment_methods_or_full() {
        let full = PortalScope::ALL.to_vec();
        assert_eq!(canonical_scopes(None), full);
        assert_eq!(canonical_scopes(Some(&[PortalScope::Manage])), full);
        assert_eq!(
            canonical_scopes(Some(&[PortalScope::Read, PortalScope::Read])),
            vec![PortalScope::Read]
        );
        assert_eq!(parse_scopes(&scope_names(&full)).unwrap(), full);
        assert!(parse_scopes(&[Some("admin".into())]).is_err());

        let card = vec![PortalScope::PaymentMethods];
        assert_eq!(
            canonical_scopes(Some(&[PortalScope::Read, PortalScope::PaymentMethods])),
            card
        );
        assert_eq!(
            canonical_scopes(Some(&[PortalScope::PaymentMethods, PortalScope::Manage])),
            full,
            "manage includes it"
        );
        assert_eq!(parse_scopes(&scope_names(&card)).unwrap(), card);
    }

    #[test]
    fn invoice_link_lives_30_days_past_due() {
        let now = at(2026, 1, 1);
        let finalized = Some(at(2026, 1, 1).naive_utc());
        let due = Some(at(2026, 1, 31).naive_utc());
        assert_eq!(invoice_link_expiry(finalized, due, now), at(2026, 3, 2));
    }

    #[test]
    fn invoice_link_without_due_date_counts_from_finalization() {
        let now = at(2026, 1, 1);
        let finalized = Some(at(2026, 1, 1).naive_utc());
        assert_eq!(invoice_link_expiry(finalized, None, now), at(2026, 1, 31));
    }

    #[test]
    fn invoice_link_is_capped_at_120_days_past_finalization() {
        let now = at(2026, 1, 1);
        let finalized = Some(at(2026, 1, 1).naive_utc());
        let due = Some(at(2026, 12, 31).naive_utc());
        assert_eq!(invoice_link_expiry(finalized, due, now), at(2026, 5, 1));
    }

    #[test]
    fn late_handout_still_gets_minimum_validity() {
        let now = at(2027, 1, 1);
        let finalized = Some(at(2026, 1, 1).naive_utc());
        let due = Some(at(2026, 1, 31).naive_utc());
        assert_eq!(invoice_link_expiry(finalized, due, now), at(2027, 1, 11));
        assert_eq!(quote_link_expiry(due, now), at(2027, 1, 11));
    }

    #[test]
    fn quote_link_follows_quote_expiry() {
        let now = at(2026, 1, 1);
        assert_eq!(
            quote_link_expiry(Some(at(2026, 2, 1).naive_utc()), now),
            at(2026, 3, 3)
        );
        assert_eq!(quote_link_expiry(None, now), at(2026, 4, 1));
    }

    #[test]
    fn a_merchant_return_is_only_read_back_with_its_mac() {
        let key = SecretString::from("secret".to_string());
        let other = SecretString::from("other".to_string());
        let page = with_merchant_return(
            &key,
            "https://portal.acme.com/portal/customer?x=1",
            "https://console.example.com/billing?org=1",
        )
        .unwrap();
        assert_eq!(
            verified_merchant_return(&key, &page).as_deref(),
            Some("https://console.example.com/billing?org=1")
        );
        assert_eq!(verified_merchant_return(&other, &page), None);
        let tampered = page.replace("console.example.com", "evil.example.com");
        assert_eq!(verified_merchant_return(&key, &tampered), None);
        assert_eq!(
            verified_merchant_return(&key, "https://portal.acme.com/portal/customer"),
            None
        );
    }

    #[test]
    fn an_embeds_tab_never_goes_on_to_the_merchant() {
        let key = SecretString::from("secret".to_string());
        let page = "https://portal.acme.com/portal/hosted-complete?x=1";
        assert_eq!(
            with_merchant_return(&key, page, "https://console.example.com/billing").as_deref(),
            Some(page)
        );
    }

    #[test]
    fn status_prefers_revoked_over_expired() {
        let now = at(2026, 6, 1);
        let mut token = PortalToken {
            id: PortalTokenId::new(),
            tenant_id: TenantId::new(),
            resource: ResourceAccess::Invoice(InvoiceId::new()),
            scopes: None,
            delegated: false,
            expires_at: Some(at(2026, 7, 1)),
            revoked_at: None,
            last_used_at: None,
            client: Default::default(),
            return_url: None,
        };
        assert_eq!(token.status(now), PortalTokenStatus::Active);
        token.expires_at = Some(now);
        assert_eq!(token.status(now), PortalTokenStatus::Expired);
        token.revoked_at = Some(now);
        assert_eq!(token.status(now), PortalTokenStatus::Revoked);
    }

    #[test]
    fn quote_resource_key_keeps_recipient() {
        let quote_id = QuoteId::new();
        let key = ResourceKey::from(&ResourceAccess::Quote {
            quote_id,
            recipient_email: "a@b.co".into(),
        });
        assert_eq!(key.kind, PortalResourceKindEnum::Quote);
        assert_eq!(key.id, quote_id.as_uuid());
        assert_eq!(key.recipient_email.as_deref(), Some("a@b.co"));
    }
}
