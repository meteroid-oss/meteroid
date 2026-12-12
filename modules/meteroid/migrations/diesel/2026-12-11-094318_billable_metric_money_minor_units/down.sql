-- Minor units are factor 100 only in a currency of two decimals; a metric billed in any other
-- cannot go back without changing its bills. Metrics `up` turned into quantities stay quantities.
DO
$$
    BEGIN
        IF EXISTS (SELECT 1
                   FROM billable_metric m
                            JOIN product pr ON pr.fee_structure ->> 'metric_id' = m.id::text
                            JOIN price p ON p.product_id = pr.id
                   WHERE m.money_in_minor_units
                     AND UPPER(p.currency) IN
                         ('BIF', 'BYR', 'CLP', 'DJF', 'GNF', 'ISK', 'JPY', 'KMF', 'KRW', 'PYG', 'ROL',
                          'RWF', 'UGX', 'VND', 'VUV', 'XAF', 'XAG', 'XAU', 'XBA', 'XBB', 'XBC', 'XBD',
                          'XDR', 'XOF', 'XPD', 'XPF', 'XPT', 'XTS', 'BHD', 'JOD', 'KWD', 'LYD', 'OMR',
                          'TND', 'CLF', 'UYW')) THEN
            RAISE EXCEPTION 'a metric in minor units is priced in a currency without two decimals';
        END IF;
    END
$$;

UPDATE billable_metric
SET unit_conversion_factor   = 100,
    unit_conversion_rounding = 'NONE'
WHERE money_in_minor_units;

ALTER TABLE billable_metric DROP COLUMN IF EXISTS money_in_minor_units;
