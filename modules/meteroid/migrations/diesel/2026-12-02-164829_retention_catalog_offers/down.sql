-- The finance export jobs go; their "BatchJobTypeEnum" values stay, as enum values can't be dropped.
DELETE FROM batch_job
WHERE job_type::text IN ('INVOICE_REGISTER_EXPORT', 'AR_AGING_EXPORT', 'PAYMENT_REGISTER_EXPORT');

ALTER TABLE purchase_link DROP CONSTRAINT IF EXISTS purchase_link_offer_or_coupon;
DROP INDEX IF EXISTS idx_purchase_link_offer_id;
ALTER TABLE purchase_link DROP COLUMN IF EXISTS offer_id;

-- Catalog cancel offers have no earlier shape: their sessions forget the kind, their rows go. The
-- CATALOG_OFFER value of "RetentionOfferKindEnum" stays: Postgres cannot remove an enum value.
UPDATE retention_session SET offer_kind = NULL WHERE offer_kind::text = 'CATALOG_OFFER';
DELETE FROM retention_offer WHERE kind::text = 'CATALOG_OFFER';

ALTER TABLE retention_offer DROP CONSTRAINT retention_offer_catalog_kind;
