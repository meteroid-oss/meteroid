SET LOCAL lock_timeout = '5s';

-- A synced card that follows another one: it takes that card's markup, currencies and pause on
-- each sync (the LLM cards of units and of the cost beyond tokens follow the LLM price card).
ALTER TABLE rate_card_sync
    ADD COLUMN follows_rate_card_id UUID REFERENCES rate_card_sync (rate_card_id) ON DELETE SET NULL;

-- The cards following the LLM catalog by token class gain the pricing tier (priority, batch, a
-- long-context band). Each key they have, and each key their sync settings name, takes `*` for
-- it: what they price stays the price of any tier, so the same calls bill the same.
CREATE TEMP TABLE tiered_card ON COMMIT DROP AS
SELECT c.id
FROM rate_card c
         JOIN rate_card_sync s ON s.rate_card_id = c.id
WHERE s.source = 'llm_models'
  AND 'token_class' = ANY (c.dimensions)
  AND NOT 'pricing_tier' = ANY (c.dimensions)
  AND cardinality(c.dimensions) < 4;

UPDATE rate_card
SET dimensions = dimensions || 'pricing_tier'::text
WHERE id IN (SELECT id FROM tiered_card);

-- Entries are never edited once written, but here every key only gains the new dimension:
-- the guard is off for this one update, inside this migration's transaction.
ALTER TABLE rate_card_entry DISABLE TRIGGER trg_rate_card_entry_is_dated;

UPDATE rate_card_entry
SET key = key || '*'::text
WHERE rate_card_id IN (SELECT id FROM tiered_card);

ALTER TABLE rate_card_entry ENABLE TRIGGER trg_rate_card_entry_is_dated;

UPDATE rate_card_sync
SET overrides = (SELECT coalesce(jsonb_agg(
                                         o || jsonb_build_object('key', (o -> 'key') || '"*"'::jsonb)
                                             || CASE
                                                    WHEN o ? 'source_key' AND jsonb_typeof(o -> 'source_key') = 'array'
                                                        THEN jsonb_build_object('source_key', (o -> 'source_key') || '"*"'::jsonb)
                                                    ELSE '{}'::jsonb END
                                         ORDER BY n), '[]'::jsonb)
                 FROM jsonb_array_elements(overrides) WITH ORDINALITY AS e(o, n))
WHERE rate_card_id IN (SELECT id FROM tiered_card);
