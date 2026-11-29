-- Reverts each section of up.sql, the last first.

-- ══ entitlement_feature_owner ══
ALTER TABLE entitlement DROP CONSTRAINT IF EXISTS entitlement_feature_owner_check;

-- ══ entitlements_v2_billing ══
-- A row a late change floored would bill [effective_from, floor) again once the floor is dropped:
-- while one of a live subscription has one, the rollback is refused.
DO
$$
    DECLARE
        r RECORD;
    BEGIN
        SELECT s.id INTO r
        FROM subscription s
        WHERE s.status NOT IN ('CANCELLED', 'COMPLETED', 'ABORTED')
          AND (EXISTS (SELECT 1 FROM subscription_component c
                       WHERE c.subscription_id = s.id AND c.usage_from IS NOT NULL)
            OR EXISTS (SELECT 1 FROM subscription_add_on a
                       WHERE a.subscription_id = s.id AND a.usage_from IS NOT NULL))
        LIMIT 1;
        IF FOUND THEN
            RAISE EXCEPTION 'subscription % bills a late change''s row from its usage floor: rolled back, '
                'it would bill that row''s usage again. End it, or roll forward', r.id;
        END IF;
    END
$$;

-- Subscriptions for a resource get a usage filter back from it (an attributed metric's property,
-- else the canonical key), so none becomes customer-wide. A row's metrics are read as the up
-- migration reads them.
CREATE TEMP TABLE resource_filter ON COMMIT DROP AS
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
SELECT DISTINCT ON (s.id) s.id AS subscription_id, s.tenant_id, s.start_date,
                          COALESCE(bm.attribution_property, k.key) AS property, r.key_value AS value
FROM subscription s
         JOIN resource r ON r.id = s.resource_id
         JOIN resource_type_key k ON k.resource_type_id = r.resource_type_id AND k.position = 0
         LEFT JOIN fee_row f ON f.subscription_id = s.id
         LEFT JOIN price p ON p.id = f.price_id
         LEFT JOIN rate_card rc ON rc.tenant_id = s.tenant_id
    AND rc.id = (p.pricing -> 'RateCard' ->> 'rate_card_id')::uuid
         LEFT JOIN billable_metric bm ON bm.tenant_id = s.tenant_id
    AND bm.attributed_to_type_id = r.resource_type_id
    AND (bm.id = f.billable_metric_id
        OR bm.id = rc.metric_id
        OR f.shape::text LIKE '%' || bm.id || '%')
WHERE s.usage_filter_property IS NULL
ORDER BY s.id, bm.attribution_property NULLS LAST;

-- As the up migration's conversion: no `updated_at` nor activity.
ALTER TABLE subscription DISABLE TRIGGER trg_subscription_touch;
UPDATE subscription s
SET usage_filter_property = f.property,
    usage_filter_value    = f.value,
    usage_filter_since    = f.start_date::timestamp
FROM resource_filter f
WHERE s.id = f.subscription_id;
ALTER TABLE subscription ENABLE TRIGGER trg_subscription_touch;

INSERT INTO subscription_usage_filter (id, tenant_id, subscription_id, property, value, effective_from)
SELECT gen_random_uuid(), tenant_id, subscription_id, property, value, start_date::timestamp
FROM resource_filter;

ALTER TABLE subscription_add_on DROP COLUMN usage_from;
ALTER TABLE subscription_component DROP COLUMN usage_from;
DROP TABLE invoice_claims_moved;

-- Their bookkeeping as before them.
CREATE OR REPLACE TRIGGER trg_subscription_add_on_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_add_on
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity();
CREATE OR REPLACE TRIGGER trg_subscription_component_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_component
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity();

ALTER TABLE billable_metric
    DROP CONSTRAINT billable_metric_attribution_check,
    DROP COLUMN attributed_to_type_id,
    DROP COLUMN attribution_property;

ALTER TABLE plan
    DROP COLUMN sold_for_resource_type_id;

ALTER TABLE checkout_session
    DROP COLUMN resource_id;

DROP INDEX quote_resource_idx;
ALTER TABLE quote
    DROP CONSTRAINT quote_resource_fkey,
    DROP COLUMN resource_id;

DROP INDEX subscription_resource_idx;
ALTER TABLE subscription
    DROP CONSTRAINT subscription_usage_filter_needs_resource,
    DROP CONSTRAINT subscription_resource_fkey,
    DROP COLUMN resource_id;

-- ══ entitlements_v2 ══
-- Rollback (ADR 0011 §7): rows the v1 model can't express are lost, and v1 rows edited under v2
-- take the feature's policy; ids held by clients keep working.
SET LOCAL lock_timeout = '10s';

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
FROM (SELECT pg_temp.sha1(uuid_send(ns) || name) AS h) s
$$;

-- EE monitors: a customer-level limit's announcements go back to the monitor of the customer's
-- anchor subscription (the earliest started active one), when it has one. First, before any lock.
CREATE TEMP TABLE monitor_rekey_back ON COMMIT DROP AS
SELECT *
FROM (SELECT pg_temp.uuid_v5(f.id, uuid_send(s.customer_id)) AS level_id,
             pg_temp.uuid_v5(f.id, uuid_send(s.id))          AS anchor_id,
             s.tenant_id,
             s.customer_id
      FROM (SELECT DISTINCT ON (customer_id) id, customer_id, tenant_id
            FROM subscription
            WHERE status IN ('ACTIVE', 'TRIAL_ACTIVE')
              AND (customer_id IN (SELECT customer_id FROM usage_monitor_state WHERE monitor_kind = 'entitlement')
                OR tenant_id IN (SELECT tenant_id FROM usage_alert_state))
            ORDER BY customer_id, start_date, id) s
               JOIN feature f ON f.tenant_id = s.tenant_id AND f.kind = 'LIMIT'
      WHERE EXISTS (SELECT 1 FROM entitlement e WHERE e.feature_id = f.id)) c
WHERE level_id IN (SELECT monitor_id FROM usage_monitor_state UNION SELECT monitor_id FROM usage_alert_state);

-- The anchor's copy the deploy left gives way to the customer level's, which is newer.
DELETE
FROM usage_alert_state o
    USING monitor_rekey_back r, usage_alert_state a
WHERE o.monitor_id = r.anchor_id
  AND a.monitor_id = r.level_id
  AND a.window_key = o.window_key
  AND a.level = o.level;

UPDATE usage_alert_state a
SET monitor_id = r.anchor_id
FROM monitor_rekey_back r
WHERE a.monitor_id = r.level_id;

WITH dropped AS (
    DELETE FROM usage_monitor_state ms
        USING monitor_rekey_back r
        WHERE ms.monitor_id = r.level_id
        RETURNING r.tenant_id, r.customer_id)
INSERT
INTO credit_recompute_mark (tenant_id, customer_id)
SELECT DISTINCT tenant_id, customer_id
FROM dropped
ON CONFLICT (tenant_id, customer_id) DO NOTHING;

DROP TABLE entitlement_app_count_op;
DROP TABLE entitlement_app_count;
DROP TABLE entitlement_schedule_cursor;


-- 1. Rows the old model can't express.
DELETE
FROM entitlement e
    USING feature f
WHERE f.id = e.feature_id
  AND (e.level <> 'FEATURE' OR e.resource_id IS NOT NULL OR e.condition IS NOT NULL
    OR e.valid_from IS NOT NULL OR e.valid_until IS NOT NULL
    OR (e.effect <> 'SET' AND e.entity_type <> 'ADD_ON')
    OR f.level_resource_type_id IS NOT NULL OR f.limit_counted_by = 'APP');

-- A limit the app counts has no metric: the previous release fails reading any of the tenant's
-- features with one left, so it goes with its rows.
DELETE
FROM feature
WHERE feature_type = 'METERED'
  AND metric_id IS NULL;

-- 2. An edited lineage's open row takes back the lineage's first id; history goes.
DELETE
FROM entitlement r
    USING entitlement o
WHERE o.revoked_at IS NULL
  AND o.id <> o.lineage_id
  AND r.lineage_id = o.lineage_id
  AND r.revoked_at IS NOT NULL;
UPDATE entitlement
SET id = lineage_id
WHERE revoked_at IS NULL
  AND id <> lineage_id;
DELETE
FROM entitlement
WHERE revoked_at IS NOT NULL;

-- 3. Rows written by v2 get their policy back into the value, config booleans their config shape;
-- converted v1 rows kept theirs.
UPDATE entitlement e
SET value = e.value || jsonb_build_object(
        'reset_period', CASE p ->> 'resets'
                            WHEN 'BILLING_CYCLE' THEN '{"type": "billing_cycle"}'::jsonb
                            WHEN 'CALENDAR' THEN jsonb_build_object('type', 'calendar') || (p -> 'period')
                            WHEN 'FIXED' THEN jsonb_build_object('type', 'fixed_window') || (p -> 'period')
                            WHEN 'SLIDING' THEN jsonb_build_object('type', 'sliding_window') || (p -> 'period')
                            ELSE '{"type": "never"}' END,
        'overage_behavior', CASE
                                WHEN p ->> 'at_limit' = 'ALLOW_AND_BILL' THEN '{"type": "allow"}'::jsonb
                                ELSE jsonb_strip_nulls(jsonb_build_object(
                                        'type', 'block',
                                        'grace_period_pct', NULLIF((p ->> 'grace_pct')::int, 0))) END,
        'thresholds', COALESCE(p -> 'thresholds', '[]'))
FROM (SELECT e2.id, COALESCE(e2.policy_override, f.policy, '{}') AS p
      FROM entitlement e2
               JOIN feature f ON f.id = e2.feature_id) pol
WHERE pol.id = e.id
  AND e.value ->> 'type' = 'metered'
  AND NOT e.value ? 'overage_behavior';

UPDATE entitlement e
SET value = jsonb_build_object('type', 'config', 'value',
                               jsonb_build_object('kind', 'boolean', 'value', COALESCE((e.value ->> 'enabled')::boolean, false)))
FROM feature f
WHERE f.id = e.feature_id
  AND f.feature_type = 'CONFIG'
  AND e.value ->> 'type' = 'boolean';


-- 4. One row per (feature, owner) again.
DROP INDEX entitlement_open_key_idx;
DROP INDEX entitlement_open_lineage_key;
DROP INDEX entitlement_lineage_idx;
DROP INDEX entitlement_valid_from_idx;
DROP INDEX entitlement_valid_until_idx;
ALTER TABLE entitlement
    ADD CONSTRAINT entitlement_feature_id_entity_id_entity_type_key UNIQUE (feature_id, entity_id, entity_type);

-- 5. The columns.
ALTER TABLE entitlement
    DROP CONSTRAINT entitlement_level_type_check,
    DROP CONSTRAINT entitlement_policy_override_check,
    DROP CONSTRAINT entitlement_condition_hash_check,
    DROP CONSTRAINT entitlement_validity_check,
    DROP COLUMN lineage_id,
    DROP COLUMN lineage_created_at,
    DROP COLUMN lineage_anchor,
    DROP COLUMN effect,
    DROP COLUMN level,
    DROP COLUMN level_type_id,
    DROP COLUMN resource_id,
    DROP COLUMN condition,
    DROP COLUMN condition_hash,
    DROP COLUMN valid_from,
    DROP COLUMN valid_until,
    DROP COLUMN reason,
    DROP COLUMN created_by,
    DROP COLUMN created_by_kind,
    DROP COLUMN revoked_at,
    DROP COLUMN revoked_by,
    DROP COLUMN policy_override,
    DROP COLUMN v1_resolution;

ALTER TABLE feature
    DROP COLUMN kind,
    DROP COLUMN value_type,
    DROP COLUMN unit,
    DROP COLUMN number_higher_is_better,
    DROP COLUMN select_options,
    DROP COLUMN select_ordered,
    DROP COLUMN limit_counted_by,
    DROP COLUMN level_resource_type_id,
    DROP COLUMN policy;

DROP TABLE resource;
DROP TABLE resource_type_key;
DROP TABLE resource_type;

ALTER TABLE tenant
    DROP COLUMN max_resources_per_customer_type,
    DROP COLUMN entitlement_op_retention_days,
    DROP COLUMN entitlement_op_log_complete_from;
ALTER TABLE portal_token
    DROP COLUMN client_claims;
ALTER TABLE subscription_trial
    DROP COLUMN v1_entitlements;

DROP TYPE "EntitlementEffectEnum";
DROP TYPE "EntitlementLevelEnum";
DROP TYPE "FeatureKindEnum";
DROP TYPE "FeatureValueTypeEnum";
DROP TYPE "FeatureLimitCountedByEnum";
DROP TYPE "AppCountOpEnum";
