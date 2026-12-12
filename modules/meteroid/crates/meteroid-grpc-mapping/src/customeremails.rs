//! Customer email kinds and settings, for the core customer emails service and the email
//! customization module.
use meteroid_domain::InvoicingEntity;
use meteroid_domain::customer_emails::{
    EmailAudienceMode, EmailKind, EmailKindAudience, EmailSettings,
};
use meteroid_domain::payment_reminders::EmailCopy;
use meteroid_grpc::meteroid::api::customeremails::v1 as server;
use meteroid_store::services::customer_locale::customer_enabled_locales;
use strum::IntoEnumIterator;
use tonic::Status;

pub fn kind_to_proto(kind: EmailKind) -> server::EmailKind {
    match kind {
        EmailKind::InvoiceReady => server::EmailKind::InvoiceReady,
        EmailKind::InvoicePaid => server::EmailKind::InvoicePaid,
        EmailKind::CreditNoteIssued => server::EmailKind::CreditNoteIssued,
        EmailKind::PaymentFailed => server::EmailKind::PaymentFailed,
        EmailKind::AuthenticationRequired => server::EmailKind::AuthenticationRequired,
        EmailKind::PaymentReminder => server::EmailKind::PaymentReminder,
        EmailKind::QuoteReady => server::EmailKind::QuoteReady,
        EmailKind::QuoteAccepted => server::EmailKind::QuoteAccepted,
        EmailKind::WalletBalanceLow => server::EmailKind::WalletBalanceLow,
        EmailKind::AutoTopUpFailed => server::EmailKind::AutoTopUpFailed,
        EmailKind::SpendLimitThreshold => server::EmailKind::SpendLimitThreshold,
        EmailKind::SpendLimitReached => server::EmailKind::SpendLimitReached,
        EmailKind::SubscriptionCancelled => server::EmailKind::SubscriptionCancelled,
        EmailKind::PaymentMethodExpiring => server::EmailKind::PaymentMethodExpiring,
        EmailKind::PaymentMethodRequested => server::EmailKind::PaymentMethodRequested,
        EmailKind::RenewalReminder => server::EmailKind::RenewalReminder,
        EmailKind::TrialEnding => server::EmailKind::TrialEnding,
        EmailKind::TrialStarted => server::EmailKind::TrialStarted,
        EmailKind::TrialEnded => server::EmailKind::TrialEnded,
        EmailKind::PriceChangeNotice => server::EmailKind::PriceChangeNotice,
        EmailKind::FeatureRequestResolved => server::EmailKind::FeatureRequestResolved,
    }
}

pub fn kind_from_proto(raw: i32) -> Result<EmailKind, Status> {
    let proto = server::EmailKind::try_from(raw)
        .map_err(|_| Status::invalid_argument(format!("unknown email kind {raw}")))?;
    match proto {
        server::EmailKind::Unspecified => Err(Status::invalid_argument("kind is required")),
        server::EmailKind::InvoiceReady => Ok(EmailKind::InvoiceReady),
        server::EmailKind::InvoicePaid => Ok(EmailKind::InvoicePaid),
        server::EmailKind::CreditNoteIssued => Ok(EmailKind::CreditNoteIssued),
        server::EmailKind::PaymentFailed => Ok(EmailKind::PaymentFailed),
        server::EmailKind::AuthenticationRequired => Ok(EmailKind::AuthenticationRequired),
        server::EmailKind::PaymentReminder => Ok(EmailKind::PaymentReminder),
        server::EmailKind::QuoteReady => Ok(EmailKind::QuoteReady),
        server::EmailKind::QuoteAccepted => Ok(EmailKind::QuoteAccepted),
        server::EmailKind::WalletBalanceLow => Ok(EmailKind::WalletBalanceLow),
        server::EmailKind::AutoTopUpFailed => Ok(EmailKind::AutoTopUpFailed),
        server::EmailKind::SpendLimitThreshold => Ok(EmailKind::SpendLimitThreshold),
        server::EmailKind::SpendLimitReached => Ok(EmailKind::SpendLimitReached),
        server::EmailKind::SubscriptionCancelled => Ok(EmailKind::SubscriptionCancelled),
        server::EmailKind::PaymentMethodExpiring => Ok(EmailKind::PaymentMethodExpiring),
        server::EmailKind::PaymentMethodRequested => Ok(EmailKind::PaymentMethodRequested),
        server::EmailKind::RenewalReminder => Ok(EmailKind::RenewalReminder),
        server::EmailKind::TrialEnding => Ok(EmailKind::TrialEnding),
        server::EmailKind::TrialStarted => Ok(EmailKind::TrialStarted),
        server::EmailKind::TrialEnded => Ok(EmailKind::TrialEnded),
        server::EmailKind::PriceChangeNotice => Ok(EmailKind::PriceChangeNotice),
        server::EmailKind::FeatureRequestResolved => Ok(EmailKind::FeatureRequestResolved),
    }
}

pub fn kind_to_i32(kind: Option<EmailKind>) -> i32 {
    kind.map_or(server::EmailKind::Unspecified, kind_to_proto) as i32
}

fn mode_to_proto(mode: EmailAudienceMode) -> server::EmailAudienceMode {
    match mode {
        EmailAudienceMode::Exclude => server::EmailAudienceMode::Exclude,
        EmailAudienceMode::Only => server::EmailAudienceMode::Only,
    }
}

fn kind_audience_to_proto(rule: &EmailKindAudience) -> Result<server::EmailKindAudience, Status> {
    let audience = rule
        .audience
        .to_api_json()
        .map_err(|e| Status::internal(format!("failed to serialize audience: {e}")))?;
    Ok(server::EmailKindAudience {
        mode: mode_to_proto(rule.mode) as i32,
        audience,
    })
}

pub fn settings_to_proto(
    settings: &EmailSettings,
    audiences: &[EmailKindAudience],
    from_address: String,
    entity: &InvoicingEntity,
) -> Result<server::EmailSettings, Status> {
    let locales = customer_enabled_locales(entity);
    let kinds = EmailKind::iter()
        .filter(|kind| !kind.operator_sent())
        .map(|kind| {
            let audience = audiences
                .iter()
                .find(|a| a.kind == kind)
                .map(kind_audience_to_proto)
                .transpose()?;
            Ok(server::EmailKindInfo {
                kind: kind_to_proto(kind) as i32,
                enabled: settings.is_enabled(kind),
                editable_copy: kind.editable_copy(),
                attaches_document: kind.attaches_document(),
                audience,
                customer_level_audience: kind.customer_level_audience(),
            })
        })
        .collect::<Result<Vec<_>, Status>>()?;
    Ok(server::EmailSettings {
        invoicing_entity_id: settings.invoicing_entity_id.as_proto(),
        sender_name: settings.sender_name.clone(),
        from_address,
        reply_to: settings.reply_to.clone(),
        bcc: settings.bcc.clone(),
        kinds,
        timezone: settings.timezone.clone(),
        reminder_send_hour: u32::from(settings.reminder_send_hour),
        // Read-only mirror of the entity's customer language: default first, then the extras.
        effective_locale: locales[0].to_string(),
        extra_locales: locales[1..].iter().map(|l| l.to_string()).collect(),
    })
}

pub fn copy_from_proto(copy: Option<server::EmailCopy>) -> Option<EmailCopy> {
    copy.map(|c| EmailCopy {
        subject: c.subject,
        body: c.body,
    })
}
