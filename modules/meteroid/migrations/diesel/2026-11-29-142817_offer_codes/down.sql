DROP TRIGGER IF EXISTS trg_trial_offer_fill_code ON trial_offer;
ALTER TABLE trial_offer ALTER COLUMN code DROP NOT NULL;
DROP INDEX IF EXISTS trial_offer_tenant_code_key;
CREATE UNIQUE INDEX IF NOT EXISTS idx_trial_offer_code ON trial_offer (tenant_id, code) WHERE code IS NOT NULL;
