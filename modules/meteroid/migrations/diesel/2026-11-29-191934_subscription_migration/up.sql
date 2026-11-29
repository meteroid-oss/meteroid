-- Subscription migration (EE module `migration`): imported subscriptions, shadow billing, cutover
-- and card-collection campaigns.
SET LOCAL lock_timeout = '5s';

-- ══ subscription_migration ══
-- Subscription migration (EE module `migration`): subscriptions imported from another billing
-- system, shadow-billed against its invoices, then cut over to Meteroid.

CREATE TABLE migration_source
(
    id                     UUID PRIMARY KEY,
    tenant_id              UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    kind                   TEXT        NOT NULL CHECK (kind IN ('LEMON_SQUEEZY', 'STRIPE', 'CSV')),
    name                   TEXT        NOT NULL,
    live_mode              BOOLEAN     NOT NULL DEFAULT FALSE,
    -- The source's own account (a Lemon Squeezy store id, a Stripe account id).
    external_account_id    TEXT,
    -- Encrypted (crypt::encrypt): the API key.
    credentials            TEXT,
    default_currency       TEXT        NOT NULL,
    invoicing_entity_id    UUID REFERENCES invoicing_entity ON DELETE SET NULL,
    sync_requested_at      TIMESTAMPTZ,
    sync_started_at        TIMESTAMPTZ,
    sync_finished_at       TIMESTAMPTZ,
    sync_error             TEXT,
    sync_stats             JSONB       NOT NULL DEFAULT '{}',
    -- Policy, applied to every subscription of the source.
    auto_cutover           BOOLEAN     NOT NULL DEFAULT FALSE,
    drift_tolerance_amount BIGINT      NOT NULL DEFAULT 50 CHECK (drift_tolerance_amount >= 0),
    drift_tolerance_bps    INTEGER     NOT NULL DEFAULT 10 CHECK (drift_tolerance_bps >= 0),
    min_clean_periods      INTEGER     NOT NULL DEFAULT 3 CHECK (min_clean_periods >= 1),
    backtest_periods       INTEGER     NOT NULL DEFAULT 3 CHECK (backtest_periods >= 0),
    max_shadow_days        INTEGER CHECK (max_shadow_days > 0),
    compare_tax            BOOLEAN     NOT NULL DEFAULT FALSE,
    require_payment_method BOOLEAN     NOT NULL DEFAULT TRUE,
    cutover_lead_hours     INTEGER     NOT NULL DEFAULT 24 CHECK (cutover_lead_hours >= 1),
    -- Per bucket ({"tax": {"amount": 100, "bps": 50}}): a period is clean when each bucket is too.
    bucket_tolerances      JSONB       NOT NULL DEFAULT '{}',
    -- [{"plan_id", "auto_cutover", "drift_tolerance_amount", "min_clean_periods"}], over the defaults above.
    plan_overrides         JSONB       NOT NULL DEFAULT '[]',
    -- What a period over tolerance does: SUSPEND (DRIFT, waits for review) or BLOCK.
    breach_action          TEXT        NOT NULL DEFAULT 'SUSPEND' CHECK (breach_action IN ('SUSPEND', 'BLOCK')),
    -- The kill-switch: nothing is scheduled nor cut over while set.
    paused                 BOOLEAN     NOT NULL DEFAULT FALSE,
    -- Every subscription is cut over before this day: the source's sunset, or the merchant's own.
    cutover_deadline       DATE,
    -- An operator confirmed the hand-over checklist (tax, payments, the app's access source).
    readiness_confirmed_at TIMESTAMPTZ,
    readiness_confirmed_by UUID,
    -- The records an operator uploaded, for sources without an API.
    upload                 JSONB,
    archived_at            TIMESTAMPTZ,
    created_by             UUID        NOT NULL,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX migration_source_tenant_idx ON migration_source (tenant_id) WHERE archived_at IS NULL;

CREATE TABLE migration_customer
(
    id          UUID PRIMARY KEY,
    tenant_id   UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    source_id   UUID        NOT NULL REFERENCES migration_source ON DELETE CASCADE,
    external_id TEXT        NOT NULL,
    name        TEXT        NOT NULL,
    email       TEXT,
    country     TEXT,
    address     JSONB       NOT NULL DEFAULT '{}',
    tax_id      TEXT,
    is_company  BOOLEAN     NOT NULL DEFAULT FALSE,
    -- A payment method Meteroid can charge: {"provider", "customer_ref", "payment_method_ref"}.
    payment_method JSONB,
    customer_id UUID REFERENCES customer ON DELETE SET NULL,
    data        JSONB       NOT NULL DEFAULT '{}',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (source_id, external_id)
);

-- One source price, and the Meteroid plan component that bills it.
CREATE TABLE migration_price_mapping
(
    id                    UUID PRIMARY KEY,
    tenant_id             UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    source_id             UUID        NOT NULL REFERENCES migration_source ON DELETE CASCADE,
    external_product_id   TEXT        NOT NULL,
    external_product_name TEXT        NOT NULL,
    external_price_id     TEXT        NOT NULL,
    external_price_name   TEXT        NOT NULL,
    -- Minor units per unit and interval; NULL for tiered prices.
    unit_amount           BIGINT,
    currency              TEXT        NOT NULL,
    billing_interval      TEXT        NOT NULL CHECK (billing_interval IN ('DAY', 'WEEK', 'MONTH', 'YEAR', 'ONE_TIME')),
    interval_count        INTEGER     NOT NULL DEFAULT 1,
    usage_based           BOOLEAN     NOT NULL DEFAULT FALSE,
    pricing_scheme        TEXT        NOT NULL DEFAULT 'STANDARD',
    data                  JSONB       NOT NULL DEFAULT '{}',
    status                TEXT        NOT NULL DEFAULT 'UNMAPPED'
        CHECK (status IN ('SUGGESTED', 'CONFIRMED', 'SKIPPED', 'UNMAPPED')),
    plan_id               UUID REFERENCES plan ON DELETE SET NULL,
    plan_version_id       UUID REFERENCES plan_version ON DELETE SET NULL,
    price_component_id    UUID REFERENCES price_component ON DELETE SET NULL,
    -- SOURCE: the component's price is overridden with the source's, as grandfathered.
    price_mode            TEXT        NOT NULL DEFAULT 'SOURCE' CHECK (price_mode IN ('PLAN', 'SOURCE')),
    confidence            REAL        NOT NULL DEFAULT 0,
    note                  TEXT,
    confirmed_by          UUID,
    confirmed_at          TIMESTAMPTZ,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (source_id, external_price_id)
);

CREATE TABLE migration_subscription
(
    id                          UUID PRIMARY KEY,
    tenant_id                   UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    source_id                   UUID        NOT NULL REFERENCES migration_source ON DELETE CASCADE,
    external_id                 TEXT        NOT NULL,
    external_customer_id        TEXT        NOT NULL,
    migration_customer_id       UUID REFERENCES migration_customer ON DELETE SET NULL,
    external_price_id           TEXT,
    external_item_id            TEXT,
    quantity                    INTEGER     NOT NULL DEFAULT 1,
    currency                    TEXT        NOT NULL,
    source_status               TEXT        NOT NULL,
    product_name                TEXT        NOT NULL,
    price_name                  TEXT        NOT NULL,
    -- Minor units per month, in `currency`.
    mrr                         BIGINT      NOT NULL DEFAULT 0,
    billing_anchor              INTEGER,
    started_at                  TIMESTAMPTZ NOT NULL,
    current_period_start        TIMESTAMPTZ,
    current_period_end          TIMESTAMPTZ,
    trial_ends_at               TIMESTAMPTZ,
    ends_at                     TIMESTAMPTZ,
    usage_based                 BOOLEAN     NOT NULL DEFAULT FALSE,
    card_brand                  TEXT,
    card_last_four              TEXT,
    payment_processor           TEXT,
    -- [{"external_id", "price_external_id", "quantity", "usage_based"}]: every price it bills.
    items                       JSONB       NOT NULL DEFAULT '[]',
    discount                    JSONB,
    data                        JSONB       NOT NULL DEFAULT '{}',
    state                       TEXT        NOT NULL DEFAULT 'IMPORTED'
        CHECK (state IN ('IMPORTED', 'SHADOW', 'READY', 'SCHEDULED', 'ACTIVE', 'DRIFT', 'BLOCKED')),
    state_reason                TEXT,
    state_changed_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    clean_periods               INTEGER     NOT NULL DEFAULT 0,
    compared_periods            INTEGER     NOT NULL DEFAULT 0,
    last_drift                  BIGINT,
    shadow_stale                BOOLEAN     NOT NULL DEFAULT TRUE,
    -- Operator facts the state is derived from.
    hold_reason                 TEXT,
    held_by                     UUID,
    held_at                     TIMESTAMPTZ,
    drift_accepted_through      DATE,
    exclude_auto_cutover        BOOLEAN     NOT NULL DEFAULT FALSE,
    drift_tolerance_override    BIGINT CHECK (drift_tolerance_override >= 0),
    approved_by                 UUID,
    approved_at                 TIMESTAMPTZ,
    -- Cutover.
    cutover_at                  TIMESTAMPTZ,
    cutover_started_at          TIMESTAMPTZ,
    -- Set when the cutover itself cancelled the source subscription, before creating Meteroid's.
    source_cancelled_at         TIMESTAMPTZ,
    -- For a source cancelled by hand: an operator confirmed it no longer renews.
    manual_cancel_confirmed_at  TIMESTAMPTZ,
    cutover_completed_at        TIMESTAMPTZ,
    cutover_error               TEXT,
    cutover_attempts            INTEGER     NOT NULL DEFAULT 0,
    subscription_id             UUID REFERENCES subscription ON DELETE SET NULL,
    payment_method_strategy     TEXT        NOT NULL DEFAULT 'RECOLLECT'
        CHECK (payment_method_strategy IN ('REUSE', 'RECOLLECT')),
    payment_method_requested_at TIMESTAMPTZ,
    -- Customers emailed for a payment method are reminded until one is added.
    payment_method_reminders    BOOLEAN     NOT NULL DEFAULT FALSE,
    payment_method_emails       INTEGER     NOT NULL DEFAULT 0,
    payment_method_emailed_at   TIMESTAMPTZ,
    imported_at                 TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at                TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at                  TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (source_id, external_id)
);

CREATE INDEX migration_subscription_state_idx ON migration_subscription (tenant_id, source_id, state);
CREATE INDEX migration_subscription_due_idx ON migration_subscription (cutover_at) WHERE state = 'SCHEDULED';
CREATE INDEX migration_subscription_stale_idx ON migration_subscription (source_id) WHERE shadow_stale;

CREATE TABLE migration_source_invoice
(
    id                        UUID PRIMARY KEY,
    tenant_id                 UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    source_id                 UUID        NOT NULL REFERENCES migration_source ON DELETE CASCADE,
    migration_subscription_id UUID        NOT NULL REFERENCES migration_subscription ON DELETE CASCADE,
    external_id               TEXT        NOT NULL,
    billing_reason            TEXT        NOT NULL CHECK (billing_reason IN ('INITIAL', 'RENEWAL', 'UPDATED', 'OTHER')),
    status                    TEXT        NOT NULL,
    currency                  TEXT        NOT NULL,
    -- Minor units, before discount and tax.
    subtotal                  BIGINT      NOT NULL,
    discount                  BIGINT      NOT NULL DEFAULT 0,
    tax                       BIGINT      NOT NULL DEFAULT 0,
    total                     BIGINT      NOT NULL,
    refunded                  BIGINT      NOT NULL DEFAULT 0,
    issued_at                 TIMESTAMPTZ NOT NULL,
    period_start              DATE        NOT NULL,
    period_end                DATE        NOT NULL,
    lines                     JSONB       NOT NULL DEFAULT '[]',
    data                      JSONB       NOT NULL DEFAULT '{}',
    created_at                TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (source_id, external_id)
);

CREATE INDEX migration_source_invoice_sub_idx ON migration_source_invoice (migration_subscription_id, period_start);

-- The source's usage of a usage-based item over one period, captured before the period renews.
CREATE TABLE migration_usage_snapshot
(
    id                        UUID PRIMARY KEY,
    tenant_id                 UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    migration_subscription_id UUID        NOT NULL REFERENCES migration_subscription ON DELETE CASCADE,
    period_start              DATE        NOT NULL,
    period_end                DATE        NOT NULL,
    quantity                  NUMERIC     NOT NULL,
    captured_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (migration_subscription_id, period_start)
);

-- One source invoice against what Meteroid bills for the same period.
CREATE TABLE migration_shadow_period
(
    id                        UUID PRIMARY KEY,
    tenant_id                 UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    migration_subscription_id UUID        NOT NULL REFERENCES migration_subscription ON DELETE CASCADE,
    source_invoice_id         UUID        NOT NULL REFERENCES migration_source_invoice ON DELETE CASCADE,
    period_start              DATE        NOT NULL,
    period_end                DATE        NOT NULL,
    currency                  TEXT        NOT NULL,
    source_subtotal           BIGINT      NOT NULL,
    source_discount           BIGINT      NOT NULL,
    source_tax                BIGINT      NOT NULL,
    source_total              BIGINT      NOT NULL,
    meteroid_subtotal         BIGINT      NOT NULL,
    meteroid_discount         BIGINT      NOT NULL,
    meteroid_tax              BIGINT      NOT NULL,
    meteroid_total            BIGINT      NOT NULL,
    -- Meteroid minus the source, on the compared amount (with or without tax, per the policy).
    drift                     BIGINT      NOT NULL,
    buckets                   JSONB       NOT NULL DEFAULT '{}',
    lines                     JSONB       NOT NULL DEFAULT '[]',
    outcome                   TEXT        NOT NULL CHECK (outcome IN ('CLEAN', 'DRIFT', 'INCOMPLETE', 'ERROR')),
    detail                    TEXT,
    computed_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (migration_subscription_id, source_invoice_id)
);

CREATE TABLE migration_event
(
    id                        UUID PRIMARY KEY,
    tenant_id                 UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    source_id                 UUID        NOT NULL REFERENCES migration_source ON DELETE CASCADE,
    migration_subscription_id UUID REFERENCES migration_subscription ON DELETE CASCADE,
    kind                      TEXT        NOT NULL,
    message                   TEXT        NOT NULL,
    actor_kind                TEXT        NOT NULL CHECK (actor_kind IN ('SYSTEM', 'POLICY', 'USER')),
    actor_id                  UUID,
    metadata                  JSONB       NOT NULL DEFAULT '{}',
    created_at                TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX migration_event_subscription_idx ON migration_event (migration_subscription_id, created_at DESC);
CREATE INDEX migration_event_source_idx ON migration_event (source_id, created_at DESC);

-- ══ migration_improvements ══
ALTER TABLE migration_source DROP CONSTRAINT migration_source_kind_check;
ALTER TABLE migration_source ADD CONSTRAINT migration_source_kind_check
    CHECK (kind IN ('LEMON_SQUEEZY', 'STRIPE', 'CSV', 'PADDLE', 'CHARGEBEE'));

-- WARN lets a period over tolerance through and records it; IGNORE lets it through.
ALTER TABLE migration_source DROP CONSTRAINT migration_source_breach_action_check;
ALTER TABLE migration_source ADD CONSTRAINT migration_source_breach_action_check
    CHECK (breach_action IN ('SUSPEND', 'BLOCK', 'WARN', 'IGNORE'));

-- Where shadow billing reads usage: what the source counted, or Meteroid's metering (dual-send).
ALTER TABLE migration_source
    ADD COLUMN usage_from TEXT NOT NULL DEFAULT 'SOURCE' CHECK (usage_from IN ('SOURCE', 'METERING'));

-- A rolled-back subscription its source didn't resume: the operator resumes it there by then.
ALTER TABLE migration_subscription ADD COLUMN resume_at_source_by TIMESTAMPTZ;

-- The imported card, looked up through Meteroid's own Stripe connector.
ALTER TABLE migration_customer
    ADD COLUMN payment_method_check TEXT
        CHECK (payment_method_check IN ('VERIFIED', 'NOT_FOUND', 'OTHER_CUSTOMER', 'DETACHED', 'UNVERIFIABLE')),
    ADD COLUMN payment_method_check_reason TEXT,
    ADD COLUMN payment_method_checked_at TIMESTAMPTZ;

-- A retried CreateSource with the same request id returns the source it created.
ALTER TABLE migration_source ADD COLUMN request_id TEXT;
CREATE UNIQUE INDEX migration_source_request_id_idx ON migration_source (tenant_id, request_id)
    WHERE request_id IS NOT NULL;

-- ══ migration_card_campaigns ══
-- Card-collection campaigns: who is asked to add a payment method, when, and what happens to
-- those still without one at their deadline. They replace the fixed per-subscription reminders.
CREATE TABLE migration_campaign
(
    id                   UUID PRIMARY KEY,
    tenant_id            UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    source_id            UUID        NOT NULL REFERENCES migration_source ON DELETE CASCADE,
    name                 TEXT        NOT NULL,
    -- Manual requests and the reminders of before campaigns: one per source.
    is_default           BOOLEAN     NOT NULL DEFAULT FALSE,
    status               TEXT        NOT NULL DEFAULT 'DRAFT'
        CHECK (status IN ('DRAFT', 'SCHEDULED', 'RUNNING', 'PAUSED', 'COMPLETED', 'CANCELLED')),
    audience_filter      JSONB       NOT NULL DEFAULT '{}',
    -- Customers matching later join while it runs.
    audience_live        BOOLEAN     NOT NULL DEFAULT TRUE,
    starts_at            TIMESTAMPTZ,
    timezone             TEXT        NOT NULL DEFAULT 'UTC',
    -- Emails go out between these hours (local), on these ISO weekdays (1 = Monday).
    window_start_hour    SMALLINT    NOT NULL DEFAULT 9 CHECK (window_start_hour BETWEEN 0 AND 23),
    window_end_hour      SMALLINT    NOT NULL DEFAULT 17 CHECK (window_end_hour BETWEEN 1 AND 24),
    window_days          SMALLINT[]  NOT NULL DEFAULT '{1,2,3,4,5}',
    -- Days before the member's deadline a reminder goes out on.
    reminder_offsets     INTEGER[]   NOT NULL DEFAULT '{14,7,2}',
    max_emails           INTEGER     NOT NULL DEFAULT 4 CHECK (max_emails BETWEEN 1 AND 6),
    min_gap_days         INTEGER     NOT NULL DEFAULT 3 CHECK (min_gap_days >= 2),
    -- A member's deadline: this many days before the day their card is needed by.
    deadline_offset_days INTEGER     NOT NULL DEFAULT 2 CHECK (deadline_offset_days >= 0),
    deadline_outcome     TEXT        NOT NULL DEFAULT 'HOLD'
        CHECK (deadline_outcome IN ('HOLD', 'CUTOVER_INVOICE', 'CUTOVER_FLAG')),
    max_per_hour         INTEGER     NOT NULL DEFAULT 100 CHECK (max_per_hour > 0),
    max_per_day          INTEGER     NOT NULL DEFAULT 1000 CHECK (max_per_day > 0),
    created_by           UUID,
    updated_by           UUID,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    started_at           TIMESTAMPTZ,
    paused_at            TIMESTAMPTZ,
    cancelled_at         TIMESTAMPTZ,
    completed_at         TIMESTAMPTZ,
    CHECK (window_end_hour > window_start_hour)
);
CREATE INDEX migration_campaign_source_idx ON migration_campaign (source_id, created_at DESC);
CREATE UNIQUE INDEX migration_campaign_default_idx ON migration_campaign (source_id) WHERE is_default;

CREATE TABLE migration_campaign_member
(
    id                    UUID PRIMARY KEY,
    tenant_id             UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    campaign_id           UUID        NOT NULL REFERENCES migration_campaign ON DELETE CASCADE,
    migration_customer_id UUID        NOT NULL REFERENCES migration_customer ON DELETE CASCADE,
    status                TEXT        NOT NULL DEFAULT 'QUEUED'
        CHECK (status IN ('QUEUED', 'EMAILING', 'CARD_ADDED', 'HELD', 'CUT_OVER', 'EXCLUDED',
                          'OPTED_OUT', 'UNREACHABLE', 'LEFT')),
    joined_via            TEXT        NOT NULL CHECK (joined_via IN ('FILTER', 'MANUAL', 'MOVED', 'MIGRATED')),
    deadline              DATE,
    emails_sent           INTEGER     NOT NULL DEFAULT 0,
    last_emailed_at       TIMESTAMPTZ,
    next_send_at          TIMESTAMPTZ,
    -- When a portal link sent to them was first and last seen used.
    first_opened_at       TIMESTAMPTZ,
    last_opened_at        TIMESTAMPTZ,
    card_added_at         TIMESTAMPTZ,
    outcome               TEXT CHECK (outcome IN ('HOLD', 'CUTOVER_INVOICE', 'CUTOVER_FLAG')),
    outcome_applied_at    TIMESTAMPTZ,
    excluded_by           UUID,
    excluded_reason       TEXT,
    -- Their stop link's token: it only stops these reminders, like an unsubscribe link.
    stop_token            TEXT UNIQUE,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (campaign_id, migration_customer_id)
);
-- At most one campaign emails a customer.
CREATE UNIQUE INDEX migration_campaign_member_active_idx
    ON migration_campaign_member (migration_customer_id) WHERE status IN ('QUEUED', 'EMAILING');
CREATE INDEX migration_campaign_member_campaign_idx ON migration_campaign_member (campaign_id, status);

CREATE TABLE migration_campaign_send
(
    id          UUID PRIMARY KEY,
    tenant_id   UUID        NOT NULL REFERENCES tenant ON DELETE CASCADE,
    member_id   UUID        NOT NULL REFERENCES migration_campaign_member ON DELETE CASCADE,
    step        INTEGER     NOT NULL,
    queued_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    sent_at     TIMESTAMPTZ,
    skip_reason TEXT
);
CREATE INDEX migration_campaign_send_member_idx ON migration_campaign_send (member_id, queued_at DESC);
CREATE INDEX migration_campaign_send_sent_idx ON migration_campaign_send (tenant_id, sent_at);

-- Deadline outcomes, read by the state evaluation: held at the source, or cut over without a card.
ALTER TABLE migration_subscription
    ADD COLUMN payment_method_held   BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN payment_method_waived BOOLEAN NOT NULL DEFAULT FALSE;

ALTER TABLE migration_event
    ADD COLUMN campaign_id UUID REFERENCES migration_campaign ON DELETE SET NULL;
CREATE INDEX migration_event_campaign_idx ON migration_event (campaign_id, created_at DESC) WHERE campaign_id IS NOT NULL;

-- Each source's Default campaign, with the cadence reminders had, and their running reminders.
INSERT INTO migration_campaign (id, tenant_id, source_id, name, is_default, status, audience_live,
                                window_start_hour, window_end_hour, window_days, deadline_offset_days,
                                started_at)
SELECT gen_random_uuid(), s.tenant_id, s.id, 'Requested payment methods', TRUE, 'RUNNING', FALSE,
       0, 24, '{1,2,3,4,5,6,7}', 0, now()
FROM migration_source s;

INSERT INTO migration_campaign_member (id, tenant_id, campaign_id, migration_customer_id, status,
                                       joined_via, emails_sent, last_emailed_at)
SELECT gen_random_uuid(), c.tenant_id, c.id, r.migration_customer_id,
       CASE WHEN r.emails > 0 THEN 'EMAILING' ELSE 'QUEUED' END, 'MIGRATED', r.emails, r.emailed_at
FROM (SELECT ms.source_id, ms.migration_customer_id,
             max(ms.payment_method_emails) AS emails,
             max(ms.payment_method_emailed_at) AS emailed_at
      FROM migration_subscription ms
      WHERE ms.payment_method_reminders AND ms.migration_customer_id IS NOT NULL
      GROUP BY ms.source_id, ms.migration_customer_id) r
JOIN migration_campaign c ON c.source_id = r.source_id AND c.is_default;

ALTER TABLE migration_subscription
    DROP COLUMN payment_method_reminders,
    DROP COLUMN payment_method_emails,
    DROP COLUMN payment_method_emailed_at;

-- A change scheduled at the source (a plan change, a pause): its cutover waits until it is gone.
ALTER TABLE migration_subscription ADD COLUMN pending_change TEXT;

-- The customer used a stop link: no campaign emails them again, whichever one they left.
ALTER TABLE migration_customer ADD COLUMN reminders_stopped_at TIMESTAMPTZ;

-- The tax id and address its Meteroid customer was last given from the source: a change not
-- written yet is retried at the next sync.
ALTER TABLE migration_customer ADD COLUMN meteroid_pushed JSONB;

-- The checklist items an operator confirmed with the hand-over, and the automatic ones they waived:
-- an item added later asks again. A source confirmed before had the two items of then.
ALTER TABLE migration_source ADD COLUMN readiness_confirmed_checks TEXT[] NOT NULL DEFAULT '{}';
UPDATE migration_source
SET readiness_confirmed_checks = '{app_access,customer_notice}'
WHERE readiness_confirmed_at IS NOT NULL;
