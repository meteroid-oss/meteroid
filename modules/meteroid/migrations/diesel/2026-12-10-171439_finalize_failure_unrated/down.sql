DELETE FROM invoice_finalize_failure WHERE reason = 'UNRATED';

ALTER TABLE invoice_finalize_failure
    DROP CONSTRAINT invoice_finalize_failure_reason_check,
    ADD CONSTRAINT invoice_finalize_failure_reason_check
        CHECK (reason IN ('OTHER', 'USAGE', 'TAX', 'CREDIT'));
