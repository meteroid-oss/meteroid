SET LOCAL lock_timeout = '5s';

-- Why a draft could not be issued, kept until it is (the row is then deleted).
CREATE TABLE invoice_finalize_failure
(
    invoice_id      UUID PRIMARY KEY REFERENCES invoice (id) ON DELETE CASCADE,
    tenant_id       UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    reason          TEXT        NOT NULL CHECK (reason IN ('OTHER', 'USAGE', 'TAX', 'CREDIT')),
    error           TEXT        NOT NULL,
    attempts        INT         NOT NULL DEFAULT 1,
    first_failed_at TIMESTAMPTZ NOT NULL,
    last_failed_at  TIMESTAMPTZ NOT NULL
);

CREATE INDEX invoice_finalize_failure_tenant_idx ON invoice_finalize_failure (tenant_id);

-- Home's reads, built in the transaction: the open-invoice index covers only unpaid finalized
-- invoices, and payments and cancellations are a few rows per customer.
CREATE INDEX invoice_open_due_idx ON invoice (tenant_id, due_at)
    WHERE status = 'FINALIZED' AND payment_status IN ('UNPAID', 'PARTIALLY_PAID', 'ERRORED')
      AND consolidated_into_invoice_id IS NULL;
CREATE INDEX payment_transaction_tenant_processed_idx ON payment_transaction (tenant_id, processed_at)
    WHERE processed_at IS NOT NULL;
CREATE INDEX subscription_ending_cancel_idx ON subscription_ending (tenant_id, at) WHERE kind = 'CANCEL';

-- How the customer was created, written with it and never changed: the motion is inferred from it
-- when none is recorded. Customers created before it have none, and read as unknown.
ALTER TABLE customer_acquisition
    ADD COLUMN IF NOT EXISTS created_via TEXT CHECK (created_via IN ('API', 'CHECKOUT', 'IMPORT', 'APP'));

-- A price card's source prices as last approved, in the source's own format: its sync prices the
-- card from them, and holds the source's later changes as pending until a user approves them.
CREATE TABLE rate_card_sync_approval
(
    rate_card_id    UUID PRIMARY KEY REFERENCES rate_card_sync (rate_card_id) ON DELETE CASCADE,
    tenant_id       UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    source_rates    JSONB       NOT NULL,
    source_version  TEXT        NOT NULL,
    approved_at     TIMESTAMPTZ NOT NULL,
    -- The user who approved; none when the sync took the source as it was.
    approved_by     UUID,
    -- Since when the source differs from what was approved, and the version it was last seen at.
    pending_since   TIMESTAMPTZ,
    pending_version TEXT
);

CREATE INDEX rate_card_sync_approval_tenant_idx ON rate_card_sync_approval (tenant_id);

-- Cost categories (ADR-0018): every cost reports under one, so margin reads by category. Cost of
-- revenue counts in gross margin, operating costs in contribution margin only. `code` keys the
-- defaults; Payment processing holds every payment fee and stays as it is.
CREATE TABLE IF NOT EXISTS cost_category
(
    id          UUID PRIMARY KEY,
    tenant_id   UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    name        TEXT        NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 64),
    kind        TEXT        NOT NULL CHECK (kind IN ('COST_OF_REVENUE', 'OPERATING')),
    code        TEXT CHECK (code IN ('INFRASTRUCTURE', 'AI_MODELS', 'PAYMENT_PROCESSING', 'SUPPORT',
                                     'SALES_COMMISSIONS', 'OTHER')),
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    archived_at TIMESTAMPTZ,
    CHECK (code IS DISTINCT FROM 'PAYMENT_PROCESSING'
        OR (name = 'Payment processing' AND kind = 'COST_OF_REVENUE' AND archived_at IS NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS cost_category_code ON cost_category (tenant_id, code) WHERE code IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS cost_category_live_name ON cost_category (tenant_id, lower(btrim(name)))
    WHERE archived_at IS NULL;

-- The defaults of the tenants with costs already; the others get theirs on first use.
INSERT INTO cost_category (id, tenant_id, name, kind, code)
SELECT gen_random_uuid(), t.tenant_id, d.name, d.kind, d.code
FROM (SELECT tenant_id FROM rate_card WHERE purpose = 'COST'
      UNION
      SELECT tenant_id FROM cost_ratio) t
         CROSS JOIN (VALUES ('Infrastructure', 'COST_OF_REVENUE', 'INFRASTRUCTURE'),
                            ('AI models', 'COST_OF_REVENUE', 'AI_MODELS'),
                            ('Payment processing', 'COST_OF_REVENUE', 'PAYMENT_PROCESSING'),
                            ('Support', 'COST_OF_REVENUE', 'SUPPORT'),
                            ('Sales commissions', 'OPERATING', 'SALES_COMMISSIONS'),
                            ('Other', 'COST_OF_REVENUE', 'OTHER')) AS d (name, kind, code)
ON CONFLICT DO NOTHING;

-- NULL (a row an older release wrote) reads as its default: AI models for a card keyed by
-- `model`, Infrastructure for another card, Other for a ratio.
ALTER TABLE cost_card_settings
    ADD COLUMN IF NOT EXISTS category_id UUID REFERENCES cost_category (id);
ALTER TABLE cost_ratio
    ADD COLUMN IF NOT EXISTS category_id UUID REFERENCES cost_category (id);

UPDATE cost_card_settings s
SET category_id = c.id
FROM rate_card rc,
     cost_category c
WHERE rc.id = s.rate_card_id
  AND c.tenant_id = s.tenant_id
  AND c.code = CASE WHEN 'model' = ANY (rc.dimensions) THEN 'AI_MODELS' ELSE 'INFRASTRUCTURE' END
  AND s.category_id IS NULL;

UPDATE cost_ratio r
SET category_id = c.id
FROM cost_category c
WHERE c.tenant_id = r.tenant_id
  AND c.code = 'OTHER'
  AND r.category_id IS NULL;
