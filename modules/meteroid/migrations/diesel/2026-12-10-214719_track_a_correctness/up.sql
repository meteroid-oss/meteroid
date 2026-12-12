SET LOCAL lock_timeout = '5s';

-- invoice usage snapshot
-- The usage a finalized invoice billed: per usage line, each metering read it was priced from (its
-- own window and parameters) and group of dimensions, before unit conversion.
CREATE TABLE IF NOT EXISTS invoice_usage_snapshot
(
    id               UUID PRIMARY KEY,
    tenant_id        UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    invoice_id       UUID        NOT NULL REFERENCES invoice (id) ON DELETE CASCADE,
    -- The line's `local_id` in `invoice.line_items`, which holds its billed quantity and dates.
    line_id          TEXT        NOT NULL,
    metric_id        UUID        NOT NULL,
    -- The metric's own definition hash; the read's other parameters are kept beside it.
    definition_hash  TEXT        NOT NULL,
    -- The dimensions the line's rate cards grouped the read by, sorted.
    rated_dimensions JSONB       NOT NULL DEFAULT '[]',
    -- Which of the customer's events the read counted (the subscription's usage attribution).
    usage_scope      JSONB       NOT NULL DEFAULT '{"segments": []}',
    window_start     TIMESTAMP   NOT NULL,
    window_end       TIMESTAMP   NOT NULL,
    group_key        JSONB       NOT NULL DEFAULT '{}',
    aggregate        NUMERIC     NOT NULL,
    -- When metering answered the read.
    read_at          TIMESTAMPTZ NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS invoice_usage_snapshot_read_group_idx
    ON invoice_usage_snapshot (tenant_id, invoice_id, line_id, metric_id, window_start, window_end,
                               group_key);

-- A finalized invoice's usage line whose reads were not kept, and why.
CREATE TABLE IF NOT EXISTS invoice_usage_not_captured
(
    tenant_id   UUID        NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    invoice_id  UUID        NOT NULL REFERENCES invoice (id) ON DELETE CASCADE,
    line_id     TEXT        NOT NULL,
    metric_id   UUID        NOT NULL,
    reason      TEXT        NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (tenant_id, invoice_id, line_id)
);
