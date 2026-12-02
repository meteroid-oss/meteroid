ALTER TABLE cost_ratio DROP COLUMN IF EXISTS category_id;
ALTER TABLE cost_card_settings DROP COLUMN IF EXISTS category_id;
DROP TABLE IF EXISTS cost_category;
DROP TABLE IF EXISTS rate_card_sync_approval;
ALTER TABLE customer_acquisition DROP COLUMN IF EXISTS created_via;
DROP INDEX IF EXISTS subscription_ending_cancel_idx;
DROP INDEX IF EXISTS payment_transaction_tenant_processed_idx;
DROP INDEX IF EXISTS invoice_open_due_idx;
DROP TABLE IF EXISTS invoice_finalize_failure;
