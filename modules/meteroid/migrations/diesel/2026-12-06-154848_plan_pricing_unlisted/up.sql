SET LOCAL lock_timeout = '5s';

-- On the self-serve ladder, left off pricing pages: its subscribers still change plans.
ALTER TABLE plan ADD COLUMN IF NOT EXISTS pricing_unlisted BOOLEAN NOT NULL DEFAULT FALSE;
