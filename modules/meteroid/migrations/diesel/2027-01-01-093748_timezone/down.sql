ALTER TABLE workflow_run DROP COLUMN IF EXISTS customer_id;
CREATE OR REPLACE FUNCTION emit_subscription_activated_event() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO subscription_event (id, event_type, created_at, applies_to, subscription_id, mrr_delta, bi_mrr_movement_log_id, details)
    VALUES (uuidv7(), 'ACTIVATED', (now() AT TIME ZONE 'UTC'), NEW.activated_at::date, NEW.id, NULL, NULL, NULL);
    RETURN NULL;
END $$;
ALTER TABLE credit_note DROP CONSTRAINT IF EXISTS credit_note_issue_date_when_finalized;
DROP TRIGGER IF EXISTS credit_note_issue_date ON credit_note;
DROP FUNCTION IF EXISTS fill_credit_note_issue_date();
ALTER TABLE credit_note DROP COLUMN IF EXISTS issue_date;
DROP FUNCTION IF EXISTS billing_day(TEXT, TIMESTAMPTZ);
ALTER TABLE customer DROP CONSTRAINT IF EXISTS customer_timezone_history_valid;
DROP FUNCTION IF EXISTS customer_timezone_history_is_valid(TEXT, JSONB);
DROP FUNCTION IF EXISTS timezone_is_known(TEXT);
DROP FUNCTION IF EXISTS customer_zone_at(TEXT, JSONB, TIMESTAMPTZ);
DROP FUNCTION IF EXISTS customer_zone_in_history(TEXT, JSONB, TIMESTAMPTZ);
ALTER TABLE customer DROP COLUMN IF EXISTS timezone_history;
ALTER TABLE customer DROP COLUMN IF EXISTS timezone;
ALTER TABLE invoicing_entity DROP COLUMN IF EXISTS timezone;
