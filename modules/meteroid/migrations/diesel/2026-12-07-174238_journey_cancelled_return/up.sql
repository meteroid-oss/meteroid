SET LOCAL lock_timeout = '5s';

-- Since when a cancelled subscription returns its customer to the free sign-up plan; null: never.
ALTER TABLE product_family_journey ADD COLUMN IF NOT EXISTS cancelled_return_since TIMESTAMPTZ;
