SET LOCAL lock_timeout = '5s';

-- Customer activation, computed in ClickHouse: Postgres keeps what is written here (acquisition,
-- stamps metering and the API record, the definition, the state announced), and every table the
-- activation readings need is projected, so it carries a commit stamp and leaves a tombstone.

-- Where a customer came from. The first touch is written once; motion and partner stay editable.
CREATE TABLE customer_acquisition
(
    customer_id        UUID PRIMARY KEY REFERENCES customer (id) ON DELETE CASCADE,
    tenant_id          UUID         NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    source             TEXT,
    medium             TEXT,
    campaign           TEXT,
    content            TEXT,
    term               TEXT,
    landing_page       TEXT,
    referrer           TEXT,
    touched_at         TIMESTAMP(3),
    motion             TEXT CHECK (motion IN ('SELF_SERVE', 'SALES', 'PARTNER')),
    partner            TEXT,
    captured_via       TEXT         NOT NULL CHECK (captured_via IN ('API', 'CHECKOUT', 'IMPORT', 'APP')),
    created_at         TIMESTAMP(3) NOT NULL DEFAULT now(),
    updated_at         TIMESTAMP(3) NOT NULL DEFAULT now(),
    store_committed_at TIMESTAMPTZ  NOT NULL DEFAULT clock_timestamp()
);

-- A tenant's own milestones: a usage threshold over metered events, or reported through the API.
CREATE TABLE milestone_definition
(
    id          UUID PRIMARY KEY,
    tenant_id   UUID         NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    code        TEXT         NOT NULL CHECK (code ~ '^[a-z][a-z0-9_]{1,47}$'),
    name        TEXT         NOT NULL,
    description TEXT,
    kind        TEXT         NOT NULL CHECK (kind IN ('USAGE', 'REPORTED')),
    config      JSONB        NOT NULL DEFAULT '{}'::jsonb,
    -- Bumped when a usage rule changes; stamps of earlier revisions are re-derived.
    revision    INT          NOT NULL DEFAULT 1,
    archived_at TIMESTAMP(3),
    created_at  TIMESTAMP(3) NOT NULL DEFAULT now(),
    updated_at  TIMESTAMP(3) NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, code)
);

-- The milestones billing data cannot tell: the first usage event and usage thresholds (from
-- metering), and those the tenant reports. The billing ones are read from the projected facts.
CREATE TABLE customer_milestone_stamp
(
    id                 UUID PRIMARY KEY,
    tenant_id          UUID         NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id        UUID         NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    -- FIRST_EVENT_INGESTED, or a milestone definition's code.
    code               TEXT         NOT NULL,
    definition_id      UUID REFERENCES milestone_definition (id) ON DELETE CASCADE,
    revision           INT          NOT NULL DEFAULT 1,
    occurred_at        TIMESTAMP(3) NOT NULL,
    source             TEXT         NOT NULL CHECK (source IN ('METERING', 'API')),
    idempotency_key    TEXT,
    properties         JSONB,
    created_at         TIMESTAMP(3) NOT NULL DEFAULT now(),
    store_committed_at TIMESTAMPTZ  NOT NULL DEFAULT clock_timestamp(),
    UNIQUE (tenant_id, customer_id, code)
);

CREATE INDEX idx_customer_milestone_stamp_definition
    ON customer_milestone_stamp (definition_id, revision);

INSERT INTO customer_milestone_stamp (id, tenant_id, customer_id, code, occurred_at, source, created_at)
SELECT gen_random_uuid(), tenant_id, customer_id, 'FIRST_EVENT_INGESTED', occurred_at, 'METERING', created_at
FROM customer_milestone
WHERE milestone = 'FIRST_EVENT_INGESTED';

-- Every other milestone is now computed in ClickHouse from the facts it came from.
DROP TABLE customer_milestone;
DROP TYPE "CustomerMilestoneEnum";

-- The tenant's ordered steps; absent reads as the seeded default.
CREATE TABLE activation_definition
(
    tenant_id        UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    version          INT          NOT NULL,
    -- [{"code": "...", "required": bool}], in order.
    steps            JSONB        NOT NULL,
    activated_step   TEXT         NOT NULL,
    stall_after_days INT          NOT NULL DEFAULT 14 CHECK (stall_after_days BETWEEN 1 AND 365),
    updated_by       UUID REFERENCES "user" (id) ON DELETE SET NULL,
    updated_at       TIMESTAMP(3) NOT NULL DEFAULT now()
);

-- What the worker last announced per customer: it diffs the state ClickHouse computes against
-- it, and writes the change with its webhooks. Projected back for the readings.
CREATE TABLE customer_activation_state
(
    customer_id        UUID PRIMARY KEY REFERENCES customer (id) ON DELETE CASCADE,
    tenant_id          UUID         NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    definition_version INT          NOT NULL,
    anchored_at        TIMESTAMP(3) NOT NULL,
    status             TEXT         NOT NULL CHECK (status IN ('IN_PROGRESS', 'STALLED', 'COMPLETED')),
    stage              TEXT,
    next_step          TEXT,
    subscribed_at      TIMESTAMP(3),
    first_invoiced_at  TIMESTAMP(3),
    first_paid_at      TIMESTAMP(3),
    activated_at       TIMESTAMP(3),
    last_progress_at   TIMESTAMP(3) NOT NULL,
    stall_reason       TEXT CHECK (stall_reason IN ('PAYMENT_FAILED', 'INVOICE_OVERDUE', 'CHECKOUT_ABANDONED',
                                                    'SIGNED_NOT_BILLING', 'QUOTE_IDLE', 'NO_USAGE',
                                                    'NO_PROGRESS')),
    stalled_since      TIMESTAMP(3),
    mrr_cents          BIGINT       NOT NULL DEFAULT 0,
    unpaid_cents       BIGINT       NOT NULL DEFAULT 0,
    currency           TEXT         NOT NULL,
    plan_id            UUID REFERENCES plan (id) ON DELETE SET NULL,
    -- Step code -> when it was reached: a step new here is announced.
    milestones         JSONB        NOT NULL DEFAULT '{}',
    updated_at         TIMESTAMP(3) NOT NULL DEFAULT now(),
    store_committed_at TIMESTAMPTZ  NOT NULL DEFAULT clock_timestamp()
);

-- When the worker last refreshed a tenant's state: the readings' "as of".
CREATE TABLE customer_activation_refresh
(
    tenant_id    UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    refreshed_at TIMESTAMP(3) NOT NULL
);

-- Commit stamps for the projection's keyset. subscription and checkout_session are read by the
-- release conversion, which adds the column first (COLUMNS_THE_CONVERSION_READS).
ALTER TABLE subscription ADD COLUMN IF NOT EXISTS store_committed_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp();
ALTER TABLE checkout_session ADD COLUMN IF NOT EXISTS store_committed_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp();
ALTER TABLE customer_payment_method ADD COLUMN store_committed_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp();

CREATE TRIGGER trg_subscription_store_committed_at
    BEFORE INSERT OR UPDATE ON subscription
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE TRIGGER trg_checkout_session_store_committed_at
    BEFORE INSERT OR UPDATE ON checkout_session
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE TRIGGER trg_customer_payment_method_store_committed_at
    BEFORE INSERT OR UPDATE ON customer_payment_method
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE TRIGGER trg_customer_acquisition_store_committed_at
    BEFORE INSERT OR UPDATE ON customer_acquisition
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE TRIGGER trg_customer_milestone_stamp_store_committed_at
    BEFORE INSERT OR UPDATE ON customer_milestone_stamp
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE TRIGGER trg_customer_activation_state_store_committed_at
    BEFORE INSERT OR UPDATE ON customer_activation_state
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();

CREATE INDEX idx_subscription_store_committed_at ON subscription (store_committed_at, id);
CREATE INDEX idx_checkout_session_store_committed_at ON checkout_session (store_committed_at, id);
CREATE INDEX idx_customer_payment_method_store_committed_at ON customer_payment_method (store_committed_at, id);
CREATE INDEX idx_customer_acquisition_store_committed_at ON customer_acquisition (store_committed_at, customer_id);
CREATE INDEX idx_customer_milestone_stamp_store_committed_at ON customer_milestone_stamp (store_committed_at, id);
CREATE INDEX idx_customer_activation_state_store_committed_at
    ON customer_activation_state (store_committed_at, customer_id);

-- A hard-deleted projected row leaves a tombstone: TG_ARGV[0] names the table, TG_ARGV[1] the key.
CREATE FUNCTION analytics_tombstone_row() RETURNS trigger AS $$
DECLARE
    owner UUID := (to_jsonb(OLD) ->> 'tenant_id')::uuid;
    key   UUID := (to_jsonb(OLD) ->> TG_ARGV[1])::uuid;
BEGIN
    IF owner IS NULL AND TG_TABLE_NAME = 'slot_transaction' THEN
        owner := (SELECT tenant_id FROM subscription WHERE id = OLD.subscription_id);
    END IF;
    IF EXISTS (SELECT 1 FROM tenant WHERE id = owner) THEN
        INSERT INTO analytics_tombstone (table_name, id, tenant_id)
        VALUES (TG_ARGV[0], key, owner)
        ON CONFLICT (table_name, id) DO UPDATE SET deleted_at = clock_timestamp();
    END IF;
    RETURN OLD;
END
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_subscription_analytics_tombstone
    AFTER DELETE ON subscription
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_row('subscription', 'id');
-- A subscription's seat transactions go with it, after it: tombstoned while its tenant is known.
CREATE FUNCTION analytics_tombstone_subscription_slots() RETURNS trigger AS $$
BEGIN
    INSERT INTO analytics_tombstone (table_name, id, tenant_id)
    SELECT 'slot_transaction', st.id, OLD.tenant_id
    FROM slot_transaction st
    WHERE st.subscription_id = OLD.id
      AND EXISTS (SELECT 1 FROM tenant WHERE id = OLD.tenant_id)
    ON CONFLICT (table_name, id) DO UPDATE SET deleted_at = clock_timestamp();
    RETURN OLD;
END
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_subscription_slots_analytics_tombstone
    BEFORE DELETE ON subscription
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_subscription_slots();
CREATE TRIGGER trg_checkout_session_analytics_tombstone
    AFTER DELETE ON checkout_session
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_row('checkout_session', 'id');
CREATE TRIGGER trg_customer_payment_method_analytics_tombstone
    AFTER DELETE ON customer_payment_method
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_row('customer_payment_method', 'id');
CREATE TRIGGER trg_slot_transaction_analytics_tombstone
    AFTER DELETE ON slot_transaction
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_row('slot_transaction', 'id');
CREATE TRIGGER trg_customer_acquisition_analytics_tombstone
    AFTER DELETE ON customer_acquisition
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_row('customer_acquisition', 'customer_id');
CREATE TRIGGER trg_customer_milestone_stamp_analytics_tombstone
    AFTER DELETE ON customer_milestone_stamp
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_row('customer_milestone_stamp', 'id');
CREATE TRIGGER trg_customer_activation_state_analytics_tombstone
    AFTER DELETE ON customer_activation_state
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_row('customer_activation_state', 'customer_id');

-- A trial changes what a subscription's activation steps are: noted like its other rows, and the
-- activity re-projects the subscription.
CREATE TRIGGER trg_subscription_trial_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_trial
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity();
CREATE INDEX idx_subscription_activity_updated_at ON subscription_activity (updated_at, subscription_id);
