use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use common_domain::ids::{
    CreditGrantId, CreditUnitId, CustomerId, FeatureId, InvoicingEntityId, OrganizationId,
    ProductId, QuoteAttachmentId, QuoteId, SegmentId, StoredDocumentId, SubscriptionId, TenantId,
    UserId, WalletId,
};
use diesel_models::PgConn;
use diesel_models::customer_credit::{CustomerCreditAccountRow, CustomerCreditOperationRow};
use diesel_models::enums::UsageAtZeroEnum;
use diesel_models::lock::CustomerLock;
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::services::credit::forecast::ForecastDocument;
use crate::{Services, Store};
use meteroid_domain::StoreResult;
use meteroid_domain::credit::{
    AutoTopUpChange, AutoTopUpMonthSpend, AutomaticTopUp, ConfigureCreditWallet, CreditWallet,
    LiveCreditBalance, SubscriptionWalletBalance, WalletHealth, WalletStatus,
};
use meteroid_domain::credit_outlook::CreditOutlook;
use meteroid_domain::customer_emails::{AudienceSubject, EmailKind, EmailKindAudience};
use meteroid_domain::customer_signals::OpenSignals;
use meteroid_domain::entitlement_checks::{LiveCheck, LiveCheckRequest};
use meteroid_domain::enums::DeclineKind;
use meteroid_domain::errors::StoreError;
use meteroid_domain::fx::FxTable;
use meteroid_domain::payment_transactions::PaymentTransaction;
use meteroid_domain::quotes::{Quote, QuoteAttachment};
use meteroid_domain::usage_costs::RunningTotal;
use meteroid_domain::{BillableMetric, FullPlan, Organization, SubscriptionDetails};

/// Edition behaviour around organizations and tenants. Core's own does nothing.
#[async_trait::async_trait]
pub trait OrganizationHooks: Send + Sync {
    /// After an organization and its first tenant are committed; an error fails the request.
    async fn organization_created(&self, _organization: &Organization) -> StoreResult<()> {
        Ok(())
    }

    /// Before a sign-up or an invitation is accepted. Core accepts every address.
    async fn accepts_signup_email(&self, _email: &str) -> bool {
        true
    }

    /// Before a Production tenant is inserted.
    async fn ensure_production_tenant_allowed(
        &self,
        _organization_id: OrganizationId,
    ) -> StoreResult<()> {
        Ok(())
    }
}

pub struct NoOrganizationHooks;

impl OrganizationHooks for NoOrganizationHooks {}

pub fn no_organization_hooks() -> Arc<dyn OrganizationHooks> {
    Arc::new(NoOrganizationHooks)
}

/// What the edition knows about this installation. OSS: not Meteroid Cloud, one organization.
pub trait InstanceEdition: Send + Sync + 'static {
    /// Meteroid Cloud; fixed for the process.
    fn is_cloud(&self) -> bool {
        false
    }

    /// The edition name this install reports in its telemetry.
    fn edition(&self) -> &'static str {
        "oss"
    }

    /// Whether `ENABLE_MULTI_ORGANIZATION` takes effect; may change while the process runs.
    fn allows_multiple_organizations(&self) -> bool {
        false
    }

    /// Licensed for dev/staging use only: no Production tenant.
    fn is_non_production(&self) -> bool {
        false
    }

    /// The license as this process holds it; `None` where the edition has none to report.
    fn license(&self) -> Option<InstanceLicenseView> {
        None
    }

    /// Lets the edition reach its own state (e.g. the license) from a `Store`.
    fn as_any(&self) -> &dyn Any;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceLicenseCondition {
    Licensed,
    Unlicensed,
    Expired,
    Withdrawn,
    Rejected,
}

#[derive(Debug, Clone)]
pub struct InstanceLicenseView {
    pub condition: InstanceLicenseCondition,
    pub license_id: Option<String>,
    pub expires_at: Option<DateTime<Utc>>,
    pub ephemeral: bool,
    pub non_production: bool,
    pub suspended_by_production_tenant: bool,
    /// Signed before entitlements: grants every feature, listed or not.
    pub grants_all: bool,
    /// The codes of the features it enables.
    pub entitlements: Vec<String>,
}

pub struct CoreInstance;

impl InstanceEdition for CoreInstance {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub fn core_instance() -> Arc<dyn InstanceEdition> {
    Arc::new(CoreInstance)
}

/// What a sandbox seed created.
pub struct SeededSandbox<'a> {
    pub tenant_id: TenantId,
    /// The template seeded, for the modules that add to some templates.
    pub template: SandboxTemplate,
    /// By plan name.
    pub plans: &'a HashMap<String, FullPlan>,
    /// In creation order: the first is the scenario's primary usage metric.
    pub metrics: &'a [BillableMetric],
    pub signal_plans: &'a SignalPlans,
}

/// The plans, by name, that a seeded sandbox's segment signals watch.
#[derive(Clone, Debug, Default)]
pub struct SignalPlans {
    /// Watched for shelfware: paying, barely using the primary metric.
    pub paid: Vec<&'static str>,
    /// Watched for expansion: `heavy_usage` of the primary metric or more over 30 days.
    pub entry: Vec<&'static str>,
    pub heavy_usage: u32,
}

/// A sandbox template, by its code, and the version of its data: bumped when the template changes
/// enough that a sandbox seeded from an older version is offered the new one in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SandboxTemplate {
    pub code: &'static str,
    pub version: i32,
}

impl SandboxTemplate {
    pub const fn new(code: &'static str, version: i32) -> Self {
        Self { code, version }
    }
}

/// Core's templates: Pulse is its default sandbox.
pub const PULSE_TEMPLATE: SandboxTemplate = SandboxTemplate::new("team_collaboration", 1);
pub const AI_CREDITS_TEMPLATE: SandboxTemplate = SandboxTemplate::new("ai_credits", 1);
pub const CURRENCIES_TEMPLATE: SandboxTemplate = SandboxTemplate::new("currencies_and_coupons", 1);

/// The AI operator template's code: the sandboxes module seeds it, Intelligence adds its costs.
pub const AI_OPERATOR_TEMPLATE: &str = "ai_operator";

/// Told when a tenant's billing history is written after the fact, so derived analytics catch up,
/// and of the sandbox and tenant lifecycle steps the edition's analytics take part in.
#[async_trait::async_trait]
pub trait AnalyticsHook: Send + Sync {
    /// History of `tenant_id` from `from` on was written out of order (a seed, an import).
    /// Best effort: never fails the write.
    async fn tenant_history_written(&self, store: &Store, tenant_id: TenantId, from: NaiveDate);

    /// A sandbox seed created its catalog and customers. Best effort: never fails the seed.
    async fn sandbox_seeded(&self, _store: &Store, _sandbox: &SeededSandbox<'_>) {}

    /// A seeded sandbox's history is billed and settled. Best effort.
    async fn sandbox_warmed(
        &self,
        _store: &Store,
        _services: &Services,
        _tenant_id: TenantId,
        _today: NaiveDate,
    ) {
    }

    /// The tenants are being hard-deleted; an error leaves them pending deletion, retried later.
    async fn tenants_purged(&self, _tenant_ids: &[TenantId]) -> StoreResult<()> {
        Ok(())
    }

    /// How far the analytics derived from `tenant_id`'s data got; `None` when the edition derives
    /// none or cannot tell, so nothing waits on them.
    async fn analytics_progress(&self, _tenant_id: TenantId) -> Option<AnalyticsProgress> {
        None
    }
}

/// How far an edition's derived analytics got with a tenant's data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnalyticsProgress {
    /// What Postgres committed up to then is derived.
    pub derived_through: NaiveDateTime,
    /// When the tenant's sandbox warmup last finished preparing its analytics.
    pub sandbox_prepared_at: Option<NaiveDateTime>,
}

pub struct NoAnalyticsHook;

#[async_trait::async_trait]
impl AnalyticsHook for NoAnalyticsHook {
    async fn tenant_history_written(&self, _store: &Store, _tenant_id: TenantId, _from: NaiveDate) {
    }
}

pub fn no_analytics_hook() -> Arc<dyn AnalyticsHook> {
    Arc::new(NoAnalyticsHook)
}

/// A quote's PDF, the one email attachments and downloads carry.
#[derive(Debug, Clone)]
pub struct QuotePdfFile {
    pub filename: String,
    pub content: Vec<u8>,
    /// `None` when rendered without being kept.
    pub document_id: Option<StoredDocumentId>,
}

/// Quote PDFs and their signature pages, from the edition's `quote-documents` module; core has
/// none, so its quotes carry no PDF link and its acceptance emails no attachment.
#[async_trait::async_trait]
pub trait QuoteDocuments: Send + Sync {
    /// A link to the quote's PDF, signed once accepted. Never renders: the download does.
    async fn pdf_url(&self, tenant_id: TenantId, quote: &Quote) -> StoreResult<Option<String>>;

    /// The accepted quote's signed PDF, issued with its signature pages when not yet.
    async fn signed_pdf(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<Option<QuotePdfFile>>;

    /// The uploaded files `ids` name, in order; refused when one is not the tenant's.
    async fn resolve_attachments(
        &self,
        tenant_id: TenantId,
        ids: &[QuoteAttachmentId],
    ) -> StoreResult<Vec<QuoteAttachment>>;

    /// A download link to one of the quote's attachments.
    fn attachment_url(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        attachment_id: QuoteAttachmentId,
    ) -> StoreResult<Option<String>>;
}

struct NoQuoteDocuments;

#[async_trait::async_trait]
impl QuoteDocuments for NoQuoteDocuments {
    async fn pdf_url(&self, _tenant_id: TenantId, _quote: &Quote) -> StoreResult<Option<String>> {
        Ok(None)
    }

    async fn signed_pdf(
        &self,
        _tenant_id: TenantId,
        _quote_id: QuoteId,
    ) -> StoreResult<Option<QuotePdfFile>> {
        Ok(None)
    }

    async fn resolve_attachments(
        &self,
        _tenant_id: TenantId,
        ids: &[QuoteAttachmentId],
    ) -> StoreResult<Vec<QuoteAttachment>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        Err(Report::new(StoreError::InvalidArgument(
            "Attaching files to a quote is not available in this edition".to_string(),
        )))
    }

    fn attachment_url(
        &self,
        _tenant_id: TenantId,
        _quote_id: QuoteId,
        _attachment_id: QuoteAttachmentId,
    ) -> StoreResult<Option<String>> {
        Ok(None)
    }
}

pub fn no_quote_documents() -> Arc<dyn QuoteDocuments> {
    Arc::new(NoQuoteDocuments)
}

/// The footer of the tenant's customer emails, for an edition that changes it.
#[async_trait::async_trait]
pub trait EmailFooter: Send + Sync {
    /// Whether the footer names the software that sent the email.
    async fn attribution(&self, tenant_id: TenantId) -> bool;
}

struct CoreEmailFooter;

#[async_trait::async_trait]
impl EmailFooter for CoreEmailFooter {
    async fn attribution(&self, _tenant_id: TenantId) -> bool {
        true
    }
}

pub fn core_email_footer() -> Arc<dyn EmailFooter> {
    Arc::new(CoreEmailFooter)
}

/// The "Send to" rules of customer emails, for an edition that keeps them. Core's sends every
/// email to everyone.
#[async_trait::async_trait]
pub trait EmailAudiences: Send + Sync {
    /// The entity's rules, shown with its email settings.
    async fn rules(
        &self,
        _store: &Store,
        _tenant_id: TenantId,
        _invoicing_entity_id: InvoicingEntityId,
    ) -> StoreResult<Vec<EmailKindAudience>> {
        Ok(Vec::new())
    }

    /// Whether the entity's rule for `kind` keeps this email from going out, on live data.
    async fn suppresses(
        &self,
        _store: &Store,
        _tenant_id: TenantId,
        _invoicing_entity_id: InvoicingEntityId,
        _kind: EmailKind,
        _subject: AudienceSubject,
    ) -> StoreResult<bool> {
        Ok(false)
    }
}

pub struct EveryoneReceives;

impl EmailAudiences for EveryoneReceives {}

/// What a subscription's usage adds so far to its next invoice, shown with its current period's
/// usage. Core's shows none.
#[async_trait::async_trait]
pub trait UsageCostHooks: Send + Sync {
    async fn running_total(
        &self,
        _services: &Services,
        _organization_id: OrganizationId,
        _details: &SubscriptionDetails,
    ) -> StoreResult<Option<RunningTotal>> {
        Ok(None)
    }
}

pub struct NoUsageCosts;

impl UsageCostHooks for NoUsageCosts {}

pub fn no_usage_costs() -> Arc<dyn UsageCostHooks> {
    Arc::new(NoUsageCosts)
}

/// Signals core screens and billing take part in, kept by the edition's alerting. Core's own
/// has none.
#[async_trait::async_trait]
pub trait SignalHooks: Send + Sync {
    /// Open signals of each of `customer_ids` that has some, keyed by customer.
    async fn open_signals_by_customer(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _customer_ids: &[CustomerId],
        _fx: &FxTable,
    ) -> StoreResult<HashMap<CustomerId, OpenSignals>> {
        Ok(HashMap::new())
    }

    /// In the plan change's transaction, which holds the customer.
    async fn subscription_plan_changed(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        _subscription_id: SubscriptionId,
        _at: NaiveDateTime,
    ) -> StoreResult<()> {
        Ok(())
    }
}

pub struct NoSignalHooks;

impl SignalHooks for NoSignalHooks {}

/// Segments, an Enterprise feature: core rules (audiences, the customer list's `segment`
/// filter) name one and ask who it holds. Core's own knows none.
#[async_trait::async_trait]
pub trait SegmentHooks: Send + Sync {
    async fn members(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _segment_id: SegmentId,
    ) -> StoreResult<Vec<CustomerId>> {
        Err(segments_unavailable())
    }

    /// Refuses a rule naming a segment that is not a live one of the tenant.
    async fn check_live(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _segment_ids: &[SegmentId],
    ) -> StoreResult<()> {
        Err(segments_unavailable())
    }
}

fn segments_unavailable() -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(
        "Segments are part of Meteroid Enterprise".to_string(),
    ))
}

pub struct NoSegmentHooks;

impl SegmentHooks for NoSegmentHooks {}

/// What the edition does when a member leaves an organization.
#[async_trait::async_trait]
pub trait MemberHooks: Send + Sync {
    /// In the removal transaction: what the departing member owns becomes unowned.
    async fn member_released(
        &self,
        _conn: &mut PgConn,
        _organization_id: OrganizationId,
        _user_id: UserId,
    ) -> StoreResult<()> {
        Ok(())
    }
}

pub struct NoMemberHooks;

impl MemberHooks for NoMemberHooks {}

/// Refused by core's own [`CreditControlHooks`]: the usage controls are a module.
pub const USAGE_CONTROLS_UNAVAILABLE: &str = "Usage controls are not available in this edition";

/// The money a refund or dispute took back from a top-up payment, as the customer's notice
/// states it.
pub struct ReversedPayment {
    pub currency: String,
    pub amount_minor: i64,
}

/// An entitlement's monitor as the caller derives it from the current entitlement and window.
#[derive(Debug, Clone, Copy)]
pub struct ExpectedMonitor {
    pub id: Uuid,
    pub window_start: DateTime<Utc>,
    pub limit: Decimal,
    pub grouped: bool,
}

/// A usage monitor's crossing of its limit, still held (announced, not re-armed since).
#[derive(Debug, Clone)]
pub struct LimitCrossing {
    pub monitor_id: Uuid,
    pub window_start: Option<DateTime<Utc>>,
    pub fired_at: DateTime<Utc>,
}

/// What a wallet holds for usage now, in its minor units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalletBalance {
    pub balance_minor: i64,
    pub as_of: DateTime<Utc>,
    /// The usage not invoiced yet is taken out.
    pub live: bool,
}

/// Whose usage a limit counted from a credit balance reads the balance for (ADR 0011 §3.15): the
/// subscription deciding its level, else credit belonging to no subscription; and the feature's
/// product, else credit restricted to no product.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CreditSpender {
    pub subscription_id: Option<SubscriptionId>,
    pub product_id: Option<ProductId>,
}

impl CreditSpender {
    /// Whether the grant can pay this spender's usage.
    pub fn pays(&self, scoped: &diesel_models::customer_credit::ScopedGrantRow) -> bool {
        scoped
            .grant
            .subscription_id
            .is_none_or(|own| self.subscription_id == Some(own))
            && (scoped.product_ids.is_empty()
                || self
                    .product_id
                    .is_some_and(|product| scoped.product_ids.contains(&product)))
    }
}

/// What the live usage controls hold of all of a customer's wallets.
#[derive(Debug, Clone, Default)]
pub struct LiveWallets {
    /// One per wallet, in the order given.
    pub health: Vec<WalletHealth>,
    /// Since when usage is refused, for each wallet whose usage is paused.
    pub usage_paused_at: HashMap<WalletId, DateTime<Utc>>,
    /// Each grant's remaining credit once the usage not invoiced yet is paid.
    pub remaining_by_grant: HashMap<CreditGrantId, i64>,
}

/// The documents of a credit forecast already run for the customer, and whether some were left
/// out, which a credit outlook reads instead of forecasting again.
pub struct ForecastRead<'a> {
    pub(crate) documents: &'a [ForecastDocument],
    pub(crate) partial: bool,
}

impl<'a> ForecastRead<'a> {
    pub(crate) fn new(documents: &'a [ForecastDocument], partial: bool) -> Self {
        Self { documents, partial }
    }

    pub fn documents(&self) -> &'a [ForecastDocument] {
        self.documents
    }

    pub fn partial(&self) -> bool {
        self.partial
    }
}

/// A spend limit a sandbox scenario seeds for a customer, alerting at the default thresholds.
#[derive(Debug, Clone)]
pub struct SeededSpendLimit {
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub currency: String,
    pub amount_minor: i64,
    /// Its owner wants usage to stop at it, rather than only alerts.
    pub stop: bool,
}

/// The usage controls that watch usage live: automatic top-ups, low-balance alerts, pausing usage
/// at zero, live balances and usage monitors. Write methods run in the caller's transaction, at
/// its position, under the customer lock it holds. Core's own runs none of them.
#[async_trait::async_trait]
pub trait CreditControlHooks: Send + Sync {
    /// Whether the edition runs the usage controls: pausing usage, invoicing it up to a cap.
    fn available(&self) -> bool {
        false
    }

    /// After a movement of the wallets' invoiced value; `wallet_ids` are sorted and distinct.
    async fn balance_changed(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _wallet_ids: &[WalletId],
        _now: DateTime<Utc>,
    ) -> StoreResult<()> {
        Ok(())
    }

    /// An automatic top-up's payment funded `wallet`.
    async fn automatic_purchase_settled(
        &self,
        _conn: &mut PgConn,
        _wallet: &CustomerCreditAccountRow,
        _now: DateTime<Utc>,
    ) -> StoreResult<()> {
        Ok(())
    }

    /// An automatic top-up ended without capturing anything; `operation` is its anchor as it was
    /// before it failed. A `replayed` failure happened at `now`, in the past.
    #[allow(clippy::too_many_arguments)]
    async fn automatic_purchase_failed(
        &self,
        _conn: &mut PgConn,
        _lock: &CustomerLock,
        _operation: &CustomerCreditOperationRow,
        _reason: String,
        _decline_kind: Option<DeclineKind>,
        _now: DateTime<Utc>,
        _replayed: bool,
    ) -> StoreResult<()> {
        Ok(())
    }

    /// The payment of a top-up (`operation`) was refunded or disputed.
    async fn purchase_payment_reversed(
        &self,
        _conn: &mut PgConn,
        _lock: &CustomerLock,
        _operation: &CustomerCreditOperationRow,
        _reversed: ReversedPayment,
        _now: DateTime<Utc>,
    ) -> StoreResult<()> {
        Ok(())
    }

    /// The price the credit of the locked customers' wallets sells at changed with their currency.
    async fn wallet_price_changed(
        &self,
        _conn: &mut PgConn,
        _locks: &[&CustomerLock],
        _now: DateTime<Utc>,
    ) -> StoreResult<()> {
        Ok(())
    }

    /// After a credit unit's price or sellability change committed, outside its transaction.
    async fn credit_unit_price_changed(
        &self,
        _store: &Store,
        _tenant_id: TenantId,
        _unit_id: CreditUnitId,
    ) -> StoreResult<()> {
        Ok(())
    }

    /// Applies the live settings of an operator's wallet configuration, after its unit price
    /// (`price_changed` when that moved). Returns the wallet's automatic top-up as it now stands.
    async fn configure_wallet_controls(
        &self,
        conn: &mut PgConn,
        _lock: &CustomerLock,
        command: &ConfigureCreditWallet,
        _price_changed: bool,
        _now: DateTime<Utc>,
    ) -> StoreResult<Option<AutomaticTopUp>> {
        let account =
            CustomerCreditAccountRow::find_by_id(conn, command.tenant_id, command.wallet_id)
                .await?
                .ok_or_else(|| Report::new(StoreError::ValueNotFound("wallet".to_owned())))?;
        // A request repeating the stored settings changes nothing.
        let changes = !matches!(command.auto_top_up, AutoTopUpChange::Keep)
            || command
                .low_balance_thresholds_minor
                .as_ref()
                .is_some_and(|thresholds| *thresholds != account.low_balance_thresholds_minor)
            || command
                .usage_at_zero
                .is_some_and(|usage| UsageAtZeroEnum::from(usage) != account.usage_at_zero);
        if changes {
            return Err(Report::new(StoreError::InvalidArgument(
                USAGE_CONTROLS_UNAVAILABLE.to_owned(),
            )));
        }
        Ok(None)
    }

    /// Some(reason) when an automatic top-up's payment must not be confirmed. Core's own never
    /// confirms one: nothing re-checks its terms.
    async fn confirmation_cancelled(
        &self,
        _store: &Store,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        transaction: &PaymentTransaction,
    ) -> StoreResult<Option<String>> {
        Ok(
            (transaction.payment_type == meteroid_domain::enums::PaymentTypeEnum::AutoTopup)
                .then(|| USAGE_CONTROLS_UNAVAILABLE.to_owned()),
        )
    }

    async fn automatic_top_up(
        &self,
        _conn: &mut PgConn,
        _wallet_id: WalletId,
    ) -> StoreResult<Option<AutomaticTopUp>> {
        Ok(None)
    }

    /// What automatic top-ups charged this calendar month, per wallet with a top-up rule.
    async fn automatic_top_up_month_spend(
        &self,
        _services: &Services,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        _wallets: &[(CreditWallet, Option<AutomaticTopUp>)],
    ) -> StoreResult<HashMap<WalletId, AutoTopUpMonthSpend>> {
        Ok(HashMap::new())
    }

    /// `wallets` are all the customer's wallets: a status depends on every wallet of its currency.
    /// Core's own reads the ledger: no live balance, and usage is never paused.
    async fn live_wallets(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        wallets: &[(CreditWallet, Option<AutomaticTopUp>)],
    ) -> StoreResult<LiveWallets> {
        let mut by_currency: HashMap<String, i64> = HashMap::new();
        for (wallet, _) in wallets {
            let sum = by_currency
                .entry(wallet.currency.trim().to_uppercase())
                .or_default();
            *sum = sum.saturating_add(wallet.available_minor);
        }
        let health = wallets
            .iter()
            .map(|(wallet, _)| WalletHealth {
                wallet_id: wallet.id,
                live: None,
                status: WalletStatus::classify(
                    wallet.available_minor,
                    &wallet.low_balance_thresholds_minor,
                    None,
                    by_currency[&wallet.currency.trim().to_uppercase()],
                    false,
                ),
                live_stale: false,
            })
            .collect();
        Ok(LiveWallets {
            health,
            ..LiveWallets::default()
        })
    }

    /// Each grant's remaining credit once the usage not invoiced yet is paid.
    async fn projected_remaining_by_grant(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
    ) -> StoreResult<HashMap<CreditGrantId, i64>> {
        Ok(HashMap::new())
    }

    /// What `spender` can spend of the wallet, as a limit counted from a credit balance reads it
    /// (ADR 0011 §3.15). Core's own reads the ledger: the usage not invoiced yet is not taken out.
    async fn wallet_balance(
        &self,
        conn: &mut PgConn,
        wallet: &CustomerCreditAccountRow,
        spender: CreditSpender,
        now: DateTime<Utc>,
    ) -> StoreResult<WalletBalance> {
        Ok(WalletBalance {
            balance_minor: crate::repositories::credit::customer_credit::spendable_minor_tx(
                conn, wallet, spender, now,
            )
            .await?,
            as_of: now,
            live: false,
        })
    }

    /// One per currency the customer holds a wallet in.
    async fn live_credit_balances(
        &self,
        _services: &Services,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
    ) -> StoreResult<Vec<LiveCreditBalance>> {
        Ok(Vec::new())
    }

    /// Every wallet of the customer as `subscription_id` can spend it, for its usage of
    /// `product_id` when given; refused when the subscription is another customer's.
    async fn subscription_wallet_balances(
        &self,
        services: &Services,
        tenant_id: TenantId,
        customer_id: CustomerId,
        subscription_id: SubscriptionId,
        _product_id: Option<ProductId>,
    ) -> StoreResult<Vec<SubscriptionWalletBalance>> {
        let mut conn = services.store().get_conn().await?;
        let subscription =
            SubscriptionRow::get_subscription_by_id(&mut conn, &tenant_id, subscription_id)
                .await?
                .subscription;
        if subscription.customer_id != customer_id {
            return Err(Report::new(StoreError::InvalidArgument(
                "the subscription belongs to another customer".to_owned(),
            )));
        }
        Ok(Vec::new())
    }

    /// The credit outlooks of the customer's live subscriptions, from a forecast already run.
    async fn credit_outlooks(
        &self,
        _services: &Services,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        _now: DateTime<Utc>,
        _forecast: ForecastRead<'_>,
    ) -> StoreResult<Vec<CreditOutlook>> {
        Ok(Vec::new())
    }

    /// The usage the live monitors last computed for the expected entitlement monitors, by
    /// monitor id; the caller reads metering for the others.
    async fn entitlement_monitor_usage(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        _expected: &[ExpectedMonitor],
        _now: DateTime<Utc>,
    ) -> StoreResult<HashMap<Uuid, Decimal>> {
        Ok(HashMap::new())
    }

    /// The limit crossings `monitor_ids` still hold.
    async fn held_limit_crossings(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _monitor_ids: &[Uuid],
    ) -> StoreResult<Vec<LimitCrossing>> {
        Ok(Vec::new())
    }

    /// Seeds a sandbox scenario's spend limit. Core's own seeds none: limits are usage controls.
    async fn seed_spend_limit(
        &self,
        _services: &Services,
        _limit: SeededSpendLimit,
    ) -> StoreResult<()> {
        Ok(())
    }

    /// The customer's spend limits whose spend reached their amount, for the entitlement check
    /// to report. Meteroid never denies a check for them.
    async fn spend_limits_reached(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
    ) -> StoreResult<Vec<meteroid_domain::entitlement_checks::SpendLimitReading>> {
        Ok(Vec::new())
    }

    /// The live parts of a check (ADR 0011 §3.14): monitor-read usage per level and
    /// credit denials. `None` keeps core's answer, read at check time.
    async fn live_check(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        _request: &LiveCheckRequest,
        _now: DateTime<Utc>,
    ) -> StoreResult<Option<LiveCheck>> {
        Ok(None)
    }

    /// After an app count write committed for `paths` (`''` is the customer).
    async fn app_count_changed(
        &self,
        _conn: &mut PgConn,
        _tenant_id: TenantId,
        _customer_id: CustomerId,
        _feature_id: FeatureId,
        _paths: &[String],
        _now: DateTime<Utc>,
    ) -> StoreResult<()> {
        Ok(())
    }
}

/// A module keeping times derived from a customer's days (ADR-0029): when the customer's zones
/// change, it moves them in the caller's transaction, under the customer lock it holds.
#[async_trait::async_trait]
pub trait TimezoneHooks: Send + Sync {
    /// The customer's zones change from `before` to `after`, both its full histories; nothing
    /// before `from` moves.
    async fn timezone_changed_tx(
        &self,
        conn: &mut PgConn,
        lock: &CustomerLock,
        before: &common_domain::timezone_history::TimezoneHistory,
        after: &common_domain::timezone_history::TimezoneHistory,
        from: DateTime<Utc>,
    ) -> StoreResult<()>;
}

pub struct NoCreditControls;

impl CreditControlHooks for NoCreditControls {}

/// The hooks modules give the store, each with core's own when no module does.
#[derive(Clone)]
pub struct StoreHooks {
    pub signals: Arc<dyn SignalHooks>,
    pub members: Arc<dyn MemberHooks>,
    pub credit: Arc<dyn CreditControlHooks>,
    pub segments: Arc<dyn SegmentHooks>,
    pub email_audiences: Arc<dyn EmailAudiences>,
    /// Every module keeping times derived from a customer's days.
    pub timezone: Vec<Arc<dyn TimezoneHooks>>,
    /// Every module's configuration tables, copied after core's.
    pub tenant_copy: Vec<ModuleTenantCopy>,
}

/// What a tenant copy does with each table a module owns: every table with a `tenant_id`
/// is copied or named here, which a test of the edition checks.
#[derive(Clone, Copy, Default)]
pub struct ModuleTenantCopy {
    pub catalog: &'static [diesel_models::query::tenant_copy::CopiedTable],
    pub invoicing: &'static [diesel_models::query::tenant_copy::CopiedTable],
    pub not_copied: &'static [&'static str],
}

impl Default for StoreHooks {
    fn default() -> Self {
        Self {
            timezone: Vec::new(),
            signals: Arc::new(NoSignalHooks),
            members: Arc::new(NoMemberHooks),
            credit: Arc::new(NoCreditControls),
            segments: Arc::new(NoSegmentHooks),
            email_audiences: Arc::new(EveryoneReceives),
            tenant_copy: Vec::new(),
        }
    }
}
