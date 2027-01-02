//! API v2 invoices and credit notes (ADR-0013 §11): a subscription created through v2 issues its
//! invoice, read with its lines and listed by filter and cursor; it is issued, paid by hand once
//! whatever the retries, its files asked for; the invoices a change issues are readable here; a
//! credit note against it is read, listed and linked back.
use crate::data::ids::TENANT_ID;
use crate::helpers::rest_v2::seed;
use crate::helpers::rest_v2::{Answer, Fixture, fixture, moment_from};
use common_domain::actor::Actor;
use common_domain::ids::{BaseId, InvoiceId};
use common_domain::timezone::UtcDayOf;
use meteroid_store::repositories::credit_notes::{
    CreateCreditNoteParams, CreditLineItem, CreditType,
};
use meteroid_store::repositories::{CreditNoteInterface, InvoiceInterface};
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::str::FromStr;

async fn patch(f: &Fixture, path: &str, body: Value) -> Answer {
    f.send(
        f.client
            .patch(f.url(path))
            .bearer_auth(&f.api_key)
            .header("Content-Type", "application/merge-patch+json")
            .body(body.to_string()),
    )
    .await
}

/// A monthly subscription to `studio` of `customer`, invoiced without a payment provider.
async fn subscribe(f: &Fixture, customer: &str, external_id: &str) -> String {
    let created = f
        .post_once(
            "/api/v2/subscriptions",
            &format!("create-{external_id}"),
            json!({
                "customer": customer,
                "plan": "studio",
                "option": "monthly",
                "external_id": external_id,
                "quantities": {"users": "3"},
                "levels": {"api": "1000"},
                "invoicing": {"charge_automatically": false}
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    created.body["id"].as_str().unwrap().to_owned()
}

fn ids_of(page: &Answer) -> Vec<String> {
    page.body["data"]
        .as_array()
        .unwrap_or_else(|| panic!("not a page: {:#}", page.body))
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

/// The subscription's one invoice, issued.
async fn issued_invoice(f: &Fixture, subscription: &str) -> Value {
    let page = f
        .get(&format!("/api/v2/invoices?subscription={subscription}"))
        .await;
    assert_eq!(page.status, StatusCode::OK, "{:#}", page.body);
    let ids = ids_of(&page);
    assert!(!ids.is_empty(), "the subscription issued no invoice");
    let id = &ids[0];
    let invoice = f.get(&format!("/api/v2/invoices/{id}")).await;
    assert_eq!(invoice.status, StatusCode::OK, "{:#}", invoice.body);
    if invoice.body["status"] == "draft" {
        let finalized = f
            .post(&format!("/api/v2/invoices/{id}/finalize"), json!({}))
            .await;
        assert_eq!(finalized.status, StatusCode::OK, "{:#}", finalized.body);
        assert_eq!(finalized.body["status"], "finalized");
        return finalized.body;
    }
    invoice.body
}

/// A file a document has (`files.<kind>`) is served; one it has not is a `404` problem.
async fn file(f: &Fixture, path: &str, document: &Value, kind: &str, content_type: &str) {
    let answer = f.get(&format!("{path}/{kind}")).await;
    if document["files"][kind] == true {
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.header("content-type"), Some(content_type));
    } else {
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{:#}", answer.body);
        assert_eq!(answer.body["code"], "not_found");
    }
}

/// Rules: ADR-0013 §11
#[tokio::test]
async fn test_rest_v2_invoice_read_listed_and_paid() {
    let f = fixture().await;
    seed(&f).await;
    let subscription = subscribe(&f, "spotify", "inv-spotify").await;
    let other = subscribe(&f, "uber", "inv-uber").await;

    // The subscription's invoice, read whole.
    let invoice = issued_invoice(&f, "inv-spotify").await;
    let id = invoice["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("inv_"), "{id}");
    // What it names reads as references; the customer as printed beside.
    assert_eq!(invoice["subscription"]["id"], subscription.as_str());
    assert_eq!(invoice["customer"]["external_id"], "spotify");
    assert!(
        invoice["customer"]["id"]
            .as_str()
            .unwrap()
            .starts_with("cus_")
    );
    assert!(invoice["customer"]["name"].is_string());
    assert_eq!(invoice["customer_details"]["external_id"], "spotify");
    assert!(invoice["customer"].get("billing_address").is_none());
    assert_eq!(invoice["currency"], "EUR");
    assert!(invoice["number"].is_string());
    let lines = invoice["lines"].as_array().unwrap();
    assert!(!lines.is_empty(), "{invoice:#}");
    let products: Vec<&str> = lines
        .iter()
        .filter_map(|line| line["product"]["code"].as_str())
        .collect();
    assert!(
        products.contains(&"platform") && products.contains(&"seat"),
        "lines name their product by code: {products:?}"
    );
    let subtotal: i64 = lines
        .iter()
        .map(|line| line["amount"].as_i64().unwrap())
        .sum();
    assert_eq!(invoice["subtotal"], subtotal);
    let seat = lines
        .iter()
        .find(|line| line["product"]["code"] == "seat")
        .unwrap();
    assert!(seat["product"]["id"].as_str().unwrap().starts_with("prd_"));
    assert!(
        seat["quantity"].is_string(),
        "a quantity is a decimal string"
    );
    assert_eq!(
        invoice["amount_due"].as_i64().unwrap()
            + invoice["amount_paid"].as_i64().unwrap()
            + invoice["applied_credits"].as_i64().unwrap(),
        invoice["total"].as_i64().unwrap() + invoice["carried_balance"].as_i64().unwrap()
    );
    assert_eq!(invoice["payment_status"], "unpaid");
    assert_eq!(invoice["payments"], json!([]));
    assert_eq!(invoice["credit_notes"], json!([]));

    // Its payment link takes no key: a retry with one answers a working link, never a problem.
    let link = f
        .post_once(
            &format!("/api/v2/invoices/{id}/payment-link"),
            "link-1",
            json!({}),
        )
        .await;
    assert_eq!(link.status, StatusCode::OK, "{:#}", link.body);
    let url = link.body["url"].as_str().expect("a url").to_owned();
    assert!(url.contains("/portal/invoice-payment?token="), "{url}");
    let again = f
        .post_once(
            &format!("/api/v2/invoices/{id}/payment-link"),
            "link-1",
            json!({}),
        )
        .await;
    assert_eq!(again.status, StatusCode::OK, "{:#}", again.body);
    assert!(again.header("Idempotent-Replayed").is_none());
    assert_eq!(again.body["url"], url.as_str(), "the live token reused");

    // An id is its prefixed form only: its UUID names nothing.
    let uuid = InvoiceId::from_str(&id).unwrap().as_uuid().to_string();
    let by_uuid = f.get(&format!("/api/v2/invoices/{uuid}")).await;
    assert_eq!(by_uuid.status, StatusCode::NOT_FOUND, "{:#}", by_uuid.body);
    let missing = f.get("/api/v2/invoices/not-an-invoice").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.body["code"], "not_found");

    // Listed by filter, without what a single one reads.
    let spotify = f.get("/api/v2/invoices?customer=spotify").await;
    assert_eq!(spotify.status, StatusCode::OK, "{:#}", spotify.body);
    assert!(ids_of(&spotify).contains(&id));
    assert!(spotify.body["data"][0].get("lines").is_none());
    let uber = f.get("/api/v2/invoices?customer=uber").await;
    assert!(!ids_of(&uber).contains(&id));
    let by_subscription = f
        .get(&format!("/api/v2/invoices?subscription={subscription}"))
        .await;
    assert!(ids_of(&by_subscription).contains(&id));
    let others = f.get("/api/v2/invoices?subscription=inv-uber").await;
    assert!(!ids_of(&others).contains(&id));
    let issued = f
        .get("/api/v2/invoices?status=finalized&currency=eur&issued_after=2000-01-01T00:00:00Z")
        .await;
    assert_eq!(issued.status, StatusCode::OK, "{:#}", issued.body);
    assert!(ids_of(&issued).contains(&id));
    for path in [
        "/api/v2/invoices?status=void",
        "/api/v2/invoices?currency=USD",
        "/api/v2/invoices?payment_status=paid",
        "/api/v2/invoices?updated_after=2999-01-01T00:00:00Z",
    ] {
        let none = f.get(path).await;
        assert_eq!(none.status, StatusCode::OK, "{path}: {:#}", none.body);
        assert!(!ids_of(&none).contains(&id), "{path}");
    }
    let unknown = f.get("/api/v2/invoices?customer=nobody").await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unknown.body["errors"][0]["path"], "customer");
    let not_a_moment = f.get("/api/v2/invoices?updated_after=yesterday").await;
    assert_eq!(not_a_moment.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(not_a_moment.body["errors"][0]["path"], "updated_after");

    // Several statuses, the parameter repeated; created before or after a moment, exclusive.
    let either = f
        .get("/api/v2/invoices?customer=spotify&status=void&status=finalized&limit=100")
        .await;
    assert_eq!(either.status, StatusCode::OK, "{:#}", either.body);
    assert!(ids_of(&either).contains(&id));
    let neither = f
        .get("/api/v2/invoices?customer=spotify&status=void&status=draft&limit=100")
        .await;
    assert!(!ids_of(&neither).contains(&id));
    let unpaid_or_paid = f
        .get(
            "/api/v2/invoices?customer=spotify&payment_status=paid&payment_status=unpaid&limit=100",
        )
        .await;
    assert_eq!(
        unpaid_or_paid.status,
        StatusCode::OK,
        "{:#}",
        unpaid_or_paid.body
    );
    assert!(ids_of(&unpaid_or_paid).contains(&id));
    let created_at = &invoice["created_at"];
    let since = moment_from(created_at, -1);
    let until = moment_from(created_at, 1);
    let created_after = f
        .get(&format!(
            "/api/v2/invoices?customer=spotify&created_after={since}&limit=100"
        ))
        .await;
    assert_eq!(
        created_after.status,
        StatusCode::OK,
        "{:#}",
        created_after.body
    );
    assert!(ids_of(&created_after).contains(&id));
    let created_before = f
        .get(&format!(
            "/api/v2/invoices?customer=spotify&created_before={since}&limit=100"
        ))
        .await;
    assert!(!ids_of(&created_before).contains(&id));
    let within = f
        .get(&format!(
            "/api/v2/invoices?customer=spotify&created_after={since}&created_before={until}&limit=100"
        ))
        .await;
    assert!(ids_of(&within).contains(&id));
    let after_it = f
        .get(&format!(
            "/api/v2/invoices?customer=spotify&created_after={until}&limit=100"
        ))
        .await;
    assert!(!ids_of(&after_it).contains(&id));
    for refused in [
        "/api/v2/invoices?status=finalized&status=paid",
        "/api/v2/invoices?created_after=yesterday",
        "/api/v2/invoices?created_before=2026-13-01T00:00:00Z",
    ] {
        let answer = f.get(refused).await;
        assert_eq!(answer.status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        let parameter = refused.split(['?', '=']).nth(1).unwrap();
        assert_eq!(answer.body["errors"][0]["path"], parameter, "{refused}");
    }

    // Page by page, each once.
    let mut seen: Vec<String> = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let path = match &after {
            Some(cursor) => format!("/api/v2/invoices?limit=1&after={cursor}"),
            None => "/api/v2/invoices?limit=1".to_owned(),
        };
        let page = f.get(&path).await;
        assert_eq!(page.status, StatusCode::OK, "{:#}", page.body);
        let ids = ids_of(&page);
        assert!(ids.len() <= 1);
        seen.extend(ids);
        if page.body["has_more"] == false {
            assert!(page.body["next_cursor"].is_null());
            break;
        }
        after = Some(page.body["next_cursor"].as_str().unwrap().to_owned());
    }
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), seen.len(), "no invoice twice: {seen:?}");
    assert!(seen.contains(&id), "{seen:?}");
    let uber_invoice = ids_of(&others);
    assert!(
        uber_invoice.iter().all(|other| seen.contains(other)),
        "{seen:?} {uber_invoice:?} of {other}"
    );

    // Its files: served once generated.
    let base = format!("/api/v2/invoices/{id}");
    file(&f, &base, &invoice, "pdf", "application/pdf").await;
    file(&f, &base, &invoice, "xml", "application/xml").await;

    // Custom properties, merged.
    let patched = patch(&f, &base, json!({"custom_properties": {}})).await;
    assert_eq!(patched.status, StatusCode::OK, "{:#}", patched.body);
    assert_eq!(patched.body["id"], id.as_str());

    // A payment is recorded with a key only; marked paid once whatever the retries.
    let unkeyed = f
        .post(&format!("{base}/payments"), json!({"amount": 100}))
        .await;
    assert_eq!(unkeyed.status, StatusCode::BAD_REQUEST);
    assert_eq!(unkeyed.body["code"], "idempotency_key_required");
    assert_eq!(unkeyed.body["errors"][0]["path"], "Idempotency-Key");
    let paid = f
        .post_once(
            &format!("{base}/mark-paid"),
            "wire-spotify",
            json!({"reference": "wire-1"}),
        )
        .await;
    assert_eq!(paid.status, StatusCode::OK, "{:#}", paid.body);
    assert_eq!(paid.body["payment_status"], "paid");
    assert_eq!(paid.body["amount_due"], 0);
    assert_eq!(paid.body["amount_paid"], invoice["amount_due"]);
    assert!(paid.body["paid_at"].is_string());
    let payments = paid.body["payments"].as_array().unwrap();
    assert_eq!(payments.len(), 1);
    assert!(payments[0]["id"].as_str().unwrap().starts_with("pay_"));
    assert_eq!(payments[0]["type"], "payment");
    assert_eq!(payments[0]["status"], "settled");
    assert_eq!(payments[0]["reference"], "wire-1");
    let replayed = f
        .post_once(
            &format!("{base}/mark-paid"),
            "wire-spotify",
            json!({"reference": "wire-1"}),
        )
        .await;
    assert_eq!(replayed.status, StatusCode::OK);
    assert_eq!(replayed.header("Idempotent-Replayed"), Some("true"));
    let read = f.get(&base).await;
    assert_eq!(read.body["payments"].as_array().unwrap().len(), 1);
    let listed_paid = f.get("/api/v2/invoices?payment_status=paid").await;
    assert!(ids_of(&listed_paid).contains(&id));

    // Reversed: due again.
    let reversed = f
        .post_once(
            &format!(
                "{base}/payments/{}/reverse",
                payments[0]["id"].as_str().unwrap()
            ),
            "wire-spotify-returned",
            json!({"kind": "returned", "reason": "bank return"}),
        )
        .await;
    assert_eq!(reversed.status, StatusCode::OK, "{:#}", reversed.body);
    assert_eq!(reversed.body["amount_due"], invoice["amount_due"]);
    let returned = reversed.body["payments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|payment| payment["id"] == payments[0]["id"])
        .unwrap();
    assert_eq!(returned["reversal_kind"], "returned");

    // Written off.
    let written_off = f
        .post(&format!("{base}/mark-uncollectible"), json!({}))
        .await;
    assert_eq!(written_off.status, StatusCode::OK, "{:#}", written_off.body);
    assert_eq!(written_off.body["status"], "uncollectible");
    assert!(written_off.body["marked_uncollectible_at"].is_string());
}

/// Rules: ADR-0013 §10, §11
#[tokio::test]
async fn test_rest_v2_change_documents_and_credit_notes() {
    let f = fixture().await;
    seed(&f).await;
    let subscription = subscribe(&f, "comodo", "notes-comodo").await;
    let invoice = issued_invoice(&f, "notes-comodo").await;
    let id = invoice["id"].as_str().unwrap().to_owned();

    // What a change issues is read here.
    let added = f
        .post_once(
            "/api/v2/subscriptions/notes-comodo/quantities/users",
            "notes-seat",
            json!({"delta": "+1"}),
        )
        .await;
    assert_eq!(added.status, StatusCode::OK, "{:#}", added.body);
    for issued in added.body["invoices"].as_array().unwrap() {
        let number = &issued["number"];
        let issued = issued["id"].as_str().unwrap();
        let read = f.get(&format!("/api/v2/invoices/{issued}")).await;
        assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
        assert_eq!(read.body["subscription"]["id"], subscription.as_str());
        assert_eq!(&read.body["number"], number);
    }
    for note in added.body["credit_notes"].as_array().unwrap() {
        let note = note["id"].as_str().unwrap();
        let read = f.get(&format!("/api/v2/credit-notes/{note}")).await;
        assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    }

    // A credit note against the first invoice, issued by an operator.
    let paid = f
        .post(&format!("/api/v2/invoices/{id}/mark-paid"), json!({}))
        .await;
    assert_eq!(paid.status, StatusCode::OK, "{:#}", paid.body);
    let stored = f
        .setup
        .store
        .get_invoice_by_id(TENANT_ID, InvoiceId::from_str(&id).unwrap())
        .await
        .unwrap();
    let credited = stored
        .line_items
        .iter()
        .find(|line| line.amount_subtotal > 0)
        .unwrap();
    let note = f
        .setup
        .store
        .create_and_finalize_credit_note(
            Actor::System,
            TENANT_ID,
            CreateCreditNoteParams {
                invoice_id: stored.id,
                line_items: vec![CreditLineItem::Amount {
                    local_id: credited.local_id.clone(),
                    amount_cents: credited.amount_subtotal,
                }],
                reason: Some("goodwill".to_owned()),
                memo: None,
                credit_type: CreditType::CreditToBalance,
                custom_properties: None,
            },
        )
        .await
        .unwrap();
    let note_id = note.id.to_string();

    let read = f.get(&format!("/api/v2/credit-notes/{note_id}")).await;
    assert_eq!(read.status, StatusCode::OK, "{:#}", read.body);
    assert_eq!(read.body["id"], note_id.as_str());
    assert_eq!(read.body["invoice"]["id"], id.as_str());
    assert!(read.body["invoice"]["number"].is_string());
    assert_eq!(read.body["status"], "finalized");
    assert_eq!(read.body["type"], "credit_to_balance");
    assert_eq!(read.body["origin"], "manual");
    assert_eq!(read.body["reason"], "goodwill");
    assert_eq!(read.body["customer"]["external_id"], "comodo");
    assert!(read.body["total"].as_i64().unwrap() < 0, "{:#}", read.body);
    let lines = read.body["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1);
    assert!(lines[0]["amount"].as_i64().unwrap() < 0, "{:#}", lines[0]);

    // Linked from its invoice, listed by it.
    let invoice_after = f.get(&format!("/api/v2/invoices/{id}")).await;
    assert_eq!(
        invoice_after.body["credit_notes"][0]["id"],
        note_id.as_str()
    );
    assert_eq!(
        invoice_after.body["credit_notes"][0]["number"],
        read.body["number"]
    );
    let of_invoice = f.get(&format!("/api/v2/credit-notes?invoice={id}")).await;
    assert_eq!(of_invoice.status, StatusCode::OK, "{:#}", of_invoice.body);
    assert_eq!(ids_of(&of_invoice), vec![note_id.clone()]);
    assert!(of_invoice.body["data"][0].get("lines").is_none());
    let of_customer = f.get("/api/v2/credit-notes?customer=comodo").await;
    assert!(ids_of(&of_customer).contains(&note_id));
    let of_subscription = f
        .get("/api/v2/credit-notes?subscription=notes-comodo&status=finalized")
        .await;
    assert!(ids_of(&of_subscription).contains(&note_id));
    let drafts = f.get("/api/v2/credit-notes?status=draft").await;
    assert!(!ids_of(&drafts).contains(&note_id));
    let drafts_or_issued = f
        .get("/api/v2/credit-notes?status=draft&status=finalized&limit=100")
        .await;
    assert_eq!(
        drafts_or_issued.status,
        StatusCode::OK,
        "{:#}",
        drafts_or_issued.body
    );
    assert!(ids_of(&drafts_or_issued).contains(&note_id));
    let since = moment_from(&read.body["created_at"], -1);
    let created_after = f
        .get(&format!(
            "/api/v2/credit-notes?created_after={since}&limit=100"
        ))
        .await;
    assert_eq!(
        created_after.status,
        StatusCode::OK,
        "{:#}",
        created_after.body
    );
    assert!(ids_of(&created_after).contains(&note_id));
    let created_before = f
        .get(&format!(
            "/api/v2/credit-notes?created_before={since}&limit=100"
        ))
        .await;
    assert!(!ids_of(&created_before).contains(&note_id));
    let elsewhere = f.get("/api/v2/credit-notes?customer=spotify").await;
    assert!(!ids_of(&elsewhere).contains(&note_id));
    let first = f.get("/api/v2/credit-notes?limit=1").await;
    assert_eq!(first.status, StatusCode::OK, "{:#}", first.body);
    assert!(ids_of(&first).len() <= 1);

    // Its files and custom properties.
    let base = format!("/api/v2/credit-notes/{note_id}");
    file(&f, &base, &read.body, "pdf", "application/pdf").await;
    file(&f, &base, &read.body, "xml", "application/xml").await;
    let patched = patch(&f, &base, json!({"custom_properties": {}})).await;
    assert_eq!(patched.status, StatusCode::OK, "{:#}", patched.body);
    assert_eq!(patched.body["id"], note_id.as_str());
    let missing = f.get("/api/v2/credit-notes/crn_nothing").await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);

    // A note of the stored list reads as the store wrote it.
    let stored_notes = f
        .setup
        .store
        .list_credit_notes_by_invoice_id(TENANT_ID, stored.id)
        .await
        .unwrap();
    assert_eq!(stored_notes.len(), 1);
}

/// Rules: ADR-0013 §12 (`updated_after`)
#[tokio::test]
async fn test_rest_v2_invoice_updated_at_moves_on_every_edit() {
    let f = fixture().await;
    seed(&f).await;
    let created = f
        .post_once(
            "/api/v2/subscriptions",
            "create-edited",
            json!({
                "customer": "spotify",
                "plan": "studio",
                "option": "monthly",
                "external_id": "inv-edited",
                "quantities": {"users": "3"},
                "levels": {"api": "1000"},
                "invoicing": {"charge_automatically": false, "auto_finalize": false}
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let page = f.get("/api/v2/invoices?subscription=inv-edited").await;
    let id = ids_of(&page)
        .first()
        .cloned()
        .expect("the subscription issued no invoice");
    let fixture = &f;
    let read = || {
        let path = format!("/api/v2/invoices/{id}");
        async move {
            let invoice = fixture.get(&path).await;
            assert_eq!(invoice.status, StatusCode::OK, "{:#}", invoice.body);
            invoice.body["updated_at"].as_str().unwrap().to_owned()
        }
    };
    let uuid = InvoiceId::from_str(&id).unwrap().as_uuid().to_string();
    let write = |sql: &'static str| {
        let uuid = uuid.clone();
        async move {
            use diesel_models::run::RunQueryDsl;
            diesel::sql_query(sql)
                .bind::<diesel::sql_types::Text, _>(uuid)
                .execute(&mut fixture.setup.store.get_conn().await.unwrap())
                .await
                .unwrap();
        }
    };
    let before = read().await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    // An edit no store path stamps (a memo written by hand, as an annex or the customer's details
    // of a draft would be): it counts.
    write("UPDATE invoice SET memo = 'edited by hand' WHERE id = $1::uuid").await;
    let edited = read().await;
    assert!(edited > before, "{edited} after {before}");
    let since = f
        .get(&format!(
            "/api/v2/invoices?subscription=inv-edited&updated_after={before}"
        ))
        .await;
    assert_eq!(since.status, StatusCode::OK, "{:#}", since.body);
    assert!(ids_of(&since).contains(&id), "{:#}", since.body);

    // The engine's bookkeeping does not, nor a refresh of the lines that moved none; nor does it
    // send the invoice back to the analytics projector.
    #[derive(diesel::QueryableByName)]
    struct Stamps {
        #[diesel(sql_type = diesel::sql_types::Text)]
        stamps: String,
    }
    let stamps = || {
        let uuid = uuid.clone();
        async move {
            use diesel_models::run::RunQueryDsl;
            diesel::sql_query(
                "SELECT store_committed_at::text || ' ' || COALESCE(store_xid::text, '') AS stamps \
                 FROM invoice WHERE id = $1::uuid",
            )
            .bind::<diesel::sql_types::Text, _>(uuid)
            .get_result::<Stamps>(&mut fixture.setup.store.get_conn().await.unwrap())
            .await
            .unwrap()
            .stamps
        }
    };
    let stamped = stamps().await;
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    write("UPDATE invoice SET next_payment_attempt_at = now() WHERE id = $1::uuid").await;
    assert_eq!(read().await, edited);
    write(
        "UPDATE invoice SET data_updated_at = clock_timestamp() AT TIME ZONE 'UTC' \
         WHERE id = $1::uuid",
    )
    .await;
    assert_eq!(read().await, edited);
    assert_eq!(stamps().await, stamped);
    // A millisecond on: times read at the millisecond, stored at the microsecond.
    let after_edit = (chrono::DateTime::parse_from_rfc3339(&edited).unwrap()
        + chrono::Duration::milliseconds(1))
    .to_utc()
    .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let since_edit = f
        .get(&format!(
            "/api/v2/invoices?subscription=inv-edited&updated_after={after_edit}"
        ))
        .await;
    assert_eq!(since_edit.status, StatusCode::OK, "{:#}", since_edit.body);
    assert!(!ids_of(&since_edit).contains(&id), "{:#}", since_edit.body);
}

/// Two lines written by hand: 2 × 150.00 taxed at 20% and 1 × 99.99 untaxed.
fn one_off(status: &str) -> Value {
    json!({
        "customer": "spotify",
        "currency": "EUR",
        "memo": "Onboarding",
        "status": status,
        "lines": [
            {"name": "Onboarding", "quantity": "2", "unit_price": "150", "tax_rate": "20"},
            {"name": "Training", "quantity": "1", "unit_price": "99.99"}
        ]
    })
}

fn amount(value: &Value) -> i64 {
    value
        .as_i64()
        .unwrap_or_else(|| panic!("not an amount: {value:#}"))
}

/// Rules: ADR-0013 §12 (a one-off invoice written by hand; a draft's lines edited, only a draft's)
#[tokio::test]
async fn test_rest_v2_one_off_invoice_created_and_edited() {
    let f = fixture().await;
    seed(&f).await;

    // Never without a key, refused at its pointer otherwise.
    let unkeyed = f.post("/api/v2/invoices", one_off("draft")).await;
    assert_eq!(unkeyed.status, StatusCode::BAD_REQUEST);
    assert_eq!(unkeyed.body["code"], "idempotency_key_required");
    assert_eq!(unkeyed.body["errors"][0]["path"], "Idempotency-Key");
    for (body, path) in [
        (
            json!({"customer": "nobody", "lines": [{"name": "A", "quantity": "1", "unit_price": "1"}]}),
            "/customer",
        ),
        (
            json!({"customer": "spotify", "lines": [{"name": "A", "quantity": "1"}]}),
            "/lines/0/unit_price",
        ),
        (
            json!({"customer": "spotify", "lines": [{"id": "x", "name": "A", "quantity": "1", "unit_price": "1"}]}),
            "/lines/0/id",
        ),
        (
            json!({"customer": "spotify", "lines": [{"name": "A", "quantity": "1", "unit_price": "1", "tax_rate": "100"}]}),
            "/lines/0/tax_rate",
        ),
        (json!({"customer": "spotify", "lines": []}), "/lines"),
    ] {
        let refused = f.post_once("/api/v2/invoices", path, body).await;
        assert_eq!(
            refused.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{path}: {:#}",
            refused.body
        );
        assert_eq!(refused.body["errors"][0]["path"], path);
    }

    // A draft: 2 × 15000 = 30000 and its 20%, 6000; 9999 untaxed. 39999 + 6000 = 45999.
    let created = f
        .post_once("/api/v2/invoices", "one-off-draft", one_off("draft"))
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let id = created.body["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("inv_"), "{id}");
    assert_eq!(created.body["status"], "draft");
    assert_eq!(created.body["type"], "one_off");
    assert_eq!(created.body["currency"], "EUR");
    assert_eq!(created.body["memo"], "Onboarding");
    assert_eq!(created.body["customer"]["external_id"], "spotify");
    assert!(created.body.get("subscription").is_none());
    let lines = created.body["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "{:#}", created.body);
    assert_eq!(
        (amount(&lines[0]["amount"]), amount(&lines[0]["tax"])),
        (30_000, 6_000)
    );
    assert_eq!(lines[0]["unit_price"], "150");
    assert_eq!(lines[0]["tax_rate"], "20");
    assert_eq!(
        (amount(&lines[1]["amount"]), amount(&lines[1]["tax"])),
        (9_999, 0)
    );
    assert_eq!(amount(&created.body["subtotal"]), 39_999);
    assert_eq!(amount(&created.body["tax"]), 6_000);
    assert_eq!(amount(&created.body["total"]), 45_999);
    assert_eq!(amount(&created.body["amount_due"]), 45_999);
    // Created once, whatever the retries.
    let replayed = f
        .post_once("/api/v2/invoices", "one-off-draft", one_off("draft"))
        .await;
    assert_eq!(replayed.status, StatusCode::CREATED);
    assert_eq!(replayed.header("Idempotent-Replayed"), Some("true"));
    assert_eq!(replayed.body["id"], id.as_str());
    let listed = f.get("/api/v2/invoices?customer=spotify").await;
    assert_eq!(
        ids_of(&listed).iter().filter(|other| **other == id).count(),
        1
    );

    // Edited: the training line kept at 3 units (3 × 9999 = 29997), the onboarding line removed,
    // 1 × 50.00 at 20% added (5000, 1000 of tax): 34997 + 1000 = 35997. The memo cleared.
    let base = format!("/api/v2/invoices/{id}");
    let training = lines[1]["id"].as_str().unwrap().to_owned();
    let invoice_date = created.body["invoice_date"].as_str().unwrap().to_owned();
    let due_date = (chrono::NaiveDate::parse_from_str(&invoice_date, "%Y-%m-%d").unwrap()
        + chrono::Duration::days(30))
    .to_string();
    let edited = patch(
        &f,
        &base,
        json!({
            "lines": [
                {"id": training, "quantity": "3"},
                {"name": "Support", "quantity": "1", "unit_price": "50", "tax_rate": "20"}
            ],
            "memo": null,
            "due_date": due_date
        }),
    )
    .await;
    assert_eq!(edited.status, StatusCode::OK, "{:#}", edited.body);
    let lines = edited.body["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "{:#}", edited.body);
    assert_eq!(
        lines[0]["id"],
        training.as_str(),
        "the line kept keeps its id"
    );
    assert_eq!(lines[0]["name"], "Training");
    assert_eq!(
        (amount(&lines[0]["amount"]), amount(&lines[0]["tax"])),
        (29_997, 0)
    );
    assert_eq!(lines[1]["name"], "Support");
    assert_eq!(
        (amount(&lines[1]["amount"]), amount(&lines[1]["tax"])),
        (5_000, 1_000)
    );
    assert_eq!(amount(&edited.body["subtotal"]), 34_997);
    assert_eq!(amount(&edited.body["total"]), 35_997);
    assert!(edited.body.get("memo").is_none(), "{:#}", edited.body);
    assert_eq!(edited.body["due_date"], due_date.as_str());

    // A line of nothing is refused at its pointer.
    let unknown = patch(&f, &base, json!({"lines": [{"id": "not-a-line"}]})).await;
    assert_eq!(unknown.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unknown.body["errors"][0]["path"], "/lines/0/id");

    // Issued, its lines no longer change; its custom properties still do.
    let finalized = f.post(&format!("{base}/finalize"), json!({})).await;
    assert_eq!(finalized.status, StatusCode::OK, "{:#}", finalized.body);
    assert_eq!(amount(&finalized.body["total"]), 35_997);
    let too_late = patch(
        &f,
        &base,
        json!({"lines": [{"id": training, "quantity": "1"}]}),
    )
    .await;
    assert_eq!(too_late.status, StatusCode::CONFLICT, "{:#}", too_late.body);
    assert_eq!(too_late.body["code"], "invoice_not_draft");
    let memo_too_late = patch(&f, &base, json!({"memo": "late"})).await;
    assert_eq!(memo_too_late.status, StatusCode::CONFLICT);
    let properties = patch(&f, &base, json!({"custom_properties": {}})).await;
    assert_eq!(properties.status, StatusCode::OK, "{:#}", properties.body);

    // Issued at once when asked.
    let issued = f
        .post_once("/api/v2/invoices", "one-off-issued", one_off("finalized"))
        .await;
    assert_eq!(issued.status, StatusCode::CREATED, "{:#}", issued.body);
    assert_eq!(issued.body["status"], "finalized");
    assert!(issued.body["number"].is_string(), "{:#}", issued.body);
    assert_eq!(amount(&issued.body["total"]), 45_999);
}

/// Rules: ADR-0013 §12 (a credit note issued through v2: by quantity, by amount, refunded, left a
/// draft; never on a draft)
#[tokio::test]
async fn test_rest_v2_credit_note_issued() {
    let f = fixture().await;
    seed(&f).await;
    // 2 × 150.00 at 20% (30000 + 6000) and 99.99 (9999): 45999, issued and paid.
    let invoice = f
        .post_once("/api/v2/invoices", "note-invoice", one_off("finalized"))
        .await;
    assert_eq!(invoice.status, StatusCode::CREATED, "{:#}", invoice.body);
    let id = invoice.body["id"].as_str().unwrap().to_owned();
    let paid = f
        .post(&format!("/api/v2/invoices/{id}/mark-paid"), json!({}))
        .await;
    assert_eq!(paid.status, StatusCode::OK, "{:#}", paid.body);
    let onboarding = invoice.body["lines"][0]["id"].as_str().unwrap().to_owned();
    let training = invoice.body["lines"][1]["id"].as_str().unwrap().to_owned();

    // Never without a key; a line not on the invoice, an amount of nothing, two ways at once:
    // refused at their pointer.
    let one_unit = json!({
        "invoice": id,
        "lines": [{"line": onboarding, "quantity": "1"}],
        "reason": "One session cancelled"
    });
    let unkeyed = f.post("/api/v2/credit-notes", one_unit.clone()).await;
    assert_eq!(unkeyed.status, StatusCode::BAD_REQUEST);
    assert_eq!(unkeyed.body["code"], "idempotency_key_required");
    assert_eq!(unkeyed.body["errors"][0]["path"], "Idempotency-Key");
    for (lines, path) in [
        (
            json!([{"line": "not-a-line", "quantity": "1"}]),
            "/lines/0/line",
        ),
        (
            json!([{"line": onboarding, "amount": 0}]),
            "/lines/0/amount",
        ),
        (
            json!([{"line": onboarding, "quantity": "1", "amount": 100}]),
            "/lines/0",
        ),
    ] {
        let refused = f
            .post_once(
                "/api/v2/credit-notes",
                &format!("note-refused-{path}"),
                json!({"invoice": id, "lines": lines}),
            )
            .await;
        assert_eq!(
            refused.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{path}: {:#}",
            refused.body
        );
        assert_eq!(refused.body["errors"][0]["path"], path);
    }

    // One onboarding unit back to the balance: 15000, its tax reversed by the same share,
    // 6000 × 15000/30000 = 3000: 18000.
    let issued = f
        .post_once("/api/v2/credit-notes", "note-one-unit", one_unit.clone())
        .await;
    assert_eq!(issued.status, StatusCode::CREATED, "{:#}", issued.body);
    let note = &issued.body;
    assert!(note["id"].as_str().unwrap().starts_with("crn_"), "{note:#}");
    assert_eq!(note["invoice"]["id"], id.as_str());
    assert_eq!(note["status"], "finalized");
    assert_eq!(note["type"], "credit_to_balance");
    assert_eq!(note["origin"], "manual");
    assert_eq!(note["reason"], "One session cancelled");
    assert_eq!(
        (
            amount(&note["subtotal"]),
            amount(&note["tax"]),
            amount(&note["total"])
        ),
        (-15_000, -3_000, -18_000)
    );
    assert_eq!(amount(&note["credited"]), 18_000);
    let taxes = note["taxes"].as_array().unwrap();
    assert_eq!(taxes.len(), 1, "{note:#}");
    assert_eq!(
        (
            amount(&taxes[0]["taxable_amount"]),
            amount(&taxes[0]["amount"])
        ),
        (-15_000, -3_000),
        "signed as the note's amounts"
    );
    let lines = note["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "{note:#}");
    assert_eq!(amount(&lines[0]["amount"]), -15_000);
    let replayed = f
        .post_once("/api/v2/credit-notes", "note-one-unit", one_unit)
        .await;
    assert_eq!(replayed.status, StatusCode::CREATED);
    assert_eq!(replayed.header("Idempotent-Replayed"), Some("true"));
    assert_eq!(replayed.body, issued.body);
    let of_invoice = f.get(&format!("/api/v2/credit-notes?invoice={id}")).await;
    assert_eq!(ids_of(&of_invoice).len(), 1, "credited once");

    // 50.00 of the training refunded as a correction: 5000, untaxed.
    let refund = f
        .post_once(
            "/api/v2/credit-notes",
            "note-refund",
            json!({
                "invoice": id,
                "lines": [{"line": training, "amount": 5000}],
                "type": "refund",
                "correction": true
            }),
        )
        .await;
    assert_eq!(refund.status, StatusCode::CREATED, "{:#}", refund.body);
    assert_eq!(refund.body["type"], "refund");
    assert_eq!(refund.body["origin"], "correction");
    assert_eq!(amount(&refund.body["total"]), -5_000);

    // Left a draft when asked: the onboarding unit left, 15000.
    let draft = f
        .post_once(
            "/api/v2/credit-notes",
            "note-draft",
            json!({"invoice": id, "lines": [{"line": onboarding, "quantity": "1"}], "status": "draft"}),
        )
        .await;
    assert_eq!(draft.status, StatusCode::CREATED, "{:#}", draft.body);
    assert_eq!(draft.body["status"], "draft");
    assert_eq!(amount(&draft.body["subtotal"]), -15_000);

    // A draft invoice is edited, never credited.
    let draft_invoice = f
        .post_once("/api/v2/invoices", "note-draft-invoice", one_off("draft"))
        .await;
    assert_eq!(draft_invoice.status, StatusCode::CREATED);
    let on_a_draft = f
        .post_once(
            "/api/v2/credit-notes",
            "note-on-a-draft",
            json!({"invoice": draft_invoice.body["id"]}),
        )
        .await;
    assert_eq!(
        on_a_draft.status,
        StatusCode::CONFLICT,
        "{:#}",
        on_a_draft.body
    );
    assert_eq!(on_a_draft.body["code"], "invoice_not_finalized");
}

/// The columns the touch triggers keep for the engine, pinned: changing either list means
/// classifying the column here too, and each one listed still exists.
#[tokio::test]
async fn test_touch_triggers_bookkeeping_is_pinned() {
    use diesel_models::run::RunQueryDsl;

    #[derive(diesel::QueryableByName)]
    struct Text {
        #[diesel(sql_type = diesel::sql_types::Text)]
        value: String,
    }
    const INVOICE: &[&str] = &[
        "updated_at",
        "data_updated_at",
        "store_committed_at",
        "store_xid",
        "conn_meta",
        "next_payment_attempt_at",
        "auto_charge_requested_at",
        "finalize_after",
        "delivery_held_at",
    ];
    const SUBSCRIPTION: &[&str] = &[
        "updated_at",
        "conn_meta",
        "lifecycle_suspended",
        "reconcile_from",
        "next_wake_at",
        "reconcile_arrears_from",
        "billing_failures",
        "billing_first_failed_at",
        "billing_last_failed_at",
        "billing_last_error",
        "billing_retry_at",
    ];

    let f = fixture().await;
    let mut conn = f.setup.store.get_conn().await.unwrap();
    for (table, function, pinned) in [
        ("invoice", "invoice_touch", INVOICE),
        ("subscription", "subscription_touch", SUBSCRIPTION),
    ] {
        let source = diesel::sql_query("SELECT pg_get_functiondef($1::regproc) AS value")
            .bind::<diesel::sql_types::Text, _>(function)
            .get_result::<Text>(&mut conn)
            .await
            .unwrap()
            .value;
        let array = source
            .split_once(":= ARRAY")
            .and_then(|(_, rest)| rest.split_once(']'))
            .map(|(array, _)| array)
            .unwrap_or_else(|| panic!("no bookkeeping array in {function}"));
        let mut listed: Vec<&str> = array.split('\'').skip(1).step_by(2).collect();
        let mut expected = pinned.to_vec();
        listed.sort_unstable();
        expected.sort_unstable();
        assert_eq!(listed, expected, "{function}");

        let columns: Vec<String> = diesel::sql_query(
            "SELECT column_name::text AS value FROM information_schema.columns \
             WHERE table_schema = current_schema() AND table_name = $1",
        )
        .bind::<diesel::sql_types::Text, _>(table)
        .load::<Text>(&mut conn)
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.value)
        .collect();
        for column in pinned {
            assert!(
                columns.iter().any(|c| c == column),
                "{table}.{column} is gone"
            );
        }
    }
}

/// Rules: ADR-0013 §3 (a payment on an invoice that is not issued is a state refusal), §11 (an
/// invoice closed before it was finalized has no number)
#[tokio::test]
async fn test_rest_v2_a_void_or_closed_invoice_refuses_payments_and_has_no_number() {
    let f = fixture().await;
    seed(&f).await;
    subscribe(&f, "spotify", "inv-void").await;
    let invoice = issued_invoice(&f, "inv-void").await;
    let id = invoice["id"].as_str().unwrap().to_owned();
    let voided = f
        .post(&format!("/api/v2/invoices/{id}/void"), json!({}))
        .await;
    assert_eq!(voided.status, StatusCode::OK, "{:#}", voided.body);
    assert_eq!(voided.body["status"], "void");
    assert!(voided.body["number"].is_string(), "{:#}", voided.body);

    let mark_paid = f
        .post(&format!("/api/v2/invoices/{id}/mark-paid"), json!({}))
        .await;
    assert_eq!(
        mark_paid.status,
        StatusCode::CONFLICT,
        "{:#}",
        mark_paid.body
    );
    assert_eq!(mark_paid.body["code"], "invoice_not_finalized");
    let payment = f
        .post_once(
            &format!("/api/v2/invoices/{id}/payments"),
            "pay-void",
            json!({"amount": 100}),
        )
        .await;
    assert_eq!(payment.status, StatusCode::CONFLICT, "{:#}", payment.body);
    assert_eq!(payment.body["code"], "invoice_not_finalized");

    subscribe(&f, "uber", "inv-closed").await;
    let page = f.get("/api/v2/invoices?subscription=inv-closed").await;
    let closed_id = InvoiceId::from_str(page.body["data"][0]["id"].as_str().unwrap()).unwrap();
    {
        use diesel::{ExpressionMethods, QueryDsl};
        use diesel_models::enums::InvoiceStatusEnum;
        use diesel_models::run::RunQueryDsl;
        use diesel_models::schema::invoice::dsl as i;
        let mut conn = f.setup.store.get_conn().await.unwrap();
        diesel::update(i::invoice.filter(i::id.eq(closed_id)))
            .set((
                i::status.eq(InvoiceStatusEnum::Closed),
                i::invoice_number.eq("draft"),
                i::finalized_at.eq(None::<chrono::NaiveDateTime>),
            ))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    let closed = f.get(&format!("/api/v2/invoices/{closed_id}")).await;
    assert_eq!(closed.status, StatusCode::OK, "{:#}", closed.body);
    assert_eq!(closed.body["status"], "closed");
    assert!(closed.body.get("number").is_none(), "{:#}", closed.body);
}

/// A one-off invoice for 300.00 typed at 20%, issued at once.
fn workshop(customer: &str) -> Value {
    json!({
        "customer": customer,
        "status": "finalized",
        "lines": [{"name": "Workshop", "quantity": "1", "unit_price": "300", "tax_rate": "20"}]
    })
}

/// Rules: a one-off invoice is taxed by its customer's tax status, as a subscription's is
#[tokio::test]
async fn test_rest_v2_one_off_invoice_follows_the_customer_tax_status() {
    let f = fixture().await;
    seed(&f).await;

    let taxable = f
        .post_once("/api/v2/invoices", "tax-taxable", workshop("spotify"))
        .await;
    assert_eq!(taxable.status, StatusCode::CREATED, "{:#}", taxable.body);
    assert_eq!(amount(&taxable.body["tax"]), 6_000);
    assert_eq!(amount(&taxable.body["total"]), 36_000);
    assert!(taxable.body["taxes"][0].get("exemption").is_none());

    let mention = "Steuerbefreit nach § 4 Nr. 22 UStG";
    for (status, exemption) in [
        ("exempt", "tax_exempt"),
        ("reverse_charge", "reverse_charge"),
    ] {
        let patched = patch(
            &f,
            "/api/v2/customers/spotify",
            json!({"tax": {"status": status, "exemption_reason": mention, "custom_rates": []}}),
        )
        .await;
        assert_eq!(patched.status, StatusCode::OK, "{:#}", patched.body);
        let invoice = f
            .post_once(
                "/api/v2/invoices",
                &format!("tax-{status}"),
                workshop("spotify"),
            )
            .await;
        assert_eq!(invoice.status, StatusCode::CREATED, "{:#}", invoice.body);
        assert_eq!(
            amount(&invoice.body["tax"]),
            0,
            "{status}: {:#}",
            invoice.body
        );
        assert_eq!(amount(&invoice.body["total"]), 30_000);
        assert_eq!(invoice.body["lines"][0]["tax_rate"], "0");
        assert_eq!(invoice.body["taxes"][0]["exemption"], exemption);
        assert_eq!(invoice.body["taxes"][0]["exemption_reason"], mention);
    }

    let patched = patch(
        &f,
        "/api/v2/customers/spotify",
        json!({"tax": {"status": "taxable", "exemption_reason": null,
            "custom_rates": [{"tax_code": "VAT-RED", "name": "VAT", "rate": "10"}]}}),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:#}", patched.body);
    let custom = f
        .post_once("/api/v2/invoices", "tax-custom", workshop("spotify"))
        .await;
    assert_eq!(custom.status, StatusCode::CREATED, "{:#}", custom.body);
    assert_eq!(amount(&custom.body["tax"]), 3_000);
    assert_eq!(amount(&custom.body["total"]), 33_000);
    assert_eq!(custom.body["taxes"][0]["rate"], "10");
    assert_eq!(custom.body["taxes"][0]["reference"], "VAT-RED");
}

/// Rules: a one-off draft's lines edited are taxed by its customer's tax status, as created
#[tokio::test]
async fn test_rest_v2_one_off_draft_edited_follows_the_customer_tax_status() {
    let f = fixture().await;
    seed(&f).await;

    let mention = "Steuerbefreit nach § 4 Nr. 22 UStG";
    for (status, exemption) in [
        ("exempt", "tax_exempt"),
        ("reverse_charge", "reverse_charge"),
    ] {
        let taxable = patch(
            &f,
            "/api/v2/customers/spotify",
            json!({"tax": {"status": "taxable", "exemption_reason": null, "custom_rates": []}}),
        )
        .await;
        assert_eq!(taxable.status, StatusCode::OK, "{:#}", taxable.body);
        let created = f
            .post_once(
                "/api/v2/invoices",
                &format!("edit-tax-{status}"),
                one_off("draft"),
            )
            .await;
        assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
        assert_eq!(amount(&created.body["tax"]), 6_000);
        let id = created.body["id"].as_str().unwrap().to_owned();
        let onboarding = created.body["lines"][0]["id"].as_str().unwrap().to_owned();

        let patched = patch(
            &f,
            "/api/v2/customers/spotify",
            json!({"tax": {"status": status, "exemption_reason": mention, "custom_rates": []}}),
        )
        .await;
        assert_eq!(patched.status, StatusCode::OK, "{:#}", patched.body);

        // Onboarding 3 × 15000 and Support 1 × 5000, both sent at 20%: 50000, untaxed.
        let edited = patch(
            &f,
            &format!("/api/v2/invoices/{id}"),
            json!({"lines": [
                {"id": onboarding, "quantity": "3"},
                {"name": "Support", "quantity": "1", "unit_price": "50", "tax_rate": "20"}
            ]}),
        )
        .await;
        assert_eq!(edited.status, StatusCode::OK, "{status}: {:#}", edited.body);
        let lines = edited.body["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 2, "{:#}", edited.body);
        for line in lines {
            assert_eq!(line["tax_rate"], "0", "{status}: {line:#}");
            assert_eq!(amount(&line["tax"]), 0, "{status}: {line:#}");
        }
        assert_eq!(
            (amount(&lines[0]["amount"]), amount(&lines[1]["amount"])),
            (45_000, 5_000)
        );
        assert_eq!(amount(&edited.body["subtotal"]), 50_000);
        assert_eq!(
            amount(&edited.body["tax"]),
            0,
            "{status}: {:#}",
            edited.body
        );
        assert_eq!(amount(&edited.body["total"]), 50_000);
        assert_eq!(amount(&edited.body["amount_due"]), 50_000);
        assert_eq!(edited.body["taxes"][0]["exemption"], exemption);
        assert_eq!(edited.body["taxes"][0]["exemption_reason"], mention);
    }
}

/// Rules: an invoice reads where the retries of its failed automatic charge stand
#[tokio::test]
async fn test_rest_v2_invoice_reads_its_payment_retries() {
    use crate::data::ids::{CUST_UBER_PAYMENT_METHOD_ID, PLAN_VERSION_1_LEETCODE_ID};
    use meteroid::workers::pgmq::processors::run_once_invoice_orchestration;
    use std::sync::Arc;

    let f = fixture().await;
    seed(&f).await;
    let pool = &f.setup.store.pool;
    crate::data::payment::run_mock_payment_provider_seed(pool, false).await;
    crate::data::payment::run_customer_payment_methods_seed(pool).await;
    let subscription = crate::harness::subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(common_clock::now().utc_day())
        .on_start()
        .no_trial()
        .no_auto_charge()
        .create(&f.setup.services)
        .await;
    let page = f
        .get(&format!("/api/v2/invoices?subscription={subscription}"))
        .await;
    let id = ids_of(&page)[0].clone();
    let path = format!("/api/v2/invoices/{id}");

    let unpaid = f.get(&path).await;
    assert_eq!(unpaid.status, StatusCode::OK, "{:#}", unpaid.body);
    assert_eq!(unpaid.body["payment_attempt_count"], 0);
    assert!(
        unpaid.body.get("dunning_status").is_none(),
        "{:#}",
        unpaid.body
    );
    assert!(unpaid.body.get("next_payment_attempt_at").is_none());

    crate::data::payment::set_mock_charge_behavior(
        pool,
        meteroid_domain::connectors::MockChargeBehavior::Failed,
    )
    .await;
    f.setup
        .services
        .complete_invoice_payment_automatic(
            TENANT_ID,
            InvoiceId::from_str(&id).unwrap(),
            CUST_UBER_PAYMENT_METHOD_ID,
            None,
        )
        .await
        .expect("the decline is an outcome");
    let (store, services) = (
        Arc::new(f.setup.store.clone()),
        Arc::new(f.setup.services.clone()),
    );
    for _ in 0..2 {
        run_once_invoice_orchestration(store.clone(), services.clone()).await;
    }

    let retrying = f.get(&path).await;
    assert_eq!(
        retrying.body["payment_attempt_count"], 1,
        "{:#}",
        retrying.body
    );
    assert_eq!(retrying.body["dunning_status"], "retrying");
    let next = retrying.body["next_payment_attempt_at"]
        .as_str()
        .expect("a retry planned")
        .to_owned();
    let listed = f
        .get(&format!("/api/v2/invoices?subscription={subscription}"))
        .await;
    let summary = &listed.body["data"][0];
    assert_eq!(summary["next_payment_attempt_at"], next.as_str());
    assert!(
        summary.get("payment_attempt_count").is_none(),
        "{summary:#}"
    );
    assert!(summary.get("dunning_status").is_none());
}

/// Rules: a draft credit note finalized through v2, a finalized one voided; each only from its
/// own status
#[tokio::test]
async fn test_rest_v2_credit_note_finalized_and_voided() {
    let f = fixture().await;
    seed(&f).await;
    let invoice = f
        .post_once(
            "/api/v2/invoices",
            "void-note-invoice",
            one_off("finalized"),
        )
        .await;
    assert_eq!(invoice.status, StatusCode::CREATED, "{:#}", invoice.body);
    let id = invoice.body["id"].as_str().unwrap().to_owned();
    let onboarding = invoice.body["lines"][0]["id"].as_str().unwrap().to_owned();
    let draft = f
        .post_once(
            "/api/v2/credit-notes",
            "void-note-draft",
            json!({
                "invoice": id,
                "lines": [{"line": onboarding, "quantity": "1"}],
                "type": "debt_cancellation",
                "status": "draft"
            }),
        )
        .await;
    assert_eq!(draft.status, StatusCode::CREATED, "{:#}", draft.body);
    assert_eq!(draft.body["status"], "draft");
    let base = format!(
        "/api/v2/credit-notes/{}",
        draft.body["id"].as_str().unwrap()
    );

    let early = f.post(&format!("{base}/void"), json!({})).await;
    assert_eq!(early.status, StatusCode::CONFLICT, "{:#}", early.body);
    assert_eq!(early.body["code"], "conflict");

    let finalized = f.post(&format!("{base}/finalize"), json!({})).await;
    assert_eq!(finalized.status, StatusCode::OK, "{:#}", finalized.body);
    assert_eq!(finalized.body["status"], "finalized");
    assert!(finalized.body["number"].is_string(), "{:#}", finalized.body);
    let credited = f.get(&format!("/api/v2/invoices/{id}")).await;
    assert_eq!(amount(&credited.body["amount_due"]), 45_999 - 18_000);
    let again = f.post(&format!("{base}/finalize"), json!({})).await;
    assert_eq!(again.status, StatusCode::CONFLICT, "{:#}", again.body);

    let voided = f.post(&format!("{base}/void"), json!({})).await;
    assert_eq!(voided.status, StatusCode::OK, "{:#}", voided.body);
    assert_eq!(voided.body["status"], "voided");
    let owed_again = f.get(&format!("/api/v2/invoices/{id}")).await;
    assert_eq!(amount(&owed_again.body["amount_due"]), 45_999);
    let twice = f.post(&format!("{base}/void"), json!({})).await;
    assert_eq!(twice.status, StatusCode::CONFLICT, "{:#}", twice.body);

    let missing = f
        .post("/api/v2/credit-notes/crn_missing/finalize", json!({}))
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{:#}", missing.body);
}

#[derive(diesel::QueryableByName)]
struct Count {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    n: i64,
}

/// Rules: a payment on a written-off invoice is taken; it stays written off until paid in full,
/// which reverses the write-off; a void invoice still refuses it
#[tokio::test]
async fn test_rest_v2_payment_on_a_written_off_invoice() {
    use diesel_models::run::RunQueryDsl;

    let f = fixture().await;
    seed(&f).await;
    let invoice = f
        .post_once("/api/v2/invoices", "written-off", one_off("finalized"))
        .await;
    assert_eq!(invoice.status, StatusCode::CREATED, "{:#}", invoice.body);
    let id = invoice.body["id"].as_str().unwrap().to_owned();
    let base = format!("/api/v2/invoices/{id}");
    let activities = |kind: &'static str| {
        let id = &id;
        let pool = &f.setup.store.pool;
        async move {
            diesel::sql_query(
                "SELECT count(*) AS n FROM entity_activity \
                 WHERE activity_type = $1 AND entity_id = $2",
            )
            .bind::<diesel::sql_types::Text, _>(kind)
            .bind::<diesel::sql_types::Uuid, _>(InvoiceId::from_str(id).unwrap().as_uuid())
            .get_result::<Count>(&mut pool.get().await.unwrap())
            .await
            .unwrap()
            .n
        }
    };
    let reversals = || activities("invoice.write_off_reversed");
    let written_off = f
        .post(&format!("{base}/mark-uncollectible"), json!({}))
        .await;
    assert_eq!(written_off.body["status"], "uncollectible");
    // `invoice.marked_uncollectible`, once: marking it again changes nothing.
    let again = f
        .post(&format!("{base}/mark-uncollectible"), json!({}))
        .await;
    assert_eq!(again.body["status"], "uncollectible", "{:#}", again.body);
    assert_eq!(activities("invoice.marked_uncollectible").await, 1);

    // Short of what is due: taken, partly paid, still written off.
    let part = f
        .post_once(
            &format!("{base}/payments"),
            "written-off-part",
            json!({"amount": 10_000, "reference": "late-wire-1"}),
        )
        .await;
    assert_eq!(part.status, StatusCode::OK, "{:#}", part.body);
    assert_eq!(part.body["status"], "uncollectible");
    assert_eq!(part.body["payment_status"], "partially_paid");
    assert!(
        part.body["marked_uncollectible_at"].is_string(),
        "{:#}",
        part.body
    );
    assert_eq!(amount(&part.body["amount_due"]), 45_999 - 10_000);
    assert_eq!(reversals().await, 0);

    // The rest: paid in full, the write-off reversed.
    let paid = f
        .post_once(
            &format!("{base}/mark-paid"),
            "written-off-rest",
            json!({"reference": "late-wire-2"}),
        )
        .await;
    assert_eq!(paid.status, StatusCode::OK, "{:#}", paid.body);
    assert_eq!(paid.body["status"], "finalized");
    assert_eq!(paid.body["payment_status"], "paid");
    assert_eq!(amount(&paid.body["amount_due"]), 0);
    assert_eq!(reversals().await, 1);

    // A void invoice takes nothing.
    let other = f
        .post_once("/api/v2/invoices", "voided-then-paid", one_off("finalized"))
        .await;
    let other_base = format!("/api/v2/invoices/{}", other.body["id"].as_str().unwrap());
    let voided = f.post(&format!("{other_base}/void"), json!({})).await;
    assert_eq!(voided.status, StatusCode::OK, "{:#}", voided.body);
    let refused = f
        .post_once(
            &format!("{other_base}/payments"),
            "voided-payment",
            json!({"amount": 100}),
        )
        .await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{:#}", refused.body);
    assert_eq!(refused.body["code"], "invoice_not_finalized");
}

/// Rules: a write-off counts the payments settled before it: their settlement, queued or
/// redelivered after it, leaves the invoice written off; money received later reverses it once
#[tokio::test]
async fn test_rest_v2_write_off_after_a_payment_stands() {
    use diesel_models::run::RunQueryDsl;
    use meteroid::workers::pgmq::processors::run_once_invoice_orchestration;
    use meteroid_store::repositories::payment_transactions::PaymentTransactionInterface;
    use std::sync::Arc;

    let f = fixture().await;
    seed(&f).await;
    let invoice = f
        .post_once(
            "/api/v2/invoices",
            "paid-then-written-off",
            one_off("finalized"),
        )
        .await;
    assert_eq!(invoice.status, StatusCode::CREATED, "{:#}", invoice.body);
    let id = invoice.body["id"].as_str().unwrap().to_owned();
    let invoice_id = InvoiceId::from_str(&id).unwrap();
    let base = format!("/api/v2/invoices/{id}");
    let part = f
        .post_once(
            &format!("{base}/payments"),
            "paid-then-written-off-part",
            json!({"amount": 10_000, "reference": "wire-1"}),
        )
        .await;
    assert_eq!(
        part.body["payment_status"], "partially_paid",
        "{:#}",
        part.body
    );
    let written_off = f
        .post(&format!("{base}/mark-uncollectible"), json!({}))
        .await;
    assert_eq!(
        written_off.body["status"], "uncollectible",
        "{:#}",
        written_off.body
    );

    // The settlement the payment queued, delivered after the write-off, then redelivered.
    let (store, services) = (
        Arc::new(f.setup.store.clone()),
        Arc::new(f.setup.services.clone()),
    );
    run_once_invoice_orchestration(store.clone(), services.clone()).await;
    let settle_last = || async {
        let payment = f
            .setup
            .store
            .last_settled_payment_tx_by_invoice_id(TENANT_ID, invoice_id)
            .await
            .unwrap()
            .expect("a recorded payment");
        f.setup
            .services
            .on_payment_transaction_settled(payment.into())
            .await
            .unwrap();
    };
    settle_last().await;
    let reversals = || async {
        diesel::sql_query(
            "SELECT count(*) AS n FROM entity_activity \
             WHERE activity_type = 'invoice.write_off_reversed' AND entity_id = $1",
        )
        .bind::<diesel::sql_types::Uuid, _>(invoice_id.as_uuid())
        .get_result::<Count>(&mut f.setup.store.pool.get().await.unwrap())
        .await
        .unwrap()
        .n
    };

    let stands = f.get(&base).await;
    assert_eq!(stands.body["status"], "uncollectible", "{:#}", stands.body);
    assert_eq!(amount(&stands.body["amount_due"]), 45_999 - 10_000);
    assert_eq!(reversals().await, 0);
    let void = f.post(&format!("{base}/void"), json!({})).await;
    assert_eq!(void.status, StatusCode::CONFLICT, "{:#}", void.body);
    assert_eq!(void.body["code"], "invoice_not_finalized");

    // The rest, received after the write-off: collected again, once however often it is settled.
    let rest = f
        .post_once(
            &format!("{base}/payments"),
            "paid-then-written-off-rest",
            json!({"amount": 45_999 - 10_000, "reference": "wire-2"}),
        )
        .await;
    assert_eq!(rest.body["status"], "finalized", "{:#}", rest.body);
    assert_eq!(rest.body["payment_status"], "paid");
    run_once_invoice_orchestration(store, services).await;
    settle_last().await;
    assert_eq!(reversals().await, 1);
    let paid = f.get(&base).await;
    assert_eq!(paid.body["status"], "finalized", "{:#}", paid.body);
    assert_eq!(amount(&paid.body["amount_due"]), 0);
}

/// Rules: a collection in flight owns the invoice: neither a write-off nor a void is taken
/// under it (409)
#[tokio::test]
async fn test_rest_v2_write_off_refused_with_a_payment_in_flight() {
    use crate::data::ids::{CUST_UBER_PAYMENT_METHOD_ID, PLAN_VERSION_1_LEETCODE_ID};

    let f = fixture().await;
    seed(&f).await;
    let pool = &f.setup.store.pool;
    crate::data::payment::run_mock_payment_provider_seed(pool, false).await;
    crate::data::payment::run_customer_payment_methods_seed(pool).await;
    let subscription = crate::harness::subscription()
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(common_clock::now().utc_day())
        .on_start()
        .no_trial()
        .no_auto_charge()
        .create(&f.setup.services)
        .await;
    let page = f
        .get(&format!("/api/v2/invoices?subscription={subscription}"))
        .await;
    let id = ids_of(&page)[0].clone();
    let base = format!("/api/v2/invoices/{id}");

    crate::data::payment::set_mock_charge_behavior(
        pool,
        meteroid_domain::connectors::MockChargeBehavior::Pending,
    )
    .await;
    f.setup
        .services
        .complete_invoice_payment_automatic(
            TENANT_ID,
            InvoiceId::from_str(&id).unwrap(),
            CUST_UBER_PAYMENT_METHOD_ID,
            None,
        )
        .await
        .expect("the charge is sent");

    let written_off = f
        .post(&format!("{base}/mark-uncollectible"), json!({}))
        .await;
    assert_eq!(
        written_off.status,
        StatusCode::CONFLICT,
        "{:#}",
        written_off.body
    );
    assert_eq!(written_off.body["code"], "conflict");
    let void = f.post(&format!("{base}/void"), json!({})).await;
    assert_eq!(void.status, StatusCode::CONFLICT, "{:#}", void.body);
    let still = f.get(&base).await;
    assert_eq!(still.body["status"], "finalized", "{:#}", still.body);
}

/// Rules: a refund note gives its money back as it is issued, through the payment provider or
/// recorded as refunded outside Meteroid; its refund status says whether the money moved
#[tokio::test]
async fn test_rest_v2_refund_credit_note_moves_the_money() {
    use crate::data::ids::CUST_SPOTIFY_PAYMENT_METHOD_ID;
    use meteroid::workers::pgmq::processors::run_once_invoice_orchestration;
    use std::sync::Arc;

    let f = fixture().await;
    seed(&f).await;
    let pool = &f.setup.store.pool;
    crate::data::payment::run_mock_payment_provider_seed(pool, false).await;
    crate::data::payment::run_customer_payment_methods_seed(pool).await;

    // Paid by card.
    let by_card = f
        .post_once("/api/v2/invoices", "refund-card", one_off("finalized"))
        .await;
    let card_id = by_card.body["id"].as_str().unwrap().to_owned();
    let (tx, _) = f
        .setup
        .services
        .complete_invoice_payment_automatic(
            TENANT_ID,
            InvoiceId::from_str(&card_id).unwrap(),
            CUST_SPOTIFY_PAYMENT_METHOD_ID,
            None,
        )
        .await
        .expect("charged");
    for _ in 0..2 {
        run_once_invoice_orchestration(
            Arc::new(f.setup.store.clone()),
            Arc::new(f.setup.services.clone()),
        )
        .await;
    }
    let training = by_card.body["lines"][1]["id"].as_str().unwrap().to_owned();
    let refund_note = |invoice: &str, refund: Value| {
        json!({
            "invoice": invoice,
            "lines": [{"line": training, "amount": 5000}],
            "type": "refund",
            "refund": refund
        })
    };

    // Not a refund note, or left a draft: refused at `/refund`.
    let to_balance = f
        .post_once(
            "/api/v2/credit-notes",
            "refund-to-balance",
            json!({"invoice": card_id, "refund": {"method": "payment_method"}}),
        )
        .await;
    assert_eq!(to_balance.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(to_balance.body["errors"][0]["path"], "/refund");

    let refunded = f
        .post_once(
            "/api/v2/credit-notes",
            "refund-by-card",
            refund_note(&card_id, json!({"method": "payment_method"})),
        )
        .await;
    assert_eq!(refunded.status, StatusCode::CREATED, "{:#}", refunded.body);
    assert_eq!(amount(&refunded.body["refunded"]), 5_000);
    assert_eq!(
        refunded.body["refund_status"], "succeeded",
        "{:#}",
        refunded.body
    );
    let invoice = f.get(&format!("/api/v2/invoices/{card_id}")).await;
    let refund = invoice.body["payments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|payment| payment["type"] == "refund")
        .unwrap_or_else(|| panic!("a refund: {:#}", invoice.body));
    assert_eq!(refund["refunds_payment"], tx.id.to_string());
    assert_eq!(refund["credit_note"]["id"], refunded.body["id"]);

    // Paid by transfer: no provider refunds it; recorded as refunded outside Meteroid.
    let by_hand = f
        .post_once("/api/v2/invoices", "refund-wire", one_off("finalized"))
        .await;
    let wire_id = by_hand.body["id"].as_str().unwrap().to_owned();
    let paid = f
        .post_once(
            &format!("/api/v2/invoices/{wire_id}/mark-paid"),
            "refund-wire-paid",
            json!({}),
        )
        .await;
    assert_eq!(paid.status, StatusCode::OK, "{:#}", paid.body);
    let training = by_hand.body["lines"][1]["id"].as_str().unwrap().to_owned();
    let wire_note = |refund: Value| {
        json!({
            "invoice": wire_id,
            "lines": [{"line": training, "amount": 5000}],
            "type": "refund",
            "refund": refund
        })
    };
    let no_card = f
        .post_once(
            "/api/v2/credit-notes",
            "refund-wire-card",
            wire_note(json!({"method": "payment_method"})),
        )
        .await;
    assert_eq!(
        no_card.status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:#}",
        no_card.body
    );
    assert_eq!(no_card.body["errors"][0]["path"], "/refund");
    let external = f
        .post_once(
            "/api/v2/credit-notes",
            "refund-wire-external",
            wire_note(json!({"method": "external", "reference": "wire-back-1"})),
        )
        .await;
    assert_eq!(external.status, StatusCode::CREATED, "{:#}", external.body);
    assert_eq!(
        external.body["refund_status"], "succeeded",
        "{:#}",
        external.body
    );

    // Without `refund`, nothing moves and the note says so.
    let unmoved = f
        .post_once("/api/v2/credit-notes", "refund-unmoved", {
            let mut body = wire_note(Value::Null);
            body.as_object_mut().unwrap().remove("refund");
            body["lines"][0]["amount"] = json!(1000);
            body
        })
        .await;
    assert_eq!(unmoved.status, StatusCode::CREATED, "{:#}", unmoved.body);
    assert_eq!(unmoved.body["refund_status"], "not_started");
}

/// Rules: a one-off draft refreshes its tax by the customer's tax status, its lines as written
#[tokio::test]
async fn test_rest_v2_one_off_draft_refreshed() {
    let f = fixture().await;
    seed(&f).await;

    let mut draft = workshop("spotify");
    draft["status"] = json!("draft");
    let created = f
        .post_once("/api/v2/invoices", "refresh-draft", draft)
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    assert_eq!(amount(&created.body["tax"]), 6_000);
    let base = format!("/api/v2/invoices/{}", created.body["id"].as_str().unwrap());

    let mention = "Steuerbefreit nach § 4 Nr. 22 UStG";
    let patched = patch(
        &f,
        "/api/v2/customers/spotify",
        json!({"tax": {"status": "exempt", "exemption_reason": mention, "custom_rates": []}}),
    )
    .await;
    assert_eq!(patched.status, StatusCode::OK, "{:#}", patched.body);

    let refreshed = f.post(&format!("{base}/refresh"), json!({})).await;
    assert_eq!(refreshed.status, StatusCode::OK, "{:#}", refreshed.body);
    assert_eq!(amount(&refreshed.body["tax"]), 0);
    assert_eq!(amount(&refreshed.body["total"]), 30_000);
    assert_eq!(refreshed.body["lines"].as_array().unwrap().len(), 1);
    assert_eq!(refreshed.body["lines"][0]["name"], "Workshop");
    assert_eq!(refreshed.body["taxes"][0]["exemption"], "tax_exempt");
    assert_eq!(refreshed.body["taxes"][0]["exemption_reason"], mention);

    let finalized = f.post(&format!("{base}/finalize"), json!({})).await;
    assert_eq!(finalized.status, StatusCode::OK, "{:#}", finalized.body);
    let refused = f.post(&format!("{base}/refresh"), json!({})).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{:#}", refused.body);
    assert_eq!(refused.body["code"], "invoice_not_draft");
}

/// Rules: an invoice's automatic collection is turned off and on by a patch while it is a draft
/// or due, never once paid or void
#[tokio::test]
async fn test_rest_v2_invoice_auto_collection_patched() {
    let f = fixture().await;
    seed(&f).await;
    let draft = f
        .post_once("/api/v2/invoices", "auto-draft", one_off("draft"))
        .await;
    assert_eq!(draft.status, StatusCode::CREATED, "{:#}", draft.body);
    assert_eq!(draft.body["auto_collection"], true);
    let draft_path = format!("/api/v2/invoices/{}", draft.body["id"].as_str().unwrap());
    let off = patch(&f, &draft_path, json!({"auto_collection": false})).await;
    assert_eq!(off.status, StatusCode::OK, "{:#}", off.body);
    assert_eq!(off.body["auto_collection"], false);

    let issued = f
        .post_once("/api/v2/invoices", "auto-issued", one_off("finalized"))
        .await;
    let base = format!("/api/v2/invoices/{}", issued.body["id"].as_str().unwrap());
    let paused = patch(&f, &base, json!({"auto_collection": false})).await;
    assert_eq!(paused.status, StatusCode::OK, "{:#}", paused.body);
    assert_eq!(paused.body["auto_collection"], false);
    assert_eq!(paused.body["dunning_status"], "paused");
    assert!(paused.body.get("next_payment_attempt_at").is_none());
    let resumed = patch(&f, &base, json!({"auto_collection": true})).await;
    assert_eq!(resumed.status, StatusCode::OK, "{:#}", resumed.body);
    assert_eq!(resumed.body["auto_collection"], true);
    assert!(resumed.body.get("dunning_status").is_none());

    let paid = f.post(&format!("{base}/mark-paid"), json!({})).await;
    assert_eq!(paid.status, StatusCode::OK, "{:#}", paid.body);
    let refused = patch(&f, &base, json!({"auto_collection": false})).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{:#}", refused.body);
    assert_eq!(refused.body["code"], "conflict");
}

/// A draft refreshed is priced again from its lines: totals drifted in storage are put back. A
/// one-off draft keeps its lines. Only a draft is refreshed; an unknown id is not found.
/// Rules: ADR-0013 §11 (refresh_invoice)
#[tokio::test]
async fn test_rest_v2_refresh_prices_a_draft_again() {
    use diesel::{ExpressionMethods, QueryDsl};
    use diesel_models::run::RunQueryDsl;
    use diesel_models::schema::invoice::dsl as i;

    let f = fixture().await;
    seed(&f).await;
    let created = f
        .post_once(
            "/api/v2/subscriptions",
            "create-refreshed",
            json!({
                "customer": "spotify",
                "plan": "studio",
                "option": "monthly",
                "external_id": "inv-refreshed",
                "quantities": {"users": "3"},
                "levels": {"api": "1000"},
                "invoicing": {"charge_automatically": false, "auto_finalize": false}
            }),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{:#}", created.body);
    let page = f.get("/api/v2/invoices?subscription=inv-refreshed").await;
    let id = ids_of(&page)[0].clone();
    let draft = f.get(&format!("/api/v2/invoices/{id}")).await.body;
    assert_eq!(draft["status"], "draft", "{draft:#}");
    let total = amount(&draft["total"]);
    assert!(total > 0, "{draft:#}");

    let invoice_id = InvoiceId::from_str(&id).unwrap();
    diesel::update(i::invoice.filter(i::id.eq(invoice_id)))
        .set((i::total.eq(1), i::subtotal.eq(1), i::amount_due.eq(1)))
        .execute(&mut f.setup.store.pool.get().await.unwrap())
        .await
        .expect("drift the stored totals");
    let refreshed = f
        .post(&format!("/api/v2/invoices/{id}/refresh"), json!({}))
        .await;
    assert_eq!(refreshed.status, StatusCode::OK, "{:#}", refreshed.body);
    assert_eq!(refreshed.body["id"], id.as_str());
    assert_eq!(refreshed.body["status"], "draft");
    assert_eq!(amount(&refreshed.body["total"]), total);
    assert_eq!(
        amount(&refreshed.body["amount_due"]),
        amount(&draft["amount_due"])
    );
    assert_eq!(refreshed.body["lines"], draft["lines"]);
    assert_eq!(
        f.get(&format!("/api/v2/invoices/{id}")).await.body["total"],
        total
    );

    let finalized = f
        .post(&format!("/api/v2/invoices/{id}/finalize"), json!({}))
        .await;
    assert_eq!(finalized.status, StatusCode::OK, "{:#}", finalized.body);
    let issued = f
        .post(&format!("/api/v2/invoices/{id}/refresh"), json!({}))
        .await;
    assert_eq!(issued.status, StatusCode::CONFLICT, "{:#}", issued.body);
    assert_eq!(issued.body["code"], "invoice_not_draft");
    let one_off = f
        .post_once("/api/v2/invoices", "refresh-one-off", one_off("draft"))
        .await;
    assert_eq!(one_off.status, StatusCode::CREATED, "{:#}", one_off.body);
    let one_off_refreshed = f
        .post(
            &format!(
                "/api/v2/invoices/{}/refresh",
                one_off.body["id"].as_str().unwrap()
            ),
            json!({}),
        )
        .await;
    assert_eq!(
        one_off_refreshed.status,
        StatusCode::OK,
        "a one-off draft keeps its lines as written: {:#}",
        one_off_refreshed.body
    );
    assert_eq!(one_off_refreshed.body["lines"], one_off.body["lines"]);
    assert_eq!(amount(&one_off_refreshed.body["total"]), 45_999);
    let missing = f
        .post(
            &format!("/api/v2/invoices/{}/refresh", InvoiceId::new()),
            json!({}),
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND, "{:#}", missing.body);
}
