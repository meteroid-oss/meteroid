SET LOCAL lock_timeout = '5s';

-- Budgets become spend limits: customer-wide, in a currency, alerting only. Meteroid no longer
-- denies a check for them; `action` records what their owner wants at the limit.
DELETE FROM usage_alert_state
WHERE monitor_id IN (SELECT id FROM customer_budget);
DELETE FROM usage_monitor_state WHERE monitor_kind = 'budget';
ALTER TABLE usage_monitor_state
    DROP CONSTRAINT usage_monitor_state_monitor_kind_check,
    ADD CONSTRAINT usage_monitor_state_monitor_kind_check
        CHECK (monitor_kind IN ('entitlement', 'spend_limit', 'heartbeat'));

DELETE FROM customer_budget WHERE subscription_id IS NOT NULL OR credit_unit_id IS NOT NULL;
DROP INDEX customer_budget_live_currency_idx;
DROP INDEX customer_budget_subscription_idx;
ALTER TABLE customer_budget
    DROP CONSTRAINT customer_budget_credit_unit_fk,
    DROP COLUMN subscription_id,
    DROP COLUMN credit_unit_id;
ALTER TABLE customer_budget RENAME TO spend_limit;
ALTER INDEX customer_budget_pkey RENAME TO spend_limit_pkey;
ALTER INDEX customer_budget_tenant_idx RENAME TO spend_limit_tenant_idx;
ALTER TABLE spend_limit RENAME CONSTRAINT customer_budget_tenant_id_fkey TO spend_limit_tenant_id_fkey;
ALTER TABLE spend_limit RENAME CONSTRAINT customer_budget_customer_id_fkey TO spend_limit_customer_id_fkey;
ALTER TABLE spend_limit RENAME CONSTRAINT customer_budget_currency_check TO spend_limit_currency_check;
ALTER TABLE spend_limit RENAME CONSTRAINT customer_budget_amount_minor_check TO spend_limit_amount_minor_check;
ALTER TABLE spend_limit
    ADD CONSTRAINT spend_limit_iso_currency CHECK (currency ~ '^[A-Z]{3}$');

ALTER TYPE "BudgetBehaviorEnum" RENAME TO "SpendLimitActionEnum";
ALTER TYPE "SpendLimitActionEnum" RENAME VALUE 'SOFT' TO 'NOTIFY';
ALTER TYPE "SpendLimitActionEnum" RENAME VALUE 'HARD' TO 'STOP';
ALTER TABLE spend_limit RENAME COLUMN behavior TO action;

ALTER TYPE "BudgetAuthorEnum" RENAME TO "SpendLimitSetByEnum";
ALTER TABLE spend_limit RENAME COLUMN created_by TO set_by;

ALTER TABLE spend_limit ADD COLUMN notify_customer BOOLEAN NOT NULL DEFAULT false;
UPDATE spend_limit SET notify_customer = true;
ALTER TABLE spend_limit ALTER COLUMN notify_customer DROP DEFAULT;

-- The customer's own limit and yours live side by side.
CREATE UNIQUE INDEX spend_limit_live_idx ON spend_limit (customer_id, currency, set_by)
    WHERE archived_at IS NULL;

ALTER TABLE invoicing_entity RENAME COLUMN portal_budgets_enabled TO portal_spend_limits_enabled;
-- Your product stops a customer's usage at a limit they set to stop it: the portal offers it.
ALTER TABLE invoicing_entity ADD COLUMN portal_spend_limit_stops BOOLEAN NOT NULL DEFAULT false;

UPDATE webhook_out_endpoint
SET event_types = array_replace(
        array_replace(event_types, 'budget.threshold_reached', 'spend_limit.threshold_reached'),
        'budget.exceeded', 'spend_limit.reached')
WHERE event_types && ARRAY['budget.threshold_reached', 'budget.exceeded'];

UPDATE invoicing_entity_email_settings
SET disabled_kinds = array_replace(
        array_replace(disabled_kinds, 'budget_threshold', 'spend_limit_threshold'),
        'budget_exceeded', 'spend_limit_reached')
WHERE disabled_kinds && ARRAY['budget_threshold', 'budget_exceeded'];

UPDATE email_kind_audience
SET kind = CASE kind WHEN 'budget_threshold' THEN 'spend_limit_threshold' ELSE 'spend_limit_reached' END
WHERE kind IN ('budget_threshold', 'budget_exceeded');
