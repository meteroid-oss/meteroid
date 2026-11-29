-- A coupon's discount ends on a date as well as after its months (a phase's promotions, R-192).
-- Columns may exist bare: the pending-changes conversion adds them before migrating.
ALTER TABLE applied_coupon ADD COLUMN IF NOT EXISTS discounts_until DATE;

-- An application of a phase's own offer: every window ends with the phase at the latest.
ALTER TABLE offer_application
    ADD COLUMN IF NOT EXISTS ends_on DATE,
    ADD COLUMN IF NOT EXISTS phase_id UUID;
ALTER TABLE offer_application
    ADD CONSTRAINT offer_application_phase_id_fkey
        FOREIGN KEY (phase_id) REFERENCES subscription_phase (id) ON DELETE CASCADE;
CREATE INDEX idx_offer_application_phase_id ON offer_application (phase_id) WHERE phase_id IS NOT NULL;
