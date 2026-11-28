-- Data pipeline: each tenant's warehouse export to a bucket it owns (EE intelligence module).

-- One S3-compatible destination per tenant (AWS, GCS through its S3 API, R2, MinIO, …).
CREATE TABLE data_pipeline_destination
(
    tenant_id         UUID PRIMARY KEY REFERENCES tenant (id) ON DELETE CASCADE,
    endpoint          TEXT      NOT NULL,
    region            TEXT      NOT NULL,
    bucket            TEXT      NOT NULL,
    prefix            TEXT      NOT NULL DEFAULT '',
    path_style        BOOLEAN   NOT NULL DEFAULT false,
    access_key_id     TEXT      NOT NULL,
    -- Sealed with the store's crypt key.
    secret_access_key TEXT      NOT NULL,
    enabled           BOOLEAN   NOT NULL DEFAULT true,
    hour_utc          SMALLINT  NOT NULL DEFAULT 3 CHECK (hour_utc BETWEEN 0 AND 23),
    next_run_at       TIMESTAMP NOT NULL,
    verified_at       TIMESTAMP,
    created_by        UUID REFERENCES "user" (id) ON DELETE SET NULL,
    created_at        TIMESTAMP NOT NULL DEFAULT now(),
    updated_at        TIMESTAMP NOT NULL DEFAULT now()
);
CREATE INDEX idx_data_pipeline_destination_due ON data_pipeline_destination (next_run_at) WHERE enabled;

-- Each export: a full snapshot of every exported view, written under `location`.
CREATE TABLE data_pipeline_run
(
    id          UUID PRIMARY KEY,
    tenant_id   UUID      NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    trigger     TEXT      NOT NULL CHECK (trigger IN ('SCHEDULE', 'MANUAL')),
    started_at  TIMESTAMP NOT NULL DEFAULT now(),
    finished_at TIMESTAMP,
    succeeded   BOOLEAN   NOT NULL DEFAULT false,
    error       TEXT,
    location    TEXT,
    -- Per view: name, rows, bytes.
    tables      JSONB     NOT NULL DEFAULT '[]'::jsonb,
    bytes       BIGINT
);
CREATE INDEX idx_data_pipeline_run_tenant ON data_pipeline_run (tenant_id, started_at DESC);
CREATE INDEX idx_data_pipeline_run_unfinished ON data_pipeline_run (started_at) WHERE finished_at IS NULL;
