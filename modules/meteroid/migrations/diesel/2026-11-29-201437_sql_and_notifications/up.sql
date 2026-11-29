SET LOCAL lock_timeout = '5s';

-- A key limited to the tenant's saved queries never runs SQL it sends.
ALTER TABLE sql_api_key ADD COLUMN saved_queries_only BOOLEAN NOT NULL DEFAULT FALSE;

-- Scheduled SQL results also go to notification channels, and may skip an empty result.
ALTER TABLE sql_query_schedule
    ADD COLUMN channel_ids  UUID[]  NOT NULL DEFAULT '{}',
    ADD COLUMN only_if_rows BOOLEAN NOT NULL DEFAULT FALSE;

-- Each send to a notification channel: its activity, and whether it is failing.
CREATE TABLE notification_delivery
(
    id         UUID PRIMARY KEY,
    tenant_id  UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    channel_id UUID      NOT NULL REFERENCES notification_channel (id) ON DELETE CASCADE,
    -- alert, sql_schedule, workflow or test
    source     TEXT      NOT NULL,
    source_id  UUID,
    title      TEXT      NOT NULL,
    succeeded  BOOLEAN   NOT NULL,
    attempts   SMALLINT  NOT NULL,
    error      TEXT,
    created_at TIMESTAMP NOT NULL DEFAULT now()
);
CREATE INDEX idx_notification_delivery_channel ON notification_delivery (channel_id, created_at DESC);
CREATE INDEX idx_notification_delivery_created ON notification_delivery (created_at);

-- Destinations typed on an alert before channels existed become channels, one per tenant and
-- destination, so every send goes through the channels' delivery, log and health.
CREATE TEMP TABLE inline_destination ON COMMIT DROP AS
SELECT DISTINCT ON (a.tenant_id, upper(e ->> 'type'), coalesce(e ->> 'url', e ->> 'to'))
       a.tenant_id,
       upper(e ->> 'type')                 AS channel_type,
       coalesce(e ->> 'url', e ->> 'to')   AS destination,
       gen_random_uuid()                   AS channel_id
FROM alert_definition a,
     jsonb_array_elements(a.channels) e
WHERE jsonb_typeof(a.channels) = 'array'
  AND e ->> 'type' IN ('slack', 'discord', 'webhook', 'email')
  AND coalesce(e ->> 'url', e ->> 'to') IS NOT NULL;

INSERT INTO notification_channel (id, tenant_id, name, channel_type, config)
SELECT channel_id,
       tenant_id,
       initcap(lower(channel_type)) || ' · '
           || coalesce(substring(destination FROM '://([^/:]+)'), destination)
           || ' (' || left(md5(destination), 4) || ')',
       channel_type::"ChannelTypeEnum",
       CASE
           WHEN channel_type = 'EMAIL' THEN jsonb_build_object('recipients', jsonb_build_array(destination))
           ELSE jsonb_build_object('url', destination)
           END
FROM inline_destination;

UPDATE alert_definition a
SET channels = (SELECT jsonb_agg(
                               CASE
                                   WHEN d.channel_id IS NOT NULL
                                       THEN jsonb_build_object('type', 'channel', 'id', d.channel_id::text)
                                   ELSE e
                                   END ORDER BY e_order)
                FROM jsonb_array_elements(a.channels) WITH ORDINALITY AS entries(e, e_order)
                         LEFT JOIN inline_destination d
                                   ON d.tenant_id = a.tenant_id
                                       AND d.channel_type = upper(e ->> 'type')
                                       AND d.destination = coalesce(e ->> 'url', e ->> 'to'))
WHERE jsonb_typeof(a.channels) = 'array'
  AND EXISTS (SELECT 1
              FROM jsonb_array_elements(a.channels) e
              WHERE e ->> 'type' IN ('slack', 'discord', 'webhook', 'email'));
