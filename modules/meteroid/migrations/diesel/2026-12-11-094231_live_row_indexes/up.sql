SET LOCAL lock_timeout = '5s';

-- Signals read a tenant's live alert events (firing or dismissed); one event is written per
-- customer, definition and day, so the tenant's history grows daily and must not be scanned.
CREATE INDEX IF NOT EXISTS alert_event_tenant_live_idx
    ON alert_event (tenant_id, customer_id, alert_definition_id, fired_at DESC)
    WHERE customer_id IS NOT NULL AND status IN ('FIRING', 'ACKNOWLEDGED');

-- The dashboard sums a tenant's unpaid finalized invoices: only those rows, read from the index.
CREATE INDEX IF NOT EXISTS invoice_tenant_unpaid_idx
    ON invoice (tenant_id, currency) INCLUDE (total)
    WHERE status = 'FINALIZED' AND paid_at IS NULL;
