-- Public API v2 (ADR-0013 §3, ADR 0019): an offer gets a `code` as an add-on has one, unique per
-- tenant (archived offers included) and immutable, that every v2 path and body naming an offer
-- takes beside its id. Offers made without one (a plan's own, a coupon's) get their name's.
-- A long transaction of a serving pod fails this run instead of queueing every query behind it;
-- the next start retries.
SET LOCAL lock_timeout = '5s';

-- Before the backfill, so each probe of its leftovers is an index lookup (NULLs never collide).
-- It replaces the partial index of the codes no row was written with.
CREATE UNIQUE INDEX trial_offer_tenant_code_key ON trial_offer (tenant_id, code);
DROP INDEX IF EXISTS idx_trial_offer_code;

-- As `catalog_codes` did for add-ons: the oldest offer of a slug in its tenant keeps it bare, the
-- others are numbered `-2`, `-3`… in creation order. A numbered code that is another name's bare
-- slug, or a code an offer already holds, is left to `unique_catalog_code`, the next free number.
WITH slugged AS (SELECT id, tenant_id, created_at, catalog_code_slug(name, 'offer') AS base
                 FROM trial_offer
                 WHERE code IS NULL),
     numbered AS (SELECT id, tenant_id, base,
                         row_number() OVER (PARTITION BY tenant_id, base ORDER BY created_at, id) AS n
                  FROM slugged),
     coded AS (SELECT id, tenant_id, base, n,
                      CASE WHEN n = 1 THEN base ELSE base || '-' || n END AS code
               FROM numbered)
UPDATE trial_offer AS target
SET code = coded.code
FROM coded
WHERE target.id = coded.id
  AND (coded.n = 1
    OR NOT EXISTS (SELECT 1
                   FROM coded bare
                   WHERE bare.tenant_id = coded.tenant_id
                     AND bare.n = 1
                     AND bare.base = coded.code))
  AND NOT EXISTS (SELECT 1
                  FROM trial_offer held
                  WHERE held.tenant_id = coded.tenant_id
                    AND held.code = coded.code);

DO
$$
    DECLARE
        r RECORD;
    BEGIN
        FOR r IN SELECT id, tenant_id, name
                 FROM trial_offer
                 WHERE code IS NULL
                 ORDER BY tenant_id, created_at, id
            LOOP
                UPDATE trial_offer
                SET code = unique_catalog_code('trial_offer'::REGCLASS, r.tenant_id,
                                               catalog_code_slug(r.name, 'offer'))
                WHERE id = r.id;
            END LOOP;
    END
$$;

ALTER TABLE trial_offer ALTER COLUMN code SET NOT NULL;

-- Every insert path that names no code (the plan editor's offers, a coupon's, `offer_wrap_coupons`)
-- gets its name's; one set explicitly takes the code's lock (`fill_catalog_code`).
CREATE TRIGGER trg_trial_offer_fill_code
    BEFORE INSERT OR UPDATE OF code ON trial_offer
    FOR EACH ROW EXECUTE FUNCTION fill_catalog_code('offer');
