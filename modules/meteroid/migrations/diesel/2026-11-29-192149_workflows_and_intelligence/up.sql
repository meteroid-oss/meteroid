-- Workflows (ADR-0016) and their usage, Intelligence's SQL access and data pipeline, and the
-- Pricing Lab (ADR-0023).
SET LOCAL lock_timeout = '5s';

-- ══ workflows ══
-- Workflows (ADR-0016): a workflow's draft and its frozen versions, the runs a version starts and
-- each step a run executes. Rows are owned by the workflows module; the matcher reads every
-- outbox event from the `workflow_engine` queue.
ALTER TYPE "ActorTypeEnum" ADD VALUE IF NOT EXISTS 'WORKFLOW';

CREATE TYPE "WorkflowTriggerTypeEnum" AS ENUM ('EVENT', 'SCHEDULE', 'MANUAL');
CREATE TYPE "WorkflowRunStatusEnum" AS ENUM ('PENDING', 'RUNNING', 'WAITING', 'SUCCEEDED', 'FAILED', 'CANCELLED');
CREATE TYPE "WorkflowStepStatusEnum" AS ENUM ('RUNNING', 'SUCCEEDED', 'FAILED', 'SKIPPED');

CREATE TABLE workflow (
    id                UUID PRIMARY KEY,
    tenant_id         UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    name              TEXT NOT NULL,
    description       TEXT,
    draft             JSONB NOT NULL,
    active_version_id UUID,
    -- Copied from the active version, for the matcher and the scheduler.
    trigger_type      "WorkflowTriggerTypeEnum",
    trigger_event     TEXT,
    next_fire_at      TIMESTAMPTZ,
    created_by        UUID,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    archived_at       TIMESTAMPTZ
);

CREATE INDEX workflow_tenant_idx ON workflow (tenant_id, created_at DESC) WHERE archived_at IS NULL;
CREATE INDEX workflow_event_idx ON workflow (tenant_id, trigger_event)
    WHERE active_version_id IS NOT NULL AND trigger_type = 'EVENT';
CREATE INDEX workflow_schedule_due_idx ON workflow (next_fire_at)
    WHERE active_version_id IS NOT NULL AND trigger_type = 'SCHEDULE';

CREATE TABLE workflow_version (
    id          UUID PRIMARY KEY,
    tenant_id   UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    workflow_id UUID NOT NULL REFERENCES workflow (id) ON DELETE CASCADE,
    version     INTEGER NOT NULL,
    definition  JSONB NOT NULL,
    -- The API v2 version its actions are sent at, fixed when activated.
    api_version TEXT NOT NULL,
    note        TEXT,
    created_by  UUID,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (workflow_id, version)
);

ALTER TABLE workflow
    ADD CONSTRAINT workflow_active_version_fkey
    FOREIGN KEY (active_version_id) REFERENCES workflow_version (id);

CREATE TABLE workflow_run (
    id               UUID PRIMARY KEY,
    tenant_id        UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    workflow_id      UUID NOT NULL REFERENCES workflow (id) ON DELETE CASCADE,
    version_id       UUID NOT NULL REFERENCES workflow_version (id) ON DELETE CASCADE,
    trigger_type     "WorkflowTriggerTypeEnum" NOT NULL,
    trigger_event_id UUID,
    idempotency_key  TEXT,
    status           "WorkflowRunStatusEnum" NOT NULL,
    -- The path to the next node to execute, loop indexes included.
    position         JSONB NOT NULL DEFAULT '[]'::jsonb,
    context          JSONB NOT NULL,
    -- The runs whose actions caused the trigger event, oldest first (recursion guard).
    origin           JSONB NOT NULL DEFAULT '[]'::jsonb,
    next_wake_at     TIMESTAMPTZ,
    locked_until     TIMESTAMPTZ,
    error_code       TEXT,
    error_message    TEXT,
    failed_node_id   TEXT,
    created_by       UUID,
    started_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at      TIMESTAMPTZ
);

CREATE UNIQUE INDEX workflow_run_trigger_event_idx ON workflow_run (workflow_id, trigger_event_id)
    WHERE trigger_event_id IS NOT NULL;
CREATE UNIQUE INDEX workflow_run_idempotency_idx ON workflow_run (workflow_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;
CREATE INDEX workflow_run_due_idx ON workflow_run (next_wake_at)
    WHERE status IN ('PENDING', 'WAITING');
CREATE INDEX workflow_run_lease_idx ON workflow_run (locked_until) WHERE status = 'RUNNING';
CREATE INDEX workflow_run_tenant_idx ON workflow_run (tenant_id, started_at DESC, id DESC);
CREATE INDEX workflow_run_workflow_idx ON workflow_run (workflow_id, started_at DESC, id DESC);
-- Daily counts of a tenant's runs, read from the index alone.
CREATE INDEX workflow_run_stats_idx ON workflow_run (tenant_id, started_at) INCLUDE (workflow_id, status);
CREATE INDEX workflow_run_finished_idx ON workflow_run (finished_at) WHERE finished_at IS NOT NULL;

CREATE TABLE workflow_step_run (
    id            UUID PRIMARY KEY,
    tenant_id     UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    run_id        UUID NOT NULL REFERENCES workflow_run (id) ON DELETE CASCADE,
    node_id       TEXT NOT NULL,
    -- Loop indexes from the outermost loop, dot-separated; empty outside any loop.
    iteration     TEXT NOT NULL DEFAULT '',
    kind          TEXT NOT NULL,
    status        "WorkflowStepStatusEnum" NOT NULL,
    attempts      INTEGER NOT NULL DEFAULT 0,
    input         JSONB,
    output        JSONB,
    error_code    TEXT,
    error_message TEXT,
    request_id    TEXT,
    started_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at   TIMESTAMPTZ,
    -- The customer a step moving money acted for: kept when the run is slimmed, for the cap.
    subject       TEXT,
    -- The invoice it acted on: creating and finalizing one invoice count once toward the cap.
    money_object  TEXT,
    UNIQUE (run_id, node_id, iteration)
);
CREATE INDEX workflow_step_run_subject_idx ON workflow_step_run (tenant_id, subject, started_at)
    WHERE subject IS NOT NULL;

-- The latest events of each type, rendered as a trigger sees them: what a draft is tried on.
CREATE TABLE workflow_event_sample (
    id         UUID PRIMARY KEY,
    tenant_id  UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    event_type TEXT NOT NULL,
    envelope   JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX workflow_event_sample_idx ON workflow_event_sample (tenant_id, event_type, created_at DESC);
CREATE INDEX workflow_event_sample_created_idx ON workflow_event_sample (created_at);

SELECT pgmq.create('workflow_engine');
SELECT pgmq.bind_topic('#', 'workflow_engine');

-- ══ intelligence_sql ══
-- Intelligence > SQL: saved queries and the run log (who ran what, from the app or the API).
ALTER TYPE "StoredObjectKindEnum" ADD VALUE IF NOT EXISTS 'SQL_RESULT';

CREATE TABLE sql_saved_query
(
    id            UUID PRIMARY KEY,
    tenant_id     UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    name          TEXT      NOT NULL,
    description   TEXT,
    sql           TEXT      NOT NULL,
    -- Chart settings of the workbench, opaque to the backend.
    visualization JSONB     NOT NULL DEFAULT '{}'::jsonb,
    -- Default values of the query's `{name:Type}` parameters, as text.
    parameters    JSONB     NOT NULL DEFAULT '{}'::jsonb,
    created_by    UUID REFERENCES "user" (id) ON DELETE SET NULL,
    created_at    TIMESTAMP NOT NULL DEFAULT now(),
    updated_at    TIMESTAMP NOT NULL DEFAULT now()
);

CREATE INDEX idx_sql_saved_query_tenant ON sql_saved_query (tenant_id, updated_at DESC);

CREATE TABLE sql_query_run
(
    id             UUID PRIMARY KEY,
    tenant_id      UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    saved_query_id UUID REFERENCES sql_saved_query (id) ON DELETE SET NULL,
    user_id        UUID REFERENCES "user" (id) ON DELETE SET NULL,
    api_token_id   UUID REFERENCES api_token (id) ON DELETE SET NULL,
    sql            TEXT      NOT NULL,
    succeeded      BOOLEAN   NOT NULL,
    error          TEXT,
    row_count      INTEGER,
    elapsed_ms     BIGINT,
    rows_read      BIGINT,
    bytes_read     BIGINT,
    -- Recorded before the query runs; unset while it runs.
    finished_at    TIMESTAMP,
    -- Counted against the organization's quotas: false when the platform failed the run.
    charged        BOOLEAN   NOT NULL DEFAULT TRUE,
    -- More rows matched than the run returned.
    truncated      BOOLEAN   NOT NULL DEFAULT FALSE,
    -- The CSV of an export is kept for download (`sql_result/{run id}.csv`), for 7 days.
    result_stored  BOOLEAN   NOT NULL DEFAULT FALSE,
    created_at     TIMESTAMP NOT NULL DEFAULT now()
);

CREATE INDEX idx_sql_query_run_tenant ON sql_query_run (tenant_id, created_at DESC);
CREATE INDEX idx_sql_query_run_saved_query ON sql_query_run (saved_query_id);
CREATE INDEX idx_sql_query_run_unfinished ON sql_query_run (created_at) WHERE finished_at IS NULL;
CREATE INDEX idx_sql_query_run_result ON sql_query_run (created_at) WHERE result_stored;
CREATE INDEX idx_sql_query_run_created ON sql_query_run (created_at);

-- A saved query run on a schedule (UTC), its CSV emailed to the recipients.
CREATE TABLE sql_query_schedule
(
    id             UUID PRIMARY KEY,
    tenant_id      UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    saved_query_id UUID      NOT NULL UNIQUE REFERENCES sql_saved_query (id) ON DELETE CASCADE,
    frequency      TEXT      NOT NULL CHECK (frequency IN ('DAILY', 'WEEKLY', 'MONTHLY')),
    hour_utc       SMALLINT  NOT NULL CHECK (hour_utc BETWEEN 0 AND 23),
    -- ISO weekday (1 = Monday) when weekly, day of the month (1 to 28) when monthly.
    day            SMALLINT,
    recipients     TEXT[]    NOT NULL DEFAULT '{}',
    enabled        BOOLEAN   NOT NULL DEFAULT TRUE,
    next_run_at    TIMESTAMP NOT NULL,
    created_by     UUID REFERENCES "user" (id) ON DELETE SET NULL,
    created_at     TIMESTAMP NOT NULL DEFAULT now(),
    updated_at     TIMESTAMP NOT NULL DEFAULT now()
);

CREATE INDEX idx_sql_query_schedule_due ON sql_query_schedule (next_run_at) WHERE enabled;
CREATE INDEX idx_sql_query_schedule_tenant ON sql_query_schedule (tenant_id);

ALTER TABLE sql_query_run
    ADD COLUMN schedule_id UUID REFERENCES sql_query_schedule (id) ON DELETE SET NULL;
CREATE INDEX idx_sql_query_run_schedule ON sql_query_run (schedule_id, created_at DESC);

-- Secret keys that may run SQL over the REST API: none until granted.
CREATE TABLE sql_api_key
(
    api_token_id UUID PRIMARY KEY REFERENCES api_token (id) ON DELETE CASCADE,
    tenant_id    UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    created_at   TIMESTAMP NOT NULL DEFAULT now()
);
CREATE INDEX idx_sql_api_key_tenant ON sql_api_key (tenant_id);

-- Commit markers for the coupon, applied coupon and quote projections (SQL access), as on the
-- other projected tables: trigger-maintained, re-stamped on every write.
ALTER TABLE coupon ADD COLUMN store_committed_at timestamptz;
UPDATE coupon SET store_committed_at = COALESCE(updated_at, created_at);
ALTER TABLE coupon
    ALTER COLUMN store_committed_at SET NOT NULL,
    ALTER COLUMN store_committed_at SET DEFAULT clock_timestamp();
CREATE TRIGGER trg_coupon_store_committed_at
    BEFORE INSERT OR UPDATE ON coupon
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE INDEX idx_coupon_store_committed_at ON coupon (store_committed_at, id);

-- The marker changes with every write: bookkeeping, like the use counts, for the subscription's
-- updated_at. The trigger goes before the backfill, which changes no subscription.
DROP TRIGGER trg_applied_coupon_touch ON applied_coupon;
ALTER TABLE applied_coupon ADD COLUMN store_committed_at timestamptz;
UPDATE applied_coupon SET store_committed_at = COALESCE(last_applied_at, created_at);
ALTER TABLE applied_coupon
    ALTER COLUMN store_committed_at SET NOT NULL,
    ALTER COLUMN store_committed_at SET DEFAULT clock_timestamp();
CREATE TRIGGER trg_applied_coupon_store_committed_at
    BEFORE INSERT OR UPDATE ON applied_coupon
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE INDEX idx_applied_coupon_store_committed_at ON applied_coupon (store_committed_at, id);
CREATE TRIGGER trg_applied_coupon_touch
    AFTER INSERT OR UPDATE OR DELETE ON applied_coupon
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity('applied_count', 'applied_amount',
                                                             'last_applied_at',
                                                             'store_committed_at');

ALTER TABLE quote ADD COLUMN store_committed_at timestamptz;
UPDATE quote SET store_committed_at = COALESCE(updated_at, created_at);
ALTER TABLE quote
    ALTER COLUMN store_committed_at SET NOT NULL,
    ALTER COLUMN store_committed_at SET DEFAULT clock_timestamp();
CREATE TRIGGER trg_quote_store_committed_at
    BEFORE INSERT OR UPDATE ON quote
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE INDEX idx_quote_store_committed_at ON quote (store_committed_at, id);

-- Hard-deleted coupons and redemptions, so the projection writes a tombstone for each: the
-- keyset scan alone never sees a row again once it is gone. A tenant's deletion records none:
-- its ClickHouse rows are purged with it.
CREATE TABLE analytics_tombstone
(
    table_name TEXT        NOT NULL,
    id         UUID        NOT NULL,
    tenant_id  UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    deleted_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (table_name, id)
);
CREATE INDEX idx_analytics_tombstone_deleted ON analytics_tombstone (table_name, deleted_at, id);

CREATE FUNCTION analytics_tombstone_coupon() RETURNS trigger AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM tenant WHERE id = OLD.tenant_id) THEN
        INSERT INTO analytics_tombstone (table_name, id, tenant_id)
        VALUES ('coupon', OLD.id, OLD.tenant_id)
        ON CONFLICT (table_name, id) DO UPDATE SET deleted_at = clock_timestamp();
    END IF;
    RETURN OLD;
END
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_coupon_analytics_tombstone
    AFTER DELETE ON coupon
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_coupon();

CREATE FUNCTION analytics_tombstone_applied_coupon() RETURNS trigger AS $$
DECLARE
    owner UUID := COALESCE(
        (SELECT tenant_id FROM subscription WHERE id = OLD.subscription_id),
        (SELECT tenant_id FROM coupon WHERE id = OLD.coupon_id));
BEGIN
    IF EXISTS (SELECT 1 FROM tenant WHERE id = owner) THEN
        INSERT INTO analytics_tombstone (table_name, id, tenant_id)
        VALUES ('applied_coupon', OLD.id, owner)
        ON CONFLICT (table_name, id) DO UPDATE SET deleted_at = clock_timestamp();
    END IF;
    RETURN OLD;
END
$$ LANGUAGE plpgsql;
CREATE TRIGGER trg_applied_coupon_analytics_tombstone
    AFTER DELETE ON applied_coupon
    FOR EACH ROW EXECUTE FUNCTION analytics_tombstone_applied_coupon();

-- ══ pricing_experiments ══
-- Pricing Lab (ADR-0023): past billing replayed on scenarios (a plan version and levers over it),
-- and the rollout of one of them. A run without a name is the plan builder's revenue impact.
CREATE TABLE pricing_experiment (
    id                     UUID PRIMARY KEY,
    tenant_id              UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    name                   TEXT CHECK (length(name) BETWEEN 1 AND 120),
    -- The cohort: live subscriptions of these plans, of these versions when any, of these
    -- customers when any. Arrays: checked when written, a deleted plan only empties the cohort.
    plan_ids               UUID[]      NOT NULL CHECK (cardinality(plan_ids) BETWEEN 1 AND 10),
    plan_version_ids       UUID[]      NOT NULL DEFAULT '{}' CHECK (cardinality(plan_version_ids) <= 50),
    customer_ids           UUID[]      NOT NULL DEFAULT '{}' CHECK (cardinality(customer_ids) <= 1000),
    lookback_months        INTEGER     NOT NULL CHECK (lookback_months BETWEEN 1 AND 12),
    sample_size            INTEGER     NOT NULL CHECK (sample_size BETWEEN 1 AND 1000),
    -- An increase over this share of a bill is a price shock.
    shock_percent          INTEGER     NOT NULL DEFAULT 20 CHECK (shock_percent BETWEEN 1 AND 1000),
    status                 TEXT        NOT NULL DEFAULT 'PENDING'
        CHECK (status IN ('PENDING', 'RUNNING', 'COMPLETED', 'FAILED', 'CANCELLED')),
    cohort_size            INTEGER,
    sampled                INTEGER,
    processed              INTEGER     NOT NULL DEFAULT 0,
    reporting_currency     TEXT,
    error                  TEXT,
    created_by             UUID,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    started_at             TIMESTAMPTZ,
    completed_at           TIMESTAMPTZ,
    -- The worker's claim: a result is written only under the run that claimed it.
    run_id                 UUID,
    locked_at              TIMESTAMPTZ
);
CREATE INDEX pricing_experiment_tenant_idx ON pricing_experiment (tenant_id, created_at DESC);
CREATE INDEX pricing_experiment_queue_idx ON pricing_experiment (created_at)
    WHERE status IN ('PENDING', 'RUNNING');

-- A scenario: the subscriptions moved to `plan_version_id` (or left on it), then `levers` in order.
CREATE TABLE pricing_experiment_candidate (
    id              UUID PRIMARY KEY,
    experiment_id   UUID    NOT NULL REFERENCES pricing_experiment (id) ON DELETE CASCADE,
    tenant_id       UUID    NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    plan_version_id UUID    NOT NULL REFERENCES plan_version (id) ON DELETE CASCADE,
    position        INTEGER NOT NULL,
    name            TEXT    NOT NULL CHECK (length(name) BETWEEN 1 AND 80),
    levers          JSONB   NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(levers) = 'array'),
    UNIQUE (experiment_id, position)
);
CREATE INDEX pricing_experiment_candidate_version_idx
    ON pricing_experiment_candidate (tenant_id, plan_version_id);

-- One subscription of the sample on one candidate. Amounts are minor units summed over the
-- replayed invoices, in the subscription's currency; *_monthly_reporting are monthly-normalised and
-- converted to `pricing_experiment.reporting_currency`.
CREATE TABLE pricing_experiment_result (
    candidate_id                UUID    NOT NULL REFERENCES pricing_experiment_candidate (id) ON DELETE CASCADE,
    subscription_id             UUID    NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    experiment_id               UUID    NOT NULL REFERENCES pricing_experiment (id) ON DELETE CASCADE,
    tenant_id                   UUID    NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id                 UUID    NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    currency                    TEXT    NOT NULL,
    exact                       BOOLEAN NOT NULL,
    weight                      NUMERIC NOT NULL CHECK (weight >= 1),
    status                      TEXT    NOT NULL CHECK (status IN ('REPLAYED', 'EXCLUDED', 'FAILED')),
    reason                      TEXT,
    invoices                    INTEGER NOT NULL DEFAULT 0,
    months                      INTEGER NOT NULL DEFAULT 0,
    issued_cents                BIGINT,
    baseline_cents              BIGINT,
    candidate_cents             BIGINT,
    baseline_monthly_reporting  BIGINT,
    candidate_monthly_reporting BIGINT,
    -- What each step of the scenario adds per month (its version, then each lever), in reporting currency.
    step_monthly_reporting      BIGINT[] NOT NULL DEFAULT '{}',
    -- When the change would reach the subscription, and whether a term holds its price till then.
    effective_date              DATE,
    protected                   BOOLEAN NOT NULL DEFAULT FALSE,
    -- Average quantity billed per month, by product, on the subscription's own prices.
    quantities                  JSONB   NOT NULL DEFAULT '{}',
    PRIMARY KEY (candidate_id, subscription_id),
    -- An excluded subscription keeps its baseline when it has invoices: the customer's figure today.
    CONSTRAINT pricing_experiment_result_replayed CHECK (
        (status = 'REPLAYED') = (candidate_cents IS NOT NULL)
        AND (status <> 'REPLAYED' OR baseline_cents IS NOT NULL)
    )
);
CREATE INDEX pricing_experiment_result_experiment_idx
    ON pricing_experiment_result (experiment_id, subscription_id);

-- The rollout of one scenario to the subscriptions it was replayed on.
CREATE TABLE pricing_rollout (
    id                     UUID PRIMARY KEY,
    tenant_id              UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    experiment_id          UUID        NOT NULL REFERENCES pricing_experiment (id) ON DELETE CASCADE,
    candidate_id           UUID        NOT NULL REFERENCES pricing_experiment_candidate (id) ON DELETE CASCADE,
    status                 TEXT        NOT NULL DEFAULT 'DRAFT'
        CHECK (status IN ('DRAFT', 'PENDING_APPROVAL', 'APPROVED', 'SCHEDULED', 'CANCELLED')),
    -- The published version the subscriptions move to; set before scheduling.
    target_plan_version_id UUID REFERENCES plan_version (id) ON DELETE RESTRICT,
    notice_days            INTEGER     NOT NULL DEFAULT 30 CHECK (notice_days BETWEEN 0 AND 180),
    ramp_start             DATE,
    grandfather_months     INTEGER     NOT NULL DEFAULT 6 CHECK (grandfather_months BETWEEN 1 AND 24),
    -- Monthly, in the experiment's reporting currency: above it an account is sales-led.
    sales_led_cents        BIGINT      NOT NULL DEFAULT 300000 CHECK (sales_led_cents >= 0),
    requested_by           UUID,
    requested_at           TIMESTAMPTZ,
    scheduled_by           UUID,
    scheduled_at           TIMESTAMPTZ,
    -- Held by the pass writing the phases, renewed as it goes; expires if it dies.
    scheduling_until       TIMESTAMPTZ,
    scheduling_holder      UUID,
    created_by             UUID,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (candidate_id)
);
CREATE INDEX pricing_rollout_tenant_idx ON pricing_rollout (tenant_id, created_at DESC);

CREATE TABLE pricing_rollout_assignment (
    rollout_id             UUID        NOT NULL REFERENCES pricing_rollout (id) ON DELETE CASCADE,
    subscription_id        UUID        NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    tenant_id              UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id            UUID        NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    rollout_group          TEXT        NOT NULL CHECK (rollout_group IN
        ('PAY_LESS', 'AT_RENEWAL', 'RAMP', 'GRANDFATHERED', 'SALES_LED', 'PROTECTED', 'LEFT_OUT')),
    -- Moved to its group by hand rather than by the rules.
    overridden             BOOLEAN     NOT NULL DEFAULT FALSE,
    effective_date         DATE        NOT NULL,
    -- A ramp's first step: half of each price change from this date.
    ramp_from              DATE CHECK (ramp_from < effective_date),
    notice_on              DATE,
    -- Monthly, in the subscription's currency, as the customer is told.
    baseline_monthly_cents BIGINT      NOT NULL,
    candidate_monthly_cents BIGINT     NOT NULL,
    currency               TEXT        NOT NULL,
    scheduled_at           TIMESTAMPTZ,
    schedule_error         TEXT,
    notice_sent_at         TIMESTAMPTZ,
    PRIMARY KEY (rollout_id, subscription_id)
);
CREATE INDEX pricing_rollout_assignment_notice_idx ON pricing_rollout_assignment (notice_on)
    WHERE scheduled_at IS NOT NULL AND notice_sent_at IS NULL;

CREATE TABLE pricing_rollout_approval (
    rollout_id  UUID        NOT NULL REFERENCES pricing_rollout (id) ON DELETE CASCADE,
    tenant_id   UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    user_id     UUID        NOT NULL,
    decision    TEXT        NOT NULL CHECK (decision IN ('APPROVED', 'REJECTED')),
    comment     TEXT CHECK (length(comment) <= 1000),
    decided_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (rollout_id, user_id)
);

-- ══ data_pipeline ══
-- Data pipeline: each tenant's warehouse export to a bucket it owns (EE intelligence module).

-- One S3-compatible destination per tenant (AWS, GCS through its S3 API, R2, MinIO, …).
CREATE TABLE data_pipeline_destination
(
    tenant_id         UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    endpoint          TEXT      NOT NULL,
    region            TEXT      NOT NULL,
    bucket            TEXT      NOT NULL,
    prefix            TEXT      NOT NULL DEFAULT '',
    path_style        BOOLEAN   NOT NULL DEFAULT false,
    access_key_id     TEXT      NOT NULL,
    -- Sealed with the store's crypt key.
    secret_access_key TEXT      NOT NULL,
    enabled           BOOLEAN   NOT NULL DEFAULT true,
    hour_utc          SMALLINT  NOT NULL DEFAULT 3 CHECK (hour_utc BETWEEN 0 AND 23),
    next_run_at       TIMESTAMP NOT NULL,
    verified_at       TIMESTAMP,
    created_by        UUID REFERENCES "user" (id) ON DELETE SET NULL,
    created_at        TIMESTAMP NOT NULL DEFAULT now(),
    updated_at        TIMESTAMP NOT NULL DEFAULT now()
);
CREATE INDEX idx_data_pipeline_destination_due ON data_pipeline_destination (next_run_at) WHERE enabled;

-- Each export: a full snapshot of every exported view, written under `location`.
CREATE TABLE data_pipeline_run
(
    id          UUID PRIMARY KEY,
    tenant_id   UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    trigger     TEXT      NOT NULL CHECK (trigger IN ('SCHEDULE', 'MANUAL')),
    started_at  TIMESTAMP NOT NULL DEFAULT now(),
    finished_at TIMESTAMP,
    succeeded   BOOLEAN   NOT NULL DEFAULT false,
    error       TEXT,
    location    TEXT,
    -- Per view: name, rows, bytes.
    tables      JSONB     NOT NULL DEFAULT '[]'::jsonb,
    bytes       BIGINT
);
CREATE INDEX idx_data_pipeline_run_tenant ON data_pipeline_run (tenant_id, started_at DESC);
CREATE INDEX idx_data_pipeline_run_unfinished ON data_pipeline_run (started_at) WHERE finished_at IS NULL;

-- ══ workflow_run_object ══
ALTER TYPE "StoredObjectKindEnum" ADD VALUE IF NOT EXISTS 'WORKFLOW_RUN';

-- ══ workflow_usage ══
-- The workflow steps billed, appended as runs advance: a run's billed steps sum its rows. Kept
-- after its run is purged, for what reads usage (our billing) to catch up.
CREATE TABLE workflow_usage (
    id          UUID PRIMARY KEY,
    tenant_id   UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    workflow_id UUID NOT NULL,
    run_id      UUID NOT NULL,
    steps       INTEGER NOT NULL CHECK (steps > 0),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX workflow_usage_run_idx ON workflow_usage (run_id);
-- A plan's step quota, counted over its window.
CREATE INDEX workflow_usage_tenant_idx ON workflow_usage (tenant_id, recorded_at) INCLUDE (steps);
CREATE INDEX workflow_usage_recorded_idx ON workflow_usage (recorded_at, id);

-- A tenant's finished runs, purged after its plan's retention.
CREATE INDEX workflow_run_tenant_finished_idx ON workflow_run (tenant_id, finished_at)
    WHERE finished_at IS NOT NULL;
