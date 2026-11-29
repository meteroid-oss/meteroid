-- Reverts each section of up.sql, the last first.

-- ══ offers_release_2 ══
ALTER TABLE customer_credit_grant DROP CONSTRAINT IF EXISTS customer_credit_grant_end_reason_check;
-- Fails while credit ended early on request exists: none is changed.
ALTER TABLE customer_credit_grant
    ADD CONSTRAINT customer_credit_grant_end_reason_check
        CHECK (end_reason IN ('SUBSCRIPTION_ENDED', 'PLAN_CHANGE'));

ALTER TABLE quote_coupon DROP COLUMN IF EXISTS offer_snapshot;

ALTER TABLE quote_offer
    DROP CONSTRAINT IF EXISTS quote_offer_frozen,
    DROP CONSTRAINT IF EXISTS quote_offer_named,
    DROP COLUMN IF EXISTS frozen_at,
    DROP COLUMN IF EXISTS asked;

DROP INDEX IF EXISTS idx_offer_application_coupon_customer;
ALTER TABLE offer_application DROP CONSTRAINT IF EXISTS offer_application_coupon_source;
-- Fails while a RETENTION application names a coupon: none is deleted.
ALTER TABLE offer_application
    ADD CONSTRAINT offer_application_coupon CHECK ((source = 'COUPON') = (coupon_id IS NOT NULL));

ALTER TABLE coupon DROP CONSTRAINT IF EXISTS coupon_terms;
-- Fails while a coupon gives an offer (no discount of its own): none is deleted.
ALTER TABLE coupon ALTER COLUMN discount SET NOT NULL;

-- ══ contract_terms ══
ALTER TABLE subscription DROP COLUMN sold_via;
DROP TABLE quote_term;

-- ══ volume_agreements ══
DROP TABLE volume_agreement_invoice_basis;
DROP TABLE volume_agreement_basis;
DROP TABLE volume_agreement_member;
DROP TABLE volume_agreement_metric;
DROP TABLE volume_agreement;
ALTER TABLE billable_metric DROP CONSTRAINT billable_metric_id_tenant_key;
ALTER TABLE subscription DROP CONSTRAINT subscription_id_tenant_key;

-- ══ customer_hierarchy ══
DROP INDEX "customer_parent_customer_id_idx";
ALTER TABLE "customer"
  DROP CONSTRAINT "customer_parent_not_self",
  DROP COLUMN "parent_customer_id";

-- ══ trials_v2_and_offers ══
SELECT pgmq.unbind_topic('credit_grant.updated', 'credit_recompute');
DROP FUNCTION IF EXISTS offer_wrap_coupons(UUID[]);

ALTER TABLE checkout_session DROP COLUMN IF EXISTS offer_request;
DROP TABLE IF EXISTS quote_offer;
DROP TABLE IF EXISTS offer_application_item;
DROP TABLE IF EXISTS offer_application;

DROP INDEX IF EXISTS idx_retention_offer_offer_id;
ALTER TABLE retention_offer DROP COLUMN IF EXISTS offer_id;
DROP INDEX IF EXISTS idx_coupon_offer_id;
ALTER TABLE coupon DROP COLUMN IF EXISTS offer_id;
DROP TABLE IF EXISTS offer_grant;

-- Offers without a trial (coupon wrappers, plans' discounts) go; a plan or session naming one no
-- longer does.
UPDATE plan SET trial_offer_id = NULL
WHERE trial_offer_id IN (SELECT id FROM trial_offer WHERE duration_days IS NULL);
UPDATE checkout_session SET trial_offer_id = NULL
WHERE trial_offer_id IN (SELECT id FROM trial_offer WHERE duration_days IS NULL);
DELETE FROM trial_offer WHERE duration_days IS NULL;

ALTER TABLE trial_offer DROP CONSTRAINT IF EXISTS trial_offer_trial_plan_needs_trial;
ALTER TABLE trial_offer
    ALTER COLUMN duration_days SET NOT NULL,
    DROP COLUMN IF EXISTS description,
    DROP COLUMN IF EXISTS standalone;

UPDATE coupon SET code = 'coupon-' || id::text WHERE code IS NULL;
ALTER TABLE coupon ALTER COLUMN code SET NOT NULL;

-- Checkout sessions and quotes.
ALTER TABLE quote
    DROP CONSTRAINT IF EXISTS quote_trial_end_action,
    DROP COLUMN IF EXISTS trial_end_action;
ALTER TABLE checkout_session DROP COLUMN IF EXISTS trial_request;

-- A manual end converts once its columns go; trials back to the three end actions.
UPDATE subscription_trial SET end_action = 'CONVERT' WHERE end_action = 'MANUAL';
UPDATE trial_offer SET end_action = 'CONVERT' WHERE end_action = 'MANUAL';

DROP INDEX IF EXISTS idx_subscription_trial_without_card_plan_version_id;
DROP INDEX IF EXISTS idx_trial_offer_without_card_plan_version_id;

ALTER TABLE subscription_trial
    DROP CONSTRAINT IF EXISTS subscription_trial_without_card_plan,
    DROP CONSTRAINT IF EXISTS subscription_trial_without_card,
    DROP CONSTRAINT IF EXISTS subscription_trial_ended,
    DROP CONSTRAINT IF EXISTS subscription_trial_outcome,
    DROP CONSTRAINT IF EXISTS subscription_trial_end_action;
ALTER TABLE subscription_trial
    DROP COLUMN IF EXISTS without_card_plan_version_id,
    DROP COLUMN IF EXISTS without_card,
    DROP COLUMN IF EXISTS ended_at,
    DROP COLUMN IF EXISTS outcome;
ALTER TABLE subscription_trial ADD CONSTRAINT subscription_trial_end_action
    CHECK (end_action IN ('CONVERT', 'CANCEL', 'FALLBACK'));

ALTER TABLE trial_offer
    DROP CONSTRAINT IF EXISTS trial_offer_without_card_plan,
    DROP CONSTRAINT IF EXISTS trial_offer_without_card,
    DROP CONSTRAINT IF EXISTS trial_offer_end_action;
ALTER TABLE trial_offer
    DROP COLUMN IF EXISTS without_card_plan_version_id,
    DROP COLUMN IF EXISTS without_card,
    DROP COLUMN IF EXISTS card_required;
ALTER TABLE trial_offer ADD CONSTRAINT trial_offer_end_action_check
    CHECK (end_action IN ('CONVERT', 'CANCEL', 'FALLBACK'));

-- ── end of trials_v2 ──────────────────────────────────────────────────────────────────────────

UPDATE invoicing_entity_email_settings
SET disabled_kinds = array_remove(array_remove(array_remove(disabled_kinds,
        'trial_started'), 'trial_ending'), 'trial_ended');

-- ══ subscription_phases_and_trials ══
ALTER TABLE quote_revision DROP COLUMN IF EXISTS contract_value;
DROP TABLE IF EXISTS quote_contract_value;

DROP TABLE IF EXISTS subscription_trial_notice;
DROP TABLE IF EXISTS entitlement_override_notice;

DROP TABLE IF EXISTS quote_phase;

DROP TABLE IF EXISTS plan_version_phase;

-- Trials back onto plan versions and subscriptions: each plan's trial on its versions, each
-- subscription's length from its trial fact.
ALTER TABLE subscription ADD COLUMN trial_duration INTEGER;
UPDATE subscription s SET trial_duration = t.until_date - t.from_date
FROM subscription_trial t WHERE t.subscription_id = s.id;
ALTER TABLE plan_version
    ADD COLUMN trial_duration_days INTEGER,
    ADD COLUMN trialing_plan_id UUID REFERENCES plan (id),
    ADD COLUMN trial_is_free BOOLEAN NOT NULL DEFAULT TRUE;
UPDATE plan_version pv SET trial_duration_days = o.duration_days, trial_is_free = o.free,
                           trialing_plan_id = o.trial_plan_id
FROM plan p JOIN trial_offer o ON o.id = p.trial_offer_id
WHERE pv.plan_id = p.id;
ALTER TABLE checkout_session DROP COLUMN IF EXISTS trial_offer_id, DROP COLUMN IF EXISTS trial_free;
ALTER TABLE quote DROP COLUMN IF EXISTS trial_plan_id, DROP COLUMN IF EXISTS trial_free;
DROP TABLE IF EXISTS trial_redemption;
ALTER TABLE subscription_trial DROP COLUMN IF EXISTS end_action,
    DROP COLUMN IF EXISTS trial_offer_id, DROP COLUMN IF EXISTS trial_plan_id;
ALTER TABLE plan DROP COLUMN IF EXISTS trial_offer_id;
DROP TABLE IF EXISTS trial_offer;

DROP INDEX IF EXISTS idx_subscription_renewal_notice_tenant_id;
DELETE FROM subscription_renewal_notice WHERE audience <> 'TEAM';
ALTER TABLE subscription_renewal_notice
    DROP CONSTRAINT subscription_renewal_notice_pkey,
    DROP CONSTRAINT subscription_renewal_notice_mode,
    DROP COLUMN audience,
    ADD CONSTRAINT retention_renewal_notice_pkey
        PRIMARY KEY (subscription_id, renewal_date, days_before, mode);
ALTER TABLE subscription_renewal_notice RENAME TO retention_renewal_notice;

ALTER TABLE retention_settings ADD COLUMN renewal_checkpoints INTEGER[] NOT NULL DEFAULT '{90,60,30}' CHECK (
    cardinality(renewal_checkpoints) <= 6
    AND array_position(renewal_checkpoints, NULL) IS NULL
    AND 1 <= ALL (renewal_checkpoints) AND 365 >= ALL (renewal_checkpoints)
);
UPDATE retention_settings r SET renewal_checkpoints = s.checkpoints
FROM renewal_settings s WHERE s.tenant_id = r.tenant_id;
DROP TABLE IF EXISTS renewal_settings;

DROP TABLE IF EXISTS subscription_term;

DROP TABLE IF EXISTS subscription_timeline_item;

CREATE TABLE schedule (
    id              UUID                NOT NULL PRIMARY KEY,
    billing_period  "BillingPeriodEnum" NOT NULL,
    plan_version_id UUID                NOT NULL REFERENCES plan_version (id) ON UPDATE CASCADE ON DELETE CASCADE,
    ramps           JSONB               NOT NULL
);
CREATE INDEX idx_schedule_plan_version ON schedule (plan_version_id);

DROP TABLE IF EXISTS subscription_phase;
-- Postgres cannot drop an enum value in place. The rows phase changes wrote stay and keep
-- billing: withdraw the phases still to start through the API before rolling this back.
UPDATE subscription_change SET withdrawn_at = now(), withdrawn_reason = 'Phases removed'
    WHERE kind::text = 'PHASE' AND withdrawn_at IS NULL;

-- ══ payment_method_expiry_notice ══
DROP TABLE payment_method_expiry_notice;
UPDATE invoicing_entity_email_settings
SET disabled_kinds = array_remove(disabled_kinds, 'payment_method_expiring');
ALTER TABLE invoicing_entity_email_settings
    ALTER COLUMN disabled_kinds SET DEFAULT '{payment_reminder}';

-- ══ retention_and_dunning ══
ALTER TABLE applied_coupon DROP COLUMN off_plan_add_on_ids;
ALTER TABLE applied_coupon DROP COLUMN off_plan_windows;
UPDATE invoicing_entity_email_settings
SET disabled_kinds = array_remove(disabled_kinds, 'subscription_cancelled');
ALTER TABLE applied_coupon DROP COLUMN discounts_from;
DROP TABLE invoice_dunning_cancel;
DROP TABLE dunning_policy;
DROP TYPE "DunningExhaustedActionEnum";
DROP TABLE retention_renewal_notice;
DROP TABLE retention_session;
DROP TABLE retention_reason;
DROP TABLE retention_offer;
DROP TABLE retention_settings;
DROP TYPE "RetentionOutcomeEnum";
DROP TYPE "RetentionOfferKindEnum";
