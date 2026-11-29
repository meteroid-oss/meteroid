-- Revenue a tenant counts (production revenue, tenant promotion), revenue recognition, cost
-- cards and unit economics, payment fees and the DATEV export.
SET LOCAL lock_timeout = '5s';

-- ══ tenant_promotion ══
-- Whether the invoice was finalized while its tenant was a production tenant, so a later
-- change of environment never rewrites revenue already counted. NULL: finalized before this column.
ALTER TABLE invoice ADD COLUMN production_revenue BOOLEAN;

CREATE FUNCTION invoice_set_production_revenue() RETURNS trigger AS $$
BEGIN
  IF TG_OP = 'UPDATE' AND OLD.finalized_at IS NOT NULL THEN
    NEW.production_revenue := OLD.production_revenue;
  ELSIF NEW.finalized_at IS NOT NULL THEN
    NEW.production_revenue := EXISTS (
      SELECT 1 FROM tenant t WHERE t.id = NEW.tenant_id AND t.environment = 'PRODUCTION'
    );
  ELSE
    NEW.production_revenue := NULL;
  END IF;
  RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_invoice_set_production_revenue
  BEFORE INSERT OR UPDATE OF finalized_at, production_revenue ON invoice
  FOR EACH ROW EXECUTE FUNCTION invoice_set_production_revenue();

-- Invoices finalized before `invoice.production_revenue` existed count as production revenue
-- when their tenant was a production tenant then, whatever it has become since.
ALTER TABLE tenant ADD COLUMN legacy_invoices_production BOOLEAN NOT NULL DEFAULT FALSE;

UPDATE tenant SET legacy_invoices_production = (environment = 'PRODUCTION');

-- Every tenant existing at the upgrade keeps the previous behaviour (first tenants were development
-- ones, some billing for real): no test mark on its documents and live credentials allowed, until
-- an admin turns it off. New tenants follow their environment. Logged at every startup.
ALTER TABLE tenant ADD COLUMN documents_as_production BOOLEAN NOT NULL DEFAULT FALSE;

UPDATE tenant SET documents_as_production = TRUE WHERE environment <> 'PRODUCTION';

-- A tenant restored within the deletion window comes back as it was (paused, archived).
ALTER TABLE tenant ADD COLUMN status_before_deletion "TenantStatusEnum";

-- Each process caches tenants and listens on this channel, so a change reaches every replica.
-- Activity stamps change often and are read stale anyway: they don't notify.
CREATE FUNCTION tenant_notify_changed() RETURNS trigger AS $$
BEGIN
  PERFORM pg_notify('meteroid_tenant_changed', COALESCE(NEW.id, OLD.id)::text);
  RETURN NULL;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_tenant_notify_changed
  AFTER UPDATE ON tenant
  FOR EACH ROW
  WHEN ((to_jsonb(OLD) - 'last_active_at' - 'updated_at') IS DISTINCT FROM (to_jsonb(NEW) - 'last_active_at' - 'updated_at'))
  EXECUTE FUNCTION tenant_notify_changed();

CREATE TRIGGER trg_tenant_notify_deleted
  AFTER DELETE ON tenant
  FOR EACH ROW EXECUTE FUNCTION tenant_notify_changed();

-- ══ revenue_recognition_accounts ══
-- Revenue recognition (EE module): the general ledger accounts of each invoicing entity, the account
-- each posting role goes to, and how the entity posts (ADR-0014).
CREATE TYPE "LedgerAccountRoleEnum" AS ENUM (
    'ACCOUNTS_RECEIVABLE',
    'UNBILLED_RECEIVABLE',
    'DEFERRED_REVENUE',
    'REVENUE',
    'CREDIT_LIABILITY',
    'BREAKAGE_REVENUE',
    'CONTRA_REVENUE',
    'DISPUTE_LOSS',
    'TAX_PAYABLE',
    'CASH_CLEARING',
    'BILLING_CLEARING',
    'BAD_DEBT',
    'FX_GAIN',
    'FX_LOSS',
    'ROUNDING',
    'OPENING_BALANCE'
);
CREATE TYPE "RevrecPostingScopeEnum" AS ENUM ('DOCUMENTS', 'REVENUE', 'FULL');

-- Targets of the composite foreign keys that keep each row inside its entity's tenant.
ALTER TABLE invoicing_entity ADD CONSTRAINT invoicing_entity_id_tenant_key UNIQUE (id, tenant_id);
ALTER TABLE product ADD CONSTRAINT product_id_tenant_key UNIQUE (id, tenant_id);

CREATE TABLE ledger_account (
    id                  UUID PRIMARY KEY,
    tenant_id           UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    invoicing_entity_id UUID        NOT NULL REFERENCES invoicing_entity (id) ON DELETE CASCADE,
    code                TEXT        NOT NULL CHECK (length(code) BETWEEN 1 AND 40 AND code = btrim(code)),
    name                TEXT        NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    archived_at         TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT ledger_account_entity_key UNIQUE (id, invoicing_entity_id),
    CONSTRAINT ledger_account_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX ledger_account_code_key ON ledger_account (invoicing_entity_id, code) WHERE archived_at IS NULL;
CREATE INDEX ledger_account_tenant_idx ON ledger_account (tenant_id, invoicing_entity_id);

-- The account a role posts to, and a product's own deferred revenue account. A product's own revenue
-- account is its `product_accounting.ledger_account_code`, matched to the chart by code.
CREATE TABLE ledger_account_mapping (
    id                  UUID PRIMARY KEY,
    tenant_id           UUID                    NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    invoicing_entity_id UUID                    NOT NULL REFERENCES invoicing_entity (id) ON DELETE CASCADE,
    role                "LedgerAccountRoleEnum" NOT NULL,
    product_id          UUID REFERENCES product (id) ON DELETE CASCADE,
    ledger_account_id   UUID                    NOT NULL,
    updated_at          TIMESTAMPTZ             NOT NULL DEFAULT now(),
    CONSTRAINT ledger_account_mapping_account_fkey FOREIGN KEY (ledger_account_id, invoicing_entity_id)
        REFERENCES ledger_account (id, invoicing_entity_id) ON DELETE RESTRICT,
    CONSTRAINT ledger_account_mapping_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE,
    CONSTRAINT ledger_account_mapping_product_tenant_fkey FOREIGN KEY (product_id, tenant_id)
        REFERENCES product (id, tenant_id) ON DELETE CASCADE,
    CONSTRAINT ledger_account_mapping_product_role
        CHECK (product_id IS NULL OR role = 'DEFERRED_REVENUE')
);
CREATE UNIQUE INDEX ledger_account_mapping_key
    ON ledger_account_mapping (invoicing_entity_id, role, product_id) NULLS NOT DISTINCT;
CREATE INDEX ledger_account_mapping_account_idx ON ledger_account_mapping (ledger_account_id);

-- An unset posting scope was never chosen: nothing posts until it is. Periods are months, so the
-- books start on the first day of one.
CREATE TABLE revrec_settings (
    invoicing_entity_id   UUID PRIMARY KEY REFERENCES invoicing_entity (id) ON DELETE CASCADE,
    tenant_id             UUID                     NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    posting_scope         "RevrecPostingScopeEnum",
    accrue_unbilled_usage BOOLEAN                  NOT NULL DEFAULT TRUE,
    cutover_date          DATE CHECK (extract(day FROM cutover_date) = 1 AND cutover_date >= DATE '2000-01-01'),
    updated_at            TIMESTAMPTZ              NOT NULL DEFAULT now(),
    CONSTRAINT revrec_settings_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE
);
CREATE INDEX revrec_settings_tenant_idx ON revrec_settings (tenant_id);

-- ══ revenue_recognition_journal ══
-- Revenue recognition journals (ADR-0014 §2, §5): the months an entity closed, and the entries a
-- close posts. Posted entries never change, and every entry balances in the functional currency.
CREATE TYPE "RevrecPoolEnum" AS ENUM ('CONTRACT', 'CREDIT', 'RECEIVABLE', 'MANUAL');
CREATE TYPE "JournalEntryKindEnum" AS ENUM ('OPENING', 'CLOSE', 'MANUAL');
CREATE TYPE "JournalEntryStatusEnum" AS ENUM ('DRAFT', 'POSTED');

CREATE TABLE revrec_period (
    invoicing_entity_id UUID        NOT NULL,
    tenant_id           UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    month               DATE        NOT NULL CHECK (extract(day FROM month) = 1),
    closed_at           TIMESTAMPTZ NOT NULL DEFAULT now(),
    closed_by           UUID,
    PRIMARY KEY (invoicing_entity_id, month),
    CONSTRAINT revrec_period_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE
);

CREATE TABLE journal_entry (
    id                  UUID PRIMARY KEY,
    tenant_id           UUID                     NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    invoicing_entity_id UUID                     NOT NULL,
    period              DATE                     NOT NULL CHECK (extract(day FROM period) = 1),
    kind                "JournalEntryKindEnum"   NOT NULL,
    status              "JournalEntryStatusEnum" NOT NULL DEFAULT 'DRAFT',
    posting_date        DATE                     NOT NULL,
    functional_currency TEXT                     NOT NULL,
    memo                TEXT                     NOT NULL DEFAULT '' CHECK (length(memo) <= 500),
    created_by          UUID,
    approved_by         UUID,
    created_at          TIMESTAMPTZ              NOT NULL DEFAULT now(),
    posted_at           TIMESTAMPTZ,
    CONSTRAINT journal_entry_posted_at CHECK ((status = 'POSTED') = (posted_at IS NOT NULL)),
    -- A manual entry posts once someone other than its author approved it.
    CONSTRAINT journal_entry_four_eyes CHECK (
        kind <> 'MANUAL' OR status <> 'POSTED'
        OR (approved_by IS NOT NULL AND created_by IS NOT NULL AND approved_by <> created_by)
    ),
    CONSTRAINT journal_entry_manual_memo CHECK (kind <> 'MANUAL' OR length(btrim(memo)) > 0),
    CONSTRAINT journal_entry_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE
);
CREATE INDEX journal_entry_entity_idx ON journal_entry (invoicing_entity_id, period);
CREATE UNIQUE INDEX journal_entry_one_draft ON journal_entry (invoicing_entity_id, period, kind)
    WHERE status = 'DRAFT' AND kind <> 'MANUAL';

-- A line keeps the position it moved (customer, currency, pool, contract or invoice, product) so the
-- next close knows what was posted; a manual line has none. Customers are not referenced: the books
-- outlive them.
CREATE TABLE journal_line (
    id                  UUID PRIMARY KEY,
    entry_id            UUID                    NOT NULL REFERENCES journal_entry (id) ON DELETE CASCADE,
    invoicing_entity_id UUID                    NOT NULL,
    ledger_account_id   UUID                    NOT NULL,
    role                "LedgerAccountRoleEnum",
    customer_id         UUID,
    currency            TEXT                    NOT NULL,
    pool                "RevrecPoolEnum"        NOT NULL,
    contract_id         UUID,
    product_id          UUID,
    amount              BIGINT                  NOT NULL,
    functional_amount   BIGINT                  NOT NULL,
    CONSTRAINT journal_line_account_fkey FOREIGN KEY (ledger_account_id, invoicing_entity_id)
        REFERENCES ledger_account (id, invoicing_entity_id) ON DELETE RESTRICT,
    CONSTRAINT journal_line_pool CHECK (
        (pool <> 'CONTRACT' OR contract_id IS NOT NULL) AND (pool <> 'CREDIT' OR contract_id IS NULL)
        AND ((pool = 'MANUAL') = (customer_id IS NULL)) AND (pool = 'MANUAL' OR role IS NOT NULL)
    )
);
CREATE INDEX journal_line_entry_idx ON journal_line (entry_id);
CREATE INDEX journal_line_position_idx ON journal_line (invoicing_entity_id, customer_id);

-- Every entry balances at commit. Each statement on lines queues one deferred check per entry it
-- touched (through a no-op update of the draft entry), so an entry of n lines costs O(n), not O(n²).
CREATE FUNCTION journal_entry_balanced() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    total NUMERIC;
BEGIN
    SELECT coalesce(sum(functional_amount), 0) INTO total FROM journal_line WHERE entry_id = NEW.id;
    IF total <> 0 THEN
        RAISE EXCEPTION 'journal entry % does not balance (%)', NEW.id, total USING ERRCODE = 'check_violation';
    END IF;
    RETURN NULL;
END $$;
CREATE CONSTRAINT TRIGGER journal_entry_balanced
    AFTER INSERT OR UPDATE ON journal_entry
    DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION journal_entry_balanced();

CREATE FUNCTION journal_lines_inserted() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE journal_entry SET status = status
    WHERE status = 'DRAFT' AND id IN (SELECT DISTINCT entry_id FROM new_lines);
    RETURN NULL;
END $$;
CREATE FUNCTION journal_lines_updated() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE journal_entry SET status = status
    WHERE status = 'DRAFT'
      AND id IN (SELECT entry_id FROM new_lines UNION SELECT entry_id FROM old_lines);
    RETURN NULL;
END $$;
-- A cascade (depth > 1) deletes the entry with its lines: nothing is left to check.
CREATE FUNCTION journal_lines_deleted() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF pg_trigger_depth() > 1 THEN
        RETURN NULL;
    END IF;
    UPDATE journal_entry SET status = status
    WHERE status = 'DRAFT' AND id IN (SELECT DISTINCT entry_id FROM old_lines);
    RETURN NULL;
END $$;
CREATE TRIGGER journal_line_inserted AFTER INSERT ON journal_line
    REFERENCING NEW TABLE AS new_lines FOR EACH STATEMENT EXECUTE FUNCTION journal_lines_inserted();
CREATE TRIGGER journal_line_updated AFTER UPDATE ON journal_line
    REFERENCING OLD TABLE AS old_lines NEW TABLE AS new_lines
    FOR EACH STATEMENT EXECUTE FUNCTION journal_lines_updated();
CREATE TRIGGER journal_line_deleted AFTER DELETE ON journal_line
    REFERENCING OLD TABLE AS old_lines FOR EACH STATEMENT EXECUTE FUNCTION journal_lines_deleted();

-- Deleting the tenant or the entity still cascades (a trigger deeper than the statement).
CREATE FUNCTION journal_posted_is_final() RETURNS trigger LANGUAGE plpgsql AS $$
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
CREATE TRIGGER journal_entry_final BEFORE UPDATE OR DELETE ON journal_entry
    FOR EACH ROW EXECUTE FUNCTION journal_posted_is_final();
CREATE TRIGGER journal_line_final BEFORE INSERT OR UPDATE OR DELETE ON journal_line
    FOR EACH ROW EXECUTE FUNCTION journal_posted_is_final();

-- ══ revenue_recognition_accrual ══
-- The month-end accrual of unbilled usage, and its reversal on the next month's first day (ADR-0014 §4).
ALTER TYPE "JournalEntryKindEnum" ADD VALUE IF NOT EXISTS 'ACCRUAL';

-- ══ revenue_recognition_contracts ══
-- Contract terms (ADR-0014 §4): the revisions of a committed subscription's fixed consideration, per
-- product, each written by the close that first saw it. A modification adds a revision, recognized
-- prospectively from its date on top of what the earlier ones recognized before it (`carried`).
CREATE TABLE revrec_contract (
    id                  UUID PRIMARY KEY,
    tenant_id           UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    invoicing_entity_id UUID        NOT NULL,
    subscription_id     UUID        NOT NULL,
    product_id          UUID,
    currency            TEXT        NOT NULL,
    effective_from      DATE        NOT NULL,
    term_end            DATE        NOT NULL,
    scheduled           BIGINT      NOT NULL,
    carried             BIGINT      NOT NULL,
    period              DATE        NOT NULL CHECK (extract(day FROM period) = 1),
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT revrec_contract_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE
);
CREATE INDEX revrec_contract_subscription_idx ON revrec_contract (invoicing_entity_id, subscription_id);

-- What the books' revenue differs from Intelligence's by through the month: the contracts' straight-lining.
ALTER TABLE revrec_period ADD COLUMN contract_adjustment BIGINT NOT NULL DEFAULT 0;

-- ══ rate_card_purpose ══
-- What a card's rates are: the prices plans charge, or what the usage costs the tenant (a cost
-- book). A cost card is never referenced by a price, and a metric has at most one live.
CREATE TYPE "RateCardPurposeEnum" AS ENUM ('PRICE', 'COST');

ALTER TABLE rate_card
    ADD COLUMN purpose "RateCardPurposeEnum" NOT NULL DEFAULT 'PRICE';

CREATE UNIQUE INDEX rate_card_live_cost_per_metric
    ON rate_card (tenant_id, metric_id)
    WHERE purpose = 'COST' AND archived_at IS NULL;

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
    IF card.purpose = 'COST' THEN
        RAISE EXCEPTION 'price % names cost card %: a cost card never prices', NEW.id, card.code;
    END IF;
    IF card.credit_unit_id IS DISTINCT FROM NEW.credit_unit_id THEN
        RAISE EXCEPTION 'price % is not in the denomination of rate card %', NEW.id, card.code;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

-- ══ unit_economics_settings ══
-- Unit economics (ADR-0018): what only cost cards need, the fallbacks when no card costs a
-- metric (a ratio of revenue) or no provider reports a fee (a fee rule), and where the cost
-- projection of each card stands. Enterprise tables: core never reads or writes them.

CREATE TABLE cost_card_settings
(
    rate_card_id                UUID PRIMARY KEY REFERENCES rate_card (id) ON DELETE CASCADE,
    tenant_id                   UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    -- The one currency the card's costs are in; entries in other currencies are ignored.
    cost_currency               TEXT        NOT NULL,
    -- Usage the card does not price is costed from what its events report, net of the book.
    reported_amount_property    TEXT,
    reported_currency_property  TEXT,
    reported_default_currency   TEXT,
    reported_group_by           TEXT[]      NOT NULL DEFAULT '{}',
    -- The metric whose revenue the cost is set against; the card's own when NULL.
    attributed_metric_id        UUID REFERENCES billable_metric (id),
    updated_at                  TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK ((reported_amount_property IS NULL) = (reported_default_currency IS NULL))
);
CREATE INDEX cost_card_settings_tenant ON cost_card_settings (tenant_id);

-- Every cost card made before this table is an AI card: costed from `cost_reported` by model.
INSERT INTO cost_card_settings (rate_card_id, tenant_id, cost_currency, reported_amount_property,
                                reported_currency_property, reported_default_currency,
                                reported_group_by)
SELECT rc.id,
       rc.tenant_id,
       COALESCE((SELECT min(e.currency) FROM rate_card_entry e WHERE e.rate_card_id = rc.id), 'USD'),
       'cost_reported',
       'cost_currency',
       'USD',
       ARRAY ['model']
FROM rate_card rc
WHERE rc.purpose = 'COST';

-- Cost as a share of revenue, for revenue whose metric no cost card costs that day. A NULL
-- metric is the tenant default.
CREATE TABLE cost_ratio
(
    id             UUID PRIMARY KEY,
    tenant_id      UUID           NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    metric_id      UUID REFERENCES billable_metric (id) ON DELETE CASCADE,
    ratio          NUMERIC(10, 6) NOT NULL CHECK (ratio >= 0 AND ratio <= 10),
    effective_from DATE           NOT NULL,
    created_at     TIMESTAMPTZ    NOT NULL DEFAULT now(),
    archived_at    TIMESTAMPTZ
);
CREATE UNIQUE INDEX cost_ratio_live ON cost_ratio (tenant_id,
                                                  COALESCE(metric_id, '00000000-0000-0000-0000-000000000000'),
                                                  effective_from) WHERE archived_at IS NULL;

-- An estimated payment fee: basis points of the amount plus a fixed fee, for one connector or
-- all of them. Without a rule a fee is unknown, never a default.
CREATE TABLE payment_fee_rule
(
    id             UUID PRIMARY KEY,
    tenant_id      UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    connector_id   UUID REFERENCES connector (id) ON DELETE CASCADE,
    bps            INTEGER     NOT NULL CHECK (bps BETWEEN 0 AND 10000),
    fixed_minor    BIGINT      NOT NULL DEFAULT 0 CHECK (fixed_minor >= 0),
    fixed_currency TEXT,
    effective_from DATE        NOT NULL,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    archived_at    TIMESTAMPTZ,
    CHECK (fixed_minor = 0 OR fixed_currency IS NOT NULL)
);
CREATE UNIQUE INDEX payment_fee_rule_live ON payment_fee_rule (tenant_id,
                                                              COALESCE(connector_id, '00000000-0000-0000-0000-000000000000'),
                                                              effective_from) WHERE archived_at IS NULL;

-- Through which day a card's costs are projected, and from which day a backdated rate change
-- asks them to be projected again.
CREATE TABLE cost_projection_cursor
(
    rate_card_id      UUID PRIMARY KEY REFERENCES rate_card (id) ON DELETE CASCADE,
    tenant_id         UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    projected_through DATE,
    dirty_from        DATE,
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ══ payment_transaction_fee ══
-- What a payment cost the tenant in provider fees. In the settlement currency when the provider
-- reports it (PROVIDER), in the charge currency when a tenant's fee rule estimates it
-- (ESTIMATED); NULL while unknown. Core never writes these columns: an Enterprise sweep does,
-- outside the payment path.
CREATE TYPE "PaymentFeeSourceEnum" AS ENUM ('PROVIDER', 'ESTIMATED');

ALTER TABLE payment_transaction
    ADD COLUMN fee_amount     BIGINT,
    ADD COLUMN fee_currency   TEXT,
    ADD COLUMN fee_details    JSONB,
    ADD COLUMN fee_source     "PaymentFeeSourceEnum",
    ADD COLUMN fee_settled_at TIMESTAMPTZ;
-- Every existing row has the new columns NULL, so it holds; validated apart from the ADD (D3).
ALTER TABLE payment_transaction
    ADD CONSTRAINT payment_transaction_fee_complete
        CHECK ((fee_amount IS NULL) = (fee_source IS NULL) AND (fee_amount IS NULL) = (fee_currency IS NULL))
        NOT VALID;
ALTER TABLE payment_transaction VALIDATE CONSTRAINT payment_transaction_fee_complete;

-- The sweep's queue: a settled payment whose provider fee is still to read, and when to retry.
CREATE TABLE payment_fee_capture
(
    payment_transaction_id UUID PRIMARY KEY REFERENCES payment_transaction (id) ON DELETE CASCADE,
    tenant_id              UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    attempts               SMALLINT    NOT NULL DEFAULT 0,
    next_attempt_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_error             TEXT
);
CREATE INDEX payment_fee_capture_due ON payment_fee_capture (next_attempt_at);

-- ══ revenue_recognition_followups ══
-- The contract adjustment of each contract product through a closed month, in the transaction and
-- the functional currency: a later close converts only what it adds (ADR-0014 §4 Currency).
CREATE TABLE revrec_contract_adjustment (
    id                  UUID PRIMARY KEY,
    tenant_id           UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    invoicing_entity_id UUID        NOT NULL,
    subscription_id     UUID        NOT NULL,
    product_id          UUID,
    through             DATE        NOT NULL,
    amount              BIGINT      NOT NULL,
    functional_amount   BIGINT      NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT revrec_contract_adjustment_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX revrec_contract_adjustment_key
    ON revrec_contract_adjustment (invoicing_entity_id, subscription_id, product_id, through) NULLS NOT DISTINCT;

-- When an export first carried a posted entry (ADR-0014 §3): the one thing a posted entry can
-- still take, once.
ALTER TABLE journal_entry ADD COLUMN exported_at TIMESTAMPTZ;

CREATE OR REPLACE FUNCTION journal_posted_is_final() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'DELETE' AND pg_trigger_depth() > 1 THEN
        RETURN OLD;
    END IF;
    IF TG_TABLE_NAME = 'journal_entry' THEN
        IF TG_OP = 'UPDATE' AND OLD.exported_at IS NULL AND NEW.exported_at IS NOT NULL
           AND to_jsonb(NEW) - 'exported_at' = to_jsonb(OLD) - 'exported_at' THEN
            RETURN NEW;
        END IF;
        IF OLD.status = 'POSTED' THEN
            RAISE EXCEPTION 'posted journal entry % cannot change', OLD.id USING ERRCODE = 'check_violation';
        END IF;
    ELSIF EXISTS (SELECT 1 FROM journal_entry
                  WHERE id = coalesce(OLD.entry_id, NEW.entry_id) AND status = 'POSTED') THEN
        RAISE EXCEPTION 'lines of a posted journal entry cannot change' USING ERRCODE = 'check_violation';
    END IF;
    RETURN coalesce(NEW, OLD);
END $$;

-- Deferrals only (ADR-0014 §3): invoices, cash and tax reach the ledger through a document export
-- (DATEV); the journals move what is billed and not earned between revenue and deferred revenue.
ALTER TYPE "RevrecPostingScopeEnum" ADD VALUE IF NOT EXISTS 'DEFERRALS';

-- Licence and dogfooding revenue: a void reverses what is left of its invoice, and a voided credit
-- note gives back what it took, so the revenue sync hears of both.
SELECT pgmq.bind_topic('invoice.voided', 'dogfooding_sync');
SELECT pgmq.bind_topic('credit_note.voided', 'dogfooding_sync');

-- ══ datev_export ══
-- DATEV export (EE module): each invoicing entity's DATEV client and the account number each of its
-- customers books on there. Numbers are never reused: a tax adviser's books already carry them.
CREATE TABLE datev_settings (
    invoicing_entity_id UUID PRIMARY KEY REFERENCES invoicing_entity (id) ON DELETE CASCADE,
    tenant_id           UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    config              JSONB       NOT NULL,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT datev_settings_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE
);
CREATE INDEX datev_settings_tenant_idx ON datev_settings (tenant_id);

CREATE TABLE datev_debtor (
    invoicing_entity_id UUID        NOT NULL REFERENCES invoicing_entity (id) ON DELETE CASCADE,
    customer_id         UUID        NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    tenant_id           UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    account             BIGINT      NOT NULL CHECK (account > 0),
    created_at          TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (invoicing_entity_id, customer_id),
    CONSTRAINT datev_debtor_account_key UNIQUE (invoicing_entity_id, account),
    CONSTRAINT datev_debtor_entity_tenant_fkey FOREIGN KEY (invoicing_entity_id, tenant_id)
        REFERENCES invoicing_entity (id, tenant_id) ON DELETE CASCADE
);
CREATE INDEX datev_debtor_tenant_idx ON datev_debtor (tenant_id);
