-- Rollouts (ADR-0024): one change carried to the live subscriptions of a cohort. The Lab's own
-- rollout (ADR-0023) is replaced: a scenario now creates one of these.
SET LOCAL lock_timeout = '5s';

DROP TABLE IF EXISTS pricing_rollout_approval;
DROP TABLE IF EXISTS pricing_rollout_assignment;
DROP TABLE IF EXISTS pricing_rollout;

CREATE TABLE rollout (
    id                     UUID PRIMARY KEY,
    tenant_id              UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    name                   TEXT        NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    kind                   TEXT        NOT NULL
        CHECK (kind IN ('VERSION_MOVE', 'PLAN_MOVE', 'INDEXATION')),
    source_plan_id         UUID        NOT NULL REFERENCES plan (id) ON DELETE RESTRICT,
    -- Empty: every version of the source plan but the target.
    source_version_ids     UUID[]      NOT NULL DEFAULT '{}',
    target_plan_version_id UUID REFERENCES plan_version (id) ON DELETE RESTRICT,
    index_percent          NUMERIC CHECK (index_percent > -100 AND index_percent <= 100),
    -- A plan move that archives its source plan when scheduled.
    retire_source          BOOLEAN     NOT NULL DEFAULT FALSE,
    currencies             TEXT[]      NOT NULL DEFAULT '{}',
    -- Empty: every customer; else only these.
    customer_ids           UUID[]      NOT NULL DEFAULT '{}',
    excluded_customer_ids  UUID[]      NOT NULL DEFAULT '{}',
    -- The customer list's filters it was created with, kept for display.
    customer_filter        JSONB,
    idempotency_key        TEXT CHECK (length(idempotency_key) BETWEEN 1 AND 255),
    settings               JSONB       NOT NULL,
    -- Where it was planned from: {"lab": {"experiment_id", "candidate_id"}}; null by hand.
    origin                 JSONB,
    status                 TEXT        NOT NULL DEFAULT 'DRAFT'
        CHECK (status IN ('DRAFT', 'PENDING_APPROVAL', 'APPROVED', 'SCHEDULED', 'COMPLETED',
                          'CANCELLED')),
    -- Bumped by every edit of what the proposals read: rows of an older one are prepared again.
    revision               INTEGER     NOT NULL DEFAULT 0,
    requested_by           UUID,
    requested_at           TIMESTAMPTZ,
    approved_by            UUID,
    approved_at            TIMESTAMPTZ,
    self_approved          BOOLEAN     NOT NULL DEFAULT FALSE,
    scheduled_by           UUID,
    scheduled_at           TIMESTAMPTZ,
    -- Owners decide by it; past it, the review default does.
    review_due_on          DATE,
    review_reminded_at     TIMESTAMPTZ,
    finished_at            TIMESTAMPTZ,
    created_by             UUID,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((kind = 'INDEXATION') = (index_percent IS NOT NULL)),
    CHECK ((kind = 'INDEXATION') = (target_plan_version_id IS NULL)),
    CHECK (NOT retire_source OR kind = 'PLAN_MOVE')
);
CREATE INDEX rollout_tenant_idx ON rollout (tenant_id, created_at DESC);
CREATE UNIQUE INDEX rollout_idempotency_idx ON rollout (tenant_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;
CREATE INDEX rollout_review_due_idx ON rollout (review_due_on) WHERE status = 'SCHEDULED';

CREATE TABLE rollout_subscription (
    rollout_id      UUID        NOT NULL REFERENCES rollout (id) ON DELETE CASCADE,
    subscription_id UUID        NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    tenant_id       UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id     UUID        NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    -- The rollout's revision the proposal was prepared on; -1 before the first.
    revision        INTEGER     NOT NULL DEFAULT -1,
    status          TEXT        NOT NULL DEFAULT 'PREPARING'
        CHECK (status IN ('PREPARING', 'READY', 'LEFT_OUT', 'BLOCKED', 'WRITTEN', 'APPLIED',
                          'CHANGED', 'WITHDRAWN', 'SUPERSEDED', 'FAILED')),
    -- Why it is left out, blocked, changed, superseded or failed.
    detail          TEXT,
    left_out_by_hand BOOLEAN    NOT NULL DEFAULT FALSE,
    segment         TEXT CHECK (segment IN ('SELF_SERVE', 'SALES_LED')),
    segment_reasons TEXT[]      NOT NULL DEFAULT '{}',
    segment_by_hand BOOLEAN     NOT NULL DEFAULT FALSE,
    owner_user_id   UUID,
    track           TEXT CHECK (track IN ('AT_RENEWAL', 'TERM_END', 'RAMP', 'DELAYED', 'PAY_LESS')),
    effective_date  DATE,
    ramp_from       DATE CHECK (ramp_from < effective_date),
    notice_on       DATE,
    currency        TEXT,
    -- The recurring amount of a period before and after, discounts taken off, in minor units.
    before_cents    BIGINT,
    after_cents     BIGINT,
    period_months   INTEGER,
    -- The prices, the ops to write and what they end (`Proposal`).
    proposal        JSONB,
    -- A month before and after, usage included: the Lab's replay, or the last period rebilled.
    estimate        JSONB,
    review          TEXT        NOT NULL DEFAULT 'NONE'
        CHECK (review IN ('NONE', 'PENDING', 'ACCEPTED', 'ADJUSTED', 'KEPT')),
    -- The owner's prices by plan component and date, for ADJUSTED.
    adjustment      JSONB,
    reviewed_by     UUID,
    reviewed_at     TIMESTAMPTZ,
    -- Decided by the review default at the deadline, not by its owner.
    review_defaulted BOOLEAN    NOT NULL DEFAULT FALSE,
    notify          BOOLEAN     NOT NULL DEFAULT TRUE,
    -- Held by the worker pass preparing or writing it; expires if that pass dies.
    claimed_until   TIMESTAMPTZ,
    written_at      TIMESTAMPTZ,
    applied_at      TIMESTAMPTZ,
    notice_sent_at  TIMESTAMPTZ,
    -- Told the change it was noticed of is withdrawn.
    retraction_sent_at TIMESTAMPTZ,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (rollout_id, subscription_id)
);
CREATE INDEX rollout_subscription_status_idx ON rollout_subscription (rollout_id, status);
CREATE INDEX rollout_subscription_subscription_idx ON rollout_subscription (subscription_id);
CREATE INDEX rollout_subscription_notice_idx ON rollout_subscription (notice_on)
    WHERE status = 'WRITTEN' AND notice_sent_at IS NULL;

CREATE TABLE rollout_event (
    id              UUID PRIMARY KEY,
    rollout_id      UUID        NOT NULL REFERENCES rollout (id) ON DELETE CASCADE,
    tenant_id       UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    subscription_id UUID,
    kind            TEXT        NOT NULL CHECK (kind IN
        ('CREATED', 'EDITED', 'REQUESTED', 'APPROVED', 'SELF_APPROVED', 'SENT_BACK', 'SCHEDULED',
         'CANCELLED', 'COMPLETED', 'COMMENT', 'REVIEWED', 'LEFT_OUT', 'INCLUDED', 'SEGMENTED',
         'WITHDRAWN', 'REVIEW_REMINDED', 'REVIEW_DEFAULTED')),
    actor           UUID,
    comment         TEXT CHECK (length(comment) <= 2000),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX rollout_event_rollout_idx ON rollout_event (rollout_id, created_at);

-- What a rollout wrote on a subscription: its phases, and a contract's next renewal (§5). The
-- release conversion may have added the columns bare: their keys are added on their own.
ALTER TABLE subscription_phase ADD COLUMN IF NOT EXISTS rollout_id UUID;
ALTER TABLE subscription_phase ADD CONSTRAINT subscription_phase_rollout_id_fkey
    FOREIGN KEY (rollout_id) REFERENCES rollout (id) ON DELETE SET NULL;
ALTER TABLE subscription_term ADD COLUMN IF NOT EXISTS renewal_terms JSONB,
    ADD COLUMN IF NOT EXISTS renewal_rollout_id UUID;
ALTER TABLE subscription_term ADD CONSTRAINT subscription_term_renewal_rollout_id_fkey
    FOREIGN KEY (renewal_rollout_id) REFERENCES rollout (id) ON DELETE SET NULL;
