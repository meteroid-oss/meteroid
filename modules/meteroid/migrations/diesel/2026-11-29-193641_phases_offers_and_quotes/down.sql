-- Reverts each section of up.sql, the last first.

-- ══ contract_lock_in_milestones ══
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

-- ══ offer_codes ══
DROP TRIGGER IF EXISTS trg_trial_offer_fill_code ON trial_offer;
ALTER TABLE trial_offer ALTER COLUMN code DROP NOT NULL;
DROP INDEX IF EXISTS trial_offer_tenant_code_key;
CREATE UNIQUE INDEX IF NOT EXISTS idx_trial_offer_code ON trial_offer (tenant_id, code) WHERE code IS NOT NULL;

-- ══ plan_subscription_count_index ══
DROP INDEX IF EXISTS subscription_tenant_plan_version_idx;

-- ══ quote_lifecycle ══
DROP TABLE quote_number_sequence;
DROP TABLE quote_conversion_failure;

-- ══ phases_v2 ══
DROP INDEX IF EXISTS idx_offer_application_phase_id;
ALTER TABLE offer_application DROP CONSTRAINT IF EXISTS offer_application_phase_id_fkey;
ALTER TABLE offer_application DROP COLUMN IF EXISTS phase_id, DROP COLUMN IF EXISTS ends_on;
ALTER TABLE applied_coupon DROP COLUMN IF EXISTS discounts_until;
