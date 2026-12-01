DROP INDEX IF EXISTS idx_subscription_activity_updated_at;
DROP TRIGGER IF EXISTS trg_subscription_trial_touch ON subscription_trial;
DROP TRIGGER IF EXISTS trg_subscription_slots_analytics_tombstone ON subscription;
DROP FUNCTION IF EXISTS analytics_tombstone_subscription_slots();
DROP TRIGGER trg_subscription_analytics_tombstone ON subscription;
DROP TRIGGER trg_checkout_session_analytics_tombstone ON checkout_session;
DROP TRIGGER trg_customer_payment_method_analytics_tombstone ON customer_payment_method;
DROP TRIGGER trg_slot_transaction_analytics_tombstone ON slot_transaction;
DROP TRIGGER trg_subscription_store_committed_at ON subscription;
DROP TRIGGER trg_checkout_session_store_committed_at ON checkout_session;
DROP TRIGGER trg_customer_payment_method_store_committed_at ON customer_payment_method;
DROP INDEX idx_subscription_store_committed_at;
DROP INDEX idx_checkout_session_store_committed_at;
ALTER TABLE subscription DROP COLUMN store_committed_at;
ALTER TABLE checkout_session DROP COLUMN store_committed_at;
ALTER TABLE customer_payment_method DROP COLUMN store_committed_at;
DROP TABLE customer_activation_refresh;
DROP TABLE customer_activation_state;
DROP TABLE activation_definition;
DROP TABLE customer_milestone_stamp;
DROP TABLE milestone_definition;
DROP TABLE customer_acquisition;
DROP FUNCTION analytics_tombstone_row();

CREATE TYPE "CustomerMilestoneEnum" AS ENUM (
    'CUSTOMER_CREATED', 'QUOTE_CREATED', 'QUOTE_ACCEPTED', 'CHECKOUT_COMPLETED', 'TRIAL_STARTED',
    'SUBSCRIPTION_ACTIVATED', 'PAYMENT_METHOD_ATTACHED', 'SEATS_PROVISIONED',
    'FIRST_INVOICE_FINALIZED', 'FIRST_INVOICE_PAID', 'FIRST_EVENT_INGESTED'
);
CREATE TABLE customer_milestone (
    tenant_id   UUID                    NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    customer_id UUID                    NOT NULL REFERENCES customer (id) ON DELETE CASCADE,
    milestone   "CustomerMilestoneEnum" NOT NULL,
    occurred_at TIMESTAMP(3)            NOT NULL,
    created_at  TIMESTAMP(3)            NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, customer_id, milestone)
);
CREATE INDEX idx_customer_milestone_tenant_occurred
    ON customer_milestone (tenant_id, milestone, occurred_at);
