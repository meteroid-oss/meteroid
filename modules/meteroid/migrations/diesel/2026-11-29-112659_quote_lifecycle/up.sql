-- Why converting an accepted quote failed; deleted once it converts.
CREATE TABLE quote_conversion_failure (
    quote_id  UUID PRIMARY KEY REFERENCES quote (id) ON DELETE CASCADE,
    tenant_id UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    error     TEXT      NOT NULL,
    failed_at TIMESTAMP NOT NULL
);

-- The last quote number a tenant's server-numbered quotes took (Q-00001, Q-00002, ...).
CREATE TABLE quote_number_sequence (
    tenant_id   UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    last_number BIGINT NOT NULL
);
