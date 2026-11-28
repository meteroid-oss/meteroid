-- The workflow steps billed, appended as runs advance: a run's billed steps sum its rows. Kept
-- after its run is purged, for what reads usage (our billing) to catch up.
CREATE TABLE workflow_usage (
    id          UUID PRIMARY KEY,
    tenant_id   UUID NOT NULL REFERENCES tenant (id) ON DELETE CASCADE,
    workflow_id UUID NOT NULL,
    run_id      UUID NOT NULL,
    steps       INTEGER NOT NULL CHECK (steps > 0),
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX workflow_usage_run_idx ON workflow_usage (run_id);
-- A plan's step quota, counted over its window.
CREATE INDEX workflow_usage_tenant_idx ON workflow_usage (tenant_id, recorded_at) INCLUDE (steps);
CREATE INDEX workflow_usage_recorded_idx ON workflow_usage (recorded_at, id);

-- A tenant's finished runs, purged after its plan's retention.
CREATE INDEX workflow_run_tenant_finished_idx ON workflow_run (tenant_id, finished_at)
    WHERE finished_at IS NOT NULL;
