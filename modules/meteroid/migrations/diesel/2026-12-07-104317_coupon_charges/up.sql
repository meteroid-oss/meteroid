SET LOCAL lock_timeout = '5s';

-- The charges a coupon discounts (R-214): kinds of charge, or products; neither: every charge.
-- Its redemptions keep the scope they were made with.
ALTER TABLE coupon
    ADD COLUMN IF NOT EXISTS charge_kinds TEXT[],
    ADD COLUMN IF NOT EXISTS charge_product_ids UUID[];
ALTER TABLE applied_coupon
    ADD COLUMN IF NOT EXISTS charge_kinds TEXT[],
    ADD COLUMN IF NOT EXISTS charge_product_ids UUID[];

ALTER TABLE coupon
    ADD CONSTRAINT coupon_charges_check CHECK (
        (charge_kinds IS NULL OR charge_product_ids IS NULL)
        AND (charge_kinds IS NULL OR (
            cardinality(charge_kinds) > 0
            AND charge_kinds <@ ARRAY['FIXED', 'SEATS', 'USAGE', 'CREDIT']::TEXT[]
        ))
        AND (charge_product_ids IS NULL OR cardinality(charge_product_ids) > 0)
    );
