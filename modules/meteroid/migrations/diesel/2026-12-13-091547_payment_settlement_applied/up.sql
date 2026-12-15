SET LOCAL lock_timeout = '5s';

-- When a settled payment was first applied to its invoice: by its settlement, or counted by a
-- write-off. Only the first application may reverse a write-off. NULL for earlier payments.
ALTER TABLE payment_transaction ADD COLUMN IF NOT EXISTS settlement_applied_at TIMESTAMPTZ;
