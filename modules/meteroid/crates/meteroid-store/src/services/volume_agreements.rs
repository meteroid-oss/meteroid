//! Volume agreements in billing (ADR-0021): the volume a member's pooled fees pick their tiers at.
//! Billing reads the agreements whatever the gate; the module manages them.

use common_domain::timezone_history::TimezoneHistory;
use meteroid_domain::invoice_lines::PricedBasis;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use billing_core::evaluate::usage_windows;
use billing_core::pricer::{UsageRead, UsageReads, UsageWindow};
use billing_core::timeline::Grid;
use chrono::{DateTime, NaiveDate, Utc};
use common_domain::ids::{
    BaseId, BillableMetricId, CustomerId, InvoiceId, SubscriptionId, TenantId, VolumeAgreementId,
    VolumeAgreementMemberId,
};
use common_domain::timezone::Timezone;
use diesel_models::PgConn;
use diesel_models::volume_agreements::{
    VolumeAgreementBasisRow, VolumeAgreementInvoiceBasisRow, VolumeAgreementMemberRow,
    VolumeAgreementMetricRow, VolumeAgreementRow,
};
use error_stack::Report;
use rust_decimal::Decimal;

use crate::services::clients::usage::UsageClient;
use crate::services::evaluate::load::LoadedFacts;
use crate::services::evaluate::pricer::{StorePricer, billed_total};
use crate::services::evaluate::usage::read_one;
use meteroid_domain::StoreResult;
use meteroid_domain::enums::BillingPeriodEnum;
use meteroid_domain::errors::StoreError;

/// An agreement window `[start, end)`.
pub type Window = (NaiveDate, NaiveDate);

#[derive(Clone, Debug)]
pub struct Membership {
    pub agreement: VolumeAgreementRow,
    pub metrics: Vec<BillableMetricId>,
    pub from: NaiveDate,
    pub until: Option<NaiveDate>,
}

impl Membership {
    /// The agreement window holding `day`, when the membership and the agreement cover it whole.
    pub fn window_of(&self, day: NaiveDate) -> Option<Window> {
        let window = agreement_grid(&self.agreement)?.period_containing(day)?;
        let covered = window.0 >= self.from.max(self.agreement.start_date)
            && self.until.is_none_or(|until| window.1 <= until)
            && self.agreement.end_date.is_none_or(|end| window.1 <= end);
        covered.then_some(window)
    }
}

/// The grid of the agreement's windows, from its start on its anchor.
pub fn agreement_grid(agreement: &VolumeAgreementRow) -> Option<Grid> {
    let months = BillingPeriodEnum::from(agreement.cadence.clone()).as_months();
    let anchor = u32::try_from(agreement.billing_day_anchor).ok()?;
    Grid::from_origin(agreement.start_date, anchor, months)
}

/// Another member of one of the subscription's agreements; its facts are loaded by [`PeerFacts`]
/// only when a window it covers has no closed basis.
#[derive(Clone, Debug)]
pub struct Peer {
    pub agreement_id: VolumeAgreementId,
    pub subscription_id: SubscriptionId,
    pub from: NaiveDate,
    pub until: Option<NaiveDate>,
}

/// What pricing a member reads of its agreements: none for a subscription in none.
#[derive(Clone, Debug)]
pub struct PoolContext {
    pub memberships: Vec<Membership>,
    pub peers: Vec<Peer>,
    pub closed: Vec<VolumeAgreementBasisRow>,
    pub tenant_id: TenantId,
    /// The day the member's facts were read on, and its peers' when needed.
    pub as_of: NaiveDate,
}

/// The facts of the peers a live basis read, each loaded once.
#[derive(Default)]
pub struct PeerFacts(BTreeMap<SubscriptionId, LoadedFacts>);

impl PeerFacts {
    async fn of(
        &mut self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        as_of: NaiveDate,
    ) -> StoreResult<&LoadedFacts> {
        if let std::collections::btree_map::Entry::Vacant(entry) = self.0.entry(subscription_id) {
            let loaded = Box::pin(crate::services::evaluate::load::load_facts_unpooled(
                conn,
                tenant_id,
                subscription_id,
                as_of,
            ))
            .await?;
            entry.insert(loaded);
        }
        self.0
            .get(&subscription_id)
            .ok_or_else(|| Report::new(StoreError::ValueNotFound("peer facts".into())))
    }
}

type PeerUsageKey = (SubscriptionId, BillableMetricId, Window, NaiveDate);

/// Each peer's usage of a pooled metric over a window, read once per recompute pass and shared by
/// every member of the pass reading it (ADR-0021 §5).
#[derive(Clone, Default)]
pub struct PeerUsageMemo(Arc<Mutex<BTreeMap<PeerUsageKey, Decimal>>>);

tokio::task_local! {
    static PASS_MEMO: PeerUsageMemo;
}

impl PeerUsageMemo {
    /// Runs `fut` with this memo serving the peers' usage it reads.
    pub async fn scope<F: std::future::Future>(self, fut: F) -> F::Output {
        PASS_MEMO.scope(self, fut).await
    }

    fn current() -> Option<Self> {
        PASS_MEMO.try_with(Clone::clone).ok()
    }

    fn get(&self, key: &PeerUsageKey) -> Option<Decimal> {
        self.0.lock().ok()?.get(key).copied()
    }

    fn insert(&self, key: PeerUsageKey, usage: Decimal) {
        if let Ok(mut memo) = self.0.lock() {
            memo.insert(key, usage);
        }
    }
}

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::<Report<StoreError>>::into)
}

/// The agreements `subscription_id` is a member of, their other members and their closed windows.
pub async fn load_pool(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    as_of: NaiveDate,
) -> StoreResult<Option<PoolContext>> {
    let rows =
        db(VolumeAgreementMemberRow::memberships_of(conn, tenant_id, subscription_id).await)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let ids: Vec<VolumeAgreementId> = rows.iter().map(|(_, a)| a.id).collect();
    let metrics = db(VolumeAgreementMetricRow::list_of(conn, &ids).await)?;
    let memberships = rows
        .into_iter()
        .map(|(member, agreement)| Membership {
            metrics: metrics
                .iter()
                .filter(|m| m.agreement_id == agreement.id)
                .map(|m| m.billable_metric_id)
                .collect(),
            from: member.from_date,
            until: member.until_date,
            agreement,
        })
        .collect::<Vec<_>>();

    let mut peers = Vec::new();
    let mut closed = Vec::new();
    for agreement_id in ids.iter().collect::<BTreeSet<_>>() {
        closed.extend(db(VolumeAgreementBasisRow::of_agreement(
            conn,
            *agreement_id,
        )
        .await)?);
        for member in db(VolumeAgreementMemberRow::list_of(conn, tenant_id, *agreement_id).await)? {
            if member.subscription_id == subscription_id {
                continue;
            }
            peers.push(Peer {
                agreement_id: *agreement_id,
                subscription_id: member.subscription_id,
                from: member.from_date,
                until: member.until_date,
            });
        }
    }
    Ok(Some(PoolContext {
        memberships,
        peers,
        closed,
        tenant_id,
        as_of,
    }))
}

/// What a subscription's own invoices bill of `metric` in `window`, never below zero: each usage
/// read its evaluation plans within the window once, in what its fee bills it in (ADR-0021 §2).
pub async fn member_usage(
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    metric: BillableMetricId,
    window: Window,
) -> StoreResult<Decimal> {
    Ok(member_reads_total(client, loaded, metric, window, None)
        .await?
        .max(Decimal::ZERO))
}

/// What the member's reads of `metric` in `window` bill, besides those overlapping `besides`,
/// summed as read: a negative total is clamped by its caller, once, as the invoice clamps it.
async fn member_reads_total(
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    metric: BillableMetricId,
    window: Window,
    besides: Option<UsageWindow>,
) -> StoreResult<Decimal> {
    let mut facts = loaded.facts.clone();
    facts.reconcile_from = None;
    facts.arrears_from = None;
    let from = facts.timezone_history.start_of(window.0);
    let until = facts.timezone_history.start_of(window.1);
    let begun = usage_windows(&facts, until, &StorePricer)
        .map_err(crate::services::invoice_lines::fees::pricing_error)?;
    let mut reads = BTreeMap::new();
    for billed in begun {
        let inside = billed.read.from >= from && billed.read.until <= until;
        let excluded = besides
            .is_some_and(|other| billed.read.from < other.until && other.from < billed.read.until);
        if inside && !excluded && billed.row.fee.metric() == Some(metric) {
            reads
                .entry(UsageRead {
                    metric,
                    window: billed.read,
                })
                .or_insert(&billed.row.fee);
        }
    }
    let mut total = Decimal::ZERO;
    for (read, fee) in reads {
        total += billed_total(fee, &read_one(client, loaded, &read).await?);
    }
    Ok(total)
}

/// The bases of the pooled reads of `reads`, written into them: a closed window's, else the live
/// sum of every member's usage over it.
pub async fn serve_bases(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    reads: &mut UsageReads,
    needed: &[UsageRead],
) -> StoreResult<()> {
    let Some(pool) = loaded.pool.as_deref() else {
        return Ok(());
    };
    let mut peer_facts = PeerFacts::default();
    let mut served: BTreeMap<(VolumeAgreementId, BillableMetricId, Window), Decimal> =
        BTreeMap::new();
    for read in needed {
        let Some((membership, window)) = pooled_window(pool, &loaded.facts.timezone_history, read)
        else {
            continue;
        };
        let key = (membership.agreement.id, read.metric, window);
        if let Some(basis) = served.get(&key) {
            reads.insert_basis(*read, *basis);
            continue;
        }
        let basis = match closed_basis(pool, key.0, read.metric, window) {
            Some(basis) => basis,
            None => {
                live_basis(
                    conn,
                    client,
                    loaded,
                    &mut peer_facts,
                    key.0,
                    read.metric,
                    window,
                )
                .await?
            }
        };
        served.insert(key, basis);
        reads.insert_basis(*read, basis);
    }
    Ok(())
}

/// The bases `reads` priced the member's pooled reads at, one per agreement, metric and window.
pub fn priced_bases(loaded: &LoadedFacts, reads: &UsageReads) -> Vec<PricedBasis> {
    let Some(pool) = loaded.pool.as_deref() else {
        return Vec::new();
    };
    let mut bases: BTreeMap<(VolumeAgreementId, BillableMetricId, Window), Decimal> =
        BTreeMap::new();
    for (read, basis) in reads.bases() {
        if let Some((membership, window)) =
            pooled_window(pool, &loaded.facts.timezone_history, read)
        {
            bases.insert((membership.agreement.id, read.metric, window), *basis);
        }
    }
    bases
        .into_iter()
        .map(|((agreement_id, metric, window), quantity)| PricedBasis {
            agreement_id,
            metric,
            window,
            quantity,
        })
        .collect()
}

/// Records what a member invoice's pooled lines were priced at, once, as it is issued.
pub async fn record_priced_bases_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    invoice_id: InvoiceId,
    bases: &[PricedBasis],
) -> StoreResult<()> {
    if bases.is_empty() {
        return Ok(());
    }
    let recorded_at = common_clock::now();
    let rows: Vec<VolumeAgreementInvoiceBasisRow> = bases
        .iter()
        .map(|basis| VolumeAgreementInvoiceBasisRow {
            tenant_id,
            invoice_id,
            agreement_id: basis.agreement_id,
            billable_metric_id: basis.metric,
            period_start: basis.window.0,
            period_end: basis.window.1,
            quantity: basis.quantity,
            recorded_at,
        })
        .collect();
    db(VolumeAgreementInvoiceBasisRow::insert_new(conn, &rows).await).map(drop)
}

/// The membership and agreement window pooling `read`: none when its metric is not pooled or the
/// read falls outside one window, its dates counted in the member's `calendar`.
fn pooled_window<'p>(
    pool: &'p PoolContext,
    timezone_history: &TimezoneHistory,
    read: &UsageRead,
) -> Option<(&'p Membership, Window)> {
    pool.memberships.iter().find_map(|m| {
        let window = m.window_of(timezone_history.day_of(read.window.from))?;
        (m.metrics.contains(&read.metric)
            && read.window.until <= timezone_history.start_of(window.1))
        .then_some((m, window))
    })
}

fn closed_basis(
    pool: &PoolContext,
    agreement_id: VolumeAgreementId,
    metric: BillableMetricId,
    window: Window,
) -> Option<Decimal> {
    pool.closed
        .iter()
        .find(|row| {
            row.agreement_id == agreement_id
                && row.billable_metric_id == metric
                && row.period_start == window.0
        })
        .map(|row| row.quantity)
}

fn peers_covering(
    pool: &PoolContext,
    agreement_id: VolumeAgreementId,
    window: Window,
) -> impl Iterator<Item = &Peer> {
    pool.peers.iter().filter(move |p| {
        p.agreement_id == agreement_id
            && p.from <= window.0
            && p.until.is_none_or(|until| window.1 <= until)
    })
}

/// What a member's usage read priced outside its invoice (estimates, projections, credit
/// settlement) picks its tiers at (ADR-0021 §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadPool {
    /// The window's closed basis.
    Closed(Decimal),
    /// An open window, as metering stood when the read was planned: the member's own other reads
    /// in it, summed unclamped, and the other members' usage of it.
    Live { own: Decimal, peers: Decimal },
}

impl ReadPool {
    /// The basis a read whose usage is `read` is priced at, as the invoice prices it: the member's
    /// reads in the window clamped at zero once, together, plus its peers'.
    pub fn basis(&self, read: Decimal) -> Decimal {
        match self {
            Self::Closed(basis) => *basis,
            Self::Live { own, peers } => *peers + (*own + read).max(Decimal::ZERO),
        }
    }
}

/// The pool of one of a member's usage reads: none outside an agreement.
pub async fn read_pool(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    peer_facts: &mut PeerFacts,
    read: &UsageRead,
) -> StoreResult<Option<ReadPool>> {
    let Some(pool) = loaded.pool.as_deref() else {
        return Ok(None);
    };
    let Some((membership, window)) = pooled_window(pool, &loaded.facts.timezone_history, read)
    else {
        return Ok(None);
    };
    let agreement_id = membership.agreement.id;
    if let Some(basis) = closed_basis(pool, agreement_id, read.metric, window) {
        return Ok(Some(ReadPool::Closed(basis)));
    }
    let own = member_reads_total(client, loaded, read.metric, window, Some(read.window)).await?;
    let peers = peers_usage(
        conn,
        client,
        pool,
        peer_facts,
        agreement_id,
        read.metric,
        window,
    )
    .await?;
    Ok(Some(ReadPool::Live { own, peers }))
}

/// The agreement window holding `day`, its first one before it starts.
pub fn open_window(agreement: &VolumeAgreementRow, day: NaiveDate) -> StoreResult<Window> {
    agreement_grid(agreement)
        .and_then(|grid| grid.period_containing(day.max(agreement.start_date)))
        .ok_or_else(|| {
            Report::new(StoreError::InvalidArgument(
                "The agreement has no period on that day".into(),
            ))
        })
}

/// Every member's customer marked for a credit recompute, and `leaver`'s, out of the members
/// once its membership ended: a join or a leave moves the volume their pending costs are priced
/// at (ADR-0021 §5).
pub async fn mark_members_for_recompute(
    conn: &mut PgConn,
    tenant_id: TenantId,
    agreement_id: VolumeAgreementId,
    leaver: Option<CustomerId>,
) -> StoreResult<()> {
    let now = common_clock::now();
    let mut members =
        db(VolumeAgreementMemberRow::member_customers(conn, tenant_id, agreement_id, now).await)?;
    if let Some(leaver) = leaver.filter(|leaver| !members.contains(leaver)) {
        members.push(leaver);
    }
    let customers: Vec<(TenantId, CustomerId)> = members
        .into_iter()
        .map(|customer_id| (tenant_id, customer_id))
        .collect();
    db(
        diesel_models::customer_credit::CreditRecomputeMarkRow::upsert_many(conn, &customers).await,
    )?;
    Ok(())
}

/// Adds the subscription to the agreement from `from`, the agreement's open period when none,
/// once [`check_member`] accepts it, under the tenant's membership lock.
pub async fn join_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    agreement_id: VolumeAgreementId,
    subscription_id: SubscriptionId,
    from: Option<NaiveDate>,
) -> StoreResult<VolumeAgreementMemberId> {
    let refuse = |msg: String| Err(Report::new(StoreError::InvalidArgument(msg)));
    db(VolumeAgreementMemberRow::lock_tenant_memberships(conn, tenant_id).await)?;
    let agreement = db(VolumeAgreementRow::find(conn, tenant_id, agreement_id).await)?;
    if agreement.archived_at.is_some() {
        return refuse(format!(
            "The volume agreement {} is archived",
            agreement.name
        ));
    }
    let from = match from {
        Some(from) => from,
        None => {
            let timezone_history =
                member_timezone_history(conn, tenant_id, subscription_id).await?;
            open_window(&agreement, timezone_history.day_of(common_clock::now()))?.0
        }
    };
    if from < agreement.start_date {
        return refuse("A membership starts on or after the agreement's start".into());
    }
    let metrics = pooled_metrics(conn, agreement_id).await?;
    check_member(
        conn,
        tenant_id,
        &agreement,
        &metrics,
        subscription_id,
        from,
        agreement.end_date,
    )
    .await?;
    let row = VolumeAgreementMemberRow {
        id: VolumeAgreementMemberId::new(),
        tenant_id,
        agreement_id,
        subscription_id,
        from_date: from,
        until_date: agreement.end_date,
        created_at: common_clock::now(),
    };
    db(row.insert(conn).await)?;
    mark_members_for_recompute(conn, tenant_id, agreement_id, None).await?;
    Ok(row.id)
}

pub async fn pooled_metrics(
    conn: &mut PgConn,
    agreement_id: VolumeAgreementId,
) -> StoreResult<Vec<BillableMetricId>> {
    Ok(
        db(VolumeAgreementMetricRow::list_of(conn, &[agreement_id]).await)?
            .into_iter()
            .map(|m| m.billable_metric_id)
            .collect(),
    )
}

/// Every member's usage of `metric` over `window`, summed (ADR-0021 §2): `loaded`'s own and
/// its peers', their facts loaded into `peer_facts`.
pub async fn live_basis(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    loaded: &LoadedFacts,
    peer_facts: &mut PeerFacts,
    agreement_id: VolumeAgreementId,
    metric: BillableMetricId,
    window: Window,
) -> StoreResult<Decimal> {
    let Some(pool) = loaded.pool.as_deref() else {
        return member_usage(client, loaded, metric, window).await;
    };
    let own = member_usage(client, loaded, metric, window).await?;
    let peers = peers_usage(conn, client, pool, peer_facts, agreement_id, metric, window).await?;
    Ok(own + peers)
}

/// The usage of `metric` over `window` of the peers whose membership covers it, each read once
/// per recompute pass when one is running.
async fn peers_usage(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    pool: &PoolContext,
    peer_facts: &mut PeerFacts,
    agreement_id: VolumeAgreementId,
    metric: BillableMetricId,
    window: Window,
) -> StoreResult<Decimal> {
    let memo = PeerUsageMemo::current();
    let mut total = Decimal::ZERO;
    for peer in peers_covering(pool, agreement_id, window) {
        let key = (peer.subscription_id, metric, window, pool.as_of);
        if let Some(usage) = memo.as_ref().and_then(|memo| memo.get(&key)) {
            total += usage;
            continue;
        }
        let facts = peer_facts
            .of(conn, pool.tenant_id, peer.subscription_id, pool.as_of)
            .await?;
        let usage = member_usage(client, facts, metric, window).await?;
        if let Some(memo) = &memo {
            memo.insert(key, usage);
        }
        total += usage;
    }
    Ok(total)
}

/// The windows of the subscription's agreements its recurring invoice dated `invoice_date` bills
/// the usage of: those ending on that day.
fn windows_ending(pool: &PoolContext, invoice_date: NaiveDate) -> Vec<(&Membership, Window)> {
    pool.memberships
        .iter()
        .filter(|m| !m.metrics.is_empty())
        .filter_map(|m| {
            let window = m.window_of(invoice_date.pred_opt()?)?;
            (window.1 == invoice_date).then_some((m, window))
        })
        .collect()
}

/// When a window closes: once it has ended for its last member, plus the longest grace of its
/// members' entities (ADR-0021 §4).
pub async fn close_at(
    conn: &mut PgConn,
    tenant_id: TenantId,
    agreement_id: VolumeAgreementId,
    window: Window,
) -> StoreResult<chrono::NaiveDateTime> {
    let ended = window_ended(conn, tenant_id, agreement_id, window).await?;
    let grace = db(VolumeAgreementMemberRow::longest_grace_hours(
        conn,
        tenant_id,
        agreement_id,
        window.0,
        window.1,
    )
    .await)?
    .unwrap_or(0)
    .max(0);
    Ok(ended.naive_utc() + chrono::Duration::hours(i64::from(grace)))
}

/// When `window` has ended for every member covering it: each counts its dates in its own
/// calendar, so the window ends at the latest of their midnights of its end (ADR-0029 §5).
async fn window_ended(
    conn: &mut PgConn,
    tenant_id: TenantId,
    agreement_id: VolumeAgreementId,
    window: Window,
) -> StoreResult<DateTime<Utc>> {
    let members: Vec<SubscriptionId> =
        db(
            VolumeAgreementMemberRow::covering(conn, tenant_id, agreement_id, window.0, window.1)
                .await,
        )?
        .into_iter()
        .map(|member| member.subscription_id)
        .collect();
    let subscriptions = db(
        diesel_models::subscriptions::SubscriptionRow::list_subscriptions_by_ids(
            conn, &tenant_id, &members,
        )
        .await,
    )?;
    let mut closes = Vec::with_capacity(subscriptions.len());
    for subscription in &subscriptions {
        closes.push(subscription.timezone_history()?.start_of(window.1));
    }
    Ok(closes
        .into_iter()
        .max()
        .unwrap_or_else(|| Timezone::UTC.start_of(window.1)))
}

/// The zones of the member's customer, which its billing days are counted in.
pub(crate) async fn member_timezone_history(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<TimezoneHistory> {
    let subscription = db(
        diesel_models::subscriptions::SubscriptionRow::get_subscription_by_id(
            conn,
            &tenant_id,
            subscription_id,
        )
        .await,
    )?;
    Ok(subscription.timezone_history()?)
}

/// The earliest a member's recurring invoice dated `invoice_date` may be finalized: once every
/// window it bills has closed. None for a subscription in no agreement.
pub async fn finalization_hold(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    invoice_date: NaiveDate,
) -> StoreResult<Option<chrono::NaiveDateTime>> {
    let Some(pool) = load_memberships(conn, tenant_id, subscription_id, invoice_date).await? else {
        return Ok(None);
    };
    let mut hold = None;
    for (membership, window) in windows_ending(&pool, invoice_date) {
        let at = close_at(conn, tenant_id, membership.agreement.id, window).await?;
        hold = hold.max(Some(at));
    }
    Ok(hold)
}

/// The subscription's memberships alone, without its peers' facts.
async fn load_memberships(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    as_of: NaiveDate,
) -> StoreResult<Option<PoolContext>> {
    let rows =
        db(VolumeAgreementMemberRow::memberships_of(conn, tenant_id, subscription_id).await)?;
    if rows.is_empty() {
        return Ok(None);
    }
    let ids: Vec<VolumeAgreementId> = rows.iter().map(|(_, a)| a.id).collect();
    let metrics = db(VolumeAgreementMetricRow::list_of(conn, &ids).await)?;
    Ok(Some(PoolContext {
        memberships: rows
            .into_iter()
            .map(|(member, agreement)| Membership {
                metrics: metrics
                    .iter()
                    .filter(|m| m.agreement_id == agreement.id)
                    .map(|m| m.billable_metric_id)
                    .collect(),
                from: member.from_date,
                until: member.until_date,
                agreement,
            })
            .collect(),
        peers: Vec::new(),
        closed: Vec::new(),
        tenant_id,
        as_of,
    }))
}

/// Closes the windows the members' recurring invoices (subscription, invoice date) bill, before
/// they are priced, under the tenant's membership lock then the windows' in one order: a basis is
/// written once and read as written by every later member (ADR-0021 §4).
pub async fn close_windows_tx(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    tenant_id: TenantId,
    invoices: &[(SubscriptionId, NaiveDate)],
) -> StoreResult<()> {
    let mut windows: BTreeMap<(VolumeAgreementId, NaiveDate), (Membership, Window)> =
        BTreeMap::new();
    for (subscription_id, invoice_date) in invoices {
        let Some(pool) = load_memberships(conn, tenant_id, *subscription_id, *invoice_date).await?
        else {
            continue;
        };
        for (membership, window) in windows_ending(&pool, *invoice_date) {
            windows
                .entry((membership.agreement.id, window.0))
                .or_insert_with(|| (membership.clone(), window));
        }
    }
    let mut to_close = Vec::new();
    for ((agreement_id, start), (membership, window)) in windows {
        let closed = db(VolumeAgreementBasisRow::of_window(conn, agreement_id, start).await)?;
        if membership
            .metrics
            .iter()
            .any(|metric| !closed.iter().any(|row| row.billable_metric_id == *metric))
        {
            to_close.push((membership, window));
        }
    }
    if to_close.is_empty() {
        return Ok(());
    }
    db(VolumeAgreementMemberRow::lock_tenant_memberships(conn, tenant_id).await)?;
    for (membership, window) in &to_close {
        db(VolumeAgreementBasisRow::lock_window(conn, membership.agreement.id, window.0).await)?;
    }
    let now = common_clock::now();
    for (membership, window) in to_close {
        let agreement = &membership.agreement;
        let closed = db(VolumeAgreementBasisRow::of_window(conn, agreement.id, window.0).await)?;
        let open: Vec<BillableMetricId> = membership
            .metrics
            .iter()
            .filter(|metric| !closed.iter().any(|row| row.billable_metric_id == **metric))
            .copied()
            .collect();
        if open.is_empty() {
            continue;
        }
        let rows: Vec<VolumeAgreementBasisRow> =
            window_bases(conn, client, tenant_id, agreement.id, &open, window)
                .await?
                .into_iter()
                .map(|(metric, basis)| VolumeAgreementBasisRow {
                    tenant_id,
                    agreement_id: agreement.id,
                    billable_metric_id: metric,
                    period_start: window.0,
                    period_end: window.1,
                    quantity: basis,
                    closed_at: now,
                })
                .collect();
        db(VolumeAgreementBasisRow::insert_new(conn, &rows).await)?;
    }
    Ok(())
}

/// Refuses `subscription_id` as a member of `agreement` over `[from, until)` when its pooled fees
/// would not bill the agreement's windows, its currency is another, it is in another agreement
/// then, its invoice of a window it joins is issued, or it would count a customer twice (§1–§3).
pub async fn check_member(
    conn: &mut PgConn,
    tenant_id: TenantId,
    agreement: &VolumeAgreementRow,
    metrics: &[BillableMetricId],
    subscription_id: SubscriptionId,
    from: NaiveDate,
    until: Option<NaiveDate>,
) -> StoreResult<()> {
    let refuse = |msg: String| Err(Report::new(StoreError::InvalidArgument(msg)));
    let grid = agreement_grid(agreement)
        .ok_or_else(|| Report::new(StoreError::InvalidArgument("Invalid agreement grid".into())))?;
    if !grid.is_boundary(from) || until.is_some_and(|until| !grid.is_boundary(until)) {
        return refuse("A membership starts and ends on the agreement's period boundaries".into());
    }
    let oldest_open = db(VolumeAgreementBasisRow::of_agreement(conn, agreement.id).await)?
        .iter()
        .map(|row| row.period_end)
        .max();
    if oldest_open.is_some_and(|open| from < open || until.is_some_and(|until| until < open)) {
        return refuse("A membership cannot change a period the agreement has closed".into());
    }

    let loaded = Box::pin(crate::services::evaluate::load::load_facts_unpooled(
        conn,
        tenant_id,
        subscription_id,
        from,
    ))
    .await?;
    let subscription = db(
        diesel_models::subscriptions::SubscriptionRow::get_subscription_by_id(
            conn,
            &tenant_id,
            subscription_id,
        )
        .await,
    )?;
    if subscription.subscription.currency != agreement.currency {
        return refuse(format!(
            "The subscription bills in {}, the agreement in {}",
            subscription.subscription.currency, agreement.currency
        ));
    }

    for (member, other) in
        db(VolumeAgreementMemberRow::memberships_of(conn, tenant_id, subscription_id).await)?
    {
        let overlaps = member.from_date < until.unwrap_or(NaiveDate::MAX)
            && member.until_date.is_none_or(|end| from < end);
        if overlaps {
            return refuse(format!(
                "The subscription is in the volume agreement {} over these dates",
                other.name
            ));
        }
    }

    let first_close = grid.period_containing(from).map_or(from, |(_, end)| end);
    if db(VolumeAgreementMemberRow::has_issued_recurring_since(
        conn,
        tenant_id,
        subscription_id,
        first_close,
    )
    .await)?
    {
        return refuse(
            "The subscription's invoice of a period it would join is already issued: join from \
             the next period"
                .into(),
        );
    }

    if let Some(reason) = misaligned(&loaded, &grid, metrics, from, until)? {
        return refuse(format!("{reason}: align its billing day and cadence first"));
    }
    let twice = counted_twice(
        conn,
        tenant_id,
        agreement.id,
        metrics,
        &loaded,
        subscription_id,
        from,
        until,
    )
    .await?;
    if twice {
        return refuse("Another member reads the same customer's usage of a pooled metric".into());
    }
    Ok(())
}

/// Whether the member reads the customer-level usage of a pooled metric another member of the
/// same customer reads too over `[from, until)`: that customer would count twice (ADR-0021 §2).
#[allow(clippy::too_many_arguments)]
async fn counted_twice(
    conn: &mut PgConn,
    tenant_id: TenantId,
    agreement_id: VolumeAgreementId,
    metrics: &[BillableMetricId],
    loaded: &LoadedFacts,
    subscription_id: SubscriptionId,
    from: NaiveDate,
    until: Option<NaiveDate>,
) -> StoreResult<bool> {
    let customer_wide = |loaded: &LoadedFacts| {
        loaded
            .metrics
            .iter()
            .any(|m| metrics.contains(&m.id) && m.usage_scope.is_customer_wide())
    };
    if !customer_wide(loaded) {
        return Ok(false);
    }
    for peer in db(VolumeAgreementMemberRow::list_of(conn, tenant_id, agreement_id).await)? {
        let overlaps = peer.from_date < until.unwrap_or(NaiveDate::MAX)
            && peer.until_date.is_none_or(|end| from < end);
        if !overlaps || peer.subscription_id == subscription_id {
            continue;
        }
        let other = Box::pin(crate::services::evaluate::load::load_facts_unpooled(
            conn,
            tenant_id,
            peer.subscription_id,
            from,
        ))
        .await?;
        if other.customer_id == loaded.customer_id && customer_wide(&other) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Why a usage window of a pooled fee within `[from, until)` is not keyed on a period of its grid
/// ending with the agreement window around it and starting in it (a subscription starting late),
/// as the fee's grid must be the agreement's (ADR-0021 §3); none when every one is.
fn misaligned(
    loaded: &LoadedFacts,
    grid: &Grid,
    metrics: &[BillableMetricId],
    from: NaiveDate,
    until: Option<NaiveDate>,
) -> StoreResult<Option<String>> {
    let mut facts = loaded.facts.clone();
    facts.reconcile_from = None;
    facts.arrears_from = None;
    let horizon = until.unwrap_or_else(|| {
        from.checked_add_months(chrono::Months::new(grid.months() * 13))
            .unwrap_or(from)
    });
    let timezone_history = facts.timezone_history.clone();
    let begun = usage_windows(&facts, timezone_history.start_of(horizon), &StorePricer)
        .map_err(crate::services::invoice_lines::fees::pricing_error)?;
    for billed in begun {
        let Some(metric) = billed.row.fee.metric() else {
            continue;
        };
        let day = timezone_history.day_of(billed.read.from);
        if !metrics.contains(&metric) || day < from || until.is_some_and(|until| day >= until) {
            continue;
        }
        let aligned = grid.period_containing(day).is_some_and(|window| {
            billed.period.1 == window.1
                && window.0 <= billed.period.0
                && billed.read.until <= timezone_history.start_of(window.1)
        });
        if !aligned {
            return Ok(Some(format!(
                "The subscription bills {} over periods from {} to {}, not the agreement's \
                 periods",
                billed.row.fee.name, billed.period.0, billed.period.1
            )));
        }
    }
    Ok(None)
}

/// The live volume of each of `metrics` over `window`: every member covering it, its own usage.
pub async fn window_bases(
    conn: &mut PgConn,
    client: &dyn UsageClient,
    tenant_id: TenantId,
    agreement_id: VolumeAgreementId,
    metrics: &[BillableMetricId],
    window: Window,
) -> StoreResult<Vec<(BillableMetricId, Decimal)>> {
    let members =
        db(
            VolumeAgreementMemberRow::covering(conn, tenant_id, agreement_id, window.0, window.1)
                .await,
        )?;
    let mut loaded = Vec::with_capacity(members.len());
    for member in &members {
        loaded.push(
            Box::pin(crate::services::evaluate::load::load_facts_unpooled(
                conn,
                tenant_id,
                member.subscription_id,
                window.1,
            ))
            .await?,
        );
    }
    let mut bases = Vec::with_capacity(metrics.len());
    for metric in metrics {
        let mut basis = Decimal::ZERO;
        for facts in &loaded {
            basis += member_usage(client, facts, *metric, window).await?;
        }
        bases.push((*metric, basis));
    }
    Ok(bases)
}

impl crate::services::ServicesEdge {
    /// The live volume of the agreement's pooled metrics over its window holding `day`.
    pub async fn volume_agreement_live_bases(
        &self,
        tenant_id: TenantId,
        agreement_id: VolumeAgreementId,
        day: NaiveDate,
    ) -> StoreResult<Option<(Window, Vec<(BillableMetricId, Decimal)>)>> {
        let mut conn = self.store.get_conn().await?;
        let agreement = db(VolumeAgreementRow::find(&mut conn, tenant_id, agreement_id).await)?;
        let Some(window) = agreement_grid(&agreement).and_then(|g| g.period_containing(day)) else {
            return Ok(None);
        };
        let metrics: Vec<BillableMetricId> =
            db(VolumeAgreementMetricRow::list_of(&mut conn, &[agreement_id]).await)?
                .into_iter()
                .map(|m| m.billable_metric_id)
                .collect();
        let bases = window_bases(
            &mut conn,
            self.services.usage_client.as_ref(),
            tenant_id,
            agreement_id,
            &metrics,
            window,
        )
        .await?;
        Ok(Some((window, bases)))
    }
}

/// The customers sharing a volume agreement with one of `customers`: a member's usage moves
/// their pending costs, so their projections are recomputed with it (ADR-0021 §5).
pub async fn peer_customers(
    conn: &mut PgConn,
    customers: &[(TenantId, CustomerId)],
) -> StoreResult<Vec<(TenantId, CustomerId)>> {
    let now = common_clock::now();
    let mut by_tenant: std::collections::HashMap<TenantId, Vec<CustomerId>> =
        std::collections::HashMap::new();
    for (tenant_id, customer_id) in customers {
        by_tenant.entry(*tenant_id).or_default().push(*customer_id);
    }
    let mut peers = Vec::new();
    for (tenant_id, customer_ids) in by_tenant {
        peers.extend(
            db(
                VolumeAgreementMemberRow::peer_customers(conn, tenant_id, &customer_ids, now).await,
            )?
            .into_iter()
            .map(|customer_id| (tenant_id, customer_id)),
        );
    }
    Ok(peers)
}

/// After a change on a member: refused when a pooled fee no longer bills the agreement's windows
/// from the open period on, or reads a customer's usage another member reads (ADR-0021 §2, §3).
pub async fn recheck_memberships_tx(
    conn: &mut PgConn,
    timezone_history: &TimezoneHistory,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<()> {
    if db(VolumeAgreementMemberRow::memberships_of(conn, tenant_id, subscription_id).await)?
        .is_empty()
    {
        return Ok(());
    }
    db(VolumeAgreementMemberRow::lock_tenant_memberships(conn, tenant_id).await)?;
    let today = timezone_history.day_of(common_clock::now());
    let Some(pool) = load_memberships(conn, tenant_id, subscription_id, today).await? else {
        return Ok(());
    };
    let mut loaded = None;
    for membership in &pool.memberships {
        let Some(grid) = agreement_grid(&membership.agreement) else {
            continue;
        };
        let open = grid
            .period_containing(today)
            .map_or(membership.from, |(start, _)| start.max(membership.from));
        if membership.until.is_some_and(|until| until <= open) {
            continue;
        }
        if loaded.is_none() {
            loaded = Some(
                Box::pin(crate::services::evaluate::load::load_facts_unpooled(
                    conn,
                    tenant_id,
                    subscription_id,
                    today,
                ))
                .await?,
            );
        }
        if let Some(facts) = &loaded {
            let name = &membership.agreement.name;
            let refuse = |reason: String| {
                Err(Report::new(StoreError::InvalidArgument(format!(
                    "{reason}: the subscription is in the volume agreement {name}, leave the \
                     agreement first"
                ))))
            };
            if let Some(reason) =
                misaligned(facts, &grid, &membership.metrics, open, membership.until)?
            {
                return refuse(reason);
            }
            let twice = counted_twice(
                conn,
                tenant_id,
                membership.agreement.id,
                &membership.metrics,
                facts,
                subscription_id,
                open,
                membership.until,
            )
            .await?;
            if twice {
                return refuse(
                    "Another member reads the same customer's usage of a pooled metric".into(),
                );
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{PeerUsageMemo, ReadPool};
    use common_domain::ids::{BaseId, BillableMetricId, SubscriptionId};
    use rust_decimal_macros::dec;

    #[tokio::test]
    async fn a_pass_shares_what_its_members_read_of_a_peer_and_nothing_outlives_it() {
        let day = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let key = (
            SubscriptionId::new(),
            BillableMetricId::new(),
            (day, day + chrono::Months::new(1)),
            day,
        );
        let memo = PeerUsageMemo::default();
        memo.clone()
            .scope(async {
                let pass = PeerUsageMemo::current().expect("in the pass");
                pass.insert(key, dec!(400000));
            })
            .await;
        let read = memo
            .clone()
            .scope(async { PeerUsageMemo::current().and_then(|pass| pass.get(&key)) })
            .await;
        assert_eq!(
            read,
            Some(dec!(400000)),
            "another batch of the pass reads it"
        );
        assert!(
            PeerUsageMemo::current().is_none(),
            "outside a pass, read live"
        );
    }

    #[test]
    fn an_estimate_clamps_the_members_reads_together_as_its_invoice() {
        let pool = ReadPool::Live {
            own: dec!(-50),
            peers: dec!(100),
        };
        assert_eq!(pool.basis(dec!(80)), dec!(130), "max(0, -50 + 80) + 100");
        assert_eq!(pool.basis(dec!(20)), dec!(100), "max(0, -50 + 20) + 100");
        assert_eq!(ReadPool::Closed(dec!(800)).basis(dec!(80)), dec!(800));
    }
}
