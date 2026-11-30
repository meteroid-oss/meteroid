-- Features counted from a credit balance have no earlier shape; their rows cascade. The CREDITS
-- value of "FeatureLimitCountedByEnum" stays: Postgres cannot remove an enum value.
DELETE FROM feature
WHERE limit_counted_by = 'CREDITS';

ALTER TABLE feature
    DROP CONSTRAINT feature_credit_level_check,
    DROP CONSTRAINT feature_credit_unit_check;
DROP INDEX feature_credit_unit_idx;
ALTER TABLE feature
    DROP COLUMN credit_unit_id;
