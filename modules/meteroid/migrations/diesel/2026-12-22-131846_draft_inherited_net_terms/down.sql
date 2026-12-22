SET LOCAL lock_timeout = '5s';

UPDATE invoice
SET net_terms = GREATEST(0, due_at::date - invoice_date)
WHERE status = 'DRAFT'
  AND due_date_overridden_at IS NOT NULL
  AND due_at IS NOT NULL;
