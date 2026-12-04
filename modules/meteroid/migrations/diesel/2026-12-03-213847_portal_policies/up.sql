SET LOCAL lock_timeout = '5s';

-- What a customer may do with a subscription in the portal, as named sets of choices. Two are
-- built in per tenant (written on first use); `actions` holds every subscription action.
CREATE TABLE named_portal_policy (
    id               UUID PRIMARY KEY,
    tenant_id        UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    name             TEXT        NOT NULL,
    built_in         TEXT CHECK (built_in IN ('self_serve', 'sales_led')),
    actions          JSONB       NOT NULL DEFAULT '{}',
    increase_payment TEXT        NOT NULL DEFAULT 'checkout' CHECK (increase_payment IN ('checkout', 'invoice')),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX named_portal_policy_built_in_idx ON named_portal_policy (tenant_id, built_in)
    WHERE built_in IS NOT NULL;
CREATE UNIQUE INDEX named_portal_policy_name_idx ON named_portal_policy (tenant_id, lower(name));

-- The policy a plan's subscriptions follow unless theirs is set; none: by how the plan is sold.
CREATE TABLE plan_portal_policy (
    plan_id          UUID PRIMARY KEY REFERENCES plan (id) ON DELETE CASCADE,
    tenant_id        UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    portal_policy_id UUID NOT NULL REFERENCES named_portal_policy (id) ON DELETE CASCADE
);

CREATE INDEX plan_portal_policy_policy_idx ON plan_portal_policy (portal_policy_id);

-- A subscription's own policy (none: its plan's) and the actions it changes over it.
CREATE TABLE subscription_portal_access (
    subscription_id  UUID PRIMARY KEY REFERENCES subscription (id) ON DELETE CASCADE,
    tenant_id        UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    portal_policy_id UUID REFERENCES named_portal_policy (id) ON DELETE SET NULL,
    actions          JSONB       NOT NULL DEFAULT '{}',
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX subscription_portal_access_tenant_idx ON subscription_portal_access (tenant_id);
CREATE INDEX subscription_portal_access_policy_idx ON subscription_portal_access (portal_policy_id)
    WHERE portal_policy_id IS NOT NULL;

-- The same, agreed on a quote and given to the subscription it becomes.
CREATE TABLE quote_portal_access (
    quote_id         UUID PRIMARY KEY REFERENCES quote (id) ON DELETE CASCADE,
    tenant_id        UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    portal_policy_id UUID REFERENCES named_portal_policy (id) ON DELETE SET NULL,
    actions          JSONB       NOT NULL DEFAULT '{}',
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX quote_portal_access_tenant_idx ON quote_portal_access (tenant_id);
CREATE INDEX quote_portal_access_policy_idx ON quote_portal_access (portal_policy_id)
    WHERE portal_policy_id IS NOT NULL;

-- Account actions (`portal_policy.actions`) now include credit; spend limits may stop usage.
ALTER TABLE portal_policy
    ADD COLUMN spend_limit_stops BOOLEAN NOT NULL DEFAULT false;

-- Where a pricing page's "Get started" sends a visitor of the product line, and the settings of
-- the line's hosted checkout, as a purchase link has them.
ALTER TABLE product_family_journey
    ADD COLUMN get_started                      TEXT NOT NULL DEFAULT 'signup' CHECK (get_started IN ('signup', 'checkout')),
    ADD COLUMN signup_url                       TEXT,
    ADD COLUMN checkout_token                   TEXT UNIQUE,
    ADD COLUMN checkout_allow_coupon_codes      BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN checkout_require_billing_address BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN checkout_tax_id_collection       "TaxIdCollectionEnum" NOT NULL DEFAULT 'OPTIONAL',
    -- The only buyer type accepted; NULL accepts companies and individuals.
    ADD COLUMN checkout_only_buyer_type         "CustomerTypeEnum",
    ADD COLUMN checkout_success_url             TEXT,
    ADD COLUMN checkout_cancel_url              TEXT;

-- A purchase started from a product line's hosted checkout belongs to the line, not to a link.
ALTER TABLE purchase_link_session
    ALTER COLUMN purchase_link_id DROP NOT NULL,
    ADD COLUMN product_family_id UUID REFERENCES product_family (id) ON DELETE CASCADE,
    ADD CONSTRAINT purchase_link_session_source_check
        CHECK (num_nonnulls(purchase_link_id, product_family_id) = 1);

CREATE UNIQUE INDEX purchase_link_session_family_attempt_idx
    ON purchase_link_session (product_family_id, attempt_id)
    WHERE product_family_id IS NOT NULL;

-- Existing settings, mapped. The old columns stay, unread, until a later release.

-- Every subscription action, as `actions` sets it over all allowed.
CREATE FUNCTION pg_temp.full_actions(actions JSONB, base TEXT) RETURNS JSONB
    LANGUAGE sql IMMUTABLE AS
$$
SELECT jsonb_build_object(
               'upgrade', coalesce(actions ->> 'upgrade', base),
               'downgrade', coalesce(actions ->> 'downgrade', base),
               'switch_option', coalesce(actions ->> 'switch_option', base),
               'add_seats', coalesce(actions ->> 'add_seats', base),
               'remove_seats', coalesce(actions ->> 'remove_seats', base),
               'change_levels', coalesce(actions ->> 'change_levels', base),
               'buy_add_ons', coalesce(actions ->> 'buy_add_ons', base),
               'remove_add_ons', coalesce(actions ->> 'remove_add_ons', base),
               'cancel', coalesce(actions ->> 'cancel', base))
$$;

-- The tenant's choices become the Self-serve built-in.
INSERT INTO named_portal_policy (id, tenant_id, name, built_in, actions, increase_payment)
SELECT gen_random_uuid(), pp.tenant_id, 'Self-serve', 'self_serve',
       pg_temp.full_actions(pp.actions, 'allowed'), pp.increase_payment
FROM portal_policy pp;

-- A product line that turned downgrades or option switches off: a policy per combination, the
-- default of its self-serve plans.
CREATE TEMPORARY TABLE line_policy ON COMMIT DROP AS
SELECT DISTINCT j.tenant_id, j.period_switch, j.self_serve_downgrade,
       gen_random_uuid() AS id
FROM product_family_journey j
WHERE NOT j.period_switch
   OR NOT j.self_serve_downgrade;

INSERT INTO named_portal_policy (id, tenant_id, name, actions, increase_payment)
SELECT lp.id, lp.tenant_id,
       CASE
           WHEN NOT lp.self_serve_downgrade AND NOT lp.period_switch
               THEN 'Self-serve, downgrades by your team, no option switch'
           WHEN NOT lp.self_serve_downgrade THEN 'Self-serve, downgrades by your team'
           ELSE 'Self-serve, no option switch'
           END,
       pg_temp.full_actions(coalesce(pp.actions, '{}') || jsonb_strip_nulls(jsonb_build_object(
               'downgrade', CASE WHEN NOT lp.self_serve_downgrade THEN 'ask_team' END,
               'switch_option', CASE WHEN NOT lp.period_switch THEN 'hidden' END)), 'allowed'),
       coalesce(pp.increase_payment, 'checkout')
FROM line_policy lp
         LEFT JOIN portal_policy pp ON pp.tenant_id = lp.tenant_id;

INSERT INTO plan_portal_policy (plan_id, tenant_id, portal_policy_id)
SELECT p.id, p.tenant_id, lp.id
FROM plan p
         JOIN product_family_journey j ON j.product_family_id = p.product_family_id
         JOIN line_policy lp ON lp.tenant_id = j.tenant_id
    AND lp.period_switch = j.period_switch
    AND lp.self_serve_downgrade = j.self_serve_downgrade
WHERE NOT p.pricing_sales_led;

-- An audience rule becomes a policy of its name, assigned to no one.
INSERT INTO named_portal_policy (id, tenant_id, name, actions, increase_payment)
SELECT gen_random_uuid(), pp.tenant_id,
       CASE WHEN count(*) OVER (PARTITION BY pp.tenant_id, lower(rule ->> 'name')) > 1
                OR lower(rule ->> 'name') IN ('self-serve', 'sales-led',
                                              'self-serve, downgrades by your team, no option switch',
                                              'self-serve, downgrades by your team',
                                              'self-serve, no option switch')
                THEN (rule ->> 'name') || ' (' || ordinality || ')'
            ELSE rule ->> 'name' END,
       pg_temp.full_actions(pp.actions || coalesce(rule -> 'actions', '{}'), 'allowed'),
       pp.increase_payment
FROM portal_policy pp,
     jsonb_array_elements(pp.rules) WITH ORDINALITY AS r(rule, ordinality);

-- A customer's override of subscription actions moves to each of its live subscriptions.
INSERT INTO subscription_portal_access (subscription_id, tenant_id, actions)
SELECT s.id, s.tenant_id,
       (SELECT coalesce(jsonb_object_agg(key, value), '{}')
        FROM jsonb_each(o.actions)
        WHERE key IN ('upgrade', 'downgrade', 'switch_option', 'add_seats', 'remove_seats',
                      'change_levels', 'buy_add_ons', 'remove_add_ons', 'cancel'))
FROM customer_portal_override o
         JOIN subscription s ON s.customer_id = o.customer_id AND s.tenant_id = o.tenant_id
WHERE s.status NOT IN ('CANCELLED', 'ABORTED', 'COMPLETED')
  AND o.actions ?| ARRAY ['upgrade', 'downgrade', 'switch_option', 'add_seats', 'remove_seats',
                          'change_levels', 'buy_add_ons', 'remove_add_ons', 'cancel'];

-- Credit switches of the default invoicing entity become the tenant's account actions.
INSERT INTO portal_policy (tenant_id, actions, spend_limit_stops)
SELECT ie.tenant_id,
       jsonb_build_object(
               'top_up', CASE WHEN ie.portal_credit_top_up_enabled THEN 'allowed' ELSE 'hidden' END,
               'auto_top_up', CASE WHEN ie.portal_auto_top_up_enabled THEN 'allowed' ELSE 'hidden' END,
               'spend_limits', CASE WHEN ie.portal_spend_limits_enabled THEN 'allowed' ELSE 'hidden' END),
       ie.portal_spend_limit_stops
FROM invoicing_entity ie
WHERE ie.is_default
ON CONFLICT (tenant_id) DO UPDATE
    SET actions           = portal_policy.actions || excluded.actions,
        spend_limit_stops = excluded.spend_limit_stops;
