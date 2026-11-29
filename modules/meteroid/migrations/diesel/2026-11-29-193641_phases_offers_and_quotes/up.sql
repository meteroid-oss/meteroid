-- Phases v2 (R-192): a coupon's discount ending on a date, an offer applied for a phase; the
-- quote lifecycle's tables, the plan list's subscription count index, offer codes and a
-- contract's lock-in, early-termination fee and payment schedule.
SET LOCAL lock_timeout = '5s';

-- ══ phases_v2 ══
-- A coupon's discount ends on a date as well as after its months (a phase's promotions, R-192).
-- Columns may exist bare: the pending-changes conversion adds them before migrating.
ALTER TABLE applied_coupon ADD COLUMN IF NOT EXISTS discounts_until DATE;

-- An application of a phase's own offer: every window ends with the phase at the latest.
ALTER TABLE offer_application
    ADD COLUMN IF NOT EXISTS ends_on DATE,
    ADD COLUMN IF NOT EXISTS phase_id UUID;
ALTER TABLE offer_application
    ADD CONSTRAINT offer_application_phase_id_fkey
        FOREIGN KEY (phase_id) REFERENCES subscription_phase (id) ON DELETE CASCADE;
CREATE INDEX idx_offer_application_phase_id ON offer_application (phase_id) WHERE phase_id IS NOT NULL;

-- ══ quote_lifecycle ══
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

-- ══ plan_subscription_count_index ══
-- The plan list counts each plan's active subscriptions through its versions; status is included
-- so the count reads the index alone. Not CONCURRENTLY: the release holds subscription's lock in
-- its one transaction already.
CREATE INDEX IF NOT EXISTS subscription_tenant_plan_version_idx
    ON subscription (tenant_id, plan_version_id) INCLUDE (status);

-- ══ offer_codes ══
-- Public API v2 (ADR-0013 §3, ADR 0019): an offer gets a `code` as an add-on has one, unique per
-- tenant (archived offers included) and immutable, that every v2 path and body naming an offer
-- takes beside its id. Offers made without one (a plan's own, a coupon's) get their name's.

-- Before the backfill, so each probe of its leftovers is an index lookup (NULLs never collide).
-- It replaces the partial index of the codes no row was written with.
CREATE UNIQUE INDEX trial_offer_tenant_code_key ON trial_offer (tenant_id, code);
DROP INDEX IF EXISTS idx_trial_offer_code;

-- As `catalog_codes` did for add-ons: the oldest offer of a slug in its tenant keeps it bare, the
-- others are numbered `-2`, `-3`… in creation order. A numbered code that is another name's bare
-- slug, or a code an offer already holds, is left to `unique_catalog_code`, the next free number.
WITH slugged AS (SELECT id, tenant_id, created_at, catalog_code_slug(name, 'offer') AS base
                 FROM trial_offer
                 WHERE code IS NULL),
     numbered AS (SELECT id, tenant_id, base,
                         row_number() OVER (PARTITION BY tenant_id, base ORDER BY created_at, id) AS n
                  FROM slugged),
     coded AS (SELECT id, tenant_id, base, n,
                      CASE WHEN n = 1 THEN base ELSE base || '-' || n END AS code
               FROM numbered)
UPDATE trial_offer AS target
SET code = coded.code
FROM coded
WHERE target.id = coded.id
  AND (coded.n = 1
    OR NOT EXISTS (SELECT 1
                   FROM coded bare
                   WHERE bare.tenant_id = coded.tenant_id
                     AND bare.n = 1
                     AND bare.base = coded.code))
  AND NOT EXISTS (SELECT 1
                  FROM trial_offer held
                  WHERE held.tenant_id = coded.tenant_id
                    AND held.code = coded.code);

DO
$$
    DECLARE
        r RECORD;
    BEGIN
        FOR r IN SELECT id, tenant_id, name
                 FROM trial_offer
                 WHERE code IS NULL
                 ORDER BY tenant_id, created_at, id
            LOOP
                UPDATE trial_offer
                SET code = unique_catalog_code('trial_offer'::REGCLASS, r.tenant_id,
                                               catalog_code_slug(r.name, 'offer'))
                WHERE id = r.id;
            END LOOP;
    END
$$;

ALTER TABLE trial_offer ALTER COLUMN code SET NOT NULL;

-- Every insert path that names no code (the plan editor's offers, a coupon's, `offer_wrap_coupons`)
-- gets its name's; one set explicitly takes the code's lock (`fill_catalog_code`).
CREATE TRIGGER trg_trial_offer_fill_code
    BEFORE INSERT OR UPDATE OF code ON trial_offer
    FOR EACH ROW EXECUTE FUNCTION fill_catalog_code('offer');

-- ══ contract_lock_in_milestones ══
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
