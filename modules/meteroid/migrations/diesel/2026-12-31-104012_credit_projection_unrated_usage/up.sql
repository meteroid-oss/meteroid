SET LOCAL lock_timeout = '5s';

-- Usage no rate prices yet, per metric with its rate card keys, left out of the live balance
-- until a rate does.
ALTER TABLE credit_balance_projection
    ADD COLUMN unrated_usage JSONB NOT NULL DEFAULT '[]';
