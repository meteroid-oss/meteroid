-- Entitlements v2 (ADR 0011): the conversion of v1 rows, billing for one resource, a feature's
-- default for that feature. The BLOCKS checks of migrations/preflight/entitlements_v2.sql list
-- the rows it raises on.
SET LOCAL lock_timeout = '10s';

-- ══ entitlements_v2 ══
-- Entitlements v2 (ADR 0011): features carry a kind, policy and level; rows an effect, level,
-- condition, dates and append-only history; resources and app counts. v1 rows are converted.
-- Rollout: while main and v2 overlap, main's batch create (ON CONFLICT) fails. Once v2 has written
-- rows main can't read them: roll back the schema together with the code, never the code alone.

-- UUID v5 over raw bytes, as `Uuid::new_v5`; SHA-1 in plpgsql, so no extension is needed.
CREATE OR REPLACE FUNCTION pg_temp.sha1(msg BYTEA) RETURNS BYTEA
    LANGUAGE plpgsql IMMUTABLE STRICT AS
$$
DECLARE
    mask CONSTANT BIGINT := 4294967295;
    m     BYTEA := msg || decode('80', 'hex');
    h     BIGINT[] := ARRAY [1732584193, 4023233417, 2562383102, 271733878, 3285377520];
    w     BIGINT[];
    a     BIGINT;
    b     BIGINT;
    c     BIGINT;
    d     BIGINT;
    e     BIGINT;
    f     BIGINT;
    k     BIGINT;
    t     BIGINT;
    j     INT;
BEGIN
    WHILE octet_length(m) % 64 <> 56
        LOOP
            m := m || decode('00', 'hex');
        END LOOP;
    m := m || int8send(octet_length(msg)::bigint * 8);
    FOR blk IN 0 .. octet_length(m) / 64 - 1
        LOOP
            w := array_fill(0::bigint, ARRAY [80]);
            FOR i IN 1 .. 16
                LOOP
                    j := blk * 64 + (i - 1) * 4;
                    w[i] := (get_byte(m, j)::bigint << 24) | (get_byte(m, j + 1)::bigint << 16)
                                | (get_byte(m, j + 2)::bigint << 8) | get_byte(m, j + 3)::bigint;
                END LOOP;
            FOR i IN 17 .. 80
                LOOP
                    t := w[i - 3] # w[i - 8] # w[i - 14] # w[i - 16];
                    w[i] := ((t << 1) | (t >> 31)) & mask;
                END LOOP;
            a := h[1];
            b := h[2];
            c := h[3];
            d := h[4];
            e := h[5];
            FOR i IN 1 .. 80
                LOOP
                    IF i <= 20 THEN
                        f := (b & c) | ((b # mask) & d);
                        k := 1518500249;
                    ELSIF i <= 40 THEN
                        f := b # c # d;
                        k := 1859775393;
                    ELSIF i <= 60 THEN
                        f := (b & c) | (b & d) | (c & d);
                        k := 2400959708;
                    ELSE
                        f := b # c # d;
                        k := 3395469782;
                    END IF;
                    t := ((((a << 5) | (a >> 27)) & mask) + f + e + k + w[i]) & mask;
                    e := d;
                    d := c;
                    c := ((b << 30) | (b >> 2)) & mask;
                    b := a;
                    a := t;
                END LOOP;
            h[1] := (h[1] + a) & mask;
            h[2] := (h[2] + b) & mask;
            h[3] := (h[3] + c) & mask;
            h[4] := (h[4] + d) & mask;
            h[5] := (h[5] + e) & mask;
        END LOOP;
    RETURN substr(int8send(h[1]), 5) || substr(int8send(h[2]), 5) || substr(int8send(h[3]), 5)
               || substr(int8send(h[4]), 5) || substr(int8send(h[5]), 5);
END
$$;
CREATE OR REPLACE FUNCTION pg_temp.uuid_v5(ns UUID, name BYTEA) RETURNS UUID
    LANGUAGE sql IMMUTABLE AS
$$
SELECT encode(set_byte(set_byte(substr(h, 1, 16), 6, (get_byte(h, 6) & 15) | 80), 8, (get_byte(h, 8) & 63) | 128),
              'hex')::uuid
FROM (SELECT pg_temp.sha1(uuid_send(ns) || name) AS h OFFSET 0) s
$$;

-- EE monitors move from per-subscription to per-customer ids; state is recomputed. Alerts are
-- copied, not moved, so no threshold fires again. Only customers with monitor state are hashed (a
-- crossing is written with its monitor's state), all of a tenant's if that state was emptied.
CREATE TEMP TABLE monitor_rekey ON COMMIT DROP AS
SELECT c.old_id,
       pg_temp.uuid_v5(c.feature_id, uuid_send(c.customer_id)) AS new_id,
       c.tenant_id,
       c.customer_id
FROM (SELECT pg_temp.uuid_v5(f.id, uuid_send(s.id)) AS old_id,
             f.id                                   AS feature_id,
             s.tenant_id,
             s.customer_id
      FROM subscription s
               JOIN feature f ON f.tenant_id = s.tenant_id AND f.feature_type = 'METERED'
      WHERE s.status IN ('ACTIVE', 'TRIAL_ACTIVE')
        AND (EXISTS (SELECT 1
                     FROM usage_monitor_state ms
                     WHERE ms.tenant_id = s.tenant_id
                       AND ms.customer_id = s.customer_id)
          OR (EXISTS (SELECT 1 FROM usage_alert_state a WHERE a.tenant_id = s.tenant_id)
            AND NOT EXISTS (SELECT 1 FROM usage_monitor_state ms WHERE ms.tenant_id = s.tenant_id)))
        AND EXISTS (SELECT 1 FROM entitlement e WHERE e.feature_id = f.id)
      OFFSET 0) c
WHERE c.old_id IN (SELECT monitor_id FROM usage_monitor_state UNION SELECT monitor_id FROM usage_alert_state);

INSERT
INTO usage_alert_state (monitor_id, window_key, level, tenant_id, fired_at, generation, rearmed, window_start,
                        window_end)
SELECT DISTINCT ON (r.new_id, a.window_key, a.level) r.new_id,
                                                     a.window_key,
                                                     a.level,
                                                     a.tenant_id,
                                                     a.fired_at,
                                                     a.generation,
                                                     a.rearmed,
                                                     a.window_start,
                                                     a.window_end
FROM usage_alert_state a
         JOIN monitor_rekey r ON a.monitor_id = r.old_id
ORDER BY r.new_id, a.window_key, a.level, a.rearmed, a.fired_at DESC
ON CONFLICT (monitor_id, window_key, level) DO NOTHING;

-- The last reading stays, aged past fresh: a check reads it while metering can't answer, until
-- the recompute replaces it, rather than a DENY limit failing closed.
INSERT
INTO usage_monitor_state (monitor_id, window_start, group_key, tenant_id, customer_id, monitor_kind,
                          window_end, used, limit_value, usage_as_of, computed_at, metric_ids)
SELECT DISTINCT ON (r.new_id, ms.window_start) r.new_id,
                                               ms.window_start,
                                               ms.group_key,
                                               ms.tenant_id,
                                               ms.customer_id,
                                               ms.monitor_kind,
                                               ms.window_end,
                                               ms.used,
                                               ms.limit_value,
                                               ms.usage_as_of,
                                               LEAST(ms.computed_at, now() - interval '1 hour'),
                                               ms.metric_ids
FROM usage_monitor_state ms
         JOIN monitor_rekey r ON ms.monitor_id = r.old_id
WHERE ms.group_key = ''
ORDER BY r.new_id, ms.window_start, ms.computed_at DESC, ms.used DESC
ON CONFLICT (monitor_id, window_start, group_key) DO NOTHING;

WITH dropped AS (
    DELETE FROM usage_monitor_state ms
        USING monitor_rekey r
        WHERE ms.monitor_id = r.old_id
        RETURNING r.tenant_id, r.customer_id)
INSERT
INTO credit_recompute_mark (tenant_id, customer_id)
SELECT DISTINCT tenant_id, customer_id
FROM dropped
ON CONFLICT (tenant_id, customer_id) DO NOTHING;

CREATE TYPE "EntitlementEffectEnum" AS ENUM ('SET', 'ADD', 'RAISE_TO', 'CAP_AT');
CREATE TYPE "EntitlementLevelEnum" AS ENUM ('FEATURE', 'CUSTOMER', 'TYPE');
CREATE TYPE "FeatureKindEnum" AS ENUM ('BOOLEAN', 'VALUE', 'LIMIT');
CREATE TYPE "FeatureValueTypeEnum" AS ENUM ('NUMBER', 'TEXT', 'SELECT', 'JSON');
CREATE TYPE "FeatureLimitCountedByEnum" AS ENUM ('EVENTS', 'APP');
CREATE TYPE "AppCountOpEnum" AS ENUM ('SET', 'ADD');

-- Resource types one level below the customer; key position 0 is canonical, the others aliases.
CREATE TABLE resource_type
(
    id             UUID PRIMARY KEY,
    tenant_id      UUID        NOT NULL,
    code           TEXT        NOT NULL,
    name           TEXT        NOT NULL,
    plural_name    TEXT        NOT NULL,
    parent_type_id UUID REFERENCES resource_type (id) CHECK (parent_type_id IS NULL),
    attributes     JSONB       NOT NULL DEFAULT '{}',
    archived_at    TIMESTAMPTZ,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, code)
);

CREATE TABLE resource_type_key
(
    tenant_id        UUID NOT NULL,
    resource_type_id UUID NOT NULL REFERENCES resource_type (id) ON DELETE CASCADE,
    key              TEXT NOT NULL,
    position         INT  NOT NULL CHECK (position >= 0),
    PRIMARY KEY (resource_type_id, position),
    UNIQUE (tenant_id, key)
);

CREATE TABLE resource
(
    id               UUID PRIMARY KEY,
    tenant_id        UUID        NOT NULL,
    customer_id      UUID        NOT NULL,
    resource_type_id UUID        NOT NULL REFERENCES resource_type (id),
    key_value        TEXT        NOT NULL,
    name             TEXT,
    attributes       JSONB       NOT NULL DEFAULT '{}',
    archived_at      TIMESTAMPTZ,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, customer_id, resource_type_id, key_value),
    UNIQUE (customer_id, id)
);
CREATE INDEX resource_type_idx ON resource (resource_type_id);

ALTER TABLE feature
    ADD COLUMN kind                    "FeatureKindEnum",
    ADD COLUMN value_type              "FeatureValueTypeEnum",
    ADD COLUMN unit                    TEXT,
    ADD COLUMN number_higher_is_better BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN select_options          JSONB,
    ADD COLUMN select_ordered          BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN limit_counted_by        "FeatureLimitCountedByEnum",
    ADD COLUMN level_resource_type_id  UUID REFERENCES resource_type (id),
    ADD COLUMN policy                  JSONB;

ALTER TABLE entitlement
    ADD COLUMN lineage_id         UUID,
    ADD COLUMN lineage_created_at TIMESTAMPTZ,
    ADD COLUMN lineage_anchor     TIMESTAMPTZ,
    ADD COLUMN effect             "EntitlementEffectEnum",
    ADD COLUMN level              "EntitlementLevelEnum" NOT NULL DEFAULT 'FEATURE',
    ADD COLUMN level_type_id      UUID REFERENCES resource_type (id),
    ADD COLUMN resource_id        UUID REFERENCES resource (id) ON DELETE RESTRICT,
    ADD COLUMN condition          JSONB,
    ADD COLUMN condition_hash     TEXT                   NOT NULL DEFAULT '',
    ADD COLUMN valid_from         TIMESTAMPTZ,
    ADD COLUMN valid_until        TIMESTAMPTZ,
    ADD COLUMN reason             TEXT,
    ADD COLUMN created_by         UUID,
    ADD COLUMN created_by_kind    "ActorTypeEnum",
    ADD COLUMN revoked_at         TIMESTAMPTZ,
    ADD COLUMN revoked_by         UUID,
    ADD COLUMN policy_override    JSONB,
    ADD COLUMN v1_resolution      BOOLEAN                NOT NULL DEFAULT FALSE;

-- A config boolean is a boolean feature; a config number, text, select or json is a value.
UPDATE feature
SET kind             = CASE
                           WHEN feature_type = 'METERED' THEN 'LIMIT'
                           WHEN feature_type = 'BOOLEAN' OR config_value_type = 'BOOLEAN' THEN 'BOOLEAN'
                           ELSE 'VALUE' END::"FeatureKindEnum",
    value_type       = CASE
                           WHEN feature_type <> 'CONFIG' OR config_value_type = 'BOOLEAN' THEN NULL
                           WHEN config_value_type IN ('NUMBER', 'SELECT') THEN config_value_type::text
                           WHEN config_value_type IN ('MAP', 'JSON') THEN 'JSON'
                           ELSE 'TEXT' END::"FeatureValueTypeEnum",
    select_options   = CASE WHEN config_value_type = 'SELECT' THEN COALESCE(to_jsonb(config_options), '[]') END,
    limit_counted_by = CASE WHEN feature_type = 'METERED' THEN 'EVENTS' END::"FeatureLimitCountedByEnum";

-- Add-on rows become Add (a multi-instance add-on's, as v1 read `max_instances_per_subscription`)
-- or Raise to; unordered values (text, select, json) only take Set to, a config boolean is ordered.
CREATE OR REPLACE FUNCTION pg_temp.legacy_effect(entity_type "EntitlementEntityTypeEnum",
                                                 multi_instance BOOLEAN,
                                                 value JSONB) RETURNS "EntitlementEffectEnum"
    LANGUAGE sql IMMUTABLE AS
$$
SELECT CASE
           WHEN entity_type <> 'ADD_ON' THEN 'SET'
           WHEN value ->> 'type' = 'config'
               AND COALESCE(value -> 'value' ->> 'kind', '') NOT IN ('number', 'boolean') THEN 'SET'
           WHEN multi_instance THEN 'ADD'
           ELSE 'RAISE_TO' END::"EntitlementEffectEnum"
$$;

-- Every converted row resolves as v1 did until edited (`v1_resolution`, ADR 0011 §7): add-ons
-- between the plan's rows and the plan version's, not counted per instance, product scoped.
UPDATE entitlement e
SET lineage_id         = e.id,
    lineage_created_at = e.created_at,
    lineage_anchor     = e.created_at,
    effect             = pg_temp.legacy_effect(e.entity_type,
                                               NOT EXISTS (SELECT 1
                                                           FROM add_on a
                                                           WHERE a.id = e.entity_id
                                                             AND a.max_instances_per_subscription <= 1),
                                               e.value),
    v1_resolution      = TRUE;

-- Every whole-number term a policy reads is one and a grace at most 1000%, and no limit is kept
-- per group, which v2 cannot hold: else the conversion stops (preflight checks 1 and 9).
DO
$$
    DECLARE
        bad RECORD;
    BEGIN
        SELECT e.id INTO bad
        FROM entitlement e
        WHERE e.value ->> 'type' = 'metered'
          AND (jsonb_typeof(COALESCE(e.value -> 'thresholds', 'null')) NOT IN ('array', 'null')
            OR EXISTS (SELECT 1
                       FROM jsonb_array_elements_text(CASE jsonb_typeof(e.value -> 'thresholds')
                                                          WHEN 'array' THEN e.value -> 'thresholds'
                                                          ELSE '[]' END) t
                       WHERE t !~ '^[0-9]{1,9}$')
            OR e.value ->> 'warning_threshold_pct' !~ '^[0-9]{1,9}$'
            OR e.value -> 'overage_behavior' ->> 'grace_period_pct' !~ '^[0-9]{1,9}$'
            OR e.value -> 'reset_period' ->> 'interval' !~ '^[0-9]{1,9}$'
            OR CASE
                   WHEN e.value -> 'overage_behavior' ->> 'type' IS DISTINCT FROM 'allow'
                       AND e.value -> 'overage_behavior' ->> 'grace_period_pct' ~ '^[0-9]{1,9}$'
                       THEN (e.value -> 'overage_behavior' ->> 'grace_period_pct')::int > 1000
                   ELSE false END)
        LIMIT 1;
        IF FOUND THEN
            RAISE EXCEPTION 'entitlement % has a threshold, grace or interval that is not a whole number, or a grace over 1000 percent: fix its value, then migrate', bad.id;
        END IF;
        SELECT e.id INTO bad
        FROM entitlement e
                 JOIN feature f ON f.id = e.feature_id AND f.status = 'ACTIVE'
        WHERE e.value ->> 'type' = 'metered'
          AND e.value ->> 'limit' IS NOT NULL
          AND e.value ->> 'group_by' IS NOT NULL
        LIMIT 1;
        IF FOUND THEN
            RAISE EXCEPTION 'entitlement % limits usage per group (group_by), which v2 cannot keep: remove its group_by or delete it, then migrate', bad.id;
        END IF;
    END
$$;

-- A metered value's limit terms as a feature policy; its window keeps its unit and interval.
-- What v2 refuses and v1 never acted on goes: thresholds outside 1-100 or on a sliding window
-- (v1 sent no alert there), and an interval of 0 is 1.
CREATE OR REPLACE FUNCTION pg_temp.legacy_policy(value JSONB) RETURNS JSONB
    LANGUAGE sql IMMUTABLE AS
$$
WITH r AS (SELECT value -> 'reset_period' AS p)
SELECT jsonb_strip_nulls(jsonb_build_object(
        'resets', CASE p ->> 'type'
                      WHEN 'billing_cycle' THEN 'BILLING_CYCLE'
                      WHEN 'calendar' THEN 'CALENDAR'
                      WHEN 'fixed_window' THEN 'FIXED'
                      WHEN 'sliding_window' THEN 'SLIDING'
                      ELSE 'NEVER' END,
        'period', CASE
                      WHEN p ->> 'type' IN ('calendar', 'fixed_window', 'sliding_window')
                          THEN jsonb_build_object('unit', COALESCE(p ->> 'unit', 'day'), 'interval',
                                                  GREATEST(COALESCE((p ->> 'interval')::int, 1), 1)) END,
        'at_limit', CASE WHEN value -> 'overage_behavior' ->> 'type' = 'allow' THEN 'ALLOW_AND_BILL' ELSE 'DENY' END,
        'grace_pct', CASE
                         WHEN value -> 'overage_behavior' ->> 'type' = 'allow' THEN 0
                         ELSE COALESCE((value -> 'overage_behavior' ->> 'grace_period_pct')::int, 0) END,
        'thresholds', CASE
                          WHEN p ->> 'type' = 'sliding_window' THEN '[]'::jsonb
                          ELSE (SELECT COALESCE(jsonb_agg(t ORDER BY t), '[]')
                                FROM (SELECT t
                                      FROM (SELECT t::int AS t
                                            FROM jsonb_array_elements_text(CASE jsonb_typeof(value -> 'thresholds')
                                                                               WHEN 'array' THEN value -> 'thresholds'
                                                                               ELSE '[]' END) t
                                            UNION
                                            SELECT (value ->> 'warning_threshold_pct')::int
                                            WHERE value ->> 'warning_threshold_pct' IS NOT NULL) u
                                      WHERE t BETWEEN 1 AND 100
                                      ORDER BY 1
                                      LIMIT 10) ts) END))
FROM r
$$;

-- Each limit takes the most common policy among its rows, limited rows first (an unlimited row's
-- terms act on nothing); a limit without rows gets the default.
UPDATE feature f
SET policy = v.policy
FROM (SELECT DISTINCT ON (feature_id) feature_id, policy
      FROM (SELECT e.feature_id,
                   pg_temp.legacy_policy(e.value)                              AS policy,
                   count(*) FILTER (WHERE e.value ->> 'limit' IS NOT NULL)      AS limited,
                   count(*)                                                     AS n,
                   bool_or(e.entity_type = 'FEATURE')                           AS is_default,
                   min(e.created_at)                                            AS first_at
            FROM entitlement e
            WHERE e.value ->> 'type' = 'metered'
            GROUP BY 1, 2) votes
      ORDER BY feature_id, limited DESC, n DESC, is_default DESC, first_at) v
WHERE f.id = v.feature_id;
UPDATE feature
SET policy = '{"resets": "BILLING_CYCLE", "at_limit": "DENY", "grace_pct": 0, "thresholds": []}'
WHERE kind = 'LIMIT'
  AND policy IS NULL;

-- A limited row whose policy differs keeps it as an override: v1 took the terms of the row
-- deciding the value, an add-on's included.
UPDATE entitlement e
SET policy_override = pg_temp.legacy_policy(e.value)
FROM feature f
WHERE f.id = e.feature_id
  AND e.value ->> 'type' = 'metered'
  AND e.value ->> 'limit' IS NOT NULL
  AND (e.effect = 'SET' OR e.entity_type = 'ADD_ON')
  AND pg_temp.legacy_policy(e.value) <> f.policy;

ALTER TABLE feature
    ALTER COLUMN kind SET NOT NULL;

ALTER TABLE entitlement
    ALTER COLUMN lineage_id SET NOT NULL,
    ALTER COLUMN lineage_created_at SET NOT NULL,
    ALTER COLUMN lineage_anchor SET NOT NULL,
    ALTER COLUMN effect SET NOT NULL,
    DROP CONSTRAINT entitlement_feature_id_entity_id_entity_type_key,
    ADD CONSTRAINT entitlement_level_type_check CHECK ((level = 'TYPE') = (level_type_id IS NOT NULL)),
    ADD CONSTRAINT entitlement_policy_override_check CHECK (policy_override IS NULL OR effect = 'SET' OR v1_resolution),
    ADD CONSTRAINT entitlement_condition_hash_check CHECK ((condition IS NULL) = (condition_hash = '')),
    ADD CONSTRAINT entitlement_validity_check CHECK (valid_from IS NULL OR valid_until IS NULL OR valid_from < valid_until);

CREATE UNIQUE INDEX entitlement_open_lineage_key ON entitlement (lineage_id) WHERE revoked_at IS NULL;
-- Open rows of one key may not overlap in validity: checked by the writers under a key lock.
CREATE INDEX entitlement_open_key_idx ON entitlement (feature_id, entity_type, entity_id) WHERE revoked_at IS NULL;
CREATE INDEX entitlement_lineage_idx ON entitlement (lineage_id, created_at);
CREATE INDEX entitlement_valid_from_idx ON entitlement (valid_from) WHERE valid_from IS NOT NULL AND revoked_at IS NULL;
CREATE INDEX entitlement_valid_until_idx ON entitlement (valid_until) WHERE valid_until IS NOT NULL AND revoked_at IS NULL;
CREATE INDEX entitlement_resource_idx ON entitlement (resource_id) WHERE resource_id IS NOT NULL;

CREATE TABLE entitlement_schedule_cursor
(
    id            BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    checked_until TIMESTAMPTZ NOT NULL
);
INSERT INTO entitlement_schedule_cursor (checked_until)
VALUES (now());

-- App-counted limits (§3.8). `path`: '' for the customer, else '<type code>=<key value>'.
CREATE TABLE entitlement_app_count
(
    tenant_id      UUID        NOT NULL,
    customer_id    UUID        NOT NULL,
    feature_id     UUID        NOT NULL REFERENCES feature (id) ON DELETE CASCADE,
    path           TEXT        NOT NULL,
    resource_id    UUID REFERENCES resource (id) ON DELETE SET NULL,
    count          NUMERIC     NOT NULL DEFAULT 0,
    last_set_value NUMERIC,
    last_set_at    TIMESTAMPTZ,
    last_set_key   TEXT,
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, customer_id, feature_id, path)
);

CREATE TABLE entitlement_app_count_op
(
    tenant_id       UUID             NOT NULL,
    customer_id     UUID             NOT NULL,
    feature_id      UUID             NOT NULL REFERENCES feature (id) ON DELETE CASCADE,
    idempotency_key TEXT             NOT NULL,
    path            TEXT             NOT NULL,
    op              "AppCountOpEnum" NOT NULL,
    amount          NUMERIC          NOT NULL,
    at              TIMESTAMPTZ      NOT NULL,
    result_count    NUMERIC          NOT NULL,
    request_hash    TEXT             NOT NULL,
    created_at      TIMESTAMPTZ      NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, customer_id, feature_id, idempotency_key)
);
CREATE INDEX entitlement_app_count_op_path_idx ON entitlement_app_count_op (tenant_id, customer_id, feature_id, path, at);
CREATE INDEX entitlement_app_count_op_created_idx ON entitlement_app_count_op (created_at);

-- A trial running now keeps resolving its own plan's entitlements, as v1 did, until it ends; a
-- trial started later resolves its trial plan's (§3.9).
ALTER TABLE subscription_trial
    ADD COLUMN v1_entitlements BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE subscription_trial t
SET v1_entitlements = TRUE
FROM subscription s
WHERE s.id = t.subscription_id
  AND s.status = 'TRIAL_ACTIVE';

-- Last, so tenant, portal_token and customer are locked only from here to the commit (each waited
-- for up to lock_timeout). feature and entitlement stay locked from their ALTERs to the commit,
-- through the backfill, the NOT NULL scans and the index builds above (ADR 0011 §7).
ALTER TABLE tenant
    ADD COLUMN max_resources_per_customer_type  INT NOT NULL DEFAULT 10000,
    ADD COLUMN entitlement_op_retention_days    INT NOT NULL DEFAULT 7,
    ADD COLUMN entitlement_op_log_complete_from TIMESTAMPTZ;

ALTER TABLE portal_token
    ADD COLUMN client_claims JSONB;

ALTER TABLE resource_type
    ADD CONSTRAINT resource_type_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenant (id) ON DELETE CASCADE;
ALTER TABLE resource_type_key
    ADD CONSTRAINT resource_type_key_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenant (id) ON DELETE CASCADE;
ALTER TABLE resource
    ADD CONSTRAINT resource_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenant (id) ON DELETE CASCADE;
ALTER TABLE entitlement_app_count
    ADD CONSTRAINT entitlement_app_count_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenant (id) ON DELETE CASCADE;
ALTER TABLE entitlement_app_count_op
    ADD CONSTRAINT entitlement_app_count_op_tenant_id_fkey FOREIGN KEY (tenant_id) REFERENCES tenant (id) ON DELETE CASCADE;
ALTER TABLE resource
    ADD CONSTRAINT resource_customer_id_fkey FOREIGN KEY (customer_id) REFERENCES customer (id) ON DELETE CASCADE;
ALTER TABLE entitlement_app_count
    ADD CONSTRAINT entitlement_app_count_customer_id_fkey FOREIGN KEY (customer_id) REFERENCES customer (id) ON DELETE CASCADE;
ALTER TABLE entitlement_app_count_op
    ADD CONSTRAINT entitlement_app_count_op_customer_id_fkey FOREIGN KEY (customer_id) REFERENCES customer (id) ON DELETE CASCADE;

-- ══ entitlements_v2_billing ══
-- Entitlements v2, phase 4 (ADR 0011 §3.5, §3.6): subscriptions, quotes and checkouts for one
-- resource, plans sold for a type, metrics attributed to one, and where a fee row a late change
-- wrote bills its metric from. Leftover usage filters become resources; a subscription's claim on
-- usage is read from its start and ending facts. A lock not granted soon fails the migration, to
-- be rerun, rather than deadlock.
LOCK TABLE subscription IN SHARE ROW EXCLUSIVE MODE;

-- The columns may exist already: the release billing from facts adds them bare before writing the
-- changes left pending, which reads them (meteroid-app `migrations`).
ALTER TABLE subscription
    ADD COLUMN IF NOT EXISTS resource_id UUID,
    ADD CONSTRAINT subscription_resource_fkey FOREIGN KEY (customer_id, resource_id)
        REFERENCES resource (customer_id, id) ON DELETE RESTRICT;
CREATE INDEX subscription_resource_idx ON subscription (resource_id) WHERE resource_id IS NOT NULL;

ALTER TABLE quote
    ADD COLUMN IF NOT EXISTS resource_id UUID,
    ADD CONSTRAINT quote_resource_fkey FOREIGN KEY (customer_id, resource_id)
        REFERENCES resource (customer_id, id) ON DELETE RESTRICT;
CREATE INDEX quote_resource_idx ON quote (resource_id) WHERE resource_id IS NOT NULL;

ALTER TABLE checkout_session
    ADD COLUMN IF NOT EXISTS resource_id UUID,
    ADD CONSTRAINT checkout_session_resource_fkey FOREIGN KEY (customer_id, resource_id)
        REFERENCES resource (customer_id, id) ON DELETE RESTRICT;

ALTER TABLE plan
    ADD COLUMN IF NOT EXISTS sold_for_resource_type_id UUID,
    ADD CONSTRAINT plan_sold_for_resource_type_id_fkey FOREIGN KEY (sold_for_resource_type_id)
        REFERENCES resource_type (id);

-- NULL property: the first of the type's keys present on the event, canonical first.
ALTER TABLE billable_metric
    ADD COLUMN IF NOT EXISTS attributed_to_type_id UUID,
    ADD COLUMN IF NOT EXISTS attribution_property  TEXT,
    ADD CONSTRAINT billable_metric_attributed_to_type_id_fkey FOREIGN KEY (attributed_to_type_id)
        REFERENCES resource_type (id),
    ADD CONSTRAINT billable_metric_attribution_check
        CHECK (attribution_property IS NULL OR attributed_to_type_id IS NOT NULL);

-- Leftover usage filters become resources: one type per property, keyed by the property as
-- events carry it, one resource per value, and the metrics their subscriptions price attributed
-- to the type. Its code is a slug of the property (paths and attributes are spelled with it): a
-- property spelled as its slug keeps it, the others take the first free `<slug>_<n>`, so no two
-- of a tenant's codes are equal, ignoring case (preflight check 7).
CREATE TEMP TABLE usage_filter_type ON COMMIT DROP AS
WITH RECURSIVE slug AS (SELECT p.tenant_id,
                               p.property,
                               k.resource_type_id,
                               left(CASE
                                        WHEN p.s = '' THEN 'resource'
                                        WHEN p.s ~ '^[a-z]' THEN p.s
                                        ELSE 'r_' || p.s END, 60) AS base
                        FROM (SELECT DISTINCT tenant_id,
                                              usage_filter_property AS property,
                                              btrim(regexp_replace(lower(usage_filter_property), '[^a-z0-9_]+', '_', 'g'),
                                                    '_')        AS s
                              FROM subscription
                              WHERE usage_filter_property IS NOT NULL) p
                                 LEFT JOIN resource_type_key k ON k.tenant_id = p.tenant_id AND k.key = p.property),
               ranked AS (SELECT tenant_id,
                                 property,
                                 base,
                                 row_number() OVER (PARTITION BY tenant_id ORDER BY property = base DESC, base, property) AS n
                          FROM slug
                          WHERE resource_type_id IS NULL),
               coded (tenant_id, n, property, code, taken) AS (
                   SELECT r.tenant_id, r.n, r.property, x.code, t.taken || x.code
                   FROM ranked r
                            CROSS JOIN LATERAL (SELECT ARRAY(SELECT lower(rt.code)
                                                             FROM resource_type rt
                                                             WHERE rt.tenant_id = r.tenant_id) AS taken) t
                            CROSS JOIN LATERAL (SELECT g.code
                                                FROM (SELECT i,
                                                             CASE
                                                                 WHEN i = 1 THEN r.base
                                                                 ELSE left(r.base, 63 - length(i::text)) || '_' || i END AS code
                                                      FROM generate_series(1, cardinality(t.taken) + 1) i) g
                                                WHERE NOT (g.code = ANY (t.taken))
                                                ORDER BY g.i
                                                LIMIT 1) x
                   WHERE r.n = 1
                   UNION ALL
                   SELECT r.tenant_id, r.n, r.property, x.code, c.taken || x.code
                   FROM coded c
                            JOIN ranked r ON r.tenant_id = c.tenant_id AND r.n = c.n + 1
                            CROSS JOIN LATERAL (SELECT g.code
                                                FROM (SELECT i,
                                                             CASE
                                                                 WHEN i = 1 THEN r.base
                                                                 ELSE left(r.base, 63 - length(i::text)) || '_' || i END AS code
                                                      FROM generate_series(1, cardinality(c.taken) + 1) i) g
                                                WHERE NOT (g.code = ANY (c.taken))
                                                ORDER BY g.i
                                                LIMIT 1) x)
SELECT s.tenant_id,
       s.property,
       COALESCE(s.resource_type_id, gen_random_uuid()) AS resource_type_id,
       s.resource_type_id IS NULL                      AS created,
       c.code
FROM slug s
         LEFT JOIN coded c ON c.tenant_id = s.tenant_id AND c.property = s.property;

INSERT INTO resource_type (id, tenant_id, code, name, plural_name)
SELECT resource_type_id,
       tenant_id,
       code,
       COALESCE(NULLIF(btrim(left(property, 128)), ''), code),
       COALESCE(NULLIF(btrim(left(property, 128)), ''), code)
FROM usage_filter_type
WHERE created;

INSERT INTO resource_type_key (tenant_id, resource_type_id, key, position)
SELECT u.tenant_id, u.resource_type_id, u.property, 0
FROM usage_filter_type u
WHERE u.created;

CREATE TEMP TABLE usage_filter_conversion ON COMMIT DROP AS
SELECT s.id AS subscription_id, s.tenant_id, s.customer_id, k.resource_type_id, s.usage_filter_value AS key_value
FROM subscription s
         JOIN resource_type_key k ON k.tenant_id = s.tenant_id AND k.key = s.usage_filter_property
WHERE s.usage_filter_value IS NOT NULL;

INSERT INTO resource (id, tenant_id, customer_id, resource_type_id, key_value)
SELECT gen_random_uuid(), tenant_id, customer_id, resource_type_id, key_value
FROM (SELECT DISTINCT tenant_id, customer_id, resource_type_id, key_value FROM usage_filter_conversion) c
ON CONFLICT (tenant_id, customer_id, resource_type_id, key_value) DO NOTHING;

-- The same subscriptions under another name, not a change an API reader is told of: as a
-- backfill, it keeps their `updated_at` and activity.
ALTER TABLE subscription DISABLE TRIGGER trg_subscription_touch;
UPDATE subscription s
SET resource_id = r.id
FROM usage_filter_conversion c
         JOIN resource r ON r.tenant_id = c.tenant_id AND r.customer_id = c.customer_id
    AND r.resource_type_id = c.resource_type_id AND r.key_value = c.key_value
WHERE s.id = c.subscription_id;
ALTER TABLE subscription ENABLE TRIGGER trg_subscription_touch;

-- The metrics converted subscriptions price, by a component or an add-on, with their filter's type.
-- A row's structure is its charge's (its plan component's, its add-on's), else its stored fee's,
-- as billing reads it; its plan component's metric and the rate card its price names count too.
CREATE TEMP TABLE usage_filter_metric ON COMMIT DROP AS
WITH fee_row AS (SELECT sc.subscription_id,
                        sc.price_id,
                        COALESCE(pc.fee_structure, sc.legacy_fee) AS shape,
                        pc.billable_metric_id
                 FROM subscription_component sc
                          LEFT JOIN price_component pc ON pc.id = sc.price_component_id
                 UNION ALL
                 SELECT sa.subscription_id,
                        sa.price_id,
                        COALESCE(a.fee_structure, sa.legacy_fee),
                        NULL::uuid
                 FROM subscription_add_on sa
                          LEFT JOIN add_on a ON a.id = sa.add_on_id)
SELECT DISTINCT bm.id AS metric_id, c.resource_type_id
FROM usage_filter_conversion c
         JOIN fee_row f ON f.subscription_id = c.subscription_id
         LEFT JOIN price p ON p.id = f.price_id
         LEFT JOIN rate_card rc ON rc.tenant_id = c.tenant_id
    AND rc.id = (p.pricing -> 'RateCard' ->> 'rate_card_id')::uuid
         JOIN billable_metric bm ON bm.tenant_id = c.tenant_id
    AND (bm.id = f.billable_metric_id
        OR bm.id = rc.metric_id
        OR f.shape::text LIKE '%' || bm.id || '%');

-- A metric filtered on several properties, a filter left without a resource, or one whose history a
-- resource can't keep (not one filter from the start date, or a start settled on a later day) fails
-- the migration below: its usage would be billed twice or by no one (preflight checks 2 to 4).
UPDATE billable_metric m
SET attributed_to_type_id = a.resource_type_id
FROM (SELECT metric_id, min(resource_type_id::text)::uuid AS resource_type_id
      FROM usage_filter_metric
      GROUP BY metric_id
      HAVING count(*) = 1) a
WHERE m.id = a.metric_id
  AND m.attributed_to_type_id IS NULL;

DO
$$
    DECLARE
        r RECORD;
    BEGIN
        FOR r IN SELECT metric_id, count(*) AS properties
                 FROM usage_filter_metric
                 GROUP BY metric_id
                 HAVING count(*) > 1
            LOOP
                RAISE EXCEPTION 'usage filters: metric % is filtered on % properties; one '
                    'resource type per metric: convert its subscriptions by hand, then rerun',
                    r.metric_id, r.properties;
            END LOOP;
        FOR r IN SELECT id, usage_filter_property
                 FROM subscription
                 WHERE usage_filter_value IS NOT NULL
                   AND resource_id IS NULL
            LOOP
                RAISE EXCEPTION 'usage filters: subscription % keeps its filter on % without a resource '
                    '(no type keyed by that property): convert it by hand, then rerun',
                    r.id, r.usage_filter_property;
            END LOOP;
        FOR r IN SELECT s.id
                 FROM subscription s
                 WHERE s.status <> 'ABORTED'
                   AND (s.usage_filter_value IS NOT NULL
                     OR EXISTS (SELECT 1 FROM subscription_usage_filter f
                                WHERE f.subscription_id = s.id AND f.property IS NOT NULL))
                   AND NOT (s.usage_filter_value IS NOT NULL
                     AND (SELECT count(*) FROM subscription_usage_filter f WHERE f.subscription_id = s.id) = 1
                     AND EXISTS (SELECT 1 FROM subscription_usage_filter f
                                 WHERE f.subscription_id = s.id
                                   AND f.property = s.usage_filter_property
                                   AND f.value = s.usage_filter_value
                                   AND f.effective_from = s.start_date::timestamp
                                   AND f.effective_until IS NULL)
                     AND COALESCE((SELECT st.at FROM subscription_start_settled st WHERE st.subscription_id = s.id),
                                  s.activated_at,
                                  CASE WHEN s.activation_condition = 'ON_START' THEN s.start_date::timestamp END,
                                  now()::timestamp)::date <= s.start_date)
                 ORDER BY s.id
            LOOP
                RAISE EXCEPTION 'usage filters: subscription % has a filter history other than one filter '
                    'from its start date, or started billing on a later day: a resource claims its usage '
                    'from its settled start, so convert it by hand, then rerun', r.id;
            END LOOP;
    END
$$;

-- Every metric a converted subscription bills is attributed to its resource's type, read as billing
-- reads it (`RowFees`): its charge's structure when the price in force today fits it, else its
-- stored fee; and the rate card that price names. Left out, its usage would be billed by no one.
DO
$$
    DECLARE
        r RECORD;
    BEGIN
        FOR r IN WITH fee_row AS (SELECT c.subscription_id,
                                         c.tenant_id,
                                         c.resource_type_id,
                                         sc.price_id,
                                         pc.fee_structure AS charge,
                                         sc.legacy_fee
                                  FROM usage_filter_conversion c
                                           JOIN subscription_component sc ON sc.subscription_id = c.subscription_id
                                           LEFT JOIN price_component pc ON pc.id = sc.price_component_id
                                      AND EXISTS (SELECT 1
                                                  FROM plan_version pv
                                                  WHERE pv.id = pc.plan_version_id
                                                    AND pv.tenant_id = c.tenant_id)
                                  UNION ALL
                                  SELECT c.subscription_id,
                                         c.tenant_id,
                                         c.resource_type_id,
                                         sa.price_id,
                                         a.fee_structure,
                                         sa.legacy_fee
                                  FROM usage_filter_conversion c
                                           JOIN subscription_add_on sa ON sa.subscription_id = c.subscription_id
                                           LEFT JOIN add_on a ON a.id = sa.add_on_id AND a.tenant_id = c.tenant_id),
                      -- The lineage member in force today (R-097): the latest successor in force, else the root.
                      priced AS (SELECT f.*, pr.pricing
                                 FROM fee_row f
                                          LEFT JOIN LATERAL (SELECT p.pricing
                                                             FROM price p
                                                             WHERE p.tenant_id = f.tenant_id
                                                               AND (p.id = f.price_id OR p.supersedes = f.price_id)
                                                               AND (p.effective_from IS NULL
                                                                 OR p.effective_from <= (now() AT TIME ZONE 'UTC')::date)
                                                             ORDER BY p.id = f.price_id, p.effective_from DESC,
                                                                      p.created_at DESC, p.id DESC
                                                             LIMIT 1) pr ON TRUE),
                      billed AS (SELECT subscription_id,
                                        tenant_id,
                                        resource_type_id,
                                        CASE
                                            WHEN charge IS NOT NULL AND pricing ->> 'type' = charge ->> 'type'
                                                THEN charge ->> 'metric_id'
                                            ELSE COALESCE(legacy_fee -> 'Usage' ->> 'metric_id',
                                                          legacy_fee -> 'Capacity' ->> 'metric_id') END AS metric_id
                                 FROM priced
                                 UNION
                                 SELECT p.subscription_id, p.tenant_id, p.resource_type_id, rc.metric_id::text
                                 FROM priced p
                                          JOIN rate_card rc ON rc.tenant_id = p.tenant_id
                                     AND rc.id::text = p.pricing -> 'RateCard' ->> 'rate_card_id')
                 SELECT DISTINCT b.subscription_id, m.id AS metric_id, m.code
                 FROM billed b
                          JOIN billable_metric m ON m.tenant_id = b.tenant_id AND m.id::text = b.metric_id
                 WHERE m.attributed_to_type_id IS DISTINCT FROM b.resource_type_id
                 ORDER BY b.subscription_id, m.id
            LOOP
                RAISE EXCEPTION 'usage filters: subscription % bills metric % (%), which is not attributed to '
                    'the type of its resource (its charges do not name it, or it is attributed to another '
                    'type): its usage would be billed by no one, so convert it by hand, then rerun',
                    r.subscription_id, r.code, r.metric_id;
            END LOOP;
    END
$$;

-- A previous-release pod, still up during the rollout, writing a filter then fails instead of
-- billing it customer-wide. The conversion above left no filter without a resource.
ALTER TABLE subscription
    ADD CONSTRAINT subscription_usage_filter_needs_resource
        CHECK (usage_filter_value IS NULL OR resource_id IS NOT NULL) NOT VALID;
ALTER TABLE subscription
    VALIDATE CONSTRAINT subscription_usage_filter_needs_resource;

-- From when a row a late change wrote bills its metric, past what another subscription of the
-- customer invoiced; its dates and fees stay the change's.
ALTER TABLE subscription_component ADD COLUMN IF NOT EXISTS usage_from TIMESTAMPTZ;
ALTER TABLE subscription_add_on ADD COLUMN IF NOT EXISTS usage_from TIMESTAMPTZ;

-- A draft whose usage changed hands since its lines were computed: refreshed before a hand edit.
-- Beside the invoice, which is at diesel's 64-column limit.
CREATE TABLE invoice_claims_moved
(
    invoice_id UUID PRIMARY KEY REFERENCES invoice (id) ON DELETE CASCADE,
    tenant_id  UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    moved_at   TIMESTAMP NOT NULL
);
CREATE INDEX invoice_claims_moved_tenant_idx ON invoice_claims_moved (tenant_id);

-- Bookkeeping, changing nothing a reader sees: a row's `usage_from` (where a late change's row
-- bills from, its dates and fee unchanged). A subscription's `resource_id` is a change.
CREATE OR REPLACE TRIGGER trg_subscription_component_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_component
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity('usage_from');
CREATE OR REPLACE TRIGGER trg_subscription_add_on_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_add_on
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity('usage_from');

-- The customers of converted subscriptions: their attribution now reads resources.
INSERT INTO credit_recompute_mark (tenant_id, customer_id)
SELECT DISTINCT tenant_id, customer_id
FROM usage_filter_conversion
ON CONFLICT (tenant_id, customer_id) DO UPDATE SET marked_at = clock_timestamp();

-- ══ entitlement_feature_owner ══
-- A feature's default is for that feature. Revoked rows are exempt so that pre-existing
-- mismatched rows can still be revoked; migrations/preflight/entitlements_v2.sql (check 11) lists them.
SET LOCAL lock_timeout = '5s';

-- v1 applied a default naming another feature to its own feature whenever the feature it named
-- was in scope: with both of one product, the one named active and no other default of its own
-- feature, it is that feature's default. The others stop the migration (preflight check 11).
UPDATE entitlement e
SET entity_id = e.feature_id
WHERE e.entity_type = 'FEATURE'
  AND e.entity_id <> e.feature_id
  AND e.revoked_at IS NULL
  AND EXISTS (SELECT 1
              FROM feature a
                       JOIN feature b ON b.id = e.feature_id AND b.tenant_id = e.tenant_id
              WHERE a.id = e.entity_id
                AND a.tenant_id = e.tenant_id
                AND a.status = 'ACTIVE'
                AND a.product_id IS NOT DISTINCT FROM b.product_id)
  AND NOT EXISTS (SELECT 1
                  FROM entitlement o
                  WHERE o.entity_type = 'FEATURE'
                    AND o.feature_id = e.feature_id
                    AND o.revoked_at IS NULL
                    AND o.id <> e.id);

ALTER TABLE entitlement
    ADD CONSTRAINT entitlement_feature_owner_check
        CHECK (entity_type <> 'FEATURE' OR entity_id = feature_id OR revoked_at IS NOT NULL) NOT VALID;
ALTER TABLE entitlement
    VALIDATE CONSTRAINT entitlement_feature_owner_check;
