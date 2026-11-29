-- Read-only preflight for entitlements v2 (ADR 0011): the migration 2026-11-29-191723_entitlements_v2
-- (its parts entitlements_v2, entitlements_v2_billing and entitlement_feature_owner), then the
-- rollout. Run it with psql against production (a replica is fine: SELECTs only) right BEFORE
-- deploying, and again right AFTER for checks 6 and 15. It needs the facts release (2.3.0 or later: `subscription_start_settled`); on an
-- older install upgrade to 2.3.x first. Columns a schema may lack are read through to_jsonb, so it
-- runs on the schema before the deploy and on the one after.
--
-- The first statement says where the database stands. The second lists, per check and tenant, the
-- rows found (count, up to 20 ids, up to 5 details). Verdicts:
--   BLOCKS        the migration raises on these rows. The startup runs these checks itself before any
--                 migration of the release and refuses, nothing changed, until they are fixed.
--   BLOCKS LATER  passes today, raises if the deploy runs after the date in the detail.
--   CHANGES       migrates, but behaves differently from deploy on: check with the tenant.
--   REVIEW        migrates; worth a look (data the API would refuse, sandbox-only facts the ADR assumes).
--   CLEANUP       migrates; rows the API's checks would never have let in.
--   AFTER DEPLOY  only rows after the deploy: what the rollout window may have mis-billed.
-- No BLOCKS row means the migrations will not stop on data.
--
--  1 BLOCKS   (entitlements_v2) A metered entitlement value whose threshold, warning threshold, grace or reset
--             interval is not a whole number (0 to 999999999), whose `thresholds` is not a list, or
--             whose grace is over 1000%. Fix: correct the value JSON (the detail shows the terms) or
--             delete the row. Thresholds outside 1-100 or on a sliding window are dropped, not refused.
--  2 BLOCKS   (entitlements_v2_billing) A metric priced by subscriptions filtered on several properties: one resource
--             type per metric. Fix: move those subscriptions to one property, or end the ones on the
--             other property and recreate them as resource subscriptions after the deploy. The id is
--             the metric's. Charges are read as the migration reads them: a component's or add-on's
--             structure (from charge_owns_shape on), else the row's stored fee.
--  3 BLOCKS   (entitlements_v2_billing) A usage filter value without a property. Fix: set the property or clear the value.
--  4 BLOCKS   (entitlements_v2_billing) A subscription (not aborted) whose filter history is not one open filter from
--             its start date, or whose billing started on a later day than its start date (a start
--             settled on the start date itself converts). Fix: by hand, per the detail: end it and
--             recreate it for a resource after the deploy, or clear its filter.
--  5 BLOCKS LATER  As 4, for a filtered subscription not activated yet whose start date is ahead: the
--             migration raises if it runs after that date and the subscription is still not active.
--  6 REVIEW   Every subscription the migration converts to a resource. ADR §1.2 fact 1 holds that
--             only development and sandbox tenants have any: a PRODUCTION row contradicts it, ask the
--             merchant before deploying. After the deploy, a row marked "not converted" was written
--             with a filter by a previous-release pod during the rollout: convert it by hand.
--  7 REVIEW   A usage filter property a resource type code cannot spell (anything but lowercase
--             letters, digits and `_`, or starting with a digit or `_`, or clashing): the code the
--             migration gives it, the first free `<slug>_<n>`. The type's key stays the property.
--  8 (retired) A trial running at the deploy keeps resolving its own plan's entitlements until it
--             ends (`subscription_trial.v1_entitlements`); later trials resolve their trial plan's.
--  9 BLOCKS   (entitlements_v2) A limited metered entitlement of an active feature with `group_by`: v2 has no
--             limit per group and would apply it to the customer as a whole. Fix before the deploy:
--             remove its `group_by` (one limit for the customer) or delete the row; after the deploy,
--             limit per resource instead (a resource type keyed by the property).
-- 10 (retired) A limited row's own terms now stay on it as an override, an add-on's included.
-- 11 BLOCKS   (entitlement_feature_owner) An open feature default (entity FEATURE) naming another feature than its own
--             that the migration cannot make its own feature's default (the feature named archived or
--             of another product, or its own feature has another default): validating
--             `entitlement_feature_owner_check` would fail on it (FOLLOWUPS item 8). Fix: delete the
--             row before the deploy (every row is open before it; the constraint lets revoked ones by).
-- 12 CLEANUP  An open entitlement row whose owner is missing or another tenant's, or whose feature is
--             another tenant's (FOLLOWUPS item 8). Delete it before the deploy, or revoke it after.
-- 13 REVIEW   A quote draft or template naming a feature to create (no feature id): the editor of this
--             release drops those entitlements when it loads it. Tell its author, or create the feature.
-- 14 REVIEW   A converted resource whose key value the API refuses (empty, surrounding spaces, control
--             characters, over 255 bytes): it migrates, but cannot be recreated as is, and live limits
--             cannot group its usage (EE).
-- 15 AFTER DEPLOY  An invoice finalized within an hour of the billing migration for a customer with a
--             subscription for a resource created by the new release: a previous-release pod, still up,
--             bills such a subscription customer-wide and does not exclude its usage from the
--             customer's other subscriptions. Compare it with a fresh preview; credit the difference.
--             `run_on` is in the database's time zone and `finalized_at` in UTC: off UTC, shift it.
-- 16 CHANGES  (entitlements_v2) Where converted rows, which otherwise resolve as v1 did until edited
--             (`entitlement.v1_resolution`), give another answer. The detail names the case: a config
--             boolean several add-ons set (v1: the newest row; now any on row), a disabled add-on row
--             with a limit merged with another, add-on rows with different thresholds (v1 merged them),
--             a config value a customer's subscriptions give differently (v1: the first one's; now the
--             best; the id is the customer's), a converted usage-filter subscription's limit (counted
--             over the customer's usage). Fix: confirm with the tenant; a Set to row keeps a value.
-- 17 BLOCKS   (entitlements_v2_billing) A metric a converted subscription bills (its charge's structure when the price
--             in force today fits it, else its stored fee, as billing reads them) that the charges of
--             no subscription filtered on its property name: the migration would not attribute it to
--             the subscription's type, its usage billed by no one, and raises. Rate cards are new in
--             this deploy (their metric is their charge's). Fix: correct the row's charge or price, or
--             end the subscription and recreate it for a resource after the deploy.
-- 18 REVIEW   A component or add-on row of a live subscription, priced (`price_id`), whose price no
--             longer resolves as billing reads it: the price is missing or not in force today, the
--             charge has no structure, or the price in force (or a later one) is of another type
--             than the charge's structure. The subscription stays readable, the row shown with its
--             stored fee, but billing it fails (`UnpricedFee`). The id is the subscription's. Fix:
--             link the row to a price of its charge that fits, or end the row.

SELECT (SELECT max(version) FROM __diesel_schema_migrations)                                 AS latest_migration,
       EXISTS (SELECT 1 FROM __diesel_schema_migrations WHERE version = '20261116171538')    AS facts_release_applied,
       EXISTS (SELECT 1 FROM __diesel_schema_migrations WHERE version = '20261129191723')    AS entitlements_v2_applied,
       -- Dropped by entitlements_v2 by this name: missing before it, the migration fails.
       EXISTS (SELECT 1
               FROM pg_constraint
               WHERE conrelid = 'entitlement'::regclass
                 AND conname = 'entitlement_feature_id_entity_id_entity_type_key')           AS old_unique_constraint_present;

-- The checks. The startup (meteroid-app's migrations.rs) runs this statement, from this line on, for its
-- BLOCKS checks only: keep `check_no` a constant per branch of `checks`, so the others are planned away.
WITH RECURSIVE applied AS (SELECT EXISTS (SELECT 1 FROM __diesel_schema_migrations WHERE version = '20261129191723') AS billing,
                        (SELECT run_on FROM __diesel_schema_migrations WHERE version = '20261129191723') AS billing_run_on),
     -- entitlements_v2's DO block, verbatim.
     c1 AS (SELECT 1 AS check_no,
                   e.tenant_id,
                   e.id,
                   jsonb_strip_nulls(jsonb_build_object(
                           'thresholds', e.value -> 'thresholds',
                           'warning_threshold_pct', e.value -> 'warning_threshold_pct',
                           'grace_period_pct', e.value -> 'overage_behavior' -> 'grace_period_pct',
                           'interval', e.value -> 'reset_period' -> 'interval'))::text AS detail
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
                       ELSE false END)),
     -- entitlements_v2_billing's usage_filter_conversion: every filtered subscription, whatever its status.
     conv AS (SELECT s.id                    AS subscription_id,
                     s.tenant_id,
                     s.customer_id,
                     s.usage_filter_property AS property,
                     s.usage_filter_value    AS key_value,
                     s.status::text          AS status,
                     to_jsonb(s) ->> 'resource_id' AS resource_id
              FROM subscription s
              WHERE s.usage_filter_value IS NOT NULL
                AND s.usage_filter_property IS NOT NULL),
     c3 AS (SELECT 3 AS check_no, s.tenant_id, s.id, format('value %L, no property', s.usage_filter_value) AS detail
            FROM subscription s
            WHERE s.usage_filter_value IS NOT NULL
              AND s.usage_filter_property IS NULL),
     -- entitlements_v2_billing's third loop, its condition split into its terms; the start is compared by day.
     history AS (SELECT s.tenant_id,
                        s.id,
                        s.status::text                                                       AS status,
                        s.usage_filter_value IS NOT NULL                                     AS has_filter,
                        (SELECT count(*) FROM subscription_usage_filter f WHERE f.subscription_id = s.id) AS versions,
                        EXISTS (SELECT 1
                                FROM subscription_usage_filter f
                                WHERE f.subscription_id = s.id
                                  AND f.property = s.usage_filter_property
                                  AND f.value = s.usage_filter_value
                                  AND f.effective_from = s.start_date::timestamp
                                  AND f.effective_until IS NULL)                             AS from_start,
                        COALESCE((SELECT st.at FROM subscription_start_settled st WHERE st.subscription_id = s.id),
                                 s.activated_at,
                                 CASE WHEN s.activation_condition::text = 'ON_START' THEN s.start_date::timestamp END,
                                 now()::timestamp)                                           AS started,
                        (SELECT st.at FROM subscription_start_settled st WHERE st.subscription_id = s.id) IS NULL
                            AND s.activated_at IS NULL
                            AND s.activation_condition::text <> 'ON_START'                   AS not_started,
                        s.start_date::timestamp                                              AS start_at
                 FROM subscription s
                 WHERE s.status::text <> 'ABORTED'
                   AND (s.usage_filter_value IS NOT NULL
                     OR EXISTS (SELECT 1
                                FROM subscription_usage_filter f
                                WHERE f.subscription_id = s.id
                                  AND f.property IS NOT NULL))),
     c4 AS (SELECT 4 AS check_no,
                   tenant_id,
                   id,
                   concat_ws('; ',
                             status,
                             CASE WHEN NOT has_filter THEN 'its filter was removed' END,
                             CASE WHEN versions <> 1 THEN format('%s filter versions', versions) END,
                             CASE WHEN has_filter AND NOT from_start THEN 'its filter is not one open version from its start date' END,
                             CASE WHEN started::date > start_at::date AND NOT not_started
                                      THEN format('billing started %s, after its start date %s', started, start_at) END,
                             CASE WHEN started::date > start_at::date AND not_started
                                      THEN format('not activated, start date %s passed', start_at) END) AS detail
            FROM history
            WHERE NOT (has_filter AND versions = 1 AND from_start AND started::date <= start_at::date)),
     c5 AS (SELECT 5 AS check_no, tenant_id, id, format('%s; not activated: raises if migrated after %s', status, start_at) AS detail
            FROM history
            WHERE has_filter
              AND versions = 1
              AND from_start
              AND not_started
              AND started::date <= start_at::date),
     c6 AS (SELECT 6 AS check_no,
                   c.tenant_id,
                   c.subscription_id                                                   AS id,
                   format('%s=%s, %s%s', c.property, c.key_value, c.status,
                          CASE WHEN a.billing AND c.resource_id IS NULL THEN ', NOT CONVERTED: convert by hand' ELSE '' END) AS detail
            FROM conv c
                     CROSS JOIN applied a),
     -- entitlements_v2_billing's usage_filter_type, for a tenant without types (none exist before the deploy).
     slug AS (SELECT p.tenant_id,
                     p.property,
                     left(CASE
                              WHEN p.s = '' THEN 'resource'
                              WHEN p.s ~ '^[a-z]' THEN p.s
                              ELSE 'r_' || p.s END, 60) AS base
              FROM (SELECT DISTINCT tenant_id,
                                    usage_filter_property AS property,
                                    btrim(regexp_replace(lower(usage_filter_property), '[^a-z0-9_]+', '_', 'g'),
                                          '_')        AS s
                    FROM subscription
                    WHERE usage_filter_property IS NOT NULL) p),
     ranked AS (SELECT tenant_id,
                       property,
                       base,
                       row_number() OVER (PARTITION BY tenant_id ORDER BY property = base DESC, base, property) AS n
                FROM slug),
     coded (tenant_id, n, property, code, taken) AS (
         SELECT r.tenant_id, r.n, r.property, r.base, ARRAY [r.base]
         FROM ranked r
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
                                      LIMIT 1) x),
     c7 AS (SELECT 7 AS check_no,
                   tenant_id,
                   NULL::uuid                                                          AS id,
                   format('property %L: type code %s, key %L', property, code, property) AS detail
            FROM coded
            WHERE code <> property),
     -- entitlements_v2's second check, verbatim.
     c9 AS (SELECT 9 AS check_no,
                   e.tenant_id,
                   e.id,
                   format('%s %s, group_by %s', e.entity_type, e.entity_id, e.value ->> 'group_by') AS detail
            FROM entitlement e
                     JOIN feature f ON f.id = e.feature_id AND f.status::text = 'ACTIVE'
            WHERE e.value ->> 'type' = 'metered'
              AND e.value ->> 'limit' IS NOT NULL
              AND e.value ->> 'group_by' IS NOT NULL),
     -- FOLLOWUPS item 8, open rows only: the constraint lets revoked ones through.
     c11 AS (SELECT 11 AS check_no,
                    e.tenant_id,
                    e.id,
                    format('default of feature %s naming feature %s', e.feature_id, e.entity_id) AS detail
             FROM entitlement e
             WHERE e.entity_type::text = 'FEATURE'
               AND e.entity_id <> e.feature_id
               AND (to_jsonb(e) ->> 'revoked_at') IS NULL
               -- Not the rows entitlement_feature_owner makes their own feature's default.
               AND NOT (EXISTS (SELECT 1
                                FROM feature a
                                         JOIN feature b ON b.id = e.feature_id AND b.tenant_id = e.tenant_id
                                WHERE a.id = e.entity_id
                                  AND a.tenant_id = e.tenant_id
                                  AND a.status::text = 'ACTIVE'
                                  AND a.product_id IS NOT DISTINCT FROM b.product_id)
                 AND NOT EXISTS (SELECT 1
                                 FROM entitlement o
                                 WHERE o.entity_type::text = 'FEATURE'
                                   AND o.feature_id = e.feature_id
                                   AND (to_jsonb(o) ->> 'revoked_at') IS NULL
                                   AND o.id <> e.id))),
     c12 AS (SELECT 12 AS check_no,
                    e.tenant_id,
                    e.id,
                    concat_ws('; ',
                              e.entity_type::text || ' ' || e.entity_id,
                              CASE WHEN COALESCE(f.tenant_id, c.tenant_id, p.tenant_id, pv.tenant_id, a.tenant_id,
                                                 s.tenant_id, q.tenant_id) IS DISTINCT FROM e.tenant_id
                                       THEN 'owner missing or another tenant''s' END,
                              CASE WHEN ff.tenant_id IS DISTINCT FROM e.tenant_id
                                       THEN 'feature missing or another tenant''s' END) AS detail
             FROM entitlement e
                      LEFT JOIN feature ff ON ff.id = e.feature_id
                      LEFT JOIN feature f ON e.entity_type::text = 'FEATURE' AND f.id = e.entity_id
                      LEFT JOIN customer c ON e.entity_type::text = 'CUSTOMER' AND c.id = e.entity_id
                      LEFT JOIN plan p ON e.entity_type::text = 'PLAN' AND p.id = e.entity_id
                      LEFT JOIN plan_version pv ON e.entity_type::text = 'PLAN_VERSION' AND pv.id = e.entity_id
                      LEFT JOIN add_on a ON e.entity_type::text = 'ADD_ON' AND a.id = e.entity_id
                      LEFT JOIN subscription s ON e.entity_type::text = 'SUBSCRIPTION' AND s.id = e.entity_id
                      LEFT JOIN quote q ON e.entity_type::text = 'QUOTE' AND q.id = e.entity_id
             WHERE (to_jsonb(e) ->> 'revoked_at') IS NULL
               AND (COALESCE(f.tenant_id, c.tenant_id, p.tenant_id, pv.tenant_id, a.tenant_id, s.tenant_id,
                             q.tenant_id) IS DISTINCT FROM e.tenant_id
                 OR ff.tenant_id IS DISTINCT FROM e.tenant_id)),
     c13 AS (SELECT 13 AS check_no,
                    d.tenant_id,
                    d.id,
                    format('quote draft%s: %s', COALESCE(' of quote ' || d.quote_id, ''),
                           jsonb_path_query_array(d.payload,
                                                  '$.pendingEntitlements[*] ? (exists(@.featureName) && !(exists(@.featureId))).featureName')) AS detail
             FROM quote_draft d
             WHERE jsonb_path_exists(d.payload,
                                     '$.pendingEntitlements[*] ? (exists(@.featureName) && !(exists(@.featureId)))')
             UNION ALL
             SELECT 13,
                    t.tenant_id,
                    t.id,
                    format('quote template %L: %s', t.name,
                           jsonb_path_query_array(t.payload,
                                                  '$.pendingEntitlements[*] ? (exists(@.featureName) && !(exists(@.featureId))).featureName'))
             FROM quote_template t
             WHERE t.archived_at IS NULL
               AND jsonb_path_exists(t.payload,
                                     '$.pendingEntitlements[*] ? (exists(@.featureName) && !(exists(@.featureId)))')),
     c14 AS (SELECT 14 AS check_no,
                    tenant_id,
                    subscription_id AS id,
                    format('%s=%L: %s', property, left(key_value, 64),
                           concat_ws(', ',
                                     CASE WHEN key_value !~ '\S' THEN 'blank' END,
                                     CASE WHEN key_value ~ '^\s|\s$' THEN 'surrounding spaces' END,
                                     CASE WHEN key_value ~ '[\x01-\x1f\x7f-\x9f]' THEN 'control characters' END,
                                     CASE WHEN octet_length(key_value) > 255 THEN 'over 255 bytes' END)) AS detail
             FROM conv
             WHERE key_value !~ '\S'
                OR key_value ~ '^\s|\s$'
                OR key_value ~ '[\x01-\x1f\x7f-\x9f]'
                OR octet_length(key_value) > 255),
     c15 AS (SELECT 15 AS check_no,
                    i.tenant_id,
                    i.id,
                    format('invoice %s finalized %s, %s after the migration', i.invoice_number, i.finalized_at,
                           i.finalized_at - a.billing_run_on) AS detail
             FROM invoice i
                      CROSS JOIN applied a
             WHERE a.billing
               AND i.finalized_at >= a.billing_run_on
               AND i.finalized_at < a.billing_run_on + interval '1 hour'
               AND EXISTS (SELECT 1
                           FROM subscription s
                           WHERE s.tenant_id = i.tenant_id
                             AND s.customer_id = i.customer_id
                             AND s.usage_filter_value IS NULL
                             AND (to_jsonb(s) ->> 'resource_id') IS NOT NULL)),
     -- The add-ons in force on each live subscription (`in_force_sql`).
     live_sub AS (SELECT s.tenant_id,
                         s.id                                                                  AS subscription_id,
                         s.customer_id,
                         s.plan_version_id,
                         pv.plan_id,
                         LEAST(current_date, COALESCE(s.current_period_end - 1, current_date)) AS read_day
                  FROM subscription s
                           JOIN plan_version pv ON pv.id = s.plan_version_id
                  WHERE s.status::text IN ('ACTIVE', 'TRIAL_ACTIVE')),
     live_add_on AS (SELECT DISTINCT l.tenant_id, l.subscription_id, sa.add_on_id
                     FROM live_sub l
                              JOIN subscription_add_on sa ON sa.subscription_id = l.subscription_id
                     WHERE sa.effective_from <= l.read_day
                       AND (sa.effective_to IS NULL OR sa.effective_to > l.read_day)),
     -- What each live subscription's rows can be attached to, one row per owner: joined on equality.
     live_owner AS (SELECT tenant_id, subscription_id, 'PLAN_VERSION' AS entity_type, plan_version_id AS entity_id
                    FROM live_sub
                    UNION ALL
                    SELECT tenant_id, subscription_id, 'PLAN', plan_id FROM live_sub
                    UNION ALL
                    SELECT tenant_id, subscription_id, 'SUBSCRIPTION', subscription_id FROM live_sub
                    UNION ALL
                    SELECT tenant_id, subscription_id, 'CUSTOMER', customer_id FROM live_sub
                    UNION ALL
                    SELECT tenant_id, subscription_id, 'ADD_ON', add_on_id FROM live_add_on),
     -- Each live subscription's open rows. A plan version's, the subscription's or the customer's
     -- row hides the add-ons' of its feature in v1 as now.
     sub_rows AS (SELECT w.tenant_id,
                         w.subscription_id,
                         w.entity_type,
                         o.feature_id,
                         o.id,
                         o.created_at,
                         o.value,
                         bool_or(w.entity_type IN ('PLAN_VERSION', 'SUBSCRIPTION', 'CUSTOMER'))
                         OVER (PARTITION BY w.subscription_id, o.feature_id) AS hidden
                  FROM live_owner w
                           JOIN entitlement o ON o.tenant_id = w.tenant_id
                      AND o.entity_id = w.entity_id
                      AND o.entity_type::text = w.entity_type
                  WHERE (to_jsonb(o) ->> 'revoked_at') IS NULL),
     add_on_rows AS (SELECT r.tenant_id,
                            r.subscription_id,
                            f.id                            AS feature_id,
                            f.code,
                            f.feature_type::text            AS feature_type,
                            f.config_value_type::text       AS value_type,
                            r.id,
                            r.created_at,
                            r.value
                     FROM sub_rows r
                              JOIN feature f ON f.id = r.feature_id AND f.status::text = 'ACTIVE'
                     WHERE r.entity_type = 'ADD_ON'
                       AND NOT r.hidden),
     -- v1's add-on rows of one subscription and feature, as v1 merged them and as they fold now.
     add_on_merge AS (SELECT tenant_id,
                             subscription_id,
                             code,
                             feature_type,
                             value_type,
                             count(*)                                                      AS n,
                             bool_or(value -> 'value' ->> 'value' = 'true')                AS any_on,
                             (array_agg(value -> 'value' ->> 'value' = 'true'
                                        ORDER BY created_at DESC, id DESC))[1]             AS newest_on,
                             bool_or(value ->> 'enabled' = 'false' AND value ->> 'limit' IS NOT NULL) AS off_with_limit,
                             count(DISTINCT COALESCE(value -> 'thresholds', '[]'::jsonb))  AS threshold_sets
                      FROM add_on_rows
                      GROUP BY tenant_id, subscription_id, feature_id, code, feature_type, value_type),
     -- Each live subscription's v1 config value: its highest tier's row, an add-on's newest.
     config_of_sub AS (SELECT DISTINCT ON (l.subscription_id, f.id) l.tenant_id,
                                                                    l.customer_id,
                                                                    l.subscription_id,
                                                                    f.id          AS feature_id,
                                                                    f.code,
                                                                    e.value -> 'value' AS config
                       FROM live_sub l
                                JOIN live_owner w ON w.subscription_id = l.subscription_id
                           AND w.entity_type <> 'CUSTOMER'
                                JOIN entitlement e ON e.tenant_id = w.tenant_id
                           AND e.entity_id = w.entity_id
                           AND (to_jsonb(e) ->> 'revoked_at') IS NULL
                                JOIN feature f ON f.id = e.feature_id
                           AND f.status::text = 'ACTIVE'
                           AND f.feature_type::text = 'CONFIG'
                           AND COALESCE(f.config_value_type::text, '') <> 'BOOLEAN'
                       ORDER BY l.subscription_id, f.id,
                                array_position(ARRAY ['SUBSCRIPTION', 'PLAN_VERSION', 'ADD_ON', 'PLAN'],
                                               e.entity_type::text),
                                e.created_at DESC, e.id DESC),
     -- A config value several subscriptions of a customer give differently: v1 kept the first one's,
     -- from deploy the best (numbers by `number_higher_is_better`, else the oldest subscription's).
     config_across AS (SELECT c.tenant_id, c.customer_id, c.code
                       FROM config_of_sub c
                       WHERE NOT EXISTS (SELECT 1
                                         FROM entitlement o
                                         WHERE o.entity_type::text = 'CUSTOMER'
                                           AND o.entity_id = c.customer_id
                                           AND o.feature_id = c.feature_id
                                           AND (to_jsonb(o) ->> 'revoked_at') IS NULL)
                       GROUP BY c.tenant_id, c.customer_id, c.code
                       HAVING count(*) > 1
                          AND count(DISTINCT c.config) > 1),
     c16 AS (SELECT 16 AS check_no,
                    tenant_id,
                    subscription_id                                                          AS id,
                    format('feature %s: off before (its newest add-on row), on after', code) AS detail
             FROM add_on_merge
             WHERE feature_type = 'CONFIG'
               AND value_type = 'BOOLEAN'
               AND any_on
               AND NOT COALESCE(newest_on, false)
             UNION ALL
             SELECT 16,
                    tenant_id,
                    subscription_id,
                    format('feature %s: a disabled add-on row with a limit, merged by v1, adds nothing now', code)
             FROM add_on_merge
             WHERE feature_type = 'METERED'
               AND n > 1
               AND off_with_limit
             UNION ALL
             SELECT 16,
                    tenant_id,
                    subscription_id,
                    format('feature %s: add-on rows with different thresholds, which v1 merged, alert at the deciding row''s', code)
             FROM add_on_merge
             WHERE feature_type = 'METERED'
               AND threshold_sets > 1
             UNION ALL
             SELECT 16,
                    tenant_id,
                    customer_id,
                    format('feature %s: its subscriptions give different values; v1 took the first one''s, now the best', code)
             FROM config_across
             UNION ALL
             SELECT DISTINCT 16,
                             c.tenant_id,
                             c.subscription_id,
                             format('feature %s: counted over the customer''s usage, v1 counted %s=%s only', f.code,
                                    c.property, c.key_value)
             FROM conv c
                      JOIN live_owner w ON w.subscription_id = c.subscription_id
                      JOIN entitlement e ON e.tenant_id = c.tenant_id
                 AND e.entity_id = w.entity_id
                 AND (to_jsonb(e) ->> 'revoked_at') IS NULL
                      JOIN feature f ON f.id = e.feature_id
                 AND f.status::text = 'ACTIVE'
                 AND f.feature_type::text = 'METERED'),
     -- entitlements_v2_billing's last DO block, before the deploy: the metric each row of a converted subscription
     -- bills (`RowFees`), and the metrics its charges name for the conversion (`usage_filter_metric`,
     -- a charge holding its product's structure from charge_owns_shape).
     conv_fee AS (SELECT c.tenant_id,
                         c.subscription_id,
                         c.property,
                         'component ' || sc.name AS row_name,
                         sc.price_id,
                         sc.legacy_fee,
                         pc.billable_metric_id,
                         CASE
                             WHEN to_jsonb(pc) ? 'fee_structure' THEN NULLIF(to_jsonb(pc) -> 'fee_structure', 'null')
                             WHEN EXISTS (SELECT 1 FROM plan_component_price l WHERE l.plan_component_id = pc.id)
                                 THEN to_jsonb(pp) -> 'fee_structure' END AS charge
                  FROM conv c
                           JOIN subscription_component sc ON sc.subscription_id = c.subscription_id
                           LEFT JOIN price_component pc ON pc.id = sc.price_component_id
                           LEFT JOIN product pp ON pp.id = pc.product_id
                  UNION ALL
                  SELECT c.tenant_id,
                         c.subscription_id,
                         c.property,
                         'add-on ' || sa.name,
                         sa.price_id,
                         sa.legacy_fee,
                         NULL::uuid,
                         CASE
                             WHEN to_jsonb(a) ? 'fee_structure' THEN NULLIF(to_jsonb(a) -> 'fee_structure', 'null')
                             ELSE to_jsonb(ap) -> 'fee_structure' END
                  FROM conv c
                           JOIN subscription_add_on sa ON sa.subscription_id = c.subscription_id
                           LEFT JOIN add_on a ON a.id = sa.add_on_id
                           LEFT JOIN product ap ON ap.id = a.product_id),
     conv_billed AS (SELECT f.tenant_id,
                            f.subscription_id,
                            f.property,
                            f.row_name,
                            CASE
                                WHEN f.charge IS NOT NULL AND pr.pricing ->> 'type' = f.charge ->> 'type'
                                    THEN f.charge ->> 'metric_id'
                                ELSE COALESCE(f.legacy_fee -> 'Usage' ->> 'metric_id',
                                              f.legacy_fee -> 'Capacity' ->> 'metric_id') END AS metric_id
                     FROM conv_fee f
                              LEFT JOIN LATERAL (SELECT p.pricing
                                                 FROM price p
                                                 WHERE p.tenant_id = f.tenant_id
                                                   AND (p.id = f.price_id OR p.supersedes = f.price_id)
                                                   AND (p.effective_from IS NULL
                                                     OR p.effective_from <= (now() AT TIME ZONE 'UTC')::date)
                                                 ORDER BY p.id = f.price_id, p.effective_from DESC, p.created_at DESC,
                                                          p.id DESC
                                                 LIMIT 1) pr ON TRUE),
     conv_named AS (SELECT DISTINCT f.tenant_id, bm.id AS metric_id, f.property
                    FROM conv_fee f
                             JOIN billable_metric bm ON bm.tenant_id = f.tenant_id
                        AND (bm.id = f.billable_metric_id
                            OR COALESCE(f.charge, f.legacy_fee)::text LIKE '%' || bm.id || '%')),
     -- entitlements_v2_billing's first loop: a metric its `usage_filter_metric` names on several properties. Rate
     -- cards are new in this deploy, so none names a metric yet.
     c2 AS (SELECT 2 AS check_no,
                   n.tenant_id,
                   n.metric_id                                                                    AS id,
                   format('metric %s filtered on: %s', bm.code, string_agg(n.property, ', ' ORDER BY n.property)) AS detail
            FROM conv_named n
                     JOIN billable_metric bm ON bm.id = n.metric_id
            GROUP BY n.tenant_id, n.metric_id, bm.code
            HAVING count(*) > 1),
     c17 AS (SELECT DISTINCT 17 AS check_no,
                             b.tenant_id,
                             b.subscription_id AS id,
                             format('%s bills metric %s; its charges name it for: %s', b.row_name, bm.code,
                                    COALESCE((SELECT string_agg(n.property, ', ' ORDER BY n.property)
                                              FROM conv_named n
                                              WHERE n.tenant_id = b.tenant_id
                                                AND n.metric_id = bm.id), 'no filtered subscription')) AS detail
             FROM conv_billed b
                      JOIN billable_metric bm ON bm.tenant_id = b.tenant_id AND bm.id::text = b.metric_id
             WHERE NOT EXISTS (SELECT 1
                               FROM conv_named n
                               WHERE n.tenant_id = b.tenant_id
                                 AND n.metric_id = bm.id
                                 AND n.property = b.property)),
     -- The rows billing prices (`fee_rows`): a charge's structure as charge_owns_shape
     -- gives it, else the stored fee's; the lineage member in force today, as check 17 reads it.
     priced_row AS (SELECT s.tenant_id,
                           s.id                     AS subscription_id,
                           'component ' || sc.name  AS row_name,
                           sc.id                    AS row_id,
                           sc.price_id,
                           COALESCE(CASE
                                        WHEN to_jsonb(pc) ? 'fee_structure'
                                            THEN NULLIF(to_jsonb(pc) -> 'fee_structure', 'null')
                                        WHEN EXISTS (SELECT 1 FROM plan_component_price l WHERE l.plan_component_id = pc.id)
                                            THEN to_jsonb(pp) -> 'fee_structure' END ->> 'type',
                                    (SELECT CASE k WHEN 'Recurring' THEN 'ExtraRecurring' ELSE k END
                                     FROM jsonb_object_keys(CASE jsonb_typeof(sc.legacy_fee)
                                                                WHEN 'object' THEN sc.legacy_fee
                                                                ELSE '{}' END) k
                                     LIMIT 1)) AS structure_type
                    FROM subscription s
                             JOIN subscription_component sc ON sc.subscription_id = s.id
                             LEFT JOIN price_component pc ON pc.id = sc.price_component_id
                             LEFT JOIN product pp ON pp.id = pc.product_id
                    WHERE s.status::text IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE', 'TRIAL_EXPIRED')
                      AND sc.price_id IS NOT NULL
                      AND (sc.effective_to IS NULL OR sc.effective_to > (now() AT TIME ZONE 'UTC')::date)
                    UNION ALL
                    SELECT s.tenant_id,
                           s.id,
                           'add-on ' || sa.name,
                           sa.id,
                           sa.price_id,
                           COALESCE(CASE
                                        WHEN to_jsonb(a) ? 'fee_structure'
                                            THEN NULLIF(to_jsonb(a) -> 'fee_structure', 'null')
                                        ELSE to_jsonb(ap) -> 'fee_structure' END ->> 'type',
                                    (SELECT CASE k WHEN 'Recurring' THEN 'ExtraRecurring' ELSE k END
                                     FROM jsonb_object_keys(CASE jsonb_typeof(sa.legacy_fee)
                                                                WHEN 'object' THEN sa.legacy_fee
                                                                ELSE '{}' END) k
                                     LIMIT 1))
                    FROM subscription s
                             JOIN subscription_add_on sa ON sa.subscription_id = s.id
                             LEFT JOIN add_on a ON a.id = sa.add_on_id AND a.tenant_id = s.tenant_id
                             LEFT JOIN product ap ON ap.id = a.product_id
                    WHERE s.status::text IN ('PENDING_ACTIVATION', 'TRIAL_ACTIVE', 'ACTIVE', 'TRIAL_EXPIRED')
                      AND sa.price_id IS NOT NULL
                      AND (sa.effective_to IS NULL OR sa.effective_to > (now() AT TIME ZONE 'UTC')::date)),
     priced_now AS (SELECT r.*,
                           EXISTS (SELECT 1 FROM price p WHERE p.id = r.price_id AND p.tenant_id = r.tenant_id) AS found,
                           cur.pricing_type,
                           (SELECT string_agg(DISTINCT p.pricing ->> 'type', ', ')
                            FROM price p
                            WHERE p.tenant_id = r.tenant_id
                              AND p.supersedes = r.price_id
                              AND p.effective_from > (now() AT TIME ZONE 'UTC')::date
                              AND p.pricing ->> 'type' IS DISTINCT FROM r.structure_type)     AS later_misfit
                    FROM priced_row r
                             LEFT JOIN LATERAL (SELECT p.pricing ->> 'type' AS pricing_type
                                                FROM price p
                                                WHERE p.tenant_id = r.tenant_id
                                                  AND (p.id = r.price_id OR p.supersedes = r.price_id)
                                                  AND (p.effective_from IS NULL
                                                    OR p.effective_from <= (now() AT TIME ZONE 'UTC')::date)
                                                ORDER BY p.id = r.price_id, p.effective_from DESC, p.created_at DESC,
                                                         p.id DESC
                                                LIMIT 1) cur ON TRUE),
     c18 AS (SELECT 18 AS check_no,
                    tenant_id,
                    subscription_id AS id,
                    format('%s (%s): %s', row_name, row_id,
                           CASE
                               WHEN NOT found THEN format('price %s is missing', price_id)
                               WHEN structure_type IS NULL THEN 'its charge has no structure'
                               WHEN pricing_type IS NULL THEN format('price %s is not in force today', price_id)
                               WHEN pricing_type <> structure_type
                                   THEN format('a %s price for a %s charge', pricing_type, structure_type)
                               ELSE format('a later %s price for a %s charge', later_misfit, structure_type)
                               END) AS detail
             FROM priced_now
             WHERE NOT found
                OR structure_type IS NULL
                OR pricing_type IS NULL
                OR pricing_type <> structure_type
                OR later_misfit IS NOT NULL),
     checks AS (SELECT * FROM c1
                UNION ALL SELECT * FROM c2
                UNION ALL SELECT * FROM c3
                UNION ALL SELECT * FROM c4
                UNION ALL SELECT * FROM c5
                UNION ALL SELECT * FROM c6
                UNION ALL SELECT * FROM c7
                UNION ALL SELECT * FROM c9
                UNION ALL SELECT * FROM c11
                UNION ALL SELECT * FROM c12
                UNION ALL SELECT * FROM c13
                UNION ALL SELECT * FROM c14
                UNION ALL SELECT * FROM c15
                UNION ALL SELECT * FROM c16
                UNION ALL SELECT * FROM c17
                UNION ALL SELECT * FROM c18),
     verdicts (check_no, verdict) AS (VALUES (1, 'BLOCKS'), (2, 'BLOCKS'), (3, 'BLOCKS'), (4, 'BLOCKS'),
                                             (5, 'BLOCKS LATER'), (6, 'REVIEW'), (7, 'REVIEW'),
                                             (9, 'BLOCKS'), (11, 'BLOCKS'), (12, 'CLEANUP'),
                                             (13, 'REVIEW'), (14, 'REVIEW'), (15, 'AFTER DEPLOY'), (16, 'CHANGES'),
                                             (17, 'BLOCKS'), (18, 'REVIEW'))
SELECT c.check_no,
       v.verdict,
       c.tenant_id,
       t.name                                                                AS tenant,
       t.environment::text                                                   AS environment,
       count(*)                                                              AS found,
       (array_agg(c.id ORDER BY c.id) FILTER (WHERE c.id IS NOT NULL))[1:20] AS sample_ids,
       (array_agg(COALESCE(c.detail, '') ORDER BY c.id, c.detail))[1:5]      AS sample_details
FROM checks c
         JOIN verdicts v ON v.check_no = c.check_no
         LEFT JOIN tenant t ON t.id = c.tenant_id
GROUP BY c.check_no, v.verdict, c.tenant_id, t.name, t.environment
ORDER BY c.check_no, t.environment::text = 'PRODUCTION' DESC, t.name, c.tenant_id;
