//! What an immediate plan change settles of what the old plan billed in advance: the unused part
//! of its fees, credited on notes against the invoices that billed them (their tax
//! reversed as it was charged), and the credit of its packs tied to the period, removed once it
//! paid the usage up to the change, the fee credited no higher than the unused paid credit.
//!
//! An invoice of the period still a draft at the change is settled the same way once issued,
//! from what the change recorded: the components it closed and its plan switch.
use crate::repositories::credit::customer_credit::{
    self as credit, LockedGrants, PeriodCreditRemoval, list_grants_tx, lock_customer_tx,
    lock_grants_tx, normalized_currency,
};
use crate::repositories::credit_notes::CreditLineItem;
use crate::services::Services;
use crate::services::clients::usage::UsageClient;
use crate::services::credit::expiry_settlement::{
    EndingFold, fold_ending_grants, read_ending_usage, settle_ending_grants_tx,
};
use crate::services::evaluate::change::{Change, GiveBack, change_credits};
use crate::services::invoice_lines::minimum;
use crate::services::served_usage::{RecordingUsage, UsageReads};
use crate::services::subscriptions::amendment::{
    PeriodCreditContext, gather_period_credit_context, issued_at_for,
};
use crate::services::subscriptions::plan_change::PreparedPlanChange;
use crate::services::subscriptions::proration::{DayFraction, is_period_tied};
use crate::store::PgConn;
use billing_core::credit::allocation::Classification;
use billing_core::give_back::{self, PackGrant};
use chrono::{DateTime, NaiveDate, Utc};
use common_domain::ids::{
    BaseId, CreditGrantId, CreditNoteId, CustomerId, InvoiceId, SubscriptionAddOnId,
    SubscriptionId, TenantId,
};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::customer_credit::CustomerCreditGrantRow;
use diesel_models::lock::CustomerLock;
use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
use diesel_models::subscription_events::SettlingEnding;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::credit::source;
use meteroid_domain::credit_notes::CreditNote;
use meteroid_domain::credit_units::CreditUnitRef;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::errors::StoreError;
use meteroid_domain::invoice_lines::LineItem;
use meteroid_domain::subscription_changes::{PackChange, PackChangeKind};
use meteroid_domain::{
    Invoice, LineItemKind, Subscription, SubscriptionAddOn, SubscriptionDetails,
};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) use meteroid_domain::credit::{
    CANCELLATION_NOTE_REASON, LATE_PAYMENT_NOTE_REASON, PLAN_CHANGE_NOTE_REASON,
};

/// The credit an old pack line funded for the period the change ends early.
#[derive(Debug, Clone)]
pub(crate) struct OutgoingPack {
    pub name: String,
    pub invoice_id: InvoiceId,
    pub line_local_id: String,
    pub unit: Option<CreditUnitRef>,
    /// Decimal places of the credit: the unit's, or the invoice currency's.
    pub precision: u8,
    /// Subtotal of the pack line credited back.
    pub fee_credit: i64,
    /// The line's grants, as the usage up to the change left them.
    pub grants: Vec<CustomerCreditGrantRow>,
}

impl OutgoingPack {
    pub(crate) fn changes(&self) -> Vec<PackChange> {
        let mut changes: Vec<PackChange> = self
            .grants
            .iter()
            .filter(|grant| grant.remaining > 0)
            .map(|grant| PackChange {
                name: self.name.clone(),
                kind: PackChangeKind::CreditRemoved,
                amount_cents: 0,
                credit_minor: grant.remaining,
                credit_unit: self.unit.clone(),
                credit_precision: self.precision,
                promotional: grant.classification != PAID,
            })
            .collect();
        if self.fee_credit > 0 {
            changes.push(PackChange {
                name: self.name.clone(),
                kind: PackChangeKind::FeeCredit,
                amount_cents: -self.fee_credit,
                credit_minor: 0,
                credit_unit: self.unit.clone(),
                credit_precision: self.precision,
                promotional: false,
            });
        }
        changes
    }
}

const PAID: &str = "PAID";

/// What an immediate cancellation records to settle later the lines of invoices still drafts then.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct CancellationRecord {
    /// The instant the subscription's usage and credit end.
    pub settle_at: DateTime<Utc>,
    /// The period the cancellation ended early.
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
}

async fn record_notes(
    conn: &mut PgConn,
    kind: SettlingEnding,
    subscription_id: SubscriptionId,
    at: NaiveDate,
    notes: &[CreditNote],
) -> StoreResult<()> {
    if notes.is_empty() {
        return Ok(());
    }
    let ids: Vec<uuid::Uuid> = notes.iter().map(|note| note.id.as_uuid()).collect();
    diesel_models::subscription_events::SubscriptionEventRow::record_ending_notes(
        conn,
        kind,
        subscription_id,
        at,
        &ids,
    )
    .await?;
    Ok(())
}

/// A pack line's grants as the core's give-back reads them.
fn pack_grants(grants: &[CustomerCreditGrantRow]) -> Vec<PackGrant> {
    grants
        .iter()
        .map(|grant| PackGrant {
            face: grant.amount,
            classification: if grant.classification == PAID {
                Classification::Paid
            } else {
                Classification::Promotional
            },
            left: grant.remaining,
        })
        .collect()
}

/// What an immediate plan change or cancellation at `at` stops of the old plan, by lineage.
#[derive(Debug, Clone)]
pub(crate) struct Ending {
    pub kind: PeriodCreditRemoval,
    /// The day fees are prorated from: the day itself counts as unused.
    pub at: NaiveDate,
    /// The instant the ending packs settle usage up to, and their credit is removed at.
    pub settle_at: DateTime<Utc>,
    /// Whether a shortfall that prepaid the period (invoices written before the true-up) is
    /// credited by the time left (cancellation only).
    pub credits_minimum: bool,
    /// Packs tied to the period.
    pub tied_packs: HashSet<String>,
    /// How far back, in months, a line billing it in advance may start.
    pub reach_months: u32,
    /// The change its fees' give-backs are reconciled from, once its facts are written; without
    /// one (a preview's) they give back nothing here.
    pub from_facts: Option<Change>,
    /// An immediate amendment's: its notes are the amendment's.
    pub amendment: bool,
}

impl Ending {
    fn of_change(prepared: &PreparedPlanChange, at: NaiveDate) -> Self {
        let carried: Vec<String> = prepared
            .carried
            .values()
            .map(|root| root.to_string())
            .collect();
        let mut ending = Self::of_components(
            PeriodCreditRemoval::PlanChange,
            &prepared.subscription_details,
            &carried,
            at,
            prepared
                .subscription_details
                .subscription
                .timezone_history
                .start_of(at),
        );
        ending.end_add_ons(&prepared.ending_add_ons);
        ending
    }

    fn end_add_ons(&mut self, add_ons: &[SubscriptionAddOn]) {
        for add_on in add_ons.iter().filter(|a| is_period_tied(&a.fee)) {
            self.tied_packs.insert(add_on.lineage().to_string());
        }
        self.reach_months = add_ons
            .iter()
            .map(|a| reach(&a.period))
            .fold(self.reach_months, u32::max);
    }

    /// An immediate cancellation: every component and add-on ends, each fee giving back its
    /// unused time as the facts read it. A true-up is never credited; a shortfall that prepaid the
    /// period before the true-up gives its unused days back like a fee.
    pub(crate) fn of_cancellation(
        details: &SubscriptionDetails,
        at: NaiveDate,
        settle_at: DateTime<Utc>,
        credits_minimum: bool,
    ) -> Self {
        let mut ending = Self::of_components(
            PeriodCreditRemoval::Cancellation,
            details,
            &[],
            at,
            settle_at,
        );
        ending.end_add_ons(&details.add_ons);
        ending.credits_minimum = credits_minimum;
        ending.from_facts = Some(Change::of_ending(at, settle_at));
        ending
    }

    fn of_components(
        kind: PeriodCreditRemoval,
        details: &SubscriptionDetails,
        carried: &[String],
        at: NaiveDate,
        settle_at: DateTime<Utc>,
    ) -> Self {
        let components = &details.price_components;
        Ending {
            kind,
            at,
            settle_at,
            credits_minimum: false,
            tied_packs: components
                .iter()
                .filter(|c| is_period_tied(&c.fee))
                .map(|c| c.lineage().to_string())
                .filter(|lineage| !carried.contains(lineage))
                .collect(),
            reach_months: components
                .iter()
                .map(|c| reach(&c.period))
                .max()
                .unwrap_or(0),
            from_facts: None,
            amendment: false,
        }
    }

    /// What the plan switch at `at` recorded: the components it closed whose lineage stops
    /// there (one carried over continues it).
    async fn of_switch(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        timezone_history: &TimezoneHistory,
        at: NaiveDate,
    ) -> StoreResult<Self> {
        use diesel_models::subscription_components::SubscriptionComponentRow;
        if diesel_models::subscription_events::SubscriptionEventRow::settling_switches_are_amendments(
            conn,
            subscription_id,
            at,
        )
        .await?
        {
            return Self::of_amendment(conn, subscription_id, timezone_history, at).await;
        }
        let rows = SubscriptionComponentRow::list_component_history_for_period(
            conn,
            &subscription_id,
            at.pred_opt().unwrap_or(at),
            at.succ_opt().unwrap_or(at),
        )
        .await?;
        let mut ending = Ending {
            kind: PeriodCreditRemoval::PlanChange,
            at,
            settle_at: timezone_history.start_of(at),
            credits_minimum: false,
            tied_packs: HashSet::new(),
            reach_months: 0,
            from_facts: Some(
                Change {
                    previous_period_start:
                        diesel_models::subscription_events::SubscriptionEventRow::cut_period_start(
                            conn,
                            subscription_id,
                            at,
                        )
                        .await?,
                    ..Change::of_rows(timezone_history, at, GiveBack::Unused, "plan change")
                }
                .read_now(),
            ),
            amendment: false,
        };
        let last_day = at.pred_opt().unwrap_or(at);
        let add_ons = SubscriptionAddOnRow::list_add_on_history_for_period(
            conn,
            &subscription_id,
            last_day,
            at.succ_opt().unwrap_or(at),
        )
        .await?;
        let continued: HashSet<SubscriptionAddOnId> = add_ons
            .iter()
            .filter(|row| row.effective_to.is_none_or(|to| to > at))
            .map(|row| row.lineage_id.unwrap_or(row.id))
            .collect();
        let (components, closed_add_ons) = crate::repositories::subscriptions::resolve_rows_on(
            conn,
            tenant_id,
            rows.into_iter()
                .filter(|row| row.effective_to == Some(at))
                .collect(),
            add_ons
                .into_iter()
                .filter(|row| row.effective_to == Some(at))
                .collect(),
            last_day,
        )
        .await?;
        for component in components {
            let root = component.lineage();
            if SubscriptionComponentRow::lineage_ended_on(conn, root).await? != Some(at) {
                continue;
            }
            ending.reach_months = ending.reach_months.max(reach(&component.period));
            if is_period_tied(&component.fee) {
                ending.tied_packs.insert(root.to_string());
            }
        }
        for add_on in closed_add_ons {
            if continued.contains(&add_on.lineage()) {
                continue;
            }
            ending.reach_months = ending.reach_months.max(reach(&add_on.period));
            if is_period_tied(&add_on.fee) {
                ending.tied_packs.insert(add_on.lineage().to_string());
            }
        }
        Ok(ending)
    }
}

impl Ending {
    /// What an immediate amendment at `at` settles on invoices issued after it: each fee it
    /// changed reconciled as the amendment reconciles it, latest lines first, its packs left out.
    async fn of_amendment(
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        timezone_history: &TimezoneHistory,
        at: NaiveDate,
    ) -> StoreResult<Self> {
        use diesel_models::subscription_components::SubscriptionComponentRow;
        let (from, until) = (at.pred_opt().unwrap_or(at), at.succ_opt().unwrap_or(at));
        let components = SubscriptionComponentRow::list_component_history_for_period(
            conn,
            &subscription_id,
            from,
            until,
        )
        .await?
        .into_iter()
        .filter(|row| row.effective_to == Some(at))
        .map(|row| {
            reach(&meteroid_domain::enums::SubscriptionFeeBillingPeriod::from(
                row.period,
            ))
        });
        let add_ons = SubscriptionAddOnRow::list_add_on_history_for_period(
            conn,
            &subscription_id,
            from,
            until,
        )
        .await?
        .into_iter()
        .filter(|row| row.effective_to == Some(at))
        .map(|row| {
            reach(&meteroid_domain::enums::SubscriptionFeeBillingPeriod::from(
                row.period,
            ))
        });
        Ok(Ending {
            kind: PeriodCreditRemoval::PlanChange,
            at,
            settle_at: timezone_history.start_of(at),
            credits_minimum: false,
            tied_packs: HashSet::new(),
            reach_months: components.chain(add_ons).max().unwrap_or(0),
            from_facts: Some(
                Change::of_rows(timezone_history, at, GiveBack::LatestFirst, "amendment")
                    .without_packs()
                    .read_now(),
            ),
            amendment: true,
        })
    }
}

/// How many months back an ending of a fee of `period` reaches: its own period's, none for a fee
/// billed once.
fn reach(period: &meteroid_domain::enums::SubscriptionFeeBillingPeriod) -> u32 {
    period
        .as_billing_period_opt()
        .map_or(0, |period| period.as_months())
}

/// How far back a cancellation on `at` reaches: the longest cadence of the fees in force from it
/// to `until`, a fee a later change ended included, as a backdated ending gives it back too.
async fn reach_of_rows_from(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
    at: NaiveDate,
    until: NaiveDate,
) -> StoreResult<u32> {
    use diesel_models::subscription_components::SubscriptionComponentRow;
    use meteroid_domain::enums::SubscriptionFeeBillingPeriod;
    let until = until.max(at.succ_opt().unwrap_or(at));
    let components = SubscriptionComponentRow::list_component_history_for_period(
        conn,
        &subscription_id,
        at,
        until,
    )
    .await?
    .into_iter()
    .map(|row| reach(&SubscriptionFeeBillingPeriod::from(row.period)));
    let add_ons =
        SubscriptionAddOnRow::list_add_on_history_for_period(conn, &subscription_id, at, until)
            .await?
            .into_iter()
            .map(|row| reach(&SubscriptionFeeBillingPeriod::from(row.period)));
    Ok(components.chain(add_ons).max().unwrap_or(0))
}

/// The invoices an ending is settled against.
#[derive(Debug, Clone)]
pub(crate) struct EndingScope {
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    pub timezone_history: TimezoneHistory,
    pub currency: String,
    /// Billing period starts in `[from, to)`.
    pub from: NaiveDate,
    pub to: NaiveDate,
}

impl EndingScope {
    /// The period of the change, reaching back one longest cadence: a quarterly pack of a monthly
    /// subscription was billed before it. None when the change is at the period's end.
    fn of_subscription(subscription: &Subscription, ending: &Ending) -> Option<Self> {
        let to = subscription
            .current_period_end
            .filter(|end| ending.at < *end)?;
        let from = ending
            .at
            .checked_sub_months(chrono::Months::new(ending.reach_months))
            .map_or(subscription.current_period_start, |from| {
                from.min(subscription.current_period_start)
            });
        Some(EndingScope {
            tenant_id: subscription.tenant_id,
            customer_id: subscription.customer_id,
            subscription_id: subscription.id,
            timezone_history: subscription.timezone_history.clone(),
            currency: subscription.currency.clone(),
            from,
            to,
        })
    }
}

/// What an immediate change would settle of the old plan's packs, as a preview reads it: their
/// fees' give-backs are the facts' (`change_documents`).
#[derive(Debug, Clone, Default)]
pub(crate) struct OutgoingEstimate {
    pub packs: Vec<OutgoingPack>,
}

impl OutgoingEstimate {
    /// The packs' fees as the change's notes credit them.
    pub(crate) fn fee_credits(&self) -> Vec<(InvoiceId, CreditLineItem)> {
        self.packs
            .iter()
            .filter(|pack| pack.fee_credit > 0)
            .map(|pack| {
                (
                    pack.invoice_id,
                    CreditLineItem::Amount {
                        local_id: pack.line_local_id.clone(),
                        amount_cents: pack.fee_credit,
                    },
                )
            })
            .collect()
    }
}

/// The lines a plan change already credited, with how much: the notes its switches recorded.
#[derive(Debug, Default)]
struct Settled {
    credited: HashMap<String, i64>,
}

impl Settled {
    async fn read(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        ctx: &PeriodCreditContext,
    ) -> StoreResult<Self> {
        use diesel_models::credit_notes::CreditNoteRow;
        use diesel_models::enums::CreditNoteStatus;
        let ours: HashSet<uuid::Uuid> =
            diesel_models::subscription_events::SubscriptionEventRow::list_ending_note_ids(
                conn,
                subscription_id,
            )
            .await?
            .into_iter()
            .collect();
        let mut credited = HashMap::new();
        if ours.is_empty() {
            return Ok(Settled { credited });
        }
        for invoice in &ctx.invoices {
            for note in CreditNoteRow::list_by_invoice_id(conn, tenant_id, invoice.id).await? {
                if !ours.contains(&note.id.as_uuid()) || note.status == CreditNoteStatus::Draft {
                    continue;
                }
                let counted = note.status == CreditNoteStatus::Finalized;
                let lines: Vec<LineItem> =
                    serde_json::from_value(note.line_items).map_err(|e| {
                        Report::new(StoreError::SerdeError(
                            "Failed to deserialize credit note line items".to_string(),
                            e,
                        ))
                    })?;
                for line in lines {
                    let amount = if counted {
                        line.amount_subtotal.saturating_neg().max(0)
                    } else {
                        0
                    };
                    *credited.entry(line.local_id).or_insert(0) += amount;
                }
            }
        }
        Ok(Settled { credited })
    }

    fn contains(&self, line: &LineItem) -> bool {
        self.credited.contains_key(&line.local_id)
    }
}

fn credit_items(credits: Vec<(String, i64)>) -> Vec<CreditLineItem> {
    credits
        .into_iter()
        .map(|(local_id, amount_cents)| CreditLineItem::Amount {
            local_id,
            amount_cents,
        })
        .collect()
}

/// The old fees' credits on the lines of `ctx`, reconciled from the ending's facts (R-077,
/// R-080); none before they are written, as a preview's packs are read without them.
fn ending_fee_items(
    ctx: &PeriodCreditContext,
    from_facts: Option<&[(InvoiceId, CreditLineItem)]>,
) -> Vec<CreditLineItem> {
    from_facts
        .unwrap_or_default()
        .iter()
        .filter(|(_, item)| ctx.line_to_invoice.contains_key(item.local_id()))
        .map(|(_, item)| item.clone())
        .collect()
}

/// What an ending credits beside its fees' give-backs, from what it read: on a cancellation a
/// shortfall charged up front by its unused days (R-077), then each ended pack's fee capped by its
/// unused paid credit, each with the invoice that billed its line. The settlement issues these and
/// its preview credits the same (`preview_cancellation_credits`), so the two notes agree.
fn credits_beyond_fees(
    ending: &Ending,
    ctx: &PeriodCreditContext,
    settled: &Settled,
    packs: &[OutgoingPack],
) -> Vec<(InvoiceId, CreditLineItem)> {
    let shortfalls = shortfall_credit_items(ending, ctx, settled)
        .into_iter()
        .filter_map(|item| {
            ctx.line_to_invoice
                .get(item.local_id())
                .map(|invoice| (*invoice, item))
        });
    let packs = packs.iter().filter(|pack| pack.fee_credit > 0).map(|pack| {
        (
            pack.invoice_id,
            CreditLineItem::Amount {
                local_id: pack.line_local_id.clone(),
                amount_cents: pack.fee_credit,
            },
        )
    });
    shortfalls.chain(packs).collect()
}

/// On a cancellation, the credit of a shortfall charged up front that prepaid its period (R-077).
fn shortfall_credit_items(
    ending: &Ending,
    ctx: &PeriodCreditContext,
    settled: &Settled,
) -> Vec<CreditLineItem> {
    if !ending.credits_minimum {
        return Vec::new();
    }
    let lines = ctx.issued_lines(|id| settled.credited.get(id).copied());
    credit_items(give_back::shortfalls(ending.at, &lines))
}

/// The old packs tied to the period whose line covers the change and that no change settled yet,
/// by the denomination they funded. Packs carried over unchanged are left alone.
fn tied_pack_lines<'a>(
    ctx: &'a PeriodCreditContext,
    ending: &Ending,
    settled: &Settled,
) -> BTreeMap<String, Vec<(&'a LineItem, InvoiceId)>> {
    let at = ending.at;
    let mut by_denomination: BTreeMap<String, Vec<(&LineItem, InvoiceId)>> = BTreeMap::new();
    for line in &ctx.all_lines {
        let tied_line = line.kind == LineItemKind::Credit
            && line.amount_subtotal >= 0
            && line.start_date <= at
            && at < line.end_date
            && !settled.contains(line)
            && ctx
                .line_lineage
                .get(&line.local_id)
                .is_some_and(|key| ending.tied_packs.contains(key));
        let Some(invoice) = ctx
            .line_to_invoice
            .get(&line.local_id)
            .and_then(|id| ctx.invoices.iter().find(|invoice| invoice.id == *id))
            .filter(|_| tied_line)
        else {
            continue;
        };
        let denomination = line.credit_grant_unit.as_ref().map_or_else(
            || normalized_currency(&invoice.currency),
            |unit| normalized_currency(&unit.code),
        );
        by_denomination
            .entry(denomination)
            .or_default()
            .push((line, invoice.id));
    }
    by_denomination
}

/// Whether an invoice of the subscription not issued yet bills across `at`: its settlement waits.
async fn has_unissued_lines_across(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    at: NaiveDate,
) -> StoreResult<bool> {
    let drafts = diesel_models::invoices::InvoiceRow::list_unissued_started_by(
        conn,
        tenant_id,
        subscription_id,
        at,
    )
    .await?;
    for draft in drafts {
        let draft: Invoice = draft.try_into()?;
        if draft
            .line_items
            .iter()
            .any(|line| line.start_date <= at && at < line.end_date)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn of_line(grant: &CustomerCreditGrantRow, line: &LineItem, invoice: InvoiceId) -> bool {
    grant.invoice_id == Some(invoice)
        && grant.line_local_id.as_deref() == Some(line.local_id.as_str())
        && matches!(
            grant.source_kind.as_str(),
            source::CREDIT_PURCHASE | source::INCLUDED_CREDIT
        )
}

/// Whether an ending settles `grant`'s pack up to it now. A plan change removes the pack, so it
/// always does; a cancellation only to cap the fee credit by the unused paid credit: the rest ends
/// with the subscription and the sweep settles it once, late usage included.
fn settles_now(ending: &Ending, grant: &CustomerCreditGrantRow) -> bool {
    match ending.kind {
        PeriodCreditRemoval::PlanChange | PeriodCreditRemoval::LatePayment => true,
        PeriodCreditRemoval::Cancellation => grant.classification == PAID,
    }
}

/// The face of a paid grant the refunded money (`refunded_net`, at the grant's cost) un-bills.
fn refunded_face(grant: &CustomerCreditGrantRow, refunded_net: i64) -> i64 {
    let face = match grant.cost_minor {
        Some(cost) if cost > 0 => (Decimal::from(refunded_net) * Decimal::from(grant.amount)
            / Decimal::from(cost))
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .to_i64()
        .unwrap_or(refunded_net),
        _ => refunded_net,
    };
    face.clamp(0, grant.remaining.max(0))
}

/// The denominations of the ended packs whose credit is left to settle, or not funded yet: their
/// usage is read before the locks.
fn owed_denominations(
    ctx: &PeriodCreditContext,
    ending: &Ending,
    settled: &Settled,
    grants: &[CustomerCreditGrantRow],
) -> Vec<String> {
    let mut owed_packs = tied_pack_lines(ctx, ending, settled);
    // A pack whose credit is all gone has nothing left to settle.
    owed_packs.retain(|_, lines| {
        lines.retain(|(line, invoice)| {
            let mut of_this = grants
                .iter()
                .filter(|g| of_line(g, line, *invoice))
                .peekable();
            of_this.peek().is_none()
                || of_this.any(|grant| grant.remaining > 0 && settles_now(ending, grant))
        });
        !lines.is_empty()
    });
    owed_packs.into_keys().collect()
}

/// The grants of `lines` the ending settles up to it now: those of a line with credit left to
/// settle.
fn ending_grant_ids(
    lines: &[(&LineItem, InvoiceId)],
    grants: &LockedGrants,
    ending: &Ending,
) -> Vec<CreditGrantId> {
    let settling: Vec<&(&LineItem, InvoiceId)> = lines
        .iter()
        .filter(|(line, invoice)| {
            grants.iter().any(|scoped| {
                of_line(&scoped.grant, line, *invoice)
                    && scoped.grant.remaining > 0
                    && settles_now(ending, &scoped.grant)
            })
        })
        .collect();
    grants
        .iter()
        .filter(|scoped| {
            settling
                .iter()
                .any(|(line, invoice)| of_line(&scoped.grant, line, *invoice))
        })
        .map(|scoped| scoped.grant.id)
        .collect()
}

/// Each pack line's give-back (OQ1) from its grants as the settlement of the usage up to the
/// ending left them (D3).
fn outgoing_packs(
    lines: Vec<(&LineItem, InvoiceId)>,
    grants: &LockedGrants,
    ctx: &PeriodCreditContext,
    ending: &Ending,
    currency_precision: u8,
) -> Vec<OutgoingPack> {
    let mut packs = Vec::new();
    for (line, invoice_id) in lines {
        let line_grants: Vec<CustomerCreditGrantRow> = grants
            .iter()
            .filter(|scoped| of_line(&scoped.grant, line, invoice_id))
            .map(|scoped| scoped.grant.clone())
            .collect();
        let already = ctx
            .already_credited
            .get(&line.local_id)
            .copied()
            .unwrap_or(0);
        // What is left of the line after earlier notes; an included pack, or a line
        // discounted whole, was paid nothing and gives nothing back.
        let billed = if line.credit_grant_included || line.taxable_amount <= 0 {
            0
        } else {
            (line.amount_subtotal - already).max(0)
        };
        let fee_credit = give_back::pack(
            billed,
            DayFraction::remaining(line.start_date, line.end_date, ending.at),
            &pack_grants(&line_grants),
        );
        packs.push(OutgoingPack {
            name: line.name.clone(),
            invoice_id,
            line_local_id: line.local_id.clone(),
            unit: line.credit_grant_unit.clone(),
            precision: line
                .credit_grant_unit
                .as_ref()
                .map_or(currency_precision, |unit| unit.precision),
            fee_credit,
            grants: line_grants,
        });
    }
    packs
}

/// What an ending settles, under the locks it took.
struct PlannedEnding {
    lock: CustomerLock,
    ctx: PeriodCreditContext,
    /// The fees' give-backs, reconciled from the ending's facts.
    fee_items: Vec<CreditLineItem>,
    /// What it credits beside them (`credits_beyond_fees`).
    beyond_fees: Vec<CreditLineItem>,
    packs: Vec<OutgoingPack>,
    /// By credited line, the day the time its note gives back starts.
    credited_from: HashMap<String, NaiveDate>,
}

/// What an ending reads before it settles anything, locked or not: the period's invoices, the
/// lines its earlier notes credited, and its packs as the usage up to it leaves them.
struct EndingReads {
    ctx: PeriodCreditContext,
    settled: Settled,
    packs: Vec<OutgoingPack>,
}

/// When the cancellation of `subscription_id` was requested, which its row records apart from
/// when it was written; now when none is recorded.
async fn cancellation_requested_at(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<DateTime<Utc>> {
    use diesel_models::subscription_facts::{ENDING_CANCEL, SubscriptionEndingRow};
    // At most one per subscription (keyed by kind): the one whose ending is settled, at its `at`.
    Ok(
        SubscriptionEndingRow::list_of(conn, tenant_id, subscription_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .find(|row| row.kind == ENDING_CANCEL)
            .map_or_else(common_clock::now, |row| row.requested_at.and_utc()),
    )
}

/// What an immediate cancellation on `at` ends, and the invoices it is settled against; none when
/// its day is the period's end. The cancellation's settlement and its preview both start here.
async fn cancellation_ending(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    at: NaiveDate,
    settle_at: DateTime<Utc>,
) -> StoreResult<Option<(Ending, EndingScope)>> {
    let prepaid = minimum::up_front_shortfalls_prepaid(conn, details).await?;
    let mut ending = Ending::of_cancellation(details, at, settle_at, prepaid);
    if let Some(end) = details.subscription.current_period_end {
        let reach = reach_of_rows_from(conn, details.subscription.id, at, end).await?;
        ending.reach_months = ending.reach_months.max(reach);
    }
    Ok(EndingScope::of_subscription(&details.subscription, &ending).map(|scope| (ending, scope)))
}

impl Services {
    /// Settles, inside the change's transaction, what the old plan billed for the rest of the
    /// period. Returns the credit notes issued. A change at the period's end settles nothing.
    pub(crate) async fn settle_outgoing_components_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        prepared: &PreparedPlanChange,
        change_date: NaiveDate,
    ) -> StoreResult<Vec<CreditNoteId>> {
        let mut ending = Ending::of_change(prepared, change_date);
        ending.from_facts = Some(prepared.billing_change(change_date));
        let Some(scope) =
            EndingScope::of_subscription(&prepared.subscription_details.subscription, &ending)
        else {
            return Ok(vec![]);
        };
        // Held to the commit: an invoice of the period issued meanwhile (which locks the customer
        // first) is either issued before, and credited now, or after, and sees this change.
        lock_customer_tx(conn, scope.tenant_id, scope.customer_id).await?;
        let requested_at = prepared.requested_at.unwrap_or_else(common_clock::now);
        let notes = self
            .settle_ending_tx(conn, actor, &scope, &ending, requested_at)
            .await?;
        Ok(notes.into_iter().map(|note| note.id).collect())
    }

    /// Settles, inside the cancellation's transaction, what the subscription billed in advance for
    /// the rest of the period, exactly as an immediate plan change to nothing would: its fees and
    /// minimum by the time left, its period packs capped by their unused paid credit.
    pub(crate) async fn settle_cancelled_components_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        details: &SubscriptionDetails,
        at: NaiveDate,
        settle_at: DateTime<Utc>,
    ) -> StoreResult<Vec<CreditNoteId>> {
        let Some((ending, scope)) = cancellation_ending(conn, details, at, settle_at).await? else {
            return Ok(vec![]);
        };
        lock_customer_tx(conn, scope.tenant_id, scope.customer_id).await?;
        let requested_at =
            cancellation_requested_at(conn, scope.tenant_id, scope.subscription_id).await?;
        let notes = self
            .settle_ending_tx(conn, actor, &scope, &ending, requested_at)
            .await?;
        Ok(notes.into_iter().map(|note| note.id).collect())
    }

    /// Settles what the immediate plan changes recorded for its subscriptions ended of the lines
    /// `invoice` bills, once issued: a period invoice still a draft at a change is credited as an
    /// issued one was then. True when a note was issued.
    pub(crate) async fn settle_plan_change_endings_for_invoice_tx(
        &self,
        conn: &mut PgConn,
        invoice: &Invoice,
    ) -> StoreResult<bool> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            // A true-up of an earlier period is no line a change ends (R-022): it widens no span.
            let span = |lines: &[LineItem], period_start: NaiveDate| {
                let ended = || {
                    lines.iter().filter(|line| {
                        line.kind != LineItemKind::MinimumShortfall
                            || minimum::is_up_front(line, period_start)
                    })
                };
                let from = ended().map(|line| line.start_date).min()?;
                let to = ended().map(|line| line.end_date).max()?;
                Some((from, to))
            };
            let mut billed: Vec<(SubscriptionId, NaiveDate, NaiveDate)> = Vec::new();
            match invoice.subscription_id {
                Some(subscription_id) => {
                    if let Some((from, to)) =
                        span(&invoice.line_items, invoice.billing_period_start)
                    {
                        billed.push((subscription_id, from, to));
                    }
                }
                None => {
                    use diesel_models::invoices::InvoiceRow;
                    for child in
                        InvoiceRow::list_consolidated_children(conn, invoice.tenant_id, invoice.id)
                            .await?
                    {
                        let child: Invoice = child.try_into()?;
                        if let (Some(subscription_id), Some((from, to))) = (
                            child.subscription_id,
                            span(&child.line_items, child.billing_period_start),
                        ) {
                            billed.push((subscription_id, from, to));
                        }
                    }
                }
            }
            let mut issued = false;
            for (subscription_id, from, to) in billed {
                use diesel_models::subscription_events::SubscriptionEventRow;
                let switches =
                    SubscriptionEventRow::list_settling_switches(conn, subscription_id, from, to)
                        .await?;
                for at in switches {
                    let notes = self
                        .settle_plan_change_ending_tx(
                            conn,
                            &Actor::System,
                            invoice.tenant_id,
                            subscription_id,
                            at,
                        )
                        .await?;
                    issued |= !notes.is_empty();
                }
                let cancellations =
                    SubscriptionEventRow::list_settling_cancellations(conn, subscription_id, to)
                        .await?;
                for at in cancellations {
                    let notes = self
                        .settle_cancellation_ending_tx(
                            conn,
                            &Actor::System,
                            invoice.tenant_id,
                            subscription_id,
                            at,
                        )
                        .await?;
                    issued |= !notes.is_empty();
                }
            }
            Ok(issued)
        })
        .await
    }

    /// Settles what the plan switch of `subscription_id` at `at` ended and no change settled yet.
    /// Idempotent: what a change already credited or removed is left as is.
    pub(crate) async fn settle_plan_change_ending_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        at: NaiveDate,
    ) -> StoreResult<Vec<CreditNote>> {
        let row = diesel_models::subscriptions::SubscriptionRow::get_subscription_by_id(
            conn,
            &tenant_id,
            subscription_id,
        )
        .await?;
        let timezone_history = row.timezone_history()?;
        let subscription = row.subscription;
        let ending =
            Ending::of_switch(conn, tenant_id, subscription_id, &timezone_history, at).await?;
        let scope = EndingScope {
            tenant_id,
            customer_id: subscription.customer_id,
            subscription_id,
            timezone_history,
            currency: subscription.currency,
            from: at
                .checked_sub_months(chrono::Months::new(ending.reach_months.max(1)))
                .unwrap_or(at),
            to: at.succ_opt().unwrap_or(at),
        };
        let requested_at =
            diesel_models::subscription_events::SubscriptionEventRow::settling_switch_requested_at(
                conn,
                tenant_id,
                subscription_id,
                at,
            )
            .await?
            .map_or_else(common_clock::now, |requested| requested.and_utc());
        let notes = self
            .settle_ending_tx(conn, actor, &scope, &ending, requested_at)
            .await?;
        record_notes(
            conn,
            SettlingEnding::PlanChange,
            subscription_id,
            at,
            &notes,
        )
        .await?;
        Ok(notes)
    }

    /// Settles what an amendment scheduled for the period's end on `at`, at `requested_at`, ended,
    /// as an immediate amendment that day does: a longer period of a fee it changed gives back
    /// what was billed past `at`. Idempotent.
    pub(crate) async fn settle_scheduled_amendment_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        at: NaiveDate,
        requested_at: DateTime<Utc>,
    ) -> StoreResult<Vec<CreditNote>> {
        let row = diesel_models::subscriptions::SubscriptionRow::get_subscription_by_id(
            conn,
            &tenant_id,
            subscription_id,
        )
        .await?;
        let timezone_history = row.timezone_history()?;
        let subscription = row.subscription;
        let mut ending = Ending::of_amendment(conn, subscription_id, &timezone_history, at).await?;
        ending.from_facts = Some(
            Change::of_rows(&timezone_history, at, GiveBack::LatestFirst, "amendment")
                .without_packs()
                .without_documents(),
        );
        let scope = EndingScope {
            tenant_id,
            customer_id: subscription.customer_id,
            subscription_id,
            timezone_history,
            currency: subscription.currency,
            from: at
                .checked_sub_months(chrono::Months::new(ending.reach_months.max(1)))
                .unwrap_or(at),
            to: at.succ_opt().unwrap_or(at),
        };
        self.settle_ending_tx(conn, actor, &scope, &ending, requested_at)
            .await
    }

    /// Settles what the immediate cancellation of `subscription_id` on `at` ended and no
    /// settlement credited yet: the lines of invoices still drafts when it ran, once issued.
    /// Idempotent.
    pub(crate) async fn settle_cancellation_ending_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        at: NaiveDate,
    ) -> StoreResult<Vec<CreditNote>> {
        let Some(record) =
            diesel_models::subscription_events::SubscriptionEventRow::settling_cancellation(
                conn,
                subscription_id,
                at,
            )
            .await?
        else {
            return Ok(vec![]);
        };
        let record: CancellationRecord = serde_json::from_value(record).map_err(|error| {
            Report::new(StoreError::SerdeError(
                "settling cancellation".to_owned(),
                error,
            ))
        })?;
        use crate::repositories::subscriptions::SubscriptionInterface;
        let details = self
            .store
            .get_subscription_details_with_conn(conn, tenant_id, subscription_id)
            .await?;
        let prepaid = minimum::up_front_shortfalls_prepaid(conn, &details).await?;
        let mut ending = Ending::of_cancellation(&details, at, record.settle_at, prepaid);
        let reach = reach_of_rows_from(conn, subscription_id, at, record.period_end).await?;
        ending.reach_months = ending.reach_months.max(reach);
        let scope = EndingScope {
            tenant_id,
            customer_id: details.subscription.customer_id,
            subscription_id,
            timezone_history: details.subscription.timezone_history,
            currency: details.subscription.currency.clone(),
            from: at
                .checked_sub_months(chrono::Months::new(ending.reach_months))
                .map_or(record.period_start, |from| from.min(record.period_start)),
            to: record.period_end,
        };
        let requested_at = cancellation_requested_at(conn, tenant_id, subscription_id).await?;
        let notes = self
            .settle_ending_tx(conn, actor, &scope, &ending, requested_at)
            .await?;
        record_notes(
            conn,
            SettlingEnding::Cancellation,
            subscription_id,
            at,
            &notes,
        )
        .await?;
        Ok(notes)
    }

    /// Records, on its CANCELLED event, that the immediate cancellation on `at` settles the lines
    /// it ended, now (`notes`) or once their invoice is issued.
    pub(crate) async fn record_settling_cancellation_tx(
        &self,
        conn: &mut PgConn,
        subscription_id: SubscriptionId,
        at: NaiveDate,
        record: &CancellationRecord,
        notes: &[CreditNoteId],
    ) -> StoreResult<()> {
        let mut details = serde_json::to_value(record).map_err(|error| {
            Report::new(StoreError::SerdeError(
                "settling cancellation".to_owned(),
                error,
            ))
        })?;
        if let Some(fields) = details.as_object_mut() {
            fields.insert("outgoing".to_owned(), serde_json::json!("settled"));
            fields.insert(
                "notes".to_owned(),
                serde_json::json!(
                    notes
                        .iter()
                        .map(|id| id.as_uuid().to_string())
                        .collect::<Vec<_>>()
                ),
            );
        }
        let recorded =
            diesel_models::subscription_events::SubscriptionEventRow::record_settling_cancellation(
                conn,
                subscription_id,
                at,
                details,
            )
            .await?;
        if recorded == 0 {
            log::error!(
                "the cancellation of subscription {subscription_id} on {at} has no CANCELLED event; \
                 its invoices issued later will not be credited"
            );
        }
        Ok(())
    }

    /// Settles every plan switch and immediate cancellation due for a check whose invoices may still
    /// hold something to settle (one an earlier release issued during a deploy, or a missed hook),
    /// `page` at a time until all were visited; one none of whose invoices is left unissued is
    /// completed. Idempotent.
    pub(crate) async fn settle_missed_plan_change_endings(&self, page: i64) -> StoreResult<usize> {
        self.settle_missed_endings_of(None, page).await
    }

    /// `customer`: only that customer's (its billing controller's run).
    pub(crate) async fn settle_missed_endings_of(
        &self,
        customer: Option<common_domain::ids::CustomerId>,
        page: i64,
    ) -> StoreResult<usize> {
        let mut issued = 0;
        for kind in [SettlingEnding::PlanChange, SettlingEnding::Cancellation] {
            issued += self.settle_missed_endings(kind, page, customer).await?;
        }
        Ok(issued)
    }

    async fn settle_missed_endings(
        &self,
        kind: SettlingEnding,
        page: i64,
        customer: Option<common_domain::ids::CustomerId>,
    ) -> StoreResult<usize> {
        use diesel_models::subscription_events::SubscriptionEventRow;
        use scoped_futures::ScopedFutureExt;
        let now = common_clock::now().naive_utc();
        let mut issued = 0;
        let mut after = None;
        loop {
            let pending = {
                let mut conn = self.store.get_conn().await?;
                SubscriptionEventRow::list_incomplete_settling_endings(
                    &mut conn,
                    kind,
                    after,
                    page.max(1),
                    now,
                    customer,
                )
                .await?
            };
            let Some(last) = pending.last() else {
                return Ok(issued);
            };
            after = Some((last.applies_to, last.subscription_id));
            for due in pending.into_iter().filter(|due| due.due) {
                // Metering is read before the customer lock, on a pass of its own.
                let mut conn = self.store.get_conn().await?;
                let outcome = self
                    .transaction_reading_usage_first(&mut conn, |services, conn| {
                        async move {
                            // Before what is creditable is read: an invoice an older release issues
                            // meanwhile is either seen issued here, or still a draft at completion.
                            lock_customer_tx(conn, due.tenant_id, due.customer_id).await?;
                            let notes = match kind {
                                SettlingEnding::PlanChange => {
                                    services
                                        .settle_plan_change_ending_tx(
                                            conn,
                                            &Actor::System,
                                            due.tenant_id,
                                            due.subscription_id,
                                            due.applies_to,
                                        )
                                        .await?
                                }
                                SettlingEnding::Cancellation => {
                                    services
                                        .settle_cancellation_ending_tx(
                                            conn,
                                            &Actor::System,
                                            due.tenant_id,
                                            due.subscription_id,
                                            due.applies_to,
                                        )
                                        .await?
                                }
                            };
                            if has_unissued_lines_across(
                                conn,
                                due.tenant_id,
                                due.subscription_id,
                                due.applies_to,
                            )
                            .await?
                            {
                                SubscriptionEventRow::record_settling_ending_check(
                                    conn,
                                    kind,
                                    due.subscription_id,
                                    due.applies_to,
                                    common_clock::now().naive_utc(),
                                    due.invoices_changed,
                                )
                                .await?;
                            } else {
                                SubscriptionEventRow::mark_settling_ending_complete(
                                    conn,
                                    kind,
                                    due.subscription_id,
                                    due.applies_to,
                                )
                                .await?;
                            }
                            Ok::<_, Report<StoreError>>(notes.len())
                        }
                        .scope_boxed()
                    })
                    .await;
                match outcome {
                    Ok(count) => issued += count,
                    Err(error) => {
                        log::error!(
                            "{kind:?} of subscription {} on {} was not settled: {error:?}",
                            due.subscription_id,
                            due.applies_to
                        );
                        // A failing one backs off like any other.
                        SubscriptionEventRow::record_settling_ending_check(
                            &mut conn,
                            kind,
                            due.subscription_id,
                            due.applies_to,
                            common_clock::now().naive_utc(),
                            false,
                        )
                        .await?;
                    }
                }
            }
        }
    }

    /// Credits what `ending`, requested at `requested_at`, gives back, its credit dated at the
    /// ending and its notes too when `issued_at_for` says so, and removes its packs' credit.
    async fn settle_ending_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        scope: &EndingScope,
        ending: &Ending,
        requested_at: DateTime<Utc>,
    ) -> StoreResult<Vec<CreditNote>> {
        let Some(planned) = self.plan_ending_tx(conn, scope, ending).await? else {
            return Ok(vec![]);
        };
        use meteroid_domain::enums::CreditNoteOrigin;
        let (reason, origin) = match ending.kind {
            _ if ending.amendment => ("Subscription amendment", CreditNoteOrigin::Amendment),
            PeriodCreditRemoval::PlanChange => {
                (PLAN_CHANGE_NOTE_REASON, CreditNoteOrigin::PlanChange)
            }
            PeriodCreditRemoval::Cancellation => {
                (CANCELLATION_NOTE_REASON, CreditNoteOrigin::Cancellation)
            }
            PeriodCreditRemoval::LatePayment => {
                (LATE_PAYMENT_NOTE_REASON, CreditNoteOrigin::LatePack)
            }
        };
        let issued_at = issued_at_for(
            conn,
            scope.tenant_id,
            scope.subscription_id,
            &scope.timezone_history,
            ending.settle_at,
            requested_at,
        )
        .await?;
        let mut items = planned.fee_items;
        items.extend(planned.beyond_fees);
        let notes = self
            .issue_period_credit_notes_tx(
                conn,
                actor,
                scope.tenant_id,
                &planned.ctx,
                items,
                reason,
                true,
                Some(ending.settle_at),
                origin,
                issued_at,
                &planned.credited_from,
            )
            .await?;
        self.remove_outgoing_pack_credit_tx(conn, &planned.lock, &planned.packs, &notes, ending)
            .await?;
        Ok(notes)
    }

    /// The old packs' credit as a preview reads it, on `conn`: the ending's settlement of the usage
    /// up to the change folded in memory over the grants as they stand, writing nothing. Metering
    /// is the caller's: served, or read between passes.
    pub(crate) async fn estimate_outgoing_packs_tx(
        &self,
        conn: &mut PgConn,
        prepared: &PreparedPlanChange,
        change_date: NaiveDate,
    ) -> StoreResult<OutgoingEstimate> {
        let ending = Ending::of_change(prepared, change_date);
        let Some(scope) =
            EndingScope::of_subscription(&prepared.subscription_details.subscription, &ending)
        else {
            return Ok(OutgoingEstimate::default());
        };
        let packs = self
            .preview_outgoing_packs(conn, self.usage_client.as_ref(), &scope, &ending)
            .await?;
        Ok(OutgoingEstimate { packs })
    }

    /// What the old packs' fees give back on the change's notes, read on `conn` and settled in
    /// memory: a quote counts them as the change issues them. Metering is the caller's: served,
    /// or read between passes.
    pub(crate) async fn outgoing_pack_credits_tx(
        &self,
        conn: &mut PgConn,
        prepared: &PreparedPlanChange,
        change_date: NaiveDate,
    ) -> StoreResult<Vec<(InvoiceId, CreditLineItem)>> {
        Ok(self
            .estimate_outgoing_packs_tx(conn, prepared, change_date)
            .await?
            .fee_credits())
    }

    /// The metering an immediate plan change reads, read outside any transaction or lock: the
    /// checkout that applies it is served these under its locks, as its old packs' settlement
    /// reads them. None for a change starting billing: it settles nothing of the old plan.
    pub(crate) async fn plan_change_checkout_usage(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        target: impl Into<meteroid_domain::subscription_changes::PlanTarget>,
        component_params: &[meteroid_domain::subscription_components::ComponentParameterization],
        change_date: NaiveDate,
    ) -> StoreResult<Option<UsageReads>> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let mut conn = self.store.get_conn().await?;
            let prepared = self
                .prepare_plan_change_readonly(
                    &mut conn,
                    subscription_id,
                    tenant_id,
                    target,
                    component_params,
                    change_date,
                )
                .await?;
            if prepared.starts_billing() {
                return Ok(None);
            }
            let ending = Ending::of_change(&prepared, change_date);
            let Some(scope) =
                EndingScope::of_subscription(&prepared.subscription_details.subscription, &ending)
            else {
                return Ok(Some(UsageReads::default()));
            };
            let recorded = RecordingUsage::new(self.usage_client.clone());
            self.preview_outgoing_packs(&mut conn, &recorded, &scope, &ending)
                .await?;
            Ok(Some(recorded.reads()?))
        })
        .await
    }

    /// The old packs as the ending would leave them, read without a lock: the settlement of their
    /// usage up to it folded over the grants in memory (`fold_ending_grants`), in the order the
    /// ending settles their denominations, then each pack's give-back. Writes nothing.
    async fn preview_outgoing_packs(
        &self,
        conn: &mut PgConn,
        usage_client: &dyn UsageClient,
        scope: &EndingScope,
        ending: &Ending,
    ) -> StoreResult<Vec<OutgoingPack>> {
        Ok(self
            .preview_ending_reads(conn, usage_client, scope, ending)
            .await?
            .packs)
    }

    /// What an immediate cancellation on `at` credits beside its fees' give-backs, as its
    /// settlement (`settle_cancelled_components_tx`) would issue it, nothing written: the same
    /// ending and reads, the packs' usage settled in memory (`preview_ending_reads`), the same
    /// `credits_beyond_fees`. A preview lays these on the note its fees' give-backs make. Metering
    /// is read live, outside any transaction.
    pub(crate) async fn preview_cancellation_credits(
        &self,
        conn: &mut PgConn,
        details: &SubscriptionDetails,
        at: NaiveDate,
        settle_at: DateTime<Utc>,
    ) -> StoreResult<Vec<(InvoiceId, CreditLineItem)>> {
        let Some((ending, scope)) = cancellation_ending(conn, details, at, settle_at).await? else {
            return Ok(Vec::new());
        };
        let reads = self
            .preview_ending_reads(conn, self.usage_client.as_ref(), &scope, &ending)
            .await?;
        Ok(credits_beyond_fees(
            &ending,
            &reads.ctx,
            &reads.settled,
            &reads.packs,
        ))
    }

    /// What `ending` reads before it settles, without a lock and writing nothing: the scope's
    /// invoices, the lines earlier notes credited, and its packs as `preview_outgoing_packs`
    /// describes them.
    async fn preview_ending_reads(
        &self,
        conn: &mut PgConn,
        usage_client: &dyn UsageClient,
        scope: &EndingScope,
        ending: &Ending,
    ) -> StoreResult<EndingReads> {
        let EndingScope {
            tenant_id,
            customer_id,
            subscription_id,
            ..
        } = *scope;
        let at = ending.settle_at;
        let now = common_clock::now();
        let ctx =
            gather_period_credit_context(conn, tenant_id, subscription_id, scope.from, scope.to)
                .await?;
        let settled = Settled::read(conn, tenant_id, subscription_id, &ctx).await?;
        let grants =
            CustomerCreditGrantRow::list_for_customer(conn, tenant_id, customer_id).await?;
        let owed = owed_denominations(&ctx, ending, &settled, &grants);
        if owed.is_empty() {
            return Ok(EndingReads {
                ctx,
                settled,
                packs: Vec::new(),
            });
        }
        let mut usage = HashMap::new();
        for denomination in owed {
            let read = read_ending_usage(
                &self.store,
                usage_client,
                conn,
                tenant_id,
                customer_id,
                &denomination,
                at,
                now,
            )
            .await?;
            usage.insert(denomination, read);
        }
        let currency_precision =
            meteroid_domain::constants::Currencies::resolve_currency_precision(&scope.currency)
                .unwrap_or(2);
        let mut fold = EndingFold::default();
        let mut packs = Vec::new();
        for (denomination, lines) in tied_pack_lines(&ctx, ending, &settled) {
            let mut grants = list_grants_tx(conn, tenant_id, customer_id, &denomination).await?;
            let ending_ids = ending_grant_ids(&lines, &grants, ending);
            fold_ending_grants(
                &self.store,
                usage_client,
                conn,
                tenant_id,
                customer_id,
                &denomination,
                &mut grants,
                &ending_ids,
                at,
                now,
                usage.get(&denomination),
                &mut fold,
            )
            .await?;
            packs.extend(outgoing_packs(
                lines,
                &grants,
                &ctx,
                ending,
                currency_precision,
            ));
        }
        Ok(EndingReads {
            ctx,
            settled,
            packs,
        })
    }

    /// Locks the customer, the scope's invoices and the grants of each denomination the ended
    /// packs funded, in the credit lock order, then settles those packs' usage up to the change.
    /// None, without a lock, when nothing is left to settle.
    async fn plan_ending_tx(
        &self,
        conn: &mut PgConn,
        scope: &EndingScope,
        ending: &Ending,
    ) -> StoreResult<Option<PlannedEnding>> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let EndingScope {
                tenant_id,
                customer_id,
                subscription_id,
                ..
            } = *scope;
            let at = ending.settle_at;
            let now = common_clock::now();

            // Usage is read before the grant locks; under the customer lock every caller holds, it is
            // served by a pass that ran before it (`transaction_reading_usage_first`).
            let unlocked = gather_period_credit_context(
                conn,
                tenant_id,
                subscription_id,
                scope.from,
                scope.to,
            )
            .await?;
            let settled = Settled::read(conn, tenant_id, subscription_id, &unlocked).await?;
            let from_facts = match &ending.from_facts {
                Some(change) => Some(
                    change_credits(
                        conn,
                        tenant_id,
                        subscription_id,
                        change,
                        self.usage_client.as_ref(),
                    )
                    .await?
                    .0,
                ),
                None => None,
            };
            let grants =
                CustomerCreditGrantRow::list_for_customer(conn, tenant_id, customer_id).await?;
            let owed = owed_denominations(&unlocked, ending, &settled, &grants);
            if owed.is_empty()
                && ending_fee_items(&unlocked, from_facts.as_deref()).is_empty()
                && shortfall_credit_items(ending, &unlocked, &settled).is_empty()
            {
                return Ok(None);
            }
            let mut usage = HashMap::new();
            for denomination in owed {
                let read = read_ending_usage(
                    &self.store,
                    self.usage_client.as_ref(),
                    conn,
                    tenant_id,
                    customer_id,
                    &denomination,
                    at,
                    now,
                )
                .await?;
                usage.insert(denomination, read);
            }

            let lock = lock_customer_tx(conn, tenant_id, customer_id).await?;
            let ctx = gather_period_credit_context(
                conn,
                tenant_id,
                subscription_id,
                scope.from,
                scope.to,
            )
            .await?;
            for invoice in &ctx.invoices {
                diesel_models::invoices::InvoiceRow::lock_by_id(conn, &lock, invoice.id).await?;
            }
            let settled = Settled::read(conn, tenant_id, subscription_id, &ctx).await?;
            let currency_precision =
                meteroid_domain::constants::Currencies::resolve_currency_precision(&scope.currency)
                    .unwrap_or(2);

            let mut packs = Vec::new();
            for (denomination, lines) in tied_pack_lines(&ctx, ending, &settled) {
                let mut grants = lock_grants_tx(conn, &lock, &denomination).await?;
                let ending_ids = ending_grant_ids(&lines, &grants, ending);
                settle_ending_grants_tx(
                    &self.store,
                    self.usage_client.as_ref(),
                    conn,
                    tenant_id,
                    customer_id,
                    &denomination,
                    &mut grants,
                    &ending_ids,
                    at,
                    now,
                    usage.get(&denomination),
                )
                .await?;
                packs.extend(outgoing_packs(
                    lines,
                    &grants,
                    &ctx,
                    ending,
                    currency_precision,
                ));
            }
            // Read again under the locks: an invoice issued meanwhile is credited too.
            let (from_facts, fees_from) = match &ending.from_facts {
                Some(change) => {
                    let (credits, from) = change_credits(
                        conn,
                        tenant_id,
                        subscription_id,
                        change,
                        self.usage_client.as_ref(),
                    )
                    .await?;
                    (Some(credits), from)
                }
                None => (None, HashMap::new()),
            };
            let fee_items = ending_fee_items(&ctx, from_facts.as_deref());
            let beyond_fees: Vec<CreditLineItem> =
                credits_beyond_fees(ending, &ctx, &settled, &packs)
                    .into_iter()
                    .map(|(_, item)| item)
                    .collect();
            // A shortfall charged up front gives back its days from the ending on; a pack's fee
            // follows its unused credit, not its days, so it is credited over its whole period.
            let pack_lines: HashSet<&str> = packs
                .iter()
                .map(|pack| pack.line_local_id.as_str())
                .collect();
            let credited_from = beyond_fees
                .iter()
                .filter(|item| !pack_lines.contains(item.local_id()))
                .map(|item| (item.local_id().to_owned(), ending.at))
                .chain(fee_items.iter().filter_map(|item| {
                    let from = fees_from.get(item.local_id())?;
                    Some((item.local_id().to_owned(), *from))
                }))
                .collect();
            Ok(Some(PlannedEnding {
                lock,
                ctx,
                fee_items,
                beyond_fees,
                packs,
                credited_from,
            }))
        })
        .await
    }

    /// Removes the old packs' paid credit as far as its fee came back, un-billed with the note. On a
    /// plan change every grant of the pack ends at the change: the rest pays the usage dated before
    /// it that arrives within the settlement grace, then lapses. On a cancellation the rest stays,
    /// to end with the subscription.
    async fn remove_outgoing_pack_credit_tx(
        &self,
        conn: &mut PgConn,
        lock: &CustomerLock,
        packs: &[OutgoingPack],
        notes: &[CreditNote],
        ending: &Ending,
    ) -> StoreResult<()> {
        let at = ending.settle_at;
        let mut touched = Vec::new();
        let mut tenant = None;
        for pack in packs {
            let credited = notes.iter().find_map(|note| {
                note.line_items
                    .iter()
                    .find(|line| {
                        note.invoice_id == pack.invoice_id && line.local_id == pack.line_local_id
                    })
                    .map(|line| (note.id, line.taxable_amount.saturating_neg().max(0)))
            });
            let ids: Vec<CreditGrantId> = pack.grants.iter().map(|grant| grant.id).collect();
            let Some(first) = pack.grants.first() else {
                continue;
            };
            tenant = Some(first.tenant_id);
            // The notes may have given value back to these grants: remove what is left now.
            for grant in CustomerCreditGrantRow::lock_by_ids(conn, lock, &ids).await? {
                let ends = ending.kind == PeriodCreditRemoval::PlanChange;
                if grant.remaining <= 0 && !ends {
                    continue;
                }
                let note = credited.map(|(note, _)| note);
                let refunded = match credited {
                    Some((_, net)) if grant.classification == PAID => refunded_face(&grant, net),
                    _ => 0,
                };
                if refunded == 0 && !ends {
                    continue;
                }
                let updated = credit::remove_period_credit_tx(
                    conn,
                    lock,
                    &grant,
                    refunded,
                    note,
                    at,
                    ending.kind,
                )
                .await?;
                touched.push(updated.account_id);
            }
        }
        if let Some(tenant) = tenant {
            credit::balance_changed_tx(
                conn,
                &*self.store.hooks.credit,
                tenant,
                &touched,
                common_clock::now(),
            )
            .await?;
        }
        Ok(())
    }
}

impl Services {
    /// A period pack first funded after its period was invoiced: a balance note credits the fee
    /// share of the credit, bonus included, that period would have drawn on time (reversing as much
    /// of the paid credit), the rest lapses, dated `funded_at`. Idempotent: removed credit stays.
    pub(crate) async fn credit_back_late_period_packs_tx(
        &self,
        conn: &mut PgConn,
        invoice: &Invoice,
        funded_at: DateTime<Utc>,
        forgiveness: Option<Forgiveness>,
    ) -> StoreResult<()> {
        use crate::services::credit::mint::{
            credit_line_source, credit_period_tx, credited_by_finalized_notes_tx,
        };
        use crate::services::subscriptions::late_pack::{LatePack, pack_face_drawn_on_time_tx};
        use meteroid_domain::credit::LedgerEntryKind;
        use meteroid_domain::price_components::CreditExpiry;
        let tenant_id = invoice.tenant_id;
        let late_packs: Vec<&LineItem> = invoice
            .line_items
            .iter()
            .filter(|line| {
                line.kind == LineItemKind::Credit
                    && !line.credit_grant_included
                    && line.amount_subtotal > 0
                    && line.credit_grant_expiry == Some(CreditExpiry::BillingPeriod)
            })
            .collect();
        if late_packs.is_empty() {
            return Ok(());
        }
        // The payment paths reaching here hold the invoice, so its customer: this yields the proof.
        let lock = lock_customer_tx(conn, tenant_id, invoice.customer_id).await?;
        let owners = crate::services::credit::scope::LineOwners::load_tx(
            conn,
            tenant_id,
            &invoice.line_items,
        )
        .await?;
        let credited = credited_by_finalized_notes_tx(conn, invoice, None).await?;
        for line in late_packs {
            let period = credit_period_tx(conn, invoice, line).await?;
            let Some(subscription_id) = crate::services::credit::scope::line_subscription(
                line,
                invoice.subscription_id,
                &owners,
            ) else {
                continue;
            };
            let source_id = credit_line_source(invoice.id, &line.local_id);
            let Some(paid) = CustomerCreditGrantRow::find_by_source(
                conn,
                tenant_id,
                source::CREDIT_PURCHASE,
                source_id,
            )
            .await?
            else {
                continue;
            };
            let movements = diesel_models::customer_credit::CustomerCreditEntryRow::list_by_grant(
                conn, tenant_id, paid.id,
            )
            .await?
            .into_iter()
            .map(|entry| Ok((LedgerEntryKind::from_db_str(&entry.kind)?, entry)))
            .collect::<StoreResult<Vec<_>>>()?;
            // Late only when first funded after its period: a payment reversed and paid again
            // later re-funds a grant that was spendable on time. A grant a forgiveness minted was
            // spendable only from it, though its FUND is dated at the payment before it.
            let first_funded = movements
                .iter()
                .filter(|(kind, _)| *kind == LedgerEntryKind::Fund)
                .map(|(_, entry)| entry.occurred_at)
                .min()
                .map(|funded| match forgiveness {
                    Some(forgiven) if paid.created_at >= forgiven.recorded_at => {
                        funded.max(forgiven.at)
                    }
                    _ => funded,
                });
            if first_funded.is_none_or(|at| at < lock.timezone_history().start_of(period.1)) {
                continue;
            }
            let bonus = CustomerCreditGrantRow::find_by_source(
                conn,
                tenant_id,
                source::CREDIT_PURCHASE,
                credit::bonus_source(source_id),
            )
            .await?;
            if paid.remaining <= 0 && bonus.as_ref().is_none_or(|bonus| bonus.remaining <= 0) {
                continue;
            }
            if period_still_billable_tx(
                conn,
                tenant_id,
                invoice.customer_id,
                subscription_id,
                period,
            )
            .await?
            {
                continue;
            }
            let denomination = line
                .credit_grant_unit
                .as_ref()
                .map_or(invoice.currency.as_str(), |unit| unit.code.as_str());
            let on_time = pack_face_drawn_on_time_tx(
                conn,
                tenant_id,
                &LatePack {
                    subscription_id,
                    timezone_history: lock.timezone_history().clone(),
                    period,
                    denomination,
                    paid: &paid,
                    bonus: bonus.as_ref(),
                },
            )
            .await?;
            // What it did pay while its period was still billable is not owed back.
            let bonus_movements = match &bonus {
                Some(bonus) => {
                    diesel_models::customer_credit::CustomerCreditEntryRow::list_by_grant(
                        conn, tenant_id, bonus.id,
                    )
                    .await?
                }
                None => Vec::new(),
            };
            let mut drawn = 0;
            for entry in movements
                .iter()
                .map(|(_, entry)| entry)
                .chain(&bonus_movements)
            {
                if matches!(
                    LedgerEntryKind::from_db_str(&entry.kind)?,
                    LedgerEntryKind::Draw | LedgerEntryKind::DrawReversal
                ) {
                    drawn -= entry.amount;
                }
            }
            let owed = (on_time - drawn).max(0);
            let left = line.amount_subtotal - credited.get(&line.local_id).copied().unwrap_or(0);
            let fee_credit = if left > 0 && owed > 0 {
                give_back::pack(
                    left,
                    DayFraction::WHOLE,
                    &[PackGrant {
                        face: paid.amount,
                        classification: Classification::Paid,
                        left: owed,
                    }],
                )
            } else {
                0
            };
            let credited_back = if fee_credit > 0 {
                let ctx = gather_period_credit_context(
                    conn,
                    tenant_id,
                    subscription_id,
                    period.0,
                    period.1,
                )
                .await?;
                let notes = self
                    .issue_period_credit_notes_tx(
                        conn,
                        &Actor::System,
                        tenant_id,
                        &ctx,
                        vec![CreditLineItem::Amount {
                            local_id: line.local_id.clone(),
                            amount_cents: fee_credit,
                        }],
                        LATE_PAYMENT_NOTE_REASON,
                        true,
                        Some(funded_at),
                        meteroid_domain::enums::CreditNoteOrigin::LatePack,
                        None,
                        &HashMap::new(),
                    )
                    .await?;
                notes.iter().find_map(|note| {
                    note.line_items
                        .iter()
                        .find(|credited| credited.local_id == line.local_id)
                        .map(|credited| (note.id, credited.taxable_amount.saturating_neg().max(0)))
                })
            } else {
                None
            };
            let ids: Vec<CreditGrantId> = std::iter::once(paid.id)
                .chain(bonus.as_ref().map(|bonus| bonus.id))
                .collect();
            let mut touched = Vec::new();
            for grant in CustomerCreditGrantRow::lock_by_ids(conn, &lock, &ids).await? {
                let (note, refunded) = match credited_back {
                    Some((note, net)) if grant.classification == PAID => {
                        (Some(note), refunded_face(&grant, net))
                    }
                    _ => (None, 0),
                };
                let updated = credit::remove_period_credit_tx(
                    conn,
                    &lock,
                    &grant,
                    refunded,
                    note,
                    funded_at,
                    PeriodCreditRemoval::LatePayment,
                )
                .await?;
                touched.push(updated.account_id);
            }
            credit::balance_changed_tx(
                conn,
                &*self.store.hooks.credit,
                tenant_id,
                &touched,
                common_clock::now(),
            )
            .await?;
        }
        Ok(())
    }
}

/// The note that forgave the rest of a pack invoice: when (`at`), and when it was recorded, so a
/// grant minted by it is told from one funded before.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Forgiveness {
    pub at: DateTime<Utc>,
    pub recorded_at: DateTime<Utc>,
}

impl Services {
    /// OQ11 for forgiven debt: a note that cancelled the rest of an invoice made it paid and funded
    /// the paid share of its packs, which a late pack credits back as a late payment does. Runs
    /// once the note committed (crediting issues notes of its own); idempotent, keyed by the note.
    pub async fn credit_back_forgiven_late_packs(
        &self,
        tenant_id: TenantId,
        credit_note_id: CreditNoteId,
    ) -> StoreResult<()> {
        use crate::services::credit::mint::funding_time;
        use diesel_models::credit_notes::CreditNoteRow;
        use diesel_models::enums::CreditNoteStatus;
        use diesel_models::invoices::InvoiceRow;
        use diesel_models::payments::PaymentTransactionRow;
        use meteroid_domain::enums::InvoicePaymentStatus;
        use scoped_futures::ScopedFutureExt;

        self.store
            .transaction(|conn| {
                async move {
                    let note = CreditNoteRow::find_by_id(conn, tenant_id, credit_note_id).await?;
                    let Some(forgiven_at) = note.finalized_at.filter(|_| {
                        note.status == CreditNoteStatus::Finalized
                            && note.debt_cancelled_amount_cents > 0
                    }) else {
                        return Ok(());
                    };
                    InvoiceRow::lock_customer_of(conn, tenant_id, note.invoice_id).await?;
                    let invoice: Invoice = InvoiceRow::find_by_id(conn, tenant_id, note.invoice_id)
                        .await?
                        .try_into()?;
                    if invoice.payment_status != InvoicePaymentStatus::Paid {
                        return Ok(());
                    }
                    // As the forgiveness funded it: from the money paid before, at the latest then.
                    let forgiven_at = forgiven_at.and_utc();
                    let paid_at = PaymentTransactionRow::last_settled_by_invoice_id(
                        conn, invoice.id, tenant_id,
                    )
                    .await?
                    .and_then(|payment| payment.processed_at)
                    .map_or(forgiven_at, |at| at.and_utc());
                    self.credit_back_late_period_packs_tx(
                        conn,
                        &invoice,
                        funding_time(&invoice, paid_at, forgiven_at),
                        Some(Forgiveness {
                            at: forgiven_at,
                            recorded_at: note.created_at.and_utc(),
                        }),
                    )
                    .await
                }
                .scope_boxed()
            })
            .await
    }
}

impl Services {
    /// `credit_back_forgiven_late_packs` for the forgiven purchases whose credit is due to lapse,
    /// should the note's own event have been missed; returns how many notes were looked at.
    pub async fn credit_back_forgiven_late_packs_due(&self, limit: i64) -> StoreResult<usize> {
        let mut conn = self.store.get_conn().await?;
        let notes = CustomerCreditGrantRow::list_forgiven_purchase_notes(
            &mut conn,
            common_clock::now(),
            limit,
        )
        .await?;
        drop(conn);
        for (tenant_id, credit_note_id) in &notes {
            if let Err(error) = self
                .credit_back_forgiven_late_packs(*tenant_id, *credit_note_id)
                .await
            {
                log::error!(
                    "late pack of forgiven note {credit_note_id} not credited back: {error:?}"
                );
            }
        }
        Ok(notes.len())
    }
}

/// Whether an invoice can still bill the usage of `subscription_id`'s `period`: the subscription
/// has not moved past it yet, or one of its drafts bills usage dated in it.
async fn period_still_billable_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
    subscription_id: SubscriptionId,
    period: (NaiveDate, NaiveDate),
) -> StoreResult<bool> {
    use diesel_models::query::credit_usage::{ConsolidatedDrafts, list_draft_recurring_periods};
    let subscription = diesel_models::subscriptions::SubscriptionRow::get_subscription_by_id(
        conn,
        &tenant_id,
        subscription_id,
    )
    .await?
    .subscription;
    if !subscription.status.is_terminal() && subscription.current_period_start < period.1 {
        return Ok(true);
    }
    for draft in
        list_draft_recurring_periods(conn, tenant_id, customer_id, ConsolidatedDrafts::Exclude)
            .await?
            .into_iter()
            .filter(|draft| draft.subscription_id == subscription_id)
    {
        let lines: Vec<LineItem> = serde_json::from_value(draft.line_items).map_err(|error| {
            Report::new(StoreError::SerdeError(
                "Failed to deserialize line_items".to_owned(),
                error,
            ))
        })?;
        if lines.iter().any(|line| {
            crate::services::invoice_lines::component::is_usage_based_line(line)
                && period.0 <= line.start_date
                && line.start_date < period.1
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl crate::services::ServicesEdge {
    /// Settles the plan changes whose invoices were issued without it (by an earlier release
    /// during a deploy), `page` switches at a time. Returns the credit notes issued.
    pub async fn settle_missed_plan_change_endings(&self, page: i64) -> StoreResult<usize> {
        self.services.settle_missed_plan_change_endings(page).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::WalletId;

    fn grant(
        classification: &str,
        amount: i64,
        remaining: i64,
        cost: Option<i64>,
    ) -> CustomerCreditGrantRow {
        CustomerCreditGrantRow {
            id: CreditGrantId::new(),
            tenant_id: TenantId::new(),
            customer_id: CustomerId::new(),
            account_id: WalletId::new(),
            amount,
            remaining,
            priority: 100,
            classification: classification.to_owned(),
            effective_at: common_clock::now(),
            expires_at: None,
            source_kind: source::CREDIT_PURCHASE.to_owned(),
            source_id: uuid::Uuid::now_v7(),
            invoice_id: None,
            line_local_id: None,
            credit_note_id: None,
            reason: "Credit purchased on a paid invoice".to_owned(),
            reference: None,
            created_by: None,
            created_at: common_clock::now(),
            cost_minor: cost,
            cost_currency: None,
            rollover: None,
            subscription_id: None,
            application: meteroid_domain::credit::CreditApplication::Invoice
                .as_db_str()
                .to_owned(),
            ends_at: None,
            end_reason: None,
            lapses_at: None,
            pays_usage_from: None,
        }
    }

    #[test]
    fn refunded_money_un_bills_the_paid_face_at_its_cost() {
        assert_eq!(
            refunded_face(&grant(PAID, 50_000, 30_000, Some(50_000)), 25_000),
            25_000
        );
        // Never more than is left.
        assert_eq!(
            refunded_face(&grant(PAID, 50_000, 10_000, Some(50_000)), 25_000),
            10_000
        );
        // Units bought at 1 cent each: 10,000 cents un-bill 1,000,000 units.
        assert_eq!(
            refunded_face(&grant(PAID, 5_000_000, 2_000_000, Some(50_000)), 10_000),
            1_000_000
        );
    }
}
