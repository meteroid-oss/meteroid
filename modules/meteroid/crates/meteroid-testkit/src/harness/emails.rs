//! Email worker helpers.

use std::sync::Arc;

use common_domain::ids::InvoicingEntityId;
use meteroid::workers::pgmq::processors::run_once_send_email;
use meteroid_domain::customer_emails::{EmailKind, EmailSettings};
use meteroid_mailer::model::Email;
use meteroid_store::repositories::CustomerEmailsInterface;
use meteroid_store::repositories::customer_emails::settings_row_new;

use super::TestEnv;
use crate::data::ids::TENANT_ID;

impl TestEnv {
    /// Stores the entity's email settings as `edit` leaves them, as the email customization
    /// module would.
    pub async fn edit_email_settings(
        &self,
        entity: InvoicingEntityId,
        edit: impl FnOnce(&mut EmailSettings),
    ) {
        let mut conn = self.conn().await;
        let mut settings = self
            .store()
            .get_email_settings_tx(&mut conn, TENANT_ID, entity)
            .await
            .expect("email settings");
        edit(&mut settings);
        settings_row_new(TENANT_ID, &settings)
            .upsert_settings(&mut conn, common_clock::now().naive_utc())
            .await
            .expect("store email settings");
    }

    pub async fn set_email_kind(&self, entity: InvoicingEntityId, kind: EmailKind, enabled: bool) {
        super::customer_emails::set_email_kind(self.store(), TENANT_ID, entity, kind, enabled)
            .await;
    }

    /// Run the email worker until the queue is empty and return everything it sent.
    /// A worker error fails the test instead of reading as "nothing was sent".
    #[allow(dead_code)]
    pub async fn drain_email_queue(&self) -> Vec<Email> {
        let config = &self.setup.config;
        loop {
            let read = run_once_send_email(
                Arc::new(self.store().clone()),
                Arc::new(self.services().clone()),
                self.mailer.clone(),
                self.setup.object_store.clone(),
                config.public_url.clone(),
                config.rest_api_external_url.clone(),
                self.setup.quote_documents.clone(),
            )
            .await
            .expect("email worker failed");
            if read == 0 {
                break;
            }
        }
        self.mailer.take()
    }
}
