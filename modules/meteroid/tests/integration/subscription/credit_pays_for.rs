//! A plan's pack may pay only some products' charges ("EUR 20 of bandwidth included"): its grant
//! pays those lines only, whether it outlives its period or is bound to it, and the
//! other usage stays due.
use chrono::NaiveTime;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

use common_domain::actor::Actor;
use common_domain::ids::SubscriptionId;
use diesel_models::customer_credit::{CustomerCreditEntryRow, CustomerCreditGrantRow};
use meteroid_store::clients::usage::{
    GroupedUsageData, MockUsageDataParams, MutableMockUsageClient, UsageData,
};
use meteroid_store::domain::enums::InvoiceStatusEnum;
use meteroid_store::domain::price_components::{CreditExpiry, ProductRef, UsagePricingModel};
use meteroid_store::domain::prices::Pricing;
use meteroid_store::domain::{Invoice, UsagePeriod};

use super::credit_plan_change::{
    LARGE, add_component, date, grant_rows, new_pack_product, start, usage_env,
};
use crate::data::ids::*;
use crate::harness::TestEnv;
use crate::harness::subscription;
use common_domain::ids::{BaseId, ProductId};
use meteroid_store::domain::enums::BillingPeriodEnum;
use meteroid_store::domain::price_components::{PriceEntry, PriceInput};
use meteroid_store::domain::subscription_components::{
    CreateSubscriptionComponents, ExtraComponent,
};
use meteroid_store::repositories::price_components::PriceComponentInterface;

fn set(
    usage: &MutableMockUsageClient,
    metric_id: common_domain::ids::BillableMetricId,
    units: i64,
) {
    let (start, end) = (
        date(2024, 1, 1).and_time(NaiveTime::MIN),
        date(2024, 2, 1).and_time(NaiveTime::MIN),
    );
    usage.set_usage(
        MockUsageDataParams {
            metric_id,
            period_start: start,
            period_end: end,
        },
        UsageData {
            data: vec![GroupedUsageData {
                value: Decimal::from(units),
                dimensions: std::collections::HashMap::new(),
            }],
            period: UsagePeriod { start, end },
        },
    );
}

/// Large includes EUR 20 of credit each period (`expiry`) paying for `pays_for`, and bills
/// bandwidth at EUR 0.10 and storage at EUR 0.50 a unit in arrears.
async fn plan(env: &TestEnv, expiry: CreditExpiry, pays_for: Vec<common_domain::ids::ProductId>) {
    add_component(
        env,
        "Included credit",
        LARGE,
        new_pack_product("Included credit"),
        Pricing::Credit {
            unit_price: Decimal::ZERO,
            quantity: 1,
            credit_amount: dec!(20),
            expiry: Some(expiry),
            credit_unit_id: None,
            rollover: None,
            once: false,
            pays_for,
        },
    )
    .await;
    add_component(
        env,
        "Bandwidth",
        LARGE,
        ProductRef::Existing(PRODUCT_BANDWIDTH_ID),
        Pricing::Usage(UsagePricingModel::PerUnit { rate: dec!(0.10) }),
    )
    .await;
    add_component(
        env,
        "DB Storage",
        LARGE,
        ProductRef::Existing(PRODUCT_DB_STORAGE_ID),
        Pricing::Usage(UsagePricingModel::PerUnit { rate: dec!(0.50) }),
    )
    .await;
}

/// January's usage invoice, issued.
async fn january_usage(env: &TestEnv, subscription: SubscriptionId) -> Invoice {
    let invoice = env
        .get_invoices(subscription)
        .await
        .into_iter()
        .find(|invoice| {
            invoice
                .line_items
                .iter()
                .any(|line| line.metric_id.is_some() && line.start_date == date(2024, 1, 1))
        })
        .expect("January's usage is billed");
    if invoice.status != InvoiceStatusEnum::Draft {
        return invoice;
    }
    env.services()
        .finalize_invoice(Actor::System, invoice.id, TENANT_ID)
        .await
        .expect("issued")
        .invoice
}

/// (line, subtotal, promotional credit) of each usage line, by name.
fn usage_lines(invoice: &Invoice) -> Vec<(String, i64, i64)> {
    let mut lines: Vec<_> = invoice
        .line_items
        .iter()
        .filter(|line| line.metric_id.is_some())
        .map(|line| {
            (
                line.name.clone(),
                line.amount_subtotal,
                line.promotional_credit.unwrap_or(0),
            )
        })
        .collect();
    lines.sort();
    lines
}

/// January's grant, the first: the renewal funds February's.
async fn january_grant(env: &TestEnv) -> CustomerCreditGrantRow {
    grant_rows(env, CUST_UBER_ID)
        .await
        .into_iter()
        .min_by_key(|grant| grant.effective_at)
        .expect("January's pack funded a grant")
}

/// January's grant's movements, "KIND amount", in order.
async fn pack_movements(env: &TestEnv) -> Vec<String> {
    let grant = january_grant(env).await;
    let mut conn = env.conn().await;
    CustomerCreditEntryRow::list_by_grant(&mut conn, TENANT_ID, grant.id)
        .await
        .expect("movements")
        .into_iter()
        .map(|entry| format!("{} {}", entry.kind, entry.amount))
        .collect()
}

async fn january(
    expiry: CreditExpiry,
    pays_for: Vec<common_domain::ids::ProductId>,
) -> (TestEnv, Invoice) {
    let (env, usage) = usage_env().await;
    plan(&env, expiry, pays_for).await;
    set(&usage, METRIC_BANDWIDTH, 100);
    set(&usage, METRIC_DATABASE_SIZE, 100);
    let sub = start(&env, CUST_UBER_ID, LARGE, date(2024, 1, 1)).await;
    env.process_cycles().await;
    let invoice = january_usage(&env, sub).await;
    (env, invoice)
}

/// Credit kept past its period pays January's usage on the renewal: EUR 10.00 of bandwidth, all
/// of it, and nothing of the EUR 50.00 of storage; EUR 10.00 is left for bandwidth.
#[tokio::test]
async fn included_credit_pays_only_the_products_it_names_on_the_invoice() {
    let (env, invoice) = january(CreditExpiry::Month(3), vec![PRODUCT_BANDWIDTH_ID]).await;
    assert_eq!(
        usage_lines(&invoice),
        vec![
            ("Bandwidth".to_owned(), 1_000, 1_000),
            ("DB Storage".to_owned(), 5_000, 0),
        ]
    );
    assert_eq!(invoice.promotional_credits, 1_000);
    assert_eq!(pack_movements(&env).await, vec!["FUND 2000", "DRAW -1000"]);
    assert_eq!(january_grant(&env).await.remaining, 1_000);
}

/// Without products named, the same credit pays both lines: EUR 20.00 of the EUR 60.00.
#[tokio::test]
async fn included_credit_naming_no_product_pays_any() {
    let (env, invoice) = january(CreditExpiry::Month(3), Vec::new()).await;
    assert_eq!(invoice.promotional_credits, 2_000);
    assert_eq!(pack_movements(&env).await, vec!["FUND 2000", "DRAW -2000"]);
}

/// Credit bound to January pays January's usage on the renewal, as it was dated inside its
/// period: EUR 10.00 of bandwidth, and storage, though EUR 10.00 is left, stays due in full.
#[tokio::test]
async fn period_credit_pays_only_the_products_it_names() {
    let (env, invoice) = january(CreditExpiry::BillingPeriod, vec![PRODUCT_BANDWIDTH_ID]).await;
    assert_eq!(
        usage_lines(&invoice),
        vec![
            ("Bandwidth".to_owned(), 1_000, 1_000),
            ("DB Storage".to_owned(), 5_000, 0),
        ]
    );
    assert_eq!(pack_movements(&env).await, vec!["FUND 2000", "DRAW -1000"]);
}

fn pack_paying_for(product: ProductId) -> Pricing {
    Pricing::Credit {
        unit_price: Decimal::ZERO,
        quantity: 1,
        credit_amount: dec!(20),
        expiry: Some(CreditExpiry::BillingPeriod),
        credit_unit_id: None,
        rollover: None,
        once: false,
        pays_for: vec![product],
    }
}

/// A pack naming a product the tenant does not have is refused when it is written, on a plan or
/// on a subscription of its own, never later when its credit is granted.
#[tokio::test]
async fn a_pack_paying_for_an_unknown_product_is_refused_when_written() {
    let (env, _usage) = usage_env().await;
    let unknown = ProductId::new();

    let on_plan = crate::helpers::plans::as_draft(
        env.store(),
        LARGE,
        env.store().create_charge_from_ref(
            "Included credit".to_owned(),
            new_pack_product("Included credit"),
            None,
            vec![PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_owned(),
                pricing: pack_paying_for(unknown),
                credit_unit: None,
            })],
            LARGE,
            TENANT_ID,
        ),
    )
    .await;
    let refused = on_plan.expect_err("an unknown product");
    assert!(
        format!("{refused:?}").contains(&format!("product {unknown} does not exist")),
        "{refused:?}"
    );

    let mut create = subscription()
        .customer(CUST_UBER_ID)
        .plan_version(LARGE)
        .start_date(date(2024, 1, 1))
        .on_start()
        .no_trial()
        .request();
    create.price_components = Some(CreateSubscriptionComponents {
        parameterized_components: vec![],
        overridden_components: vec![],
        extra_components: vec![ExtraComponent {
            name: "Included credit".to_owned(),
            product_ref: new_pack_product("Included credit"),
            price_entry: PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_owned(),
                pricing: pack_paying_for(unknown),
                credit_unit: None,
            }),
            fee_structure: None,
        }],
        remove_components: vec![],
    });
    let refused = env
        .services()
        .insert_subscription(Actor::System, create, TENANT_ID)
        .await
        .expect_err("an unknown product");
    assert!(
        format!("{refused:?}").contains(&format!("product {unknown} does not exist")),
        "{refused:?}"
    );
}
