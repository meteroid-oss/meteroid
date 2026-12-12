use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use meteroid_grpc::meteroid::api::users::v1 as users;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use sha2::{Digest, Sha256};
use tonic::Code;

use crate::data::ids::ORGANIZATION_ID;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::SeedLevel;
use crate::meteroid_it::svc_auth::{SEED_PASSWORD, SEED_USERNAME};
use crate::{helpers, meteroid_it};
use common_domain::ids::UserId;
use meteroid_store::repositories::organizations::OrganizationsInterface;
use std::str::FromStr;

/// A platform authenticator in software: one ES256 credential, "none" attestation.
struct SoftAuthenticator {
    origin: String,
    rp_id: String,
    key: SigningKey,
    credential_id: Vec<u8>,
    user_handle: Vec<u8>,
    counter: u32,
}

impl SoftAuthenticator {
    fn new(public_url: &str) -> Self {
        let url = url::Url::parse(public_url).unwrap();
        Self {
            origin: url.origin().ascii_serialization(),
            rp_id: url.host_str().unwrap().to_string(),
            key: SigningKey::from_slice(&[7u8; 32]).unwrap(),
            credential_id: (0u8..16).collect(),
            user_handle: vec![],
            counter: 0,
        }
    }

    fn register(&mut self, options_json: &str) -> String {
        let options: serde_json::Value = serde_json::from_str(options_json).unwrap();
        assert_eq!(options["rp"]["id"], self.rp_id.as_str());
        assert_eq!(options["authenticatorSelection"]["residentKey"], "required");
        self.user_handle = URL_SAFE_NO_PAD
            .decode(options["user"]["id"].as_str().unwrap())
            .unwrap();

        let client_data = self.client_data("webauthn.create", &options);
        let point = self.key.verifying_key().to_sec1_point(false);
        let (x, y) = point.as_bytes()[1..].split_at(32);

        let mut cose_key = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
        cose_key.extend_from_slice(x);
        cose_key.extend_from_slice(&[0x22, 0x58, 0x20]);
        cose_key.extend_from_slice(y);

        let mut auth_data = self.auth_data(0x45);
        auth_data.extend_from_slice(&[0u8; 16]);
        auth_data.extend_from_slice(&(self.credential_id.len() as u16).to_be_bytes());
        auth_data.extend_from_slice(&self.credential_id);
        auth_data.extend_from_slice(&cose_key);

        let mut attestation = vec![0xa3];
        attestation.extend_from_slice(b"\x63fmt\x64none\x67attStmt\xa0\x68authData\x59");
        attestation.extend_from_slice(&(auth_data.len() as u16).to_be_bytes());
        attestation.extend_from_slice(&auth_data);

        serde_json::json!({
            "id": URL_SAFE_NO_PAD.encode(&self.credential_id),
            "rawId": URL_SAFE_NO_PAD.encode(&self.credential_id),
            "type": "public-key",
            "response": {
                "clientDataJSON": URL_SAFE_NO_PAD.encode(&client_data),
                "attestationObject": URL_SAFE_NO_PAD.encode(&attestation),
                "transports": ["internal"],
            },
            "clientExtensionResults": {},
        })
        .to_string()
    }

    fn assert(&mut self, options_json: &str) -> String {
        let options: serde_json::Value = serde_json::from_str(options_json).unwrap();
        assert_eq!(options["rpId"], self.rp_id.as_str());

        self.counter += 1;
        let client_data = self.client_data("webauthn.get", &options);
        let auth_data = self.auth_data(0x05);
        let mut signed = auth_data.clone();
        signed.extend_from_slice(&Sha256::digest(&client_data));
        let signature: Signature = self.key.sign(&signed);

        serde_json::json!({
            "id": URL_SAFE_NO_PAD.encode(&self.credential_id),
            "rawId": URL_SAFE_NO_PAD.encode(&self.credential_id),
            "type": "public-key",
            "response": {
                "clientDataJSON": URL_SAFE_NO_PAD.encode(&client_data),
                "authenticatorData": URL_SAFE_NO_PAD.encode(&auth_data),
                "signature": URL_SAFE_NO_PAD.encode(signature.to_der().as_bytes()),
                "userHandle": URL_SAFE_NO_PAD.encode(&self.user_handle),
            },
            "clientExtensionResults": {},
        })
        .to_string()
    }

    /// Flags: user present, user verified, plus attested credential data on registration.
    fn auth_data(&self, flags: u8) -> Vec<u8> {
        let mut data = Sha256::digest(self.rp_id.as_bytes()).to_vec();
        data.push(flags);
        data.extend_from_slice(&self.counter.to_be_bytes());
        data
    }

    fn client_data(&self, kind: &str, options: &serde_json::Value) -> Vec<u8> {
        serde_json::json!({
            "type": kind,
            "challenge": options["challenge"],
            "origin": self.origin,
            "crossOrigin": false,
        })
        .to_string()
        .into_bytes()
    }
}

async fn login_with(
    anonymous: &AllClients,
    authenticator: &mut SoftAuthenticator,
) -> Result<users::FinishPasskeyLoginResponse, tonic::Status> {
    let started = anonymous
        .users
        .clone()
        .start_passkey_login(users::StartPasskeyLoginRequest {})
        .await?
        .into_inner();
    anonymous
        .users
        .clone()
        .finish_passkey_login(users::FinishPasskeyLoginRequest {
            challenge_id: started.challenge_id,
            credential_json: authenticator.assert(&started.options_json),
        })
        .await
        .map(|r| r.into_inner())
}

#[tokio::test]
async fn test_passkey_registration_and_sign_in() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let seed_user_id = auth.user.unwrap().id;
    let user = AllClients::from_channel(setup.channel.clone(), &auth.token, "TESTORG", "testslug");
    let anonymous = AllClients::from_channel(setup.channel.clone(), "", "", "");
    let mut authenticator = SoftAuthenticator::new(&setup.store.settings.public_url);

    let wrong_password = user
        .users
        .clone()
        .start_passkey_registration(users::StartPasskeyRegistrationRequest {
            password: "not-the-password".to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(wrong_password.code(), Code::InvalidArgument);

    let started = user
        .users
        .clone()
        .start_passkey_registration(users::StartPasskeyRegistrationRequest {
            password: SEED_PASSWORD.to_string(),
        })
        .await
        .unwrap()
        .into_inner();
    let credential_json = authenticator.register(&started.options_json);
    let finish = users::FinishPasskeyRegistrationRequest {
        challenge_id: started.challenge_id,
        credential_json,
        name: "  Laptop ".to_string(),
    };
    let passkey = user
        .users
        .clone()
        .finish_passkey_registration(finish.clone())
        .await
        .unwrap()
        .into_inner()
        .passkey
        .unwrap();
    assert_eq!(passkey.name, "Laptop");
    assert!(passkey.last_used_at.is_none());

    // A challenge answers one ceremony only.
    let replayed = user
        .users
        .clone()
        .finish_passkey_registration(finish)
        .await
        .unwrap_err();
    assert_eq!(replayed.code(), Code::InvalidArgument);

    // Signed in without email or password, and without an MFA challenge.
    let signed_in = login_with(&anonymous, &mut authenticator).await.unwrap();
    assert_eq!(signed_in.user.unwrap().id, seed_user_id);
    let session = AllClients::from_channel(setup.channel.clone(), &signed_in.token, "", "");
    let me = session
        .users
        .clone()
        .me(users::MeRequest {})
        .await
        .unwrap()
        .into_inner();
    assert_eq!(me.user.unwrap().id, seed_user_id);

    // The same assertion can't be played again.
    let started = anonymous
        .users
        .clone()
        .start_passkey_login(users::StartPasskeyLoginRequest {})
        .await
        .unwrap()
        .into_inner();
    let assertion = authenticator.assert(&started.options_json);
    let first = users::FinishPasskeyLoginRequest {
        challenge_id: started.challenge_id,
        credential_json: assertion,
    };
    anonymous
        .users
        .clone()
        .finish_passkey_login(first.clone())
        .await
        .unwrap();
    let replayed = anonymous
        .users
        .clone()
        .finish_passkey_login(first)
        .await
        .unwrap_err();
    assert_eq!(replayed.code(), Code::Unauthenticated);

    // A cloned authenticator shows up as a counter that went backwards.
    authenticator.counter = 0;
    let cloned = login_with(&anonymous, &mut authenticator)
        .await
        .unwrap_err();
    assert_eq!(cloned.code(), Code::Unauthenticated);
    authenticator.counter = 10;

    let listed = user
        .users
        .clone()
        .list_passkeys(users::ListPasskeysRequest {})
        .await
        .unwrap()
        .into_inner()
        .passkeys;
    assert_eq!(listed.len(), 1);
    assert!(listed[0].last_used_at.is_some());

    let renamed = user
        .users
        .clone()
        .rename_passkey(users::RenamePasskeyRequest {
            id: passkey.id.clone(),
            name: "Work laptop".to_string(),
        })
        .await
        .unwrap()
        .into_inner()
        .passkey
        .unwrap();
    assert_eq!(renamed.name, "Work laptop");

    let wrong_password = user
        .users
        .clone()
        .delete_passkey(users::DeletePasskeyRequest {
            id: passkey.id.clone(),
            password: "not-the-password".to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(wrong_password.code(), Code::InvalidArgument);

    user.users
        .clone()
        .delete_passkey(users::DeletePasskeyRequest {
            id: passkey.id.clone(),
            password: SEED_PASSWORD.to_string(),
        })
        .await
        .unwrap();
    let removed = login_with(&anonymous, &mut authenticator)
        .await
        .unwrap_err();
    assert_eq!(removed.code(), Code::Unauthenticated);
    let listed = user
        .users
        .clone()
        .list_passkeys(users::ListPasskeysRequest {})
        .await
        .unwrap()
        .into_inner()
        .passkeys;
    assert!(listed.is_empty());
}

async fn register_passkey(
    user: &AllClients,
    authenticator: &mut SoftAuthenticator,
) -> users::FinishPasskeyRegistrationResponse {
    let started = user
        .users
        .clone()
        .start_passkey_registration(users::StartPasskeyRegistrationRequest {
            password: SEED_PASSWORD.to_string(),
        })
        .await
        .unwrap()
        .into_inner();
    user.users
        .clone()
        .finish_passkey_registration(users::FinishPasskeyRegistrationRequest {
            challenge_id: started.challenge_id,
            credential_json: authenticator.register(&started.options_json),
            name: "Phone".to_string(),
        })
        .await
        .unwrap()
        .into_inner()
}

async fn password_login(anonymous: &AllClients) -> users::LoginResponse {
    anonymous
        .users
        .clone()
        .login(users::LoginRequest {
            email: SEED_USERNAME.to_string(),
            password: SEED_PASSWORD.to_string(),
        })
        .await
        .unwrap()
        .into_inner()
}

async fn me(clients: &AllClients) -> users::MeResponse {
    clients
        .users
        .clone()
        .me(users::MeRequest {})
        .await
        .unwrap()
        .into_inner()
}

#[tokio::test]
async fn test_passkey_as_second_factor() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let seed_user_id = UserId::from_str(&auth.user.unwrap().id).unwrap();
    let user = AllClients::from_channel(setup.channel.clone(), &auth.token, "TESTORG", "testslug");
    let anonymous = AllClients::from_channel(setup.channel.clone(), "", "", "");
    let mut authenticator = SoftAuthenticator::new(&setup.store.settings.public_url);

    setup
        .store
        .set_organization_mfa_required(seed_user_id, ORGANIZATION_ID, true, Default::default())
        .await
        .unwrap();
    assert!(me(&user).await.mfa_enrollment_required);

    // The first second factor of the account comes with recovery codes.
    let registered = register_passkey(&user, &mut authenticator).await;
    assert_eq!(registered.recovery_codes.len(), 10);
    let me_after = me(&user).await;
    let me_user = me_after.user.unwrap();
    assert!(me_user.mfa_enabled && !me_user.totp_enabled);
    assert!(!me_after.mfa_enrollment_required);

    // A password alone no longer signs in: the passkey answers the challenge.
    let login = password_login(&anonymous).await;
    assert!(login.token.is_empty());
    let challenge_token = login.mfa_challenge_token.unwrap();
    let methods = anonymous
        .users
        .clone()
        .start_mfa_challenge(users::StartMfaChallengeRequest {
            mfa_challenge_token: challenge_token.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(!methods.totp_enabled);
    let options: serde_json::Value =
        serde_json::from_str(methods.passkey_options_json.as_deref().unwrap()).unwrap();
    assert_eq!(options["allowCredentials"].as_array().unwrap().len(), 1);

    let wrong_code = anonymous
        .users
        .clone()
        .verify_mfa(users::VerifyMfaRequest {
            mfa_challenge_token: challenge_token.clone(),
            code: "123456".to_string(),
            passkey_challenge_id: None,
            passkey_credential_json: None,
        })
        .await
        .unwrap_err();
    assert_eq!(wrong_code.code(), Code::Unauthenticated);

    let verified = anonymous
        .users
        .clone()
        .verify_mfa(users::VerifyMfaRequest {
            mfa_challenge_token: challenge_token,
            code: String::new(),
            passkey_challenge_id: methods.passkey_challenge_id,
            passkey_credential_json: Some(
                authenticator.assert(methods.passkey_options_json.as_deref().unwrap()),
            ),
        })
        .await
        .unwrap()
        .into_inner();
    let session = AllClients::from_channel(setup.channel.clone(), &verified.token, "", "");
    assert_eq!(
        me(&session).await.user.unwrap().id,
        seed_user_id.to_string()
    );

    // Without the device, a recovery code answers it, once.
    let recovery_code = registered.recovery_codes[0].clone();
    let verify_with_code = |token: String| users::VerifyMfaRequest {
        mfa_challenge_token: token,
        code: recovery_code.clone(),
        passkey_challenge_id: None,
        passkey_credential_json: None,
    };
    let token = password_login(&anonymous)
        .await
        .mfa_challenge_token
        .unwrap();
    anonymous
        .users
        .clone()
        .verify_mfa(verify_with_code(token))
        .await
        .unwrap();
    let token = password_login(&anonymous)
        .await
        .mfa_challenge_token
        .unwrap();
    let reused = anonymous
        .users
        .clone()
        .verify_mfa(verify_with_code(token))
        .await
        .unwrap_err();
    assert_eq!(reused.code(), Code::Unauthenticated);

    // The organization enforcing MFA keeps its member from removing their last second factor.
    let passkey_id = registered.passkey.unwrap().id;
    let delete_last = || users::DeletePasskeyRequest {
        id: passkey_id.clone(),
        password: SEED_PASSWORD.to_string(),
    };
    let refused = user
        .users
        .clone()
        .delete_passkey(delete_last())
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument);
    assert!(
        refused
            .message()
            .contains("requires two-factor authentication")
    );
    assert!(me(&user).await.user.unwrap().mfa_enabled);

    // Without the policy, removing it brings back password-only sign-in.
    setup
        .store
        .set_organization_mfa_required(seed_user_id, ORGANIZATION_ID, false, Default::default())
        .await
        .unwrap();
    user.users
        .clone()
        .delete_passkey(delete_last())
        .await
        .unwrap();
    let login = password_login(&anonymous).await;
    assert!(login.mfa_challenge_token.is_none() && !login.token.is_empty());
    assert!(!me(&user).await.user.unwrap().mfa_enabled);
}

#[tokio::test]
async fn test_passkeys_under_enforced_sso() {
    use common_domain::ids::BaseId;
    use diesel_models::run::RunQueryDsl;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let user = AllClients::from_channel(setup.channel.clone(), &auth.token, "TESTORG", "testslug");
    let anonymous = AllClients::from_channel(setup.channel.clone(), "", "", "");
    let mut authenticator = SoftAuthenticator::new(&setup.store.settings.public_url);

    let started = user
        .users
        .clone()
        .start_passkey_registration(users::StartPasskeyRegistrationRequest {
            password: SEED_PASSWORD.to_string(),
        })
        .await
        .unwrap()
        .into_inner();
    user.users
        .clone()
        .finish_passkey_registration(users::FinishPasskeyRegistrationRequest {
            challenge_id: started.challenge_id,
            credential_json: authenticator.register(&started.options_json),
            name: "Laptop".to_string(),
        })
        .await
        .unwrap();

    // The organization claims the seed user's domain and enforces its SSO.
    let mut conn = setup.store.get_conn().await.unwrap();
    diesel::sql_query(
        "INSERT INTO organization_domain (id, organization_id, domain, verification_token, verified_at, created_at)
         VALUES (gen_random_uuid(), $1, 'meteroid.dev', 'token', now(), now())",
    )
    .bind::<diesel::sql_types::Uuid, _>(ORGANIZATION_ID.as_uuid())
    .execute(&mut conn)
    .await
    .unwrap();
    diesel::sql_query(
        "INSERT INTO organization_sso_connection (id, organization_id, provider, domains, issuer_url,
             authorize_url, token_url, userinfo_url, client_id, client_secret, scopes, enabled,
             enforced, jit_provisioning, created_at)
         VALUES (gen_random_uuid(), $1, 'oidc', ARRAY['meteroid.dev'], 'https://idp.test',
             'https://idp.test/authorize', 'https://idp.test/token', 'https://idp.test/userinfo',
             'client', 'secret', 'openid email', true, true, false, now())",
    )
    .bind::<diesel::sql_types::Uuid, _>(ORGANIZATION_ID.as_uuid())
    .execute(&mut conn)
    .await
    .unwrap();

    let me = user
        .users
        .clone()
        .me(users::MeRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(me.sso_required);

    let refused = user
        .users
        .clone()
        .start_passkey_registration(users::StartPasskeyRegistrationRequest {
            password: SEED_PASSWORD.to_string(),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument);

    let sign_in = login_with(&anonymous, &mut authenticator)
        .await
        .unwrap_err();
    assert_eq!(sign_in.code(), Code::Unauthenticated);
    assert!(sign_in.message().contains("Single Sign-On"));

    // The leftover passkey can still be removed.
    let passkeys = user
        .users
        .clone()
        .list_passkeys(users::ListPasskeysRequest {})
        .await
        .unwrap()
        .into_inner()
        .passkeys;
    user.users
        .clone()
        .delete_passkey(users::DeletePasskeyRequest {
            id: passkeys[0].id.clone(),
            password: SEED_PASSWORD.to_string(),
        })
        .await
        .unwrap();
}
