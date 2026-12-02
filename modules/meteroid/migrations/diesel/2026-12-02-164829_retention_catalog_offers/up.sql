-- A cancel offer giving a catalog offer (ADR 0019): `offer_id` names it, with no coupon or plan.
SET LOCAL lock_timeout = '5s';

ALTER TYPE "RetentionOfferKindEnum" ADD VALUE IF NOT EXISTS 'CATALOG_OFFER';

-- Compared as text: an enum value added in this transaction can't be used in it.
ALTER TABLE retention_offer
    ADD CONSTRAINT retention_offer_catalog_kind
        CHECK (kind::text <> 'CATALOG_OFFER' OR offer_id IS NOT NULL);

-- The catalog offer a purchase link gives every purchase, in place of the plan's start offer; a
-- link applies its offer or its coupon, never both.
ALTER TABLE purchase_link ADD COLUMN IF NOT EXISTS offer_id UUID REFERENCES trial_offer (id);
CREATE INDEX IF NOT EXISTS idx_purchase_link_offer_id ON purchase_link (offer_id);
ALTER TABLE purchase_link
    ADD CONSTRAINT purchase_link_offer_or_coupon CHECK (offer_id IS NULL OR promotion_code IS NULL);

-- Finance › Exports: the invoices and credit notes register, AR aging and the payments register.
ALTER TYPE "BatchJobTypeEnum" ADD VALUE IF NOT EXISTS 'INVOICE_REGISTER_EXPORT';
ALTER TYPE "BatchJobTypeEnum" ADD VALUE IF NOT EXISTS 'AR_AGING_EXPORT';
ALTER TYPE "BatchJobTypeEnum" ADD VALUE IF NOT EXISTS 'PAYMENT_REGISTER_EXPORT';
