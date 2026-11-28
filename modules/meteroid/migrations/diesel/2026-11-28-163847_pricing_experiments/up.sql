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
