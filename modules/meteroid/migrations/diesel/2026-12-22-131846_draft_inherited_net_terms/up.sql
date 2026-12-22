SET LOCAL lock_timeout = '5s';

-- A draft stores its inherited net terms, so clearing an overridden due date can go back to them;
-- the terms it states are counted to its due date (R-218). Overridden drafts stored the counted
-- terms: their inherited terms are found again where they were created from, a correction's parent,
-- a consolidated invoice's members, a subscription invoice's subscription, else the invoicing
-- entity. Their due dates do not change, and issued invoices keep the terms they state.
UPDATE invoice i
SET net_terms = COALESCE(
    (SELECT p.net_terms
     FROM invoice p
     WHERE p.id = i.parent_invoice_id),
    (SELECT c.net_terms
     FROM invoice c
     WHERE c.consolidated_into_invoice_id = i.id
     LIMIT 1),
    (SELECT s.net_terms
     FROM subscription s
     WHERE s.id = i.subscription_id
       AND i.invoice_type <> 'ONE_OFF'),
    (SELECT e.net_terms
     FROM invoicing_entity e
     WHERE e.id = i.invoicing_entity_id)
)
WHERE i.status = 'DRAFT'
  AND i.due_date_overridden_at IS NOT NULL;
