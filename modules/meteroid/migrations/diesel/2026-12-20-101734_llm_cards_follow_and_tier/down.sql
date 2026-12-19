-- The cards keyed by pricing tier as the up migration made them lose it; a key of another tier
-- than `*` has no place on them and goes.
CREATE TEMP TABLE tiered_card ON COMMIT DROP AS
SELECT c.id, array_position(c.dimensions, 'pricing_tier') AS at
FROM rate_card c
         JOIN rate_card_sync s ON s.rate_card_id = c.id
WHERE s.source = 'llm_models'
  AND c.dimensions[cardinality(c.dimensions)] = 'pricing_tier';

DELETE
FROM rate_card_entry e
    USING tiered_card t
WHERE e.rate_card_id = t.id
  AND e.key[t.at] <> '*';

-- Entries are never edited once written, but here every key only loses the dimension:
-- the guard is off for this one update, inside this migration's transaction.
ALTER TABLE rate_card_entry DISABLE TRIGGER trg_rate_card_entry_is_dated;

UPDATE rate_card_entry e
SET key = e.key[1:t.at - 1]
FROM tiered_card t
WHERE e.rate_card_id = t.id;

ALTER TABLE rate_card_entry ENABLE TRIGGER trg_rate_card_entry_is_dated;

UPDATE rate_card_sync s
SET overrides = (SELECT coalesce(jsonb_agg(
                                         o || jsonb_build_object('key', (o -> 'key') - (t.at - 1))
                                             || CASE
                                                    WHEN o ? 'source_key' AND jsonb_typeof(o -> 'source_key') = 'array'
                                                        THEN jsonb_build_object('source_key', (o -> 'source_key') - (t.at - 1))
                                                    ELSE '{}'::jsonb END
                                         ORDER BY n), '[]'::jsonb)
                 FROM jsonb_array_elements(s.overrides) WITH ORDINALITY AS e(o, n))
FROM tiered_card t
WHERE s.rate_card_id = t.id;

UPDATE rate_card c
SET dimensions = c.dimensions[1:t.at - 1]
FROM tiered_card t
WHERE c.id = t.id;

ALTER TABLE rate_card_sync DROP COLUMN follows_rate_card_id;
