DROP INDEX purchase_link_session_family_attempt_idx;
DELETE FROM purchase_link_session WHERE product_family_id IS NOT NULL;
ALTER TABLE purchase_link_session
    DROP CONSTRAINT purchase_link_session_source_check,
    DROP COLUMN product_family_id,
    ALTER COLUMN purchase_link_id SET NOT NULL;
ALTER TABLE product_family_journey
    DROP COLUMN checkout_cancel_url,
    DROP COLUMN checkout_success_url,
    DROP COLUMN checkout_only_buyer_type,
    DROP COLUMN checkout_tax_id_collection,
    DROP COLUMN checkout_require_billing_address,
    DROP COLUMN checkout_allow_coupon_codes,
    DROP COLUMN checkout_token,
    DROP COLUMN signup_url,
    DROP COLUMN get_started;
ALTER TABLE portal_policy DROP COLUMN spend_limit_stops;
DROP TABLE quote_portal_access;
DROP TABLE subscription_portal_access;
DROP TABLE plan_portal_policy;
DROP TABLE named_portal_policy;
