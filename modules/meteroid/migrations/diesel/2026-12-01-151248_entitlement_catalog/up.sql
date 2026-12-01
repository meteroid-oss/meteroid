SET LOCAL lock_timeout = '5s';

-- Entitlements for our catalog (ADR-0011): a feature's defaults that reach every customer, its
-- product held or not, custom properties on features, and the group a feature is listed in. Who
-- created an organization, which the organizations a user may create are counted by.
ALTER TYPE "EntitlementEntityTypeEnum" ADD VALUE IF NOT EXISTS 'FEATURE_EVERYONE';
ALTER TYPE "CustomPropertyEntityTypeEnum" ADD VALUE IF NOT EXISTS 'FEATURE';

ALTER TABLE "feature" ADD COLUMN IF NOT EXISTS "custom_properties" JSONB NOT NULL DEFAULT '{}'::jsonb;
ALTER TABLE "feature" ADD COLUMN IF NOT EXISTS "group_name" TEXT;
ALTER TABLE "organization" ADD COLUMN IF NOT EXISTS "created_by" UUID;
