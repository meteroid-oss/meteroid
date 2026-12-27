SET LOCAL lock_timeout = '5s';

CREATE TYPE "BillingCycleAlignmentEnum" AS ENUM ('UNCHANGED', 'PLAN_CHANGE_DATE', 'START_OF_MONTH');

-- A tenant's plan change defaults. No row: every default (unchanged).
CREATE TABLE plan_change_settings (
    tenant_id               UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    -- Applied to an immediate change to another billing period (monthly to annual) whose request
    -- names none. A change keeping the billing period keeps the billing day.
    period_change_alignment "BillingCycleAlignmentEnum" NOT NULL DEFAULT 'UNCHANGED',
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The billing cycle a plan-change checkout applies: the one its request names, else the one its
-- payment was quoted with, so its settlement applies what was paid for.
ALTER TABLE checkout_session ADD COLUMN billing_cycle "BillingCycleAlignmentEnum";
