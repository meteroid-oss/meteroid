//! Start, as Meteroid Cloud sells it: 0.7% of what the customer invoices, its first EUR 50,000 free
//! once. The plan grants EUR 350 of credit once (0.7% of 50,000), paying the invoiced volume only,
//! drawn month after month: nothing is due until it is spent, then every month's 0.7% is due whole.
//! A unit of bandwidth stands for EUR 1 invoiced.
use chrono::NaiveDate;
use rust_decimal_macros::dec;

use common_domain::actor::Actor;
use common_domain::ids::{BaseId, SubscriptionId};
use meteroid_domain::Invoice;
use meteroid_domain::enums::InvoiceStatusEnum;
use meteroid_domain::price_components::{ProductRef, UsagePricingModel};
use meteroid_domain::prices::Pricing;

use super::credit_plan_change::{
    LARGE, add_component, date, grant_rows, money, new_pack_product, set_usage, start, usage_env,
};
use crate::data::ids::*;
use crate::harness::TestEnv;
use common_domain::timezone::UtcDay;

/// Start: EUR 350 of credit once, paying the invoiced volume only, then 0.7% of the volume.
async fn start_plan(env: &TestEnv) {
    use diesel_models::run::RunQueryDsl;
    diesel::sql_query("UPDATE billable_metric SET counts_money = TRUE WHERE id = $1")
        .bind::<diesel::sql_types::Uuid, _>(METRIC_BANDWIDTH.as_uuid())
        .execute(&mut env.conn().await)
        .await
        .expect("the volume counts money");
    add_component(
        env,
        "First EUR 50,000 invoiced free",
        LARGE,
        new_pack_product("First EUR 50,000 invoiced free"),
        Pricing::Credit {
            unit_price: dec!(0),
            quantity: 1,
            credit_amount: dec!(350),
            expiry: None,
            credit_unit_id: None,
            rollover: None,
            once: true,
            pays_for: vec![PRODUCT_BANDWIDTH_ID],
        },
    )
    .await;
    add_component(
        env,
        "Invoiced volume",
        LARGE,
        ProductRef::Existing(PRODUCT_BANDWIDTH_ID),
        Pricing::Usage(UsagePricingModel::Percentage { percent: dec!(0.7) }),
    )
    .await;
}

/// The invoice billing the volume of [`from`, `to`), issued.
async fn volume_invoice(
    env: &TestEnv,
    subscription: SubscriptionId,
    from: NaiveDate,
    to: NaiveDate,
) -> Invoice {
    let invoice = env
        .get_invoices(subscription)
        .await
        .into_iter()
        .find(|invoice| {
            invoice.line_items.iter().any(|line| {
                line.metric_id.is_some() && line.start_date == from && line.end_date == to
            })
        })
        .unwrap_or_else(|| panic!("no invoice billing the volume of [{from}, {to})"));
    if invoice.status != InvoiceStatusEnum::Draft {
        return invoice;
    }
    env.services()
        .finalize_invoice(Actor::System, invoice.id, TENANT_ID)
        .await
        .expect("issued")
        .invoice
}

/// Every boundary due by `until`'s noon billed: each pass of the controller moves a subscription
/// one boundary.
async fn bill_until(env: &TestEnv, until: NaiveDate) {
    env.set_now(until.utc_and_hms_opt(12, 0, 0).unwrap().and_utc());
    for _ in 0..20 {
        if env.run_billing_controller().await == 0 {
            return;
        }
    }
    panic!("billing never settles by {until}");
}

/// (volume billed, credit applied, amount due) of an invoice.
fn drawn(invoice: &Invoice) -> (i64, i64, i64) {
    let (subtotal, promotional, _, _, paid, due) = money(invoice);
    (subtotal, promotional + paid, due)
}

/// EUR 20,000 invoiced in January, 40,000 in February, 10,000 in March: January's 140.00 is paid
/// by the credit, February's 280.00 by its last 210.00 and 70.00 due, March's 70.00 due whole.
/// The credit is granted once, on the opening invoice, and never again.
/// Rules: R16, R7
#[tokio::test]
async fn the_first_volume_free_is_drawn_until_spent_then_billed() {
    let (env, usage) = usage_env().await;
    start_plan(&env).await;
    set_usage(&usage, date(2024, 1, 1), date(2024, 2, 1), 20_000);
    set_usage(&usage, date(2024, 2, 1), date(2024, 3, 1), 40_000);
    set_usage(&usage, date(2024, 3, 1), date(2024, 4, 1), 10_000);
    env.set_now(
        date(2024, 1, 1)
            .utc_and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc(),
    );
    let sub = start(&env, CUST_UBER_ID, LARGE, date(2024, 1, 1)).await;
    let opening = env.get_invoices(sub).await.remove(0);
    assert_eq!(opening.amount_due, 0, "nothing to pay to start");

    bill_until(&env, date(2024, 4, 2)).await;

    let january = volume_invoice(&env, sub, date(2024, 1, 1), date(2024, 2, 1)).await;
    assert_eq!(drawn(&january), (14_000, 14_000, 0), "January: all credit");
    let february = volume_invoice(&env, sub, date(2024, 2, 1), date(2024, 3, 1)).await;
    assert_eq!(
        drawn(&february),
        (28_000, 21_000, 7_000),
        "February: the credit's last 210.00, then 70.00 due"
    );
    let march = volume_invoice(&env, sub, date(2024, 3, 1), date(2024, 4, 1)).await;
    assert_eq!(drawn(&march), (7_000, 0, 7_000), "March: due whole");

    let grants = grant_rows(&env, CUST_UBER_ID).await;
    assert_eq!(grants.len(), 1, "granted once: {grants:?}");
    assert_eq!((grants[0].amount, grants[0].remaining), (35_000, 0));
}

/// The credit pays the volume only: a 10.00 monthly fee beside it is due from the first month,
/// while the credit pays January's volume.
/// Rules: R7
#[tokio::test]
async fn the_first_volume_free_pays_the_volume_only() {
    let (env, usage) = usage_env().await;
    start_plan(&env).await;
    add_component(
        &env,
        "Support",
        LARGE,
        ProductRef::Existing(PRODUCT_PLATFORM_FEE_ID),
        Pricing::Rate { rate: dec!(10) },
    )
    .await;
    set_usage(&usage, date(2024, 1, 1), date(2024, 2, 1), 20_000);
    let sub = start(&env, CUST_UBER_ID, LARGE, date(2024, 1, 1)).await;

    env.process_cycles().await;

    let january = volume_invoice(&env, sub, date(2024, 1, 1), date(2024, 2, 1)).await;
    let (_, credit, due) = drawn(&january);
    assert_eq!(credit, 14_000, "the volume paid by the credit");
    assert_eq!(due, january.subtotal - 14_000, "the fee due: {january:?}");
    assert!(due > 0, "the fee is never paid by the credit");
}
