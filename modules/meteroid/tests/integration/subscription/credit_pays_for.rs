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
use meteroid_store::domain::prices::{FeeStructure, Pricing, UsageModel};
use meteroid_store::domain::{Invoice, UsagePeriod};

use super::credit_plan_change::{
    LARGE, add_component, date, grant_rows, new_pack_product, pay, start, usage_env,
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
    plan_with(
        env,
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
}

/// Large with `pack`, then bandwidth at EUR 0.10 and storage at EUR 0.50 a unit in arrears.
async fn plan_with(env: &TestEnv, pack: Pricing) {
    add_component(
        env,
        "Included credit",
        LARGE,
        new_pack_product("Included credit"),
        pack,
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
    let invoice = january_on(&env, &usage, false).await;
    (env, invoice)
}

/// EUR 10.00 of bandwidth and EUR 50.00 of storage in January, billed on the renewal; the first
/// invoice paid first when `paid` (a sold pack funds its credit on payment).
async fn january_on(env: &TestEnv, usage: &MutableMockUsageClient, paid: bool) -> Invoice {
    set(usage, METRIC_BANDWIDTH, 100);
    set(usage, METRIC_DATABASE_SIZE, 100);
    let sub = start(env, CUST_UBER_ID, LARGE, date(2024, 1, 1)).await;
    if paid {
        let first = env.get_invoices(sub).await.remove(0);
        pay(env, &first).await;
    }
    env.process_cycles().await;
    january_usage(env, sub).await
}

/// Each grant's source and the products it pays for, sorted.
async fn grant_products(
    env: &TestEnv,
) -> Vec<(String, String, Vec<common_domain::ids::ProductId>)> {
    let grants = grant_rows(env, CUST_UBER_ID).await;
    let ids: Vec<_> = grants.iter().map(|grant| grant.id).collect();
    let mut conn = env.conn().await;
    let products = diesel_models::customer_credit::CustomerCreditGrantProductRow::list_by_grants(
        &mut conn, TENANT_ID, &ids,
    )
    .await
    .expect("grant products");
    let mut out: Vec<_> = grants
        .iter()
        .map(|grant| {
            (
                grant.source_kind.clone(),
                grant.classification.clone(),
                products
                    .iter()
                    .filter(|row| row.grant_id == grant.id)
                    .map(|row| row.product_id)
                    .collect(),
            )
        })
        .collect();
    out.sort();
    out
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

/// A version whose pack pays for a product no usage charge of it bills is not published: that
/// credit could never be spent. Once a charge bills it, the version publishes.
#[tokio::test]
async fn a_plan_whose_pack_pays_for_a_product_it_does_not_bill_is_not_published() {
    use meteroid_store::repositories::PlansInterface;
    let (env, _usage) = usage_env().await;
    let draft = env
        .store()
        .copy_plan_version_to_draft(LARGE, TENANT_ID)
        .await
        .expect("a draft of Large")
        .id;
    let charge = |name: &str, product: ProductRef, structure: Option<FeeStructure>, pricing| {
        env.store().create_charge_from_ref(
            name.to_owned(),
            product,
            structure,
            vec![PriceEntry::New(PriceInput {
                cadence: BillingPeriodEnum::Monthly,
                currency: "EUR".to_owned(),
                pricing,
                credit_unit: None,
            })],
            draft,
            TENANT_ID,
        )
    };
    charge(
        "Included credit",
        new_pack_product("Included credit"),
        None,
        pack_paying_for(PRODUCT_BANDWIDTH_ID),
    )
    .await
    .expect("the pack");

    let refused = env
        .store()
        .publish_plan_version(Actor::System, draft, TENANT_ID)
        .await
        .expect_err("nothing bills bandwidth");
    assert!(
        format!("{refused:?}").contains("its credit could never be spent"),
        "{refused:?}"
    );

    charge(
        "Bandwidth",
        ProductRef::Existing(PRODUCT_BANDWIDTH_ID),
        Some(FeeStructure::Usage {
            metric_id: METRIC_BANDWIDTH,
            model: UsageModel::PerUnit,
        }),
        Pricing::Usage(UsagePricingModel::PerUnit { rate: dec!(0.10) }),
    )
    .await
    .expect("the bandwidth charge");
    env.store()
        .publish_plan_version(Actor::System, draft, TENANT_ID)
        .await
        .expect("published once bandwidth is billed");
}

/// A pack sold at EUR 18 for EUR 20 of credit, paying for bandwidth: its paid credit and its bonus
/// both pay only bandwidth, EUR 10.00 of it, and storage stays due in full.
#[tokio::test]
async fn a_sold_pack_s_paid_and_bonus_credit_pay_only_the_products_it_names() {
    let (env, usage) = usage_env().await;
    plan_with(
        &env,
        Pricing::Credit {
            unit_price: dec!(18),
            quantity: 1,
            credit_amount: dec!(20),
            expiry: Some(CreditExpiry::Month(3)),
            credit_unit_id: None,
            rollover: None,
            once: false,
            pays_for: vec![PRODUCT_BANDWIDTH_ID],
        },
    )
    .await;
    let invoice = january_on(&env, &usage, true).await;
    let storage = invoice
        .line_items
        .iter()
        .find(|line| line.name == "DB Storage")
        .expect("storage");
    assert_eq!(storage.promotional_credit.unwrap_or(0), 0);
    assert_eq!(
        invoice.promotional_credits + invoice.applied_credits,
        1_000,
        "bandwidth only, paid by credit"
    );
    let january: Vec<_> = grant_products(&env)
        .await
        .into_iter()
        .filter(|(source, _, _)| source == "CREDIT_PURCHASE")
        .collect();
    assert!(
        january.iter().any(|(_, class, _)| class == "PAID"),
        "{january:?}"
    );
    assert!(
        january.iter().any(|(_, class, _)| class == "PROMOTIONAL"),
        "{january:?}"
    );
    assert!(
        january
            .iter()
            .all(|(_, _, products)| products == &vec![PRODUCT_BANDWIDTH_ID]),
        "{january:?}"
    );
}

/// What is left of January's included credit rolls into a grant that still pays only bandwidth.
#[tokio::test]
async fn rolled_over_credit_keeps_the_products_it_pays_for() {
    let (env, usage) = usage_env().await;
    plan_with(
        &env,
        Pricing::Credit {
            unit_price: Decimal::ZERO,
            quantity: 1,
            credit_amount: dec!(20),
            expiry: Some(CreditExpiry::BillingPeriod),
            credit_unit_id: None,
            rollover: Some(meteroid_store::domain::price_components::CreditRollover {
                max_amount: None,
                expiry: CreditExpiry::Month(1),
            }),
            once: false,
            pays_for: vec![PRODUCT_BANDWIDTH_ID],
        },
    )
    .await;
    january_on(&env, &usage, false).await;
    use meteroid_store::repositories::credit::CustomerCreditWalletsInterface;
    env.store()
        .expire_customer_credit_for(
            TENANT_ID,
            CUST_UBER_ID,
            super::credit_plan_change::midnight(date(2024, 2, 1)) + chrono::Duration::hours(1),
        )
        .await
        .expect("expiry sweep");
    let grants = grant_products(&env).await;
    assert!(
        grants.iter().any(|(source, _, _)| source == "ROLLOVER"),
        "{grants:?}"
    );
    assert!(
        grants
            .iter()
            .all(|(_, _, products)| products == &vec![PRODUCT_BANDWIDTH_ID]),
        "{grants:?}"
    );
}

/// Large's credit pays bandwidth, Scale's pays storage; an immediate change from one to the other
/// on Jan 16 leaves each grant naming its own plan's product (and I8 checks each against its line).
#[tokio::test]
async fn an_immediate_plan_change_grants_the_new_plan_s_credit_for_its_own_products() {
    let (env, usage) = usage_env().await;
    plan(
        &env,
        CreditExpiry::BillingPeriod,
        vec![PRODUCT_BANDWIDTH_ID],
    )
    .await;
    let scale = super::credit_plan_change::SCALE;
    add_component(
        &env,
        "Storage credit",
        scale,
        new_pack_product("Storage credit"),
        pack_paying_for(PRODUCT_DB_STORAGE_ID),
    )
    .await;
    add_component(
        &env,
        "DB Storage",
        scale,
        ProductRef::Existing(PRODUCT_DB_STORAGE_ID),
        Pricing::Usage(UsagePricingModel::PerUnit { rate: dec!(0.50) }),
    )
    .await;
    set(&usage, METRIC_BANDWIDTH, 100);
    let sub = start(&env, CUST_UBER_ID, LARGE, date(2024, 1, 1)).await;
    super::credit_plan_change::change_on(&env, sub, scale, date(2024, 1, 16)).await;
    env.process_cycles().await;

    let grants = grant_products(&env).await;
    let named = |product| {
        grants
            .iter()
            .any(|(_, _, products)| products == &vec![product])
    };
    assert!(
        named(PRODUCT_BANDWIDTH_ID) && named(PRODUCT_DB_STORAGE_ID),
        "{grants:?}"
    );
    assert!(
        grants.iter().all(|(_, _, products)| products.len() == 1),
        "every plan grant names its plan's one product: {grants:?}"
    );
}

/// A refund of a sold pack's line takes back the credit it funded, and nothing it leaves or
/// creates pays for more than bandwidth (I8 also checks each plan grant against its line).
#[tokio::test]
async fn refunding_a_scoped_pack_takes_its_credit_back_without_widening_it() {
    use meteroid_store::repositories::CreditNoteInterface;
    use meteroid_store::repositories::credit_notes::{
        CreateCreditNoteParams, CreditLineItem, CreditType,
    };
    let (env, _usage) = usage_env().await;
    plan_with(
        &env,
        Pricing::Credit {
            unit_price: dec!(18),
            quantity: 1,
            credit_amount: dec!(20),
            expiry: Some(CreditExpiry::Month(3)),
            credit_unit_id: None,
            rollover: None,
            once: false,
            pays_for: vec![PRODUCT_BANDWIDTH_ID],
        },
    )
    .await;
    let sub = start(&env, CUST_UBER_ID, LARGE, date(2024, 1, 1)).await;
    let first = env.get_invoices(sub).await.remove(0);
    pay(&env, &first).await;
    let pack = first
        .line_items
        .iter()
        .find(|line| line.name == "Included credit")
        .expect("the pack line")
        .local_id
        .clone();
    let note = env
        .store()
        .create_credit_note(
            Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: first.id,
                line_items: vec![CreditLineItem::Line {
                    local_id: pack,
                    quantity: Decimal::ONE,
                }],
                reason: None,
                memo: None,
                credit_type: CreditType::Refund,
                custom_properties: None,
            },
        )
        .await
        .expect("credit note");
    env.store()
        .finalize_credit_note(Actor::System, TENANT_ID, note.id)
        .await
        .expect("finalized");

    let grants = grant_rows(&env, CUST_UBER_ID).await;
    assert!(
        grants
            .iter()
            .filter(|grant| grant.source_kind == "CREDIT_PURCHASE")
            .all(|grant| grant.remaining == 0),
        "the pack's credit is taken back"
    );
    let products = grant_products(&env).await;
    assert!(
        products
            .iter()
            .all(|(source, _, products)| source != "CREDIT_PURCHASE"
                || products == &vec![PRODUCT_BANDWIDTH_ID]),
        "{products:?}"
    );
}
