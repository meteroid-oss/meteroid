UPDATE email_kind_audience
SET kind = CASE kind WHEN 'spend_limit_threshold' THEN 'budget_threshold' ELSE 'budget_exceeded' END
WHERE kind IN ('spend_limit_threshold', 'spend_limit_reached');

UPDATE invoicing_entity_email_settings
SET disabled_kinds = array_replace(
        array_replace(disabled_kinds, 'spend_limit_threshold', 'budget_threshold'),
        'spend_limit_reached', 'budget_exceeded')
WHERE disabled_kinds && ARRAY['spend_limit_threshold', 'spend_limit_reached'];

UPDATE webhook_out_endpoint
SET event_types = array_remove(
        array_replace(
            array_replace(event_types, 'spend_limit.threshold_reached', 'budget.threshold_reached'),
            'spend_limit.reached', 'budget.exceeded'),
        'spend_limit.cleared')
WHERE event_types && ARRAY['spend_limit.threshold_reached', 'spend_limit.reached', 'spend_limit.cleared'];

ALTER TABLE invoicing_entity DROP COLUMN portal_spend_limit_stops;
ALTER TABLE invoicing_entity RENAME COLUMN portal_spend_limits_enabled TO portal_budgets_enabled;

DELETE FROM usage_alert_state WHERE monitor_id IN (SELECT id FROM spend_limit);
DELETE FROM usage_monitor_state WHERE monitor_kind = 'spend_limit';
ALTER TABLE usage_monitor_state
    DROP CONSTRAINT usage_monitor_state_monitor_kind_check,
    ADD CONSTRAINT usage_monitor_state_monitor_kind_check
        CHECK (monitor_kind IN ('entitlement', 'budget', 'heartbeat'));

DROP INDEX spend_limit_live_idx;
DELETE FROM spend_limit a USING spend_limit b
WHERE a.archived_at IS NULL AND b.archived_at IS NULL
  AND a.customer_id = b.customer_id AND a.currency = b.currency
  AND a.set_by = 'TENANT' AND b.set_by = 'CUSTOMER';
ALTER TABLE spend_limit DROP COLUMN notify_customer;
ALTER TABLE spend_limit RENAME COLUMN set_by TO created_by;
ALTER TYPE "SpendLimitSetByEnum" RENAME TO "BudgetAuthorEnum";
ALTER TABLE spend_limit RENAME COLUMN action TO behavior;
ALTER TYPE "SpendLimitActionEnum" RENAME VALUE 'NOTIFY' TO 'SOFT';
ALTER TYPE "SpendLimitActionEnum" RENAME VALUE 'STOP' TO 'HARD';
ALTER TYPE "SpendLimitActionEnum" RENAME TO "BudgetBehaviorEnum";

ALTER TABLE spend_limit DROP CONSTRAINT spend_limit_iso_currency;
ALTER TABLE spend_limit RENAME CONSTRAINT spend_limit_amount_minor_check TO customer_budget_amount_minor_check;
ALTER TABLE spend_limit RENAME CONSTRAINT spend_limit_currency_check TO customer_budget_currency_check;
ALTER TABLE spend_limit RENAME CONSTRAINT spend_limit_customer_id_fkey TO customer_budget_customer_id_fkey;
ALTER TABLE spend_limit RENAME CONSTRAINT spend_limit_tenant_id_fkey TO customer_budget_tenant_id_fkey;
ALTER INDEX spend_limit_tenant_idx RENAME TO customer_budget_tenant_idx;
ALTER INDEX spend_limit_pkey RENAME TO customer_budget_pkey;
ALTER TABLE spend_limit RENAME TO customer_budget;
ALTER TABLE customer_budget
    ADD COLUMN credit_unit_id UUID,
    ADD COLUMN subscription_id UUID REFERENCES subscription (id) ON DELETE CASCADE,
    ADD CONSTRAINT customer_budget_credit_unit_fk
        FOREIGN KEY (tenant_id, credit_unit_id, currency) REFERENCES credit_unit (tenant_id, id, code);
CREATE UNIQUE INDEX customer_budget_live_currency_idx
    ON customer_budget (customer_id, currency, subscription_id) NULLS NOT DISTINCT
    WHERE archived_at IS NULL;
CREATE INDEX customer_budget_subscription_idx ON customer_budget (subscription_id)
    WHERE subscription_id IS NOT NULL;
