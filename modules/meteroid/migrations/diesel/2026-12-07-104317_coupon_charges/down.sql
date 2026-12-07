ALTER TABLE coupon DROP CONSTRAINT IF EXISTS coupon_charges_check;
ALTER TABLE coupon DROP COLUMN IF EXISTS charge_kinds, DROP COLUMN IF EXISTS charge_product_ids;
ALTER TABLE applied_coupon
    DROP COLUMN IF EXISTS charge_kinds,
    DROP COLUMN IF EXISTS charge_product_ids;
