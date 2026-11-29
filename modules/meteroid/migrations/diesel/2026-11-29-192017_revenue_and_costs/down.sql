-- Reverts each section of up.sql, the last first.

-- ══ datev_export ══
DROP TABLE datev_debtor;
DROP TABLE datev_settings;

-- ══ revenue_recognition_followups ══
SELECT pgmq.unbind_topic('credit_note.voided', 'dogfooding_sync');
SELECT pgmq.unbind_topic('invoice.voided', 'dogfooding_sync');

CREATE OR REPLACE FUNCTION journal_posted_is_final() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' AND pg_trigger_depth() > 1 THEN
        RETURN OLD;
    END IF;
    IF TG_TABLE_NAME = 'journal_entry' THEN
        IF OLD.status = 'POSTED' THEN
            RAISE EXCEPTION 'posted journal entry % cannot change', OLD.id USING ERRCODE = 'check_violation';
        END IF;
    ELSIF EXISTS (SELECT 1 FROM journal_entry
                  WHERE id = coalesce(OLD.entry_id, NEW.entry_id) AND status = 'POSTED') THEN
        RAISE EXCEPTION 'lines of a posted journal entry cannot change' USING ERRCODE = 'check_violation';
    END IF;
    RETURN coalesce(NEW, OLD);
END $$;

ALTER TABLE journal_entry DROP COLUMN exported_at;

DROP TABLE revrec_contract_adjustment;

-- ══ payment_transaction_fee ══
DROP TABLE IF EXISTS payment_fee_capture;
ALTER TABLE payment_transaction
    DROP CONSTRAINT IF EXISTS payment_transaction_fee_complete,
    DROP COLUMN IF EXISTS fee_settled_at,
    DROP COLUMN IF EXISTS fee_source,
    DROP COLUMN IF EXISTS fee_details,
    DROP COLUMN IF EXISTS fee_currency,
    DROP COLUMN IF EXISTS fee_amount;
DROP TYPE IF EXISTS "PaymentFeeSourceEnum";

-- ══ unit_economics_settings ══
DROP TABLE IF EXISTS cost_projection_cursor;
DROP TABLE IF EXISTS payment_fee_rule;
DROP TABLE IF EXISTS cost_ratio;
DROP TABLE IF EXISTS cost_card_settings;

-- ══ rate_card_purpose ══
CREATE OR REPLACE FUNCTION price_rate_card_is_usable() RETURNS trigger AS
$$
DECLARE
    card rate_card;
BEGIN
    IF NOT (NEW.pricing ? 'RateCard') THEN
        RETURN NEW;
    END IF;
    SELECT * INTO card
    FROM rate_card
    WHERE id = (NEW.pricing -> 'RateCard' ->> 'rate_card_id')::uuid
      AND tenant_id = NEW.tenant_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'price % names no rate card of its tenant', NEW.id;
    END IF;
    IF card.credit_unit_id IS DISTINCT FROM NEW.credit_unit_id THEN
        RAISE EXCEPTION 'price % is not in the denomination of rate card %', NEW.id, card.code;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP INDEX rate_card_live_cost_per_metric;
ALTER TABLE rate_card DROP COLUMN purpose;
DROP TYPE "RateCardPurposeEnum";

-- ══ revenue_recognition_contracts ══
ALTER TABLE revrec_period DROP COLUMN contract_adjustment;
DROP TABLE revrec_contract;

-- ══ revenue_recognition_accrual ══
-- Postgres cannot drop enum values without rebuilding the type, so the value stays.
SELECT 1;

-- ══ revenue_recognition_journal ══
DROP TABLE journal_line;
DROP TABLE journal_entry;
DROP TABLE revrec_period;
DROP FUNCTION journal_posted_is_final();
DROP FUNCTION journal_entry_balanced();
DROP FUNCTION journal_lines_inserted();
DROP FUNCTION journal_lines_updated();
DROP FUNCTION journal_lines_deleted();
DROP TYPE "JournalEntryStatusEnum";
DROP TYPE "JournalEntryKindEnum";
DROP TYPE "RevrecPoolEnum";

-- ══ revenue_recognition_accounts ══
DROP TABLE revrec_settings;
DROP TABLE ledger_account_mapping;
DROP TABLE ledger_account;
DROP TYPE "RevrecPostingScopeEnum";
DROP TYPE "LedgerAccountRoleEnum";
ALTER TABLE product DROP CONSTRAINT product_id_tenant_key;
ALTER TABLE invoicing_entity DROP CONSTRAINT invoicing_entity_id_tenant_key;

-- ══ tenant_promotion ══
DROP TRIGGER trg_tenant_notify_deleted ON tenant;
DROP TRIGGER trg_tenant_notify_changed ON tenant;
DROP FUNCTION tenant_notify_changed();
ALTER TABLE tenant DROP COLUMN status_before_deletion;
ALTER TABLE tenant DROP COLUMN documents_as_production;
ALTER TABLE tenant DROP COLUMN legacy_invoices_production;
DROP TRIGGER trg_invoice_set_production_revenue ON invoice;
DROP FUNCTION invoice_set_production_revenue();
ALTER TABLE invoice DROP COLUMN production_revenue;
