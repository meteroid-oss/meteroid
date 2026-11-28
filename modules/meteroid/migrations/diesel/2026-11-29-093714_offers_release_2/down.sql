ALTER TABLE customer_credit_grant DROP CONSTRAINT IF EXISTS customer_credit_grant_end_reason_check;
-- Fails while credit ended early on request exists: none is changed.
ALTER TABLE customer_credit_grant
    ADD CONSTRAINT customer_credit_grant_end_reason_check
        CHECK (end_reason IN ('SUBSCRIPTION_ENDED', 'PLAN_CHANGE'));

ALTER TABLE quote_coupon DROP COLUMN IF EXISTS offer_snapshot;

ALTER TABLE quote_offer
    DROP CONSTRAINT IF EXISTS quote_offer_frozen,
    DROP CONSTRAINT IF EXISTS quote_offer_named,
    DROP COLUMN IF EXISTS frozen_at,
    DROP COLUMN IF EXISTS asked;

DROP INDEX IF EXISTS idx_offer_application_coupon_customer;
ALTER TABLE offer_application DROP CONSTRAINT IF EXISTS offer_application_coupon_source;
-- Fails while a RETENTION application names a coupon: none is deleted.
ALTER TABLE offer_application
    ADD CONSTRAINT offer_application_coupon CHECK ((source = 'COUPON') = (coupon_id IS NOT NULL));

ALTER TABLE coupon DROP CONSTRAINT IF EXISTS coupon_terms;
-- Fails while a coupon gives an offer (no discount of its own): none is deleted.
ALTER TABLE coupon ALTER COLUMN discount SET NOT NULL;
