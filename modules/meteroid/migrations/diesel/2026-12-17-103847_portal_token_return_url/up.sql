SET LOCAL lock_timeout = '5s';

ALTER TABLE portal_token ADD COLUMN IF NOT EXISTS return_url TEXT;
