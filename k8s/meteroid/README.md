# Meteroid Helm Chart

Deploys the Meteroid API, worker, metering and web app. Each chart release pins the images of the same Meteroid
release: chart `2.0.0` runs `ghcr.io/meteroid-oss/{meteroid-api,meteroid-worker,metering-api,meteroid-web}:v2.0.0`.
These images include the Enterprise modules. Under the [Enterprise license](../../editions/enterprise/LICENSE),
they are free for companies under 50 employees and €2M in annual revenue, larger companies need a commercial license, and a
license unlocks the paid features (see Licensing).

To run the open-source edition only, set `edition: oss`: the chart then runs the AGPL images built from the public
repository, `ghcr.io/meteroid-oss/{meteroid-oss-api,meteroid-oss-worker,meteroid-oss-metering,meteroid-oss-web}`, and
leaves out the license settings. Both editions share the same database, so you can switch either way.

## Prerequisites

The chart deploys the application only. It connects to:

- **PostgreSQL** with the [`pgmq`](https://github.com/pgmq/pgmq) extension available: the migrations run `CREATE EXTENSION pgmq`.
  We publish Postgres images that include it: `ghcr.io/meteroid-oss/meteroid-postgres:18.3-cnpg` for CloudNativePG and
  `ghcr.io/meteroid-oss/meteroid-postgres:18.3-standard`.
- **Kafka**. The defaults expect SASL/SCRAM-SHA-512 (`global.kafka.*`).
- **ClickHouse** with Keeper (or ZooKeeper). The migrations create `Replicated*MergeTree` tables `ON CLUSTER`
  `global.clickhouse.clusterName`, and the ClickHouse user needs `named_collection_control` and, for SQL access,
  `access_management` (it creates the per-tenant users, roles and row policies).
- **S3-compatible object storage** (`global.objectStore.*`).
- **Traefik** for the default `IngressRoute`s, or set `ingress.useIngressRoute: false` for a standard `Ingress`.

Optional: Redis (`global.redis.url`), which rate limits the API and shares caches across replicas (without it, the API is
not rate limited), and SMTP (`global.smtp.*`).

## Install

```bash
helm install meteroid oci://ghcr.io/meteroid-oss/charts/meteroid --version <version> -f values.yaml
```

Releases are listed on the [package page](https://github.com/orgs/meteroid-oss/packages/container/package/charts%2Fmeteroid).

## Configuration

See [`values.yaml`](values.yaml). The values you will set in most installs:

| Value | Description |
|---|---|
| `global.publicAppUrl`, `global.publicApiUrl`, `global.publicRestApiUrl` | Public URLs of the web app, gRPC API and REST API |
| `ingress.hosts`, `ingress.tls` | The same hosts, and their TLS secret |
| `global.secrets.existingSecretName` | Secret holding the keys below. Leave empty to have the chart create it from `global.secrets.*` |
| `global.secrets.databaseUrl`, `jwtPrivateKey`, `internalApiSecret` | Required. Use long random strings for the two secrets |
| `global.secrets.secretsCryptkey` | Required. Exactly 32 ASCII characters, e.g. `openssl rand -hex 16`. It encrypts the connector credentials stored in Postgres: keep it, as changing it makes them unreadable |
| `global.kafka.*`, `global.clickhouse.*`, `global.objectStore.uri` | Kafka, ClickHouse and object storage |
| `global.webhooks.*` | Outbound webhook delivery, e.g. an egress proxy. Private and internal destinations are refused unless `allowPrivateDestinations` is set |
| `global.smtp.host`, `from`, `customerFromAddr`, `replyTo` | Email delivery. `from` is required with a host; customer emails go out from `customerFromAddr`, by default the address of `from`. Credentials: `global.secrets.smtp.*` |
| `global.secrets.kafka.password`, `clickhouse.password`, `redis.password` | Their credentials |
| `edition` | `enterprise` (default) or `oss`: the images the chart runs, and whether it sets the license settings |
| `global.imageRegistry`, `global.imagePullSecrets` | Registry host of the Meteroid images (default `ghcr.io`), without `meteroid-oss`, and the pull secrets of every pod. See [Private or air-gapped registry](#private-or-air-gapped-registry) |
| `<component>.image.repository`, `<component>.image.tag` | Another image, over `global.imageRegistry`. The defaults are the edition's image and the chart's `appVersion` |
| `<component>.resources`, `<component>.autoscaling` | Unset by default; autoscaling needs CPU requests |
| `<component>.extraEnv` | Extra environment variables for a component |
| `api.strategy`, `worker.strategy` | The deployments' update strategy: `Recreate` (default) or `RollingUpdate`, with `rollingUpdate` settings. See [Upgrading](#upgrading) |

Components are `api`, `worker`, `metering` and `web`. The worker runs the scheduled jobs and queue consumers. Until
2.1 the chart also reads the former `scheduler` key, over `worker`: move its settings to `worker`.

## Upgrading

The API and worker run the database migrations when they start. The migrations of a release can drop columns and
tables the previous release reads, so its pods must not keep serving once the new ones have migrated. That is why the
API and worker deployments default to `strategy: {type: Recreate}`, so an upgrade has a short downtime. Recreate works
per Deployment: it stops a deployment's old pods before its own new ones start, but a new API pod can migrate while
old worker pods are still stopping. Before a release that migrates, scale both the API and the worker to zero, then
`helm upgrade`. Metering and the web app keep rolling updates.

Set `RollingUpdate` only for a release whose notes say its pods can run alongside the previous release's:

```yaml
api:
  strategy:
    type: RollingUpdate
    rollingUpdate: {maxSurge: 1, maxUnavailable: 0}
worker:
  strategy:
    type: RollingUpdate
    rollingUpdate: {maxSurge: 0, maxUnavailable: 1}
```

The API's startup probe waits up to 60 minutes (`api.httpStartupProbe.failureThreshold`, 720, times its
`periodSeconds`, 5) while the migrations run: a lock held by another connection is retried 120 times, each try
waiting up to 10 s for the lock then 5 s, and each try runs the release again up to the lock. Lower it only with
the release's own run time measured; a probe that gives up first restarts the pod, which starts the release over.

Upgrades are forward-only: rolling back means restoring a backup of the database taken before the upgrade, then
installing the previous chart version. Before upgrading a 2.3.x installation, run the preflights, scale the API and
worker to zero, back up the database, then `helm upgrade`, as described in
[`modules/meteroid/migrations/UPGRADING.md`](../../modules/meteroid/migrations/UPGRADING.md).

## Private or air-gapped registry

To pull every image from a registry you run (Harbor, Nexus, Artifactory, GitLab, ...), copy the images into it, keeping
their `meteroid-oss/<name>` path, then point the chart at it:

```yaml
global:
  imageRegistry: registry.example.com
  imagePullSecrets:
    - name: regcred
```

The API, worker, metering and web pods then run `registry.example.com/meteroid-oss/<name>:<tag>` with that pull secret.
`global.imageRegistry` is the registry host only, without `meteroid-oss` (unlike `METEROID_REGISTRY` in Docker Compose,
which includes it). The former top-level `imagePullSecrets` key is still read.

In an umbrella chart, a parent's `global.imageRegistry` now also applies to the Meteroid images: if your proxy does not
mirror ghcr.io, override `<component>.image.repository`. To list the images to copy, and copy them with every
architecture:

```bash
helm template meteroid oci://ghcr.io/meteroid-oss/charts/meteroid --version <version> -f values.yaml | grep 'image:'
skopeo copy --all docker://ghcr.io/meteroid-oss/meteroid-api:<tag> docker://registry.example.com/meteroid-oss/meteroid-api:<tag>
```

The chart itself can be mirrored the same way: `helm pull oci://ghcr.io/meteroid-oss/charts/meteroid --version <version>`,
then `helm push meteroid-<version>.tgz oci://registry.example.com/charts`.

Without internet access, also set `global.usageTelemetry: false`, and point the API and worker at a reachable rates API
with `METEROID_RATES_URL` in `<component>.extraEnv`. The historical rates backfill always reads it; an
`OPENEXCHANGERATES_API_KEY` only replaces it for the live rates. When no rates API answers, the API still starts: it logs
a warning and retries the historical rates backfill on its next start.

A custom rates URL must mirror the default rates API, `https://api.metero.id/oss/v1`: `GET {url}/historical-rates` returns
the history as Parquet (`base_currency` USD, `timestamp` in Unix seconds, a column per currency), and
`GET {url}/rates/{base}?symbols=...` the latest rates as OpenExchangeRates-style JSON (`base`, `rates`, `timestamp`).

## Licensing

With `edition: enterprise`, the default, an instance without a license runs the free tier. To unlock the licensed features, either:

- set `global.secrets.licenseKey` (or the `license-key` key of your existing secret) to a license key, or
- activate a code in Settings > License; the instance then refreshes its license from `global.licenseServerUrl`
  (by default Meteroid's).

A license is bound to one installation, by the instance id shown in Settings > License. On an instance with several
organizations, set `global.adminOrganizationId` to the organization that manages the license.

## Development

```bash
helm lint --strict k8s/meteroid -f k8s/meteroid/ci/minimal-values.yaml
```

The chart in the repository has version `0.0.0` and `appVersion: latest`; the release workflow sets both from the release tag.
