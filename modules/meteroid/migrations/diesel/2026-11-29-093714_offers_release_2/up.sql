-- Offers (ADR 0019), release 2. No conversion of existing rows: a release-2 pod writes the new
-- shapes, older pods read none of them but offer coupons (spec §9.3).

-- A coupon gives its own discount or a catalog offer (R-182).
ALTER TABLE coupon ALTER COLUMN discount DROP NOT NULL;
ALTER TABLE coupon
    ADD CONSTRAINT coupon_terms
        CHECK (discount IS NOT NULL OR (offer_id IS NOT NULL AND code IS NOT NULL
                                        AND duration_months IS NULL AND recurring_value IS NULL
                                        AND fixed_amounts IS NULL)) NOT VALID;
ALTER TABLE coupon VALIDATE CONSTRAINT coupon_terms;

-- A code redeemed by the cancel flow is a RETENTION application naming it (R-183, R-186).
ALTER TABLE offer_application DROP CONSTRAINT offer_application_coupon;
ALTER TABLE offer_application
    ADD CONSTRAINT offer_application_coupon_source
        CHECK ((source <> 'COUPON' OR coupon_id IS NOT NULL)
           AND (coupon_id IS NULL OR source IN ('COUPON', 'RETENTION')));
-- Once per customer through applications (R-181).
CREATE INDEX idx_offer_application_coupon_customer
    ON offer_application (coupon_id, customer_id) WHERE coupon_id IS NOT NULL AND withdrawn_at IS NULL;

-- A quote's offer: the plan's start offer or a catalog one, frozen at publish (R-187).
ALTER TABLE quote_offer
    ADD COLUMN asked     TEXT NOT NULL DEFAULT 'OFFER'
        CONSTRAINT quote_offer_asked CHECK (asked IN ('PLAN', 'OFFER')),
    ADD COLUMN frozen_at TIMESTAMPTZ;
ALTER TABLE quote_offer
    ADD CONSTRAINT quote_offer_named CHECK (asked = 'PLAN' OR offer_id IS NOT NULL),
    ADD CONSTRAINT quote_offer_frozen CHECK ((frozen_at IS NULL) = (offer_snapshot IS NULL));
-- A quote coupon giving an offer: that offer as published, `{offer_id, name, grant_ids, grants}`.
ALTER TABLE quote_coupon ADD COLUMN offer_snapshot JSONB;

-- Credit ended early on request lapses as such, not as ended with its subscription (R-185).
ALTER TABLE customer_credit_grant DROP CONSTRAINT customer_credit_grant_end_reason_check;
ALTER TABLE customer_credit_grant
    ADD CONSTRAINT customer_credit_grant_end_reason_check
        CHECK (end_reason IN ('SUBSCRIPTION_ENDED', 'PLAN_CHANGE', 'REVOKED')) NOT VALID;
ALTER TABLE customer_credit_grant VALIDATE CONSTRAINT customer_credit_grant_end_reason_check;
