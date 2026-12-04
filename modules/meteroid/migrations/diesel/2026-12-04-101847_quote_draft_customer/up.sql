SET LOCAL lock_timeout = '5s';

-- A quote not created yet keeps one draft per customer, offered again when the customer is picked.
ALTER TABLE quote_draft ADD COLUMN customer_id UUID REFERENCES customer(id) ON DELETE CASCADE;
CREATE UNIQUE INDEX quote_draft_customer_idx ON quote_draft (tenant_id, customer_id)
    WHERE quote_id IS NULL AND customer_id IS NOT NULL;
