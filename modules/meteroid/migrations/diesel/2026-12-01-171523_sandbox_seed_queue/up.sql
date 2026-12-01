SET LOCAL lock_timeout = '5s';

-- A seed is queued until a worker claims it: `claimed_at` is when one started seeding it. Seeds
-- already running were started by the process that created them.
ALTER TABLE sandbox_seed ADD COLUMN claimed_at TIMESTAMP;
UPDATE sandbox_seed SET claimed_at = started_at;
CREATE INDEX sandbox_seed_queued_idx ON sandbox_seed (started_at)
    WHERE status = 'IN_PROGRESS' AND claimed_at IS NULL;

-- The demo Slack channel of seeded sandboxes points at a reserved host, which never resolves.
UPDATE notification_channel
SET config = jsonb_set(config, '{url}', '"https://hooks.slack.test/services/EXAMPLE/DEMO/CHANNEL"')
WHERE config ->> 'url' = 'https://hooks.slack.com/services/EXAMPLE/DEMO/CHANNEL';
