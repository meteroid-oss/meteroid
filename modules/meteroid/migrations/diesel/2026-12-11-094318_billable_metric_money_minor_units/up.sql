SET LOCAL lock_timeout = '5s';

-- true: a metric of money reads amounts in the minor unit of the subscription's currency (1999 is
-- 19.99 USD, 1999 JPY, 1.999 BHD), whatever its number of decimals.
ALTER TABLE billable_metric ADD COLUMN IF NOT EXISTS money_in_minor_units BOOLEAN NOT NULL DEFAULT FALSE;

-- Money read in cents (factor 100, no rounding) bills the same in minor units while every
-- currency it is billed in has two decimals.
WITH metric_currency AS (SELECT pc.fee_structure ->> 'metric_id' AS metric_id, p.currency
                         FROM price p
                                  JOIN plan_component_price pcp ON pcp.price_id = p.id
                                  JOIN price_component pc ON pc.id = pcp.plan_component_id
                         UNION ALL
                         SELECT pr.fee_structure ->> 'metric_id', p.currency
                         FROM price p
                                  JOIN product pr ON pr.id = p.product_id
                         UNION ALL
                         SELECT a.fee_structure ->> 'metric_id', p.currency
                         FROM price p
                                  JOIN add_on_price ap ON ap.price_id = p.id
                                  JOIN add_on a ON a.id = ap.add_on_id
                         UNION ALL
                         SELECT COALESCE(sc.legacy_fee -> 'Usage' ->> 'metric_id',
                                         sc.legacy_fee -> 'Capacity' ->> 'metric_id'), s.currency
                         FROM subscription_component sc
                                  JOIN subscription s ON s.id = sc.subscription_id
                         WHERE sc.legacy_fee IS NOT NULL
                         UNION ALL
                         SELECT COALESCE(sa.legacy_fee -> 'Usage' ->> 'metric_id',
                                         sa.legacy_fee -> 'Capacity' ->> 'metric_id'), s.currency
                         FROM subscription_add_on sa
                                  JOIN subscription s ON s.id = sa.subscription_id
                         WHERE sa.legacy_fee IS NOT NULL)
UPDATE billable_metric m
SET money_in_minor_units     = TRUE,
    unit_conversion_factor   = NULL,
    unit_conversion_rounding = NULL
WHERE m.counts_money
  AND m.unit_conversion_factor = 100
  AND COALESCE(m.unit_conversion_rounding::text, 'NONE') = 'NONE'
  AND NOT EXISTS (SELECT 1
                  FROM metric_currency mc
                  WHERE mc.metric_id = m.id::text
                    AND UPPER(mc.currency) IN
                        ('BIF', 'BYR', 'CLP', 'DJF', 'GNF', 'ISK', 'JPY', 'KMF', 'KRW', 'PYG', 'ROL',
                         'RWF', 'UGX', 'VND', 'VUV', 'XAF', 'XAG', 'XAU', 'XBA', 'XBB', 'XBC', 'XBD',
                         'XDR', 'XOF', 'XPD', 'XPF', 'XPT', 'XTS', 'BHD', 'JOD', 'KWD', 'LYD', 'OMR',
                         'TND', 'CLF', 'UYW'));

-- Any other conversion keeps billing as it did, on a quantity: money takes neither factor nor rounding.
UPDATE billable_metric
SET counts_money = FALSE
WHERE counts_money
  AND NOT money_in_minor_units
  AND (COALESCE(unit_conversion_factor, 1) <> 1
    OR COALESCE(unit_conversion_rounding::text, 'NONE') <> 'NONE');

UPDATE billable_metric
SET unit_conversion_factor   = NULL,
    unit_conversion_rounding = NULL
WHERE counts_money
  AND NOT money_in_minor_units;
