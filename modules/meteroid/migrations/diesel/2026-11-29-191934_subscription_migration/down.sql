-- Reverts each section of up.sql, the last first.

-- ══ migration_card_campaigns ══
ALTER TABLE migration_source DROP COLUMN readiness_confirmed_checks;
ALTER TABLE migration_customer DROP COLUMN meteroid_pushed;
ALTER TABLE migration_customer DROP COLUMN reminders_stopped_at;
ALTER TABLE migration_subscription DROP COLUMN pending_change;

ALTER TABLE migration_subscription
    ADD COLUMN payment_method_reminders  BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN payment_method_emails     INTEGER NOT NULL DEFAULT 0,
    ADD COLUMN payment_method_emailed_at TIMESTAMPTZ;
UPDATE migration_subscription ms
SET payment_method_reminders  = m.status IN ('QUEUED', 'EMAILING'),
    payment_method_emails     = m.emails_sent,
    payment_method_emailed_at = m.last_emailed_at
FROM migration_campaign_member m
JOIN migration_campaign c ON c.id = m.campaign_id AND c.is_default
WHERE m.migration_customer_id = ms.migration_customer_id;

DROP INDEX migration_event_campaign_idx;
ALTER TABLE migration_event DROP COLUMN campaign_id;
ALTER TABLE migration_subscription
    DROP COLUMN payment_method_held,
    DROP COLUMN payment_method_waived;
DROP TABLE migration_campaign_send;
DROP TABLE migration_campaign_member;
DROP TABLE migration_campaign;

-- ══ migration_improvements ══
DROP INDEX migration_source_request_id_idx;
ALTER TABLE migration_source DROP COLUMN request_id;
ALTER TABLE migration_customer
    DROP COLUMN payment_method_checked_at,
    DROP COLUMN payment_method_check_reason,
    DROP COLUMN payment_method_check;
ALTER TABLE migration_subscription DROP COLUMN resume_at_source_by;

ALTER TABLE migration_source DROP COLUMN usage_from;

-- Rows using what this migration added: SUSPEND is the stricter breach action, and the earlier
-- schema has no Paddle or Chargebee source (their imports go with them).
UPDATE migration_source SET breach_action = 'SUSPEND' WHERE breach_action IN ('WARN', 'IGNORE');
DELETE FROM migration_source WHERE kind IN ('PADDLE', 'CHARGEBEE');

ALTER TABLE migration_source DROP CONSTRAINT migration_source_breach_action_check;
ALTER TABLE migration_source ADD CONSTRAINT migration_source_breach_action_check
    CHECK (breach_action IN ('SUSPEND', 'BLOCK'));

ALTER TABLE migration_source DROP CONSTRAINT migration_source_kind_check;
ALTER TABLE migration_source ADD CONSTRAINT migration_source_kind_check
    CHECK (kind IN ('LEMON_SQUEEZY', 'STRIPE', 'CSV'));

-- ══ subscription_migration ══
DROP TABLE IF EXISTS migration_event;
DROP TABLE IF EXISTS migration_shadow_period;
DROP TABLE IF EXISTS migration_usage_snapshot;
DROP TABLE IF EXISTS migration_source_invoice;
DROP TABLE IF EXISTS migration_subscription;
DROP TABLE IF EXISTS migration_price_mapping;
DROP TABLE IF EXISTS migration_customer;
DROP TABLE IF EXISTS migration_source;
