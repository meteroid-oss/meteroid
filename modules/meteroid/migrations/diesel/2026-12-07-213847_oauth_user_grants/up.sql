SET LOCAL lock_timeout = '5s';

-- The `authz` module's OAuth server: clients that registered themselves (RFC 7591) or are named by
-- a metadata document URL, the grants users give them on one tenant, and their codes and tokens.
CREATE TABLE oauth_client (
    id UUID PRIMARY KEY,
    client_id TEXT NOT NULL UNIQUE,
    client_secret_hash TEXT,
    client_name TEXT NOT NULL,
    client_uri TEXT,
    logo_uri TEXT,
    redirect_uris TEXT[] NOT NULL,
    registration TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    refreshed_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_used_at TIMESTAMPTZ,
    CONSTRAINT oauth_client_registration_check CHECK (registration IN ('DYNAMIC', 'METADATA_DOCUMENT'))
);

CREATE TABLE oauth_grant (
    id UUID PRIMARY KEY,
    client_id UUID NOT NULL REFERENCES oauth_client(id) ON DELETE CASCADE,
    user_id UUID NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    organization_id UUID NOT NULL REFERENCES organization(id) ON DELETE CASCADE,
    tenant_id UUID NOT NULL REFERENCES tenant(id) ON DELETE CASCADE,
    resource TEXT NOT NULL,
    scopes TEXT[] NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_used_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ
);

CREATE UNIQUE INDEX oauth_grant_live_idx
    ON oauth_grant (client_id, user_id, tenant_id, resource) WHERE revoked_at IS NULL;
CREATE INDEX oauth_grant_user_idx ON oauth_grant (user_id, organization_id) WHERE revoked_at IS NULL;

CREATE TABLE oauth_authorization_code (
    id UUID PRIMARY KEY,
    code_hash TEXT NOT NULL,
    grant_id UUID NOT NULL REFERENCES oauth_grant(id) ON DELETE CASCADE,
    redirect_uri TEXT NOT NULL,
    code_challenge TEXT NOT NULL,
    scopes TEXT[] NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX oauth_authorization_code_grant_idx ON oauth_authorization_code (grant_id);

-- A refresh token's family is the chain its rotations make: replaying a used one revokes it all.
CREATE TABLE oauth_token (
    id UUID PRIMARY KEY,
    grant_id UUID NOT NULL REFERENCES oauth_grant(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    token_hash TEXT NOT NULL,
    family_id UUID NOT NULL,
    scopes TEXT[] NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT oauth_token_kind_check CHECK (kind IN ('ACCESS', 'REFRESH'))
);

CREATE INDEX oauth_token_grant_idx ON oauth_token (grant_id);
CREATE INDEX oauth_token_family_idx ON oauth_token (family_id);
