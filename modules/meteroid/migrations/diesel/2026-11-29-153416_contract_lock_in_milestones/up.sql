-- How a term may be cancelled before it ends (ADR-0022 §3, R-195): at any time, at a term end
-- only, or with an early-termination fee (fixed, or a percent of the fixed fees left to the end).
ALTER TABLE subscription_term
    ADD COLUMN IF NOT EXISTS cancellation TEXT NOT NULL DEFAULT 'ANYTIME',
    ADD COLUMN IF NOT EXISTS termination_fee_subunit BIGINT,
    ADD COLUMN IF NOT EXISTS termination_fee_percent NUMERIC;
ALTER TABLE subscription_term
    ADD CONSTRAINT subscription_term_cancellation_check
        CHECK (cancellation IN ('ANYTIME', 'AT_TERM_END', 'WITH_FEE')),
    ADD CONSTRAINT subscription_term_termination_fee_check
        CHECK ((cancellation = 'WITH_FEE') = (num_nonnulls(termination_fee_subunit, termination_fee_percent) = 1)
            AND coalesce(termination_fee_subunit, 0) >= 0
            AND coalesce(termination_fee_percent, 0) BETWEEN 0 AND 100);

ALTER TABLE quote_term
    ADD COLUMN cancellation TEXT NOT NULL DEFAULT 'ANYTIME',
    ADD COLUMN termination_fee_subunit BIGINT,
    ADD COLUMN termination_fee_percent NUMERIC,
    ADD CONSTRAINT quote_term_cancellation_check
        CHECK (cancellation IN ('ANYTIME', 'AT_TERM_END', 'WITH_FEE')),
    ADD CONSTRAINT quote_term_termination_fee_check
        CHECK ((cancellation = 'WITH_FEE') = (num_nonnulls(termination_fee_subunit, termination_fee_percent) = 1)
            AND coalesce(termination_fee_subunit, 0) >= 0
            AND coalesce(termination_fee_percent, 0) BETWEEN 0 AND 100);

-- A cancellation before its term's end that keeps what was billed in advance for the period it
-- falls in (R-196): no unused advance comes back.
ALTER TABLE subscription_ending
    ADD COLUMN IF NOT EXISTS keeps_advance BOOLEAN NOT NULL DEFAULT FALSE;

-- A signed payment schedule (ADR-0022 §6, R-197): on signature, on a date, or on an event the
-- operator dates later.
CREATE TABLE quote_milestone (
    id             UUID PRIMARY KEY,
    tenant_id      UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    quote_id       UUID      NOT NULL REFERENCES quote (id) ON DELETE CASCADE,
    position       INTEGER   NOT NULL,
    label          TEXT      NOT NULL CHECK (length(label) BETWEEN 1 AND 200),
    amount_subunit BIGINT    NOT NULL CHECK (amount_subunit > 0),
    due            TEXT      NOT NULL CHECK (due IN ('SIGNATURE', 'DATE', 'EVENT')),
    due_date       DATE,
    created_at     TIMESTAMP NOT NULL,
    CHECK ((due = 'DATE') = (due_date IS NOT NULL)),
    UNIQUE (quote_id, position)
);
CREATE INDEX quote_milestone_tenant_idx ON quote_milestone (tenant_id, quote_id);

-- `component_id` is the one-time fee row billing it once written: on its day, or on an early
-- ending (`on_ending`), unless waived.
CREATE TABLE subscription_milestone (
    id                 UUID PRIMARY KEY,
    tenant_id          UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    subscription_id    UUID      NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    quote_milestone_id UUID REFERENCES quote_milestone (id) ON DELETE SET NULL,
    position           INTEGER   NOT NULL,
    label              TEXT      NOT NULL CHECK (length(label) BETWEEN 1 AND 200),
    amount_subunit     BIGINT    NOT NULL CHECK (amount_subunit > 0),
    due                TEXT      NOT NULL CHECK (due IN ('SIGNATURE', 'DATE', 'EVENT')),
    due_date           DATE,
    component_id       UUID REFERENCES subscription_component (id) ON DELETE SET NULL,
    on_ending          BOOLEAN   NOT NULL DEFAULT FALSE,
    billed_at          TIMESTAMP,
    waived_at          TIMESTAMP,
    waived_reason      TEXT,
    created_at         TIMESTAMP NOT NULL,
    CHECK (due <> 'DATE' OR due_date IS NOT NULL),
    UNIQUE (subscription_id, position)
);
CREATE INDEX subscription_milestone_tenant_idx ON subscription_milestone (tenant_id, subscription_id);
CREATE INDEX subscription_milestone_due_idx ON subscription_milestone (due_date)
    WHERE component_id IS NULL AND waived_at IS NULL;
