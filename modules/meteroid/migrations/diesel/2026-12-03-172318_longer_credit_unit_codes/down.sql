-- NOT VALID: rows keyed by a code longer than 16 characters stay.
ALTER TABLE customer_credit_account
    DROP CONSTRAINT customer_credit_account_currency_check,
    ADD CONSTRAINT customer_credit_account_currency_check
        CHECK (currency ~ '^([A-Z]{3}|[A-Z][A-Z0-9_]{3,15})$') NOT VALID;

ALTER TABLE spend_limit
    DROP CONSTRAINT spend_limit_currency_check,
    ADD CONSTRAINT spend_limit_currency_check
        CHECK (currency ~ '^([A-Z]{3}|[A-Z][A-Z0-9_]{3,15})$') NOT VALID;
