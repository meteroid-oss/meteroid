//! Money given back or written off, as the outside world hears it: a refund to the card, a voided
//! invoice, a voided credit note and an invoice paid in part by hand, each with what it does to
//! the invoice and the webhooks it queues.
use rstest::rstest;
use rust_decimal_macros::dec;

use crate::data::ids::*;
use crate::harness::{TestEnv, test_env};

use common_domain::actor::Actor;
use common_domain::ids::InvoiceId;
use meteroid_domain::PaymentStatusEnum;
use meteroid_domain::connectors::MockRefundBehavior;
use meteroid_domain::credit_notes::CreditNote;
use meteroid_domain::enums::{CreditNoteStatus, InvoicePaymentStatus, InvoiceStatusEnum};
use meteroid_domain::outbox_event::OutboxEvent;
use meteroid_store::repositories::CreditNoteInterface;
use meteroid_store::repositories::credit_notes::{
    CreateCreditNoteParams, CreditLineItem, CreditType,
};
use meteroid_store::services::RefundCommand;

fn actor() -> Actor {
    Actor::User { id: USER_ID }
}

async fn credit_note(
    env: &TestEnv,
    invoice_id: InvoiceId,
    amount_cents: i64,
    credit_type: CreditType,
) -> CreditNote {
    let invoice = env.get_detailed_invoice(invoice_id).await.invoice;
    let local_id = invoice.line_items[0].local_id.clone();
    env.store()
        .create_and_finalize_credit_note(
            actor(),
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id,
                line_items: vec![CreditLineItem::Amount {
                    local_id,
                    amount_cents,
                }],
                reason: Some("Goodwill".to_string()),
                memo: None,
                credit_type,
                custom_properties: None,
            },
        )
        .await
        .expect("a finalized credit note")
}

/// The webhooks about the invoice, its payments, refunds and credit notes, in order.
async fn webhooks_of(env: &TestEnv, invoice_id: InvoiceId) -> Vec<String> {
    env.webhook_out_types(|event| match event {
        OutboxEvent::InvoiceVoided(e) | OutboxEvent::InvoicePaid(e) => e.invoice_id == invoice_id,
        OutboxEvent::PaymentTransactionSaved(e)
        | OutboxEvent::RefundIssued(e)
        | OutboxEvent::RefundSettled(e)
        | OutboxEvent::RefundFailed(e) => e.invoice_id == Some(invoice_id),
        OutboxEvent::CreditNoteCreated(e)
        | OutboxEvent::CreditNoteFinalized(e)
        | OutboxEvent::CreditNoteVoided(e) => e.invoice_id == invoice_id,
        _ => false,
    })
    .await
}

#[rstest]
#[tokio::test]
async fn a_paid_invoice_refunded_to_the_card_announces_the_refund(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let (_, invoice_id, tx, total) = env.settled_paid_card_invoice().await;
    let note = credit_note(&env, invoice_id, total, CreditType::Refund).await;

    let refund = env
        .services()
        .refund_transaction(
            actor(),
            TENANT_ID,
            RefundCommand {
                parent_transaction_id: tx.id,
                amount: total,
                credit_note_id: Some(note.id),
                reason: Some("Goodwill".to_string()),
            },
        )
        .await
        .expect("refunded");
    env.run_outbox_and_orchestration().await;
    assert_eq!(refund.status, PaymentStatusEnum::Settled);

    let summary = env
        .store()
        .get_credit_note_refunds(TENANT_ID, note.id)
        .await
        .expect("refund summary");
    assert_eq!(
        (summary.refunded_cents, summary.refundable_cents),
        (total, 0)
    );
    let invoice = env.get_detailed_invoice(invoice_id).await.invoice;
    assert_eq!(invoice.payment_status, InvoicePaymentStatus::Paid);
    assert_eq!(invoice.amount_due, 0);
    assert_eq!(
        webhooks_of(&env, invoice_id).await,
        vec![
            "payment.succeeded",
            "invoice.paid",
            "credit_note.created",
            "credit_note.finalized",
            "refund.issued",
            "refund.settled",
        ]
    );
}

#[rstest]
#[tokio::test]
async fn a_refund_the_provider_refuses_announces_its_failure(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let (_, invoice_id, tx, _) = env.settled_paid_card_invoice().await;
    let note = credit_note(&env, invoice_id, 1000, CreditType::Refund).await;
    env.set_mock_refund_behavior(MockRefundBehavior::Failed)
        .await;

    let refunded = env
        .services()
        .refund_transaction(
            actor(),
            TENANT_ID,
            RefundCommand {
                parent_transaction_id: tx.id,
                amount: 1000,
                credit_note_id: Some(note.id),
                reason: None,
            },
        )
        .await;
    env.run_outbox_and_orchestration().await;

    let summary = env
        .store()
        .get_credit_note_refunds(TENANT_ID, note.id)
        .await
        .expect("refund summary");
    assert_eq!(summary.refunded_cents, 0, "{refunded:?}");
    let types = webhooks_of(&env, invoice_id).await;
    assert!(types.contains(&"refund.failed".to_string()), "{types:?}");
    assert!(!types.contains(&"refund.settled".to_string()), "{types:?}");
}

#[rstest]
#[tokio::test]
async fn a_voided_invoice_is_announced_and_owes_nothing(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let (_, invoice_id) = env.unpaid_card_invoice().await;

    let voided = env.try_void_invoice(invoice_id).await.expect("voided");
    assert_eq!(voided.invoice.status, InvoiceStatusEnum::Void);
    let types = webhooks_of(&env, invoice_id).await;
    assert_eq!(
        types.iter().filter(|t| *t == "invoice.voided").count(),
        1,
        "{types:?}"
    );
    assert!(
        env.try_void_invoice(invoice_id).await.is_err(),
        "voided once"
    );
    assert_eq!(
        webhooks_of(&env, invoice_id)
            .await
            .iter()
            .filter(|t| *t == "invoice.voided")
            .count(),
        1
    );
}

#[rstest]
#[tokio::test]
async fn a_voided_credit_note_is_announced_and_its_debt_owed_again(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let (_, invoice_id) = env.unpaid_card_invoice().await;
    let total = env.get_detailed_invoice(invoice_id).await.invoice.total;
    let note = credit_note(&env, invoice_id, 1000, CreditType::DebtCancellation).await;
    assert_eq!(
        env.get_detailed_invoice(invoice_id)
            .await
            .invoice
            .amount_due,
        total - 1000
    );

    let voided = env
        .store()
        .void_credit_note(actor(), TENANT_ID, note.id)
        .await
        .expect("voided");
    assert_eq!(voided.status, CreditNoteStatus::Voided);
    let invoice = env.get_detailed_invoice(invoice_id).await.invoice;
    assert_eq!(invoice.amount_due, total);
    assert_eq!(invoice.payment_status, InvoicePaymentStatus::Unpaid);
    assert_eq!(
        webhooks_of(&env, invoice_id).await,
        vec![
            "credit_note.created",
            "credit_note.finalized",
            "credit_note.voided"
        ]
    );
}

#[rstest]
#[tokio::test]
async fn a_manual_payment_of_part_leaves_the_rest_due_then_the_rest_pays_it(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let (_, invoice_id) = env.unpaid_card_invoice().await;
    let total = env.get_detailed_invoice(invoice_id).await.invoice.total;
    assert_eq!(total, 3500);

    for (amount, reference) in [(dec!(14), "wire-1"), (dec!(21), "wire-2")] {
        env.services()
            .add_manual_payment_transaction(
                actor(),
                TENANT_ID,
                invoice_id,
                amount,
                env.now().fixed_offset(),
                Some(reference.to_string()),
            )
            .await
            .expect("manual payment");
        env.run_outbox_and_orchestration().await;
        let invoice = env.get_detailed_invoice(invoice_id).await.invoice;
        if reference == "wire-1" {
            assert_eq!(invoice.payment_status, InvoicePaymentStatus::PartiallyPaid);
            assert_eq!(invoice.amount_due, 2100);
            assert_eq!(
                webhooks_of(&env, invoice_id).await,
                vec!["payment.succeeded"]
            );
        } else {
            assert_eq!(invoice.payment_status, InvoicePaymentStatus::Paid);
            assert_eq!(invoice.amount_due, 0);
        }
    }
    assert_eq!(
        webhooks_of(&env, invoice_id).await,
        vec!["payment.succeeded", "payment.succeeded", "invoice.paid"]
    );
}
