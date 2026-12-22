SET LOCAL lock_timeout = '5s';

-- Set when an operator overrode the invoice's due date: it keeps that date when issued, its net
-- terms counted to it (R-218). Null: due its net terms after the day it is issued.
ALTER TABLE invoice ADD COLUMN IF NOT EXISTS due_date_overridden_at TIMESTAMP;

-- Drafts only: issued invoices keep what they were issued with.
-- A draft due on another day than its invoice date plus its net terms had its due date
-- overridden. It keeps that date, and states the terms counted to it: from its invoice date, which
-- the app recounts from the issue day when it shows or issues the draft. A date before the
-- invoice date is due on receipt.
UPDATE invoice
SET due_date_overridden_at = now() AT TIME ZONE 'UTC',
    due_at = GREATEST(due_at::date, invoice_date)::timestamp,
    net_terms = GREATEST(0, due_at::date - invoice_date)
WHERE status = 'DRAFT'
  AND consolidated_into_invoice_id IS NULL
  AND due_at IS NOT NULL
  AND due_at::date <> invoice_date + net_terms;

-- A draft with no due date is due its net terms after its invoice date.
UPDATE invoice
SET due_at = (invoice_date + net_terms)::timestamp
WHERE status = 'DRAFT'
  AND due_at IS NULL;
