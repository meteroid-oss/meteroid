SET LOCAL lock_timeout = '5s';

UPDATE customer c
SET currency = t.reporting_currency
FROM tenant t
WHERE t.id = c.tenant_id
  AND c.currency IS NULL;

ALTER TABLE customer ALTER COLUMN currency SET NOT NULL;
