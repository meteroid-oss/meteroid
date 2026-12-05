SET LOCAL lock_timeout = '5s';

CREATE TYPE "FeatureRequestStatusEnum" AS ENUM ('OPEN', 'ACCEPTED', 'DECLINED');
CREATE TYPE "FeatureRequestSourceEnum" AS ENUM ('DASHBOARD', 'API', 'CLIENT', 'PORTAL', 'LICENSE');

-- A customer asking for features: access, a trial or more of a limit, with a message. Accepting
-- it may grant customer overrides, which its items then name.
CREATE TABLE feature_request (
    id                   UUID PRIMARY KEY,
    tenant_id            UUID                       NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id          UUID                       NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    subscription_id      UUID REFERENCES subscription (id) ON DELETE SET NULL,
    -- No foreign key: rolling the entitlements release back drops `resource`.
    resource_id          UUID,
    license_id           UUID REFERENCES issued_license (id) ON DELETE SET NULL,
    source               "FeatureRequestSourceEnum" NOT NULL,
    message              TEXT                       NOT NULL DEFAULT '' CHECK (length(message) <= 4000),
    requested_by         TEXT CHECK (length(requested_by) <= 320),
    created_by           UUID,
    created_by_kind      "ActorTypeEnum",
    status               "FeatureRequestStatusEnum" NOT NULL DEFAULT 'OPEN',
    resolution_note      TEXT CHECK (length(resolution_note) <= 4000),
    resolved_at          TIMESTAMPTZ,
    resolved_by          UUID,
    resolved_by_kind     "ActorTypeEnum",
    customer_message     TEXT CHECK (length(customer_message) <= 4000),
    customer_notified_at TIMESTAMPTZ,
    created_at           TIMESTAMPTZ                NOT NULL DEFAULT now(),
    updated_at           TIMESTAMPTZ                NOT NULL DEFAULT now()
);

CREATE INDEX feature_request_tenant_status_idx ON feature_request (tenant_id, status, id DESC);
CREATE INDEX feature_request_customer_idx ON feature_request (customer_id, id DESC);
CREATE INDEX feature_request_subscription_idx ON feature_request (subscription_id)
    WHERE subscription_id IS NOT NULL;
CREATE INDEX feature_request_resource_idx ON feature_request (resource_id)
    WHERE resource_id IS NOT NULL;
CREATE INDEX feature_request_license_idx ON feature_request (license_id)
    WHERE license_id IS NOT NULL;

-- One thing a request asks for: a feature (with a value: a limit, a value; none for a switch), a
-- plan, an add-on or a product, a trial of it, and the override accepting a feature granted.
CREATE TABLE feature_request_item (
    id                 UUID PRIMARY KEY,
    feature_request_id UUID     NOT NULL REFERENCES feature_request (id) ON DELETE CASCADE,
    tenant_id          UUID     NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    feature_id         UUID REFERENCES feature (id) ON DELETE CASCADE,
    plan_id            UUID REFERENCES plan (id) ON DELETE CASCADE,
    add_on_id          UUID REFERENCES add_on (id) ON DELETE CASCADE,
    product_id         UUID REFERENCES product (id) ON DELETE CASCADE,
    position           SMALLINT NOT NULL,
    requested_value    TEXT CHECK (length(requested_value) <= 200),
    trial_days         INT CHECK (trial_days BETWEEN 1 AND 365),
    entitlement_id     UUID,
    CHECK (num_nonnulls(feature_id, plan_id, add_on_id, product_id) = 1),
    CHECK (feature_id IS NOT NULL OR (requested_value IS NULL AND entitlement_id IS NULL)),
    UNIQUE NULLS NOT DISTINCT (feature_request_id, feature_id, plan_id, add_on_id, product_id)
);

CREATE INDEX feature_request_item_feature_idx ON feature_request_item (tenant_id, feature_id)
    WHERE feature_id IS NOT NULL;
CREATE INDEX feature_request_item_plan_idx ON feature_request_item (tenant_id, plan_id)
    WHERE plan_id IS NOT NULL;
CREATE INDEX feature_request_item_add_on_idx ON feature_request_item (tenant_id, add_on_id)
    WHERE add_on_id IS NOT NULL;
CREATE INDEX feature_request_item_product_idx ON feature_request_item (tenant_id, product_id)
    WHERE product_id IS NOT NULL;
