SET LOCAL lock_timeout = '5s';

ALTER TABLE instance_license
    ADD COLUMN IF NOT EXISTS clock_unsettled_days TIMESTAMP[] NOT NULL DEFAULT '{}';
