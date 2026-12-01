SET LOCAL lock_timeout = '5s';

-- Analytics counts a subscription once it pays, not while it trials: a trial converting, or
-- switching to another plan at its end, writes the subscription's ACTIVATED event, marked with
-- the trial's outcome (the store, on recording it). The trials that converted before get theirs
-- here, created now so the projector's cursor picks them up.
INSERT INTO subscription_event (id, event_type, created_at, applies_to, subscription_id, mrr_delta,
                                bi_mrr_movement_log_id, details)
SELECT uuidv7(), 'ACTIVATED', (now() AT TIME ZONE 'UTC'), t.ended_at::date, t.subscription_id, NULL, NULL,
       jsonb_build_object('trial_outcome', t.outcome)
FROM subscription_trial t
WHERE t.outcome IN ('CONVERTED', 'SWITCHED')
  AND NOT EXISTS (SELECT 1 FROM subscription_event e
                  WHERE e.subscription_id = t.subscription_id
                    AND e.event_type = 'ACTIVATED'
                    AND e.details ? 'trial_outcome');

-- A customer's activation is its first paying start, not a trial's start: the stamps taken at a
-- trial's start go, and the activation derivation stamps them again from the paying starts.
DELETE FROM customer_milestone m
WHERE m.milestone = 'SUBSCRIPTION_ACTIVATED'
  AND EXISTS (SELECT 1 FROM subscription s
              JOIN subscription_trial t ON t.subscription_id = s.id
              WHERE s.tenant_id = m.tenant_id AND s.customer_id = m.customer_id);

-- Dunning's cancellations say so (`cause`), like the ones the store writes from now on.
UPDATE subscription_event e
SET details = COALESCE(e.details, '{}'::jsonb) || jsonb_build_object('cause', 'payment_failed')
FROM subscription_ending se
WHERE se.subscription_id = e.subscription_id
  AND e.event_type = 'CANCELLED'
  AND se.reason LIKE 'Payment failed after every retry%'
  AND NOT (COALESCE(e.details, '{}'::jsonb) ? 'cause');

-- The analytics projector reads seat changes and cancel-flow sessions on the instant each row was
-- last written, like the invoices (set_store_committed_at).
ALTER TABLE slot_transaction ADD COLUMN IF NOT EXISTS store_committed_at timestamptz;
UPDATE slot_transaction SET store_committed_at = transaction_at AT TIME ZONE 'UTC'
WHERE store_committed_at IS NULL;
ALTER TABLE slot_transaction
    ALTER COLUMN store_committed_at SET NOT NULL,
    ALTER COLUMN store_committed_at SET DEFAULT clock_timestamp();
CREATE TRIGGER trg_slot_transaction_store_committed_at
    BEFORE INSERT OR UPDATE ON slot_transaction
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE INDEX idx_slot_transaction_store_committed_at ON slot_transaction (store_committed_at, id);
-- The stamp is bookkeeping, like invoice_id: a change of it alone is no change of the subscription.
DROP TRIGGER trg_slot_transaction_touch ON slot_transaction;
CREATE TRIGGER trg_slot_transaction_touch
    AFTER INSERT OR UPDATE OR DELETE ON slot_transaction
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity('invoice_id', 'store_committed_at');

ALTER TABLE retention_session ADD COLUMN store_committed_at timestamptz;
UPDATE retention_session SET store_committed_at = COALESCE(resolved_at, created_at);
ALTER TABLE retention_session
    ALTER COLUMN store_committed_at SET NOT NULL,
    ALTER COLUMN store_committed_at SET DEFAULT clock_timestamp();
CREATE TRIGGER trg_retention_session_store_committed_at
    BEFORE INSERT OR UPDATE ON retention_session
    FOR EACH ROW EXECUTE FUNCTION set_store_committed_at();
CREATE INDEX idx_retention_session_store_committed_at ON retention_session (store_committed_at, id);
