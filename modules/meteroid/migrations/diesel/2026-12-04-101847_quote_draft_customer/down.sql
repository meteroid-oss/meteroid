DROP INDEX IF EXISTS quote_draft_customer_idx;
ALTER TABLE quote_draft DROP COLUMN IF EXISTS customer_id;
