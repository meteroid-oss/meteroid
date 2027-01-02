//! One render entry for every customer email: the worker, `PreviewEmail`, `SendTestEmail` and
//! `ResendEmail` all build an [`EmailRenderInput`] here and hand it to `meteroid_mailer::render`.

use crate::Store;
use crate::repositories::InvoiceInterface;
use crate::repositories::credit_notes::CreditNoteInterface;
use crate::repositories::customer_emails::CustomerEmailsInterface;
use crate::repositories::customers::CustomersInterfaceAuto;
use crate::repositories::entity_activity::SentEmailAttachmentKind;
use crate::repositories::invoicing_entities::InvoicingEntityInterfaceAuto;
use crate::repositories::payment_transactions::PaymentTransactionInterface;
use crate::services::customer_locale::{customer_default_locale, customer_locale_for};
use crate::services::payment_reminders::sweep::reminder_send_guard;
use crate::services::{Services, ServicesEdge};
use chrono::{Datelike, NaiveDate, NaiveDateTime};
use common_domain::ids::{
    BaseId, CustomerId, InvoiceId, PaymentReminderSequenceId, StoredDocumentId, SubscriptionId,
    TenantId,
};
use common_domain::l10n::long_date;
use common_domain::timezone::Timezone;
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::payment_reminders::{InvoicePaymentReminderRow, PaymentReminderStepRow};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::credit_units::Denomination;
use meteroid_domain::customer_emails::{AudienceSubject, EmailContext, EmailKind, EmailSettings};
use meteroid_domain::customer_emails::{PreviousPaymentMethod, TrialEndedOutcome};
use meteroid_domain::entity_activity::EntityType;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::enums::TenantEnvironmentEnum;
use meteroid_domain::enums::{InvoicePaymentStatus, InvoiceStatusEnum};
use meteroid_domain::errors::StoreError;
use meteroid_domain::payment_reminders::{EmailCopy, EmailCopyByLocale};
use meteroid_domain::portal_policy::{AccountAction, PortalAccount};
use meteroid_domain::{CreditNote, Customer, Invoice, InvoicingEntity};
use meteroid_mailer::copy::{self, Vars};
use meteroid_mailer::l10n::email_l10n;
use meteroid_mailer::render::{
    BillingInterval, Body, BrandCtx, Cta, EmailCreditUnit, EntityFooterCtx, FooterCtx,
    InvoiceSummary, LayoutCtx, PreviousMethod, Subject, TrialEndedOutcome as EmailTrialOutcome,
    WalletActions, format_currency,
};
use meteroid_mailer::service::SenderCtx;
use uuid::Uuid;

mod feature_requests;
pub(crate) mod trials;

pub type PayLink<'a> = &'a (dyn Fn(InvoiceId) -> StoreResult<String> + Send + Sync);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRef {
    pub document_id: StoredDocumentId,
    pub filename: String,
    pub kind: SentEmailAttachmentKind,
}

/// The activity row a send (or a skip) is recorded against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailTarget {
    pub entity_type: EntityType,
    pub entity_id: Uuid,
    pub agg_customer_id: Option<CustomerId>,
    pub agg_subscription_id: Option<SubscriptionId>,
}

#[derive(Debug, Clone)]
pub struct EmailRenderInput {
    pub entity: InvoicingEntity,
    pub settings: EmailSettings,
    pub lang: &'static str,
    pub layout: LayoutCtx,
    pub recipients: Vec<String>,
    pub subject: Subject,
    pub body: Body,
    pub attachments: Vec<AttachmentRef>,
    pub target: EmailTarget,
}

impl EmailRenderInput {
    /// From (configured sender name, else the legal name), reply-to and bcc of the entity.
    pub fn sender(&self, from_addr: &str) -> StoreResult<SenderCtx> {
        sender_ctx(&self.settings, &self.entity, from_addr)
    }
}

pub fn sender_ctx(
    settings: &EmailSettings,
    entity: &InvoicingEntity,
    from_addr: &str,
) -> StoreResult<SenderCtx> {
    let display = settings
        .sender_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&entity.legal_name);
    let from = SenderCtx::from_mailbox(display, from_addr).map_err(|e| {
        Report::new(StoreError::InvalidArgument(format!(
            "invalid sender address: {}",
            e.current_context()
        )))
    })?;
    Ok(SenderCtx {
        from,
        reply_to: settings.reply_to.clone(),
        bcc: settings.bcc.clone(),
    })
}

/// Recorded as `entity.email_skipped` / `payment_reminder.skipped` `{reason}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::Display, serde::Serialize)]
#[strum(serialize_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// The workspace's delivery mode is `Off`.
    EmailsOff,
    /// `Test` mode left none of the recipients.
    TestMode,
    KindDisabled,
    NoRecipients,
    NotPayable,
    Stopped,
    Paused,
    OptedOut,
    StepRemoved,
    Superseded,
    PaymentPending,
    DeliveryUnknown,
    PdfMissing,
    SendFailed,
    AudienceExcluded,
    /// The subscription no longer calls for it (a trial the operator decides, or that no longer
    /// converts into automatic charges).
    NotApplicable,
    NoPaymentMethod,
}

/// Where a send comes from: an operator's explicit resend is not filtered by "Send to" rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOrigin {
    Automatic,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Build {
    Send(SendOrigin),
    /// The send-time gates of a send, deciding whether it would go out: no link is minted.
    Check(SendOrigin),
    Preview,
}

impl Build {
    fn applies_audience(self) -> bool {
        matches!(
            self,
            Self::Send(SendOrigin::Automatic) | Self::Check(SendOrigin::Automatic)
        )
    }
}

/// Why a message is put back with a delay instead of being sent or dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferReason {
    PaymentPending,
    PdfMissing,
}

impl DeferReason {
    pub fn delay_seconds(self) -> i32 {
        match self {
            Self::PaymentPending => 3600,
            Self::PdfMissing => 600,
        }
    }

    pub fn max_attempts(self) -> u32 {
        match self {
            Self::PaymentPending => 48,
            Self::PdfMissing => 3,
        }
    }

    pub fn exhausted_reason(self) -> SkipReason {
        match self {
            Self::PaymentPending => SkipReason::PaymentPending,
            Self::PdfMissing => SkipReason::PdfMissing,
        }
    }
}

pub enum BuildOutcome {
    Render(Box<EmailRenderInput>),
    Skip(SkipReason, EmailTarget),
    Defer(DeferReason, EmailTarget),
}

/// How an email names a subscription's billing period.
fn email_interval(period: BillingPeriodEnum) -> BillingInterval {
    match period {
        BillingPeriodEnum::Monthly => BillingInterval::Month,
        BillingPeriodEnum::Quarterly => BillingInterval::Quarter,
        BillingPeriodEnum::Semiannual => BillingInterval::HalfYear,
        BillingPeriodEnum::Annual => BillingInterval::Year,
    }
}

/// How a trial-ended email words what happened at the trial's end.
fn email_trial_outcome(outcome: TrialEndedOutcome) -> EmailTrialOutcome {
    match outcome {
        TrialEndedOutcome::Cancelled => EmailTrialOutcome::Cancelled,
        TrialEndedOutcome::Switched => EmailTrialOutcome::Switched,
        TrialEndedOutcome::AwaitingPayment => EmailTrialOutcome::AwaitingPayment,
    }
}

/// How a payment-method request names the way the customer paid before.
fn email_previous_method(method: PreviousPaymentMethod) -> PreviousMethod {
    match method {
        PreviousPaymentMethod::Card => PreviousMethod::Card,
        PreviousPaymentMethod::PayPal => PreviousMethod::PayPal,
        PreviousPaymentMethod::Invoice => PreviousMethod::Invoice,
    }
}

fn is_payable(invoice: &Invoice) -> bool {
    invoice.status == InvoiceStatusEnum::Finalized
        && invoice.amount_due > 0
        && matches!(
            invoice.payment_status,
            InvoicePaymentStatus::Unpaid
                | InvoicePaymentStatus::PartiallyPaid
                | InvoicePaymentStatus::Errored
        )
}

/// Where a customer's billing emails go: the invoicing emails, else the customer's own email.
fn recipients(customer: &Customer) -> Vec<String> {
    email_recipients(
        &customer.invoicing_emails,
        customer.billing_email.as_deref(),
    )
}

/// The most addresses one billing email goes to.
const MAX_RECIPIENTS: usize = 10;

fn email_recipients(invoicing_emails: &[String], billing_email: Option<&str>) -> Vec<String> {
    let mut recipients: Vec<String> = Vec::new();
    for email in invoicing_emails.iter().map(|e| e.trim()) {
        if recipients.len() == MAX_RECIPIENTS {
            break;
        }
        if !email.is_empty() && !recipients.iter().any(|r| r.eq_ignore_ascii_case(email)) {
            recipients.push(email.to_string());
        }
    }
    if recipients.is_empty()
        && let Some(email) = billing_email.map(str::trim).filter(|e| !e.is_empty())
    {
        recipients.push(email.to_string());
    }
    recipients
}

/// A sample notice reads as the tenant's portal account choices make it read.
fn sample_wallet_actions(account: &PortalAccount) -> WalletActions {
    WalletActions {
        can_top_up: account.allows(AccountAction::TopUp),
        can_manage_auto_top_up: account.allows(AccountAction::AutoTopUp),
    }
}

fn sanitize(name: &str) -> String {
    name.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub fn invoice_pdf_filename(entity: &InvoicingEntity, invoice_number: &str) -> String {
    format!(
        "invoice_{}-{}.pdf",
        sanitize(&entity.legal_name),
        invoice_number
    )
}

fn address_lines(entity: &InvoicingEntity) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in [&entity.address_line1, &entity.address_line2] {
        if let Some(l) = line.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            lines.push(l.to_string());
        }
    }
    let city_line: Vec<&str> = [
        entity.zip_code.as_deref(),
        entity.city.as_deref(),
        entity.state.as_deref(),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .collect();
    if !city_line.is_empty() {
        lines.push(city_line.join(" "));
    }
    lines.push(entity.country.code.clone());
    lines
}

/// Step copy and the language the WHOLE reminder renders in: `requested` when the copy has it,
/// else the entity's customer default, else the stored fallback entry (en-US, then the first one).
fn reminder_copy(
    content: &EmailCopyByLocale,
    requested: &'static str,
    default: &'static str,
) -> Option<(&'static str, EmailCopy)> {
    content
        .resolve(requested, default)
        .map(|(locale, copy)| (common_domain::lang::template_lang(locale), copy.clone()))
}

fn override_or(locale_override: Option<&str>, resolved: &'static str) -> &'static str {
    locale_override
        .filter(|l| common_domain::lang::is_supported(l))
        .map(common_domain::lang::template_lang)
        .unwrap_or(resolved)
}

/// Mails, documents and portal pages of a non-production workspace are marked as test, whatever
/// its email delivery mode: a production workspace in `Test` still takes real payments. Read
/// uncached: the tenant cache is per process, and a promotion must not leave a test mark on a
/// real invoice rendered by another one.
pub async fn tenant_test_mode(store: &Store, tenant_id: TenantId) -> StoreResult<bool> {
    let mut conn = store.get_conn().await?;
    let tenant = diesel_models::tenants::TenantRow::find_by_id(&mut conn, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    Ok(
        TenantEnvironmentEnum::from(tenant.environment) != TenantEnvironmentEnum::Production
            && !tenant.documents_as_production,
    )
}

/// The test mark of a rendered document: a finalized invoice (and a credit note, through its
/// invoice) keeps the environment it was finalized in; drafts and previews follow the tenant.
pub async fn document_test_mode(
    store: &Store,
    tenant_id: TenantId,
    invoice_id: Option<InvoiceId>,
) -> StoreResult<bool> {
    let mut conn = store.get_conn().await?;
    diesel_models::tenants::TenantRow::document_test_mode(&mut conn, tenant_id, invoice_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)
}

pub fn layout_for_entity(
    entity: &InvoicingEntity,
    lang: &'static str,
    rest_api_url: &str,
    hide_attribution: bool,
    test_mode: bool,
) -> LayoutCtx {
    LayoutCtx {
        lang,
        brand: BrandCtx {
            company_name: entity.legal_name.clone(),
            logo_url: entity.logo_attachment_id.map(|id| {
                format!(
                    "{}/files/v1/logo/{}",
                    rest_api_url.trim_end_matches('/'),
                    id.as_base62()
                )
            }),
            brand_color: entity.brand_color.clone(),
            brand_color_light: entity.brand_color_light.clone(),
        },
        footer: FooterCtx::Entity(EntityFooterCtx {
            legal_name: entity.legal_name.clone(),
            address_lines: address_lines(entity),
            vat_number: entity.vat_number.clone(),
            legal_number: entity.legal_number.clone(),
            powered_by: !hide_attribution,
        }),
        test_mode,
    }
}

fn invoice_summary(invoice: &Invoice, amount_minor: i64, label: Option<String>) -> InvoiceSummary {
    InvoiceSummary {
        number: invoice.invoice_number.clone(),
        invoice_date: invoice.invoice_date,
        due_date: invoice.due_date(),
        amount_minor,
        currency: invoice.currency.clone(),
        label,
    }
}

/// Earliest line start to latest line end, as the invoice PDF shows them.
fn service_period(invoice: &Invoice) -> Option<(NaiveDate, NaiveDate)> {
    meteroid_domain::invoice_lines::billed_period(&invoice.line_items)
}

/// Context line under the heading; none for an invoice without a plan.
fn invoice_ready_label(
    lang: &str,
    plan_name: Option<&str>,
    period: Option<(NaiveDate, NaiveDate)>,
) -> Option<String> {
    let l10n = email_l10n(lang);
    let plan = plan_name?;
    Some(match period {
        Some((start, end)) => l10n
            .invoice_ready_plan_period(plan, long_date(lang, &start), long_date(lang, &end))
            .to_string(),
        None => l10n.invoice_ready_plan(plan).to_string(),
    })
}

fn invoice_paid_label(
    lang: &str,
    plan_name: Option<&str>,
    period: Option<(NaiveDate, NaiveDate)>,
) -> Option<String> {
    let l10n = email_l10n(lang);
    let plan = plan_name?;
    Some(match period {
        Some((start, end)) => l10n
            .invoice_paid_plan_period(plan, long_date(lang, &start), long_date(lang, &end))
            .to_string(),
        None => l10n.invoice_paid_plan(plan).to_string(),
    })
}

/// `{{var}}` values formatted for `lang`; `days_overdue` counts local days past the due date.
pub fn reminder_vars(
    lang: &str,
    customer_name: &str,
    company_name: &str,
    number: &str,
    invoice_date: NaiveDate,
    due_date: NaiveDate,
    amount_minor: i64,
    currency: &str,
    today: NaiveDate,
    plan_name: Option<&str>,
) -> Vars {
    let days_overdue = (today - due_date).num_days().max(0);
    Vars::new()
        .with("customer_name", customer_name)
        .with("company_name", company_name)
        .with("invoice_number", number)
        .with("invoice_date", long_date(lang, &invoice_date))
        .with("due_date", long_date(lang, &due_date))
        .with("amount_due", format_currency(amount_minor, currency, lang))
        .with("currency", currency)
        .with("days_overdue", days_overdue.to_string())
        .with("plan_name", plan_name.unwrap_or(""))
}

/// Custom subject + body from operator copy, with the summary box, Pay button and hedge line.
fn custom_body(
    lang: &str,
    copy: &EmailCopy,
    vars: &Vars,
    summary: Option<InvoiceSummary>,
    cta: Option<Cta>,
) -> (Subject, Body) {
    let l10n = email_l10n(lang);
    (
        Subject::Custom(copy::substitute(&copy.subject, vars)),
        Body::Custom {
            html_fragment: copy::to_html(&copy.body, vars),
            summary,
            cta,
            hedge: Some(l10n.already_paid_disregard().to_string()),
        },
    )
}

/// Which of the seeded default reminder texts a preview without draft shows for `offset_days`.
fn default_reminder_copy(lang: &str, offset_days: i32) -> EmailCopy {
    let l10n = email_l10n(lang);
    let (subject, body) = match offset_days {
        d if d < 0 => (
            l10n.reminder_default_before_subject(),
            l10n.reminder_default_before_body(),
        ),
        0 => (
            l10n.reminder_default_due_subject(),
            l10n.reminder_default_due_body(),
        ),
        d if d < 14 => (
            l10n.reminder_default_overdue_subject(),
            l10n.reminder_default_overdue_body(),
        ),
        _ => (
            l10n.reminder_default_final_subject(),
            l10n.reminder_default_final_body(),
        ),
    };
    EmailCopy {
        subject: subject.to_string(),
        body: body.to_string(),
    }
}

struct InvoiceEmail {
    invoice: Invoice,
    customer: Customer,
    entity: InvoicingEntity,
    settings: EmailSettings,
}

impl Services {
    fn rest_api_url(&self) -> &str {
        &self.store.settings.rest_api_external_url
    }

    async fn load_invoice_email(
        &self,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
    ) -> StoreResult<InvoiceEmail> {
        let invoice = self.store.get_invoice_by_id(tenant_id, invoice_id).await?;
        let customer = self
            .store
            .find_customer_by_id(invoice.customer_id, tenant_id)
            .await?;
        let entity = self
            .store
            .get_invoicing_entity(tenant_id, Some(invoice.invoicing_entity_id))
            .await?;
        let settings = self.store.get_email_settings(tenant_id, entity.id).await?;
        Ok(InvoiceEmail {
            invoice,
            customer,
            entity,
            settings,
        })
    }

    /// The activity target of a context without rendering anything.
    pub async fn email_target(
        &self,
        tenant_id: TenantId,
        context: &EmailContext,
    ) -> StoreResult<EmailTarget> {
        match context {
            EmailContext::CreditNote { credit_note_id } => {
                let cn = self
                    .store
                    .get_credit_note_by_id(tenant_id, *credit_note_id)
                    .await?;
                Ok(credit_note_target(&cn))
            }
            EmailContext::WalletBalanceLow { customer_id, .. }
            | EmailContext::AutoTopUpFailed { customer_id, .. }
            | EmailContext::SpendLimitAlert { customer_id, .. }
            | EmailContext::SubscriptionCancelled { customer_id, .. }
            | EmailContext::PaymentMethodExpiring { customer_id, .. }
            | EmailContext::PaymentMethodRequested { customer_id, .. }
            | EmailContext::RenewalReminder { customer_id, .. }
            | EmailContext::TrialEnding { customer_id, .. }
            | EmailContext::TrialStarted { customer_id, .. }
            | EmailContext::TrialEnded { customer_id, .. }
            | EmailContext::PriceChangeNotice { customer_id, .. }
            | EmailContext::FeatureRequestResolved { customer_id, .. } => {
                Ok(customer_target(*customer_id))
            }
            other => {
                let invoice_id = other.invoice_id().ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(
                        "email context has no invoice".to_string(),
                    ))
                })?;
                let invoice = self.store.get_invoice_by_id(tenant_id, invoice_id).await?;
                Ok(invoice_target(&invoice))
            }
        }
    }

    /// Loads live state, resolves the language ([`customer_locale_for`]), builds the layout from the
    /// entity and picks the body for `kind`, applying every send-time gate. Never sends.
    #[allow(clippy::too_many_arguments)]
    pub async fn build_customer_email(
        &self,
        tenant_id: TenantId,
        kind: EmailKind,
        context: &EmailContext,
        locale_override: Option<&str>,
        draft: Option<&EmailCopy>,
        pay_link: PayLink<'_>,
        hide_attribution: bool,
        origin: SendOrigin,
    ) -> StoreResult<BuildOutcome> {
        self.build_customer_email_for(
            tenant_id,
            kind,
            context,
            locale_override,
            draft,
            pay_link,
            hide_attribution,
            Build::Send(origin),
        )
        .await
    }

    /// Whether the email would go out now, its send-time gates applied, minting no link.
    pub(in crate::services) async fn check_customer_email(
        &self,
        tenant_id: TenantId,
        kind: EmailKind,
        context: &EmailContext,
        pay_link: PayLink<'_>,
        origin: SendOrigin,
    ) -> StoreResult<BuildOutcome> {
        self.build_customer_email_for(
            tenant_id,
            kind,
            context,
            None,
            None,
            pay_link,
            false,
            Build::Check(origin),
        )
        .await
    }

    /// The same render without the send-time gates (kind toggle, recipients, reminder state,
    /// pending payment, missing PDF): what an operator sees in a preview.
    pub async fn preview_customer_email(
        &self,
        tenant_id: TenantId,
        kind: EmailKind,
        context: &EmailContext,
        locale_override: Option<&str>,
        draft: Option<&EmailCopy>,
        pay_link: PayLink<'_>,
        hide_attribution: bool,
    ) -> StoreResult<BuildOutcome> {
        self.build_customer_email_for(
            tenant_id,
            kind,
            context,
            locale_override,
            draft,
            pay_link,
            hide_attribution,
            Build::Preview,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_customer_email_for(
        &self,
        tenant_id: TenantId,
        kind: EmailKind,
        context: &EmailContext,
        locale_override: Option<&str>,
        draft: Option<&EmailCopy>,
        pay_link: PayLink<'_>,
        hide_attribution: bool,
        build: Build,
    ) -> StoreResult<BuildOutcome> {
        let preview = build == Build::Preview;
        if let EmailContext::CreditNote { credit_note_id } = context {
            return self
                .build_credit_note_email(
                    tenant_id,
                    *credit_note_id,
                    locale_override,
                    hide_attribution,
                    build,
                )
                .await;
        }
        if let Some(customer_id) = context.notice_customer_id() {
            return self
                .build_wallet_email(
                    tenant_id,
                    kind,
                    customer_id,
                    context,
                    locale_override,
                    hide_attribution,
                    build,
                )
                .await;
        }
        let invoice_id = context.invoice_id().ok_or_else(|| {
            Report::new(StoreError::InvalidArgument(
                "email context has no invoice".to_string(),
            ))
        })?;
        let loaded = self.load_invoice_email(tenant_id, invoice_id).await?;
        let InvoiceEmail {
            invoice,
            customer,
            entity,
            settings,
        } = &loaded;
        let target = invoice_target(invoice);

        if let (
            false,
            EmailContext::PaymentReminder {
                sequence_id,
                generation,
                manual,
                ..
            },
        ) = (preview, context)
        {
            if let Some(reason) = reminder_send_guard(
                &self.store,
                tenant_id,
                invoice,
                customer,
                *sequence_id,
                *generation,
                *manual,
            )
            .await?
            {
                return Ok(BuildOutcome::Skip(reason, target));
            }
            if invoice.payment_status == InvoicePaymentStatus::Processing
                || self
                    .store
                    .invoice_has_live_payment(tenant_id, invoice.id)
                    .await?
            {
                return Ok(BuildOutcome::Defer(DeferReason::PaymentPending, target));
            }
        }
        let recipients = recipients(customer);
        if !preview {
            // An invoice voided, paid or in payment since it was queued is not asked for.
            if matches!(
                kind,
                EmailKind::InvoiceReady
                    | EmailKind::PaymentReminder
                    | EmailKind::PaymentFailed
                    | EmailKind::AuthenticationRequired
            ) && !is_payable(invoice)
            {
                return Ok(BuildOutcome::Skip(SkipReason::NotPayable, target));
            }
            if !settings.is_enabled(kind) {
                return Ok(BuildOutcome::Skip(SkipReason::KindDisabled, target));
            }
            if build.applies_audience()
                && self
                    .store
                    .hooks
                    .email_audiences
                    .suppresses(
                        &self.store,
                        tenant_id,
                        entity.id,
                        kind,
                        AudienceSubject::Invoice(invoice.id),
                    )
                    .await?
            {
                return Ok(BuildOutcome::Skip(SkipReason::AudienceExcluded, target));
            }
            if recipients.is_empty() {
                return Ok(BuildOutcome::Skip(SkipReason::NoRecipients, target));
            }
        }

        // Reminders may still fall back to the entity default when the step copy lacks `lang`.
        let lang = override_or(
            locale_override,
            customer_locale_for(entity, &customer.preferred_locales),
        );
        let pdf = |kind: SentEmailAttachmentKind| -> Option<AttachmentRef> {
            invoice.pdf_document_id.map(|document_id| AttachmentRef {
                document_id,
                filename: invoice_pdf_filename(entity, &invoice.invoice_number),
                kind,
            })
        };
        // A kind that always attaches the PDF waits for it; a preview simply renders without.
        let required_pdf =
            |kind: SentEmailAttachmentKind| -> Result<Vec<AttachmentRef>, BuildOutcome> {
                match pdf(kind) {
                    Some(pdf) => Ok(vec![pdf]),
                    None if preview => Ok(vec![]),
                    None => Err(BuildOutcome::Defer(DeferReason::PdfMissing, target.clone())),
                }
            };

        let (lang, subject, body, attachments) = match (kind, context) {
            (EmailKind::InvoiceReady, EmailContext::Invoice { .. })
                if invoice.payment_status == InvoicePaymentStatus::Carried =>
            {
                let attachments = match required_pdf(SentEmailAttachmentKind::InvoicePdf) {
                    Ok(a) => a,
                    Err(outcome) => return Ok(outcome),
                };
                let links = self.store.list_carry_links(tenant_id, invoice.id).await?;
                let carried = meteroid_domain::CarrySummary::of(invoice, &links).carried_forward;
                (
                    lang,
                    Subject::Fixed,
                    Body::InvoiceCarried {
                        summary: invoice_summary(
                            invoice,
                            carried,
                            invoice_ready_label(
                                lang,
                                invoice.plan_name.as_deref(),
                                service_period(invoice),
                            ),
                        ),
                        cta: Cta::new(pay_link(invoice.id)?),
                    },
                    attachments,
                )
            }
            (EmailKind::InvoiceReady, EmailContext::Invoice { .. }) => {
                let attachments = match required_pdf(SentEmailAttachmentKind::InvoicePdf) {
                    Ok(a) => a,
                    Err(outcome) => return Ok(outcome),
                };
                (
                    lang,
                    Subject::Fixed,
                    Body::InvoiceReady {
                        summary: invoice_summary(
                            invoice,
                            invoice.amount_due,
                            invoice_ready_label(
                                lang,
                                invoice.plan_name.as_deref(),
                                service_period(invoice),
                            ),
                        ),
                        cta: Cta::new(pay_link(invoice.id)?),
                    },
                    attachments,
                )
            }
            (EmailKind::InvoicePaid, EmailContext::Invoice { .. }) => {
                let mut attachments = match required_pdf(SentEmailAttachmentKind::InvoicePdf) {
                    Ok(a) => a,
                    Err(outcome) => return Ok(outcome),
                };
                let receipt = self
                    .store
                    .last_settled_payment_tx_by_invoice_id(tenant_id, invoice.id)
                    .await?;
                let amount_paid = receipt.as_ref().map_or(invoice.collected(), |r| r.amount);
                if let Some(receipt_pdf_id) = receipt.and_then(|r| r.receipt_pdf_id) {
                    attachments.push(AttachmentRef {
                        document_id: receipt_pdf_id,
                        filename: format!(
                            "receipt_{}-{}.pdf",
                            sanitize(&entity.legal_name),
                            receipt_pdf_id.as_base62()
                        ),
                        kind: SentEmailAttachmentKind::ReceiptPdf,
                    });
                }
                (
                    lang,
                    Subject::Fixed,
                    Body::InvoicePaid {
                        summary: invoice_summary(
                            invoice,
                            amount_paid,
                            invoice_paid_label(
                                lang,
                                invoice.plan_name.as_deref(),
                                service_period(invoice),
                            ),
                        ),
                    },
                    attachments,
                )
            }
            // The transaction's `error_type` is provider free text (English, internal
            // detail): never shown to customers, and no normalized decline kind is stored.
            (EmailKind::PaymentFailed, EmailContext::PaymentFailed { .. }) => (
                lang,
                Subject::Fixed,
                Body::PaymentFailed {
                    summary: invoice_summary(invoice, invoice.amount_due, None),
                    cta: Cta::new(pay_link(invoice.id)?),
                },
                pdf(SentEmailAttachmentKind::InvoicePdf)
                    .into_iter()
                    .collect(),
            ),
            (EmailKind::AuthenticationRequired, EmailContext::AuthenticationRequired { .. }) => (
                lang,
                Subject::Fixed,
                Body::AuthenticationRequired {
                    summary: invoice_summary(invoice, invoice.amount_due, None),
                    cta: Cta::new(pay_link(invoice.id)?),
                },
                vec![],
            ),
            (
                EmailKind::PaymentReminder,
                EmailContext::PaymentReminder {
                    sequence_id,
                    offset_days,
                    ..
                },
            ) => {
                let attachments = match required_pdf(SentEmailAttachmentKind::InvoicePdf) {
                    Ok(a) => a,
                    Err(outcome) => return Ok(outcome),
                };
                let stored;
                let (lang, copy) = match draft {
                    Some(draft) => (lang, draft),
                    None => {
                        match self
                            .step_copy(tenant_id, *sequence_id, *offset_days, lang, entity)
                            .await?
                        {
                            Some((copy_lang, c)) => {
                                stored = c;
                                (copy_lang, &stored)
                            }
                            None => {
                                return Ok(BuildOutcome::Skip(SkipReason::StepRemoved, target));
                            }
                        }
                    }
                };
                let today = customer.timezone_history.day_of(common_clock::now());
                let summary = invoice_summary(invoice, invoice.amount_due, None);
                let vars = reminder_vars(
                    lang,
                    &customer.name,
                    &entity.legal_name,
                    &summary.number,
                    summary.invoice_date,
                    summary.due_date,
                    summary.amount_minor,
                    &summary.currency,
                    today,
                    invoice.plan_name.as_deref(),
                );
                let (subject, body) = custom_body(
                    lang,
                    copy,
                    &vars,
                    Some(summary),
                    Some(Cta::new(pay_link(invoice.id)?)),
                );
                (lang, subject, body, attachments)
            }
            (kind, context) => {
                return Err(Report::new(StoreError::InvalidArgument(format!(
                    "{kind} cannot be rendered from a {} context",
                    context_name(context)
                ))));
            }
        };
        let test_mode = tenant_test_mode(&self.store, tenant_id).await?;
        let layout = layout_for_entity(
            entity,
            lang,
            self.rest_api_url(),
            hide_attribution,
            test_mode,
        );

        Ok(BuildOutcome::Render(Box::new(EmailRenderInput {
            entity: entity.clone(),
            settings: settings.clone(),
            lang,
            layout,
            recipients,
            subject,
            body,
            attachments,
            target,
        })))
    }

    async fn build_credit_note_email(
        &self,
        tenant_id: TenantId,
        credit_note_id: common_domain::ids::CreditNoteId,
        locale_override: Option<&str>,
        hide_attribution: bool,
        build: Build,
    ) -> StoreResult<BuildOutcome> {
        let cn = self
            .store
            .get_credit_note_by_id(tenant_id, credit_note_id)
            .await?;
        let target = credit_note_target(&cn);
        let entity = self
            .store
            .get_invoicing_entity(tenant_id, Some(cn.invoicing_entity_id))
            .await?;
        let settings = self.store.get_email_settings(tenant_id, entity.id).await?;
        if !settings.is_enabled(EmailKind::CreditNoteIssued) {
            return Ok(BuildOutcome::Skip(SkipReason::KindDisabled, target));
        }
        if build.applies_audience()
            && self
                .store
                .hooks
                .email_audiences
                .suppresses(
                    &self.store,
                    tenant_id,
                    entity.id,
                    EmailKind::CreditNoteIssued,
                    AudienceSubject::Invoice(cn.invoice_id),
                )
                .await?
        {
            return Ok(BuildOutcome::Skip(SkipReason::AudienceExcluded, target));
        }
        let customer = self
            .store
            .find_customer_by_id(cn.customer_id, tenant_id)
            .await?;
        let recipients = recipients(&customer);
        if recipients.is_empty() {
            return Ok(BuildOutcome::Skip(SkipReason::NoRecipients, target));
        }
        let Some(pdf_id) = cn.pdf_document_id else {
            return Ok(BuildOutcome::Defer(DeferReason::PdfMissing, target));
        };
        let lang = override_or(
            locale_override,
            customer_locale_for(&entity, &customer.preferred_locales),
        );
        let test_mode = tenant_test_mode(&self.store, tenant_id).await?;
        let layout = layout_for_entity(
            &entity,
            lang,
            self.rest_api_url(),
            hide_attribution,
            test_mode,
        );
        Ok(BuildOutcome::Render(Box::new(EmailRenderInput {
            layout,
            lang,
            recipients,
            subject: Subject::Fixed,
            body: Body::CreditNoteIssued {
                credit_note_number: cn.credit_note_number.clone(),
                invoice_number: Some(cn.invoice_number.clone()),
                amount_minor: cn.total,
                currency: cn.currency.clone(),
                cta: None,
            },
            attachments: vec![AttachmentRef {
                document_id: pdf_id,
                filename: format!(
                    "credit_note_{}-{}.pdf",
                    sanitize(&entity.legal_name),
                    cn.credit_note_number
                ),
                kind: SentEmailAttachmentKind::CreditNotePdf,
            }],
            target,
            entity,
            settings,
        })))
    }

    /// The credit unit named by `code`, as the customer reads it; None for a currency.
    async fn email_credit_unit(
        &self,
        tenant_id: TenantId,
        code: &str,
    ) -> StoreResult<Option<EmailCreditUnit>> {
        if code.trim().len() == 3 {
            return Ok(None);
        }
        let mut conn = self.store.get_conn().await?;
        let denomination = crate::repositories::credit::denomination::resolve_denomination(
            &mut conn, tenant_id, code,
        )
        .await?;
        Ok(match denomination {
            Denomination::Unit(unit) => Some(EmailCreditUnit {
                name: unit.name,
                plural_name: unit.plural_name,
                precision: unit.precision,
            }),
            Denomination::Currency { .. } => None,
        })
    }

    /// What the portal lets the customer do about a prepaid-balance notice: the copy asks for
    /// nothing else. No link: an emailed portal session would sign in whoever reads the email.
    async fn wallet_actions(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<WalletActions> {
        let capabilities = self
            .portal_credit_capabilities(tenant_id, customer_id)
            .await?;
        Ok(WalletActions {
            can_top_up: capabilities.top_up_enabled,
            can_manage_auto_top_up: capabilities.auto_top_up_enabled,
        })
    }

    /// A wallet, budget or cancellation notice: the figures travel in the context, as the event
    /// reported them.
    #[allow(clippy::too_many_arguments)]
    /// A portal link to add a payment method, minted when the email is built so that no sign-in
    /// token is stored with it: it lives until the card is due, 3 to 21 days.
    async fn payment_method_link(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        update_by: Option<NaiveDate>,
        build: Build,
    ) -> StoreResult<String> {
        use crate::repositories::portal_tokens::PortalTokensInterface;
        let base = self
            .store
            .settings
            .public_url
            .trim_end_matches('/')
            .to_string();
        if matches!(build, Build::Preview | Build::Check(_)) {
            return Ok(format!("{base}/portal/customer?token=preview"));
        }
        let ttl = match update_by {
            Some(by) => by - self.customer_today(tenant_id, customer_id).await?,
            None => chrono::Duration::days(14),
        }
        .clamp(chrono::Duration::days(3), chrono::Duration::days(21));
        let issued = self
            .store
            .customer_portal_token(
                tenant_id,
                customer_id,
                ttl,
                Some(vec![common_domain::auth::PortalScope::PaymentMethods]),
                false,
                meteroid_domain::jwt_claims::ClientClaims::default(),
                None,
            )
            .await?;
        Ok(format!("{base}/portal/customer?token={}", issued.token))
    }

    async fn build_wallet_email(
        &self,
        tenant_id: TenantId,
        kind: EmailKind,
        customer_id: CustomerId,
        context: &EmailContext,
        locale_override: Option<&str>,
        hide_attribution: bool,
        build: Build,
    ) -> StoreResult<BuildOutcome> {
        let target = customer_target(customer_id);
        let customer = self
            .store
            .find_customer_by_id(customer_id, tenant_id)
            .await?;
        let body = match (kind, context) {
            (
                EmailKind::WalletBalanceLow,
                EmailContext::WalletBalanceLow {
                    currency,
                    available_minor,
                    threshold_minor,
                    ..
                },
            ) => Body::WalletBalanceLow {
                available_minor: *available_minor,
                threshold_minor: *threshold_minor,
                currency: currency.clone(),
                credit_unit: self.email_credit_unit(tenant_id, currency).await?,
                actions: self.wallet_actions(tenant_id, customer_id).await?,
            },
            (
                EmailKind::AutoTopUpFailed,
                EmailContext::AutoTopUpFailed {
                    currency,
                    amount_minor,
                    suspended,
                    payment_reversed,
                    ..
                },
            ) => Body::AutoTopUpFailed {
                amount_minor: *amount_minor,
                currency: currency.clone(),
                credit_unit: self.email_credit_unit(tenant_id, currency).await?,
                suspended: *suspended,
                payment_reversed: *payment_reversed,
                actions: self.wallet_actions(tenant_id, customer_id).await?,
            },
            (
                EmailKind::SpendLimitThreshold | EmailKind::SpendLimitReached,
                EmailContext::SpendLimitAlert {
                    currency,
                    level_pct,
                    used_minor,
                    amount_minor,
                    action,
                    resets_at,
                    ..
                },
            ) => Body::SpendLimitAlert {
                level_pct: *level_pct,
                used_minor: *used_minor,
                amount_minor: *amount_minor,
                currency: currency.clone(),
                resets_at: *resets_at,
                stops_usage: *action == meteroid_domain::usage_alert_events::SpendLimitAction::Stop,
            },
            (
                EmailKind::SubscriptionCancelled,
                EmailContext::SubscriptionCancelled {
                    plan_name,
                    received_at,
                    ends_at,
                    ..
                },
            ) => Body::SubscriptionCancelled {
                plan_name: plan_name.clone(),
                received_at: *received_at,
                last_day: last_day_of_service(&customer.timezone_history, *ends_at),
            },
            (
                EmailKind::PaymentMethodExpiring,
                EmailContext::PaymentMethodExpiring {
                    method,
                    exp_month,
                    exp_year,
                    ..
                },
            ) => Body::PaymentMethodExpiring {
                method: method.clone(),
                expires_on: card_expires_on(*exp_month, *exp_year).ok_or_else(|| {
                    Report::new(StoreError::InvalidArgument(format!(
                        "invalid card expiry {exp_month}/{exp_year}"
                    )))
                })?,
                // Minted once the email is sure to go out, below.
                cta: Cta::new(String::new()),
            },
            (
                EmailKind::PaymentMethodRequested,
                EmailContext::PaymentMethodRequested {
                    update_by,
                    previous_provider,
                    moves_on,
                    merchant_of_record,
                    previous_method,
                    stop_url,
                    ..
                },
            ) => Body::PaymentMethodRequested {
                previous_provider: previous_provider.clone(),
                update_by: *update_by,
                moves_on: *moves_on,
                merchant_of_record: *merchant_of_record,
                previous_method: email_previous_method(*previous_method),
                stop_url: stop_url.clone(),
                cta: Cta::new(
                    self.payment_method_link(tenant_id, customer_id, *update_by, build)
                        .await?,
                ),
            },
            (
                EmailKind::RenewalReminder,
                EmailContext::RenewalReminder {
                    plan_name,
                    date,
                    renews,
                    opt_out_deadline,
                    renewal_months,
                    uplift_percent,
                    ..
                },
            ) => Body::RenewalReminder {
                plan_name: plan_name.clone(),
                date: *date,
                renews: *renews,
                opt_out_deadline: *opt_out_deadline,
                renewal_months: *renewal_months,
                uplift_percent: uplift_percent.map(|p| p.normalize().to_string()),
            },
            (
                EmailKind::FeatureRequestResolved,
                EmailContext::FeatureRequestResolved {
                    feature_request_id, ..
                },
            ) => match self
                .feature_request_body(tenant_id, *feature_request_id)
                .await?
            {
                Some(body) => body,
                None => return Ok(BuildOutcome::Skip(SkipReason::NotApplicable, target)),
            },
            (
                EmailKind::TrialEnding | EmailKind::TrialStarted | EmailKind::TrialEnded,
                EmailContext::TrialEnding { .. }
                | EmailContext::TrialStarted { .. }
                | EmailContext::TrialEnded { .. },
            ) => match self
                .trial_email_body(tenant_id, kind, context, build)
                .await?
            {
                Ok(body) => body,
                Err(reason) => return Ok(BuildOutcome::Skip(reason, target)),
            },
            (
                EmailKind::PriceChangeNotice,
                EmailContext::PriceChangeNotice {
                    plan_name,
                    effective_date,
                    withdrawn: true,
                    ..
                },
            ) => Body::PriceChangeWithdrawn {
                plan_name: plan_name.clone(),
                effective_date: *effective_date,
            },
            (
                EmailKind::PriceChangeNotice,
                EmailContext::PriceChangeNotice {
                    plan_name,
                    effective_date,
                    currency,
                    current_monthly_cents,
                    new_monthly_cents,
                    then,
                    lines,
                    period_months,
                    new_period_months,
                    ..
                },
            ) => Body::PriceChangeNotice {
                plan_name: plan_name.clone(),
                effective_date: *effective_date,
                currency: currency.clone(),
                current_monthly_minor: *current_monthly_cents,
                new_monthly_minor: *new_monthly_cents,
                then: then.as_ref().map(|s| (s.date, s.monthly_cents)),
                lines: lines
                    .iter()
                    .map(|line| meteroid_mailer::render::NoticeLine {
                        name: line.name.clone(),
                        current: line.current,
                        new: line.new,
                        usage: line.usage,
                    })
                    .collect(),
                period_months: period_months.unwrap_or(1),
                new_period_months: *new_period_months,
            },
            (kind, context) => {
                return Err(Report::new(StoreError::InvalidArgument(format!(
                    "{kind} cannot be rendered from a {} context",
                    context_name(context)
                ))));
            }
        };
        let entity = self
            .store
            .get_invoicing_entity(tenant_id, Some(customer.invoicing_entity_id))
            .await?;
        let settings = self.store.get_email_settings(tenant_id, entity.id).await?;
        let recipients = recipients(&customer);
        if build != Build::Preview {
            if !kind.operator_sent() && !settings.is_enabled(kind) {
                return Ok(BuildOutcome::Skip(SkipReason::KindDisabled, target));
            }
            if build.applies_audience()
                && kind.takes_audience_rule()
                && self
                    .store
                    .hooks
                    .email_audiences
                    .suppresses(
                        &self.store,
                        tenant_id,
                        entity.id,
                        kind,
                        AudienceSubject::Customer(customer_id),
                    )
                    .await?
            {
                return Ok(BuildOutcome::Skip(SkipReason::AudienceExcluded, target));
            }
            if recipients.is_empty() {
                return Ok(BuildOutcome::Skip(SkipReason::NoRecipients, target));
            }
        }
        let body = match body {
            Body::PaymentMethodExpiring {
                method, expires_on, ..
            } => Body::PaymentMethodExpiring {
                method,
                expires_on,
                cta: Cta::new(if build == Build::Preview {
                    self.preview_card_update_link()
                } else {
                    self.card_update_link(tenant_id, customer_id, Some(expires_on))
                        .await?
                }),
            },
            body @ (Body::TrialEnding { .. }
            | Body::TrialStarted { .. }
            | Body::TrialEnded { .. }) => {
                self.with_trial_link(tenant_id, customer_id, context, body, build)
                    .await?
            }
            body => body,
        };
        let lang = override_or(
            locale_override,
            customer_locale_for(&entity, &customer.preferred_locales),
        );
        let test_mode = tenant_test_mode(&self.store, tenant_id).await?;
        let layout = layout_for_entity(
            &entity,
            lang,
            self.rest_api_url(),
            hide_attribution,
            test_mode,
        );
        Ok(BuildOutcome::Render(Box::new(EmailRenderInput {
            layout,
            lang,
            recipients,
            subject: Subject::Fixed,
            body,
            attachments: vec![],
            target,
            entity,
            settings,
        })))
    }

    /// The step's copy and the language the whole email uses (see [`reminder_copy`]);
    /// `None` when the step is gone.
    async fn step_copy(
        &self,
        tenant_id: TenantId,
        sequence_id: PaymentReminderSequenceId,
        offset_days: i32,
        lang: &'static str,
        entity: &InvoicingEntity,
    ) -> StoreResult<Option<(&'static str, EmailCopy)>> {
        let mut conn = self.store.get_conn().await?;
        let steps =
            PaymentReminderStepRow::list_by_sequence_ids(&mut conn, tenant_id, &[sequence_id])
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
        let Some(step) = steps.into_iter().find(|s| s.offset_days == offset_days) else {
            return Ok(None);
        };
        let content: EmailCopyByLocale = serde_json::from_value(step.content).map_err(|e| {
            StoreError::SerdeError("Failed to deserialize reminder step content".into(), e)
        })?;
        if content.0.is_empty() {
            return Ok(Some((lang, default_reminder_copy(lang, offset_days))));
        }
        Ok(reminder_copy(
            &content,
            lang,
            customer_default_locale(entity),
        ))
    }

    /// Synthetic invoice ("INV-2026-0042", due today + net_terms, 1 234,50 in the accounting
    /// currency, plan "Starter"); reminders take `draft` or the seeded default copy.
    pub fn build_preview(
        &self,
        entity: &InvoicingEntity,
        account: &PortalAccount,
        settings: &EmailSettings,
        kind: EmailKind,
        lang: &'static str,
        draft: Option<&EmailCopy>,
        offset_days: Option<i32>,
        hide_attribution: bool,
        test_mode: bool,
    ) -> StoreResult<EmailRenderInput> {
        let today = Timezone::UTC.day_of(common_clock::now());
        let due = meteroid_domain::payment_terms::PaymentTerms::following(today, entity.net_terms)
            .due_on();
        let number = "INV-2026-0042".to_string();
        let currency = entity.accounting_currency.clone();
        let summary = InvoiceSummary {
            number: number.clone(),
            invoice_date: today,
            due_date: due,
            amount_minor: 123_450,
            currency: currency.clone(),
            label: invoice_ready_label(
                lang,
                Some("Starter"),
                Some((today, today + chrono::Months::new(1))),
            ),
        };
        let pay = Cta::new(format!(
            "{}/portal/invoice-payment?token=preview",
            self.store.settings.public_url.trim_end_matches('/')
        ));
        let pdf = |kind: SentEmailAttachmentKind, filename: String| AttachmentRef {
            document_id: StoredDocumentId::new(),
            filename,
            kind,
        };
        let invoice_pdf = pdf(
            SentEmailAttachmentKind::InvoicePdf,
            invoice_pdf_filename(entity, &number),
        );
        let (subject, body, attachments) = match kind {
            EmailKind::InvoiceReady => (
                Subject::Fixed,
                Body::InvoiceReady { summary, cta: pay },
                vec![invoice_pdf],
            ),
            EmailKind::InvoicePaid => (
                Subject::Fixed,
                Body::InvoicePaid {
                    summary: InvoiceSummary {
                        label: invoice_paid_label(
                            lang,
                            Some("Starter"),
                            Some((today, today + chrono::Months::new(1))),
                        ),
                        ..summary
                    },
                },
                vec![
                    invoice_pdf,
                    pdf(
                        SentEmailAttachmentKind::ReceiptPdf,
                        format!("receipt_{}-{}.pdf", sanitize(&entity.legal_name), number),
                    ),
                ],
            ),
            EmailKind::QuoteReady => (
                Subject::Fixed,
                Body::QuoteReady {
                    quote_number: "Q-2026-0007".to_string(),
                    expires_at: Some(today + chrono::Days::new(30)),
                    custom_message: None,
                    cta: pay,
                },
                vec![],
            ),
            EmailKind::QuoteAccepted => (
                Subject::Fixed,
                Body::QuoteAccepted {
                    quote_number: "Q-2026-0007".to_string(),
                    accepted_on: today,
                    cta: pay,
                },
                vec![],
            ),
            EmailKind::CreditNoteIssued => (
                Subject::Fixed,
                Body::CreditNoteIssued {
                    credit_note_number: "CN-2026-0003".to_string(),
                    invoice_number: Some(number.clone()),
                    amount_minor: 45_000,
                    currency,
                    cta: None,
                },
                vec![pdf(
                    SentEmailAttachmentKind::CreditNotePdf,
                    format!(
                        "credit_note_{}-CN-2026-0003.pdf",
                        sanitize(&entity.legal_name)
                    ),
                )],
            ),
            EmailKind::PaymentFailed => (
                Subject::Fixed,
                Body::PaymentFailed {
                    summary: InvoiceSummary {
                        label: None,
                        ..summary
                    },
                    cta: pay,
                },
                vec![invoice_pdf],
            ),
            EmailKind::AuthenticationRequired => (
                Subject::Fixed,
                Body::AuthenticationRequired {
                    summary: InvoiceSummary {
                        label: None,
                        ..summary
                    },
                    cta: pay,
                },
                vec![],
            ),
            EmailKind::WalletBalanceLow => (
                Subject::Fixed,
                Body::WalletBalanceLow {
                    available_minor: 4_250,
                    threshold_minor: 10_000,
                    currency,
                    credit_unit: None,
                    actions: sample_wallet_actions(account),
                },
                vec![],
            ),
            EmailKind::SpendLimitThreshold | EmailKind::SpendLimitReached => (
                Subject::Fixed,
                Body::SpendLimitAlert {
                    level_pct: if kind == EmailKind::SpendLimitReached {
                        100
                    } else {
                        80
                    },
                    used_minor: if kind == EmailKind::SpendLimitReached {
                        100_000
                    } else {
                        80_000
                    },
                    amount_minor: 100_000,
                    currency,
                    resets_at: Some(today + chrono::Months::new(1)),
                    stops_usage: false,
                },
                vec![],
            ),
            EmailKind::AutoTopUpFailed => (
                Subject::Fixed,
                Body::AutoTopUpFailed {
                    amount_minor: 50_000,
                    currency,
                    credit_unit: None,
                    suspended: false,
                    payment_reversed: false,
                    actions: sample_wallet_actions(account),
                },
                vec![],
            ),
            EmailKind::PaymentMethodExpiring => (
                Subject::Fixed,
                Body::PaymentMethodExpiring {
                    method: "Visa •••• 4242".to_string(),
                    expires_on: card_expires_on(today.month(), today.year()).unwrap_or(today),
                    cta: Cta::new(self.preview_card_update_link()),
                },
                vec![],
            ),
            EmailKind::RenewalReminder => (
                Subject::Fixed,
                Body::RenewalReminder {
                    plan_name: "Starter".to_string(),
                    date: today + chrono::Months::new(2),
                    renews: true,
                    opt_out_deadline: Some(today + chrono::Months::new(1)),
                    renewal_months: Some(12),
                    uplift_percent: None,
                },
                vec![],
            ),
            EmailKind::TrialEnding => (
                Subject::Fixed,
                Body::TrialEnding {
                    plan_name: "Starter".to_string(),
                    ends_on: today + chrono::Days::new(7),
                    follow_up: meteroid_mailer::render::TrialFollowUp::Charged {
                        charge: Some(meteroid_mailer::render::TrialCharge {
                            amount_minor: 4_900,
                            currency: currency.clone(),
                        }),
                        method: Some("Visa •••• 4242".to_string()),
                    },
                    cta: Cta::new(self.preview_subscriptions_link()),
                },
                vec![],
            ),
            EmailKind::TrialStarted => (
                Subject::Fixed,
                Body::TrialStarted {
                    plan_name: "Starter".to_string(),
                    starts_on: today,
                    ends_on: today + chrono::Days::new(14),
                    after_trial: Some(meteroid_mailer::render::TrialCharge {
                        amount_minor: 4_900,
                        currency: currency.clone(),
                    }),
                    interval: meteroid_mailer::render::BillingInterval::Month,
                    cta: Cta::new(self.preview_subscriptions_link()),
                },
                vec![],
            ),
            EmailKind::TrialEnded => (
                Subject::Fixed,
                Body::TrialEnded {
                    plan_name: "Starter".to_string(),
                    ended_on: today,
                    outcome: meteroid_mailer::render::TrialEndedOutcome::AwaitingPayment,
                    cta: Cta::new(self.preview_subscriptions_link()),
                },
                vec![],
            ),
            EmailKind::PriceChangeNotice => (
                Subject::Fixed,
                Body::PriceChangeNotice {
                    plan_name: "Starter".to_string(),
                    effective_date: today + chrono::Months::new(1),
                    currency,
                    current_monthly_minor: 120_000,
                    new_monthly_minor: 132_500,
                    then: None,
                    lines: vec![meteroid_mailer::render::NoticeLine {
                        name: "Platform".to_string(),
                        current: Some(rust_decimal::Decimal::new(1000, 0)),
                        new: Some(rust_decimal::Decimal::new(1100, 0)),
                        usage: false,
                    }],
                    period_months: 1,
                    new_period_months: None,
                },
                vec![],
            ),
            EmailKind::FeatureRequestResolved => (
                Subject::Fixed,
                Body::FeatureRequestResolved {
                    accepted: true,
                    features: vec!["SSO".to_string(), "Seats".to_string()],
                    message: "SSO is now on for your account.".to_string(),
                },
                vec![],
            ),
            EmailKind::SubscriptionCancelled => (
                Subject::Fixed,
                Body::SubscriptionCancelled {
                    plan_name: "Starter".to_string(),
                    received_at: common_clock::now().naive_utc(),
                    last_day: last_day_of_service(
                        &common_domain::timezone_history::TimezoneHistory::UTC,
                        Timezone::UTC
                            .start_of(today + chrono::Months::new(1))
                            .naive_utc(),
                    ),
                },
                vec![],
            ),
            EmailKind::PaymentMethodRequested => (
                Subject::Fixed,
                Body::PaymentMethodRequested {
                    previous_provider: "your previous billing provider".to_string(),
                    update_by: Some(today + chrono::Days::new(14)),
                    moves_on: Some(today + chrono::Days::new(14)),
                    merchant_of_record: false,
                    previous_method: meteroid_mailer::render::PreviousMethod::Card,
                    stop_url: Some(format!(
                        "{}/migration/reminders/stop/preview",
                        self.store.settings.public_url.trim_end_matches('/')
                    )),
                    cta: Cta::new(format!(
                        "{}/portal/customer?token=preview",
                        self.store.settings.public_url.trim_end_matches('/')
                    )),
                },
                vec![],
            ),
            EmailKind::PaymentReminder => {
                let offset = offset_days.unwrap_or(7);
                let default;
                let copy = match draft {
                    Some(d) => d,
                    None => {
                        default = default_reminder_copy(lang, offset);
                        &default
                    }
                };
                let due = today - chrono::Days::new(offset.max(0) as u64);
                let summary = InvoiceSummary {
                    due_date: due,
                    invoice_date: due - chrono::Days::new(entity.net_terms.max(0) as u64),
                    label: None,
                    ..summary
                };
                let vars = reminder_vars(
                    lang,
                    "Acme Corp",
                    &entity.legal_name,
                    &summary.number,
                    summary.invoice_date,
                    summary.due_date,
                    summary.amount_minor,
                    &summary.currency,
                    today,
                    Some("Starter"),
                );
                let (subject, body) = custom_body(lang, copy, &vars, Some(summary), Some(pay));
                (subject, body, vec![invoice_pdf])
            }
        };
        Ok(EmailRenderInput {
            entity: entity.clone(),
            settings: settings.clone(),
            lang,
            layout: layout_for_entity(
                entity,
                lang,
                self.rest_api_url(),
                hide_attribution,
                test_mode,
            ),
            recipients: vec![],
            subject,
            body,
            attachments,
            target: EmailTarget {
                entity_type: EntityType::InvoicingEntity,
                entity_id: entity.id.as_uuid(),
                agg_customer_id: None,
                agg_subscription_id: None,
            },
        })
    }

    /// Frozen-sequence step to preview for an enrolled invoice: `offset_days` when given, else
    /// the next one after the cursor, else the last one.
    pub async fn preview_reminder_context(
        &self,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
        offset_days: Option<i32>,
    ) -> StoreResult<EmailContext> {
        let mut conn = self.store.get_conn().await?;
        let row = InvoicePaymentReminderRow::find_by_invoice_id(&mut conn, tenant_id, invoice_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let (sequence_id, generation, cursor) = match row {
            Some(InvoicePaymentReminderRow {
                sequence_id: Some(sequence_id),
                generation,
                last_offset_days,
                ..
            }) => (sequence_id, generation, last_offset_days),
            _ => {
                return Err(Report::new(StoreError::FailedPrecondition(
                    "The invoice is not enrolled in a reminder sequence".to_string(),
                )));
            }
        };
        let mut offsets: Vec<i32> =
            PaymentReminderStepRow::list_by_sequence_ids(&mut conn, tenant_id, &[sequence_id])
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into_iter()
                .map(|s| s.offset_days)
                .collect();
        offsets.sort_unstable();
        let offset_days = match offset_days {
            Some(o) if offsets.contains(&o) => o,
            Some(o) => {
                return Err(Report::new(StoreError::InvalidArgument(format!(
                    "offset {o} is not a step of the invoice's reminder sequence"
                ))));
            }
            None => offsets
                .iter()
                .find(|o| Some(**o) > cursor)
                .or_else(|| offsets.last())
                .copied()
                .ok_or_else(|| {
                    Report::new(StoreError::FailedPrecondition(
                        "The reminder sequence has no steps".to_string(),
                    ))
                })?,
        };
        Ok(EmailContext::PaymentReminder {
            invoice_id,
            sequence_id,
            offset_days,
            generation,
            manual: true,
        })
    }
}

fn context_name(context: &EmailContext) -> &'static str {
    match context {
        EmailContext::Invoice { .. } => "invoice",
        EmailContext::CreditNote { .. } => "credit_note",
        EmailContext::PaymentFailed { .. } => "payment_failed",
        EmailContext::AuthenticationRequired { .. } => "authentication_required",
        EmailContext::PaymentReminder { .. } => "payment_reminder",
        EmailContext::WalletBalanceLow { .. } => "wallet_balance_low",
        EmailContext::AutoTopUpFailed { .. } => "auto_top_up_failed",
        EmailContext::SpendLimitAlert { .. } => "spend_limit_alert",
        EmailContext::SubscriptionCancelled { .. } => "subscription_cancelled",
        EmailContext::PaymentMethodExpiring { .. } => "payment_method_expiring",
        EmailContext::PaymentMethodRequested { .. } => "payment_method_requested",
        EmailContext::RenewalReminder { .. } => "renewal_reminder",
        EmailContext::TrialEnding { .. } => "trial_ending",
        EmailContext::TrialStarted { .. } => "trial_started",
        EmailContext::TrialEnded { .. } => "trial_ended",
        EmailContext::PriceChangeNotice { .. } => "price_change_notice",
        EmailContext::FeatureRequestResolved { .. } => "feature_request_resolved",
    }
}

impl Services {
    /// The customer's day now: a portal link's lifetime counts days on the customer's calendar.
    pub(super) async fn customer_today(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<NaiveDate> {
        let mut conn = self.store.get_conn().await?;
        let timezone_history = diesel_models::customers::CustomerRow::timezone_history_of(
            &mut conn,
            tenant_id,
            customer_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
        Ok(timezone_history.day_of(common_clock::now()))
    }

    /// The portal's payment methods for `customer_id`, on a token that may only read the portal
    /// and update payment methods, for a week, or a week past `needed_until`.
    async fn card_update_link(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        needed_until: Option<NaiveDate>,
    ) -> StoreResult<String> {
        use crate::repositories::portal_tokens::PortalTokensInterface;
        let issued = self
            .store
            .customer_portal_token(
                tenant_id,
                customer_id,
                card_update_link_ttl(
                    self.customer_today(tenant_id, customer_id).await?,
                    needed_until,
                ),
                Some(vec![common_domain::auth::PortalScope::PaymentMethods]),
                false,
                meteroid_domain::jwt_claims::ClientClaims::default(),
                None,
            )
            .await?;
        Ok(format!(
            "{}/portal/customer?token={}&page=settings",
            self.store.settings.public_url.trim_end_matches('/'),
            issued.token
        ))
    }

    /// The synthetic preview's portal link to the subscriptions.
    fn preview_subscriptions_link(&self) -> String {
        format!(
            "{}/portal/customer?token=preview&page=subscriptions",
            self.store.settings.public_url.trim_end_matches('/')
        )
    }

    /// What a preview shows in place of a live link.
    fn preview_card_update_link(&self) -> String {
        format!(
            "{}/portal/customer?token=preview&page=settings",
            self.store.settings.public_url.trim_end_matches('/')
        )
    }
}

/// A card is valid through the last day of its expiry month.
pub(crate) fn card_expires_on(exp_month: u32, exp_year: i32) -> Option<NaiveDate> {
    let first = NaiveDate::from_ymd_opt(exp_year, exp_month, 1)?;
    first.checked_add_months(chrono::Months::new(1))?.pred_opt()
}

/// How long a card-update link stays valid past the day it is needed by.
const CARD_UPDATE_LINK_TTL_DAYS: i64 = 7;

/// A week, or a week past `needed_until`: an expiring-card email goes out a month before the card
/// expires, and its link must still work when the customer acts on it.
fn card_update_link_ttl(today: NaiveDate, needed_until: Option<NaiveDate>) -> chrono::Duration {
    let week = chrono::Duration::days(CARD_UPDATE_LINK_TTL_DAYS);
    needed_until.map_or(week, |until| {
        (until - today).max(chrono::Duration::zero()) + week
    })
}

/// An ending at the start of a day leaves the day before as the last one served; an instant, its
/// own day.
fn last_day_of_service(timezone_history: &TimezoneHistory, ends_at: NaiveDateTime) -> NaiveDate {
    let day = timezone_history.day_of(ends_at.and_utc());
    if timezone_history.start_of(day).naive_utc() == ends_at {
        day.pred_opt().unwrap_or(day)
    } else {
        day
    }
}

fn invoice_target(invoice: &Invoice) -> EmailTarget {
    EmailTarget {
        entity_type: EntityType::Invoice,
        entity_id: invoice.id.as_uuid(),
        agg_customer_id: Some(invoice.customer_id),
        agg_subscription_id: invoice.subscription_id,
    }
}

/// No rollup id: the activity is on the customer itself (`entity_activity_agg_customer_not_self`).
fn customer_target(customer_id: CustomerId) -> EmailTarget {
    EmailTarget {
        entity_type: EntityType::Customer,
        entity_id: customer_id.as_uuid(),
        agg_customer_id: None,
        agg_subscription_id: None,
    }
}

fn credit_note_target(cn: &CreditNote) -> EmailTarget {
    EmailTarget {
        entity_type: EntityType::CreditNote,
        entity_id: cn.id.as_uuid(),
        agg_customer_id: Some(cn.customer_id),
        agg_subscription_id: cn.subscription_id,
    }
}

/// A customer asked to add a payment method because their billing moved from another provider.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaymentMethodRequest {
    /// The day the customer's card is needed by, if any.
    pub update_by: Option<NaiveDate>,
    /// e.g. "Lemon Squeezy": who billed them until now.
    pub previous_provider: String,
    /// The day billing moves, while it hasn't yet.
    pub moves_on: Option<NaiveDate>,
    /// The previous provider keeps its customers' cards, so none can be carried over.
    pub merchant_of_record: bool,
    pub previous_method: meteroid_domain::customer_emails::PreviousPaymentMethod,
    /// One-click opt-out of these reminders.
    pub stop_url: Option<String>,
    /// Sends with the same key go out once: a retry after a failure doesn't email twice.
    pub dedupe_key: Option<String>,
}

impl ServicesEdge {
    /// Emails the customer a link to add a payment method. `Ok(false)` when the pipeline skips it
    /// (kind disabled, no billing email, audience rule, delivery off); test-mode tenants send to
    /// their test recipients as usual.
    pub async fn send_payment_method_request(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        request: PaymentMethodRequest,
    ) -> StoreResult<bool> {
        if self.store.email_delivery(tenant_id).await?.is_off() {
            return Ok(false);
        }
        let request_dedupe = request.dedupe_key.clone();
        let kind = EmailKind::PaymentMethodRequested;
        let context = EmailContext::PaymentMethodRequested {
            customer_id,
            update_by: request.update_by,
            previous_provider: request.previous_provider,
            moves_on: request.moves_on,
            merchant_of_record: request.merchant_of_record,
            previous_method: request.previous_method,
            stop_url: request.stop_url,
        };
        let no_pay_link = |_: InvoiceId| -> StoreResult<String> {
            Err(Report::new(StoreError::InvalidArgument(
                "a payment method request has no invoice".to_string(),
            )))
        };
        let outcome = self
            .services
            .check_customer_email(
                tenant_id,
                kind,
                &context,
                &no_pay_link,
                SendOrigin::Automatic,
            )
            .await?;
        if let BuildOutcome::Skip(..) = outcome {
            return Ok(false);
        }
        let dedupe_key = match &request_dedupe {
            Some(key) => format!("{kind}:{customer_id}:{key}"),
            None => format!(
                "{kind}:{customer_id}:{}",
                common_clock::wall().timestamp_millis()
            ),
        };
        let mut conn = self.store.get_conn().await?;
        crate::repositories::customer_emails::enqueue_customer_email_on_tx(
            &mut conn, tenant_id, kind, context, dedupe_key,
        )
        .await?;
        Ok(true)
    }

    /// The payment method email `customer` would receive, rendered with a preview link that
    /// signs nobody in.
    pub async fn preview_payment_method_request(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        request: PaymentMethodRequest,
        locale: Option<&str>,
    ) -> StoreResult<(EmailRenderInput, meteroid_mailer::render::Rendered)> {
        let context = EmailContext::PaymentMethodRequested {
            customer_id,
            update_by: request.update_by,
            previous_provider: request.previous_provider,
            moves_on: request.moves_on,
            merchant_of_record: request.merchant_of_record,
            previous_method: request.previous_method,
            stop_url: request.stop_url,
        };
        let no_pay_link = |_: InvoiceId| -> StoreResult<String> {
            Err(Report::new(StoreError::InvalidArgument(
                "a payment method request has no invoice".to_string(),
            )))
        };
        let input = match self
            .services
            .preview_customer_email(
                tenant_id,
                EmailKind::PaymentMethodRequested,
                &context,
                locale,
                None,
                &no_pay_link,
                false,
            )
            .await?
        {
            BuildOutcome::Render(input) => *input,
            BuildOutcome::Skip(reason, _) => {
                return Err(Report::new(StoreError::InvalidArgument(format!(
                    "This email can't be rendered for this customer: {reason:?}"
                ))));
            }
            BuildOutcome::Defer(reason, _) => {
                return Err(Report::new(StoreError::InvalidArgument(format!(
                    "This email can't be rendered yet: {reason:?}"
                ))));
            }
        };
        let rendered = meteroid_mailer::render::render(
            &input.layout,
            input.subject.clone(),
            input.body.clone(),
        )
        .map_err(|e| {
            Report::new(StoreError::InvalidArgument(format!(
                "failed to render email: {e}"
            )))
        })?;
        Ok((input, rendered))
    }

    /// Sends the preview of [`Self::preview_payment_method_request`] to `to`, marked as a test.
    /// `Ok(false)` without a configured mailer.
    pub async fn send_payment_method_test(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        request: PaymentMethodRequest,
        locale: Option<&str>,
        to: String,
    ) -> StoreResult<bool> {
        let (input, rendered) = self
            .preview_payment_method_request(tenant_id, customer_id, request, locale)
            .await?;
        let mut sender = input.sender(self.store.mailer.customer_from_addr())?;
        sender.bcc.clear();
        let mut email = sender.email(
            vec![meteroid_mailer::model::EmailRecipient {
                email: to,
                first_name: None,
                last_name: None,
            }],
            rendered,
            vec![],
        );
        email.subject = format!("[Test, its link signs nobody in] {}", email.subject);
        let sent = self.store.mailer.send(email).await.map_err(|e| {
            Report::new(StoreError::InvalidArgument(format!(
                "failed to send test email: {e}"
            )))
        })?;
        Ok(sent && self.store.settings.mailer_enabled)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn build_customer_email(
        &self,
        tenant_id: TenantId,
        kind: EmailKind,
        context: &EmailContext,
        locale_override: Option<&str>,
        draft: Option<&EmailCopy>,
        pay_link: PayLink<'_>,
        hide_attribution: bool,
        origin: SendOrigin,
    ) -> StoreResult<BuildOutcome> {
        self.services
            .build_customer_email(
                tenant_id,
                kind,
                context,
                locale_override,
                draft,
                pay_link,
                hide_attribution,
                origin,
            )
            .await
    }

    pub async fn preview_customer_email(
        &self,
        tenant_id: TenantId,
        kind: EmailKind,
        context: &EmailContext,
        locale_override: Option<&str>,
        draft: Option<&EmailCopy>,
        pay_link: PayLink<'_>,
        hide_attribution: bool,
    ) -> StoreResult<BuildOutcome> {
        self.services
            .preview_customer_email(
                tenant_id,
                kind,
                context,
                locale_override,
                draft,
                pay_link,
                hide_attribution,
            )
            .await
    }

    pub fn build_preview(
        &self,
        entity: &InvoicingEntity,
        account: &PortalAccount,
        settings: &EmailSettings,
        kind: EmailKind,
        lang: &'static str,
        draft: Option<&EmailCopy>,
        offset_days: Option<i32>,
        hide_attribution: bool,
        test_mode: bool,
    ) -> StoreResult<EmailRenderInput> {
        self.services.build_preview(
            entity,
            account,
            settings,
            kind,
            lang,
            draft,
            offset_days,
            hide_attribution,
            test_mode,
        )
    }

    pub async fn email_target(
        &self,
        tenant_id: TenantId,
        context: &EmailContext,
    ) -> StoreResult<EmailTarget> {
        self.services.email_target(tenant_id, context).await
    }

    pub async fn preview_reminder_context(
        &self,
        tenant_id: TenantId,
        invoice_id: InvoiceId,
        offset_days: Option<i32>,
    ) -> StoreResult<EmailContext> {
        self.services
            .preview_reminder_context(tenant_id, invoice_id, offset_days)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::timezone::UtcDay;
    use std::collections::BTreeMap;

    #[test]
    fn an_expiring_card_link_outlives_the_notice() {
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        let expires_on = card_expires_on(11, 2026).unwrap();
        assert_eq!(expires_on, day(11, 30));
        // Sent 30 days ahead: valid through the card's last day and a week after it.
        assert_eq!(
            card_update_link_ttl(day(10, 31), Some(expires_on)),
            chrono::Duration::days(37)
        );
        assert_eq!(
            card_update_link_ttl(day(12, 3), Some(expires_on)),
            chrono::Duration::days(7),
            "sent late: a week still"
        );
        assert_eq!(
            card_update_link_ttl(day(10, 31), None),
            chrono::Duration::days(7)
        );
    }

    #[test]
    fn an_ending_at_midnight_was_served_the_day_before() {
        let day = NaiveDate::from_ymd_opt(2026, 2, 1).unwrap();
        assert_eq!(
            last_day_of_service(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                Timezone::UTC.start_of(day).naive_utc()
            ),
            NaiveDate::from_ymd_opt(2026, 1, 31).unwrap()
        );
        assert_eq!(
            last_day_of_service(
                &common_domain::timezone_history::TimezoneHistory::UTC,
                day.utc_and_hms_opt(14, 30, 0).unwrap()
            ),
            day
        );
    }

    #[test]
    fn billing_emails_fall_back_to_the_customer_email() {
        let invoicing = |emails: &[&str]| emails.iter().map(|e| e.to_string()).collect::<Vec<_>>();
        assert_eq!(
            email_recipients(&[], Some(" ana@acme.test ")),
            vec!["ana@acme.test"]
        );
        assert_eq!(
            email_recipients(
                &invoicing(&["ap@acme.test", " ", "AP@acme.test"]),
                Some("ana@acme.test")
            ),
            vec!["ap@acme.test"]
        );
        assert!(email_recipients(&invoicing(&[" "]), Some("  ")).is_empty());
        assert!(email_recipients(&[], None).is_empty());
        let many: Vec<String> = (0..50).map(|i| format!("ap{i}@acme.test")).collect();
        assert_eq!(email_recipients(&many, None).len(), MAX_RECIPIENTS);
    }

    #[test]
    fn reminder_copy_decides_the_language_of_the_whole_email() {
        let copy = |s: &str| EmailCopy {
            subject: s.to_string(),
            body: s.to_string(),
        };
        let content = EmailCopyByLocale(BTreeMap::from([
            ("fr-FR".to_string(), copy("fr")),
            ("en-US".to_string(), copy("en")),
        ]));
        assert_eq!(
            reminder_copy(&content, "fr-FR", "fr-FR").unwrap().0,
            "fr-FR"
        );
        // Missing requested locale: the whole email goes out in the default.
        let (lang, c) = reminder_copy(&content, "de-DE", "fr-FR").unwrap();
        assert_eq!((lang, c.subject.as_str()), ("fr-FR", "fr"));
        // Default missing too: the stored fallback entry and its language.
        assert_eq!(
            reminder_copy(&content, "de-DE", "it-IT").unwrap().0,
            "en-US"
        );
        let only_pt = EmailCopyByLocale(BTreeMap::from([("pt-BR".to_string(), copy("pt"))]));
        assert_eq!(
            reminder_copy(&only_pt, "de-DE", "it-IT").unwrap().0,
            "pt-BR"
        );
        assert!(reminder_copy(&EmailCopyByLocale::default(), "de-DE", "fr-FR").is_none());
    }
}
