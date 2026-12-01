DROP INDEX IF EXISTS idx_retention_session_store_committed_at;
DROP TRIGGER IF EXISTS trg_retention_session_store_committed_at ON retention_session;
ALTER TABLE retention_session DROP COLUMN IF EXISTS store_committed_at;
DROP INDEX IF EXISTS idx_slot_transaction_store_committed_at;
DROP TRIGGER IF EXISTS trg_slot_transaction_store_committed_at ON slot_transaction;
DROP TRIGGER trg_slot_transaction_touch ON slot_transaction;
CREATE TRIGGER trg_slot_transaction_touch
    AFTER INSERT OR UPDATE OR DELETE ON slot_transaction
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity('invoice_id');
ALTER TABLE slot_transaction DROP COLUMN IF EXISTS store_committed_at;

DELETE FROM subscription_event WHERE event_type = 'ACTIVATED' AND details ? 'trial_outcome';
UPDATE subscription_event SET details = details - 'cause' WHERE details ->> 'cause' = 'payment_failed';
