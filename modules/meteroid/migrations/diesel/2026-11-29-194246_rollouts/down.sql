ALTER TABLE subscription_term DROP COLUMN renewal_rollout_id, DROP COLUMN renewal_terms;
ALTER TABLE subscription_phase DROP COLUMN rollout_id;
DROP TABLE rollout_event;
DROP TABLE rollout_subscription;
DROP TABLE rollout;

-- The Lab's own rollout tables, as 2026-11-29-192149_workflows_and_intelligence made them.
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
