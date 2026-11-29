DROP INDEX IF EXISTS idx_offer_application_phase_id;
ALTER TABLE offer_application DROP CONSTRAINT IF EXISTS offer_application_phase_id_fkey;
ALTER TABLE offer_application DROP COLUMN IF EXISTS phase_id, DROP COLUMN IF EXISTS ends_on;
ALTER TABLE applied_coupon DROP COLUMN IF EXISTS discounts_until;
