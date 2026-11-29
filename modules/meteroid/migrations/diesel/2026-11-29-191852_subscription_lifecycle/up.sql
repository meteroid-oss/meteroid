-- A subscription's life: retention and dunning, the expiring-card notice, phases, trials and
-- offers, the customer hierarchy, volume agreements and contract terms.
SET LOCAL lock_timeout = '5s';

-- ══ retention_and_dunning ══
-- Retention (EE module): the cancel flow a tenant offers in its portal, the reasons a customer picks
-- from, the offer each reason leads to, and one session per cancellation attempt with its outcome.
CREATE TYPE "RetentionOfferKindEnum" AS ENUM ('COUPON', 'PLAN_CHANGE', 'CONTACT');
CREATE TYPE "RetentionOutcomeEnum" AS ENUM ('PENDING', 'SAVED', 'CONTACT_REQUESTED', 'CANCELLED');

CREATE TABLE retention_settings (
    tenant_id           UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    enabled             BOOLEAN     NOT NULL DEFAULT FALSE,
    offer_cooldown_days INTEGER     NOT NULL DEFAULT 365 CHECK (offer_cooldown_days BETWEEN 0 AND 3650),
    -- Days before an annual or semiannual renewal, or a term end, when the tenant is notified.
    renewal_checkpoints INTEGER[]   NOT NULL DEFAULT '{90,60,30}' CHECK (
        cardinality(renewal_checkpoints) <= 6
        AND array_position(renewal_checkpoints, NULL) IS NULL
        AND 1 <= ALL (renewal_checkpoints) AND 365 >= ALL (renewal_checkpoints)
    ),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE retention_offer (
    id          UUID PRIMARY KEY,
    tenant_id   UUID                     NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    kind        "RetentionOfferKindEnum" NOT NULL,
    title       TEXT                     NOT NULL CHECK (length(title) BETWEEN 1 AND 120),
    description TEXT                     NOT NULL DEFAULT '' CHECK (length(description) <= 1000),
    coupon_id   UUID REFERENCES coupon (id) ON DELETE CASCADE,
    plan_id     UUID REFERENCES plan (id) ON DELETE CASCADE,
    archived_at TIMESTAMPTZ,
    created_at  TIMESTAMPTZ              NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ              NOT NULL DEFAULT now(),
    CONSTRAINT retention_offer_coupon_kind CHECK ((kind = 'COUPON') = (coupon_id IS NOT NULL)),
    CONSTRAINT retention_offer_plan_kind CHECK ((kind = 'PLAN_CHANGE') = (plan_id IS NOT NULL))
);
CREATE INDEX retention_offer_tenant_idx ON retention_offer (tenant_id);

CREATE TABLE retention_reason (
    id          UUID PRIMARY KEY,
    tenant_id   UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    label       TEXT        NOT NULL CHECK (length(label) BETWEEN 1 AND 120),
    position    INTEGER     NOT NULL DEFAULT 0,
    offer_id    UUID REFERENCES retention_offer (id) ON DELETE SET NULL,
    archived_at TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX retention_reason_tenant_idx ON retention_reason (tenant_id, position);

-- The reason label and the offer kind are copied, so a session reads the same after its reason or
-- offer is edited or removed.
CREATE TABLE retention_session (
    id              UUID PRIMARY KEY,
    tenant_id       UUID                   NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id     UUID                   NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    subscription_id UUID                   NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    reason_id       UUID REFERENCES retention_reason (id) ON DELETE SET NULL,
    reason_label    TEXT,
    comment         TEXT CHECK (length(comment) <= 2000),
    offer_id        UUID REFERENCES retention_offer (id) ON DELETE SET NULL,
    offer_kind      "RetentionOfferKindEnum",
    -- The coupon or plan version shown, so an offer changed since is not accepted in its place.
    offer_target    UUID,
    outcome         "RetentionOutcomeEnum" NOT NULL DEFAULT 'PENDING',
    created_at      TIMESTAMPTZ            NOT NULL DEFAULT now(),
    resolved_at     TIMESTAMPTZ,
    -- Set while an accept or a confirmation applies its effect, so only one of them runs.
    claimed_at      TIMESTAMPTZ,
    -- When the tenant marked a contact request as answered.
    contact_handled_at TIMESTAMPTZ,
    CONSTRAINT retention_session_resolved CHECK ((outcome = 'PENDING') = (resolved_at IS NULL)),
    CONSTRAINT retention_session_contact_handled
        CHECK (contact_handled_at IS NULL OR outcome = 'CONTACT_REQUESTED')
);
CREATE INDEX retention_session_tenant_idx ON retention_session (tenant_id, created_at DESC);
CREATE INDEX retention_session_subscription_idx ON retention_session (subscription_id, created_at DESC);
CREATE UNIQUE INDEX retention_session_one_pending ON retention_session (subscription_id) WHERE outcome = 'PENDING';

-- One row per checkpoint notified, so each fires once per renewal date whichever worker runs it.
CREATE TABLE retention_renewal_notice (
    subscription_id UUID        NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    tenant_id       UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    renewal_date    DATE        NOT NULL,
    days_before     INTEGER     NOT NULL,
    -- A renewal noticed at 30 days and then cancelled is noticed again as a cancellation.
    mode            TEXT        NOT NULL,
    notified_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (subscription_id, renewal_date, days_before, mode)
);

-- A tenant's automatic payment retries (EE dunning module): the delays between failed attempts and
-- what happens to the subscription once they run out. Without a row, core keeps 3, 5 and 7 days
-- and leaves the invoice in collection.
CREATE TYPE "DunningExhaustedActionEnum" AS ENUM ('NONE', 'CANCEL_SUBSCRIPTION');

CREATE TABLE dunning_policy (
    tenant_id        UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    retry_days       INTEGER[]                    NOT NULL,
    exhausted_action "DunningExhaustedActionEnum" NOT NULL DEFAULT 'NONE',
    updated_at       TIMESTAMPTZ                  NOT NULL DEFAULT now(),
    -- Whether the tenant still has the dunning module: core cancels nothing while it is closed.
    gate_open        BOOLEAN                      NOT NULL DEFAULT TRUE,
    CONSTRAINT dunning_policy_retry_days CHECK (
        cardinality(retry_days) <= 8
        AND array_position(retry_days, NULL) IS NULL
        AND 1 <= ALL (retry_days) AND 60 >= ALL (retry_days)
    ),
    -- Cancelling on the first decline, with no retry, would cut off a transient failure.
    CONSTRAINT dunning_policy_cancel_needs_retries CHECK (
        exhausted_action <> 'CANCEL_SUBSCRIPTION' OR cardinality(retry_days) > 0
    )
);

-- When a hard decline stopped an invoice's retries, or its last retry failed while another
-- attempt was in flight, the time the tenant's cancel policy ends its subscription unless the
-- invoice is paid or a new card revives the retries. `attempts` counts failed cancellations.
CREATE TABLE invoice_dunning_cancel (
    invoice_id      UUID PRIMARY KEY REFERENCES invoice (id) ON DELETE CASCADE,
    tenant_id       UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id     UUID      NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    subscription_id UUID      NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    cancel_at       TIMESTAMP NOT NULL,
    attempts        INTEGER   NOT NULL DEFAULT 0
);
CREATE INDEX invoice_dunning_cancel_customer_idx
    ON invoice_dunning_cancel (tenant_id, customer_id, cancel_at);
CREATE INDEX invoice_dunning_cancel_subscription_idx ON invoice_dunning_cancel (subscription_id);

-- The first service period a coupon added to a running subscription discounts: the lines of earlier
-- periods, billed in arrears after it, keep their price. NULL: every line it is applied to.
ALTER TABLE applied_coupon ADD COLUMN discounts_from DATE;
-- The windows its subscription spent off the plans the coupon is restricted to, oldest first:
-- [{"from", "until" (null: still off), "add_on_ids"}]. The lines starting in one are discounted
-- only if they bill one of its add-ons; those outside keep the discount.
ALTER TABLE applied_coupon
    ADD COLUMN off_plan_windows JSONB NOT NULL DEFAULT '[]',
    ADD CONSTRAINT applied_coupon_off_plan_windows_array
        CHECK (jsonb_typeof(off_plan_windows) = 'array');
-- The add-ons a redemption discounts off its coupon's plans, as the coupon read when redeemed
-- (`AppliedCouponRow::snapshot_terms`); existing redemptions as it reads now.
-- NULL: read the coupon.
ALTER TABLE applied_coupon ADD COLUMN off_plan_add_on_ids UUID[];
-- Not a change of the subscription: the backfill leaves its activity as it was.
ALTER TABLE applied_coupon DISABLE TRIGGER trg_applied_coupon_touch;
UPDATE applied_coupon ac
SET off_plan_add_on_ids = ARRAY(
    SELECT ca.add_on_id FROM coupon_add_on ca
    WHERE ca.coupon_id = ac.coupon_id ORDER BY ca.add_on_id
);
ALTER TABLE applied_coupon ENABLE TRIGGER trg_applied_coupon_touch;

-- ── Cancellation email for existing entities ──────────────────────────────────────────────────
-- subscription_cancelled: on for new invoicing entities, off for existing ones until their tenant
-- turns it on (announced). An entity without a settings row reads the defaults, so it gets one.
UPDATE invoicing_entity_email_settings
SET disabled_kinds = array_append(disabled_kinds, 'subscription_cancelled')
WHERE NOT ('subscription_cancelled' = ANY (disabled_kinds));
INSERT INTO invoicing_entity_email_settings (invoicing_entity_id, tenant_id, disabled_kinds)
SELECT ie.id, ie.tenant_id, '{payment_reminder,subscription_cancelled}'
FROM invoicing_entity ie
WHERE NOT EXISTS (SELECT 1 FROM invoicing_entity_email_settings s
                  WHERE s.invoicing_entity_id = ie.id);

-- ══ payment_method_expiry_notice ══
-- The expiring-card email is opt-in: off for every invoicing entity until its tenant turns it on.
ALTER TABLE invoicing_entity_email_settings
    ALTER COLUMN disabled_kinds SET DEFAULT '{payment_reminder,payment_method_expiring}';
UPDATE invoicing_entity_email_settings
SET disabled_kinds = array_append(disabled_kinds, 'payment_method_expiring')
WHERE NOT ('payment_method_expiring' = ANY (disabled_kinds));

-- One row per card and expiry the customer was told about, so each is notified once; untold,
-- the failed attempts to tell, the card skipped after a few.
CREATE TABLE payment_method_expiry_notice (
    payment_method_id UUID        NOT NULL REFERENCES customer_payment_method (id) ON DELETE CASCADE,
    tenant_id         UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    exp_year          INTEGER     NOT NULL,
    exp_month         INTEGER     NOT NULL,
    notified_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    told              BOOLEAN     NOT NULL DEFAULT TRUE,
    failed_attempts   INTEGER     NOT NULL DEFAULT 0,
    PRIMARY KEY (payment_method_id, exp_year, exp_month)
);

-- ══ subscription_phases_and_trials ══
-- ── Subscription phases ──────────────────────────────────────────────────────────────────────
-- A phase is a dated stretch of a subscription with its own terms (a ramp's year). It is authoring
-- only: its boundary is one subscription_change of kind PHASE whose written facts are the rows it
-- opens and closes; billing reads those rows, never the phase.
ALTER TYPE "SubscriptionChangeKindEnum" ADD VALUE IF NOT EXISTS 'PHASE';

CREATE TABLE subscription_phase (
    id              UUID      PRIMARY KEY,
    tenant_id       UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    subscription_id UUID      NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    seq             INT4      NOT NULL,
    start_date      DATE      NOT NULL,
    label           TEXT,
    -- The phase's absolute terms (`domain::subscription_phases::PhaseTerms`), never a delta.
    terms           JSONB     NOT NULL,
    -- The change writing its boundary; withdrawn with the phase.
    change_id       UUID      NOT NULL REFERENCES subscription_change (id),
    created_by      UUID,
    created_at      TIMESTAMP NOT NULL,
    withdrawn_at    TIMESTAMP
);
CREATE UNIQUE INDEX idx_subscription_phase_live_seq ON subscription_phase (subscription_id, seq)
    WHERE withdrawn_at IS NULL;
CREATE UNIQUE INDEX idx_subscription_phase_live_start ON subscription_phase (subscription_id, start_date)
    WHERE withdrawn_at IS NULL;
CREATE INDEX idx_subscription_phase_tenant_id ON subscription_phase (tenant_id);
CREATE INDEX idx_subscription_phase_change_id ON subscription_phase (change_id);

-- Plan ramps were never billed nor shown: subscription phases (Enterprise) replace them.
DROP TABLE IF EXISTS schedule;

-- A dated add-on of a subscription (an add-on for three months, a trial of one converting to
-- paid) or a dated discount of one of its fees: its start and end are timeline changes (kind
-- PHASE) on renewals, written ahead like a phase's boundary; billing reads the rows they write.
CREATE TABLE subscription_timeline_item (
    id              UUID      PRIMARY KEY,
    tenant_id       UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    subscription_id UUID      NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    kind            TEXT      NOT NULL CHECK (kind IN ('ADD_ON', 'DISCOUNT')),
    add_on_id       UUID      REFERENCES add_on (id),
    -- ADD_ON: the add-on row it starts, or the one already on the subscription it ends.
    -- DISCOUNT: the lineage of the component it discounts.
    lineage_id      UUID      NOT NULL,
    start_date      DATE      NOT NULL,
    until_date      DATE      NOT NULL,
    -- `TimelineItemTerms` (free or not, and what happens at the end) or `DiscountTerms`.
    terms           JSONB     NOT NULL,
    label           TEXT,
    reason          TEXT,
    start_change_id UUID      REFERENCES subscription_change (id),
    end_change_id   UUID      NOT NULL REFERENCES subscription_change (id),
    created_by      UUID,
    created_at      TIMESTAMP NOT NULL,
    withdrawn_at    TIMESTAMP,
    CHECK (until_date > start_date),
    CHECK ((kind = 'ADD_ON') = (add_on_id IS NOT NULL))
);
CREATE INDEX idx_subscription_timeline_item_subscription ON subscription_timeline_item (subscription_id);
CREATE INDEX idx_subscription_timeline_item_tenant_id ON subscription_timeline_item (tenant_id);

-- A subscription's contract term: where it ends, and whether it renews. Authoring only: an end
-- without renewal is the subscription's COMPLETE ending, a renewal is a phase at the term's end
-- (ADR 0015, R-152); billing reads those, never this.
CREATE TABLE subscription_term (
    subscription_id  UUID      PRIMARY KEY REFERENCES subscription (id) ON DELETE CASCADE,
    tenant_id        UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    term_end         DATE      NOT NULL,
    auto_renew       BOOLEAN   NOT NULL,
    renewal_months   INTEGER   NOT NULL CHECK (renewal_months > 0),
    -- Percent added to each fee priced by one amount at each renewal; none keeps the prices.
    uplift_percent   NUMERIC,
    notice_days      INTEGER   NOT NULL DEFAULT 0 CHECK (notice_days >= 0),
    -- The phase that renews the term on `term_end`, while it auto-renews.
    renewal_phase_id UUID      REFERENCES subscription_phase (id),
    created_by       UUID,
    updated_at       TIMESTAMP NOT NULL
);
CREATE INDEX idx_subscription_term_tenant_id ON subscription_term (tenant_id);

-- Renewal notices (R-157): one policy per tenant for every renewal, a term's or a period's.
-- Checkpoints count days to the opt-out deadline of a term with notice, else to the date itself.
CREATE TABLE renewal_settings (
    tenant_id              UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    checkpoints            INTEGER[]   NOT NULL DEFAULT '{90,60,30}' CHECK (
        cardinality(checkpoints) <= 6
        AND array_position(checkpoints, NULL) IS NULL
        AND 1 <= ALL (checkpoints) AND 365 >= ALL (checkpoints)
    ),
    -- Days before the same date the customer is emailed (R-161); NULL emails no one.
    customer_reminder_days INTEGER CHECK (customer_reminder_days BETWEEN 1 AND 365),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO renewal_settings (tenant_id, checkpoints, updated_at)
SELECT tenant_id, renewal_checkpoints, updated_at FROM retention_settings;
ALTER TABLE retention_settings DROP COLUMN renewal_checkpoints;

-- The retention module's claims become every renewal's: the notices already sent keep deduping.
ALTER TABLE retention_renewal_notice RENAME TO subscription_renewal_notice;
ALTER TABLE subscription_renewal_notice RENAME CONSTRAINT retention_renewal_notice_pkey
    TO subscription_renewal_notice_pkey;
ALTER TABLE subscription_renewal_notice
    ADD COLUMN audience TEXT NOT NULL DEFAULT 'TEAM' CHECK (audience IN ('TEAM', 'CUSTOMER')),
    ADD CONSTRAINT subscription_renewal_notice_mode CHECK (mode IN ('RENEWING', 'ENDING', 'CANCELLING')),
    DROP CONSTRAINT subscription_renewal_notice_pkey,
    ADD PRIMARY KEY (subscription_id, renewal_date, mode, audience, days_before);
CREATE INDEX idx_subscription_renewal_notice_tenant_id ON subscription_renewal_notice (tenant_id);

-- Trials (ADR 0015 §3, R-153, R-159): one definition, the trial offer. A plan's trial is the
-- offer it names (`plan.trial_offer_id`), the same on every version; the catalog adds offers of
-- their own. Billing reads the subscription's trial fact, never this.
CREATE TABLE trial_offer (
    id                       UUID      PRIMARY KEY,
    tenant_id                UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    name                     TEXT      NOT NULL,
    -- How the API names it beside its id, unique in the tenant.
    code                     TEXT,
    duration_days            INTEGER   NOT NULL CHECK (duration_days BETWEEN 1 AND 3650),
    free                     BOOLEAN   NOT NULL,
    -- The plan whose features the trial gives over the subscription's own (a reverse trial).
    trial_plan_id            UUID      REFERENCES plan (id) ON DELETE SET NULL,
    -- CONVERT: the subscription goes on; CANCEL: it ends with the trial; FALLBACK: it switches to
    -- `fallback_plan_version_id` at the trial's end (free trials only).
    end_action               TEXT      NOT NULL DEFAULT 'CONVERT'
        CHECK (end_action IN ('CONVERT', 'CANCEL', 'FALLBACK')),
    fallback_plan_version_id UUID      REFERENCES plan_version (id),
    -- OFFER, PLAN or PRODUCT_FAMILY: what a customer is given once; NONE: no limit.
    eligibility_scope        TEXT      NOT NULL DEFAULT 'NONE'
        CHECK (eligibility_scope IN ('OFFER', 'PLAN', 'PRODUCT_FAMILY', 'NONE')),
    archived_at              TIMESTAMP,
    created_at               TIMESTAMP NOT NULL,
    updated_at               TIMESTAMP NOT NULL,
    CHECK ((end_action = 'FALLBACK') = (fallback_plan_version_id IS NOT NULL)),
    CHECK (end_action <> 'FALLBACK' OR free)
);
CREATE INDEX idx_trial_offer_tenant_id ON trial_offer (tenant_id);
CREATE UNIQUE INDEX idx_trial_offer_code ON trial_offer (tenant_id, code) WHERE code IS NOT NULL;

-- Added bare before the release's conversion (`COLUMNS_THE_CONVERSION_READS`).
ALTER TABLE plan ADD COLUMN IF NOT EXISTS trial_offer_id UUID;
ALTER TABLE plan ADD CONSTRAINT plan_trial_offer_id_fkey
    FOREIGN KEY (trial_offer_id) REFERENCES trial_offer (id);
CREATE INDEX idx_plan_trial_offer_id ON plan (trial_offer_id);

-- Each plan's trial becomes its offer: its active version's, else its draft's (a plan never
-- published). Older versions' and a draft's differing trial go (preflight trials_to_offers).
CREATE TEMP TABLE moved_trial ON COMMIT DROP AS
SELECT p.id AS plan_id, p.tenant_id, md5('plan-trial:' || p.id::text)::uuid AS offer_id,
       left(p.name, 200) || ' trial' AS name, LEAST(pv.trial_duration_days, 3650) AS days,
       pv.trial_is_free AS free, NULLIF(pv.trialing_plan_id, p.id) AS trial_plan_id
FROM plan p
JOIN plan_version pv ON pv.id = COALESCE(p.active_version_id, p.draft_version_id)
WHERE pv.trial_duration_days > 0;
INSERT INTO trial_offer (id, tenant_id, name, duration_days, free, trial_plan_id, created_at,
                         updated_at)
SELECT offer_id, tenant_id, name, days, free, trial_plan_id, now() AT TIME ZONE 'UTC',
       now() AT TIME ZONE 'UTC'
FROM moved_trial;
UPDATE plan p SET trial_offer_id = m.offer_id FROM moved_trial m WHERE m.plan_id = p.id;

-- A trial's own record, fixed at its start: the plan it gives, the offer and the end action.
-- Running trials take the trialing plan of the version they started on (read live until now).
ALTER TABLE subscription_trial
    ADD COLUMN IF NOT EXISTS trial_plan_id UUID,
    ADD COLUMN IF NOT EXISTS trial_offer_id UUID,
    ADD COLUMN IF NOT EXISTS end_action TEXT NOT NULL DEFAULT 'CONVERT';
ALTER TABLE subscription_trial
    ADD CONSTRAINT subscription_trial_trial_plan_id_fkey
        FOREIGN KEY (trial_plan_id) REFERENCES plan (id) ON DELETE SET NULL,
    ADD CONSTRAINT subscription_trial_trial_offer_id_fkey
        FOREIGN KEY (trial_offer_id) REFERENCES trial_offer (id),
    ADD CONSTRAINT subscription_trial_end_action
        CHECK (end_action IN ('CONVERT', 'CANCEL', 'FALLBACK'));
CREATE TEMP TABLE trial_start_version ON COMMIT DROP AS
SELECT DISTINCT ON (w.subscription_id) w.subscription_id, w.plan_version_id
FROM subscription_plan_window w
ORDER BY w.subscription_id, w.from_date, w.id;
UPDATE subscription_trial t SET trial_plan_id = NULLIF(pv.trialing_plan_id, pv.plan_id)
FROM trial_start_version w
JOIN plan_version pv ON pv.id = w.plan_version_id
WHERE w.subscription_id = t.subscription_id AND pv.trialing_plan_id IS NOT NULL;

-- Every trial given at a creation, with the plan and family it started on, so an offer given once
-- per plan or family counts the trials before it (R-159).
CREATE TABLE trial_redemption (
    subscription_id   UUID      PRIMARY KEY REFERENCES subscription (id) ON DELETE CASCADE,
    tenant_id         UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id       UUID      NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    trial_offer_id    UUID      REFERENCES trial_offer (id),
    plan_id           UUID      NOT NULL REFERENCES plan (id) ON DELETE CASCADE,
    product_family_id UUID      NOT NULL REFERENCES product_family (id) ON DELETE CASCADE,
    created_at        TIMESTAMP NOT NULL
);
CREATE INDEX idx_trial_redemption_customer ON trial_redemption (tenant_id, customer_id);
-- A trial before is its plan's, now that plan's offer: given once per offer counts it (B16).
INSERT INTO trial_redemption (subscription_id, tenant_id, customer_id, trial_offer_id, plan_id,
                              product_family_id, created_at)
SELECT t.subscription_id, t.tenant_id, s.customer_id, m.offer_id, pl.id, pl.product_family_id,
       t.created_at
FROM subscription_trial t
JOIN subscription s ON s.id = t.subscription_id
JOIN trial_start_version w ON w.subscription_id = t.subscription_id
JOIN plan_version pv ON pv.id = w.plan_version_id
JOIN plan pl ON pl.id = pv.plan_id
LEFT JOIN moved_trial m ON m.plan_id = pl.id;
UPDATE subscription_trial t SET trial_offer_id = r.trial_offer_id
FROM trial_redemption r
WHERE r.subscription_id = t.subscription_id AND r.trial_offer_id IS NOT NULL
  AND t.trial_offer_id IS NULL;

-- A quote and a checkout session state their trial whole: its freeness, a quote its trial plan,
-- a session the offer it names. Added bare before the release's conversion as well.
ALTER TABLE quote ADD COLUMN IF NOT EXISTS trial_free BOOLEAN,
    ADD COLUMN IF NOT EXISTS trial_plan_id UUID;
ALTER TABLE quote ADD CONSTRAINT quote_trial_plan_id_fkey
    FOREIGN KEY (trial_plan_id) REFERENCES plan (id) ON DELETE SET NULL;
ALTER TABLE checkout_session ADD COLUMN IF NOT EXISTS trial_free BOOLEAN,
    ADD COLUMN IF NOT EXISTS trial_offer_id UUID;
ALTER TABLE checkout_session ADD CONSTRAINT checkout_session_trial_offer_id_fkey
    FOREIGN KEY (trial_offer_id) REFERENCES trial_offer (id);

-- The trial fact is a subscription's only record of its trial (I29); versions carry none.
ALTER TABLE plan_version DROP COLUMN trial_duration_days, DROP COLUMN trial_is_free,
    DROP COLUMN trialing_plan_id;
ALTER TABLE subscription DROP COLUMN trial_duration;

-- A plan version's phase template: its phases at offsets in months from a subscription's billing
-- start, written as the subscription's own phases when it is created (ADR 0015, R-154). The
-- first, at offset 0, prices the fees the subscription starts with.
CREATE TABLE plan_version_phase (
    id              UUID      PRIMARY KEY,
    tenant_id       UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    plan_version_id UUID      NOT NULL REFERENCES plan_version (id) ON DELETE CASCADE,
    seq             INTEGER   NOT NULL,
    offset_months   INTEGER   NOT NULL CHECK (offset_months >= 0),
    label           TEXT,
    -- `domain::subscription_phases::PhaseTerms`, its fees named by plan component.
    terms           JSONB     NOT NULL,
    created_at      TIMESTAMP NOT NULL,
    UNIQUE (plan_version_id, seq),
    UNIQUE (plan_version_id, offset_months)
);
CREATE INDEX idx_plan_version_phase_tenant_id ON plan_version_phase (tenant_id);

-- A quote's phases, at offsets in months from the subscription's billing start, written as the
-- subscription's own phases when the quote converts (ADR 0015, R-155): a ramp, an escalator,
-- free months, a pilot switching plan.
CREATE TABLE quote_phase (
    id            UUID      PRIMARY KEY,
    tenant_id     UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    quote_id      UUID      NOT NULL REFERENCES quote (id) ON DELETE CASCADE,
    seq           INTEGER   NOT NULL,
    offset_months INTEGER   NOT NULL CHECK (offset_months >= 0),
    label         TEXT,
    -- `domain::subscription_phases::PhaseTerms`, its fees named by plan component.
    terms         JSONB     NOT NULL,
    created_at    TIMESTAMP NOT NULL,
    UNIQUE (quote_id, seq),
    UNIQUE (quote_id, offset_months)
);
CREATE INDEX idx_quote_phase_tenant_id ON quote_phase (tenant_id);

-- Notices published once each: an override's end per lineage and kind (ending soon, ended), so an
-- edit moving its end re-arms them (R-148); a trial's end, re-armed when the trial moves (R-158).
CREATE TABLE entitlement_override_notice (
    lineage_id  UUID        NOT NULL,
    valid_until TIMESTAMPTZ NOT NULL,
    ended       BOOLEAN     NOT NULL,
    tenant_id   UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    noticed_at  TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (lineage_id, valid_until, ended)
);
CREATE INDEX idx_entitlement_override_notice_tenant_id ON entitlement_override_notice (tenant_id);

CREATE TABLE subscription_trial_notice (
    subscription_id UUID        NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    trial_end       DATE        NOT NULL,
    tenant_id       UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    noticed_at      TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (subscription_id, trial_end)
);
CREATE INDEX idx_subscription_trial_notice_tenant_id ON subscription_trial_notice (tenant_id);

-- What a quote is worth as billing bills it (R-165), valued after each write; a revision keeps
-- the value it was published with.
CREATE TABLE quote_contract_value (
    quote_id    UUID      PRIMARY KEY REFERENCES quote (id) ON DELETE CASCADE,
    tenant_id   UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    value       JSONB     NOT NULL,
    computed_at TIMESTAMP NOT NULL
);
CREATE INDEX idx_quote_contract_value_tenant_id ON quote_contract_value (tenant_id);
ALTER TABLE quote_revision ADD COLUMN contract_value JSONB;

-- ══ trials_v2_and_offers ══
-- Trials v2 (ADR 0015 §3, R-153, R-179, R-167): an offer's card default and what its end does
-- without a card, a manual end, and a trial's outcome recorded when it ends.

-- A check on end_action named by Postgres (inline in the table's creation), found by its values.
DO $$
DECLARE c record;
BEGIN
    FOR c IN SELECT conname FROM pg_constraint
             WHERE conrelid = 'trial_offer'::regclass AND contype = 'c'
               AND pg_get_constraintdef(oid) LIKE '%''CONVERT''%'
               AND pg_get_constraintdef(oid) LIKE '%''CANCEL''%'
    LOOP
        EXECUTE format('ALTER TABLE trial_offer DROP CONSTRAINT %I', c.conname);
    END LOOP;
END $$;

-- card_required: the default checkout, sign-up and the pricing page take; the subscription's
-- activation condition stays authoritative. without_card: what a converting trial's end does
-- when the subscription, charged automatically, resolves no payment method.
-- Added bare and IF NOT EXISTS: the pending-changes conversion adds them before it runs.
ALTER TABLE trial_offer
    ADD COLUMN IF NOT EXISTS card_required                BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN IF NOT EXISTS without_card                 TEXT    NOT NULL DEFAULT 'AWAIT_PAYMENT',
    ADD COLUMN IF NOT EXISTS without_card_plan_version_id UUID;
-- Sign-up started trials without a card before this release: the trials of sign-up plans keep it.
UPDATE trial_offer o SET card_required = FALSE
WHERE o.id IN (SELECT p.trial_offer_id FROM plan p
               JOIN product_family_journey j ON j.signup_plan_id = p.id
               WHERE p.trial_offer_id IS NOT NULL);
ALTER TABLE trial_offer
    ADD CONSTRAINT trial_offer_without_card_plan_version_id_fkey
        FOREIGN KEY (without_card_plan_version_id) REFERENCES plan_version (id),
    ADD CONSTRAINT trial_offer_end_action
        CHECK (end_action IN ('CONVERT', 'CANCEL', 'FALLBACK', 'MANUAL')),
    ADD CONSTRAINT trial_offer_without_card
        CHECK (without_card IN ('AWAIT_PAYMENT', 'CANCEL', 'SWITCH', 'CONVERT')),
    ADD CONSTRAINT trial_offer_without_card_plan
        CHECK ((without_card = 'SWITCH') = (without_card_plan_version_id IS NOT NULL));
-- The plan trials moved to offers, those of sign-up plans included, keep the v2.3.3 end without
-- a payment method for the trials they start after the upgrade too (R2-TRIAL): CONVERT, Active
-- with the opening invoice unpaid. Offers created since take the v2 default.
UPDATE trial_offer o SET without_card = 'CONVERT'
FROM plan p
WHERE p.tenant_id = o.tenant_id
  AND (o.id = md5('plan-trial:' || p.id::text)::uuid
       OR (o.id = p.trial_offer_id
           AND EXISTS (SELECT 1 FROM product_family_journey j WHERE j.signup_plan_id = p.id)));

-- The fact copies the offer's without_card at its start, as its end action; the outcome is
-- written when the trial ends (CONVERTED, CANCELLED, SWITCHED, AWAITING_PAYMENT,
-- AWAITING_DECISION), an awaiting one resolved later.
ALTER TABLE subscription_trial DROP CONSTRAINT subscription_trial_end_action;
ALTER TABLE subscription_trial
    ADD COLUMN IF NOT EXISTS outcome                      TEXT,
    ADD COLUMN IF NOT EXISTS ended_at                     TIMESTAMP,
    ADD COLUMN IF NOT EXISTS without_card                 TEXT NOT NULL DEFAULT 'AWAIT_PAYMENT',
    ADD COLUMN IF NOT EXISTS without_card_plan_version_id UUID;
ALTER TABLE subscription_trial
    ADD CONSTRAINT subscription_trial_without_card_plan_version_id_fkey
        FOREIGN KEY (without_card_plan_version_id) REFERENCES plan_version (id);
ALTER TABLE subscription_trial
    ADD CONSTRAINT subscription_trial_end_action
        CHECK (end_action IN ('CONVERT', 'CANCEL', 'FALLBACK', 'MANUAL')),
    ADD CONSTRAINT subscription_trial_outcome
        CHECK (outcome IN ('CONVERTED', 'CANCELLED', 'SWITCHED', 'AWAITING_PAYMENT',
                           'AWAITING_DECISION')),
    ADD CONSTRAINT subscription_trial_ended
        CHECK ((outcome IS NULL) = (ended_at IS NULL)),
    ADD CONSTRAINT subscription_trial_without_card
        CHECK (without_card IN ('AWAIT_PAYMENT', 'CANCEL', 'SWITCH', 'CONVERT')),
    ADD CONSTRAINT subscription_trial_without_card_plan
        CHECK ((without_card = 'SWITCH') = (without_card_plan_version_id IS NOT NULL));
CREATE INDEX idx_subscription_trial_without_card_plan_version_id
    ON subscription_trial (without_card_plan_version_id);
CREATE INDEX idx_trial_offer_without_card_plan_version_id
    ON trial_offer (without_card_plan_version_id);

-- The outcome of the trials that ended before, from their subscription's status: ended on or
-- before the trial's end, cancelled; awaiting its opening invoice's payment; falling back
-- through the phase switching plan on its end, switched; else converted.
WITH ended AS (
    SELECT t.subscription_id,
           s.status::text AS status,
           t.end_action,
           t.until_date,
           (SELECT MIN(e.at) FROM subscription_ending e
            WHERE e.subscription_id = t.subscription_id) AS ending_at
    FROM subscription_trial t
    JOIN subscription s ON s.id = t.subscription_id
    WHERE t.outcome IS NULL
      AND s.status::text IN ('ACTIVE', 'TRIAL_EXPIRED', 'CANCELLED', 'COMPLETED', 'ABORTED')
)
UPDATE subscription_trial t
SET outcome = CASE
        WHEN e.status IN ('CANCELLED', 'COMPLETED', 'ABORTED')
             AND (e.ending_at IS NULL OR e.ending_at <= e.until_date::timestamp) THEN 'CANCELLED'
        WHEN e.status = 'TRIAL_EXPIRED' THEN 'AWAITING_PAYMENT'
        WHEN e.end_action = 'FALLBACK' AND EXISTS (
            SELECT 1 FROM subscription_phase p
            WHERE p.subscription_id = e.subscription_id AND p.start_date = e.until_date
              AND p.withdrawn_at IS NULL) THEN 'SWITCHED'
        ELSE 'CONVERTED'
    END,
    ended_at = CASE
        WHEN e.status IN ('CANCELLED', 'COMPLETED', 'ABORTED') AND e.ending_at IS NOT NULL
            THEN LEAST(e.ending_at, e.until_date::timestamp)
        ELSE e.until_date::timestamp
    END
FROM ended e
WHERE e.subscription_id = t.subscription_id;

-- Trials still running keep v2.3.3's end without a payment method (B1): CONVERT, Active with
-- the opening invoice unpaid, never AWAIT_PAYMENT's TrialExpired.
UPDATE subscription_trial SET without_card = 'CONVERT' WHERE outcome IS NULL;

-- ── end of trials_v2 ──────────────────────────────────────────────────────────────────────────

-- Trial emails (trial_started, trial_ending, trial_ended): on for new invoicing entities, off for
-- existing ones until their tenant turns them on (announced). An entity without a settings row
-- reads the defaults, so it gets one.
UPDATE invoicing_entity_email_settings
SET disabled_kinds = disabled_kinds
    || ARRAY(SELECT k FROM unnest(ARRAY['trial_started', 'trial_ending', 'trial_ended']) AS k
             WHERE NOT (k = ANY (disabled_kinds)));
INSERT INTO invoicing_entity_email_settings (invoicing_entity_id, tenant_id, disabled_kinds)
SELECT ie.id,
       ie.tenant_id,
       '{payment_reminder,payment_method_expiring,trial_started,trial_ending,trial_ended}'
FROM invoicing_entity ie
WHERE NOT EXISTS (SELECT 1 FROM invoicing_entity_email_settings s
                  WHERE s.invoicing_entity_id = ie.id);

-- ── Checkout sessions and quotes ──────────────────────────────────────────────────────────────

-- The trial a checkout session was sent, read back as sent (plan, none, offer, custom by days or
-- end date, features of); its older columns stay written for the readers of before.
ALTER TABLE checkout_session ADD COLUMN IF NOT EXISTS trial_request JSONB;

-- What a quote's trial does at its end: convert, or wait for an operator's decision.
ALTER TABLE quote ADD COLUMN IF NOT EXISTS trial_end_action TEXT NOT NULL DEFAULT 'CONVERT';
ALTER TABLE quote
    ADD CONSTRAINT quote_trial_end_action CHECK (trial_end_action IN ('CONVERT', 'MANUAL'));

-- Offers (ADR 0019), release 1 (expand): an offer is a `trial_offer` row whose trial is optional,
-- with grants; each application of an offer to a subscription lists the engine rows it wrote.

-- A NULL length: the offer gives no trial. `standalone`: listed in the catalog; an offer made for
-- a plan or wrapping a coupon is not.
-- Added bare and `IF NOT EXISTS`: the release's conversion of pending changes reads them
-- (`COLUMNS_THE_CONVERSION_READS`).
ALTER TABLE trial_offer
    ALTER COLUMN duration_days DROP NOT NULL,
    ADD COLUMN IF NOT EXISTS standalone  BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN IF NOT EXISTS description TEXT;
ALTER TABLE trial_offer
    ADD CONSTRAINT trial_offer_description_length CHECK (length(description) <= 1000),
    ADD CONSTRAINT trial_offer_trial_plan_needs_trial
        CHECK (duration_days IS NOT NULL OR trial_plan_id IS NULL);

-- The offers the plan editor made: named after their plan, without a code, named by it.
UPDATE trial_offer o
SET standalone = FALSE
FROM plan p
WHERE p.trial_offer_id = o.id
  AND o.code IS NULL
  AND o.name = left(p.name, 200) || ' trial';

-- A coupon is a code naming an offer; NULL codes are first written by release 2.
ALTER TABLE coupon
    ALTER COLUMN code DROP NOT NULL,
    ADD COLUMN IF NOT EXISTS offer_id UUID;
ALTER TABLE coupon
    ADD CONSTRAINT coupon_offer_id_fkey FOREIGN KEY (offer_id) REFERENCES trial_offer (id);
CREATE INDEX idx_coupon_offer_id ON coupon (offer_id);

CREATE TABLE offer_grant (
    id             UUID      PRIMARY KEY,
    tenant_id      UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    offer_id       UUID      NOT NULL REFERENCES trial_offer (id) ON DELETE CASCADE,
    seq            INTEGER   NOT NULL CHECK (seq >= 0),
    kind           TEXT      NOT NULL CHECK (kind IN ('DISCOUNT', 'CREDIT', 'ENTITLEMENT', 'ADD_ON')),
    anchor         TEXT      NOT NULL CHECK (anchor IN ('START', 'BILLING_START')),
    duration_kind  TEXT      NOT NULL
        CHECK (duration_kind IN ('FOREVER', 'DAYS', 'MONTHS', 'TRIAL', 'INVOICES')),
    duration_value INTEGER   CHECK (duration_value >= 0),
    -- DISCOUNT and CREDIT: the coupon row the engine reads, its definition.
    coupon_id      UUID      REFERENCES coupon (id) ON DELETE CASCADE,
    feature_id     UUID      REFERENCES feature (id),
    -- ENTITLEMENT: `{value, effect}` as the entitlement row takes them.
    entitlement    JSONB,
    add_on_id      UUID      REFERENCES add_on (id),
    quantity       INTEGER   CHECK (quantity >= 1),
    add_on_end     TEXT      CHECK (add_on_end IN ('REVERT', 'CONVERT')),
    removed_at     TIMESTAMP,
    created_at     TIMESTAMP NOT NULL,
    CONSTRAINT offer_grant_duration_value
        CHECK ((duration_kind IN ('DAYS', 'MONTHS', 'INVOICES')) = (duration_value IS NOT NULL)),
    CONSTRAINT offer_grant_coupon CHECK ((kind IN ('DISCOUNT', 'CREDIT')) = (coupon_id IS NOT NULL)),
    CONSTRAINT offer_grant_entitlement
        CHECK ((kind = 'ENTITLEMENT') = (feature_id IS NOT NULL AND entitlement IS NOT NULL)),
    CONSTRAINT offer_grant_add_on
        CHECK ((kind = 'ADD_ON') = (add_on_id IS NOT NULL AND quantity IS NOT NULL
                                    AND add_on_end IS NOT NULL)),
    CONSTRAINT offer_grant_discount_window
        CHECK (kind <> 'DISCOUNT' OR (anchor = 'BILLING_START'
                                      AND duration_kind IN ('FOREVER', 'MONTHS', 'INVOICES'))),
    CONSTRAINT offer_grant_invoices CHECK (duration_kind <> 'INVOICES' OR kind = 'DISCOUNT')
);
CREATE UNIQUE INDEX idx_offer_grant_live_seq ON offer_grant (offer_id, seq) WHERE removed_at IS NULL;
CREATE INDEX idx_offer_grant_tenant_id ON offer_grant (tenant_id);
CREATE INDEX idx_offer_grant_coupon_id ON offer_grant (coupon_id);
CREATE INDEX idx_offer_grant_feature_id ON offer_grant (feature_id);
CREATE INDEX idx_offer_grant_add_on_id ON offer_grant (add_on_id);

-- An offer applied to a subscription, once (R-173); its id derives from the subscription, the
-- offer and the coupon, so a replay writes nothing.
CREATE TABLE offer_application (
    id               UUID             PRIMARY KEY,
    tenant_id        UUID             NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    offer_id         UUID             NOT NULL REFERENCES trial_offer (id),
    customer_id      UUID             NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    subscription_id  UUID             NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    -- A coupon deleted takes its redemptions with it, as its applied coupons.
    coupon_id        UUID             REFERENCES coupon (id) ON DELETE CASCADE,
    source           TEXT             NOT NULL
        CHECK (source IN ('PLAN', 'OPERATOR', 'COUPON', 'RETENTION', 'QUOTE', 'API')),
    start_on         DATE             NOT NULL,
    billing_start_on DATE             NOT NULL,
    applied_at       TIMESTAMP        NOT NULL,
    actor_type       "ActorTypeEnum"  NOT NULL,
    actor_uuid       UUID,
    actor_alias      TEXT,
    -- When its grants written at the subscription's start were written.
    started_at       TIMESTAMP,
    withdrawn_at     TIMESTAMP,
    -- The grants it gives, as the offer had them when applied.
    grant_ids        UUID[]           NOT NULL DEFAULT '{}',
    CONSTRAINT offer_application_once UNIQUE (subscription_id, offer_id),
    CONSTRAINT offer_application_coupon CHECK ((source = 'COUPON') = (coupon_id IS NOT NULL))
);
CREATE INDEX idx_offer_application_tenant_id ON offer_application (tenant_id);
CREATE INDEX idx_offer_application_offer_customer ON offer_application (offer_id, customer_id);
CREATE INDEX idx_offer_application_customer_id ON offer_application (customer_id);
CREATE INDEX idx_offer_application_coupon_id ON offer_application (coupon_id);

-- The engine rows an application wrote, per grant: an applied coupon, a credit grant, an
-- entitlement or a dated add-on.
CREATE TABLE offer_application_item (
    application_id UUID      NOT NULL REFERENCES offer_application (id) ON DELETE CASCADE,
    grant_id       UUID      NOT NULL REFERENCES offer_grant (id) ON DELETE CASCADE,
    tenant_id      UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    kind           TEXT      NOT NULL
        CHECK (kind IN ('APPLIED_COUPON', 'CREDIT_GRANT', 'ENTITLEMENT', 'ADD_ON')),
    target_id      UUID      NOT NULL,
    created_at     TIMESTAMP NOT NULL,
    -- Ended: withdrawn, with its subscription or at its window's end (`grant.ended` sent once).
    ended_at       TIMESTAMP,
    -- When its grant's window ends on its own (R-178); NULL never (forever, counted in invoices).
    ends_at        TIMESTAMP,
    PRIMARY KEY (kind, target_id)
);
CREATE INDEX idx_offer_application_item_application_id ON offer_application_item (application_id);
CREATE INDEX idx_offer_application_item_grant_id ON offer_application_item (grant_id);
CREATE INDEX idx_offer_application_item_tenant_id ON offer_application_item (tenant_id);
CREATE INDEX idx_offer_application_item_window_end ON offer_application_item (ends_at)
    WHERE ended_at IS NULL AND ends_at IS NOT NULL;

ALTER TABLE retention_offer ADD COLUMN offer_id UUID REFERENCES trial_offer (id);
CREATE INDEX idx_retention_offer_offer_id ON retention_offer (offer_id);

-- The offer a quote's subscription gets, frozen when it is published (release 3 of the plan).
CREATE TABLE quote_offer (
    quote_id       UUID        PRIMARY KEY REFERENCES quote (id) ON DELETE CASCADE,
    tenant_id      UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    offer_id       UUID        REFERENCES trial_offer (id),
    offer_snapshot JSONB,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX idx_quote_offer_tenant_id ON quote_offer (tenant_id);
CREATE INDEX idx_quote_offer_offer_id ON quote_offer (offer_id);

-- A checkout session's offer as asked (`{"type": "plan" | "none" | "offer", "id"?}`); NULL asks
-- the plan's.
ALTER TABLE checkout_session ADD COLUMN IF NOT EXISTS offer_request JSONB;

-- Each coupon wrapped in an offer of its own whose one grant is the coupon itself, ids derived
-- from the coupon's, so wrapping again writes nothing. A coupon a grant owns is not wrapped.
CREATE FUNCTION offer_wrap_coupons(coupon_ids UUID[]) RETURNS VOID
    LANGUAGE sql AS
$$
INSERT INTO trial_offer (id, tenant_id, name, code, duration_days, free, trial_plan_id, end_action,
                         fallback_plan_version_id, eligibility_scope, archived_at, created_at,
                         updated_at, standalone)
SELECT md5('coupon-offer:' || c.id::text)::uuid, c.tenant_id,
       COALESCE(c.code, NULLIF(c.description, ''), 'Coupon'), NULL, NULL, TRUE, NULL, 'CONVERT',
       NULL, 'NONE', NULL, c.created_at, c.created_at, FALSE
FROM coupon c
WHERE c.id = ANY (coupon_ids)
  AND c.offer_id IS NULL
  AND NOT EXISTS (SELECT 1 FROM offer_grant g WHERE g.coupon_id = c.id)
ON CONFLICT (id) DO NOTHING;

INSERT INTO offer_grant (id, tenant_id, offer_id, seq, kind, anchor, duration_kind,
                         duration_value, coupon_id, created_at)
SELECT md5('coupon-grant:' || c.id::text)::uuid, c.tenant_id,
       md5('coupon-offer:' || c.id::text)::uuid, 0,
       CASE WHEN c.discount ? 'Credit' THEN 'CREDIT' ELSE 'DISCOUNT' END,
       CASE WHEN c.discount ? 'Credit' THEN 'START' ELSE 'BILLING_START' END,
       CASE
           WHEN c.discount ? 'Credit' THEN
               CASE WHEN c.discount -> 'Credit' ->> 'expires_in_days' IS NULL THEN 'FOREVER'
                    ELSE 'DAYS' END
           WHEN c.duration_months IS NOT NULL THEN 'MONTHS'
           WHEN c.recurring_value IS NOT NULL THEN 'INVOICES'
           ELSE 'FOREVER'
       END,
       CASE
           WHEN c.discount ? 'Credit' THEN (c.discount -> 'Credit' ->> 'expires_in_days')::int
           WHEN c.duration_months IS NOT NULL THEN GREATEST(c.duration_months, 0)
           WHEN c.recurring_value IS NOT NULL THEN GREATEST(c.recurring_value, 0)
       END,
       c.id, c.created_at
FROM coupon c
WHERE c.id = ANY (coupon_ids)
  AND c.offer_id IS NULL
  AND NOT EXISTS (SELECT 1 FROM offer_grant g WHERE g.coupon_id = c.id)
ON CONFLICT (id) DO NOTHING;

UPDATE coupon c
SET offer_id = md5('coupon-offer:' || c.id::text)::uuid
WHERE c.id = ANY (coupon_ids)
  AND c.offer_id IS NULL
  AND EXISTS (SELECT 1 FROM offer_grant g
              WHERE g.id = md5('coupon-grant:' || c.id::text)::uuid AND g.coupon_id = c.id);

UPDATE retention_offer r
SET offer_id = c.offer_id
FROM coupon c
WHERE r.coupon_id = c.id
  AND c.id = ANY (coupon_ids)
  AND c.offer_id IS NOT NULL
  AND r.offer_id IS DISTINCT FROM c.offer_id;
$$;

SELECT offer_wrap_coupons(ARRAY(SELECT id FROM coupon));

-- A pending credit grant dated again (its offer's trial moved) changes what the wallet projects.
SELECT pgmq.bind_topic('credit_grant.updated', 'credit_recompute');

-- ══ customer_hierarchy ══
-- An account hierarchy: a customer can sit under a parent customer of the same tenant, e.g. the
-- accounts a contracting entity holds, each billed on its own.
ALTER TABLE "customer"
  ADD COLUMN "parent_customer_id" UUID,
  ADD CONSTRAINT "customer_parent_customer_id_fkey" FOREIGN KEY ("parent_customer_id")
    REFERENCES "customer" ON DELETE SET NULL NOT VALID,
  ADD CONSTRAINT "customer_parent_not_self" CHECK ("parent_customer_id" <> "id") NOT VALID;
ALTER TABLE "customer" VALIDATE CONSTRAINT "customer_parent_customer_id_fkey";
ALTER TABLE "customer" VALIDATE CONSTRAINT "customer_parent_not_self";

CREATE INDEX "customer_parent_customer_id_idx" ON "customer" ("tenant_id", "parent_customer_id")
  WHERE "parent_customer_id" IS NOT NULL;

-- ══ volume_agreements ══
-- Volume agreements (ADR-0021): tiers of the members' pooled metrics counted on the volume of all
-- of them over each window of the agreement's grid, each member invoiced on its own.
ALTER TABLE subscription ADD CONSTRAINT subscription_id_tenant_key UNIQUE (id, tenant_id);
ALTER TABLE billable_metric ADD CONSTRAINT billable_metric_id_tenant_key UNIQUE (id, tenant_id);

CREATE TABLE volume_agreement (
    id                 UUID PRIMARY KEY,
    tenant_id          UUID                NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    name               TEXT                NOT NULL,
    currency           TEXT                NOT NULL,
    cadence            "BillingPeriodEnum" NOT NULL,
    billing_day_anchor SMALLINT            NOT NULL CHECK (billing_day_anchor BETWEEN 1 AND 31),
    start_date         DATE                NOT NULL,
    end_date           DATE CHECK (end_date > start_date),
    owner_customer_id  UUID REFERENCES customer (id) ON DELETE SET NULL,
    archived_at        TIMESTAMPTZ,
    created_at         TIMESTAMPTZ         NOT NULL DEFAULT now(),
    created_by         UUID                NOT NULL,
    updated_at         TIMESTAMPTZ,
    CONSTRAINT volume_agreement_id_tenant_key UNIQUE (id, tenant_id)
);
CREATE INDEX volume_agreement_tenant_idx ON volume_agreement (tenant_id) WHERE archived_at IS NULL;

CREATE TABLE volume_agreement_metric (
    agreement_id      UUID NOT NULL,
    tenant_id         UUID NOT NULL,
    billable_metric_id UUID NOT NULL,
    PRIMARY KEY (agreement_id, billable_metric_id),
    FOREIGN KEY (agreement_id, tenant_id) REFERENCES volume_agreement (id, tenant_id) ON DELETE CASCADE,
    FOREIGN KEY (billable_metric_id, tenant_id) REFERENCES billable_metric (id, tenant_id) ON DELETE CASCADE
);

CREATE TABLE volume_agreement_member (
    id              UUID PRIMARY KEY,
    tenant_id       UUID        NOT NULL,
    agreement_id    UUID        NOT NULL,
    subscription_id UUID        NOT NULL,
    from_date       DATE        NOT NULL,
    until_date      DATE CHECK (until_date > from_date),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    FOREIGN KEY (agreement_id, tenant_id) REFERENCES volume_agreement (id, tenant_id) ON DELETE CASCADE,
    FOREIGN KEY (subscription_id, tenant_id) REFERENCES subscription (id, tenant_id) ON DELETE CASCADE
);
CREATE INDEX volume_agreement_member_agreement_idx ON volume_agreement_member (agreement_id, from_date);
CREATE INDEX volume_agreement_member_subscription_idx ON volume_agreement_member (subscription_id);

-- A window's volume of one pooled metric, written once by the window's close (ADR-0021 §4).
CREATE TABLE volume_agreement_basis (
    tenant_id          UUID        NOT NULL,
    agreement_id       UUID        NOT NULL,
    billable_metric_id UUID        NOT NULL,
    period_start       DATE        NOT NULL,
    period_end         DATE        NOT NULL CHECK (period_end > period_start),
    quantity           NUMERIC     NOT NULL CHECK (quantity >= 0),
    closed_at          TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (agreement_id, billable_metric_id, period_start),
    FOREIGN KEY (agreement_id, tenant_id) REFERENCES volume_agreement (id, tenant_id) ON DELETE CASCADE
);

-- What each member invoice priced its pooled lines of a window at, recorded as it is issued: the
-- window's closed basis, or a leaver's live volume when its final invoice was priced (ADR-0021 §4).
CREATE TABLE volume_agreement_invoice_basis (
    tenant_id          UUID        NOT NULL,
    invoice_id         UUID        NOT NULL REFERENCES invoice (id) ON DELETE CASCADE,
    agreement_id       UUID        NOT NULL,
    billable_metric_id UUID        NOT NULL,
    period_start       DATE        NOT NULL,
    period_end         DATE        NOT NULL CHECK (period_end > period_start),
    quantity           NUMERIC     NOT NULL CHECK (quantity >= 0),
    recorded_at        TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (invoice_id, billable_metric_id, period_start),
    FOREIGN KEY (agreement_id, tenant_id) REFERENCES volume_agreement (id, tenant_id) ON DELETE CASCADE
);
CREATE INDEX volume_agreement_invoice_basis_agreement_idx
    ON volume_agreement_invoice_basis (agreement_id, period_start);

-- ══ contract_terms ══
-- A quote's contract term (ADR-0022 §2): signed with the quote, written as its subscription's term
-- on conversion, counted in months from the billing start.
CREATE TABLE quote_term (
    quote_id       UUID PRIMARY KEY REFERENCES quote (id) ON DELETE CASCADE,
    tenant_id      UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    term_months    INTEGER     NOT NULL CHECK (term_months BETWEEN 1 AND 120),
    auto_renew     BOOLEAN     NOT NULL,
    renewal_months INTEGER     NOT NULL CHECK (renewal_months BETWEEN 1 AND 120),
    notice_days    INTEGER     NOT NULL DEFAULT 0 CHECK (notice_days >= 0),
    uplift_percent NUMERIC CHECK (uplift_percent >= 0),
    updated_at     TIMESTAMP   NOT NULL
);

-- How a subscription was sold (ADR-0022 §4); null when nothing proves it. Backfilled only from
-- proof: its quote, its import, its self-serve checkout.
ALTER TABLE subscription
    ADD COLUMN IF NOT EXISTS sold_via TEXT,
    ADD CONSTRAINT subscription_sold_via_check
        CHECK (sold_via IN ('SELF_SERVE', 'QUOTE', 'APP', 'API', 'IMPORT')) NOT VALID;

-- How it was sold is not a change of the subscription: the backfill leaves updated_at and its
-- activity as they were.
ALTER TABLE subscription DISABLE TRIGGER trg_subscription_touch;
UPDATE subscription SET sold_via = 'QUOTE' WHERE quote_id IS NOT NULL;
UPDATE subscription SET sold_via = 'IMPORT' WHERE sold_via IS NULL AND imported_at IS NOT NULL;
UPDATE subscription s SET sold_via = 'SELF_SERVE'
WHERE s.sold_via IS NULL
  AND EXISTS (SELECT 1 FROM checkout_session cs
              WHERE cs.subscription_id = s.id AND cs.checkout_type = 'SELF_SERVE');
ALTER TABLE subscription ENABLE TRIGGER trg_subscription_touch;
ALTER TABLE subscription VALIDATE CONSTRAINT subscription_sold_via_check;

-- ══ offers_release_2 ══
-- Offers (ADR 0019), release 2. No conversion of existing rows: a release-2 pod writes the new
-- shapes, older pods read none of them but offer coupons (spec §9.3).

-- A coupon gives its own discount or a catalog offer (R-182).
ALTER TABLE coupon ALTER COLUMN discount DROP NOT NULL;
ALTER TABLE coupon
    ADD CONSTRAINT coupon_terms
        CHECK (discount IS NOT NULL OR (offer_id IS NOT NULL AND code IS NOT NULL
                                        AND duration_months IS NULL AND recurring_value IS NULL
                                        AND fixed_amounts IS NULL)) NOT VALID;
ALTER TABLE coupon VALIDATE CONSTRAINT coupon_terms;

-- A code redeemed by the cancel flow is a RETENTION application naming it (R-183, R-186).
ALTER TABLE offer_application DROP CONSTRAINT offer_application_coupon;
ALTER TABLE offer_application
    ADD CONSTRAINT offer_application_coupon_source
        CHECK ((source <> 'COUPON' OR coupon_id IS NOT NULL)
           AND (coupon_id IS NULL OR source IN ('COUPON', 'RETENTION')));
-- Once per customer through applications (R-181).
CREATE INDEX idx_offer_application_coupon_customer
    ON offer_application (coupon_id, customer_id) WHERE coupon_id IS NOT NULL AND withdrawn_at IS NULL;

-- A quote's offer: the plan's start offer or a catalog one, frozen at publish (R-187).
ALTER TABLE quote_offer
    ADD COLUMN asked     TEXT NOT NULL DEFAULT 'OFFER'
        CONSTRAINT quote_offer_asked CHECK (asked IN ('PLAN', 'OFFER')),
    ADD COLUMN frozen_at TIMESTAMPTZ;
ALTER TABLE quote_offer
    ADD CONSTRAINT quote_offer_named CHECK (asked = 'PLAN' OR offer_id IS NOT NULL),
    ADD CONSTRAINT quote_offer_frozen CHECK ((frozen_at IS NULL) = (offer_snapshot IS NULL));
-- A quote coupon giving an offer: that offer as published, `{offer_id, name, grant_ids, grants}`.
ALTER TABLE quote_coupon ADD COLUMN offer_snapshot JSONB;

-- Credit ended early on request lapses as such, not as ended with its subscription (R-185).
ALTER TABLE customer_credit_grant DROP CONSTRAINT customer_credit_grant_end_reason_check;
ALTER TABLE customer_credit_grant
    ADD CONSTRAINT customer_credit_grant_end_reason_check
        CHECK (end_reason IN ('SUBSCRIPTION_ENDED', 'PLAN_CHANGE', 'REVOKED')) NOT VALID;
ALTER TABLE customer_credit_grant VALIDATE CONSTRAINT customer_credit_grant_end_reason_check;
