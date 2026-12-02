//! S23. Scale from Sep 1, paid, cancelled for Sep 16. Requested with notice and applied when its
//! history is billed later, its note is issued (finalized and numbered) at the ending, as the
//! invoices of a backdated subscription are at their dates, and recorded when written; requested
//! after Sep 16 (R-016), it is issued when requested. Any change or ending follows the same rule.
//! Rules: R-016, R-210
use common_domain::actor::Actor;
use common_domain::ids::{InvoiceId, SubscriptionId};
use meteroid_domain::credit_notes::CreditNote;
use meteroid_store::repositories::CreditNoteInterface;
use meteroid_store::repositories::subscriptions::CancellationEffectiveAt;

use super::kit::{Halyard, Tax, at, day};

async fn paid_scale_from_sep_1(h: &Halyard) -> (SubscriptionId, InvoiceId) {
    let customer = h.customer("Untaxed", Tax::Untaxed).await;
    let (sub, first) = h.subscribe(customer, h.scale, day(9, 1)).await;
    let first = first.expect("INV-1");
    h.pay(first.id, at(9, 1)).await;
    (sub, first.id)
}

async fn cancel_for_sep_16(
    h: &Halyard,
    sub: SubscriptionId,
    requested_at: chrono::DateTime<chrono::Utc>,
) {
    h.services()
        .cancel_subscription_at(
            Actor::System,
            sub,
            h.tenant,
            None,
            CancellationEffectiveAt::Date(day(9, 16)),
            requested_at,
        )
        .await
        .expect("cancelled for Sep 16");
}

async fn notes(h: &Halyard, invoice: InvoiceId) -> Vec<CreditNote> {
    let notes = h
        .store()
        .list_credit_notes_by_invoice_id(h.tenant, invoice)
        .await
        .expect("notes");
    assert!(!notes.is_empty(), "the second half of September comes back");
    notes
}

#[tokio::test]
async fn s23_a_cancellation_requested_with_notice_is_credited_at_its_ending() {
    let h = Halyard::new().await;
    let (sub, first) = paid_scale_from_sep_1(&h).await;
    cancel_for_sep_16(&h, sub, at(9, 4)).await;
    let billed = common_clock::now().naive_utc();
    h.renew(sub, at(9, 16)).await;

    let ending = at(9, 16).naive_utc();
    for note in notes(&h, first).await {
        assert_eq!(
            note.finalized_at,
            Some(ending),
            "{} is issued at the ending, not when the history was billed",
            note.credit_note_number
        );
        assert!(
            note.created_at >= billed,
            "{} is recorded when it was written",
            note.credit_note_number
        );
    }
    h.check().await;
}

#[tokio::test]
async fn s23_a_cancellation_requested_after_its_day_is_credited_when_requested() {
    let h = Halyard::new().await;
    let (sub, first) = paid_scale_from_sep_1(&h).await;
    let requested = common_clock::now().naive_utc();
    cancel_for_sep_16(&h, sub, at(9, 20)).await;

    for note in notes(&h, first).await {
        assert!(
            note.finalized_at >= Some(requested),
            "{} of a backdated cancellation is issued now, not on Sep 16",
            note.credit_note_number
        );
    }
    h.check().await;
}
