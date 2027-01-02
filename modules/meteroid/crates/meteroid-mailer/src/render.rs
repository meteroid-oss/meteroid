//! Pure customer-email rendering: a fixed sailfish layout around one of the kind bodies, with
//! every string from the `EmailL10n` bundle of `layout.lang`. No I/O; the worker,
//! `PreviewEmail`, `SendTestEmail` and `ResendEmail` all go through [`render`].

use crate::errors::MailerServiceError;
use crate::l10n::{EmailL10N, email_l10n};
use crate::template::{
    AuthenticationRequiredContent, ButtonTemplate, CreditNoteIssuedContent, CustomBodyContent,
    EmailColors, HeaderTemplate, InvoicePaidContent, InvoiceReadyContent, LayoutTemplate,
    PaymentFailedContent, PaymentMethodRequestContent, PriceChangeNoticeContent, QuoteReadyContent,
    QuoteSignatureCodeContent, SpendLimitAlertContent, StatusBadge, SummaryBoxTemplate,
    SummaryHero, WalletNoticeContent, render_layout,
};
use chrono::{NaiveDate, NaiveDateTime};
use common_domain::l10n::long_date;
use sailfish::TemplateSimple;

pub use crate::template::{format_currency, format_major};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrandCtx {
    pub company_name: String,
    pub logo_url: Option<String>,
    pub brand_color: Option<String>,
    /// Explicit colour for white backgrounds; overrides `brand_color` in emails when set.
    pub brand_color_light: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntityFooterCtx {
    pub legal_name: String,
    pub address_lines: Vec<String>,
    pub vat_number: Option<String>,
    pub legal_number: Option<String>,
    pub powered_by: bool,
}

/// Account mails keep today's Meteroid footer; customer mails carry the entity's legal block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FooterCtx {
    Meteroid,
    Entity(EntityFooterCtx),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutCtx {
    /// A `common_domain::lang::SUPPORTED` locale; anything else reads `en-US`.
    pub lang: &'static str,
    pub brand: BrandCtx,
    pub footer: FooterCtx,
    /// Non-production tenant: a localized "test email" banner tops the card.
    pub test_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvoiceSummary {
    pub number: String,
    pub invoice_date: NaiveDate,
    pub due_date: NaiveDate,
    pub amount_minor: i64,
    pub currency: String,
    pub label: Option<String>,
}

/// The button under the body. A blank `label` takes the kind's default text
/// (`view-and-pay`, `update-payment-method`, `confirm-payment`, `view-credit-note`,
/// `view-and-sign-quote`, `pay-invoice` for custom bodies).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cta {
    pub label: String,
    pub url: String,
}

impl Cta {
    pub fn new(url: impl Into<String>) -> Self {
        Cta {
            label: String::new(),
            url: url.into(),
        }
    }
}

/// How the customer paid the previous provider, which says why a new payment method is needed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviousMethod {
    #[default]
    Card,
    PayPal,
    Invoice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    InvoiceReady {
        summary: InvoiceSummary,
        cta: Cta,
    },
    /// An issued invoice whose amount due was below the minimum charge: collected with the next.
    InvoiceCarried {
        summary: InvoiceSummary,
        cta: Cta,
    },
    InvoicePaid {
        summary: InvoiceSummary,
    },
    QuoteReady {
        quote_number: String,
        expires_at: Option<NaiveDate>,
        custom_message: Option<String>,
        cta: Cta,
    },
    /// A message in a quote's discussion; the link leads to the portal or the app.
    QuoteMessage {
        quote_number: String,
        customer_name: String,
        author_name: String,
        body: String,
        change_request: bool,
        cta: Cta,
    },
    /// The one-time code a signer enters before signing a quote.
    QuoteSignatureCode {
        quote_number: String,
        code: String,
        expires_in_minutes: u32,
    },
    /// Every party signed: the link leads to the signed quote in the portal.
    QuoteAccepted {
        quote_number: String,
        accepted_on: NaiveDate,
        cta: Cta,
    },
    /// To an account owner: a rollout waits for their decision on `accounts` of their accounts.
    RolloutReview {
        rollout_name: String,
        accounts: u32,
        /// Past it, the rollout decides: they stay where they are, or move when `accepts`.
        due_on: Option<NaiveDate>,
        accepts: bool,
        reminder: bool,
        cta: Cta,
    },
    /// To the quote's owner on the team: the customer accepted or declined it.
    QuoteOutcome {
        quote_number: String,
        customer_name: String,
        accepted: bool,
        reason: Option<String>,
        cta: Cta,
    },
    CreditNoteIssued {
        credit_note_number: String,
        invoice_number: Option<String>,
        amount_minor: i64,
        currency: String,
        cta: Option<Cta>,
    },
    /// No decline reason: providers only give free text, never shown to customers.
    PaymentFailed {
        summary: InvoiceSummary,
        cta: Cta,
    },
    AuthenticationRequired {
        summary: InvoiceSummary,
        cta: Cta,
    },
    /// The available balance fell below the customer's alert threshold.
    WalletBalanceLow {
        available_minor: i64,
        threshold_minor: i64,
        currency: String,
        /// Set when `currency` is a credit unit code.
        credit_unit: Option<EmailCreditUnit>,
        actions: WalletActions,
    },
    /// Usage charges reached a notification level of a spend limit; `level_pct >= 100` means
    /// the limit itself.
    SpendLimitAlert {
        level_pct: u32,
        used_minor: i64,
        amount_minor: i64,
        currency: String,
        resets_at: Option<NaiveDate>,
        /// The limit's owner wants usage to stop at it.
        stops_usage: bool,
    },
    /// An automatic top-up could not be charged; `suspended` when top-ups are now paused.
    AutoTopUpFailed {
        amount_minor: i64,
        currency: String,
        /// Set when `amount_minor` is credits of a unit (`currency` its code), not money.
        credit_unit: Option<EmailCreditUnit>,
        suspended: bool,
        /// Suspended because a top-up payment of `amount_minor` was refunded or disputed.
        payment_reversed: bool,
        actions: WalletActions,
    },
    /// A cancellation was recorded at `received_at` (UTC); `last_day` is the last day it runs.
    SubscriptionCancelled {
        plan_name: String,
        received_at: NaiveDateTime,
        last_day: NaiveDate,
    },
    /// A feature request answered: the operator's message, verbatim, and the features asked for.
    FeatureRequestResolved {
        accepted: bool,
        features: Vec<String>,
        message: String,
    },
    /// The card a subscription is charged on expires on `expires_on`; the link updates it.
    PaymentMethodExpiring {
        method: String,
        expires_on: NaiveDate,
        cta: Cta,
    },
    /// Billing moved from `previous_provider`: the customer adds a payment method by `update_by`.
    PaymentMethodRequested {
        previous_provider: String,
        update_by: Option<NaiveDate>,
        /// Set while billing hasn't moved yet: the email announces the move.
        moves_on: Option<NaiveDate>,
        /// The previous provider keeps the cards (merchant of record).
        merchant_of_record: bool,
        previous_method: PreviousMethod,
        stop_url: Option<String>,
        cta: Cta,
    },
    /// A subscription renewing (else ending) on `date`; fixed copy, the deadline stated as is.
    RenewalReminder {
        plan_name: String,
        date: NaiveDate,
        renews: bool,
        opt_out_deadline: Option<NaiveDate>,
        renewal_months: Option<u32>,
        uplift_percent: Option<String>,
    },
    /// A trial ending on `ends_on` (billing starts on it), with what follows it.
    TrialEnding {
        plan_name: String,
        ends_on: NaiveDate,
        follow_up: TrialFollowUp,
        cta: Cta,
    },
    /// A trial started with a payment method on file; `after_trial` is charged each `interval`
    /// from `ends_on`.
    TrialStarted {
        plan_name: String,
        starts_on: NaiveDate,
        ends_on: NaiveDate,
        after_trial: Option<TrialCharge>,
        interval: BillingInterval,
        cta: Cta,
    },
    /// A trial that did not convert ended on `ended_on`; `plan_name` is the plan the subscription
    /// is on now (the one it moved to when switched).
    TrialEnded {
        plan_name: String,
        ended_on: NaiveDate,
        outcome: TrialEndedOutcome,
        cta: Cta,
    },
    /// New prices from `effective_date`; monthly amounts before tax, recent vs on the new prices.
    PriceChangeNotice {
        plan_name: String,
        effective_date: NaiveDate,
        currency: String,
        current_monthly_minor: i64,
        new_monthly_minor: i64,
        /// A second step: from this date, this monthly amount.
        then: Option<(NaiveDate, i64)>,
        /// Each price that changes; with them, the amounts are recurring charges after discounts.
        lines: Vec<NoticeLine>,
        /// The billing period the amounts are of, in months.
        period_months: u32,
        /// Set when the change bills on another period: that one, in months.
        new_period_months: Option<u32>,
    },
    /// A change already noticed that will not happen: the prices stay.
    PriceChangeWithdrawn {
        plan_name: String,
        effective_date: NaiveDate,
    },
    /// `html_fragment` comes from `copy::to_html` only; it is inserted unescaped.
    Custom {
        html_fragment: String,
        summary: Option<InvoiceSummary>,
        cta: Option<Cta>,
        hedge: Option<String>,
    },
}

/// A price a notice states: today's and the new one, in major units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeLine {
    pub name: String,
    pub current: Option<rust_decimal::Decimal>,
    pub new: Option<rust_decimal::Decimal>,
    pub usage: bool,
}

/// What the customer may do about a prepaid-balance notice in the portal: the copy never asks for
/// an action the portal does not offer, and points to the merchant instead.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WalletActions {
    pub can_top_up: bool,
    pub can_manage_auto_top_up: bool,
}

/// An estimated amount, in minor units of `currency`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrialCharge {
    pub amount_minor: i64,
    pub currency: String,
}

/// What follows a trial's end, as the trial-ending email states it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrialFollowUp {
    /// Charged automatically to the payment method on file (`method`, e.g. "Visa •••• 4242").
    Charged {
        charge: Option<TrialCharge>,
        method: Option<String>,
    },
    /// Invoiced, payable within the customer's payment terms.
    Invoiced { charge: Option<TrialCharge> },
    /// Charged automatically, but no payment method is on file.
    NoPaymentMethod(TrialWithoutCard),
    /// The subscription ends with the trial.
    Ends,
    /// The subscription moves to `plan_name` when the trial ends.
    Switches { plan_name: String },
}

/// What a trial's end does without a payment method.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrialWithoutCard {
    /// The first invoice is issued and the subscription waits until it is paid.
    AwaitPayment,
    Cancel,
    Switch {
        plan_name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrialEndedOutcome {
    Cancelled,
    Switched,
    AwaitingPayment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingInterval {
    Month,
    Quarter,
    HalfYear,
    Year,
}

/// A credit unit as the customer reads it; its code is internal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailCreditUnit {
    pub name: String,
    pub plural_name: String,
    pub precision: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// The kind's localized subject; not available for `Body::Custom`.
    Fixed,
    Custom(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
    pub subject: String,
    pub body_html: String,
}

fn row(label: impl ToString, value: impl Into<String>) -> (String, String) {
    (label.to_string(), value.into())
}

fn button(cta: Cta, default_label: impl ToString, color: &str, lang: &str) -> ButtonTemplate {
    let label = if cta.label.trim().is_empty() {
        default_label.to_string()
    } else {
        cta.label
    };
    ButtonTemplate {
        label,
        url: cta.url,
        color: color.to_string(),
        font_family: crate::template::font_family(lang),
    }
}

fn sentences(lang: &str, first: &str, second: &str) -> String {
    format!("{first}{}{second}", common_domain::l10n::sentence_gap(lang))
}

fn hero(label: impl ToString, amount_minor: i64, currency: &str, lang: &str) -> SummaryHero {
    SummaryHero {
        label: label.to_string(),
        amount: format_currency(amount_minor, currency, lang),
        caption: None,
        status: None,
    }
}

/// A money amount, or an amount of a credit unit when one is given.
fn format_amount(
    amount_minor: i64,
    currency: &str,
    unit: Option<&EmailCreditUnit>,
    lang: &str,
) -> String {
    match unit {
        Some(unit) => crate::template::format_credit_units(amount_minor, unit),
        None => format_currency(amount_minor, currency, lang),
    }
}

/// The amount due as the headline, its due date under it.
fn amount_due_hero(l10n: &EmailL10N, lang: &str, s: &InvoiceSummary) -> SummaryHero {
    SummaryHero {
        caption: Some(l10n.due_on(long_date(lang, &s.due_date)).to_string()),
        ..hero(l10n.amount_due(), s.amount_minor, &s.currency, lang)
    }
}

/// An invoice summary: `hero` on top, then the invoice number and date.
fn invoice_box(
    l10n: &EmailL10N,
    lang: &str,
    s: &InvoiceSummary,
    hero: SummaryHero,
) -> SummaryBoxTemplate {
    SummaryBoxTemplate {
        hero: Some(hero),
        rows: vec![
            row(l10n.invoice_number(), s.number.clone()),
            row(l10n.invoice_date(), long_date(lang, &s.invoice_date)),
        ],
    }
}

/// The inbox preview line: the headline amount, its caption or status, the document number.
fn preview_line(summary: &SummaryBoxTemplate, number: &str) -> Option<String> {
    let hero = summary.hero.as_ref()?;
    let detail = hero
        .caption
        .as_deref()
        .or_else(|| hero.status.as_ref().map(|s| s.label.as_str()));
    let parts = [Some(hero.amount.as_str()), detail, Some(number)];
    Some(parts.into_iter().flatten().collect::<Vec<_>>().join(" · "))
}

/// Inline styles on the tags `copy::to_html` emits, for clients that drop `<style>`.
/// Text and variables are already escaped there, so a literal tag can only be markup.
/// A workflow's email to the team, in the Meteroid layout: its text as paragraphs, and a button
/// to the workflow when its page is known.
pub fn team_notice(
    subject: &str,
    message: &str,
    workflow_url: Option<String>,
) -> Result<String, MailerServiceError> {
    team_message(
        subject,
        message,
        workflow_url.map(|url| ("View the workflow".to_string(), url)),
        "A workflow of your Meteroid workspace sent this email.",
    )
}

/// A message to the workspace's team on the Meteroid layout: plain text, one button, and why
/// they received it.
pub fn team_message(
    subject: &str,
    message: &str,
    cta: Option<(String, String)>,
    hedge: &str,
) -> Result<String, MailerServiceError> {
    let content = CustomBodyContent {
        html_fragment: style_fragment(&crate::copy::plain_to_html(message)),
        summary: None,
        cta: cta.map(|(label, url)| ButtonTemplate {
            label,
            url,
            color: "#111318".to_string(),
            font_family: crate::template::font_family("en-US"),
        }),
        hedge: Some(hedge.to_string()),
    };
    Ok(LayoutTemplate::meteroid(subject.to_owned(), content).render_once()?)
}

fn style_fragment(html: &str) -> String {
    const BLOCK: &str = "margin:0 0 16px;font-size:15px;line-height:24px;color:#414651;";
    html.replace("<p>", &format!("<p style=\"{BLOCK}\">"))
        .replace("<ul>", &format!("<ul style=\"{BLOCK}padding:0 0 0 22px;\">"))
        .replace("<ol>", &format!("<ol style=\"{BLOCK}padding:0 0 0 22px;\">"))
        .replace("<ol start=", &format!("<ol style=\"{BLOCK}padding:0 0 0 22px;\" start="))
        .replace("<li>", "<li style=\"margin:0 0 4px;\">")
        .replace(
            "<blockquote>",
            "<blockquote style=\"margin:0 0 16px;padding:0 0 0 14px;border-left:3px solid #e2e4e9;color:#6b7079;\">",
        )
}

fn non_blank(label: &Option<String>) -> Option<String> {
    label
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
}

/// Pure, sync, no I/O.
pub fn render(
    layout: &LayoutCtx,
    subject: Subject,
    body: Body,
) -> Result<Rendered, MailerServiceError> {
    let lang = layout.lang;
    let l10n = email_l10n(lang);
    let company = layout.brand.company_name.as_str();
    let mut header = HeaderTemplate::from(&layout.brand);
    if layout.test_mode {
        header.test_notice = Some(l10n.test_mode_notice().to_string());
    }
    let color = EmailColors::for_brand(&layout.brand).button;
    let footer = &layout.footer;

    let (fixed_subject, body_html) = match body {
        Body::InvoiceReady { summary, cta } => {
            let summary_box = invoice_box(
                &l10n,
                lang,
                &summary,
                amount_due_hero(&l10n, lang, &summary),
            );
            let preheader = preview_line(&summary_box, &summary.number);
            let content = InvoiceReadyContent {
                heading: l10n.invoice_ready_heading().to_string(),
                label: non_blank(&summary.label),
                summary: summary_box,
                cta: button(cta, l10n.view_and_pay(), &color, lang),
            };
            let subject = l10n.invoice_ready_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::InvoiceCarried { summary, cta } => {
            let carried = SummaryHero {
                caption: Some(l10n.collected_with_next_invoice().to_string()),
                ..hero(
                    l10n.amount_carried(),
                    summary.amount_minor,
                    &summary.currency,
                    lang,
                )
            };
            let summary_box = invoice_box(&l10n, lang, &summary, carried);
            let preheader = preview_line(&summary_box, &summary.number);
            let content = InvoiceReadyContent {
                heading: l10n.invoice_ready_heading().to_string(),
                label: non_blank(&summary.label),
                summary: summary_box,
                cta: button(cta, l10n.view_invoice(), &color, lang),
            };
            let subject = l10n.invoice_ready_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::InvoicePaid { summary } => {
            let paid = SummaryHero {
                status: Some(StatusBadge::success(l10n.status_paid().to_string())),
                ..hero(
                    l10n.amount_paid(),
                    summary.amount_minor,
                    &summary.currency,
                    lang,
                )
            };
            let summary_box = invoice_box(&l10n, lang, &summary, paid);
            let preheader = preview_line(&summary_box, &summary.number);
            let content = InvoicePaidContent {
                heading: l10n.invoice_paid_heading().to_string(),
                label: non_blank(&summary.label),
                summary: summary_box,
            };
            let subject = l10n.invoice_paid_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::QuoteReady {
            quote_number,
            expires_at,
            custom_message,
            cta,
        } => {
            let mut rows = vec![row(l10n.quote_number(), quote_number.clone())];
            if let Some(expires_at) = expires_at {
                rows.push(row(l10n.valid_until(), long_date(lang, &expires_at)));
            }
            let content = QuoteReadyContent {
                heading: l10n.quote_ready_heading().to_string(),
                summary: SummaryBoxTemplate { hero: None, rows },
                custom_message: non_blank(&custom_message),
                cta: button(cta, l10n.view_and_sign_quote(), &color, lang),
            };
            let subject = l10n.quote_ready_subject(&quote_number, company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::QuoteMessage {
            quote_number,
            customer_name,
            author_name,
            body,
            change_request,
            cta,
        } => {
            let (heading, subject) = if change_request {
                (
                    l10n.quote_changes_requested_heading(&author_name, &quote_number),
                    l10n.quote_changes_requested_subject(&quote_number),
                )
            } else {
                (
                    l10n.quote_message_heading(&author_name, &quote_number),
                    l10n.quote_message_subject(&quote_number),
                )
            };
            let content = QuoteReadyContent {
                heading: heading.to_string(),
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: vec![
                        row(l10n.quote_number(), quote_number.clone()),
                        row(l10n.quote_customer(), customer_name),
                    ],
                },
                custom_message: non_blank(&Some(body)),
                cta: button(cta, l10n.view_quote(), &color, lang),
            };
            let subject = subject.to_string();
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::QuoteSignatureCode {
            quote_number,
            code,
            expires_in_minutes,
        } => {
            let content = QuoteSignatureCodeContent {
                heading: l10n.quote_signature_code_heading().to_string(),
                intro: l10n
                    .quote_signature_code_intro(
                        &quote_number,
                        company,
                        expires_in_minutes.to_string(),
                    )
                    .to_string(),
                code,
                ignore: l10n.quote_signature_code_ignore().to_string(),
            };
            let subject = l10n.quote_signature_code_subject(&quote_number).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::QuoteAccepted {
            quote_number,
            accepted_on,
            cta,
        } => {
            let content = QuoteReadyContent {
                heading: l10n.quote_accepted_heading().to_string(),
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: vec![
                        row(l10n.quote_number(), quote_number.clone()),
                        row(l10n.quote_seller(), company),
                        row(l10n.quote_accepted_on(), long_date(lang, &accepted_on)),
                    ],
                },
                custom_message: None,
                cta: button(cta, l10n.view_signed_quote(), &color, lang),
            };
            let subject = l10n
                .quote_accepted_subject(&quote_number, company)
                .to_string();
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::RolloutReview {
            rollout_name,
            accounts,
            due_on,
            accepts,
            reminder,
            cta,
        } => {
            let due = due_on.map(|d| long_date(lang, &d));
            let subject = match (&due, reminder) {
                (Some(due), true) => l10n
                    .rollout_review_reminder_subject(i64::from(accounts), &rollout_name, due)
                    .to_string(),
                _ => l10n
                    .rollout_review_subject(i64::from(accounts), &rollout_name)
                    .to_string(),
            };
            let intro = match (&due, accepts) {
                (None, _) => l10n.rollout_review_intro().to_string(),
                (Some(due), false) => l10n.rollout_review_intro_keep(due).to_string(),
                (Some(due), true) => l10n.rollout_review_intro_accept(due).to_string(),
            };
            let content = QuoteReadyContent {
                heading: subject.clone(),
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: [
                        Some(row(l10n.rollout_review_rollout(), rollout_name)),
                        Some(row(l10n.rollout_review_accounts(), accounts.to_string())),
                        due.map(|due| row(l10n.rollout_review_due(), due)),
                    ]
                    .into_iter()
                    .flatten()
                    .collect(),
                },
                custom_message: Some(intro),
                cta: button(cta, l10n.rollout_review_cta(), &color, lang),
            };
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::QuoteOutcome {
            quote_number,
            customer_name,
            accepted,
            reason,
            cta,
        } => {
            let subject = if accepted {
                l10n.quote_outcome_accepted_subject(&customer_name, &quote_number)
            } else {
                l10n.quote_outcome_declined_subject(&customer_name, &quote_number)
            }
            .to_string();
            let content = QuoteReadyContent {
                heading: subject.clone(),
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: vec![
                        row(l10n.quote_number(), quote_number.clone()),
                        row(l10n.quote_customer(), customer_name),
                    ],
                },
                custom_message: non_blank(&reason),
                cta: button(cta, l10n.view_quote(), &color, lang),
            };
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::CreditNoteIssued {
            credit_note_number,
            invoice_number,
            amount_minor,
            currency,
            cta,
        } => {
            let mut rows = vec![row(l10n.credit_note_number(), credit_note_number.clone())];
            if let Some(invoice_number) = non_blank(&invoice_number) {
                rows.push(row(l10n.invoice_number(), invoice_number));
            }
            let summary_box = SummaryBoxTemplate {
                hero: Some(hero(l10n.amount_credited(), amount_minor, &currency, lang)),
                rows,
            };
            let preheader = preview_line(&summary_box, &credit_note_number);
            let content = CreditNoteIssuedContent {
                heading: l10n.credit_note_issued_heading().to_string(),
                summary: summary_box,
                cta: cta.map(|cta| button(cta, l10n.view_credit_note(), &color, lang)),
            };
            let subject = l10n
                .credit_note_issued_subject(company, &credit_note_number)
                .to_string();
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::PaymentFailed { summary, cta } => {
            let failed = SummaryHero {
                status: Some(StatusBadge::danger(
                    l10n.status_payment_failed().to_string(),
                )),
                ..amount_due_hero(&l10n, lang, &summary)
            };
            let summary_box = invoice_box(&l10n, lang, &summary, failed);
            let preheader = preview_line(&summary_box, &summary.number);
            let content = PaymentFailedContent {
                heading: l10n.payment_failed_heading().to_string(),
                label: non_blank(&summary.label),
                intro: l10n.payment_failed_intro().to_string(),
                summary: summary_box,
                cta: button(cta, l10n.update_payment_method(), &color, lang),
            };
            let subject = l10n.payment_failed_subject(&summary.number).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::AuthenticationRequired { summary, cta } => {
            let amount = format_currency(summary.amount_minor, &summary.currency, lang);
            let pending = SummaryHero {
                status: Some(StatusBadge::warning(
                    l10n.status_action_required().to_string(),
                )),
                ..amount_due_hero(&l10n, lang, &summary)
            };
            let summary_box = invoice_box(&l10n, lang, &summary, pending);
            let preheader = preview_line(&summary_box, &summary.number);
            let content = AuthenticationRequiredContent {
                heading: l10n.authentication_required_heading().to_string(),
                label: non_blank(&summary.label),
                summary: summary_box,
                intro: l10n.authentication_required_intro(&amount).to_string(),
                cta: button(cta, l10n.confirm_payment(), &color, lang),
                hedge: l10n.already_paid_disregard().to_string(),
            };
            let subject = l10n
                .authentication_required_subject(&summary.number)
                .to_string();
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::PaymentMethodRequested {
            previous_provider,
            update_by,
            moves_on,
            merchant_of_record,
            previous_method,
            stop_url,
            cta,
        } => {
            let ask = match update_by {
                Some(date) => l10n
                    .payment_method_requested_by(long_date(lang, &date))
                    .to_string(),
                None => l10n.payment_method_requested_anytime().to_string(),
            };
            let heading = match update_by {
                Some(date) => l10n
                    .payment_method_requested_heading_by(long_date(lang, &date))
                    .to_string(),
                None => l10n.payment_method_requested_heading().to_string(),
            };
            let reason = match (merchant_of_record, previous_method) {
                (true, _) => l10n
                    .payment_method_moving_kept_cards(company, &previous_provider)
                    .to_string(),
                (false, PreviousMethod::Card) => l10n
                    .payment_method_moving_no_reuse(&previous_provider)
                    .to_string(),
                (false, PreviousMethod::PayPal) => l10n
                    .payment_method_moving_paypal(&previous_provider)
                    .to_string(),
                (false, PreviousMethod::Invoice) => {
                    l10n.payment_method_moving_invoice().to_string()
                }
            };
            let intro = match moves_on {
                Some(date) => format!(
                    "{} {reason}",
                    l10n.payment_method_moving_intro(
                        company,
                        long_date(lang, &date),
                        &previous_provider
                    )
                ),
                None => format!(
                    "{} {reason}",
                    l10n.payment_method_requested_intro(company, &previous_provider)
                ),
            };
            let content = PaymentMethodRequestContent {
                heading,
                intro,
                ask: ask.clone(),
                cta: button(cta, l10n.add_payment_method(), &color, lang),
                hedge: l10n.payment_method_link_hedge(company).to_string(),
                stop: stop_url.map(|url| (url, l10n.payment_method_stop().to_string())),
            };
            let subject = l10n.payment_method_requested_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, Some(ask), header, footer, &l10n, content)?,
            )
        }
        Body::WalletBalanceLow {
            available_minor,
            threshold_minor,
            currency,
            credit_unit,
            actions,
        } => {
            let threshold = format_amount(threshold_minor, &currency, credit_unit.as_ref(), lang);
            let summary_box = SummaryBoxTemplate {
                hero: Some(SummaryHero {
                    status: Some(StatusBadge::warning(l10n.status_low_balance().to_string())),
                    amount: format_amount(available_minor, &currency, credit_unit.as_ref(), lang),
                    ..hero(l10n.available_balance(), available_minor, &currency, lang)
                }),
                rows: vec![row(l10n.alert_threshold(), threshold.clone())],
            };
            let preheader = summary_box.hero.as_ref().map(|hero| hero.amount.clone());
            let intro = if actions.can_top_up {
                l10n.wallet_balance_low_intro(&threshold)
            } else {
                l10n.wallet_balance_low_intro_contact(&threshold, company)
            };
            let content = WalletNoticeContent {
                heading: l10n.wallet_balance_low_heading().to_string(),
                intro: intro.to_string(),
                summary: summary_box,
            };
            let subject = l10n.wallet_balance_low_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::SpendLimitAlert {
            level_pct,
            used_minor,
            amount_minor,
            currency,
            resets_at,
            stops_usage,
        } => {
            let reached = level_pct >= 100;
            let limit = format_amount(amount_minor, &currency, None, lang);
            let level = format!("{level_pct}%");
            let badge = if reached {
                StatusBadge::danger(l10n.status_spend_limit_reached().to_string())
            } else {
                StatusBadge::warning(l10n.status_spend_limit_alert().to_string())
            };
            let resets = resets_at.map(|date| long_date(lang, &date));
            let mut rows = vec![
                row(l10n.spend_limit_amount(), limit.clone()),
                row(l10n.notification_level(), level.clone()),
            ];
            if let Some(resets) = &resets {
                rows.push(row(l10n.spend_limit_resets(), resets.clone()));
            }
            let summary_box = SummaryBoxTemplate {
                hero: Some(SummaryHero {
                    status: Some(badge),
                    amount: format_amount(used_minor, &currency, None, lang),
                    ..hero(l10n.spend_limit_spend(), used_minor, &currency, lang)
                }),
                rows,
            };
            let preheader = summary_box.hero.as_ref().map(|hero| hero.amount.clone());
            let (heading, intro, subject) = if reached {
                (
                    l10n.spend_limit_reached_heading().to_string(),
                    l10n.spend_limit_reached_intro(&limit).to_string(),
                    l10n.spend_limit_reached_subject(company).to_string(),
                )
            } else {
                (
                    l10n.spend_limit_threshold_heading(&level).to_string(),
                    l10n.spend_limit_threshold_intro(&level, &limit).to_string(),
                    l10n.spend_limit_threshold_subject(company, &level)
                        .to_string(),
                )
            };
            let content = SpendLimitAlertContent {
                heading,
                intro,
                summary: summary_box,
                note: match (stops_usage, reached, resets.as_deref()) {
                    (false, _, _) => l10n.spend_limit_notify_only().to_string(),
                    (true, false, Some(date)) => l10n.spend_limit_stops_ahead(date).to_string(),
                    (true, false, None) => l10n.spend_limit_stops_ahead_open().to_string(),
                    (true, true, Some(date)) => l10n.spend_limit_stops_now(date).to_string(),
                    (true, true, None) => l10n.spend_limit_stops_now_open().to_string(),
                },
            };
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::AutoTopUpFailed {
            amount_minor,
            currency,
            credit_unit,
            suspended,
            payment_reversed,
            actions,
        } => {
            let reversed = suspended && payment_reversed;
            let amount = format_amount(amount_minor, &currency, credit_unit.as_ref(), lang);
            let status = if suspended {
                StatusBadge::danger(l10n.status_paused().to_string())
            } else {
                StatusBadge::danger(l10n.status_payment_failed().to_string())
            };
            let summary_box = SummaryBoxTemplate {
                hero: Some(SummaryHero {
                    status: Some(status),
                    amount: amount.clone(),
                    ..hero(
                        if reversed {
                            l10n.reversed_payment_amount()
                        } else {
                            l10n.top_up_amount()
                        },
                        amount_minor,
                        &currency,
                        lang,
                    )
                }),
                rows: vec![],
            };
            let preheader = summary_box.hero.as_ref().map(|hero| hero.amount.clone());
            let (heading, intro, subject) = if suspended {
                (
                    l10n.auto_top_up_suspended_heading().to_string(),
                    match (reversed, actions.can_manage_auto_top_up) {
                        (true, true) => l10n.auto_top_up_reversed_intro(&amount),
                        (true, false) => l10n.auto_top_up_reversed_intro_contact(&amount, company),
                        (false, true) => l10n.auto_top_up_suspended_intro(&amount),
                        (false, false) => {
                            l10n.auto_top_up_suspended_intro_contact(&amount, company)
                        }
                    }
                    .to_string(),
                    l10n.auto_top_up_suspended_subject(company).to_string(),
                )
            } else {
                (
                    l10n.auto_top_up_failed_heading().to_string(),
                    if actions.can_top_up {
                        l10n.auto_top_up_failed_intro(&amount)
                    } else {
                        l10n.auto_top_up_failed_intro_contact(&amount, company)
                    }
                    .to_string(),
                    l10n.auto_top_up_failed_subject(company).to_string(),
                )
            };
            let content = WalletNoticeContent {
                heading,
                intro,
                summary: summary_box,
            };
            (
                subject.clone(),
                render_layout(lang, subject, preheader, header, footer, &l10n, content)?,
            )
        }
        Body::PaymentMethodExpiring {
            method,
            expires_on,
            cta,
        } => {
            let date = long_date(lang, &expires_on);
            let intro = l10n
                .payment_method_expiring_intro(&method, &date)
                .to_string();
            let content = PaymentFailedContent {
                heading: l10n.payment_method_expiring_heading().to_string(),
                label: None,
                intro: intro.clone(),
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: vec![
                        row(l10n.payment_method_label(), method.clone()),
                        row(l10n.payment_method_expires(), date.clone()),
                    ],
                },
                cta: button(cta, l10n.update_card(), &color, lang),
            };
            let subject = l10n.payment_method_expiring_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, Some(intro), header, footer, &l10n, content)?,
            )
        }
        Body::SubscriptionCancelled {
            plan_name,
            received_at,
            last_day,
        } => {
            // The email states the time in UTC.
            let received = l10n.cancellation_received_at(
                long_date(
                    lang,
                    &common_domain::timezone::Timezone::UTC.day_of(received_at.and_utc()),
                ),
                received_at.format("%H:%M").to_string(),
            );
            let content = WalletNoticeContent {
                heading: l10n.subscription_cancelled_heading().to_string(),
                intro: l10n.subscription_cancelled_intro(&plan_name).to_string(),
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: vec![
                        row(l10n.cancellation_received(), received.to_string()),
                        row(l10n.last_day_of_service(), long_date(lang, &last_day)),
                    ],
                },
            };
            let subject = l10n.subscription_cancelled_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::FeatureRequestResolved {
            accepted,
            features,
            message,
        } => {
            let content = WalletNoticeContent {
                heading: if accepted {
                    l10n.feature_request_accepted_heading().to_string()
                } else {
                    l10n.feature_request_declined_heading().to_string()
                },
                intro: message,
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: vec![
                        row(l10n.feature_request_features(), features.join(", ")),
                        row(
                            l10n.feature_request_status(),
                            if accepted {
                                l10n.feature_request_status_accepted().to_string()
                            } else {
                                l10n.feature_request_status_declined().to_string()
                            },
                        ),
                    ],
                },
            };
            let subject = l10n.feature_request_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::RenewalReminder {
            plan_name,
            date,
            renews,
            opt_out_deadline,
            renewal_months,
            uplift_percent,
        } => {
            let when = long_date(lang, &date);
            let mut rows = vec![if renews {
                row(l10n.renewal_reminder_renews_on(), when.clone())
            } else {
                row(l10n.renewal_reminder_ends_on(), when.clone())
            }];
            if let Some(next_end) = renewal_months
                .filter(|_| renews)
                .and_then(|months| date.checked_add_months(chrono::Months::new(months)))
            {
                rows.push(row(
                    l10n.renewal_reminder_next_term_ends(),
                    long_date(lang, &next_end),
                ));
            }
            if let Some(percent) = uplift_percent.filter(|_| renews) {
                rows.push(row(
                    l10n.renewal_reminder_price_change(),
                    l10n.renewal_reminder_uplift(&percent).to_string(),
                ));
            }
            if let Some(deadline) = opt_out_deadline.filter(|_| renews) {
                rows.push(row(
                    l10n.renewal_reminder_opt_out_by(),
                    long_date(lang, &deadline),
                ));
            }
            let (heading, intro, subject) = if renews {
                (
                    l10n.renewal_reminder_renewing_heading().to_string(),
                    l10n.renewal_reminder_renewing_intro(&plan_name, &when)
                        .to_string(),
                    l10n.renewal_reminder_renewing_subject(company).to_string(),
                )
            } else {
                (
                    l10n.renewal_reminder_ending_heading().to_string(),
                    l10n.renewal_reminder_ending_intro(&plan_name, &when)
                        .to_string(),
                    l10n.renewal_reminder_ending_subject(company).to_string(),
                )
            };
            let content = WalletNoticeContent {
                heading,
                intro,
                summary: SummaryBoxTemplate { hero: None, rows },
            };
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::TrialEnding {
            plan_name,
            ends_on,
            follow_up,
            cta,
        } => {
            let date = long_date(lang, &ends_on);
            let fixed = l10n.trial_ending_subject(company, &date).to_string();
            let ends = matches!(follow_up, TrialFollowUp::Ends);
            let mut rows = vec![
                row(l10n.trial_plan(), plan_name.clone()),
                row(l10n.trial_ends_on(), date.clone()),
            ];
            let charge_hero = |label: String, caption: String, charge: &TrialCharge| SummaryHero {
                caption: Some(caption),
                ..hero(label, charge.amount_minor, &charge.currency, lang)
            };
            let (intro, hero) = match follow_up {
                TrialFollowUp::NoPaymentMethod(without_card) => {
                    let consequence = match without_card {
                        TrialWithoutCard::AwaitPayment => {
                            l10n.trial_ending_no_method_await().to_string()
                        }
                        TrialWithoutCard::Cancel => {
                            l10n.trial_ending_no_method_cancel(&date).to_string()
                        }
                        TrialWithoutCard::Switch { plan_name: next } => {
                            l10n.trial_ending_no_method_switch(&next, &date).to_string()
                        }
                    };
                    let intro = sentences(
                        lang,
                        &l10n.trial_ending_no_method_intro(&plan_name, &date),
                        &consequence,
                    );
                    let content = PaymentMethodRequestContent {
                        heading: l10n.trial_ending_no_method_heading().to_string(),
                        intro: intro.clone(),
                        ask: l10n
                            .trial_ending_no_method_ask(&date, &plan_name)
                            .to_string(),
                        cta: button(cta, l10n.add_payment_method(), &color, lang),
                        hedge: l10n.payment_method_link_hedge(company).to_string(),
                        stop: None,
                    };
                    let html = render_layout(
                        lang,
                        fixed.clone(),
                        Some(intro),
                        header,
                        footer,
                        &l10n,
                        content,
                    )?;
                    return Ok(Rendered {
                        subject: match subject {
                            Subject::Custom(s) => s,
                            Subject::Fixed => fixed,
                        },
                        body_html: html,
                    });
                }
                TrialFollowUp::Charged { charge, method } => {
                    if let Some(method) = method {
                        rows.push(row(l10n.payment_method_label(), method));
                    }
                    match charge {
                        Some(charge) => {
                            let amount =
                                format_currency(charge.amount_minor, &charge.currency, lang);
                            (
                                l10n.trial_ending_charged_intro(&plan_name, &date, &amount)
                                    .to_string(),
                                Some(charge_hero(
                                    l10n.trial_first_payment().to_string(),
                                    l10n.trial_charged_on(&date).to_string(),
                                    &charge,
                                )),
                            )
                        }
                        None => (
                            l10n.trial_ending_charged_intro_no_amount(&plan_name, &date)
                                .to_string(),
                            None,
                        ),
                    }
                }
                TrialFollowUp::Invoiced { charge } => match charge {
                    Some(charge) => {
                        let amount = format_currency(charge.amount_minor, &charge.currency, lang);
                        (
                            l10n.trial_ending_invoiced_intro(&plan_name, &date, &amount)
                                .to_string(),
                            Some(charge_hero(
                                l10n.trial_first_invoice().to_string(),
                                l10n.trial_invoiced_on(&date).to_string(),
                                &charge,
                            )),
                        )
                    }
                    None => (
                        l10n.trial_ending_invoiced_intro_no_amount(&plan_name, &date)
                            .to_string(),
                        None,
                    ),
                },
                TrialFollowUp::Ends => (
                    l10n.trial_ending_ends_intro(&plan_name, &date).to_string(),
                    None,
                ),
                TrialFollowUp::Switches { plan_name: next } => {
                    rows.push(row(l10n.trial_next_plan(), next.clone()));
                    (
                        l10n.trial_ending_switches_intro(&plan_name, &date, &next)
                            .to_string(),
                        None,
                    )
                }
            };
            let content = PaymentFailedContent {
                heading: l10n.trial_ending_heading().to_string(),
                label: None,
                intro: if ends {
                    intro.clone()
                } else {
                    sentences(lang, &intro, &l10n.trial_manage_before(&date))
                },
                summary: SummaryBoxTemplate { hero, rows },
                cta: if ends {
                    button(cta, l10n.view_plans(), &color, lang)
                } else {
                    button(cta, l10n.manage_subscription(), &color, lang)
                },
            };
            (
                fixed.clone(),
                render_layout(lang, fixed, Some(intro), header, footer, &l10n, content)?,
            )
        }
        Body::TrialStarted {
            plan_name,
            starts_on,
            ends_on,
            after_trial,
            interval,
            cta,
        } => {
            let date = long_date(lang, &ends_on);
            let every = match interval {
                BillingInterval::Month => l10n.trial_per_month(),
                BillingInterval::Quarter => l10n.trial_per_quarter(),
                BillingInterval::HalfYear => l10n.trial_per_half_year(),
                BillingInterval::Year => l10n.trial_per_year(),
            }
            .to_string();
            let (intro, hero) = match after_trial {
                Some(charge) => {
                    let amount = format_currency(charge.amount_minor, &charge.currency, lang);
                    (
                        l10n.trial_started_intro(&plan_name, &date, &amount, &every)
                            .to_string(),
                        Some(SummaryHero {
                            caption: Some(l10n.trial_charged_from(&every, &date).to_string()),
                            ..hero(
                                l10n.trial_after_trial(),
                                charge.amount_minor,
                                &charge.currency,
                                lang,
                            )
                        }),
                    )
                }
                None => (
                    l10n.trial_started_intro_no_amount(&plan_name, &date)
                        .to_string(),
                    None,
                ),
            };
            let content = PaymentFailedContent {
                heading: l10n.trial_started_heading().to_string(),
                label: None,
                intro: sentences(lang, &intro, &l10n.trial_manage_before(&date)),
                summary: SummaryBoxTemplate {
                    hero,
                    rows: vec![
                        row(l10n.trial_plan(), plan_name.clone()),
                        row(l10n.trial_starts_on(), long_date(lang, &starts_on)),
                        row(l10n.trial_ends_on(), date.clone()),
                    ],
                },
                cta: button(cta, l10n.manage_subscription(), &color, lang),
            };
            let subject = l10n.trial_started_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, Some(intro), header, footer, &l10n, content)?,
            )
        }
        Body::TrialEnded {
            plan_name,
            ended_on,
            outcome,
            cta,
        } => {
            let date = long_date(lang, &ended_on);
            let (intro, button_label) = match outcome {
                TrialEndedOutcome::Cancelled => (
                    l10n.trial_ended_cancelled_intro(&plan_name, &date),
                    l10n.view_plans(),
                ),
                TrialEndedOutcome::Switched => (
                    l10n.trial_ended_switched_intro(&date, &plan_name),
                    l10n.view_plans(),
                ),
                TrialEndedOutcome::AwaitingPayment => (
                    l10n.trial_ended_awaiting_payment_intro(&plan_name, &date),
                    l10n.add_payment_method(),
                ),
            };
            let intro = intro.to_string();
            let content = PaymentFailedContent {
                heading: l10n.trial_ended_heading().to_string(),
                label: None,
                intro: intro.clone(),
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: vec![
                        row(l10n.trial_plan(), plan_name.clone()),
                        row(l10n.trial_ended_on(), date.clone()),
                    ],
                },
                cta: button(cta, button_label, &color, lang),
            };
            let subject = l10n.trial_ended_subject(company).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, Some(intro), header, footer, &l10n, content)?,
            )
        }
        Body::PriceChangeNotice {
            plan_name,
            effective_date,
            currency,
            current_monthly_minor,
            new_monthly_minor,
            then,
            lines,
            period_months,
            new_period_months,
        } => {
            let when = long_date(lang, &effective_date);
            let price = |amount: Option<rust_decimal::Decimal>| {
                amount.map_or_else(|| "—".to_string(), |a| format_major(a, &currency))
            };
            let priced: Vec<_> = lines
                .iter()
                .map(|line| {
                    let name = if line.usage {
                        l10n.price_change_notice_per_unit(&line.name).to_string()
                    } else {
                        line.name.clone()
                    };
                    row(
                        name,
                        format!("{} → {}", price(line.current), price(line.new)),
                    )
                })
                .collect();
            // Billing periods are a month, a quarter, a half-year or a year.
            let every = |months: u32| match months {
                1 => Some(l10n.price_change_notice_period_month().to_string()),
                3 => Some(l10n.price_change_notice_period_quarter().to_string()),
                6 => Some(l10n.price_change_notice_period_half_year().to_string()),
                12 => Some(l10n.price_change_notice_period_year().to_string()),
                _ => None,
            };
            let billing = new_period_months
                .filter(|months| *months != period_months)
                .and_then(|months| Some((every(months)?, every(period_months)?)))
                .map(|(to, from)| {
                    row(
                        l10n.price_change_notice_billing(),
                        l10n.price_change_notice_billing_change(&to, &from)
                            .to_string(),
                    )
                });
            let later = then.map(|(date, minor)| {
                row(
                    l10n.price_change_notice_from(long_date(lang, &date)),
                    format_currency(minor, &currency, lang),
                )
            });
            let content = PriceChangeNoticeContent {
                heading: l10n.price_change_notice_heading().to_string(),
                intro: l10n
                    .price_change_notice_intro(&when, &plan_name)
                    .to_string(),
                caption: match (lines.is_empty(), period_months) {
                    (true, _) => l10n.price_change_notice_caption().to_string(),
                    (false, 3) => l10n.price_change_notice_caption_quarter().to_string(),
                    (false, 6) => l10n.price_change_notice_caption_half_year().to_string(),
                    (false, 12) => l10n.price_change_notice_caption_year().to_string(),
                    (false, _) => l10n.price_change_notice_caption_recurring().to_string(),
                },
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: priced
                        .into_iter()
                        .chain(vec![
                            row(
                                l10n.price_change_notice_today(),
                                format_currency(current_monthly_minor, &currency, lang),
                            ),
                            row(
                                l10n.price_change_notice_from(&when),
                                format_currency(new_monthly_minor, &currency, lang),
                            ),
                        ])
                        .chain(later)
                        .chain(billing)
                        .collect(),
                },
                note: l10n.price_change_notice_questions().to_string(),
            };
            let subject = l10n.price_change_notice_subject(company, &when).to_string();
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::PriceChangeWithdrawn {
            plan_name,
            effective_date,
        } => {
            let when = long_date(lang, &effective_date);
            let content = PriceChangeNoticeContent {
                heading: l10n.price_change_withdrawn_heading().to_string(),
                intro: l10n
                    .price_change_withdrawn_intro(&when, &plan_name)
                    .to_string(),
                caption: l10n.price_change_withdrawn_caption().to_string(),
                summary: SummaryBoxTemplate {
                    hero: None,
                    rows: vec![
                        row(l10n.price_change_withdrawn_plan(), plan_name.clone()),
                        row(
                            l10n.price_change_withdrawn_prices(),
                            l10n.price_change_withdrawn_unchanged().to_string(),
                        ),
                    ],
                },
                note: l10n.price_change_notice_questions().to_string(),
            };
            let subject = l10n
                .price_change_withdrawn_subject(company, &when)
                .to_string();
            (
                subject.clone(),
                render_layout(lang, subject, None, header, footer, &l10n, content)?,
            )
        }
        Body::Custom {
            html_fragment,
            summary,
            cta,
            hedge,
        } => {
            let Subject::Custom(subject) = &subject else {
                return Err(MailerServiceError::InvalidContent(
                    "a custom body needs a custom subject".to_string(),
                ));
            };
            // No preheader: the operator's first lines are the better inbox preview.
            let content = CustomBodyContent {
                html_fragment: style_fragment(&html_fragment),
                summary: summary.map(|s| SummaryBoxTemplate {
                    hero: Some(amount_due_hero(&l10n, lang, &s)),
                    rows: vec![row(l10n.invoice_number(), s.number)],
                }),
                cta: cta.map(|cta| button(cta, l10n.pay_invoice(), &color, lang)),
                hedge: non_blank(&hedge),
            };
            return Ok(Rendered {
                subject: subject.clone(),
                body_html: render_layout(
                    lang,
                    subject.clone(),
                    None,
                    header,
                    footer,
                    &l10n,
                    content,
                )?,
            });
        }
    };

    let subject = match subject {
        Subject::Custom(s) => s,
        Subject::Fixed => fixed_subject,
    };
    Ok(Rendered { subject, body_html })
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::lang::SUPPORTED;
    use common_domain::timezone::UtcDay;

    /// What sailfish emits for `<%= %>`.
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#039;")
    }

    fn summary() -> InvoiceSummary {
        InvoiceSummary {
            number: "INV-2026-0042".into(),
            invoice_date: NaiveDate::from_ymd_opt(2026, 3, 1).unwrap(),
            due_date: NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(),
            amount_minor: 120_000,
            currency: "EUR".into(),
            label: Some("Scale plan".into()),
        }
    }

    fn entity_footer() -> EntityFooterCtx {
        EntityFooterCtx {
            legal_name: "Acme SAS".into(),
            address_lines: vec!["1 rue de la Paix".into(), "75002 Paris".into()],
            vat_number: Some("FR12345678901".into()),
            legal_number: Some("123 456 789 RCS Paris".into()),
            powered_by: true,
        }
    }

    fn layout(lang: &'static str) -> LayoutCtx {
        LayoutCtx {
            lang,
            brand: BrandCtx {
                company_name: "Acme".into(),
                logo_url: Some("https://cdn.example/logo.png".into()),
                brand_color: Some("#1a2b3c".into()),
                brand_color_light: None,
            },
            footer: FooterCtx::Entity(entity_footer()),
            test_mode: false,
        }
    }

    fn wallet_actions(self_serve: bool) -> WalletActions {
        WalletActions {
            can_top_up: self_serve,
            can_manage_auto_top_up: self_serve,
        }
    }

    #[test]
    fn a_wallet_notice_asks_only_for_what_the_portal_offers() {
        let low = |actions: WalletActions| {
            render(
                &layout("en-US"),
                Subject::Fixed,
                Body::WalletBalanceLow {
                    available_minor: 4_250,
                    threshold_minor: 10_000,
                    currency: "EUR".into(),
                    credit_unit: None,
                    actions,
                },
            )
            .unwrap()
            .body_html
        };
        let self_serve = low(wallet_actions(true));
        assert!(
            self_serve.contains("Add credit to keep your usage covered."),
            "{self_serve}"
        );
        let contact = low(wallet_actions(false));
        assert!(contact.contains("Contact Acme to add credit."), "{contact}");
        assert!(!contact.contains("class=\"button\""), "no link: {contact}");

        let suspended = |actions: WalletActions| {
            render(
                &layout("en-US"),
                Subject::Fixed,
                Body::AutoTopUpFailed {
                    amount_minor: 50_000,
                    currency: "EUR".into(),
                    credit_unit: None,
                    suspended: true,
                    payment_reversed: false,
                    actions,
                },
            )
            .unwrap()
            .body_html
        };
        assert!(suspended(wallet_actions(true)).contains("top-up settings to resume it"));
        let contact = suspended(wallet_actions(false));
        assert!(contact.contains("Contact Acme to resume it."), "{contact}");
        assert!(!contact.contains("top-up settings"), "{contact}");

        // A suspension after a charge-back names the reversed payment, not the rule's top-up.
        let reversed = render(
            &layout("fr-FR"),
            Subject::Fixed,
            Body::AutoTopUpFailed {
                amount_minor: 5_000,
                currency: "EUR".into(),
                credit_unit: None,
                suspended: true,
                payment_reversed: true,
                actions: wallet_actions(true),
            },
        )
        .unwrap()
        .body_html;
        assert!(
            reversed.contains("car 50,00\u{a0}€ d&#039;un paiement de recharge"),
            "the amount reversed: {reversed}"
        );
        assert!(reversed.contains("remboursés ou contestés"), "{reversed}");
        assert!(
            !reversed.contains("Votre recharge automatique de"),
            "{reversed}"
        );
    }

    fn bodies() -> Vec<(&'static str, Body)> {
        vec![
            (
                "invoice_ready",
                Body::InvoiceReady {
                    summary: summary(),
                    cta: Cta::new("https://pay.example/inv"),
                },
            ),
            ("invoice_paid", Body::InvoicePaid { summary: summary() }),
            (
                "quote_ready",
                Body::QuoteReady {
                    quote_number: "Q-7".into(),
                    expires_at: Some(NaiveDate::from_ymd_opt(2026, 4, 15).unwrap()),
                    custom_message: Some("Looking forward".into()),
                    cta: Cta::new("https://portal.example/q"),
                },
            ),
            (
                "quote_accepted",
                Body::QuoteAccepted {
                    quote_number: "Q-7".into(),
                    accepted_on: NaiveDate::from_ymd_opt(2026, 4, 2).unwrap(),
                    cta: Cta::new("https://portal.example/q"),
                },
            ),
            (
                "quote_outcome",
                Body::QuoteOutcome {
                    quote_number: "Q-7".into(),
                    customer_name: "Globex".into(),
                    accepted: false,
                    reason: Some("Over budget".into()),
                    cta: Cta::new("https://app.example/quotes/q"),
                },
            ),
            (
                "quote_message",
                Body::QuoteMessage {
                    quote_number: "Q-7".into(),
                    customer_name: "Globex".into(),
                    author_name: "Jane".into(),
                    body: "Could the seats start at 20?".into(),
                    change_request: true,
                    cta: Cta::new("https://portal.example/q"),
                },
            ),
            (
                "credit_note_issued",
                Body::CreditNoteIssued {
                    credit_note_number: "CN-3".into(),
                    invoice_number: Some("INV-2026-0042".into()),
                    amount_minor: 5_000,
                    currency: "EUR".into(),
                    cta: Some(Cta::new("https://portal.example/cn")),
                },
            ),
            (
                "payment_failed",
                Body::PaymentFailed {
                    summary: summary(),
                    cta: Cta::new("https://pay.example/retry"),
                },
            ),
            (
                "authentication_required",
                Body::AuthenticationRequired {
                    summary: summary(),
                    cta: Cta::new("https://pay.example/3ds"),
                },
            ),
            (
                "payment_method_requested",
                Body::PaymentMethodRequested {
                    previous_provider: "Lemon Squeezy".into(),
                    update_by: NaiveDate::from_ymd_opt(2027, 3, 1),
                    moves_on: NaiveDate::from_ymd_opt(2027, 3, 1),
                    merchant_of_record: true,
                    previous_method: PreviousMethod::Card,
                    stop_url: Some("https://app.example/migration/reminders/stop/t".into()),
                    cta: Cta::new("https://portal.example/customer"),
                },
            ),
            (
                "wallet_balance_low",
                Body::WalletBalanceLow {
                    available_minor: 4_250,
                    threshold_minor: 10_000,
                    currency: "EUR".into(),
                    credit_unit: None,
                    actions: wallet_actions(true),
                },
            ),
            (
                "spend_limit_threshold",
                Body::SpendLimitAlert {
                    level_pct: 80,
                    used_minor: 80_000,
                    amount_minor: 100_000,
                    currency: "EUR".into(),
                    resets_at: Some(NaiveDate::from_ymd_opt(2026, 4, 1).unwrap()),
                    stops_usage: false,
                },
            ),
            (
                "spend_limit_reached",
                Body::SpendLimitAlert {
                    level_pct: 100,
                    used_minor: 100_000,
                    amount_minor: 100_000,
                    currency: "EUR".into(),
                    resets_at: Some(NaiveDate::from_ymd_opt(2026, 4, 1).unwrap()),
                    stops_usage: true,
                },
            ),
            (
                "auto_top_up_failed",
                Body::AutoTopUpFailed {
                    amount_minor: 50_000,
                    currency: "EUR".into(),
                    credit_unit: None,
                    suspended: false,
                    payment_reversed: false,
                    actions: wallet_actions(true),
                },
            ),
            (
                "auto_top_up_suspended",
                Body::AutoTopUpFailed {
                    amount_minor: 50_000,
                    currency: "EUR".into(),
                    credit_unit: None,
                    suspended: true,
                    payment_reversed: false,
                    actions: wallet_actions(false),
                },
            ),
            (
                "auto_top_up_reversed",
                Body::AutoTopUpFailed {
                    amount_minor: 5_000,
                    currency: "EUR".into(),
                    credit_unit: None,
                    suspended: true,
                    payment_reversed: true,
                    actions: wallet_actions(true),
                },
            ),
            ("subscription_cancelled", subscription_cancelled()),
            (
                "feature_request_resolved",
                Body::FeatureRequestResolved {
                    accepted: true,
                    features: vec!["SSO".into(), "Seats".into()],
                    message: "SSO is on for your account, with 25 seats until March.".into(),
                },
            ),
            (
                "payment_method_expiring",
                Body::PaymentMethodExpiring {
                    method: "Visa •••• 4242".into(),
                    expires_on: NaiveDate::from_ymd_opt(2027, 3, 31).unwrap(),
                    cta: Cta::new("https://portal.example/customer?page=settings"),
                },
            ),
            (
                "renewal_reminder",
                Body::RenewalReminder {
                    plan_name: "Scale".into(),
                    date: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
                    renews: true,
                    opt_out_deadline: NaiveDate::from_ymd_opt(2026, 11, 1),
                    renewal_months: Some(12),
                    uplift_percent: Some("5".into()),
                },
            ),
            (
                "renewal_reminder_ending",
                Body::RenewalReminder {
                    plan_name: "Scale".into(),
                    date: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
                    renews: false,
                    opt_out_deadline: None,
                    renewal_months: None,
                    uplift_percent: None,
                },
            ),
            (
                "trial_ending_charged",
                trial_ending(TrialFollowUp::Charged {
                    charge: Some(trial_charge()),
                    method: Some("Visa •••• 4242".into()),
                }),
            ),
            (
                "trial_ending_invoiced",
                trial_ending(TrialFollowUp::Invoiced {
                    charge: Some(trial_charge()),
                }),
            ),
            (
                "trial_ending_no_method",
                trial_ending(TrialFollowUp::NoPaymentMethod(TrialWithoutCard::Switch {
                    plan_name: "Free".into(),
                })),
            ),
            ("trial_ending_ends", trial_ending(TrialFollowUp::Ends)),
            (
                "trial_started",
                Body::TrialStarted {
                    plan_name: "Scale".into(),
                    starts_on: NaiveDate::from_ymd_opt(2026, 11, 27).unwrap(),
                    ends_on: NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(),
                    after_trial: Some(trial_charge()),
                    interval: BillingInterval::Month,
                    cta: Cta::new("https://portal.example/customer?page=subscriptions"),
                },
            ),
            (
                "trial_ended",
                Body::TrialEnded {
                    plan_name: "Scale".into(),
                    ended_on: NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(),
                    outcome: TrialEndedOutcome::AwaitingPayment,
                    cta: Cta::new("https://portal.example/customer?page=subscriptions"),
                },
            ),
            (
                "trial_ended_cancelled",
                Body::TrialEnded {
                    plan_name: "Scale".into(),
                    ended_on: NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(),
                    outcome: TrialEndedOutcome::Cancelled,
                    cta: Cta::new("https://portal.example/customer"),
                },
            ),
            ("price_change_notice", price_change_notice()),
        ]
    }

    fn trial_charge() -> TrialCharge {
        TrialCharge {
            amount_minor: 4_900,
            currency: "EUR".into(),
        }
    }

    fn trial_ending(follow_up: TrialFollowUp) -> Body {
        Body::TrialEnding {
            plan_name: "Scale".into(),
            ends_on: NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(),
            follow_up,
            cta: Cta::new("https://portal.example/customer?page=subscriptions"),
        }
    }

    fn price_change_notice() -> Body {
        Body::PriceChangeNotice {
            plan_name: "Scale".into(),
            effective_date: NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(),
            currency: "EUR".into(),
            current_monthly_minor: 120_000,
            new_monthly_minor: 132_500,
            then: None,
            lines: vec![NoticeLine {
                name: "Platform".into(),
                current: Some(rust_decimal::Decimal::new(99, 0)),
                new: Some(rust_decimal::Decimal::new(119, 0)),
                usage: false,
            }],
            period_months: 1,
            new_period_months: None,
        }
    }

    fn subscription_cancelled() -> Body {
        Body::SubscriptionCancelled {
            plan_name: "Scale".into(),
            received_at: NaiveDate::from_ymd_opt(2026, 3, 12)
                .unwrap()
                .utc_and_hms_opt(14, 5, 0)
                .unwrap(),
            last_day: NaiveDate::from_ymd_opt(2026, 3, 31).unwrap(),
        }
    }

    #[test]
    fn a_renewal_reminder_states_the_deadline_and_the_next_term() {
        let lang = "en-US";
        let l10n = email_l10n(lang);
        let body = bodies()
            .into_iter()
            .find(|(kind, _)| *kind == "renewal_reminder")
            .map(|(_, body)| body)
            .unwrap();
        let html = render(&layout(lang), Subject::Fixed, body)
            .unwrap()
            .body_html;
        assert!(
            html.contains(&esc(&l10n.renewal_reminder_opt_out_by())),
            "deadline label"
        );
        assert!(html.contains(&long_date(
            lang,
            &NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()
        )));
        assert!(html.contains(&long_date(
            lang,
            &NaiveDate::from_ymd_opt(2027, 12, 1).unwrap()
        )));
        assert!(html.contains("+5 %"), "uplift");
    }

    #[test]
    fn every_kind_renders_in_every_locale() {
        for lang in SUPPORTED {
            let l10n = email_l10n(lang);
            let html_lang = format!("<html lang=\"{}\">", crate::template::html_lang(lang));
            for (kind, body) in bodies() {
                let rendered = render(&layout(lang), Subject::Fixed, body).unwrap();
                let ctx = format!("{lang}/{kind}");
                let html = &rendered.body_html;
                assert!(html.starts_with(&html_lang), "{ctx}: {}", &html[..40]);
                assert!(!rendered.subject.trim().is_empty(), "{ctx}: subject");
                assert!(
                    !rendered.subject.contains(['\u{2068}', '\u{2069}'])
                        && !html.contains(['\u{2068}', '\u{2069}']),
                    "{ctx}: bidi isolation marks"
                );
                assert!(html.contains("alt=\"Acme\""), "{ctx}: brand");
                assert!(html.contains("https://cdn.example/logo.png"), "{ctx}: logo");
                assert!(html.contains("Acme SAS"), "{ctx}: legal name");
                assert!(html.contains("75002 Paris"), "{ctx}: address");
                assert!(html.contains("FR12345678901"), "{ctx}: vat");
                assert!(html.contains(&esc(&l10n.powered_by())), "{ctx}: powered-by");
                assert!(
                    html.contains("meteroid-logo-small.png"),
                    "{ctx}: powered-by logo"
                );
                if !kind.starts_with("quote_")
                    && kind != "subscription_cancelled"
                    && kind != "feature_request_resolved"
                    && !kind.starts_with("renewal_reminder")
                    && kind != "price_change_notice"
                {
                    let no_hero = [
                        "payment_method_requested",
                        "payment_method_expiring",
                        "trial_ending_no_method",
                        "trial_ending_ends",
                        "trial_ended",
                        "trial_ended_cancelled",
                    ];
                    assert_eq!(
                        html.contains("class=\"hero-amount\""),
                        !no_hero.contains(&kind),
                        "{ctx}: hero"
                    );
                    assert!(html.contains("mso-hide:all"), "{ctx}: preheader");
                }
                assert!(
                    !html.contains("Meteroid SAS"),
                    "{ctx}: meteroid footer leaked"
                );
                let (heading, button) = match kind {
                    "invoice_ready" => (l10n.invoice_ready_heading(), Some(l10n.view_and_pay())),
                    "invoice_paid" => (l10n.invoice_paid_heading(), None),
                    "quote_ready" => (l10n.quote_ready_heading(), Some(l10n.view_and_sign_quote())),
                    "quote_accepted" => (
                        l10n.quote_accepted_heading(),
                        Some(l10n.view_signed_quote()),
                    ),
                    "quote_outcome" => (
                        l10n.quote_outcome_declined_subject("Globex", "Q-7"),
                        Some(l10n.view_quote()),
                    ),
                    "quote_message" => (
                        l10n.quote_changes_requested_heading("Jane", "Q-7"),
                        Some(l10n.view_quote()),
                    ),
                    "credit_note_issued" => (
                        l10n.credit_note_issued_heading(),
                        Some(l10n.view_credit_note()),
                    ),
                    "payment_failed" => (
                        l10n.payment_failed_heading(),
                        Some(l10n.update_payment_method()),
                    ),
                    "authentication_required" => (
                        l10n.authentication_required_heading(),
                        Some(l10n.confirm_payment()),
                    ),
                    "payment_method_requested" => {
                        assert!(
                            html.contains(&esc(&l10n.payment_method_stop())),
                            "{ctx}: stop link"
                        );
                        (
                            l10n.payment_method_requested_heading_by(long_date(
                                lang,
                                &NaiveDate::from_ymd_opt(2027, 3, 1).unwrap(),
                            )),
                            Some(l10n.add_payment_method()),
                        )
                    }
                    "wallet_balance_low" => (l10n.wallet_balance_low_heading(), None),
                    "spend_limit_threshold" => (l10n.spend_limit_threshold_heading("80%"), None),
                    "spend_limit_reached" => (l10n.spend_limit_reached_heading(), None),
                    "auto_top_up_failed" => (l10n.auto_top_up_failed_heading(), None),
                    "auto_top_up_suspended" | "auto_top_up_reversed" => {
                        (l10n.auto_top_up_suspended_heading(), None)
                    }
                    "subscription_cancelled" => (l10n.subscription_cancelled_heading(), None),
                    "feature_request_resolved" => (l10n.feature_request_accepted_heading(), None),
                    "payment_method_expiring" => (
                        l10n.payment_method_expiring_heading(),
                        Some(l10n.update_card()),
                    ),
                    "renewal_reminder" => (l10n.renewal_reminder_renewing_heading(), None),
                    "renewal_reminder_ending" => (l10n.renewal_reminder_ending_heading(), None),
                    "trial_ending_charged" | "trial_ending_invoiced" => (
                        l10n.trial_ending_heading(),
                        Some(l10n.manage_subscription()),
                    ),
                    "trial_ending_no_method" => (
                        l10n.trial_ending_no_method_heading(),
                        Some(l10n.add_payment_method()),
                    ),
                    "trial_ending_ends" => (l10n.trial_ending_heading(), Some(l10n.view_plans())),
                    "trial_started" => (
                        l10n.trial_started_heading(),
                        Some(l10n.manage_subscription()),
                    ),
                    "trial_ended" => (l10n.trial_ended_heading(), Some(l10n.add_payment_method())),
                    "trial_ended_cancelled" => {
                        (l10n.trial_ended_heading(), Some(l10n.view_plans()))
                    }
                    "price_change_notice" => (l10n.price_change_notice_heading(), None),
                    _ => unreachable!(),
                };
                assert!(
                    html.contains(&format!(">{}</h1>", esc(&heading))),
                    "{ctx}: heading"
                );
                match button {
                    Some(label) => assert!(
                        html.contains("bgcolor=\"#1a2b3c\"")
                            && html.contains(&format!(">{}</a>", esc(&label)))
                            && html.contains(&format!(
                                "font-family:{};font-size:15px",
                                crate::template::font_family(lang)
                            )),
                        "{ctx}: button"
                    ),
                    None => assert!(!html.contains("class=\"button\""), "{ctx}: no button"),
                }
            }
        }
    }

    #[test]
    fn a_trial_ending_states_what_follows_it() {
        let html = |follow_up| {
            render(&layout("en-US"), Subject::Fixed, trial_ending(follow_up))
                .unwrap()
                .body_html
        };
        let charged = html(TrialFollowUp::Charged {
            charge: Some(trial_charge()),
            method: Some("Visa •••• 4242".into()),
        });
        assert!(
            charged.contains("will then be charged €49.00."),
            "{charged}"
        );
        assert!(charged.contains(">Visa •••• 4242</td>"), "{charged}");
        assert!(charged.contains("cancel your subscription"), "{charged}");

        let invoiced = html(TrialFollowUp::Invoiced {
            charge: Some(trial_charge()),
        });
        assert!(invoiced.contains("usual payment terms"), "{invoiced}");
        assert!(!invoiced.contains("Payment method"), "{invoiced}");

        let no_method = html(TrialFollowUp::NoPaymentMethod(TrialWithoutCard::Cancel));
        assert!(
            no_method.contains("your subscription ends on December 11, 2026."),
            "{no_method}"
        );
        assert!(
            no_method.contains(">Add a payment method</a>"),
            "{no_method}"
        );

        let awaits = html(TrialFollowUp::NoPaymentMethod(
            TrialWithoutCard::AwaitPayment,
        ));
        assert!(
            awaits.contains("until its first invoice is paid"),
            "{awaits}"
        );

        let switches = html(TrialFollowUp::Switches {
            plan_name: "Free".into(),
        });
        assert!(switches.contains("moves to the Free plan"), "{switches}");
        assert!(switches.contains(">Next plan</td>"), "{switches}");

        let ja = render(
            &layout("ja-JP"),
            Subject::Fixed,
            trial_ending(TrialFollowUp::NoPaymentMethod(TrialWithoutCard::Cancel)),
        )
        .unwrap()
        .body_html;
        assert!(ja.contains("登録されていません。ご登録がない場合"), "{ja}");
    }

    #[test]
    fn a_trial_start_states_the_amount_and_its_frequency() {
        let body = bodies()
            .into_iter()
            .find(|(kind, _)| *kind == "trial_started")
            .map(|(_, body)| body)
            .unwrap();
        let en = render(&layout("en-US"), Subject::Fixed, body.clone()).unwrap();
        assert_eq!(en.subject, "Your Acme trial has started");
        assert!(
            en.body_html
                .contains("charged €49.00 per month until you cancel."),
            "{}",
            en.body_html
        );
        assert!(
            en.body_html
                .contains(">per month from December 11, 2026</td>")
        );
        let fr = render(&layout("fr-FR"), Subject::Fixed, body).unwrap();
        assert!(fr.body_html.contains("par mois"), "{}", fr.body_html);
    }

    #[test]
    fn a_price_change_notice_compares_today_with_the_new_prices() {
        let en = render(&layout("en-US"), Subject::Fixed, price_change_notice()).unwrap();
        assert_eq!(en.subject, "Your Acme prices change on January 1, 2027");
        let html = &en.body_html;
        assert!(
            html.contains("From January 1, 2027, your Scale subscription is billed at new prices."),
            "{html}"
        );
        assert!(html.contains(">Recurring charges per month, after discounts, before tax. Usage is billed as you use it.</td>"));
        assert!(html.contains(">Today</td>"));
        assert!(html.contains(&format!(
            ">{}</td>",
            esc(&format_currency(120_000, "EUR", "en-US"))
        )));
        assert!(html.contains(">From January 1, 2027</td>"));
        assert!(html.contains(&format!(
            ">{}</td>",
            esc(&format_currency(132_500, "EUR", "en-US"))
        )));
        assert!(html.contains("Reply to this email and we will help."));
        assert!(!html.contains("class=\"button\""));

        let de = render(&layout("de-DE"), Subject::Fixed, price_change_notice()).unwrap();
        assert_eq!(
            de.subject,
            "Ihre Preise bei Acme ändern sich am 1. Januar 2027"
        );
        assert!(de.body_html.contains("Ihr Abonnement Scale"));
    }

    #[test]
    fn a_withdrawn_price_change_says_the_prices_stay() {
        let body = Body::PriceChangeWithdrawn {
            plan_name: "Scale".into(),
            effective_date: NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(),
        };
        let en = render(&layout("en-US"), Subject::Fixed, body.clone()).unwrap();
        assert_eq!(
            en.subject,
            "Your Acme price change on January 1, 2027 is cancelled"
        );
        assert!(en.body_html.contains("Your prices stay the same"));
        assert!(en.body_html.contains("Unchanged"));
        let fr = render(&layout("fr-FR"), Subject::Fixed, body).unwrap();
        assert!(fr.subject.contains("annulé"), "{}", fr.subject);
    }

    #[test]
    fn an_owner_is_told_by_when_to_decide_and_what_silence_does() {
        let body = |reminder, accepts| Body::RolloutReview {
            rollout_name: "Usage v2".into(),
            accounts: 2,
            due_on: Some(NaiveDate::from_ymd_opt(2027, 1, 15).unwrap()),
            accepts,
            reminder,
            cta: Cta::new("https://app.example/r"),
        };
        let first = render(&layout("en-US"), Subject::Fixed, body(false, false)).unwrap();
        assert_eq!(first.subject, "2 of your accounts to review in Usage v2");
        assert!(first.body_html.contains("January 15, 2027"));
        assert!(first.body_html.contains("stay where they are"));
        let reminder = render(&layout("en-US"), Subject::Fixed, body(true, true)).unwrap();
        assert_eq!(
            reminder.subject,
            "2 accounts still to review in Usage v2 by January 15, 2027"
        );
        assert!(reminder.body_html.contains("move as proposed"));
        let ja = render(&layout("ja-JP"), Subject::Fixed, body(true, true)).unwrap();
        assert!(
            ja.subject.starts_with("Usage v2で未確認のアカウントが2件"),
            "{}",
            ja.subject
        );
        assert!(ja.subject.contains("2027"), "{}", ja.subject);
    }

    #[test]
    fn a_price_change_on_another_billing_period_says_so() {
        let Body::PriceChangeNotice {
            plan_name,
            effective_date,
            currency,
            current_monthly_minor,
            new_monthly_minor,
            lines,
            ..
        } = price_change_notice()
        else {
            unreachable!()
        };
        let notice = |new_period_months| Body::PriceChangeNotice {
            plan_name: plan_name.clone(),
            effective_date,
            currency: currency.clone(),
            current_monthly_minor,
            new_monthly_minor,
            then: None,
            lines: lines.clone(),
            period_months: 12,
            new_period_months,
        };
        let html = |body| {
            render(&layout("en-US"), Subject::Fixed, body)
                .unwrap()
                .body_html
        };
        let moved = html(notice(Some(1)));
        assert!(moved.contains("monthly, instead of yearly"), "{moved}");
        assert!(!html(notice(Some(12))).contains("instead of"));
        assert!(!html(notice(None)).contains("instead of"));
    }

    #[test]
    fn a_price_change_in_two_steps_gives_each_step() {
        let Body::PriceChangeNotice {
            plan_name,
            effective_date,
            currency,
            current_monthly_minor,
            ..
        } = price_change_notice()
        else {
            unreachable!()
        };
        let ramp = Body::PriceChangeNotice {
            plan_name,
            effective_date,
            currency,
            current_monthly_minor,
            new_monthly_minor: 126_250,
            then: Some((NaiveDate::from_ymd_opt(2027, 4, 1).unwrap(), 132_500)),
            lines: vec![
                NoticeLine {
                    name: "Platform".into(),
                    current: Some(rust_decimal::Decimal::new(9900, 2)),
                    new: Some(rust_decimal::Decimal::new(11900, 2)),
                    usage: false,
                },
                NoticeLine {
                    name: "Tokens".into(),
                    current: Some(rust_decimal::Decimal::new(4, 4)),
                    new: Some(rust_decimal::Decimal::new(5, 4)),
                    usage: true,
                },
            ],
            period_months: 1,
            new_period_months: None,
        };
        let html = render(&layout("en-US"), Subject::Fixed, ramp)
            .unwrap()
            .body_html;
        assert!(html.contains(">Platform</td>"), "{html}");
        assert!(html.contains(&esc(&format!(
            "{} → {}",
            format_major(rust_decimal::Decimal::new(9900, 2), "EUR"),
            format_major(rust_decimal::Decimal::new(11900, 2), "EUR")
        ))));
        assert!(html.contains(">Tokens (per unit)</td>"));
        assert!(html.contains("0.0004 EUR"), "a rate keeps its decimals");
        assert!(html.contains("Recurring charges per month, after discounts"));
        assert!(html.contains(">From January 1, 2027</td>"));
        assert!(html.contains(&format!(
            ">{}</td>",
            esc(&format_currency(126_250, "EUR", "en-US"))
        )));
        assert!(html.contains(">From April 1, 2027</td>"));
        assert!(html.contains(&format!(
            ">{}</td>",
            esc(&format_currency(132_500, "EUR", "en-US"))
        )));
    }

    #[test]
    fn a_cancellation_confirmation_gives_the_plan_and_both_dates() {
        let en = render(&layout("en-US"), Subject::Fixed, subscription_cancelled()).unwrap();
        assert_eq!(en.subject, "Your Acme cancellation is confirmed");
        assert!(
            en.body_html
                .contains("Your Scale subscription stays active"),
            "{}",
            en.body_html
        );
        assert!(en.body_html.contains(">Cancellation received</td>"));
        assert!(en.body_html.contains(">March 12, 2026 at 14:05 UTC</td>"));
        assert!(en.body_html.contains(">Last day of service</td>"));
        assert!(en.body_html.contains(">March 31, 2026</td>"));
        assert!(!en.body_html.contains("class=\"button\""));

        let de = render(&layout("de-DE"), Subject::Fixed, subscription_cancelled()).unwrap();
        assert_eq!(de.subject, "Bestätigung Ihrer Kündigung bei Acme");
        assert!(
            de.body_html
                .contains(">12. März 2026 um 14:05 Uhr (UTC)</td>"),
            "{}",
            de.body_html
        );
        assert!(de.body_html.contains(">31. März 2026</td>"));
    }

    #[test]
    fn a_spend_limit_note_says_whether_usage_stops() {
        let l10n = email_l10n("en-US");
        let date = long_date("en-US", &NaiveDate::from_ymd_opt(2026, 4, 1).unwrap());
        let note = |level_pct: u32, stops_usage: bool, ends: bool| {
            let html = render(
                &layout("en-US"),
                Subject::Fixed,
                Body::SpendLimitAlert {
                    level_pct,
                    used_minor: 1_000,
                    amount_minor: 1_000,
                    currency: "EUR".into(),
                    resets_at: ends.then(|| NaiveDate::from_ymd_opt(2026, 4, 1).unwrap()),
                    stops_usage,
                },
            )
            .unwrap()
            .body_html;
            [
                l10n.spend_limit_notify_only(),
                l10n.spend_limit_stops_ahead(&date),
                l10n.spend_limit_stops_now(&date),
                l10n.spend_limit_stops_ahead_open(),
                l10n.spend_limit_stops_now_open(),
            ]
            .into_iter()
            .map(|text| html.contains(&esc(&text)))
            .collect::<Vec<_>>()
        };
        assert_eq!(note(80, false, true), [true, false, false, false, false]);
        assert_eq!(note(100, false, false), [true, false, false, false, false]);
        assert_eq!(note(80, true, true), [false, true, false, false, false]);
        assert_eq!(note(100, true, true), [false, false, true, false, false]);
        assert_eq!(note(80, true, false), [false, false, false, true, false]);
        assert_eq!(note(100, true, false), [false, false, false, false, true]);
    }

    #[test]
    fn a_credit_unit_reads_by_its_name_never_its_code() {
        let rendered = render(
            &layout("en-US"),
            Subject::Fixed,
            Body::WalletBalanceLow {
                available_minor: 100,
                threshold_minor: 50_000,
                currency: "HALYARD_CREDITS".into(),
                credit_unit: Some(EmailCreditUnit {
                    name: "Halyard credit".into(),
                    plural_name: "Halyard credits".into(),
                    precision: 2,
                }),
                actions: WalletActions::default(),
            },
        )
        .unwrap();
        let html = &rendered.body_html;
        assert!(html.contains("1 Halyard credit<"), "{html}");
        assert!(html.contains("500 Halyard credits"), "{html}");
        assert!(!html.contains("HALYARD_CREDITS"), "{html}");
        assert!(!rendered.subject.contains("HALYARD_CREDITS"));
    }

    #[test]
    fn chinese_and_japanese_emails_read_in_their_language() {
        let inv = |lang, currency: &str| {
            render(
                &layout(lang),
                Subject::Fixed,
                Body::InvoiceReady {
                    summary: InvoiceSummary {
                        currency: currency.into(),
                        ..summary()
                    },
                    cta: Cta::new("https://pay.example/inv"),
                },
            )
            .unwrap()
        };
        let zh = inv("zh-CN", "CNY");
        assert_eq!(zh.subject, "您的Acme发票已开具");
        assert!(zh.body_html.starts_with("<html lang=\"zh-CN\">"));
        assert!(zh.body_html.contains("2026年3月31日"), "{}", zh.body_html);
        assert!(zh.body_html.contains(">¥1,200.00</td>"), "{}", zh.body_html);
        assert!(zh.body_html.contains("'PingFang SC'"));
        assert!(
            zh.body_html
                .contains("'Microsoft YaHei',sans-serif !important")
        );

        let ja = inv("ja-JP", "JPY");
        assert_eq!(ja.subject, "Acmeより請求書をお送りします");
        assert!(ja.body_html.starts_with("<html lang=\"ja\">"));
        assert!(ja.body_html.contains(">¥120,000</td>"), "{}", ja.body_html);
        assert!(ja.body_html.contains("'Hiragino Sans'"));
        assert!(inv("ja-JP", "CNY").body_html.contains(">CN¥1,200.00</td>"));
        assert!(inv("zh-CN", "JPY").body_html.contains(">JP¥120,000</td>"));
        assert!(inv("en-US", "CNY").body_html.contains(">CN¥1,200.00</td>"));

        let en = inv("en-US", "EUR");
        assert!(!en.body_html.contains("PingFang"));
    }

    #[test]
    fn subjects_and_dates_follow_the_locale() {
        let inv = |lang| {
            render(
                &layout(lang),
                Subject::Fixed,
                Body::InvoiceReady {
                    summary: summary(),
                    cta: Cta::new("https://pay.example/inv"),
                },
            )
            .unwrap()
        };
        let en = inv("en-US");
        assert_eq!(en.subject, "Your Acme invoice is ready");
        assert!(en.body_html.contains("March 31, 2026"), "{}", en.body_html);
        assert!(en.body_html.contains(">Due March 31, 2026</td>"));
        assert!(en.body_html.contains(">€1,200.00</td>"));
        assert!(en.body_html.contains(">Amount due</td>"));
        assert!(en.body_html.contains(">Scale plan</p>"));
        assert!(
            en.body_html
                .contains("€1,200.00 · Due March 31, 2026 · INV-2026-0042")
        );
        let fr = inv("fr-FR");
        assert_eq!(fr.subject, "Votre facture Acme est disponible");
        assert!(fr.body_html.contains("31 mars 2026"), "{}", fr.body_html);
        assert!(fr.body_html.starts_with("<html lang=\"fr\">"));
        assert!(fr.body_html.contains(">Échéance le 31 mars 2026</td>"));
        let de = inv("de-DE");
        assert!(de.body_html.contains("31. März 2026"), "{}", de.body_html);
        let sv = inv("sv-SE");
        assert_eq!(sv.subject, "Din faktura från Acme är klar");
        assert!(sv.body_html.starts_with("<html lang=\"sv\">"));
        assert!(sv.body_html.contains(">Förfaller den 31 mars 2026</td>"));
        assert!(sv.body_html.contains(">1\u{00a0}200,00\u{00a0}€</td>"));

        let cn = render(
            &layout("en-US"),
            Subject::Fixed,
            Body::CreditNoteIssued {
                credit_note_number: "CN-3".into(),
                invoice_number: None,
                amount_minor: 5_000,
                currency: "USD".into(),
                cta: None,
            },
        )
        .unwrap();
        assert_eq!(cn.subject, "Your Acme credit note CN-3");
        assert!(cn.body_html.contains("$50.00"));
        assert!(!cn.body_html.contains("Invoice number"));
        assert!(cn.body_html.contains(">Amount credited</td>"));
        assert!(!cn.body_html.contains("class=\"button\""));

        let quote = render(
            &layout("en-US"),
            Subject::Fixed,
            Body::QuoteReady {
                quote_number: "Q-7".into(),
                expires_at: None,
                custom_message: None,
                cta: Cta::new("https://portal.example/q"),
            },
        )
        .unwrap();
        assert_eq!(quote.subject, "Quote Q-7 from Acme");
        assert!(!quote.body_html.contains("Valid until"));
        assert!(!quote.body_html.contains("class=\"custom-message\""));

        let failed = render(
            &layout("en-US"),
            Subject::Fixed,
            Body::PaymentFailed {
                summary: summary(),
                cta: Cta::new("https://pay.example/retry"),
            },
        )
        .unwrap();
        assert_eq!(
            failed.subject,
            "Payment for invoice INV-2026-0042 could not be processed"
        );
        assert!(!failed.body_html.contains("Reason"), "{}", failed.body_html);
        assert!(failed.body_html.contains(">Payment failed</td>"));

        let paid = render(
            &layout("en-US"),
            Subject::Fixed,
            Body::InvoicePaid { summary: summary() },
        )
        .unwrap()
        .body_html;
        assert!(paid.contains(">Amount paid</td>"), "{paid}");
        assert!(paid.contains("class=\"status\""), "{paid}");
        assert!(paid.contains(">Paid</td>"), "{paid}");
        assert!(paid.contains(">€1,200.00</td>"), "{paid}");
        assert!(!paid.contains("Due March"), "{paid}");
        assert!(!paid.contains("class=\"button\""), "{paid}");

        let auth = render(
            &layout("en-US"),
            Subject::Fixed,
            Body::AuthenticationRequired {
                summary: summary(),
                cta: Cta::new("https://pay.example/3ds"),
            },
        )
        .unwrap();
        assert!(auth.body_html.contains("before charging €1,200.00"));
        assert!(
            auth.body_html
                .contains("If you have already paid, please disregard this email.")
        );
    }

    #[test]
    fn custom_subject_overrides_and_custom_body_requires_one() {
        let rendered = render(
            &layout("en-US"),
            Subject::Custom("Reminder: INV-2026-0042".into()),
            Body::InvoicePaid { summary: summary() },
        )
        .unwrap();
        assert_eq!(rendered.subject, "Reminder: INV-2026-0042");
        assert!(
            rendered
                .body_html
                .contains("<title>Your Acme receipt</title>")
        );

        let custom = || Body::Custom {
            html_fragment: "<p>Hi <strong>Acme</strong></p>".into(),
            summary: Some(summary()),
            cta: Some(Cta::new("https://pay.example/inv")),
            hedge: Some("If you have already paid, please disregard this email.".into()),
        };
        let err = render(&layout("en-US"), Subject::Fixed, custom()).unwrap_err();
        assert!(matches!(err, MailerServiceError::InvalidContent(_)));

        let rendered =
            render(&layout("fr-FR"), Subject::Custom("Rappel".into()), custom()).unwrap();
        let html = &rendered.body_html;
        assert!(html.contains(">Hi <strong>Acme</strong></p>"), "{html}");
        assert!(html.contains("<p style=\"margin:0 0 16px;"), "{html}");
        assert!(!html.contains("mso-hide:all"), "{html}");
        assert!(html.contains("<title>Rappel</title>"), "{html}");
        assert!(html.contains(">Montant dû</td>"), "{html}");
        assert!(html.contains("31 mars 2026"), "{html}");
        assert!(html.contains(">Payer la facture</a>"), "{html}");
        assert!(html.contains("please disregard"), "{html}");
        assert!(
            !html.contains(&esc(&email_l10n("fr-FR").invoice_date())),
            "{html}"
        );
    }

    #[test]
    fn meteroid_footer_and_default_button_colour() {
        let ctx = LayoutCtx {
            lang: "en-US",
            brand: BrandCtx {
                company_name: "Acme".into(),
                logo_url: None,
                brand_color: Some("red".into()),
                brand_color_light: None,
            },
            footer: FooterCtx::Meteroid,
            test_mode: false,
        };
        let html = render(
            &ctx,
            Subject::Fixed,
            Body::InvoiceReady {
                summary: summary(),
                cta: Cta {
                    label: "Pay now".into(),
                    url: "https://pay.example/inv".into(),
                },
            },
        )
        .unwrap()
        .body_html;
        assert!(html.contains("Meteroid SAS"), "{html}");
        assert!(!html.contains("class=\"brand-bar\""), "{html}");
        assert!(html.contains("bgcolor=\"#000000\""), "{html}");
        assert!(
            html.contains("color:#ffffff;text-decoration:none;\">Pay now</a>"),
            "{html}"
        );
        assert!(html.contains("class=\"monogram\""), "{html}");
        assert!(html.contains(">A</td>"), "{html}");
        assert!(html.contains(">Acme</td>"), "{html}");
    }

    fn render_with_colors(brand_color: &str, brand_color_light: Option<&str>) -> String {
        let mut ctx = layout("en-US");
        ctx.brand.logo_url = None;
        ctx.brand.brand_color = Some(brand_color.into());
        ctx.brand.brand_color_light = brand_color_light.map(Into::into);
        render(
            &ctx,
            Subject::Fixed,
            Body::InvoiceReady {
                summary: summary(),
                cta: Cta {
                    label: "Pay now".into(),
                    url: "https://pay.example/inv".into(),
                },
            },
        )
        .unwrap()
        .body_html
    }

    fn button_fill(html: &str) -> &str {
        let start = html.find("class=\"button\"").expect("button");
        let rest = &html[start..];
        let from = rest.find("bgcolor=\"").unwrap() + "bgcolor=\"".len();
        &rest[from..from + rest[from..].find('"').unwrap()]
    }

    #[test]
    fn dark_brand_colour_is_used_everywhere() {
        let html = render_with_colors("#1A2B3C", None);
        assert_eq!(button_fill(&html), "#1a2b3c", "{html}");
        assert!(html.contains("class=\"brand-bar\" height=\"4\" bgcolor=\"#1a2b3c\""));
        assert!(html.contains("class=\"monogram\""), "{html}");
        assert!(
            html.contains("background-color:#1a2b3c;font-size:15px"),
            "{html}"
        );
    }

    #[test]
    fn light_brand_colour_keeps_the_accent_and_falls_back_to_a_dark_button() {
        let html = render_with_colors("#C6F94E", None);
        assert_eq!(button_fill(&html), "#000000", "{html}");
        assert!(html.contains("color:#ffffff;text-decoration:none;\">Pay now</a>"));
        assert!(html.contains("class=\"brand-bar\" height=\"4\" bgcolor=\"#c6f94e\""));
        assert!(
            html.contains("background-color:#c6f94e;font-size:15px"),
            "{html}"
        );
    }

    #[test]
    fn explicit_light_background_colour_wins() {
        let html = render_with_colors("#C6F94E", Some("#2E7D32"));
        assert_eq!(button_fill(&html), "#2e7d32", "{html}");
        assert!(html.contains("class=\"brand-bar\" height=\"4\" bgcolor=\"#2e7d32\""));
        assert!(!html.contains("#c6f94e"), "{html}");

        let html = render_with_colors("#1a2b3c", Some("not-a-colour"));
        assert_eq!(button_fill(&html), "#1a2b3c", "{html}");
    }

    #[test]
    fn test_mode_banner_tops_the_card_only_when_set() {
        let body = || Body::InvoicePaid { summary: summary() };
        let html = render(&layout("en-US"), Subject::Fixed, body())
            .unwrap()
            .body_html;
        assert!(!html.contains("class=\"test-notice"), "{html}");
        assert!(
            html.contains("border-radius:11px 11px 0 0;\">&nbsp;</td>"),
            "{html}"
        );

        for lang in SUPPORTED {
            let mut ctx = layout(lang);
            ctx.test_mode = true;
            let html = render(&ctx, Subject::Fixed, body()).unwrap().body_html;
            let notice = esc(&email_l10n(lang).test_mode_notice());
            assert!(html.contains(&format!(">{notice}</td>")), "{lang}: {html}");
            let banner = html.find("class=\"test-notice").expect("banner");
            assert!(banner < html.find("class=\"brand-bar\"").unwrap(), "{lang}");
            assert!(
                html.contains("border-radius:0;\">&nbsp;</td>"),
                "{lang}: {html}"
            );
        }
    }

    #[test]
    fn powered_by_is_optional_and_values_are_escaped() {
        let mut ctx = layout("en-US");
        ctx.brand.company_name = "Acme & <Sons>".into();
        ctx.footer = FooterCtx::Entity(EntityFooterCtx {
            powered_by: false,
            legal_name: "<script>x</script>".into(),
            ..entity_footer()
        });
        let rendered = render(
            &ctx,
            Subject::Fixed,
            Body::InvoicePaid { summary: summary() },
        )
        .unwrap();
        let html = &rendered.body_html;
        assert!(!html.contains("Powered by"), "{html}");
        assert!(!html.contains("meteroid-logo-small.png"), "{html}");
        assert!(!html.contains("<script>"), "{html}");
        assert!(html.contains("&lt;script&gt;x&lt;/script&gt;"), "{html}");
        assert!(html.contains("Acme &amp; &lt;Sons&gt;"), "{html}");
        assert_eq!(rendered.subject, "Your Acme & <Sons> receipt");
    }
}
