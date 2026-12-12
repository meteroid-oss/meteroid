# catalog-sync

Catalog as code for a Meteroid tenant, through API v2: resource types, products, the metrics
features count, features, their default rows and custom properties. Plans, add-ons, overrides and
the metrics only plans price stay in the product.

```sh
catalog-sync validate --file catalog.toml
catalog-sync plan  --file catalog.toml [--check] [--prune]   # --check exits 2 on a difference
catalog-sync apply --file catalog.toml [--prune]
```

`plan` and `apply` read `METEROID_API_URL` and `METEROID_API_KEY`.

## What a sync does

- Creates what the tenant lacks and patches what differs, in this order: resource types, product
  families, products, metrics, feature properties, features. A feature's `defaults` are written as
  one list, so a row left out of the file is revoked.
- A feature, product, resource type or feature property absent from the file is listed as `?`.
  With `--prune` it is archived instead, after everything else is written, except a product: plans
  and add-ons charge products made in the dashboard, so one absent from the file is only listed.
  Product families are created and renamed, never archived.
- Reports as `!` what an update can't change: a feature's type, `counted_by`, metric or
  `applies_per`, a product's family, a feature property's type, a metric's `event_code`,
  `aggregation` or `aggregation_key`, an archived object, an undeclared `metric` the tenant lacks
  or that isn't attributed to the feature's `applies_per` type. `apply` refuses to run while there are any.
- With `--prune`, a feature whose type, `counted_by`, metric or `applies_per` changed is replaced:
  archived, which frees its code, and created again under it. The rows plans, add-ons and
  customers gave it stay on the archived feature, to be given again to the new one.

## The file

```toml
[conditions]
non_production = { "tenant.environment" = ["sandbox", "qa"] }

[resource_types.tenant]
name = "Tenant"
plural_name = "Tenants"
keys = ["tenant_id"]
attributes = { environment = ["production", "sandbox", "qa"] }

[product_families.intelligence]
name = "Intelligence"

[products.intelligence]
name = "Revenue Intelligence"
family = "intelligence"     # one of [product_families], created first
# Every boolean feature of the product gets these rows, where its level can read the condition.
defaults = [{ value = "on", when = "non_production" }]

[features.analytics]
name = "Analytics"
product = "intelligence"
type = "boolean"            # boolean | limit | number
applies_per = "tenant"

[features.invoicing_entities]
name = "Invoicing entities"
type = "limit"
counted_by = "app"          # app | events (then `metric`)
unit = "invoicing entities"
applies_per = "tenant"
group = "Workspace limits"  # features of one product sharing a group are listed as one row
defaults = [{ limit = 1 }]  # or value = "on" | "off" | "unlimited", number = "30"
```

## Metrics

A feature counted by events names its metric. Declared under `[metrics]`, the sync creates it
before the features, so one apply on a fresh tenant writes a resource type, a metric attributed to
it and a limit per that type. Left undeclared, the metric must already be on the tenant.

```toml
[metrics.workflow_steps]
name = "Workflow steps"
event_code = "workflow_steps"   # the code its events carry; the metric's code when left out
aggregation = "sum"             # count | sum | mean | min | max | latest | count_distinct
aggregation_key = "steps"       # the property aggregated, for all but a count
filters = [{ property = "environment", op = "not_in", values = ["sandbox"] }]
                                # op: equal | not_equal | in | not_in; ANDed
attributed_to = "tenant"        # "customer" (when left out) or a resource type of the file,
                                # or { resource_type = "tenant", property = "tenant_id" }
# description
```

Only a metric a feature counts goes in the file: `validate` refuses one no feature counts, and a
feature applying per a type whose declared metric is attributed to another. The file owns its
name, description, filters and attribution; units, conversion, breakdown, family and product stay
as the product sets them.

A new attribution moves which subscriptions bill the metric's events, from the periods not yet
finalized, so the plan spells it out: `~ update metric workflow_steps: attributed_to (customer →
tenant)`. The server refuses it while a live subscription for a resource prices the metric, and
the plan, without `--prune`, while a feature outside the file counts it per another type.

Metrics are never archived, `--prune` included, and one the file doesn't name is not reported as
`?`: the file holds only the metrics features count, and plans and add-ons may price any metric.

## Who a default reaches

A default row reaches the customers holding its feature's product (included by their plan,
priced, or bought as an add-on). With `reach = "everyone"` it reaches every customer, holding the
product or not, with or without a subscription. Where both reach a customer, the row where held
wins; a plan, add-on or override beats both.

```toml
[features.workflow_count]
# ...
defaults = [{ limit = 1, reach = "everyone" }, { limit = 20 }]   # reach: held | everyone
```

## Feature properties

Custom properties defined on the tenant's features, written before the features. The key and its
values mean nothing to Meteroid; the app reading them gives them their meaning.

```toml
[feature_properties.visibility]
name = "Visibility"
type = "single_select"      # text | number | boolean | date | datetime | single_select
                            # | multi_select | json | url | email
options = ["public", { value = "unlisted", label = "Unlisted" }]   # a select's
default = "public"
# description, required = true, min and max (a number's), max_length (a text's)

[features.analytics]
# ...
custom_properties = { visibility = "unlisted" }
```

The file owns the properties it defines, whole: name, description, type, config (options, bounds),
`required` and default; the dashboard keeps the display order. For each of them a feature holds its
`custom_properties` value, else the property's default, else none: a feature without the value
reads as the default, and one the file no longer gives one goes back to it (or loses the key, with
no default). A property defined in the dashboard only is never touched on a feature. A value is
checked against its definition by `validate`; a date is held as `YYYY-MM-DD`, a datetime in UTC to
the second. An archived property with the file's key is a conflict: unarchive it first.

## Defaults per environment

A default with a condition applies where the condition holds, and wins there over the default
without one: what a sandbox opens, what development caps. A plan row still wins over every default;
a plan that means production only writes its row for production. A `[[defaults]]` template gives a
row to every feature of a kind.

```toml
[[defaults]]
kind = "boolean"            # every boolean feature that has a product
except = ["sso"]
value = "on"
reach = "everyone"
when = "exploration"

[features.sql_queries_per_hour]
# ...
defaults = [
  { number = "300" },
  { number = "60", when = "exploration" },
  { number = "60", when = "integration" },
]
```

A condition reads the attributes of its row's level: a product row reaches only the features
that apply per that resource type, and `validate` lists the others.
