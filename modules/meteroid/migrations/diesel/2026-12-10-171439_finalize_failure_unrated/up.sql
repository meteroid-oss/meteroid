SET LOCAL lock_timeout = '5s';

-- A draft held by usage no rate prices, issued once rated.
ALTER TABLE invoice_finalize_failure
    DROP CONSTRAINT invoice_finalize_failure_reason_check,
    ADD CONSTRAINT invoice_finalize_failure_reason_check
        CHECK (reason IN ('OTHER', 'USAGE', 'TAX', 'CREDIT', 'UNRATED'));
