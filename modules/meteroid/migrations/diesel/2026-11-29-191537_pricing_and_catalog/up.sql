-- The pricing model, charges owning their fee structure, catalog codes and a subscription's
-- updated_at: what the conversion of pending changes reads, so it runs before it on an install
-- older than v2.3.3 (`READ_BY_THE_CONVERSION` in meteroid-app's migrations.rs).
SET LOCAL lock_timeout = '5s';

-- ══ pricing_model ══
-- The pricing model: managed quantities, rate cards, self-serve journeys, eligibility, coupons
-- widened, add-on prices, plan options. One migration for what the branch built in steps.

-- ── managed quantity ──

-- A quantity a subscription holds over time (seats, licences, projects), shared by the charges,
-- limits and grants that read it. Each subscription holds its own value of it.
-- An increase takes effect at once (billed as its collection says) or at the next renewal; a
-- decrease at the renewal or at once, its unused time given back.
CREATE TYPE "QuantityIncreaseEnum" AS ENUM ('IMMEDIATELY', 'NEXT_PERIOD');
CREATE TYPE "QuantityDecreaseEnum" AS ENUM ('AT_PERIOD_END', 'IMMEDIATELY');

CREATE TABLE managed_quantity (
    id          UUID PRIMARY KEY,
    tenant_id   UUID                   NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    code        TEXT                   NOT NULL,
    name        TEXT                   NOT NULL,
    on_increase "QuantityIncreaseEnum" NOT NULL DEFAULT 'IMMEDIATELY',
    on_decrease "QuantityDecreaseEnum" NOT NULL DEFAULT 'AT_PERIOD_END',
    created_at  TIMESTAMPTZ            NOT NULL DEFAULT now(),
    updated_at  TIMESTAMPTZ            NOT NULL DEFAULT now(),
    archived_at TIMESTAMPTZ,
    UNIQUE (tenant_id, code)
);

-- One quantity per distinct seat unit a tenant used: on a seat ledger, a seat product, or a v1
-- seat component. The unit is the code, so seats keep sharing a count where they did.
INSERT INTO managed_quantity (id, tenant_id, code, name)
SELECT gen_random_uuid(), tenant_id, unit, unit
FROM (
    SELECT s.tenant_id, st.unit
    FROM slot_transaction st
    JOIN subscription s ON s.id = st.subscription_id
    UNION
    SELECT p.tenant_id, p.fee_structure ->> 'unit_name'
    FROM product p
    WHERE p.fee_structure ->> 'type' = 'Slot'
    UNION
    SELECT pv.tenant_id, pc.legacy_fee -> 'Slot' ->> 'slot_unit_name'
    FROM price_component pc
    JOIN plan_version pv ON pv.id = pc.plan_version_id
    WHERE pc.legacy_fee ? 'Slot'
) units
WHERE unit IS NOT NULL;

ALTER TABLE slot_transaction ADD COLUMN managed_quantity_id UUID REFERENCES managed_quantity (id) ON DELETE RESTRICT;

UPDATE slot_transaction st
SET managed_quantity_id = mq.id
FROM subscription s, managed_quantity mq
WHERE s.id = st.subscription_id
  AND mq.tenant_id = s.tenant_id
  AND mq.code = st.unit;

ALTER TABLE slot_transaction ALTER COLUMN managed_quantity_id SET NOT NULL;

CREATE INDEX slot_transaction_managed_quantity_idx ON slot_transaction (managed_quantity_id);

-- A removal waits for its fee's renewal (R-108) unless it was made to take effect at once.
ALTER TABLE slot_transaction ADD COLUMN removal_waits_for_renewal BOOLEAN NOT NULL DEFAULT TRUE;

-- ── rate cards ──

-- Usage no entry's key matches: hold the invoice until it is rated, or leave it unbilled on
-- purpose. A key of `*` only is a fallback rate that still flags the usage it rates.
CREATE TYPE "RateCardUnmatchedEnum" AS ENUM ('HOLD', 'IGNORE');

-- The rates of a metric's usage by its dimensions (model, token type), independent of plans:
-- prices name a card instead of copying its rows. Rates are in one denomination, a currency or
-- a credit unit.
CREATE TABLE rate_card (
    id             UUID PRIMARY KEY,
    tenant_id      UUID                    NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    code           TEXT                    NOT NULL,
    name           TEXT                    NOT NULL,
    metric_id      UUID                    NOT NULL REFERENCES billable_metric (id),
    dimensions     TEXT[]                  NOT NULL CHECK (cardinality(dimensions) BETWEEN 1 AND 4),
    currency       TEXT,
    credit_unit_id UUID REFERENCES credit_unit (id),
    on_unmatched   "RateCardUnmatchedEnum" NOT NULL DEFAULT 'HOLD',
    created_at     TIMESTAMPTZ             NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ             NOT NULL DEFAULT now(),
    archived_at    TIMESTAMPTZ,
    CHECK ((currency IS NULL) <> (credit_unit_id IS NULL)),
    UNIQUE (tenant_id, code),
    UNIQUE (tenant_id, id)
);

-- A rate for the usage its key matches (one pattern per dimension of the card: a value, `p*`
-- or `*`), from its day until a later entry of the same key. Never edited: a change is a new
-- entry from a later day.
CREATE TABLE rate_card_entry (
    id             UUID PRIMARY KEY,
    tenant_id      UUID        NOT NULL,
    rate_card_id   UUID        NOT NULL,
    key            TEXT[]      NOT NULL,
    effective_from DATE        NOT NULL,
    rate           NUMERIC     NOT NULL CHECK (rate >= 0),
    label          TEXT,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT rate_card_entry_card_fk
        FOREIGN KEY (tenant_id, rate_card_id) REFERENCES rate_card (tenant_id, id) ON DELETE CASCADE,
    CONSTRAINT rate_card_entry_key_day_key UNIQUE (rate_card_id, key, effective_from)
);

CREATE INDEX rate_card_entry_card_idx ON rate_card_entry (rate_card_id, effective_from);

CREATE FUNCTION rate_card_entry_is_dated() RETURNS trigger AS
$$
BEGIN
    IF OLD.key IS DISTINCT FROM NEW.key
        OR OLD.effective_from IS DISTINCT FROM NEW.effective_from
        OR OLD.rate IS DISTINCT FROM NEW.rate THEN
        RAISE EXCEPTION 'a rate card entry is never edited: add one from a later day';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_rate_card_entry_is_dated
    BEFORE UPDATE ON rate_card_entry
    FOR EACH ROW EXECUTE FUNCTION rate_card_entry_is_dated();

-- A price rated by a card names a card of its tenant, reading its product's metric, in the
-- card's denomination.
CREATE FUNCTION price_rate_card_is_usable() RETURNS trigger AS
$$
DECLARE
    card   rate_card;
    metric UUID;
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
    IF card.credit_unit_id IS DISTINCT FROM NEW.credit_unit_id
        OR (card.currency IS NOT NULL AND card.currency <> NEW.currency) THEN
        RAISE EXCEPTION 'price % is not in the denomination of rate card %', NEW.id, card.code;
    END IF;
    SELECT (fee_structure ->> 'metric_id')::uuid INTO metric FROM product WHERE id = NEW.product_id;
    IF metric IS DISTINCT FROM card.metric_id THEN
        RAISE EXCEPTION 'price % reads another metric than rate card %', NEW.id, card.code;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_price_rate_card_is_usable
    BEFORE INSERT ON price
    FOR EACH ROW EXECUTE FUNCTION price_rate_card_is_usable();

-- ── feature quantity limit ──

-- A metered feature whose limit counts per unit of a managed quantity: "1 000 calls per seat".
-- Resolved for a subscription, the limit is the entitlement's times the units it holds.
CREATE TABLE feature_quantity_limit (
    feature_id          UUID PRIMARY KEY REFERENCES feature (id) ON DELETE CASCADE,
    managed_quantity_id UUID NOT NULL REFERENCES managed_quantity (id) ON DELETE CASCADE
);

-- ── subscription excluded component ──

-- A product the plan includes with no price, left out of a subscription created without it.
CREATE TABLE subscription_excluded_component (
    subscription_id    UUID NOT NULL REFERENCES subscription (id) ON DELETE CASCADE,
    price_component_id UUID NOT NULL REFERENCES price_component (id) ON DELETE CASCADE,
    PRIMARY KEY (subscription_id, price_component_id)
);

-- ── self serve journey ──

-- How customers move through a product family's self-serve offers: the plan (and option, by its
-- alias) a sign-up asked for starts on, whether they switch option or downgrade themselves.
-- Timing and currency rules are fixed by the engine and only shown.
CREATE TABLE product_family_journey (
    product_family_id    UUID PRIMARY KEY REFERENCES product_family (id) ON DELETE CASCADE,
    tenant_id            UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    signup_plan_id       UUID REFERENCES plan (id) ON DELETE SET NULL,
    signup_option        TEXT,
    period_switch        BOOLEAN     NOT NULL DEFAULT TRUE,
    self_serve_downgrade BOOLEAN     NOT NULL DEFAULT TRUE,
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- The plan option a checkout or purchase link sells, by its alias (kept across versions); its
-- currency is the customer's.
ALTER TABLE checkout_session ADD COLUMN plan_option TEXT;
ALTER TABLE purchase_link ADD COLUMN plan_option TEXT;

-- ── plan pricing page ──

-- What a plan shows on a pricing page: marketing copy, not billing, so it lives on the plan and
-- never makes a new version.
ALTER TABLE plan
    ADD COLUMN pricing_tagline    TEXT,
    ADD COLUMN pricing_popular    BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN pricing_cta_label  TEXT,
    ADD COLUMN pricing_highlights JSONB   NOT NULL DEFAULT '[]';

-- One "popular" plan per product line.
CREATE UNIQUE INDEX plan_pricing_popular_per_family_idx
    ON plan (tenant_id, product_family_id)
    WHERE pricing_popular;

-- ── eligibility promotions ──

-- Who may see or get a plan, or redeem a coupon: live, never part of a plan version.
ALTER TABLE plan
    ADD COLUMN eligibility JSONB;

-- A coupon redeemable from `valid_from`; a fixed discount priced in other currencies than the
-- one of its discount ({"EUR": "10.00"}).
ALTER TABLE coupon
    ADD COLUMN eligibility   JSONB,
    ADD COLUMN valid_from    TIMESTAMP,
    ADD COLUMN fixed_amounts JSONB;

-- Add-ons a coupon is redeemable with, like coupon_plan; neither listed: any subscription.
CREATE TABLE coupon_add_on (
    coupon_id UUID NOT NULL REFERENCES coupon (id) ON DELETE CASCADE,
    add_on_id UUID NOT NULL REFERENCES add_on (id) ON DELETE CASCADE,
    PRIMARY KEY (coupon_id, add_on_id)
);

CREATE INDEX idx_coupon_add_on_add_on_id ON coupon_add_on (add_on_id);

-- ── add on prices ──

-- Every price of an add-on, one per currency and billing period, as a plan charge has.
-- add_on.price_id stays its first price, for readers of a single price.
CREATE TABLE add_on_price (
    add_on_id UUID NOT NULL REFERENCES add_on (id) ON DELETE CASCADE,
    price_id  UUID NOT NULL REFERENCES price (id) ON DELETE CASCADE,
    PRIMARY KEY (add_on_id, price_id)
);

CREATE INDEX idx_add_on_price_price_id ON add_on_price (price_id);

INSERT INTO add_on_price (add_on_id, price_id)
SELECT id, price_id
FROM add_on;

-- ── purchase link promotion code ──

-- The promotion code a purchase link applies when the buyer enters none.
ALTER TABLE purchase_link ADD COLUMN promotion_code TEXT;

-- ── add on price backfill ──

-- Add-ons created by pods still on the single-price code during the rollout have no
-- add_on_price row: backfill them again, idempotently.
INSERT INTO add_on_price (add_on_id, price_id)
SELECT id, price_id
FROM add_on
WHERE price_id IS NOT NULL
ON CONFLICT DO NOTHING;

-- ── applied coupon terms ──

-- What a redemption bills, as the coupon read when it was redeemed: a fixed discount's amount
-- in the subscription's currency, and the add-ons it alone discounts (NULL: the whole invoice).
ALTER TABLE applied_coupon
    ADD COLUMN fixed_amount   NUMERIC,
    ADD COLUMN fixed_currency TEXT,
    ADD COLUMN add_on_ids     UUID[];

-- Backfill from the coupon as it is now, as `AppliedCouponRow::snapshot_terms` records them.
UPDATE applied_coupon ac
SET fixed_amount   = t.amount,
    fixed_currency = CASE WHEN t.amount IS NULL THEN NULL ELSE t.currency END,
    add_on_ids     = t.add_on_ids
FROM (
    SELECT a.id,
           s.currency,
           CASE
               WHEN c.discount -> 'Fixed' IS NULL THEN NULL
               WHEN c.discount -> 'Fixed' ->> 'currency' = s.currency
                   THEN (c.discount -> 'Fixed' ->> 'amount')::numeric
               ELSE (c.fixed_amounts ->> s.currency)::numeric
           END AS amount,
           CASE
               WHEN EXISTS (SELECT 1 FROM coupon_add_on ca WHERE ca.coupon_id = c.id)
                   AND NOT EXISTS (
                       SELECT 1 FROM coupon_plan cp
                       JOIN plan_version pv ON pv.plan_id = cp.plan_id
                       WHERE cp.coupon_id = c.id AND pv.id = s.plan_version_id
                   )
                   THEN ARRAY(
                       SELECT ca.add_on_id FROM coupon_add_on ca
                       WHERE ca.coupon_id = c.id ORDER BY ca.add_on_id
                   )
           END AS add_on_ids
    FROM applied_coupon a
    JOIN coupon c ON c.id = a.coupon_id
    JOIN subscription s ON s.id = a.subscription_id
) t
WHERE ac.id = t.id;

-- ── coupon duration months ──

-- A coupon lasting N months: it discounts the invoices whose period starts before its
-- redemption plus N months. `recurring_value` (a count of invoices) stays for older coupons.
ALTER TABLE coupon
    ADD COLUMN duration_months INTEGER,
    ADD CONSTRAINT coupon_duration_months_check CHECK (
        duration_months IS NULL OR (duration_months > 0 AND recurring_value IS NULL)
    );

-- ── applied coupon duration months ──

-- The months a redemption lasts, as the coupon read when it was redeemed: editing the coupon's
-- duration reaches only later redemptions. NULL: it does not last months.
ALTER TABLE applied_coupon
    ADD COLUMN duration_months INTEGER;

-- Backfill from the coupon as it is now, as `AppliedCouponRow::snapshot_terms` records it.
UPDATE applied_coupon ac
SET duration_months = c.duration_months
FROM coupon c
WHERE c.id = ac.coupon_id
  AND c.duration_months IS NOT NULL;

-- ── plan options ──

-- What a buyer picks when buying a plan version ("Annual", "Startup"): each prices every charge
-- in its own cells. The alias is the API handle, kept across versions; the first is the default.
CREATE TABLE plan_version_option (
    id              UUID PRIMARY KEY,
    tenant_id       UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    plan_version_id UUID      NOT NULL REFERENCES plan_version (id) ON DELETE CASCADE,
    name            TEXT      NOT NULL,
    alias           TEXT      NOT NULL,
    position        INTEGER   NOT NULL,
    created_at      TIMESTAMP NOT NULL DEFAULT now(),
    UNIQUE (plan_version_id, alias)
);

-- Backfill: the choice was derived from the fixed fees priced on several cadences. Each such
-- cadence of a version becomes an option; a version without one gets a single option.
CREATE TEMP TABLE plan_option_fixed_link ON COMMIT DROP AS
SELECT pc.plan_version_id, pc.id AS component_id, p.id AS price_id, p.cadence
FROM price_component pc
         JOIN plan_component_price pcp ON pcp.plan_component_id = pc.id
         JOIN price p ON p.id = pcp.price_id
WHERE COALESCE(p.pricing ->> 'type', '') NOT IN ('Usage', 'OneTime');

CREATE TEMP TABLE plan_option_switching ON COMMIT DROP AS
SELECT component_id
FROM plan_option_fixed_link
GROUP BY component_id
HAVING count(DISTINCT cadence) > 1;

CREATE TEMP TABLE plan_option_cadence ON COMMIT DROP AS
SELECT uuidv7() AS option_id, plan_version_id, cadence
FROM (SELECT DISTINCT f.plan_version_id, f.cadence
      FROM plan_option_fixed_link f
               JOIN plan_option_switching s USING (component_id)) switching;
-- Read once per subscription below: unindexed, that read is quadratic under the subscription lock.
CREATE INDEX ON plan_option_cadence (plan_version_id, cadence);
ANALYZE plan_option_cadence;

INSERT INTO plan_version_option (id, tenant_id, plan_version_id, name, alias, position)
SELECT oc.option_id,
       pv.tenant_id,
       oc.plan_version_id,
       CASE oc.cadence
           WHEN 'MONTHLY' THEN 'Monthly'
           WHEN 'QUARTERLY' THEN 'Quarterly'
           WHEN 'SEMIANNUAL' THEN 'Semiannual'
           ELSE 'Annual' END,
       CASE oc.cadence
           WHEN 'MONTHLY' THEN 'monthly'
           WHEN 'QUARTERLY' THEN 'quarterly'
           WHEN 'SEMIANNUAL' THEN 'semiannual'
           ELSE 'annual' END,
       -- The enum is declared by period length.
       (row_number() OVER (PARTITION BY oc.plan_version_id ORDER BY oc.cadence) - 1)::INTEGER
FROM plan_option_cadence oc
         JOIN plan_version pv ON pv.id = oc.plan_version_id;

INSERT INTO plan_version_option (id, tenant_id, plan_version_id, name, alias, position)
SELECT uuidv7(), pv.tenant_id, pv.id, 'Standard', 'standard', 0
FROM plan_version pv
WHERE NOT EXISTS (SELECT 1 FROM plan_option_cadence oc WHERE oc.plan_version_id = pv.id);

-- A link is one option's: every link is copied into each option of its version, but a switching
-- charge's fixed price only into the option of its cadence.
ALTER TABLE plan_component_price
    ADD COLUMN option_id UUID REFERENCES plan_version_option (id) ON DELETE CASCADE;
ALTER TABLE plan_component_price DROP CONSTRAINT plan_component_price_pkey;

INSERT INTO plan_component_price (plan_component_id, price_id, option_id)
SELECT pcp.plan_component_id, pcp.price_id, o.id
FROM plan_component_price pcp
         JOIN price_component pc ON pc.id = pcp.plan_component_id
         JOIN plan_version_option o ON o.plan_version_id = pc.plan_version_id
         LEFT JOIN plan_option_cadence oc ON oc.option_id = o.id
WHERE pcp.option_id IS NULL
  AND NOT EXISTS (SELECT 1
                  FROM plan_option_fixed_link f
                           JOIN plan_option_switching s USING (component_id)
                  WHERE f.component_id = pcp.plan_component_id
                    AND f.price_id = pcp.price_id
                    AND oc.cadence IS NOT NULL
                    AND f.cadence <> oc.cadence);

DELETE FROM plan_component_price WHERE option_id IS NULL;

ALTER TABLE plan_component_price ALTER COLUMN option_id SET NOT NULL;
ALTER TABLE plan_component_price ADD PRIMARY KEY (plan_component_id, option_id, price_id);
CREATE INDEX idx_plan_component_price_option ON plan_component_price (option_id);

-- The option a subscription bought; NULL only if its option is gone.
ALTER TABLE subscription
    ADD COLUMN plan_option_id UUID REFERENCES plan_version_option (id) ON DELETE SET NULL;

-- The option holding most of the prices a subscription bills now: its period is the shortest of
-- its fees, usage included, so an annual fee beside monthly usage would read as monthly.
CREATE TEMP TABLE subscription_held_option ON COMMIT DROP AS
SELECT DISTINCT ON (sc.subscription_id) sc.subscription_id, pcp.option_id
FROM subscription_component sc
         JOIN subscription s ON s.id = sc.subscription_id
         JOIN plan_component_price pcp
              ON pcp.plan_component_id = sc.price_component_id AND pcp.price_id = sc.price_id
         JOIN plan_version_option o ON o.id = pcp.option_id AND o.plan_version_id = s.plan_version_id
         LEFT JOIN plan_option_cadence oc ON oc.option_id = o.id
WHERE sc.effective_to IS NULL
   OR sc.effective_to > CURRENT_DATE
GROUP BY sc.subscription_id, pcp.option_id, o.position, oc.cadence, s.period
-- A tie (a custom price of the switching fee) goes to the option of that fee's own cadence, then
-- of the subscription's period, never to the first option by default (B10).
ORDER BY sc.subscription_id,
         count(*) DESC,
         EXISTS (SELECT 1
                 FROM subscription_component own
                          JOIN plan_option_switching sw ON sw.component_id = own.price_component_id
                 WHERE own.subscription_id = sc.subscription_id
                   AND (own.effective_to IS NULL OR own.effective_to > CURRENT_DATE)
                   AND own.period::TEXT = oc.cadence::TEXT) DESC,
         (oc.cadence = s.period) IS TRUE DESC,
         o.position;
CREATE INDEX ON subscription_held_option (subscription_id);
ANALYZE subscription_held_option;

UPDATE subscription s
SET plan_option_id = COALESCE(
        (SELECT h.option_id
         FROM subscription_held_option h
         WHERE h.subscription_id = s.id),
        (SELECT oc.option_id
         FROM plan_option_cadence oc
         WHERE oc.plan_version_id = s.plan_version_id
           AND EXISTS (SELECT 1
                       FROM subscription_component own
                                JOIN plan_option_switching sw
                                     ON sw.component_id = own.price_component_id
                       WHERE own.subscription_id = s.id
                         AND (own.effective_to IS NULL OR own.effective_to > CURRENT_DATE)
                         AND own.period::TEXT = oc.cadence::TEXT)
         ORDER BY oc.cadence
         LIMIT 1),
        (SELECT oc.option_id
         FROM plan_option_cadence oc
         WHERE oc.plan_version_id = s.plan_version_id
           AND oc.cadence = s.period),
        (SELECT o.id
         FROM plan_version_option o
         WHERE o.plan_version_id = s.plan_version_id
         ORDER BY o.position
         LIMIT 1));

DROP TABLE subscription_held_option;
DROP TABLE plan_option_cadence;
DROP TABLE plan_option_switching;
DROP TABLE plan_option_fixed_link;

-- The option a quote sells, by alias, recorded on the subscription it converts to.
ALTER TABLE quote ADD COLUMN plan_option TEXT;

-- ── rate card currencies ──

-- A plan is priced per currency, so a card holds a rate per currency for each key: a money card
-- (no credit unit) rates in each entry's currency, a credit card's entries carry none. Rates are
-- per `unit_size` units of the metric (1000000: per 1M tokens).
ALTER TABLE rate_card
    ADD COLUMN unit_size NUMERIC NOT NULL DEFAULT 1 CHECK (unit_size > 0);

ALTER TABLE rate_card_entry
    ADD COLUMN currency TEXT;

UPDATE rate_card_entry e
SET currency = c.currency
FROM rate_card c
WHERE c.id = e.rate_card_id
  AND c.currency IS NOT NULL;

-- Drops the currency/credit unit CHECK with it: no credit unit now means money.
ALTER TABLE rate_card
    DROP COLUMN currency;

-- A NULL rate removes the key in its currency from its day: entries stay never edited, a removal
-- is one more dated entry, and the key's earlier days keep their rates.
ALTER TABLE rate_card_entry
    ALTER COLUMN rate DROP NOT NULL;

ALTER TABLE rate_card_entry
    DROP CONSTRAINT rate_card_entry_key_day_key;
ALTER TABLE rate_card_entry
    ADD CONSTRAINT rate_card_entry_key_day_key
        UNIQUE NULLS NOT DISTINCT (rate_card_id, key, currency, effective_from);

CREATE OR REPLACE FUNCTION rate_card_entry_is_dated() RETURNS trigger AS
$$
BEGIN
    IF OLD.key IS DISTINCT FROM NEW.key
        OR OLD.currency IS DISTINCT FROM NEW.currency
        OR OLD.effective_from IS DISTINCT FROM NEW.effective_from
        OR OLD.rate IS DISTINCT FROM NEW.rate THEN
        RAISE EXCEPTION 'a rate card entry is never edited: add one from a later day';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE FUNCTION rate_card_entry_in_denomination() RETURNS trigger AS
$$
BEGIN
    IF (NEW.currency IS NULL) <> EXISTS (SELECT 1
                                         FROM rate_card
                                         WHERE id = NEW.rate_card_id
                                           AND credit_unit_id IS NOT NULL) THEN
        RAISE EXCEPTION 'a money card''s rate has a currency, a credit card''s none';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_rate_card_entry_in_denomination
    BEFORE INSERT ON rate_card_entry
    FOR EACH ROW EXECUTE FUNCTION rate_card_entry_in_denomination();

-- A money card rates a price in any currency (a key without a rate in it is unmatched); a credit
-- card only prices in its unit.
CREATE OR REPLACE FUNCTION price_rate_card_is_usable() RETURNS trigger AS
$$
DECLARE
    card   rate_card;
    metric UUID;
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
    SELECT (fee_structure ->> 'metric_id')::uuid INTO metric FROM product WHERE id = NEW.product_id;
    IF metric IS DISTINCT FROM card.metric_id THEN
        RAISE EXCEPTION 'price % reads another metric than rate card %', NEW.id, card.code;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

-- ── product appearance ──

-- The icon and color the dashboard draws a product with; null is the default box, neutral.
ALTER TABLE product
    ADD COLUMN icon  TEXT,
    ADD COLUMN color TEXT;

-- ── sales-led plans on the pricing page ──

-- A plan on the pricing page is sold self-serve or by contacting sales: a sales-led one is shown
-- (its price, unless hidden) with a contact link, and never offered in the portal or checkout.
ALTER TABLE plan
    ADD COLUMN pricing_sales_led   BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN pricing_hide_price  BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN pricing_contact_url TEXT;

-- ── ranks without ties ──

-- Older plans could share a rank (the rank's first migration gave every standard plan 1): each
-- product line's ladder is renumbered 1..n in the order it was read, rank then creation.
UPDATE plan p
SET self_service_rank = ranked.rank
FROM (SELECT id,
             ROW_NUMBER() OVER (PARTITION BY tenant_id, product_family_id
                                ORDER BY self_service_rank, created_at, id)::INT AS rank
      FROM plan
      WHERE self_service_rank IS NOT NULL) ranked
WHERE p.id = ranked.id
  AND p.self_service_rank IS DISTINCT FROM ranked.rank;

-- ── hidden options ──

-- An option sold when an operator or integrator names it, never advertised: off the pricing page
-- and the portal.
ALTER TABLE plan_version_option
    ADD COLUMN hidden BOOLEAN NOT NULL DEFAULT FALSE;

-- ── card price order and hidden charges ──

-- The order a plan's card reads its charges in, the first that can lead being its price, and
-- which usage it leaves off (read as "+ usage"), by product: copy kept across versions, whose
-- charges are new each time. Products not listed follow in the default order; empty: the card
-- reads as computed.
ALTER TABLE plan
    ADD COLUMN pricing_product_order      UUID[] NOT NULL DEFAULT '{}',
    ADD COLUMN pricing_hidden_product_ids UUID[] NOT NULL DEFAULT '{}';

-- ══ charge_owns_shape ══
-- A charge owns how it bills its product: a plan's price component and an add-on each carry
-- their fee structure, so one product can be a flat fee in one plan and per seat in another. A
-- seat structure names the managed quantity it counts.

-- ── seat quantities ──

-- Every seat product's unit has its quantity (the first pricing-model migration made one per
-- unit; products since registered theirs): created here when one is missing.
INSERT INTO managed_quantity (id, tenant_id, code, name)
SELECT DISTINCT ON (p.tenant_id, p.fee_structure ->> 'unit_name')
       gen_random_uuid(), p.tenant_id, p.fee_structure ->> 'unit_name', p.fee_structure ->> 'unit_name'
FROM product p
WHERE p.fee_structure ->> 'type' = 'Slot'
  AND p.fee_structure ->> 'unit_name' IS NOT NULL
ON CONFLICT (tenant_id, code) DO NOTHING;

-- ── charge structures ──

-- NULL on a product included with no price, and on a v1 component (its structure is in
-- `legacy_fee`).
ALTER TABLE price_component ADD COLUMN fee_structure JSONB;
ALTER TABLE add_on ADD COLUMN fee_structure JSONB;

-- Each product's structure as a charge holds it: a seat structure names the quantity coded as
-- its unit, which counted its seats so far.
CREATE TEMP TABLE product_charge_structure ON COMMIT DROP AS
SELECT p.id AS product_id,
       CASE
           WHEN p.fee_structure ->> 'type' = 'Slot'
               THEN p.fee_structure || jsonb_build_object('quantity_id', mq.id)
           ELSE p.fee_structure
       END AS fee_structure
FROM product p
         LEFT JOIN managed_quantity mq
                   ON mq.tenant_id = p.tenant_id AND mq.code = p.fee_structure ->> 'unit_name';
-- Joined once per component and add-on below.
CREATE UNIQUE INDEX ON product_charge_structure (product_id);
ANALYZE product_charge_structure;

UPDATE price_component pc
SET fee_structure = s.fee_structure
FROM product_charge_structure s
WHERE s.product_id = pc.product_id
  AND EXISTS (SELECT 1 FROM plan_component_price pcp WHERE pcp.plan_component_id = pc.id);

UPDATE add_on a
SET fee_structure = s.fee_structure
FROM product_charge_structure s
WHERE s.product_id = a.product_id;

ALTER TABLE add_on ALTER COLUMN fee_structure SET NOT NULL;

-- ── product structure ──

-- No longer written for new products nor read by billing. The release before is stopped before
-- this runs (forward-only), so no pod writes a charge without its structure; a later migration
-- drops fee_type and fee_structure.
ALTER TABLE product
    ALTER COLUMN fee_type DROP NOT NULL,
    ALTER COLUMN fee_structure DROP NOT NULL;

-- ── rate card prices ──

-- A price no longer knows its metric: the charge it is linked to does, and linking checks the
-- card's metric against the charge's. The price keeps naming a card of its tenant, in the
-- card's denomination.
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

-- ══ catalog_codes ══
-- Public API v2 (ADR-0013): plans, products, add-ons and product families get a `code`, unique per
-- tenant and immutable, that every catalog path takes beside the id; a subscription gets an
-- optional `external_id`, unique per tenant when set.

-- ── codes ──

-- The slug of a name: lowercase ASCII letters and digits, any run of anything else one '-', at
-- most 56 characters (room for a suffix), `fallback` when nothing is left. Never starts with an
-- id prefix: those end with '_'.
CREATE FUNCTION catalog_code_slug(name TEXT, fallback TEXT) RETURNS TEXT
    LANGUAGE sql
    IMMUTABLE AS
$$
SELECT COALESCE(
               NULLIF(
                       trim(BOTH '-' FROM
                            left(trim(BOTH '-' FROM regexp_replace(lower(name), '[^a-z0-9]+', '-', 'g')), 56)),
                       ''),
               fallback)
$$;

-- The advisory lock a code of `tbl` in `tenant` is chosen or set under, held until the transaction
-- ends. One per code: rows of unrelated names never wait on each other.
CREATE FUNCTION catalog_code_lock(tbl REGCLASS, tenant UUID, code TEXT) RETURNS BIGINT
    LANGUAGE sql
    IMMUTABLE AS
$$
SELECT hashtextextended(tbl::OID::TEXT || ':' || tenant::TEXT || ':' || code, 0)
$$;

-- `base`, or `base-2`, `base-3`… the first no row of `tbl` of the tenant holds and no other
-- transaction is choosing or setting: a code whose lock another transaction holds is passed over,
-- never waited for. The lock of the code returned is held until this transaction ends.
CREATE FUNCTION unique_catalog_code(tbl REGCLASS, tenant UUID, base TEXT) RETURNS TEXT
    LANGUAGE plpgsql AS
$$
DECLARE
    probe     TEXT := format('SELECT EXISTS (SELECT 1 FROM %s WHERE tenant_id = $1 AND code = $2)', tbl);
    candidate TEXT := base;
    n         INT  := 1;
    taken     BOOLEAN;
BEGIN
    LOOP
        EXECUTE probe INTO taken USING tenant, candidate;
        IF NOT taken AND pg_try_advisory_xact_lock(catalog_code_lock(tbl, tenant, candidate)) THEN
            -- Probed again: the lock's last holder may have committed the code since the probe.
            EXECUTE probe INTO taken USING tenant, candidate;
            EXIT WHEN NOT taken;
        END IF;
        n := n + 1;
        candidate := base || '-' || n;
    END LOOP;
    RETURN candidate;
END
$$;

-- A row inserted without a code gets its name's, unique in its tenant: every insert path written
-- before codes keeps working. A code set explicitly (API v2 inserts the row, then sets its code in
-- the same transaction) takes the code's lock, waiting only for a transaction choosing or holding
-- that same code, which its unique index would make it wait for anyway; a code filled here never
-- waits. So two inserts of a tenant wait on each other only for one code, a filled code never takes
-- one an explicit write is setting (no unique violation for the insert that did not name it), and
-- no lock is taken in an order two transactions could invert. The argument is the fallback of a
-- name without a letter or a digit.
CREATE FUNCTION fill_catalog_code() RETURNS trigger
    LANGUAGE plpgsql AS
$$
BEGIN
    IF TG_OP = 'INSERT' AND NEW.code IS NULL THEN
        NEW.code := unique_catalog_code(TG_RELID::REGCLASS, NEW.tenant_id,
                                        catalog_code_slug(NEW.name, TG_ARGV[0]));
    ELSIF NEW.code IS NOT NULL AND (TG_OP = 'INSERT' OR NEW.code IS DISTINCT FROM OLD.code) THEN
        PERFORM pg_advisory_xact_lock(catalog_code_lock(TG_RELID::REGCLASS, NEW.tenant_id, NEW.code));
    END IF;
    RETURN NEW;
END
$$;

ALTER TABLE plan ADD COLUMN code TEXT;
ALTER TABLE product ADD COLUMN code TEXT;
ALTER TABLE add_on ADD COLUMN code TEXT;
ALTER TABLE product_family ADD COLUMN code TEXT;

-- Before the backfill, so each probe of its leftovers is an index lookup (NULLs never collide).
CREATE UNIQUE INDEX plan_tenant_code_key ON plan (tenant_id, code);
CREATE UNIQUE INDEX product_tenant_code_key ON product (tenant_id, code);
CREATE UNIQUE INDEX add_on_tenant_code_key ON add_on (tenant_id, code);
CREATE UNIQUE INDEX product_family_tenant_code_key ON product_family (tenant_id, code);

-- One statement per table: the oldest row of a slug in its tenant keeps it bare, the others are
-- numbered `-2`, `-3`… in creation order. Products are created under their charge's name ("Seats",
-- "Platform fee"), so a tenant can hold thousands of one name: probing each row's code in turn
-- would cost the square of that count. A numbered code that is another name's bare slug (a `Pro 2`
-- beside two `Pro`) is left to `unique_catalog_code`, the next free number: a few rows, each
-- probing past its slug's numbered ones.
DO
$$
    DECLARE
        t RECORD;
        r RECORD;
    BEGIN
        FOR t IN SELECT *
                 FROM (VALUES ('plan', 'plan'),
                              ('product', 'product'),
                              ('add_on', 'add-on'),
                              ('product_family', 'family')) AS v (tbl, fallback)
            LOOP
                EXECUTE format($sql$
                    WITH slugged AS (SELECT id, tenant_id, created_at, catalog_code_slug(name, %L) AS base
                                     FROM %I),
                         numbered AS (SELECT id, tenant_id, base,
                                             row_number() OVER (PARTITION BY tenant_id, base
                                                 ORDER BY created_at, id) AS n
                                      FROM slugged)
                    UPDATE %I AS target
                    SET code = CASE WHEN numbered.n = 1 THEN numbered.base
                                    ELSE numbered.base || '-' || numbered.n END
                    FROM numbered
                    WHERE target.id = numbered.id
                      AND (numbered.n = 1
                        OR NOT EXISTS (SELECT 1
                                       FROM numbered bare
                                       WHERE bare.tenant_id = numbered.tenant_id
                                         AND bare.n = 1
                                         AND bare.base = numbered.base || '-' || numbered.n))
                    $sql$, t.fallback, t.tbl, t.tbl);
                FOR r IN EXECUTE format('SELECT id, tenant_id, name FROM %I WHERE code IS NULL
                                         ORDER BY tenant_id, created_at, id', t.tbl)
                    LOOP
                        EXECUTE format('UPDATE %I SET code = unique_catalog_code(%L::REGCLASS, $1,
                                            catalog_code_slug($2, %L)) WHERE id = $3',
                                       t.tbl, t.tbl, t.fallback)
                            USING r.tenant_id, r.name, r.id;
                    END LOOP;
            END LOOP;
    END
$$;

ALTER TABLE plan ALTER COLUMN code SET NOT NULL;
ALTER TABLE product ALTER COLUMN code SET NOT NULL;
ALTER TABLE add_on ALTER COLUMN code SET NOT NULL;
ALTER TABLE product_family ALTER COLUMN code SET NOT NULL;

CREATE TRIGGER trg_plan_fill_code
    BEFORE INSERT OR UPDATE OF code ON plan
    FOR EACH ROW EXECUTE FUNCTION fill_catalog_code('plan');
CREATE TRIGGER trg_product_fill_code
    BEFORE INSERT OR UPDATE OF code ON product
    FOR EACH ROW EXECUTE FUNCTION fill_catalog_code('product');
CREATE TRIGGER trg_add_on_fill_code
    BEFORE INSERT OR UPDATE OF code ON add_on
    FOR EACH ROW EXECUTE FUNCTION fill_catalog_code('add-on');
CREATE TRIGGER trg_product_family_fill_code
    BEFORE INSERT OR UPDATE OF code ON product_family
    FOR EACH ROW EXECUTE FUNCTION fill_catalog_code('family');

-- ── subscription external id ──

ALTER TABLE subscription ADD COLUMN external_id TEXT;
-- Built in the transaction, not CONCURRENTLY (this migration runs inside the release's transaction,
-- `READ_BY_THE_CONVERSION`): every external id is NULL yet, so the build scans the table (about
-- 20,000 rows in the largest installation) and indexes nothing, well under a second.
CREATE UNIQUE INDEX subscription_tenant_external_id_key
    ON subscription (tenant_id, external_id)
    WHERE external_id IS NOT NULL;

-- ── idempotent responses ──

-- A v2 write keyed by its Idempotency-Key keeps its first response, replayed to a retry. NULL
-- while the first is running, and on v1 keys (they derive what they made from the key instead).
ALTER TABLE api_idempotency_key
    ADD COLUMN response_status INT,
    ADD COLUMN response_body   BYTEA;

-- ══ subscription_updated_at ══
-- Public API v2 (ADR-0013 §10): when a subscription last changed, which `GET /api/v2/subscriptions`
-- filters on (`updated_after`). Its own row's changes, bookkeeping aside, set
-- `subscription.updated_at`; those and the changes to what the API reads beside it (its charges,
-- add-ons, coupons, seats, and the changes and cancellation scheduled on it) set
-- `subscription_activity.updated_at` as their transaction commits. A subscription changed last
-- when the later of the two says.

-- No backfill: a subscription unchanged since reads as changed when it was created. Adding a
-- column without a default does not rewrite the table.
ALTER TABLE subscription ADD COLUMN updated_at TIMESTAMPTZ;
ALTER TABLE subscription ALTER COLUMN updated_at SET DEFAULT now();
-- `updated_after` reads the tenant's subscriptions changed since: by their row, by their creation
-- for a row never changed since (the tenant and created_at index), or by their activity.
CREATE INDEX subscription_tenant_updated_at_idx ON subscription (tenant_id, updated_at);

-- Kept apart from `subscription`, which the billing engine locks and writes all the time: a write
-- to a subscription's rows never waits on the subscription's lock. No foreign key, whose check
-- would lock the subscription's row: a trigger removes the row with its subscription.
CREATE TABLE subscription_activity
(
    subscription_id UUID PRIMARY KEY,
    tenant_id       UUID        NOT NULL,
    updated_at      TIMESTAMPTZ NOT NULL
);
CREATE INDEX subscription_activity_tenant_updated_at_idx
    ON subscription_activity (tenant_id, updated_at);

CREATE FUNCTION subscription_activity_forget() RETURNS trigger
    LANGUAGE plpgsql AS
$$
BEGIN
    DELETE FROM subscription_activity WHERE subscription_id = OLD.id;
    RETURN NULL;
END
$$;

-- The one write of `subscription_activity` before a commit: a subscription deleted (with its
-- tenant's or its sandbox's data).
CREATE TRIGGER trg_subscription_activity_forget
    AFTER DELETE ON subscription
    FOR EACH ROW EXECUTE FUNCTION subscription_activity_forget();

-- The subscriptions a running transaction changed, noted as it writes and moved to
-- `subscription_activity` as it commits. A row lives only inside its transaction (the commit
-- deletes it, an abort takes it), so unlogged: nothing of it is to survive a crash. Its key leads
-- with the transaction: a transaction never meets another's rows, so noting never waits.
CREATE UNLOGGED TABLE subscription_activity_pending
(
    xact            XID8 NOT NULL,
    subscription_id UUID NOT NULL,
    PRIMARY KEY (xact, subscription_id)
);

-- As the transaction commits (the schema's only deferred trigger, so its last write), when each
-- subscription it noted changed:
-- - in subscription id order, in one statement: two committing transactions take the rows' locks
--   in the same order, so they never deadlock, and a transaction already holding every other lock
--   it takes only ever waits here on another committing one;
-- - stamped by the clock once the row is held (`clock_timestamp()`, not `now()`, the
--   transaction's start): a change becomes visible moments after its stamp, however long its
--   transaction ran, and a subscription's stamp never goes back.
-- A subscription deleted in the same transaction is left out. The first of the transaction's rows
-- to fire writes them all; the others find nothing left.
CREATE FUNCTION subscription_activity_flush() RETURNS trigger
    LANGUAGE plpgsql AS
$$
BEGIN
    WITH noted AS (
        DELETE FROM subscription_activity_pending
            WHERE xact = pg_current_xact_id()
            RETURNING subscription_id)
    INSERT
    INTO subscription_activity AS a (subscription_id, tenant_id, updated_at)
    SELECT noted.subscription_id, s.tenant_id, clock_timestamp()
    FROM noted
    JOIN subscription s ON s.id = noted.subscription_id
    ORDER BY noted.subscription_id
    ON CONFLICT (subscription_id) DO UPDATE SET updated_at = greatest(a.updated_at, clock_timestamp());
    RETURN NULL;
END
$$;

CREATE CONSTRAINT TRIGGER trg_subscription_activity_flush
    AFTER INSERT ON subscription_activity_pending
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION subscription_activity_flush();

-- The subscription's own row, created or changed. The columns the billing engine keeps for itself:
-- writing them changes nothing a reader sees. A BEFORE trigger on the row being written takes no
-- lock of its own.
CREATE FUNCTION subscription_touch() RETURNS trigger
    LANGUAGE plpgsql AS
$$
DECLARE
    bookkeeping TEXT[] := ARRAY [
        'updated_at', 'conn_meta', 'lifecycle_suspended', 'reconcile_from', 'next_wake_at',
        'reconcile_arrears_from', 'billing_failures', 'billing_first_failed_at',
        'billing_last_failed_at', 'billing_last_error', 'billing_retry_at'];
BEGIN
    IF TG_OP = 'UPDATE' THEN
        IF (to_jsonb(NEW) - bookkeeping) IS NOT DISTINCT FROM (to_jsonb(OLD) - bookkeeping) THEN
            RETURN NEW;
        END IF;
        NEW.updated_at := clock_timestamp();
    END IF;
    INSERT INTO subscription_activity_pending (xact, subscription_id)
    VALUES (pg_current_xact_id(), NEW.id)
    ON CONFLICT DO NOTHING;
    RETURN NEW;
END
$$;

CREATE TRIGGER trg_subscription_touch
    BEFORE INSERT OR UPDATE ON subscription
    FOR EACH ROW EXECUTE FUNCTION subscription_touch();

-- A row of a subscription's own changed: inserted, deleted, or updated in anything but the columns
-- the trigger's arguments name, those the billing engine keeps for itself:
--   applied_coupon       applied_count, applied_amount, last_applied_at: every invoice a coupon
--                        discounts counts itself there, and the invoice is the change readers see
--                        (`GET /invoices?updated_after=`); the coupon running out (`is_active`)
--                        still counts;
--   slot_transaction     invoice_id: the invoice billing the seats, re-pointed when drafts are
--                        consolidated;
--   subscription_change  updated_at: the column itself (a deferral or a withdrawal changes the
--                        date or the state beside it).
-- An update writing back what was there counts for nothing either.
CREATE FUNCTION subscription_note_activity() RETURNS trigger
    LANGUAGE plpgsql AS
$$
DECLARE
    bookkeeping TEXT[] := coalesce(TG_ARGV, '{}');
BEGIN
    IF TG_OP = 'DELETE' THEN
        INSERT INTO subscription_activity_pending (xact, subscription_id)
        VALUES (pg_current_xact_id(), OLD.subscription_id)
        ON CONFLICT DO NOTHING;
        RETURN NULL;
    END IF;
    IF TG_OP = 'UPDATE' THEN
        IF (to_jsonb(NEW) - bookkeeping) IS NOT DISTINCT FROM (to_jsonb(OLD) - bookkeeping) THEN
            RETURN NULL;
        END IF;
        IF OLD.subscription_id IS DISTINCT FROM NEW.subscription_id THEN
            INSERT INTO subscription_activity_pending (xact, subscription_id)
            VALUES (pg_current_xact_id(), OLD.subscription_id)
            ON CONFLICT DO NOTHING;
        END IF;
    END IF;
    INSERT INTO subscription_activity_pending (xact, subscription_id)
    VALUES (pg_current_xact_id(), NEW.subscription_id)
    ON CONFLICT DO NOTHING;
    RETURN NULL;
END
$$;

CREATE TRIGGER trg_subscription_component_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_component
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity();
CREATE TRIGGER trg_subscription_add_on_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_add_on
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity();
CREATE TRIGGER trg_applied_coupon_touch
    AFTER INSERT OR UPDATE OR DELETE ON applied_coupon
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity('applied_count', 'applied_amount',
                                                             'last_applied_at');
CREATE TRIGGER trg_slot_transaction_touch
    AFTER INSERT OR UPDATE OR DELETE ON slot_transaction
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity('invoice_id');
CREATE TRIGGER trg_subscription_change_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_change
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity('updated_at');
CREATE TRIGGER trg_subscription_ending_touch
    AFTER INSERT OR UPDATE OR DELETE ON subscription_ending
    FOR EACH ROW EXECUTE FUNCTION subscription_note_activity();
