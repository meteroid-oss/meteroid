SET LOCAL lock_timeout = '5s';

-- A subscription to a plan that bills nothing whose currency is not fixed (ADR-0028): it follows
-- its customer's and leaves the customer's unset.
ALTER TABLE subscription
    ADD COLUMN IF NOT EXISTS currency_provisional BOOLEAN NOT NULL DEFAULT FALSE;
