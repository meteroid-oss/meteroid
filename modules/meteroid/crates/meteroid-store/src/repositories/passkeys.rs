use crate::Store;
use crate::repositories::org_security_audit_log::record_auth_event_for_user_orgs;
use crate::repositories::users::{
    complete_mfa_login, decode_mfa_challenge, ensure_mfa_kept, ensure_not_sso_enforced,
    generate_auth_jwt_token, generate_recovery_codes, record_mfa_challenge_failed,
    sso_enforced_for, validate_domain, verify_current_password,
};
use crate::store::Settings;
use common_domain::ids::{BaseId, UserId};
use diesel_models::passkeys::{UserPasskeyRow, WebauthnChallengeRow};
use diesel_models::users::UserRow;
use error_stack::{Report, bail};
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::org_security_audit_log::{SecurityEventType, SecurityRequestContext};
use meteroid_domain::passkeys::{
    MfaChallengeMethods, Passkey, PasskeyCeremony, PasskeyRegistered, normalize_passkey_name,
};
use meteroid_domain::users::LoginUserResponse;
use scoped_futures::ScopedFutureExt;
use secrecy::SecretString;
use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;
use webauthn_rs::prelude::{
    DiscoverableAuthentication, Passkey as WebauthnPasskey, PasskeyAuthentication,
    PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential, Url, Webauthn,
    WebauthnBuilder,
};

const REGISTRATION: &str = "passkey_registration";
const AUTHENTICATION: &str = "passkey_authentication";
const SECOND_FACTOR: &str = "passkey_second_factor";
const CHALLENGE_TTL: chrono::Duration = chrono::Duration::minutes(10);
const MAX_PASSKEYS_PER_USER: usize = 20;

#[async_trait::async_trait]
pub trait PasskeyInterface {
    async fn list_passkeys(&self, user_id: UserId) -> StoreResult<Vec<Passkey>>;

    /// Adding a way to sign in asks for the password, so a stolen session can't plant a passkey.
    async fn start_passkey_registration(
        &self,
        user_id: UserId,
        password: SecretString,
    ) -> StoreResult<PasskeyCeremony>;

    async fn finish_passkey_registration(
        &self,
        user_id: UserId,
        challenge_id: Uuid,
        credential_json: &str,
        name: &str,
    ) -> StoreResult<PasskeyRegistered>;

    async fn rename_passkey(&self, user_id: UserId, id: Uuid, name: &str) -> StoreResult<Passkey>;

    /// Removing a second factor asks for the password too, and an organization enforcing MFA
    /// keeps its members from removing their last one.
    async fn delete_passkey(
        &self,
        user_id: UserId,
        id: Uuid,
        password: SecretString,
    ) -> StoreResult<()>;

    async fn start_passkey_login(&self) -> StoreResult<PasskeyCeremony>;

    /// A passkey verifies the user on the device, so it stands for both factors: no MFA challenge
    /// follows.
    async fn finish_passkey_login(
        &self,
        challenge_id: Uuid,
        credential_json: &str,
        request_context: SecurityRequestContext,
    ) -> StoreResult<LoginUserResponse>;

    /// What can answer a pending MFA challenge; a passkey ceremony is started when there is one.
    async fn start_mfa_challenge(
        &self,
        challenge_token: SecretString,
    ) -> StoreResult<MfaChallengeMethods>;

    async fn verify_mfa_with_passkey(
        &self,
        challenge_token: SecretString,
        challenge_id: Uuid,
        credential_json: &str,
        request_context: SecurityRequestContext,
    ) -> StoreResult<LoginUserResponse>;
}

#[async_trait::async_trait]
impl PasskeyInterface for Store {
    async fn list_passkeys(&self, user_id: UserId) -> StoreResult<Vec<Passkey>> {
        let mut conn = self.get_conn().await?;
        let rows = UserPasskeyRow::list_by_user(&mut conn, user_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        Ok(rows.into_iter().map(Into::into).collect())
    }

    async fn start_passkey_registration(
        &self,
        user_id: UserId,
        password: SecretString,
    ) -> StoreResult<PasskeyCeremony> {
        let mut conn = self.get_conn().await?;
        let user = UserRow::find_by_id(&mut conn, user_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        if sso_enforced_for(self, &user.email).await {
            bail!(StoreError::InvalidArgument(
                "Your organization signs you in through SSO, so passkeys aren't available.".into()
            ));
        }
        if user.password_hash.is_none() {
            bail!(StoreError::InvalidArgument(
                "Set a password on your account before adding a passkey.".into()
            ));
        }
        verify_current_password(&user, &password)?;

        let existing = UserPasskeyRow::list_by_user(&mut conn, user_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        if existing.len() >= MAX_PASSKEYS_PER_USER {
            bail!(StoreError::InvalidArgument(format!(
                "You can register at most {MAX_PASSKEYS_PER_USER} passkeys."
            )));
        }
        let exclude = existing
            .iter()
            .map(|row| row.credential_id.clone())
            .collect();

        let display_name = match (&user.first_name, &user.last_name) {
            (Some(first), Some(last)) => format!("{first} {last}"),
            (Some(name), None) | (None, Some(name)) => name.clone(),
            (None, None) => user.email.clone(),
        };

        let (options, state) = webauthn(&self.settings)?
            .start_passkey_registration(
                user_id.as_uuid(),
                &user.email,
                &display_name,
                Some(exclude),
            )
            .map_err(|err| webauthn_error("could not start passkey registration", err))?;

        // Signing in without typing the email needs a credential the authenticator can discover.
        let mut options = serde_json::to_value(&options.public_key)
            .map_err(|err| StoreError::SerdeError("webauthn options".into(), err))?;
        options["authenticatorSelection"]["residentKey"] = "required".into();
        options["authenticatorSelection"]["requireResidentKey"] = true.into();

        let challenge_id = store_challenge(&mut conn, Some(user_id), REGISTRATION, &state).await?;

        Ok(PasskeyCeremony {
            challenge_id,
            options_json: options.to_string(),
        })
    }

    async fn finish_passkey_registration(
        &self,
        user_id: UserId,
        challenge_id: Uuid,
        credential_json: &str,
        name: &str,
    ) -> StoreResult<PasskeyRegistered> {
        let name = normalize_passkey_name(name)
            .ok_or_else(|| StoreError::InvalidArgument("invalid passkey name".into()))?;
        let credential: RegisterPublicKeyCredential = serde_json::from_str(credential_json)
            .map_err(|_| StoreError::InvalidArgument("invalid passkey response".into()))?;

        let mut conn = self.get_conn().await?;
        let challenge = WebauthnChallengeRow::consume(
            &mut conn,
            challenge_id,
            REGISTRATION,
            common_clock::now(),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .filter(|challenge| challenge.user_id == Some(user_id))
        .ok_or_else(|| {
            StoreError::InvalidArgument("The passkey setup expired, please try again.".into())
        })?;
        let state: PasskeyRegistration = from_json(challenge.state)?;

        let passkey = webauthn(&self.settings)?
            .finish_passkey_registration(&credential, &state)
            .map_err(|err| {
                tracing::info!(%err, "passkey registration rejected");
                StoreError::InvalidArgument("The passkey could not be verified.".into())
            })?;

        let credential_id: Vec<u8> = passkey.cred_id().to_vec();
        if UserPasskeyRow::find_by_credential_id(&mut conn, &credential_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .is_some()
        {
            bail!(StoreError::InvalidArgument(
                "This passkey is already registered.".into()
            ));
        }

        let user = UserRow::find_by_id(&mut conn, user_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        // A first second factor comes with recovery codes, or losing the device locks the user out.
        let (recovery_codes, recovery_hashes) = if user.totp_enabled || user.has_passkey {
            (vec![], None)
        } else {
            let (plain, hashes) = generate_recovery_codes()?;
            (plain, Some(hashes))
        };

        let row = UserPasskeyRow {
            id: Uuid::now_v7(),
            user_id,
            name,
            credential_id,
            credential: serde_json::to_value(&passkey)
                .map_err(|err| StoreError::SerdeError("passkey".into(), err))?,
            created_at: common_clock::now(),
            last_used_at: None,
        };
        let row = self
            .transaction(|conn| {
                async move {
                    let row = row
                        .insert(conn)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    if let Some(hashes) = recovery_hashes {
                        UserRow::replace_recovery_codes(conn, user_id, &hashes)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                    }
                    Ok(row)
                }
                .scope_boxed()
            })
            .await?;

        record_auth_event_for_user_orgs(
            self,
            user_id,
            &user.email,
            SecurityEventType::UserPasskeyAdded,
            Some(serde_json::json!({"passkey_id": row.id, "name": row.name})),
            Default::default(),
        )
        .await;

        Ok(PasskeyRegistered {
            passkey: row.into(),
            recovery_codes,
        })
    }

    async fn rename_passkey(&self, user_id: UserId, id: Uuid, name: &str) -> StoreResult<Passkey> {
        let name = normalize_passkey_name(name)
            .ok_or_else(|| StoreError::InvalidArgument("invalid passkey name".into()))?;
        let mut conn = self.get_conn().await?;
        UserPasskeyRow::rename(&mut conn, user_id, id, &name)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .map(Into::into)
            .ok_or_else(|| StoreError::InvalidArgument("passkey not found".into()).into())
    }

    async fn delete_passkey(
        &self,
        user_id: UserId,
        id: Uuid,
        password: SecretString,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        let user = UserRow::find_by_id(&mut conn, user_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        verify_current_password(&user, &password)?;

        let deleted = self
            .transaction(|conn| {
                async move {
                    UserRow::lock_second_factors(conn, user_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    let deleted = UserPasskeyRow::delete(conn, user_id, id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?
                        .ok_or_else(|| StoreError::InvalidArgument("passkey not found".into()))?;
                    ensure_mfa_kept(conn, user_id).await?;
                    UserRow::clear_recovery_codes_without_mfa(conn, user_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    Ok(deleted)
                }
                .scope_boxed()
            })
            .await?;
        record_auth_event_for_user_orgs(
            self,
            user_id,
            &user.email,
            SecurityEventType::UserPasskeyRemoved,
            Some(serde_json::json!({"passkey_id": deleted.id, "name": deleted.name})),
            Default::default(),
        )
        .await;
        Ok(())
    }

    async fn start_passkey_login(&self) -> StoreResult<PasskeyCeremony> {
        let (options, state) = webauthn(&self.settings)?
            .start_discoverable_authentication()
            .map_err(|err| webauthn_error("could not start passkey sign-in", err))?;

        let mut conn = self.get_conn().await?;
        let challenge_id = store_challenge(&mut conn, None, AUTHENTICATION, &state).await?;

        Ok(PasskeyCeremony {
            challenge_id,
            options_json: to_json(&options.public_key)?,
        })
    }

    async fn finish_passkey_login(
        &self,
        challenge_id: Uuid,
        credential_json: &str,
        request_context: SecurityRequestContext,
    ) -> StoreResult<LoginUserResponse> {
        let failed = || StoreError::LoginError("This passkey could not sign you in.".into());

        let credential: PublicKeyCredential =
            serde_json::from_str(credential_json).map_err(|_| failed())?;

        let mut conn = self.get_conn().await?;
        let challenge = WebauthnChallengeRow::consume(
            &mut conn,
            challenge_id,
            AUTHENTICATION,
            common_clock::now(),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .ok_or_else(|| {
            StoreError::LoginError("The passkey sign-in expired, please try again.".into())
        })?;
        let state: DiscoverableAuthentication = from_json(challenge.state)?;

        let webauthn = webauthn(&self.settings)?;
        let (user_handle, credential_id) = webauthn
            .identify_discoverable_authentication(&credential)
            .map_err(|_| failed())?;

        let row = UserPasskeyRow::find_by_credential_id(&mut conn, credential_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .filter(|row| row.user_id.as_uuid() == user_handle)
            .ok_or_else(failed)?;

        let user = UserRow::find_by_id(&mut conn, row.user_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        if user.archived_at.is_some() {
            bail!(StoreError::LoginError("account is deleted".into()));
        }
        validate_domain(&user.email, &self.settings.domains_whitelist)?;
        ensure_not_sso_enforced(self, &user.email).await?;

        let mut passkey: WebauthnPasskey = from_json(row.credential)?;
        let result =
            match webauthn.finish_discoverable_authentication_v2(&credential, state, &passkey) {
                Ok(result) => result,
                Err(err) => {
                    tracing::info!(%err, "passkey sign-in rejected");
                    record_auth_event_for_user_orgs(
                        self,
                        user.id,
                        &user.email,
                        SecurityEventType::AuthPasskeyLoginFailed,
                        Some(serde_json::json!({"passkey_id": row.id})),
                        request_context,
                    )
                    .await;
                    bail!(failed());
                }
            };

        passkey.update_credential(&result);
        UserPasskeyRow::record_use(
            &mut conn,
            row.id,
            serde_json::to_value(&passkey)
                .map_err(|err| StoreError::SerdeError("passkey".into(), err))?,
            common_clock::now(),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        record_auth_event_for_user_orgs(
            self,
            user.id,
            &user.email,
            SecurityEventType::AuthPasskeyLoginSucceeded,
            Some(serde_json::json!({"passkey_id": row.id})),
            request_context,
        )
        .await;

        Ok(LoginUserResponse::Authenticated {
            token: generate_auth_jwt_token(
                &user.id,
                user.session_epoch,
                &self.settings.jwt_secret,
            )?,
            user: user.into(),
        })
    }

    async fn start_mfa_challenge(
        &self,
        challenge_token: SecretString,
    ) -> StoreResult<MfaChallengeMethods> {
        let user = decode_mfa_challenge(self, &challenge_token).await?;
        if !user.has_passkey {
            return Ok(MfaChallengeMethods {
                totp_enabled: user.totp_enabled,
                passkey: None,
            });
        }

        let mut conn = self.get_conn().await?;
        let passkeys = UserPasskeyRow::list_by_user(&mut conn, user.id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|row| from_json::<WebauthnPasskey>(row.credential))
            .collect::<StoreResult<Vec<_>>>()?;

        let (options, state) = webauthn(&self.settings)?
            .start_passkey_authentication(&passkeys)
            .map_err(|err| webauthn_error("could not start passkey verification", err))?;
        let challenge_id = store_challenge(&mut conn, Some(user.id), SECOND_FACTOR, &state).await?;

        Ok(MfaChallengeMethods {
            totp_enabled: user.totp_enabled,
            passkey: Some(PasskeyCeremony {
                challenge_id,
                options_json: to_json(&options.public_key)?,
            }),
        })
    }

    async fn verify_mfa_with_passkey(
        &self,
        challenge_token: SecretString,
        challenge_id: Uuid,
        credential_json: &str,
        request_context: SecurityRequestContext,
    ) -> StoreResult<LoginUserResponse> {
        let failed = || StoreError::LoginError("This passkey could not verify you.".into());

        let user = decode_mfa_challenge(self, &challenge_token).await?;
        let credential: PublicKeyCredential =
            serde_json::from_str(credential_json).map_err(|_| failed())?;

        let mut conn = self.get_conn().await?;
        let challenge = WebauthnChallengeRow::consume(
            &mut conn,
            challenge_id,
            SECOND_FACTOR,
            common_clock::now(),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .filter(|challenge| challenge.user_id == Some(user.id))
        .ok_or_else(|| {
            StoreError::LoginError("The passkey check expired, please try again.".into())
        })?;
        let state: PasskeyAuthentication = from_json(challenge.state)?;

        let row = UserPasskeyRow::find_by_credential_id(&mut conn, credential.get_credential_id())
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .filter(|row| row.user_id == user.id)
            .ok_or_else(failed)?;

        let result = match webauthn(&self.settings)?
            .finish_passkey_authentication(&credential, &state)
        {
            Ok(result) => result,
            Err(err) => {
                tracing::info!(%err, "passkey second factor rejected");
                record_mfa_challenge_failed(self, &user, Some("passkey"), request_context).await;
                bail!(failed());
            }
        };

        let mut passkey: WebauthnPasskey = from_json(row.credential)?;
        passkey.update_credential(&result);
        UserPasskeyRow::record_use(
            &mut conn,
            row.id,
            serde_json::to_value(&passkey)
                .map_err(|err| StoreError::SerdeError("passkey".into(), err))?,
            common_clock::now(),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        complete_mfa_login(self, user, Some("passkey"), request_context).await
    }
}

/// The relying party is the app's own origin: passkeys are bound to the host users sign in on.
fn webauthn(settings: &Settings) -> StoreResult<Webauthn> {
    let origin = Url::parse(&settings.public_url).map_err(|_| {
        StoreError::InitializationError("public_url is not a valid URL".to_string())
    })?;
    let rp_id = origin
        .host_str()
        .ok_or_else(|| StoreError::InitializationError("public_url has no host".to_string()))?;
    WebauthnBuilder::new(rp_id, &origin)
        .and_then(|builder| builder.rp_name(&settings.mfa_issuer).build())
        .map_err(|err| webauthn_error("passkeys are not available on this instance", err))
}

async fn store_challenge(
    conn: &mut crate::store::PgConn,
    user_id: Option<UserId>,
    kind: &str,
    state: &impl Serialize,
) -> StoreResult<Uuid> {
    let now = common_clock::now();
    WebauthnChallengeRow::delete_expired(conn, now)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

    let id = Uuid::now_v7();
    WebauthnChallengeRow {
        id,
        user_id,
        kind: kind.to_string(),
        state: serde_json::to_value(state)
            .map_err(|err| StoreError::SerdeError("webauthn state".into(), err))?,
        expires_at: now + CHALLENGE_TTL,
    }
    .insert(conn)
    .await
    .map_err(Into::<Report<StoreError>>::into)?;
    Ok(id)
}

fn to_json(value: &impl Serialize) -> StoreResult<String> {
    serde_json::to_string(value)
        .map_err(|err| StoreError::SerdeError("webauthn options".into(), err).into())
}

fn from_json<T: DeserializeOwned>(value: serde_json::Value) -> StoreResult<T> {
    serde_json::from_value(value)
        .map_err(|err| StoreError::SerdeError("webauthn state".into(), err).into())
}

fn webauthn_error(message: &str, err: webauthn_rs::prelude::WebauthnError) -> Report<StoreError> {
    tracing::error!(%err, "{message}");
    Report::new(StoreError::InitializationError(message.to_string()))
}
