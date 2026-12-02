-- $1 customer, $2 tenant, $3..$9 the touch, $10 touched_at, $11 motion, $12 partner,
-- $13 captured_via, $14 now, $15 overwrite the recorded touch, $16 created_via.
-- `created_via` is written only with the row: how a customer was created never changes.
INSERT INTO customer_acquisition (customer_id, tenant_id, source, medium, campaign, content, term,
                                  landing_page, referrer, touched_at, motion, partner, captured_via,
                                  created_at, updated_at, created_via)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $14, $16)
ON CONFLICT (customer_id) DO UPDATE SET
    (source, medium, campaign, content, term, landing_page, referrer, touched_at, captured_via) =
        (SELECT CASE WHEN keep THEN customer_acquisition.source ELSE EXCLUDED.source END,
                CASE WHEN keep THEN customer_acquisition.medium ELSE EXCLUDED.medium END,
                CASE WHEN keep THEN customer_acquisition.campaign ELSE EXCLUDED.campaign END,
                CASE WHEN keep THEN customer_acquisition.content ELSE EXCLUDED.content END,
                CASE WHEN keep THEN customer_acquisition.term ELSE EXCLUDED.term END,
                CASE WHEN keep THEN customer_acquisition.landing_page ELSE EXCLUDED.landing_page END,
                CASE WHEN keep THEN customer_acquisition.referrer ELSE EXCLUDED.referrer END,
                CASE WHEN keep THEN customer_acquisition.touched_at ELSE EXCLUDED.touched_at END,
                CASE WHEN keep THEN customer_acquisition.captured_via ELSE EXCLUDED.captured_via END
         -- Kept unless overwritten: a touch recorded, or an empty write, never replaces it.
         FROM (SELECT NOT $15
                          AND ((customer_acquisition.source IS NOT NULL
                            OR customer_acquisition.medium IS NOT NULL
                            OR customer_acquisition.campaign IS NOT NULL
                            OR customer_acquisition.content IS NOT NULL
                            OR customer_acquisition.term IS NOT NULL
                            OR customer_acquisition.landing_page IS NOT NULL
                            OR customer_acquisition.referrer IS NOT NULL)
                          OR (EXCLUDED.source IS NULL AND EXCLUDED.medium IS NULL
                            AND EXCLUDED.campaign IS NULL AND EXCLUDED.content IS NULL
                            AND EXCLUDED.term IS NULL AND EXCLUDED.landing_page IS NULL
                            AND EXCLUDED.referrer IS NULL)) AS keep) k),
    -- Edited in the app, motion and partner are what the form holds; elsewhere (a creation in
    -- the app included) a write adds.
    motion     = CASE WHEN $13 = 'APP' AND $16 IS NULL THEN EXCLUDED.motion
                      ELSE coalesce(EXCLUDED.motion, customer_acquisition.motion) END,
    partner    = CASE WHEN $13 = 'APP' AND $16 IS NULL THEN EXCLUDED.partner
                      ELSE coalesce(EXCLUDED.partner, customer_acquisition.partner) END,
    updated_at = EXCLUDED.updated_at
RETURNING *
