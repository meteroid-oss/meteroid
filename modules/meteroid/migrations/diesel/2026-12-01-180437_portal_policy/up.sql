SET LOCAL lock_timeout = '5s';

-- What customers may do in the customer portal: the tenant's access per action, its audience
-- rules, and how increases are paid.
CREATE TABLE portal_policy (
    tenant_id        UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    actions          JSONB       NOT NULL DEFAULT '{}',
    increase_payment TEXT        NOT NULL DEFAULT 'checkout' CHECK (increase_payment IN ('checkout', 'invoice')),
    rules            JSONB       NOT NULL DEFAULT '[]',
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- A customer's own access per action, over the tenant's policy.
CREATE TABLE customer_portal_override (
    customer_id UUID PRIMARY KEY REFERENCES customer (id) ON DELETE CASCADE,
    tenant_id   UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    actions     JSONB       NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX customer_portal_override_tenant_idx ON customer_portal_override (tenant_id);
