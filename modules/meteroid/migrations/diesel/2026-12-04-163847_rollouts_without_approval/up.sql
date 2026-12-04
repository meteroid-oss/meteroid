SET LOCAL lock_timeout = '5s';

-- Scheduling is gated by the subscriptions:write permission alone: a rollout awaiting approval,
-- or approved, goes back to draft, to schedule.
UPDATE rollout SET status = 'DRAFT', updated_at = now()
WHERE status IN ('PENDING_APPROVAL', 'APPROVED');

ALTER TABLE rollout
    DROP CONSTRAINT rollout_status_check,
    ADD CONSTRAINT rollout_status_check
        CHECK (status IN ('DRAFT', 'SCHEDULED', 'COMPLETED', 'CANCELLED')),
    DROP COLUMN requested_by,
    DROP COLUMN requested_at,
    DROP COLUMN approved_by,
    DROP COLUMN approved_at,
    DROP COLUMN self_approved;
