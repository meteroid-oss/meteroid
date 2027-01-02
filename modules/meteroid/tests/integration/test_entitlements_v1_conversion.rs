//! v2.3.3 entitlements upgraded by this binary resolve as v2.3.3 did (DECISIONS B2/B3): a plan
//! version's row hides the add-ons, add-ons replace the plan's row and are not counted per
//! instance, their effect follows `max_instances_per_subscription`, rows on a product the
//! subscription lacks grant nothing, row terms stay on the row, and a subscription converted from
//! a usage filter answers a check naming no resource.
use chrono::{Datelike, Months, Utc};
use common_domain::ids::{BaseId, CustomerId, TenantId};
use common_domain::timezone::UtcDayOf;
use meteroid::migrations;
use meteroid_domain::entitlement_checks::{ResolvedCustomer, ResolvedLevel};
use meteroid_domain::entitlement_fold::{GrantValue, LimitValue};
use meteroid_domain::entitlement_levels::LevelValue;
use meteroid_domain::entitlement_policy::{AtLimit, FeaturePolicy, LimitCounting, Resets};
use meteroid_store::store::{PgConfig, diesel_make_pg_pool};
use meteroid_store::usage_controls_support::entitlements::resolve_customer;
use meteroid_testkit::release::{AtV233, at_v2_3_3, server};
use rust_decimal::Decimal;
use uuid::Uuid;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A v1 metered value as SQL: its limit and its own terms.
fn metered(limit: i64, reset: &str, overage: &str, thresholds: &str) -> String {
    format!(
        "jsonb_build_object('type', 'metered', 'limit', '{limit}', 'enabled', true,
             'reset_period', {reset}, 'overage_behavior', {overage},
             'thresholds', '{thresholds}'::jsonb)"
    )
}

const BILLING_CYCLE: &str = "jsonb_build_object('type', 'billing_cycle')";
const BLOCK: &str = "jsonb_build_object('type', 'block')";

fn blocked(limit: i64) -> String {
    metered(limit, BILLING_CYCLE, BLOCK, "[]")
}

fn limit(n: i64) -> LevelValue {
    LevelValue::Value(GrantValue::Limit(LimitValue::Amount(Decimal::from(n))))
}

fn own_level(resolved: &ResolvedCustomer, code: &str) -> Option<ResolvedLevel> {
    resolved
        .features
        .iter()
        .find(|f| f.feature.code == code)
        .and_then(|f| f.levels.iter().find(|l| l.own))
        .cloned()
}

async fn upgrade(url: &str) -> Result<(), Box<dyn std::error::Error>> {
    migrations::run(&diesel_make_pg_pool(PgConfig::new(url.to_owned()))?).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn v2_3_3_entitlements_resolve_as_before_after_the_upgrade() -> TestResult {
    let (_container, base_url) = server("entitlements-v1-conversion").await;
    let AtV233 { url, db, tenant } = at_v2_3_3(&base_url).await?;
    let today = Utc::now().utc_day();
    let period_start = today.with_day(1).expect("the month's first day");
    let (start, next) = (period_start - Months::new(1), period_start + Months::new(1));
    let [
        entity,
        customer,
        filtered_customer,
        family,
        platform,
        pack,
        extra,
    ] = [(); 7].map(|()| Uuid::now_v7());
    let [price, pack_price, plan, version, component, metric] = [(); 6].map(|()| Uuid::now_v7());
    let [subscription, filtered, multi, single] = [(); 4].map(|()| Uuid::now_v7());
    let (trialing_customer, trialing) = (Uuid::now_v7(), Uuid::now_v7());
    db.batch_execute(&format!(
        "INSERT INTO invoicing_entity (id, is_default, legal_name, invoice_number_pattern,
             next_invoice_number, next_credit_note_number, grace_period_hours, net_terms,
             country, accounting_currency, tenant_id)
         VALUES ('{entity}', true, 'E', 'INV-{{number}}', 1, 1, 0, 30, 'FR', 'EUR', '{tenant}');
         INSERT INTO customer (id, name, tenant_id, currency, invoicing_entity_id,
             balance_value_cents, invoicing_emails, vat_number_format_valid, custom_taxes,
             store_committed_at, custom_properties, customer_type, tax_status,
             preferred_locales, payment_reminders_opt_out, created_at)
         SELECT c, 'C', '{tenant}', 'EUR', '{entity}', 0, '{{}}', false, '[]',
             now(), '{{}}', enum_first(NULL::\"CustomerTypeEnum\"),
             enum_first(NULL::\"CustomerTaxStatusEnum\"), '{{}}', false, now()
         FROM unnest(ARRAY['{customer}', '{filtered_customer}', '{trialing_customer}']::uuid[]) c;
         INSERT INTO product_family (id, name, tenant_id) VALUES ('{family}', 'F', '{tenant}');
         INSERT INTO product (id, name, tenant_id, product_family_id, fee_type, fee_structure)
         SELECT p, n, '{tenant}', '{family}', 'RATE', jsonb_build_object('type', 'Rate')
         FROM (VALUES ('{platform}'::uuid, 'Platform'), ('{pack}'::uuid, 'Pack'),
                      ('{extra}'::uuid, 'Extra')) v (p, n);
         INSERT INTO price (id, product_id, cadence, currency, pricing, tenant_id)
         VALUES ('{price}', '{platform}', 'MONTHLY', 'EUR',
                 jsonb_build_object('rate', '10.00', 'type', 'Rate'), '{tenant}'),
                ('{pack_price}', '{pack}', 'MONTHLY', 'EUR',
                 jsonb_build_object('rate', '1.00', 'type', 'Rate'), '{tenant}');
         INSERT INTO plan (id, name, tenant_id, product_family_id, plan_type, status)
         VALUES ('{plan}', 'P', '{tenant}', '{family}', 'STANDARD', 'ACTIVE');
         INSERT INTO plan_version (id, is_draft_version, plan_id, version, tenant_id, net_terms,
             currency, created_at, trial_is_free, uses_product_pricing, tax_inclusive,
             credit_exhausted_caps)
         VALUES ('{version}', false, '{plan}', 1, '{tenant}', 30, 'EUR', now(), true, true,
                 false, '{{}}');
         INSERT INTO price_component (id, name, plan_version_id, product_id)
         VALUES ('{component}', 'Platform', '{version}', '{platform}');"
    ))
    .await?;
    db.batch_execute(&format!(
        "INSERT INTO subscription (id, customer_id, billing_day_anchor, tenant_id, start_date,
             plan_version_id, created_at, net_terms, period, status, current_period_start,
             current_period_end, currency, activated_at, billing_start_date,
             activation_condition, usage_filter_property, usage_filter_value, usage_filter_since)
         VALUES ('{subscription}', '{customer}', 1, '{tenant}', '{start}', '{version}', now(),
                 30, 'MONTHLY', 'ACTIVE', '{period_start}', '{next}', 'EUR', '{start}',
                 '{start}', 'ON_START', NULL, NULL, NULL),
                ('{filtered}', '{filtered_customer}', 1, '{tenant}', '{start}', '{version}',
                 now(), 30, 'MONTHLY', 'ACTIVE', '{period_start}', '{next}', 'EUR', '{start}',
                 '{start}', 'ON_START', 'site_id', 's1', '{start}'::date::timestamp),
                ('{trialing}', '{trialing_customer}', 1, '{tenant}', '{period_start}', '{version}',
                 now(), 30, 'MONTHLY', 'TRIAL_ACTIVE', '{period_start}', '{next}', 'EUR',
                 '{period_start}', '{period_start}', 'ON_START', NULL, NULL, NULL);
         INSERT INTO subscription_trial (subscription_id, tenant_id, from_date, until_date, free,
             created_at)
         VALUES ('{trialing}', '{tenant}', '{period_start}', '{next}', true, now());
         INSERT INTO subscription_usage_filter (id, tenant_id, subscription_id, property, value,
             effective_from, effective_until, created_at)
         VALUES (gen_random_uuid(), '{tenant}', '{filtered}', 'site_id', 's1',
                 '{start}'::date::timestamp, NULL, now());
         INSERT INTO subscription_component (id, name, subscription_id, price_component_id,
             product_id, period, price_id, effective_from)
         SELECT gen_random_uuid(), 'Platform', s, '{component}', '{platform}', 'MONTHLY',
                '{price}', '{start}'
         FROM unnest(ARRAY['{subscription}', '{filtered}']::uuid[]) s;
         INSERT INTO add_on (id, name, tenant_id, created_at, updated_at, product_id, price_id,
             self_serviceable, max_instances_per_subscription)
         VALUES ('{multi}', 'Packs', '{tenant}', now(), now(), '{pack}', '{pack_price}', false,
                 NULL),
                ('{single}', 'Boost', '{tenant}', now(), now(), '{pack}', '{pack_price}', false, 1);
         INSERT INTO subscription_add_on (id, name, subscription_id, add_on_id, period,
             created_at, product_id, price_id, quantity, effective_from, added_by_amendment)
         VALUES (gen_random_uuid(), 'Packs', '{subscription}', '{multi}', 'MONTHLY', now(),
                 '{pack}', '{pack_price}', 3, '{start}', false),
                (gen_random_uuid(), 'Boost', '{subscription}', '{single}', 'MONTHLY', now(),
                 '{pack}', '{pack_price}', 1, '{start}', false);
         INSERT INTO billable_metric (id, name, code, aggregation_type, created_at, tenant_id,
             product_family_id)
         VALUES ('{metric}', 'Calls', 'calls', 'COUNT', now(), '{tenant}', '{family}');"
    ))
    .await?;

    let mut seed = String::new();
    let mut feature = |code: &str, kind: &str, product: Option<Uuid>| {
        let id = Uuid::now_v7();
        let metric = match kind {
            "METERED" => format!("'{metric}'"),
            _ => "NULL".to_owned(),
        };
        let product = product.map_or("NULL".to_owned(), |p| format!("'{p}'"));
        seed.push_str(&format!(
            "INSERT INTO feature (id, tenant_id, name, code, feature_type, metric_id, product_id)
             VALUES ('{id}', '{tenant}', '{code}', '{code}', '{kind}', {metric}, {product});"
        ));
        id
    };
    let calls = feature("api_calls", "METERED", None);
    let seats = feature("seats", "METERED", None);
    let reports = feature("reports", "BOOLEAN", Some(extra));
    let storage = feature("storage", "METERED", None);
    let burst = feature("burst", "METERED", None);
    let mut row =
        |feature: Uuid, entity_type: &str, entity: Uuid, mode: &str, value: &str, minutes: i32| {
            let id = Uuid::now_v7();
            seed.push_str(&format!(
                "INSERT INTO entitlement (id, tenant_id, feature_id, entity_id, entity_type, mode,
                 value, created_at, updated_at)
             VALUES ('{id}', '{tenant}', '{feature}', '{entity}', '{entity_type}', '{mode}',
                     {value}, now() - interval '1 day' + interval '{minutes} minutes', now());"
            ));
            id
        };
    let allow = "jsonb_build_object('type', 'allow')";
    let sliding = "jsonb_build_object('type', 'sliding_window', 'unit', 'hour', 'interval', 6)";
    let grace = "jsonb_build_object('type', 'block', 'grace_period_pct', 10)";
    let enabled = "jsonb_build_object('type', 'boolean', 'enabled', true)";
    // The stored modes contradict the add-ons' `max_instances_per_subscription`, which v1 read.
    row(
        calls,
        "PLAN_VERSION",
        version,
        "OVERRIDE",
        &blocked(1000),
        0,
    );
    row(calls, "ADD_ON", multi, "OVERRIDE", &blocked(500), 1);
    row(seats, "PLAN", plan, "OVERRIDE", &blocked(10), 0);
    let seats_single = row(seats, "ADD_ON", single, "STACK", &blocked(8), 1);
    let seats_multi = row(seats, "ADD_ON", multi, "OVERRIDE", &blocked(5), 2);
    row(reports, "PLAN_VERSION", version, "OVERRIDE", enabled, 0);
    row(storage, "PLAN", plan, "OVERRIDE", &blocked(100), 0);
    let storage_terms = metered(200, BILLING_CYCLE, allow, "[80]");
    let storage_add_on = row(storage, "ADD_ON", single, "STACK", &storage_terms, 1);
    let burst_terms = metered(50, sliding, grace, "[80]");
    row(burst, "PLAN_VERSION", version, "OVERRIDE", &burst_terms, 0);
    db.batch_execute(&seed).await?;

    upgrade(&url).await?;

    let pgcrypto = db
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'pgcrypto') AS installed",
            &[],
        )
        .await?;
    assert!(!pgcrypto.get::<_, bool>("installed"), "no extension needed");
    // A trial running at the upgrade keeps its own plan's entitlements until it ends.
    let trial = db
        .query_one(
            &format!(
                "SELECT v1_entitlements FROM subscription_trial WHERE subscription_id = '{trialing}'"
            ),
            &[],
        )
        .await?;
    assert!(trial.get::<_, bool>("v1_entitlements"));
    for (id, effect) in [(seats_single, "RAISE_TO"), (seats_multi, "ADD")] {
        let stored = db
            .query_one(
                &format!(
                    "SELECT effect::text AS effect, v1_resolution FROM entitlement
                     WHERE id = '{id}'"
                ),
                &[],
            )
            .await?;
        assert_eq!(
            stored.get::<_, String>("effect"),
            effect,
            "from max_instances"
        );
        assert!(stored.get::<_, bool>("v1_resolution"));
    }

    let pool = diesel_make_pg_pool(PgConfig::new(url.clone()))?;
    let mut conn = pool.get().await?;
    let now = Utc::now();
    let resolved = resolve_customer(
        &mut conn,
        TenantId::from(tenant),
        CustomerId::from(customer),
        None,
        None,
        now,
    )
    .await?;

    // The plan version's 1000 hides the multi-instance "+500" held 3 times (v2 alone: 2500).
    assert_eq!(
        own_level(&resolved, "api_calls").unwrap().value,
        limit(1000)
    );
    // The single add-on's 8 replaces the plan's 10, the multi-instance one's 5 adds once.
    assert_eq!(own_level(&resolved, "seats").unwrap().value, limit(13));
    // A plan version's row on a product the subscription holds none of grants nothing.
    assert!(
        resolved
            .features
            .iter()
            .all(|f| f.feature.code != "reports")
    );
    // The add-on's own terms, an override on its row, decide with its value.
    let storage_level = own_level(&resolved, "storage").unwrap();
    assert_eq!(storage_level.value, limit(200));
    assert_eq!(storage_level.policy.at_limit, AtLimit::AllowAndBill);
    assert_eq!(storage_level.policy.thresholds, vec![80]);
    assert_eq!(
        storage_level.policy_from.map(|id| id.as_uuid()),
        Some(storage_add_on)
    );
    // Terms v2 refuses and v1 never acted on are dropped: no thresholds on a sliding window.
    let policy: FeaturePolicy = resolved
        .features
        .iter()
        .find(|f| f.feature.code == "burst")
        .and_then(|f| f.feature.policy.clone())
        .expect("the limit's policy");
    assert_eq!(
        (policy.resets, policy.grace_pct, policy.thresholds.clone()),
        (Resets::Sliding, 10, vec![])
    );
    policy.validate(LimitCounting::Events)?;

    // The subscription converted from its usage filter answers a check naming no resource.
    let resolved = resolve_customer(
        &mut conn,
        TenantId::from(tenant),
        CustomerId::from(filtered_customer),
        None,
        None,
        now,
    )
    .await?;
    let level = own_level(&resolved, "api_calls").expect("entitled");
    assert_eq!(level.value, limit(1000), "not resource_required");
    assert_eq!(
        level.deciding_subscription.map(|id| id.as_uuid()),
        Some(filtered)
    );
    Ok(())
}
