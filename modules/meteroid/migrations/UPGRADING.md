# Upgrading a 2.3.x database to this release

This release adds nine migrations to a 2.3.x database. Some of them drop what 2.3.x reads: invoice columns, plan
version trial settings, `subscription.trial_duration`, the `schedule` table (plan ramps) and the one-row entitlement
key. Others make columns NOT NULL. A 2.3.x process still running against the migrated database fails its invoice,
subscription and catalog reads, so the upgrade needs downtime: stop every process of the previous version first.

## The upgrade is forward-only

There is no way back to 2.3.x by reverting migrations. The `down.sql` files only exist for development. Reverting
loses data (`invoice.issued_at` comes back empty, `subtotal_recurring` as 0, plan-version trials are rebuilt from the
plan's offer, ramps come back empty), and 2.3.x cannot read rows the new version has written. **Rollback means
restoring the backup** taken in step 3, then starting 2.3.x again.

Never roll back the image alone (`helm rollback`, or pinning the previous image) without restoring the backup: 2.3.x
does not check that the database is newer than itself, so it starts on the new schema and fails its reads. Release
builds from this one on refuse to start on a database migrated by a newer version; debug builds only warn.

The restored database knows nothing of what the new version did after the upgrade: invoices finalized and numbered,
payments and refunds taken through the payment providers, credit notes, emails and webhooks sent. Started on it, 2.3.x
bills those periods again and charges those customers a second time (a new payment transaction is a new charge for the
provider), and reissues the invoice numbers. Before restoring, export from the new database everything written since
the upgrade: finalized invoices, `payment_transaction`, `credit_note` and refunds. After restoring, keep the 2.3.x
workers stopped until it is reconciled: record those payments, void the duplicates. To limit what a rollback has to
undo, check the new version before starting its workers (steps 4 and 5).

## Procedure

1. **Run the preflights** against production (a read replica is fine, they only read), with the previous version
   still running:
   - [`preflight/entitlements_v2.sql`](preflight/entitlements_v2.sql) lists, per check and tenant, the rows the
     entitlements v2 migrations refuse (`BLOCKS`) or change (`CHANGES`, `REVIEW`, `CLEANUP`). Fix every `BLOCKS` row
     on the previous version: each check's header in the file says how. Go through the other verdicts with the
     tenants concerned.
   - [`preflight/trials_to_offers.sql`](preflight/trials_to_offers.sql) lists what moving trials into offers drops or
     changes, and (check 6) the plan ramps the release drops with the `schedule` table.

   The preflights need 2.3.0 or later. From an older release, the startup still runs the checks (step 4), in the
   same transaction as 2.3.0's migrations; to run them by hand first, upgrade to 2.3.x.

   Before going further:
   - Enterprise edition with a separate analytics server (`ANALYTICS_API_EXTERNAL_URL`): upgrade it first. A
     revenue-recognition close refuses an analytics server that does not honour `billed_through`.
2. **Stop every API and worker process of the previous version.** Metering and the web app do not use this database;
   they can keep running, though they report errors while the API is down.
   - Helm: `kubectl scale deployment <release>-meteroid-api <release>-meteroid-worker --replicas=0`, so the backup can
     be taken before `helm upgrade`. `helm upgrade` sets their replica count back; with autoscaling on, which leaves a
     deployment at zero alone, scale them back to one by hand afterwards. Scale both: the chart's default `strategy`,
     `Recreate`, works per Deployment, so a new API pod can migrate while old worker pods are still stopping. Keep
     `Recreate` for this release all the same.
   - Docker Compose: `docker compose stop meteroid-api meteroid-worker`.
3. **Back up the database** once nothing writes to it: `pg_dump`, or a snapshot of the volume or of the managed
   instance. Then check that no session will hold the release's tables: a `pg_dump` still running, BI, replication or
   CDC sessions, or an autovacuum to prevent wraparound on `invoice` or `subscription`, which does not yield to the
   release's locks. List them with `SELECT pid, state, xact_start, query FROM pg_stat_activity WHERE xact_start <
   now() - interval '1 minute'` and `SELECT * FROM pg_stat_progress_vacuum`. Otherwise every attempt of the release
   waits on them: the 120 attempts run out in about 30 minutes, the process exits and starts over.
4. **Start the new version**, its API alone first (Helm: `--set worker.replicaCount=0` on `helm upgrade`; Docker
   Compose: `docker compose up -d meteroid-api`). Until its workers start, nothing is invoiced or charged that a
   rollback would have to undo. The first process to start takes the migration lock; the others wait for it. It then:
   - runs the `BLOCKS` checks of `preflight/entitlements_v2.sql` again, and refuses to start, with nothing changed,
     if any row fails them. The error lists each check, tenant and row;
   - applies every pending migration of the release in **one transaction**. Any failure rolls the whole release back
     and the process exits with the reason: the database is left exactly as 2.3.x left it;
   - retries a migration that waited longer than its lock timeout (5 to 10 s) on a lock held by another session,
     5 s later, up to 120 times, instead of exiting.

   At 600 tenants and 220k invoices, the migrations took about 6 s, measured before the Enterprise monitor re-key
   below and the last data checks were added. Until they commit they hold exclusive locks on the tables they change.
   The transaction lifts any `statement_timeout` and `transaction_timeout` of the role or database, which would
   otherwise cancel a long backfill, or end the session, and fail the release on every start.

   On the Enterprise edition, the usage monitors are re-keyed from subscriptions to customers, each id a SHA-1
   in SQL of about 60 µs. Only active subscriptions of customers with monitor state count: their number times
   their tenant's metered features with an entitlement, plus one id per monitor found. 50k such subscriptions and
   20 features hash about a million ids, a minute or two inside the transaction; count the subscriptions with
   `SELECT count(DISTINCT s.id) FROM subscription s JOIN usage_monitor_state m ON m.customer_id = s.customer_id
   WHERE s.status IN ('ACTIVE', 'TRIAL_ACTIVE')`. A tenant with alert state but no monitor state (PostgreSQL
   restarted since the last recompute) has all its active subscriptions hashed. The Helm chart's API startup
   probe waits up to an hour, as does the API healthcheck of `docker/deploy/docker-compose.yml` (`start_period`),
   which the worker waits for. With a compose file of your own, or a release that runs longer, `docker compose up -d`
   fails with `dependency failed to start` and the worker is never created: once the API logs `Latest migration`,
   run `docker compose up -d` again.
5. **Check** that the logs show `Migration applied: ...` and `Latest migration: ...`. If a process of the previous
   version ran alongside the new one, run `preflight/entitlements_v2.sql` again: checks 6 and 15 list what it may
   have written or billed the old way. Then start the workers (Helm: `helm upgrade` without the override; Docker
   Compose: `docker compose up -d`).

If the new version refuses to start, read its error, fix the rows it lists, and start it again: nothing was written.
One transaction takes about 1,900 lock entries (a v2.3.3 upgrade measured 1,861): a server with few
`max_connections` can fail it with `out of shared memory` (`You might need to increase max_locks_per_transaction`). Raise `max_locks_per_transaction`
(256 is plenty), restart PostgreSQL, and start the new version again.
If it fails for another reason and you want to go back, stop it, restore the backup, and start 2.3.x. A failed start
wrote nothing; once the new version has run, read "The upgrade is forward-only" above before restoring.

## A database migrated by a `main` or pre-release build

A `main` or pre-release build applies migrations no release has, so no release can upgrade that schema. The new version refuses to start on it, with nothing changed, and its
error lists the versions it does not know. When they all predate the release's first migration, the error says a
pre-release build migrated the database.

Restore the database's 2.3.x backup and upgrade that, or, for a test database, reset it. Do not delete the unknown
rows from `__diesel_schema_migrations`: the schema they changed stays changed.

## What changes after the upgrade

- **Enterprise client check.** `GET /api/client/v1/entitlements/{feature}/check` keeps v2.3.3's response and errors.
  It takes `subscription_id` (answered with a `Deprecation` header) and refuses `group[...]` (400), as the server
  check does. `POST /api/client/v1/entitlements/check` is new and answers API v2's shape.
- **v1 `usage_filter`.** Filters are resources now. A filter set at creation keeps working when a resource type is
  keyed by its property alone; otherwise the create is refused (400): create the type first, or subscribe with
  `resource_id`. A create is refused (400) when one of the plan's usage metrics is not attributed to the filter's
  type. A filter can no longer be changed or removed once the subscription is active (400): cancel and subscribe for
  the other resource.
- **Carried debts.** At the first worker start, invoices holding carried debts no later invoice will take are
  reopened, once. Receivables rise; nothing is charged and reminders stay stopped for the operator. The log lists
  each reopened invoice.
- **Stripe, three-decimal currencies and MGA.** A KWD, BHD, JOD, OMR or TND amount not ending in 0, or a fractional
  MGA amount, is not sent to Stripe. The invoice stays payable and no decline is recorded; collect it another way.
- **Stripe, ISK, UGX and MGA.** Amounts are now sent in Stripe's units. Settle or cancel pending payments in these
  currencies before upgrading. A payment pending across the upgrade stays pending, and a refund of an older payment
  is refused by Stripe; both need manual handling.
- **Recognized revenue.** Analytics figures are recomputed over the first runs and can differ from earlier exports by
  one minor unit per item per day. Item totals do not change.
- **Cancellation email.** The subscription-cancelled email is off for existing invoicing entities. Turn it on in
  Settings, Customer emails, Emails: "Cancellation confirmed".
- **Webhooks.** An endpoint receiving all events keeps receiving API v1's event types while it is on API v1's
  payloads. Upgrading the endpoint's version (the endpoint's Advanced tab, or `api_version` on API v2) adds the
  event types added since, `payment.succeeded` among them. An endpoint listing its event types receives exactly
  those.
- **Helm.** The update strategy defaults to `Recreate`, so every deploy has a short API outage. For a release whose
  notes allow it, set `api.strategy` to `{type: RollingUpdate, rollingUpdate: {maxSurge: 1, maxUnavailable: 0}}`
  (`worker.strategy`: `maxSurge: 0, maxUnavailable: 1`).
- **Usage ingestion during the upgrade.** Metering keeps running, but it validates keys through the API: a key's
  cached validation lasts up to two minutes, after which direct ingestion is refused (HTTP 401) until the API is
  back. REST ingestion goes through the API and is down with it. Clients must buffer and retry.
