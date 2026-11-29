DROP TABLE subscription_milestone;
DROP TABLE quote_milestone;
ALTER TABLE subscription_ending DROP COLUMN keeps_advance;
ALTER TABLE quote_term
    DROP CONSTRAINT quote_term_termination_fee_check,
    DROP CONSTRAINT quote_term_cancellation_check,
    DROP COLUMN termination_fee_percent,
    DROP COLUMN termination_fee_subunit,
    DROP COLUMN cancellation;
ALTER TABLE subscription_term
    DROP CONSTRAINT subscription_term_termination_fee_check,
    DROP CONSTRAINT subscription_term_cancellation_check,
    DROP COLUMN termination_fee_percent,
    DROP COLUMN termination_fee_subunit,
    DROP COLUMN cancellation;
