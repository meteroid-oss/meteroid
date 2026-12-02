SET LOCAL lock_timeout = '5s';

-- A customer's currency is set by its first subscription, invoice or wallet credit when not
-- given at creation (`CustomerRow::adopt_currency`).
ALTER TABLE customer ALTER COLUMN currency DROP NOT NULL;
