SET LOCAL lock_timeout = '5s';

CREATE TABLE user_passkey (
    id            UUID        PRIMARY KEY,
    user_id       UUID        NOT NULL REFERENCES "user" (id) ON DELETE CASCADE,
    name          TEXT        NOT NULL,
    credential_id BYTEA       NOT NULL,
    -- The serialized webauthn credential: public key, sign counter, backup state.
    credential    JSONB       NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL,
    last_used_at  TIMESTAMPTZ NULL
);

CREATE UNIQUE INDEX user_passkey_credential_id_idx ON user_passkey (credential_id);
CREATE INDEX user_passkey_user_id_idx ON user_passkey (user_id);

-- A pending ceremony: consumed by the response that answers it, so a challenge is never replayed.
CREATE TABLE webauthn_challenge (
    id         UUID        PRIMARY KEY,
    user_id    UUID        NULL REFERENCES "user" (id) ON DELETE CASCADE,
    kind       TEXT        NOT NULL,
    state      JSONB       NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX webauthn_challenge_expires_at_idx ON webauthn_challenge (expires_at);
