-- A rate card kept in sync with a price source (the LLM model catalog): each key's rate is the
-- source's, times the card's markup (or the key's override), in each currency at a fixed rate
-- per unit of the source's. A key set by hand is pinned: the sync no longer writes it.
-- A long transaction of a serving pod fails this run instead of queueing every query behind it;
-- the next start retries.
SET LOCAL lock_timeout = '5s';

CREATE TABLE rate_card_sync
(
    rate_card_id   UUID PRIMARY KEY REFERENCES rate_card (id) ON DELETE CASCADE,
    tenant_id      UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    source         TEXT        NOT NULL,
    markup         NUMERIC     NOT NULL CHECK (markup > 0),
    -- {"USD": "1", "EUR": "0.92"}: the currencies written, each per unit of the source's.
    currencies     JSONB       NOT NULL,
    -- The source's subsets followed (the catalog's providers); all when empty.
    scope          TEXT[]      NOT NULL DEFAULT '{}',
    -- [{"key": ["gpt-4.1", "*"], "markup": "1.5"}, {"key": [...], "pinned": true},
    --  {"key": ["fast", "*"], "source_key": ["gpt-4.1-mini", "*"]}]
    overrides      JSONB       NOT NULL DEFAULT '[]',
    paused         BOOLEAN     NOT NULL DEFAULT FALSE,
    synced_at      TIMESTAMPTZ,
    source_version TEXT,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX rate_card_sync_source ON rate_card_sync (source) WHERE NOT paused;
CREATE INDEX rate_card_sync_tenant ON rate_card_sync (tenant_id);
