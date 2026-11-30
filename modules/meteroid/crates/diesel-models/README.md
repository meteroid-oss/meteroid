## Diesel models

The rows and queries of every table, split by area so the areas type-check in parallel: a query's
async body is most of what this code costs to compile, and one crate checked them on one core.

| crate | holds |
|---|---|
| `diesel-models-core` | `PgConn`, `DbResult`, errors, `lock`, `extend`, and the rows most areas read (customers, plan versions) |
| `diesel-models-billing` | subscriptions, invoices, payments, credit notes, the billing controller |
| `diesel-models-catalog` | products, plans, prices, price components, billable metrics, rate cards |
| `diesel-models-offers` | trial offers, offers, coupons, applied coupons |
| `diesel-models-credit` | customer credit, entitlements |
| `diesel-models-org` | organizations, tenants, users, connectors, invoicing entities, webhooks |
| `diesel-models-quotes` | quotes, checkout sessions, purchase links |
| `diesel-models-dunning` | payment reminders, slot transactions, renewal passes |
| `diesel-models-ops` | batch jobs, activity, stats, and the tables no area owns |

`diesel-models` re-exports them all at their former paths (`diesel_models::invoices::InvoiceRow`,
`diesel_models::query::invoices`), so code depends on it and imports from it as before.

A table's row and its queries live in the same area crate (a query is an inherent `impl` of its row).
Every area depends on `diesel-models-core` only; keep it that way, so no area waits for another. A
query that needs another area's rows belongs in core when most areas read them, or in the facade
(`diesel-models/src/query`) when it joins two areas.
