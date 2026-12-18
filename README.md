<div align="center">
  <a href="https://www.meteroid.com?utm_source=github" target="_blank">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/meteroid-logo-wordmark--dark.svg">
    <img alt="Meteroid: open-source usage-based billing and subscription management" src="assets/meteroid-logo-wordmark--light.svg" width="280"/>
  </picture>
  </a>
</div>

<h3 align="center">
  Open-source usage-based billing for SaaS, AI and infrastructure companies
</h3>

<p align="center">
  Usage metering · Pricing · Subscriptions · Prepaid credit · Entitlements · Quotes · Invoicing · Payments · Revenue analytics
</p>

<p align="center">
 <a href="https://github.com/meteroid-oss/meteroid/stargazers"><img src="https://img.shields.io/github/stars/meteroid-oss/meteroid" alt="GitHub stars"></a>
  <a href="https://github.com/meteroid-oss/meteroid/releases/latest">
    <img src="https://img.shields.io/github/v/release/meteroid-oss/meteroid?label=release" alt="Latest release">
  </a>
  <img src="https://img.shields.io/badge/status-production-brightgreen" alt="Production">
  <a href="#license">
    <img src="https://img.shields.io/badge/license-AGPL%20v3%20%2B%20Enterprise-blue" alt="License">
  </a>
   <a href="https://go.meteroid.com/discord?utm_source=github">
    <img src="https://img.shields.io/discord/1202199422910595155?logo=discord&logoColor=white&label=discord" alt="Discord">
  </a>
</p>

<p align="center">
  <a href="https://app.meteroid.com/registration?source=github-readme-hero"><b>Try Meteroid Cloud</b></a> ·
  <a href="#quick-start"><b>Self-host</b></a> ·
  <a href="https://docs.meteroid.com"><b>Documentation</b></a> ·
  <a href="#sdks-and-api"><b>SDKs and API</b></a> ·
  <a href="https://go.meteroid.com/discord?utm_source=github"><b>Discord</b></a>
</p>

**Meteroid** is a billing and metering platform for SaaS, AI and infrastructure companies, and an open-source
alternative to Stripe Billing and Chargebee. It meters usage, prices it with your plans and contracts, and
runs the whole cycle from quote to invoice, payment and revenue reporting, for subscription, usage-based,
prepaid-credit and hybrid pricing. Self-host it or use Meteroid Cloud.

<p align="center">
  <img src="assets/readme-home.png" alt="Meteroid home: overdue invoices, quotes awaiting signature and churn risk needing attention, usage revenue, cash collected, paying customers, and MRR over 30 days with its movements and biggest changes by customer" width="900">
</p>

> [!TIP]
> **Just want to try it?** Spin up a free workspace on
> [Meteroid Cloud](https://app.meteroid.com/registration?source=github-readme-hero): ready in seconds, no
> credit card. Run by an EU company and hosted in the EU, with no US sub-processors.

## Built for usage-based businesses

- **AI companies:** meter tokens or requests and price them per model with
  [rate cards](https://docs.meteroid.com/pricing/rate-cards), sell prepaid credit in your own [credit units](https://docs.meteroid.com/credits/credit-units),
  top up automatically, and stop customers at zero with live balances and [spend limits](https://docs.meteroid.com/credits/spend-limits).
- **Infrastructure and cloud providers:** bill each of a customer's [workspaces, projects or sites](https://docs.meteroid.com/resources/overview)
  on its own, price usage by region or tier, and sell [annual commitments with overage](https://docs.meteroid.com/guides/annual-commitment-with-overage)
  and [volume agreements](https://docs.meteroid.com/contracts/volume-agreements).
- **SaaS and API companies:** seats, add-ons and usage in one plan, trials, phases and offers, self-service changes in the
  [customer portal](https://docs.meteroid.com/portal/overview), and [price increases](https://docs.meteroid.com/subscriptions/rollouts) carried to existing customers on their renewal.

## Features

<table>
  <tr>
    <td><img src="assets/readme-subscription.png" alt="An Enterprise subscription in Meteroid: a one-time onboarding fee, platform fee, per-agent seats and included AI credits with rollover, a monthly minimum, the AI credit balance, and a warning that the customer is on track to use 72% of its commitment"></td>
    <td><img src="assets/readme-customer.png" alt="A customer in Meteroid: AI credit balance, recurring revenue in the reporting currency, next invoice, AI usage against the plan's monthly limit, and invoice history"></td>
    <td><img src="assets/readme-quotes.png" alt="A signed quote in Meteroid: onboarding, platform fee, per-agent seats and included AI credits, its timeline from published to signed, the signer, and the activity log"></td>
  </tr>
</table>

- [**Usage metering:**](https://docs.meteroid.com/metering/overview) turn raw events into [billable metrics](https://docs.meteroid.com/metering/billable-metrics)
  in real time, with filters, grouping and a live preview. Events are deduplicated at ingestion, can be
  [corrected](https://docs.meteroid.com/metering/correcting-events) while their period is open, and imported from CSV.
- [**Pricing:**](https://docs.meteroid.com/pricing/overview) flat, per-unit, tiered, volume, package, matrix and capacity pricing in
  versioned plans, sold monthly and annually in several currencies. [Rate cards](https://docs.meteroid.com/pricing/rate-cards) by event
  property, [phases](https://docs.meteroid.com/pricing/phases) for ramps and yearly increases, [offers and trials](https://docs.meteroid.com/pricing/offers-and-trials),
  [coupons](https://docs.meteroid.com/pricing/coupons), [add-ons](https://docs.meteroid.com/pricing/add-ons) and [purchase links](https://docs.meteroid.com/pricing/storefront).
- [**Contracts:**](https://docs.meteroid.com/contracts/contract-terms) terms that renew with notice and a price uplift,
  [minimum commitments](https://docs.meteroid.com/contracts/minimum-commitments) with true-ups, [volume agreements](https://docs.meteroid.com/contracts/volume-agreements)
  and [account hierarchies](https://docs.meteroid.com/customers/account-hierarchy).
- [**Subscriptions:**](https://docs.meteroid.com/subscriptions/what-is-a-subscription) plan changes, seats and add-ons mid-cycle with
  proration, cancellations that credit what was paid in advance, [renewals](https://docs.meteroid.com/subscriptions/renewals),
  [rollouts](https://docs.meteroid.com/subscriptions/rollouts) of new prices, and [hosted checkout](https://docs.meteroid.com/subscriptions/check-out).
- [**Prepaid credit:**](https://docs.meteroid.com/credits/overview) wallets with grants, priorities and expiry on an append-only ledger,
  [credit units](https://docs.meteroid.com/credits/credit-units), [credit packs](https://docs.meteroid.com/credits/credit-packs) in plans,
  [top-ups](https://docs.meteroid.com/credits/top-ups), promotional credit and [spend limits](https://docs.meteroid.com/credits/spend-limits).
- [**Entitlements:**](https://docs.meteroid.com/entitlements/overview) features and limits granted by plans, add-ons and overrides, per
  customer or per workspace, with a real-time [access check](https://docs.meteroid.com/entitlements/checking-access).
- [**Quotes and CPQ:**](https://docs.meteroid.com/quotes/introduction) quotes that become subscriptions when signed, several signers and
  verified [signatures](https://docs.meteroid.com/quotes/signatures), [templates, approvals and revisions](https://docs.meteroid.com/quotes/cpq).
- [**Invoicing:**](https://docs.meteroid.com/invoices/managing-invoices) invoices and [credit notes](https://docs.meteroid.com/credit-notes/create-and-manage-credit-notes)
  in nine languages, e-invoicing as Factur-X or XRechnung, several invoicing entities,
  [consolidated invoices](https://docs.meteroid.com/invoices/consolidation) and [usage annexes](https://docs.meteroid.com/invoices/annexes).
- [**Payments and retention:**](https://docs.meteroid.com/integrations/general-information) Stripe, GoCardless, Mollie and Stancer,
  [payment recovery](https://docs.meteroid.com/retention/payment-recovery) with retries and reminders, refunds, and a
  [cancel flow](https://docs.meteroid.com/retention/cancel-flow).
- [**Customer portal:**](https://docs.meteroid.com/portal/overview) customers manage their plan, seats, add-ons, invoices, payment methods
  and credit, under [policies](https://docs.meteroid.com/portal/policies) you set, standalone or [embedded](https://docs.meteroid.com/portal/embedding) in your product.
- [**Revenue intelligence:**](https://docs.meteroid.com/analytics/overview) MRR and revenue [reports](https://docs.meteroid.com/analytics/reports),
  [dashboards](https://docs.meteroid.com/analytics/dashboards), [signals](https://docs.meteroid.com/analytics/signals) on accounts that need action,
  [activation](https://docs.meteroid.com/analytics/activation), [segments](https://docs.meteroid.com/analytics/segments) and [targets](https://docs.meteroid.com/finance/targets).
- [**Finance and tax:**](https://docs.meteroid.com/finance/exports) invoice registers, AR aging, VAT returns and the EC Sales List,
  [taxes](https://docs.meteroid.com/finance/taxes) per invoicing entity, [DATEV](https://docs.meteroid.com/finance/datev) and [Pennylane](https://docs.meteroid.com/integrations/pennylane) exports.
- [**Platform:**](https://docs.meteroid.com/connect/express) bill on behalf of your own users with Connect, issue
  [licenses](https://docs.meteroid.com/platform/licensing) for software your customers install, and [white-label](https://docs.meteroid.com/platform/white-label)
  the portal, checkout and emails.
- [**Teams and security:**](https://docs.meteroid.com/settings/members-and-roles) roles, two-factor authentication,
  [SSO](https://docs.meteroid.com/settings/single-sign-on), an [audit log](https://docs.meteroid.com/settings/audit-log), and separate
  [development, staging and production tenants](https://docs.meteroid.com/settings/tenants).
- **Integrations:** [HubSpot](https://docs.meteroid.com/integrations/hubspot), [Pennylane](https://docs.meteroid.com/integrations/pennylane), signed
  [webhooks](https://docs.meteroid.com/developers/webhooks), and a [migration guide from Stripe Billing](https://docs.meteroid.com/migration/stripe-migration-guide).

## Performance, reliability and security

- **Built for event volume.** The services are written in Rust. Events flow through Kafka into ClickHouse, written
  in batches and deduplicated per event and customer over 35 days. The API, workers and metering scale out as
  replicas: workers share their queues through Postgres with leases, and singleton jobs elect a leader.
- **Safe to retry.** Every write of the REST API takes an `Idempotency-Key`, and API versions are dated
  (`Meteroid-Version`) and checked for breaking changes in CI. Events are published in the same transaction as the
  change that causes them. Webhooks are signed per [Standard Webhooks](https://www.standardwebhooks.com) and retried
  with backoff, 8 attempts over about 28 hours.
- **No cent lost.** Amounts are integer minor units, rounded once, half away from zero. An amount split in parts
  is divided by largest remainder, so the parts add up to it exactly.
- **Secrets protected at rest.** Secret API keys are hashed with Argon2id. Payment provider credentials and OAuth
  tokens are encrypted with ChaCha20-Poly1305. Incoming Stripe and GoCardless webhooks are verified by signature.
- **Access control.** Roles, two-factor authentication with an authenticator app or a passkey, SSO over OIDC, and
  audit and security logs. Tenant isolation is covered by tests that try to read and change another tenant's rows.
- **Dependencies watched.** Rust dependencies are audited against the RustSec advisory database on every change,
  and Dependabot keeps Rust, npm and GitHub Actions dependencies up to date.

Report vulnerabilities privately: see the [security policy](SECURITY.md).

## Billing you can verify

Getting the first invoice right is easy. Meteroid is built for the invoices after a change:

- **Changes after the fact are billed exactly.** A backdated cancellation or a voided invoice is reconciled
  against what was already billed: Meteroid invoices or credits the difference,
  never a period twice.
- **Usage you can correct, invoices that don't move.** Events are deduplicated at ingestion, first copy wins, so
  a retry never changes a number. Wrong events can be amended or voided while their period is open; an issued
  invoice never changes under you.
- **Credit that behaves like money.** Promotional credit comes off before tax, every movement is an entry in an
  append-only ledger, and credit bought with a payment that is later disputed is taken back.
- **A written rule for every billing decision.** Rounding, proration, credit, minimums, voids and tax follow over
  200 numbered rules with worked examples to the cent. CI renders the invoices of the billing test suite and fails
  on any change that does not come with a rule change, and database invariants are checked after every test.
- **Your own billing, tested in CI.** Run Meteroid in your pipeline on a short-lived CI license and move its test
  clock forward through the API: your tests see the renewals, invoices, payments and reminders of the months they
  skip, while webhooks and tokens keep real time.

## SDKs and API

Meteroid has a REST API ([OpenAPI document](spec/api/v2/openapi.json),
[reference](https://docs.meteroid.com)) and official SDKs generated from it:

| Language | Install | Repository |
|---|---|---|
| Node.js / TypeScript | `npm install @meteroid/node` | [meteroid-node](https://github.com/meteroid-oss/meteroid-node) |
| Python | `pip install meteroid` | [meteroid-python](https://github.com/meteroid-oss/meteroid-python) |
| Go | `go get github.com/meteroid-oss/meteroid-go` | [meteroid-go](https://github.com/meteroid-oss/meteroid-go) |
| Java / Kotlin | `com.meteroid:meteroid` (Maven Central) | [meteroid-java](https://github.com/meteroid-oss/meteroid-java) |
| C# / .NET | `dotnet add package Meteroid` | [meteroid-csharp](https://github.com/meteroid-oss/meteroid-csharp) |
| Rust | `cargo add meteroid-rs` | [meteroid-rust](https://github.com/meteroid-oss/meteroid-rust) |
| Browser and React | `npm install @meteroid/browser @meteroid/react` | [meteroid-js](https://github.com/meteroid-oss/meteroid-js) |

The server SDKs use your secret API key. The browser packages read a customer's entitlements, subscriptions and
portal with a short-lived token your backend mints, never the secret key.

*We maintain our SDK & docs generator! Apache 2.0-licensed: [perseid](https://github.com/meteroid-oss/perseid)*

## Quick start

Run Meteroid on your machine with Docker Compose:

```bash
git clone https://github.com/meteroid-oss/meteroid.git
cd meteroid/docker/deploy
cp .env.example .env   # set the secrets it lists
docker compose up -d
```

Then open [http://localhost:3000](http://localhost:3000) and create your account. For a server, follow
[Deploy with Docker Compose](https://docs.meteroid.com/self-hosting/docker-compose).

For production, use the official [Helm chart](https://docs.meteroid.com/self-hosting/kubernetes) in [`k8s/meteroid`](k8s/meteroid).

For the [Community Edition](#editions), under the AGPL v3 only, run
[`docker-compose.oss.yml`](docker/deploy/docker-compose.oss.yml) instead, with the same `.env`:
`docker compose -f docker-compose.oss.yml up -d`.

## Editions

- **[Meteroid Cloud](https://app.meteroid.com/registration?source=github-readme-editions)**, for teams that want
  billing without running it: managed by the Meteroid team, an EU company, and hosted in the EU with no US
  sub-processors, so your billing data stays out of reach of the US CLOUD Act.
- **Meteroid Enterprise**, for companies running billing and metering at scale on their own infrastructure: every
  feature in this README, deployed with Docker Compose or the Helm chart from the default images
  (`ghcr.io/meteroid-oss/meteroid-api`, `meteroid-worker`, `metering-api` and `meteroid-web`). Free to run for
  companies with fewer than 50 employees and less than €2M in annual revenue, group-wide, with many features
  included. A license, from the [Scale plan](https://www.meteroid.com/pricing) up, is needed above that size and
  unlocks the paid features.
- **Community Edition**, for development, contributors and teams maintaining their own fork: the code of this
  repository alone, under the AGPL v3, with core billing for one organization. Published as the
  `ghcr.io/meteroid-oss/meteroid-oss-standalone` and `meteroid-oss-web` images
  ([`docker-compose.oss.yml`](docker/deploy/docker-compose.oss.yml)), or built from this repository.

Both self-hosted editions read the same Postgres and ClickHouse data: you move between them at any time by changing the images.

## Architecture

- **API** (Rust): the gRPC API used by the web app and the public REST API.
- **Workers** (Rust): invoicing, payments, emails, webhooks and every scheduled job.
- **Metering API** (Rust): event ingestion at scale through Kafka into ClickHouse, deduplication and usage queries.
- **Web app** (React and TypeScript).
- **Storage:** PostgreSQL with `pgmq`, ClickHouse, Kafka, Redis (optional) and S3-compatible object storage.

For evaluation and development, the Community Edition is also published as one standalone binary
(`meteroid-oss-standalone`): the API, workers and metering in one process, with events written straight to
ClickHouse, without Kafka or Redis.

## Telemetry

The official images send one aggregated report a day: version, edition, deployment, and counts such as customers,
active subscriptions and invoices, with revenue as a band. No names, emails, ids of your data, credentials or
hostnames. Set `METEROID_TELEMETRY=off` (or `DO_NOT_TRACK=1`) to turn it off; the worker logs at each start
whether it is on and why.

Telemetry is anonymous and helps us understand how the community uses Meteroid.
Or come say hi on [Discord](https://go.meteroid.com/discord?utm_source=github)!

## Contributing

This repository receives the code from the repository Meteroid is developed in, one commit per change with
its original author. Pull requests are welcome here: once a maintainer approves one, it is replayed upstream
and comes back with the next export, under your name. See the [contributing guide](CONTRIBUTING.md) to
build Meteroid from source, and join us on [Discord](https://go.meteroid.com/discord?utm_source=github) or in
[GitHub Discussions](https://github.com/meteroid-oss/meteroid/discussions).

<a href="https://github.com/meteroid-oss/meteroid/graphs/contributors">
  <img width="220" src="https://contrib.rocks/image?repo=meteroid-oss/meteroid" alt="Avatars of the project's contributors" />
</a>

## License

Copyright 2026 Meteroid

The code of this repository is licensed under the AGPL v3: see [LICENSE](LICENSE).
Meteroid Enterprise and the default images are licensed under the Meteroid Enterprise License: see [editions/enterprise/LICENSE](editions/enterprise/LICENSE).

Meteroid and the Meteroid logo are trademarks of Meteroid. The licenses above grant no rights to use them, except as our
[trademark policy](TRADEMARKS.md) allows.

For enterprise support or custom licensing, contact us at [hey@meteroid.com](mailto:hey@meteroid.com).
