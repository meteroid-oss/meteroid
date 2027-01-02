//! Billing pipeline test helpers.

use std::sync::Arc;

use bytes::Bytes;
use common_domain::timezone::Timezone;
use diesel_models::run::RunQueryDsl;
use meteroid::services::storage::ObjectKind;
use meteroid::workers::pgmq::processors::{
    run_once_invoice_orchestration, run_once_payment_request,
};
use meteroid_domain::PaginationRequest;
use meteroid_domain::enums::InvoiceStatusEnum;
use meteroid_store::repositories::InvoiceInterface;

use crate::data::ids::TENANT_ID;

use super::TestEnv;

/// The smallest PDF that parsers accept, so email attachments carry real bytes.
const PLACEHOLDER_PDF: &[u8] = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[]/Count 0>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";

impl TestEnv {
    /// Run the full billing pipeline. Producers fan events out to consumer queues via
    /// topic routing at publish time, so this just drives the consumers:
    /// 1. Invoice orchestration (handles InvoiceFinalized, requests PDF)
    /// 2. Simulate PDF generation for finalized invoices
    /// 3. Invoice orchestration again (handles PDF generated, may send PaymentRequest)
    /// 4. Payment request processing (charges invoices)
    /// 5. Invoice orchestration again (PaymentTransactionSettled → InvoicePaid → transitions)
    pub async fn run_outbox_and_orchestration(&self) {
        let store = Arc::new(self.store().clone());
        let services = Arc::new(self.services().clone());

        // Initial orchestration (InvoiceFinalized → request PDF)
        run_once_invoice_orchestration(store.clone(), services.clone()).await;

        // Simulate PDF generation for finalized invoices without PDFs
        self.simulate_pdf_generation().await;

        // Process the PDF generated events
        run_once_invoice_orchestration(store.clone(), services.clone()).await;

        // Process payment requests
        run_once_payment_request(store.clone(), services.clone()).await;

        // Process PaymentTransactionSettled events (marks invoice paid, emits InvoicePaid)
        run_once_invoice_orchestration(store.clone(), services.clone()).await;

        // Process InvoicePaid events (triggers TrialExpired → Active transition)
        run_once_invoice_orchestration(store, services).await;
    }

    /// Simulate PDF generation for all finalized invoices that don't have a PDF yet.
    /// Stores a placeholder blob so the email worker can attach it, then calls
    /// save_invoice_documents which creates the invoice_pdf_generated outbox event.
    async fn simulate_pdf_generation(&self) {
        let invoices = self
            .store()
            .list_invoices(
                TENANT_ID,
                None,
                None,
                Some(InvoiceStatusEnum::Finalized),
                None,
                None,
                false,
                None,
                vec![],
                Some("created_at.asc".to_string()),
                PaginationRequest {
                    page: 0,
                    per_page: None,
                    exact_total: false,
                },
            )
            .await
            .expect("Failed to list invoices");

        for invoice in invoices.items {
            // Skip invoices that already have a PDF
            if invoice.invoice.pdf_document_id.is_some() {
                continue;
            }

            let pdf = self
                .setup
                .object_store
                .store(
                    ObjectKind::InvoicePdf,
                    invoice.invoice.tenant_id,
                    Bytes::from_static(PLACEHOLDER_PDF),
                )
                .await
                .expect("Failed to store placeholder PDF");
            self.store()
                .save_invoice_documents(
                    invoice.invoice.id,
                    invoice.invoice.tenant_id,
                    invoice.invoice.customer_id,
                    pdf,
                    None,
                    None,
                )
                .await
                .expect("Failed to save invoice documents");
        }
    }

    /// Process all pending cycle transitions and due events.
    /// Moves the present to `at` (see `common_clock`); time keeps passing from there.
    pub fn set_now(&self, at: chrono::DateTime<chrono::Utc>) {
        common_clock::test::set(at);
    }

    /// The present as billing reads it (see `common_clock`).
    pub fn now(&self) -> chrono::DateTime<chrono::Utc> {
        common_clock::now()
    }

    /// Moves the present forward by `by`.
    pub fn advance(&self, by: chrono::Duration) {
        common_clock::test::advance(by);
    }

    /// Lives through every day until `until`, as the workers would: the clock is moved to 1:00 of
    /// each day in every zone the tenant's subscriptions bill in, in time order, and
    /// due cycles, scheduled events and their outbox work run until nothing is left.
    pub async fn run_until(&self, until: chrono::NaiveDate) {
        let now = common_clock::now();
        let mut steps: Vec<chrono::DateTime<chrono::Utc>> = Vec::new();
        for timezone in self.subscriptions_timezones().await {
            let mut day = timezone.day_of(now);
            while day < until {
                day = day.succ_opt().expect("a next day");
                steps.push(timezone.start_of(day) + chrono::Duration::hours(1));
            }
        }
        steps.sort();
        steps.dedup();
        for at in steps {
            self.set_now(at);
            let mut settled = false;
            for _ in 0..50 {
                let customers = self.run_billing_controller().await;
                self.run_outbox_and_orchestration().await;
                if customers == 0 {
                    settled = true;
                    break;
                }
            }
            assert!(
                settled,
                "billing at {at} never settled: a customer was still due after 50 passes"
            );
        }
    }

    /// Every zone the tenant's subscriptions bill on, earlier ones included, UTC alone while
    /// there is none: their midnights start every customer day.
    async fn subscriptions_timezones(&self) -> Vec<Timezone> {
        #[derive(diesel::QueryableByName)]
        struct Zone {
            #[diesel(sql_type = diesel::sql_types::Text)]
            timezone: Timezone,
        }
        let mut conn = self.store().get_conn().await.expect("db connection");
        let timezones: Vec<Timezone> = diesel::sql_query(
            "WITH billed AS (SELECT c.timezone, c.timezone_history FROM customer c \
             WHERE EXISTS (SELECT 1 FROM subscription s WHERE s.customer_id = c.id \
             AND s.tenant_id = $1)) \
             SELECT timezone FROM billed \
             UNION SELECT earlier->>'timezone' FROM billed, \
             jsonb_array_elements(timezone_history) AS earlier",
        )
        .bind::<diesel::sql_types::Uuid, _>(TENANT_ID)
        .load::<Zone>(&mut conn)
        .await
        .expect("subscriptions' timezones")
        .into_iter()
        .map(|zone| zone.timezone)
        .collect();
        if timezones.is_empty() {
            vec![Timezone::UTC]
        } else {
            timezones
        }
    }

    /// Runs every customer whose billing is due, as the billing controller does, until none is.
    pub async fn process_cycles(&self) {
        self.run_billing_controller().await;
    }

    /// One pass of the billing controller over every due customer, each wake recomputed first as
    /// the daily sweep does (tests move the clock and edit rows directly): each due item is taken
    /// once, a subscription advancing one boundary. Returns how many customers ran.
    pub async fn run_billing_controller(&self) -> usize {
        self.services()
            .sweep_billing_controller()
            .await
            .expect("Failed to sweep the billing controller");
        self.services()
            .run_billing_controller_one_step(10_000)
            .await
            .expect("Failed to run the billing controller")
            .customers
    }

    /// Only the invoices' deadlines due (a draft finalized after its grace, a payment attempt).
    #[allow(dead_code)]
    pub async fn process_due_events(&self) {
        self.services()
            .run_invoice_deadlines()
            .await
            .expect("Failed to take the invoice deadlines");
    }

    /// Only the subscriptions' steps (their transitions and documents), the invoices' deadlines
    /// left: a test sees a fresh draft before its grace finalizes it.
    #[allow(dead_code)]
    pub async fn process_cycle_transitions(&self) {
        self.services()
            .run_subscription_steps()
            .await
            .expect("Failed to step the subscriptions");
    }
}
