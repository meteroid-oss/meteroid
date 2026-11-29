-- The plan list counts each plan's active subscriptions through its versions; status is included
-- so the count reads the index alone.
--
-- CONCURRENTLY, so writers are never locked out (metadata.toml sets
-- run_in_transaction = false). This file must stay a SINGLE statement. If a run fails it
-- leaves an INVALID index that IF NOT EXISTS will not replace: drop it by hand, then re-run.
CREATE INDEX CONCURRENTLY IF NOT EXISTS subscription_tenant_plan_version_idx
    ON subscription (tenant_id, plan_version_id) INCLUDE (status);
