-- Reverts each section of up.sql, the last first.

-- ══ one_off_pass ══
DROP TABLE IF EXISTS one_off_pass;

-- ══ keep_document_language_cn_jp_mo ══
-- Irreversible: the pinned rows can no longer be told apart from an explicit en-US choice.
SELECT 1;

-- ══ tenant_module ══
DROP TABLE tenant_module;

-- ══ api_token_permissions_rotation ══
-- Without these columns every key has full access and never expires: drop the keys that would
-- otherwise come back to life, and those restricted.
DELETE FROM api_token WHERE expires_at IS NOT NULL OR permissions IS NOT NULL;

DROP INDEX IF EXISTS api_token_replaced_by_id_idx;
ALTER TABLE api_token
    DROP COLUMN replaced_by_id,
    DROP COLUMN lifetime_days,
    DROP COLUMN expires_at,
    DROP COLUMN permissions;

-- ══ batch_job_signup_plan_backfill ══
-- Postgres does not support removing enum values; a full type rebuild would be
-- required and is not worth the risk for a rollback. Leave the value in place.
SELECT 1;

-- ══ webhook_out_message_version ══
SET LOCAL lock_timeout = '5s';

ALTER TABLE webhook_out_delivery DROP CONSTRAINT webhook_out_delivery_message_version_fkey;
ALTER TABLE webhook_out_delivery DROP COLUMN api_version;
DROP TABLE webhook_out_message_version;

-- ══ mollie_activation_milestone ══
-- Postgres cannot drop enum values without rebuilding the type, so the value stays.
SELECT 1;

-- ══ v2_created_at_indexes ══
DROP INDEX IF EXISTS customer_tenant_created_at_idx;
DROP INDEX IF EXISTS invoice_tenant_created_at_idx;
DROP INDEX IF EXISTS subscription_tenant_created_at_idx;

-- ══ drop_invoice_dead_columns ══
ALTER TABLE invoice
    ADD COLUMN issued_at TIMESTAMPTZ,
    ADD COLUMN subtotal_recurring BIGINT NOT NULL DEFAULT 0;
ALTER TABLE invoice ALTER COLUMN subtotal_recurring DROP DEFAULT;

-- ══ webhook_out_endpoint_api_version ══
SET LOCAL lock_timeout = '5s';

ALTER TABLE webhook_out_endpoint DROP COLUMN api_version;

-- ══ connect_withdrawn_invitation ══
DO $$
BEGIN
    IF to_regclass('connect_connected_account') IS NOT NULL THEN
        ALTER TABLE connect_connected_account DROP CONSTRAINT IF EXISTS chk_express_or_connected;
        ALTER TABLE connect_connected_account
            ADD CONSTRAINT chk_express_or_connected CHECK (
                (connection_type = 'STANDARD' AND connected_organization_id IS NOT NULL) OR
                (connection_type = 'EXPRESS' AND (
                    (status = 'PENDING' AND connected_organization_id IS NULL AND pending_email IS NOT NULL) OR
                    (status != 'PENDING' AND connected_organization_id IS NOT NULL)
                ))
            );
    END IF;
END
$$;

-- ══ webhook_out_retired_secret ══
-- The newest secret still signing goes back to the endpoint's single `previous_secret`.
UPDATE webhook_out_endpoint e
SET previous_secret = r.secret, previous_secret_expires_at = r.expires_at
FROM (
    SELECT DISTINCT ON (endpoint_id) endpoint_id, secret, expires_at
    FROM webhook_out_retired_secret
    WHERE expires_at > (now() AT TIME ZONE 'UTC')
    ORDER BY endpoint_id, expires_at DESC
) r
WHERE e.id = r.endpoint_id;

DROP TABLE IF EXISTS webhook_out_retired_secret;

-- ══ api_idempotency_response_content_type ══
ALTER TABLE api_idempotency_key DROP COLUMN IF EXISTS response_content_type;

-- ══ publishable_api_keys ══
DELETE FROM api_token WHERE kind = 'PUBLISHABLE';

DROP INDEX api_token_hash_key;
CREATE UNIQUE INDEX api_token_hash_key ON api_token (hash);

ALTER TABLE api_token
    DROP CONSTRAINT api_token_kind_check,
    DROP COLUMN publishable_key,
    DROP COLUMN allowed_origins,
    DROP COLUMN kind;

DROP TYPE "ApiTokenKindEnum";

-- ══ billable_metric_catalog_code ══
DROP TRIGGER IF EXISTS trg_billable_metric_fill_catalog_code ON billable_metric;

DROP INDEX IF EXISTS billable_metric_tenant_catalog_code_key;
ALTER TABLE billable_metric DROP COLUMN catalog_code;

DROP FUNCTION IF EXISTS fill_metric_catalog_code();
DROP FUNCTION IF EXISTS unique_metric_catalog_code(UUID, TEXT);
DROP FUNCTION IF EXISTS metric_catalog_code_base(TEXT);

-- ══ invoice_updated_at ══
DROP TRIGGER IF EXISTS trg_invoice_touch ON invoice;
DROP FUNCTION IF EXISTS invoice_touch();

-- ══ api_idempotency_key_retention ══
DROP INDEX IF EXISTS api_idempotency_key_operation_created_at_idx;
