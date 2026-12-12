SET LOCAL lock_timeout = '5s';

-- true: the metric's usage is an amount of money in the subscription's currency, in whole units,
-- or in cents when its conversion factor is 100.
ALTER TABLE billable_metric ADD COLUMN IF NOT EXISTS counts_money BOOLEAN NOT NULL DEFAULT FALSE;

-- Metrics a percentage or a price from events already bills, and those whose unit the
-- dashboards read as money (named as a currency, or cents scaled by 100).
UPDATE billable_metric m
SET counts_money = TRUE
WHERE EXISTS (SELECT 1
              FROM price p
              WHERE p.pricing ->> 'type' = 'Usage'
                AND (p.pricing ? 'Percentage' OR p.pricing ? 'Dynamic')
                AND (EXISTS (SELECT 1 FROM product pr
                             WHERE pr.id = p.product_id
                               AND pr.fee_structure ->> 'metric_id' = m.id::text)
                    OR EXISTS (SELECT 1 FROM plan_component_price pcp
                                   JOIN price_component pc ON pc.id = pcp.plan_component_id
                               WHERE pcp.price_id = p.id
                                 AND pc.fee_structure ->> 'metric_id' = m.id::text)
                    OR EXISTS (SELECT 1 FROM add_on_price ap
                                   JOIN add_on a ON a.id = ap.add_on_id
                               WHERE ap.price_id = p.id
                                 AND a.fee_structure ->> 'metric_id' = m.id::text)))
   OR m.aggregation_type::text NOT IN ('COUNT', 'COUNT_DISTINCT') AND (
   (COALESCE(m.unit_conversion_factor, 1) = 100
    AND LOWER(TRIM(COALESCE(m.unit_plural, m.unit_singular, ''))) IN ('cent', 'cents')
    AND LOWER(TRIM(COALESCE(m.unit_singular, m.unit_plural))) IN ('cent', 'cents'))
   OR (COALESCE(m.unit_conversion_factor, 1) = 1
    AND (LOWER(TRIM(COALESCE(m.unit_plural, m.unit_singular, ''))) IN
         ('€', '$', '£', 'euro', 'euros', 'dollar', 'dollars', 'pound', 'pounds')
        OR UPPER(TRIM(COALESCE(m.unit_plural, m.unit_singular, ''))) IN
           (SELECT DISTINCT UPPER(p.currency) FROM price p WHERE p.tenant_id = m.tenant_id))));
