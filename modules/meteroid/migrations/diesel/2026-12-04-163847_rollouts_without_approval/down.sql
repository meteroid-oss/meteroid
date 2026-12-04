ALTER TABLE rollout
    DROP CONSTRAINT rollout_status_check,
    ADD CONSTRAINT rollout_status_check
        CHECK (status IN ('DRAFT', 'PENDING_APPROVAL', 'APPROVED', 'SCHEDULED', 'COMPLETED',
                          'CANCELLED')),
    ADD COLUMN requested_by UUID,
    ADD COLUMN requested_at TIMESTAMPTZ,
    ADD COLUMN approved_by UUID,
    ADD COLUMN approved_at TIMESTAMPTZ,
    ADD COLUMN self_approved BOOLEAN NOT NULL DEFAULT FALSE;
