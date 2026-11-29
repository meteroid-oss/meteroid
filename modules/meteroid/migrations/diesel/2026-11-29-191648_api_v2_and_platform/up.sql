-- Public API v2 (idempotency, invoice updated_at, metric catalog codes, API keys, webhook secrets
-- and versions, created_at indexes), Connect, the invoice's dead columns, enum values, tenant
-- modules, the document language of CN, JP and MO entities and the workers' one-off passes.
SET LOCAL lock_timeout = '5s';

-- ══ api_idempotency_key_retention ══
-- The retention job forgets the v2 middleware's replay records (operation `v2`) older than 24
-- hours, oldest first, a bounded batch per run (ADR-0013 §3): it finds them by operation and claim
-- time. v1's keys and the store's own are kept, so the index leads with the operation: a run never
-- walks the kept rows to reach the ones it forgets.
--
-- Built in the transaction, not CONCURRENTLY: the table holds every key v1's credit and invoice
-- writes claimed since it was created (2026-10-08), one row per keyed request. Hundreds of
-- thousands of rows at most at the largest installation's volume, which a b-tree sorts in about a
-- second, ten million rows within the half-minute a deploy can lock for; the deploy stops the old
-- pods first, so the build blocks no write. Should one still serve, its long transaction fails
-- this run instead of queueing every query behind it; the next start retries.

CREATE INDEX api_idempotency_key_operation_created_at_idx ON api_idempotency_key (operation, created_at);

-- ══ invoice_updated_at ══
-- Public API v2 (ADR-0013 §12): when an invoice last changed, which `GET /api/v2/invoices` filters
-- on (`updated_after`). `invoice.updated_at` was written by some paths only (status, settlement,
-- custom properties); a draft's identity, annexes or memo edited moved nothing. Every write of the
-- row now sets it, the columns the engine and the store keep for themselves aside.

-- A draft whose lines were refreshed after its `updated_at` was last written takes that time, so
-- that `updated_at` alone says when any row last changed and a refresh need not count. Drafts only:
-- an issued invoice's two stamps can differ by microseconds, and rewriting every issued invoice
-- would re-stamp them all for the analytics projector. The drafts are a few per subscription at
-- most (about 20,000 subscriptions in the largest installation), so a few seconds at worst.
UPDATE invoice
SET updated_at = data_updated_at AT TIME ZONE 'UTC'
WHERE status = 'DRAFT'
  AND data_updated_at AT TIME ZONE 'UTC' > coalesce(updated_at, created_at);

-- What is bookkeeping, writing which changes nothing a reader of the invoice sees:
--   updated_at                  the column itself (a path setting it keeps its value);
--   data_updated_at             when a draft's lines were last computed: the background refresh
--                               stamps it hourly while a draft waits, whether or not they moved;
--                               lines that moved count through `line_items` and the totals;
--   store_committed_at, store_xid
--                               the analytics projector's markers, stamped by their own
--                               triggers, which fire before this one (by name): a write of
--                               bookkeeping only puts them back, so the projector skips it;
--   conn_meta                   the ids of the invoice in connected accounting tools;
--   next_payment_attempt_at, auto_charge_requested_at
--                               the payment retries and the automatic charge the engine schedules;
--   finalize_after, delivery_held_at
--                               when the engine may finalize the draft and send it.
-- Anything else is an edit: lines and totals, status, payment, dates, the customer's and the
-- seller's details, annexes, memo, reference, purchase order, custom properties, files, the
-- e-invoicing status and report.
--
-- No backfill beyond the refreshed rows above (it would rewrite the table and re-stamp every row
-- for the projector): a row unchanged since reads as changed at the later of its `updated_at` and
-- its creation. A BEFORE trigger on the row being written takes no lock of its own. The stamp is
-- the clock when the row is written (`clock_timestamp()`, not `now()`, the transaction's start):
-- the change becomes visible when its transaction commits, at most that transaction's remaining
-- length later.
CREATE FUNCTION invoice_touch() RETURNS trigger
    LANGUAGE plpgsql AS
$$
DECLARE
    bookkeeping TEXT[] := ARRAY [
        'updated_at', 'data_updated_at', 'store_committed_at', 'store_xid', 'conn_meta',
        'next_payment_attempt_at', 'auto_charge_requested_at', 'finalize_after', 'delivery_held_at'];
BEGIN
    IF (to_jsonb(NEW) - bookkeeping) IS DISTINCT FROM (to_jsonb(OLD) - bookkeeping) THEN
        NEW.updated_at := clock_timestamp();
    ELSIF NEW.updated_at IS NOT DISTINCT FROM OLD.updated_at THEN
        NEW.store_committed_at := OLD.store_committed_at;
        NEW.store_xid := OLD.store_xid;
    END IF;
    RETURN NEW;
END
$$;

CREATE TRIGGER trg_invoice_touch
    BEFORE UPDATE ON invoice
    FOR EACH ROW EXECUTE FUNCTION invoice_touch();

-- ══ billable_metric_catalog_code ══
-- Public API v2 (ADR-0013 §3): a metric gets a `catalog_code` of its own, unique per tenant
-- (archived metrics included) and immutable, which v2 names it by. Its `code` stays the code its
-- usage events carry: several metrics may read one event code, each aggregating it its own way.
-- No metric is changed or archived here; v1, gRPC and metering keep reading `code`.

-- What a metric's catalog code is made from: its event code when that is a code (as v2 writes
-- them: lowercase letters, digits, '-' and '_', starting with a letter or a digit, at most 64,
-- never reading as a metric id), else the event code's slug.
CREATE FUNCTION metric_catalog_code_base(event_code TEXT) RETURNS TEXT
    LANGUAGE sql
    IMMUTABLE AS
$$
SELECT CASE
           WHEN event_code ~ '^[a-z0-9][a-z0-9_-]{0,63}$'
               AND left(event_code, 3) <> 'bm_'
               AND event_code !~ '^[0-9a-f]{8}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{12}$'
               THEN event_code
           ELSE catalog_code_slug(event_code, 'metric')
           END
$$;

-- `unique_catalog_code` for metrics, which hold their code in `catalog_code`: `base`, or
-- `base-2`, `base-3`… the first no metric of the tenant holds and no other transaction is
-- choosing or setting, passed over rather than waited for. The lock of the code returned is held
-- until this transaction ends.
CREATE FUNCTION unique_metric_catalog_code(tenant UUID, base TEXT) RETURNS TEXT
    LANGUAGE plpgsql AS
$$
DECLARE
    candidate TEXT := base;
    n         INT  := 1;
BEGIN
    LOOP
        IF NOT EXISTS (SELECT 1 FROM billable_metric WHERE tenant_id = tenant AND catalog_code = candidate)
            AND pg_try_advisory_xact_lock(catalog_code_lock('billable_metric'::REGCLASS, tenant, candidate)) THEN
            -- Probed again: the lock's last holder may have committed the code since the probe.
            EXIT WHEN NOT EXISTS (SELECT 1
                                  FROM billable_metric
                                  WHERE tenant_id = tenant
                                    AND catalog_code = candidate);
        END IF;
        n := n + 1;
        candidate := base || '-' || n;
    END LOOP;
    RETURN candidate;
END
$$;

-- A metric inserted without a catalog code gets its event code's, unique in its tenant: every
-- insert path written before catalog codes keeps working, and a filled code never waits. One
-- inserted with its code (API v2) takes the code's lock, waiting only for a transaction choosing
-- or holding that same code, which the unique index would make it wait for anyway; so a filled
-- code never takes one an explicit insert holds. Nothing updates a catalog code: the trigger is
-- on insert only.
CREATE FUNCTION fill_metric_catalog_code() RETURNS trigger
    LANGUAGE plpgsql AS
$$
BEGIN
    IF NEW.catalog_code IS NULL THEN
        NEW.catalog_code := unique_metric_catalog_code(NEW.tenant_id, metric_catalog_code_base(NEW.code));
    ELSE
        PERFORM pg_advisory_xact_lock(catalog_code_lock(TG_RELID::REGCLASS, NEW.tenant_id, NEW.catalog_code));
    END IF;
    RETURN NEW;
END
$$;

ALTER TABLE billable_metric ADD COLUMN catalog_code TEXT;

-- Before the backfill, so each probe of its leftovers is an index lookup (NULLs never collide).
CREATE UNIQUE INDEX billable_metric_tenant_catalog_code_key ON billable_metric (tenant_id, catalog_code);

-- Per tenant and base, live metrics first, then archived, oldest first: the first keeps the base
-- bare, the others are numbered `-2`, `-3`… A numbered code that is another base bare (two
-- `calls` beside a `calls-2`) is left to `unique_metric_catalog_code`, the next free number.
WITH based AS (SELECT id,
                      tenant_id,
                      metric_catalog_code_base(code)                                 AS base,
                      row_number() OVER (PARTITION BY tenant_id, metric_catalog_code_base(code)
                          ORDER BY archived_at IS NOT NULL, created_at, id)         AS n
               FROM billable_metric)
UPDATE billable_metric AS target
SET catalog_code = CASE WHEN based.n = 1 THEN based.base ELSE based.base || '-' || based.n END
FROM based
WHERE target.id = based.id
  AND (based.n = 1
    OR NOT EXISTS (SELECT 1
                   FROM based bare
                   WHERE bare.tenant_id = based.tenant_id
                     AND bare.n = 1
                     AND bare.base = based.base || '-' || based.n));

DO
$$
    DECLARE
        r RECORD;
    BEGIN
        FOR r IN SELECT id, tenant_id, code
                 FROM billable_metric
                 WHERE catalog_code IS NULL
                 ORDER BY tenant_id, archived_at IS NOT NULL, created_at, id
            LOOP
                UPDATE billable_metric
                SET catalog_code = unique_metric_catalog_code(r.tenant_id, metric_catalog_code_base(r.code))
                WHERE id = r.id;
            END LOOP;
    END
$$;

ALTER TABLE billable_metric ALTER COLUMN catalog_code SET NOT NULL;

CREATE TRIGGER trg_billable_metric_fill_catalog_code
    BEFORE INSERT ON billable_metric
    FOR EACH ROW EXECUTE FUNCTION fill_metric_catalog_code();

-- ══ publishable_api_keys ══
-- Publishable keys (`pk_{env}_…`, docs/design/FRONTEND_SDK.md §5.3): an API key kind that only
-- reads the client API's public routes from a browser. A secret key is stored as its argon2 hash
-- and shown once; a publishable key is not a secret, so it is kept whole to be shown again, and has
-- no hash: `hash` stays empty, which no argon2 check accepts. The secret key validation reads
-- `kind = 'SECRET'` only, and only secret keys' hashes are unique: every publishable key's is empty.

CREATE TYPE "ApiTokenKindEnum" AS ENUM ('SECRET', 'PUBLISHABLE');

ALTER TABLE api_token
    ADD COLUMN kind "ApiTokenKindEnum" NOT NULL DEFAULT 'SECRET',
    -- The browser origins (scheme://host[:port]) a publishable key is accepted from; none: any.
    ADD COLUMN allowed_origins TEXT[] NOT NULL DEFAULT '{}',
    ADD COLUMN publishable_key TEXT,
    ADD CONSTRAINT api_token_kind_check CHECK (
        (kind = 'SECRET' AND publishable_key IS NULL AND allowed_origins = '{}')
        OR (kind = 'PUBLISHABLE' AND publishable_key IS NOT NULL AND hash = '')
    );

DROP INDEX api_token_hash_key;
CREATE UNIQUE INDEX api_token_hash_key ON api_token (hash) WHERE kind = 'SECRET';

-- ══ api_idempotency_response_content_type ══
-- A v2 write's kept response is replayed with the content type it was answered with (ADR-0013 §3):
-- a problem stays `application/problem+json`. NULL on the responses kept before, read as JSON.

ALTER TABLE api_idempotency_key ADD COLUMN response_content_type TEXT;

-- ══ webhook_out_retired_secret ══
-- Every signing secret an endpoint rotated away from signs beside its current one for 24 hours
-- (ADR-0013 §15), however often it is rotated in that window: one row per retired secret, sealed
-- with the store crypt key as the endpoint's `secret` is. The endpoint's single
-- `previous_secret` is moved here and no longer written (read only while a release still
-- rotating into it rolls out).

CREATE TABLE webhook_out_retired_secret (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    endpoint_id UUID NOT NULL REFERENCES webhook_out_endpoint (id) ON DELETE CASCADE,
    secret TEXT NOT NULL,
    expires_at TIMESTAMP NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT (now() AT TIME ZONE 'UTC')
);

CREATE INDEX webhook_out_retired_secret_endpoint_idx
    ON webhook_out_retired_secret (endpoint_id, expires_at);

INSERT INTO webhook_out_retired_secret (id, tenant_id, endpoint_id, secret, expires_at)
SELECT gen_random_uuid(), tenant_id, id, previous_secret, previous_secret_expires_at
FROM webhook_out_endpoint
WHERE previous_secret IS NOT NULL
  AND previous_secret_expires_at > (now() AT TIME ZONE 'UTC');

UPDATE webhook_out_endpoint
SET previous_secret = NULL, previous_secret_expires_at = NULL
WHERE previous_secret IS NOT NULL;

-- ══ connect_withdrawn_invitation ══
-- An Express account still pending onboarding can be revoked: the invitation is withdrawn, no
-- organization ever connected. The constraint refused it (a revoked Express account needed a
-- connected organization), so disconnecting a pending account failed. Skipped where the Connect
-- tables do not exist yet: the OSS bridge creates them with this constraint.

DO $$
BEGIN
    IF to_regclass('connect_connected_account') IS NOT NULL THEN
        ALTER TABLE connect_connected_account DROP CONSTRAINT IF EXISTS chk_express_or_connected;
        ALTER TABLE connect_connected_account
            ADD CONSTRAINT chk_express_or_connected CHECK (
                (connection_type = 'STANDARD' AND connected_organization_id IS NOT NULL) OR
                (connection_type = 'EXPRESS' AND (
                    (status = 'PENDING' AND connected_organization_id IS NULL AND pending_email IS NOT NULL) OR
                    (status = 'REVOKED' AND connected_organization_id IS NULL AND pending_email IS NOT NULL) OR
                    (status != 'PENDING' AND connected_organization_id IS NOT NULL)
                ))
            );
    END IF;
END
$$;

-- ══ webhook_out_endpoint_api_version ══
-- The API version an endpoint's payloads are rendered at (ADR-0013 §15): set from the
-- `Meteroid-Version` of the v2 request that created it. NULL on an endpoint created through v1,
-- the dashboard or before versions were recorded: v1's payloads.

ALTER TABLE webhook_out_endpoint ADD COLUMN api_version TEXT;

-- ══ drop_invoice_dead_columns ══
ALTER TABLE invoice
    DROP COLUMN issued_at,
    DROP COLUMN subtotal_recurring;

-- ══ v2_created_at_indexes ══
-- API v2 lists filter by `created_after` / `created_before` (ADR-0013 §3): a tenant's rows by
-- when they were created, so a narrow window reads its rows rather than walking the whole table in
-- id order. Credit notes are read by their tenant index (`idx_credit_note_tenant_id`).

CREATE INDEX IF NOT EXISTS subscription_tenant_created_at_idx ON subscription (tenant_id, created_at);
CREATE INDEX IF NOT EXISTS invoice_tenant_created_at_idx ON invoice (tenant_id, created_at);
CREATE INDEX IF NOT EXISTS customer_tenant_created_at_idx ON customer (tenant_id, created_at);

-- ══ mollie_activation_milestone ══
ALTER TYPE "MilestoneEnum" ADD VALUE IF NOT EXISTS 'FIRST_MOLLIE_CONNECTED';

-- ══ webhook_out_message_version ══
-- An event's payload rendered at an API version that has payloads of its own (ADR-0013 §15),
-- once per version its endpoints hold, when the event is fanned out: what every delivery and
-- retry at that version sends. `webhook_out_message.payload` stays v1's, which a delivery
-- without a version sends.

CREATE TABLE webhook_out_message_version (
    message_id UUID NOT NULL REFERENCES webhook_out_message (id) ON DELETE CASCADE,
    api_version TEXT NOT NULL,
    payload JSONB NOT NULL,
    PRIMARY KEY (message_id, api_version)
);

-- The version a delivery's payload was rendered at: NULL for v1's payload, else a row of
-- `webhook_out_message_version`. Set when the delivery is created, never changed: a retry or a
-- resend sends the same bytes, whatever the endpoint holds since.
ALTER TABLE webhook_out_delivery ADD COLUMN api_version TEXT;

ALTER TABLE webhook_out_delivery
    ADD CONSTRAINT webhook_out_delivery_message_version_fkey
    FOREIGN KEY (message_id, api_version)
    REFERENCES webhook_out_message_version (message_id, api_version) ON DELETE CASCADE NOT VALID;
ALTER TABLE webhook_out_delivery VALIDATE CONSTRAINT webhook_out_delivery_message_version_fkey;

-- ══ batch_job_signup_plan_backfill ══
ALTER TYPE "BatchJobTypeEnum" ADD VALUE IF NOT EXISTS 'SIGNUP_PLAN_BACKFILL';

-- ══ api_token_permissions_rotation ══
-- NULL permissions: full access, as every key had before.
ALTER TABLE api_token
    ADD COLUMN permissions JSONB,
    ADD COLUMN expires_at TIMESTAMP,
    ADD COLUMN lifetime_days INTEGER CHECK (lifetime_days > 0),
    ADD COLUMN replaced_by_id UUID REFERENCES api_token (id) ON DELETE SET NULL;

CREATE INDEX api_token_replaced_by_id_idx ON api_token (replaced_by_id) WHERE replaced_by_id IS NOT NULL;

-- ══ tenant_module ══
-- The modules a tenant turned on, by module id (e.g. `ai`): a module listed here is active for
-- the tenant on top of what the organization's license grants. Absent means off.
CREATE TABLE tenant_module (
    tenant_id  UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    module     TEXT        NOT NULL CHECK (module ~ '^[a-z][a-z0-9-]{0,63}$'),
    enabled_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, module)
);

-- ══ keep_document_language_cn_jp_mo ══
-- CN and JP entities resolved to en-US before zh-CN and ja-JP bundles existed, and MO
-- still does; pin what they were issuing in so their documents keep their language.
UPDATE invoicing_entity
SET invoicing_language = 'en-US'
WHERE (invoicing_language IS NULL OR btrim(invoicing_language) = '')
  AND country IN ('CN', 'JP', 'MO');

-- ══ one_off_pass ══
-- A pass the workers run once per install, at their first start after the release adding it (the
-- carried debts stranded before the upgrade, B12): named here once it completed, never run again.
SET LOCAL lock_timeout = '10s';

CREATE TABLE one_off_pass
(
    name         TEXT PRIMARY KEY,
    completed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
