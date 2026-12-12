SET LOCAL lock_timeout = '5s';

-- false: no automatic charge is made for the invoice, neither its first nor a retry.
ALTER TABLE invoice ADD COLUMN IF NOT EXISTS auto_collection BOOLEAN NOT NULL DEFAULT TRUE;
