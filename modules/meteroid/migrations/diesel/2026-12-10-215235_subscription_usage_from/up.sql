SET LOCAL lock_timeout = '5s';

-- When a subscription created on its start date starts counting usage: its creation (R-215).
-- NULL for the others, and for those created before this column, which count from midnight.
ALTER TABLE subscription ADD COLUMN IF NOT EXISTS usage_from TIMESTAMP;
