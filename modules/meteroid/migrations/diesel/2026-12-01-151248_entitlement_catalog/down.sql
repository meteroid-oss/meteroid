ALTER TABLE "organization" DROP COLUMN IF EXISTS "created_by";
ALTER TABLE "feature" DROP COLUMN IF EXISTS "group_name";
ALTER TABLE "feature" DROP COLUMN IF EXISTS "custom_properties";

-- The enum values stay: Postgres can't remove one. Everyone rows are revoked instead.
