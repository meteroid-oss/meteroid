//! Customer email fixtures shared by the core and the email customization tests.

use common_domain::ids::{BaseId, CustomerId, InvoiceId, InvoicingEntityId, TenantId};
use diesel_models::entity_activity::EntityActivityRow;
use diesel_models::query::sent_email::SentEmailFilter;
use diesel_models::sent_email::SentEmailRow;
use meteroid_domain::customer_emails::{EmailContext, EmailKind};
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::pgmq::EmailSendAttempts;
use meteroid_domain::{CustomerPatch, InvoicingEntityNew, InvoicingEntityPatch};
use meteroid_grpc::meteroid::api::customeremails::v1 as api;
use meteroid_store::Store;
use meteroid_store::repositories::customer_emails::settings_row_new;
use meteroid_store::repositories::invoicing_entities::InvoicingEntityInterface;
use meteroid_store::repositories::{CustomerEmailsInterface, CustomersInterface};

use super::{TestEnv, subscription};
use crate::data::ids::{INVOICING_ENTITY_ID, ORGANIZATION_ID, TENANT_ID};
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;

/// Turns a kind of the entity's emails on or off in the database, as the email customization
/// module would.
pub async fn set_email_kind(
    store: &Store,
    tenant_id: TenantId,
    entity: InvoicingEntityId,
    kind: EmailKind,
    enabled: bool,
) {
    let mut conn = store.get_conn().await.expect("conn");
    let mut settings = store
        .get_email_settings_tx(&mut conn, tenant_id, entity)
        .await
        .expect("email settings");
    if enabled {
        settings.disabled_kinds.remove(&kind);
    } else {
        settings.disabled_kinds.insert(kind);
    }
    settings_row_new(tenant_id, &settings)
        .set_kind_enabled(
            &mut conn,
            &kind.to_string(),
            enabled,
            common_clock::now().naive_utc(),
        )
        .await
        .expect("set kind");
}

pub const RECIPIENT: &str = "billing@uber.example";
pub const PLACEHOLDER_PDF: &[u8] = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[]/Count 0>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";

/// The seeded tenant's emails are `Off`; every send test sets the mode explicitly.
pub async fn enable_emails(env: &TestEnv) {
    env.set_email_delivery_mode(diesel_models::enums::EmailDeliveryModeEnum::Live)
        .await;
}

pub async fn set_recipients(
    env: &TestEnv,
    customer: CustomerId,
    emails: &[&str],
    locales: &[&str],
) {
    env.store()
        .patch_customer(
            Actor::System,
            TENANT_ID,
            CustomerPatch {
                scheduled_timezone_change: None,
                id: customer,
                name: None,
                alias: None,
                billing_email: None,
                invoicing_emails: Some(emails.iter().map(|e| e.to_string()).collect()),
                phone: None,
                currency: None,
                billing_address: None,
                shipping_address: None,
                invoicing_entity_id: None,
                vat_number: None,
                legal_number: None,
                buyer_reference: None,
                electronic_address: None,
                custom_taxes: None,
                current_payment_method_id: None,
                tax_status: None,
                exemption_reason: None,
                connected_account_id: None,
                custom_properties: None,
                preferred_locales: Some(locales.iter().map(|l| l.to_string()).collect()),
                customer_type: None,
                first_name: None,
                last_name: None,
            },
        )
        .await
        .expect("patch customer");
}

/// Extra customer-facing locales of the seeded (French) entity, on top of its fr-FR default.
pub async fn set_customer_extra_locales(env: &TestEnv, locales: &[&str]) {
    env.store()
        .patch_invoicing_entity(
            Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                customer_extra_locales: Some(locales.iter().map(|l| l.to_string()).collect()),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .expect("customer extra locales");
}

/// The seeded entity's customer-facing default; `None` follows the invoice language again.
pub async fn set_customer_locale(env: &TestEnv, locale: Option<&str>) {
    env.store()
        .patch_invoicing_entity(
            Actor::System,
            InvoicingEntityPatch {
                id: INVOICING_ENTITY_ID,
                customer_locale: Some(locale.map(str::to_string)),
                ..Default::default()
            },
            TENANT_ID,
        )
        .await
        .expect("customer locale");
}

pub async fn clients(env: &TestEnv) -> AllClients {
    let auth = meteroid_it::svc_auth::login(env.setup.channel.clone()).await;
    AllClients::from_channel(
        env.setup.channel.clone(),
        &auth.token,
        "TESTORG",
        "testslug",
    )
}

/// A finalized, unpaid invoice that went through the pipeline (PDF stored, `invoice_ready`
/// queued for the customer's `invoicing_emails`).
pub async fn pipeline_invoice(env: &TestEnv, customer: CustomerId) -> InvoiceId {
    let sub_id = subscription()
        .customer(customer)
        .on_start()
        .no_trial()
        .no_auto_charge()
        .create(env.services())
        .await;
    env.run_outbox_and_orchestration().await;
    env.get_invoices(sub_id).await[0].id
}

pub async fn enqueue(env: &TestEnv, kind: EmailKind, context: EmailContext, key: &str) {
    env.store()
        .enqueue_customer_email(TENANT_ID, kind, context, key.to_string())
        .await
        .expect("enqueue");
}

pub async fn sent_rows(env: &TestEnv) -> Vec<SentEmailRow> {
    let mut conn = env.conn().await;
    SentEmailRow::list(&mut conn, TENANT_ID, &SentEmailFilter::default(), None, 100)
        .await
        .expect("list sent_email")
        .into_iter()
        .map(|r| r.email)
        .collect()
}

pub async fn activities(
    env: &TestEnv,
    entity_type: &str,
    id: uuid::Uuid,
) -> Vec<EntityActivityRow> {
    let mut conn = env.conn().await;
    EntityActivityRow::list_by_entity(&mut conn, TENANT_ID, entity_type, id, None, 50)
        .await
        .expect("list activities")
}

pub fn reasons(rows: &[EntityActivityRow], activity_type: &str) -> Vec<String> {
    rows.iter()
        .filter(|a| a.activity_type == activity_type)
        .filter_map(|a| {
            a.metadata
                .as_ref()
                .and_then(|m| m.get("reason"))
                .and_then(|r| r.as_str())
                .map(String::from)
        })
        .collect()
}

/// Every message on the email queue, visible or not: `(attempts, seconds until visible)`.
pub async fn queued_email_messages(env: &TestEnv) -> Vec<(EmailSendAttempts, i64)> {
    use diesel_models::run::RunQueryDsl;

    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = diesel::sql_types::Jsonb)]
        message: serde_json::Value,
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        visible_in: i64,
    }
    let mut conn = env.conn().await;
    diesel::sql_query(
        "SELECT message, CAST(EXTRACT(EPOCH FROM (vt - now())) AS BIGINT) AS visible_in \
         FROM pgmq.q_send_email_request ORDER BY msg_id",
    )
    .load::<Row>(&mut conn)
    .await
    .expect("read queue")
    .into_iter()
    .map(|r| {
        let attempts = serde_json::from_value::<EmailSendAttempts>(
            r.message["CustomerEmail"]["attempts"].clone(),
        )
        .unwrap_or_default();
        (attempts, r.visible_in)
    })
    .collect()
}

pub async fn delete_settings_row(env: &TestEnv, entity: InvoicingEntityId) {
    use diesel_models::run::RunQueryDsl;
    let mut conn = env.conn().await;
    diesel::sql_query("DELETE FROM invoicing_entity_email_settings WHERE invoicing_entity_id = $1")
        .bind::<diesel::sql_types::Uuid, _>(entity.as_uuid())
        .execute(&mut conn)
        .await
        .expect("delete settings row");
}

pub async fn stored_disabled_kinds(
    env: &TestEnv,
    entity: InvoicingEntityId,
) -> Option<Vec<String>> {
    use diesel_models::invoicing_entity_email_settings::InvoicingEntityEmailSettingsRow;
    let mut conn = env.conn().await;
    InvoicingEntityEmailSettingsRow::find_by_entity_id(&mut conn, TENANT_ID, entity)
        .await
        .expect("find settings row")
        .map(|r| r.disabled_kinds.into_iter().flatten().collect())
}

pub async fn create_entity(env: &TestEnv, name: &str) -> InvoicingEntityId {
    env.store()
        .create_invoicing_entity(
            InvoicingEntityNew {
                legal_name: Some(name.to_string()),
                ..Default::default()
            },
            TENANT_ID,
            ORGANIZATION_ID,
        )
        .await
        .expect("create invoicing entity")
        .id
}

pub fn kind_enabled(settings: &api::EmailSettings, kind: api::EmailKind) -> bool {
    settings
        .kinds
        .iter()
        .find(|k| k.kind == kind as i32)
        .map(|k| k.enabled)
        .unwrap_or_else(|| panic!("{kind:?} missing from settings"))
}
