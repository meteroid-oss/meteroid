-- Limits counted from a credit balance (ADR 0011 §3.15): such a feature reads the customer's wallet
-- in its credit unit.
SET LOCAL lock_timeout = '5s';

ALTER TYPE "FeatureLimitCountedByEnum" ADD VALUE IF NOT EXISTS 'CREDITS';

ALTER TABLE feature
    ADD COLUMN credit_unit_id UUID REFERENCES credit_unit (id);

CREATE INDEX feature_credit_unit_idx ON feature (credit_unit_id) WHERE credit_unit_id IS NOT NULL;

-- Set iff counted from credits; a balance is customer-wide, so such a feature applies per customer.
-- Compared as text: an enum value added in this transaction can't be used in it.
ALTER TABLE feature
    ADD CONSTRAINT feature_credit_unit_check
        CHECK ((credit_unit_id IS NOT NULL) = (limit_counted_by::text IS NOT DISTINCT FROM 'CREDITS')),
    ADD CONSTRAINT feature_credit_level_check
        CHECK (credit_unit_id IS NULL OR level_resource_type_id IS NULL);
