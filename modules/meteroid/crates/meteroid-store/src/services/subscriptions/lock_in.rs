//! A term's lock-in (R-195) and what ending it early costs (R-196): a cancellation dated before
//! the first term end it may still take is early; the term's policy refuses it, or bills a fee and
//! keeps the advance billed. The milestones not billed yet are billed on the ending (R-197).
use chrono::NaiveDate;
use common_domain::ids::{BaseId, SubscriptionId, SubscriptionPriceComponentId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::contract_milestones::SubscriptionMilestoneRow;
use diesel_models::subscription_components::SubscriptionComponentRow;
use diesel_models::subscription_phases::SubscriptionTermRow;
use error_stack::Report;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use meteroid_domain::StoreResult;
use meteroid_domain::SubscriptionDetails;
use meteroid_domain::errors::StoreError;
use meteroid_domain::subscription_phases::{Cancellation, LockInOverride, TerminationFee};

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

pub(crate) const TERMINATION_FEE_NAME: &str = "Early termination fee";

/// What an early cancellation owes its term, written beside its ending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EarlyEnding {
    /// The policy that makes it early.
    pub cancellation: Cancellation,
    /// The first term end the cancellation could have taken instead.
    pub free_on: NaiveDate,
    pub keeps_advance: bool,
    pub fee_subunit: Option<i64>,
    pub bills_milestones: bool,
    /// What the milestones it bills come to; 0 when waived.
    pub milestones_subunit: i64,
    pub override_reason: Option<String>,
}

impl EarlyEnding {
    /// What the ending bills its term, read by a preview, on `effective_date`.
    pub(crate) fn preview(
        &self,
        effective_date: NaiveDate,
    ) -> meteroid_domain::subscription_phases::EarlyTerminationPreview {
        meteroid_domain::subscription_phases::EarlyTerminationPreview {
            effective_date,
            free_on: self.free_on,
            cancellation: self.cancellation,
            fee_subunit: self.fee_subunit,
            milestones_subunit: self.milestones_subunit,
        }
    }
}

/// The term ends from `end` on, rolled by its renewals, each with its notice cutoff.
fn ends_from(row: &SubscriptionTermRow, anchor: u32) -> impl Iterator<Item = NaiveDate> + '_ {
    let months = u32::try_from(row.renewal_months).unwrap_or(1).max(1);
    std::iter::successors(Some(row.term_end), move |end| {
        row.auto_renew
            .then(|| super::terms::months_on_anchor(*end, months, anchor))
            .flatten()
    })
    .take(1200)
}

/// The first term end on or after `on` whose notice the request at `requested_on` still meets:
/// a renewal whose cutoff passed is taken, the next end is the free one.
pub(crate) fn free_end(
    row: &SubscriptionTermRow,
    anchor: u32,
    on: NaiveDate,
    requested_on: NaiveDate,
) -> Option<NaiveDate> {
    let notice = chrono::Duration::days(i64::from(row.notice_days.max(0)));
    ends_from(row, anchor)
        .filter(|end| *end >= on)
        .find(|end| !row.auto_renew || requested_on <= *end - notice)
}

fn conflict(message: String) -> Report<StoreError> {
    Report::new(StoreError::Conflict(message))
}

/// A cancellation's date against its term's policy, nothing decided yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Assessment {
    pub cancellation: Cancellation,
    pub free_on: NaiveDate,
    /// The termination fee its policy bills, before any waiver.
    pub fee_subunit: Option<i64>,
    /// What the milestones not billed yet would bill on the ending.
    pub milestones_subunit: i64,
}

/// Whether a cancellation ending on `on`, requested on `requested_on`, is early under a term that
/// restricts it: `None` when there is no term, it lets it end any day, the date is a term end it
/// may take, or the lock-in has not started (a trial, before billing starts).
pub(crate) async fn assess_tx(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    on: NaiveDate,
    requested_on: NaiveDate,
) -> StoreResult<Option<Assessment>> {
    assess_priced_tx(conn, details, on, requested_on, true).await
}

/// [`assess_tx`], its fee and milestones left at zero unless `priced`.
pub(crate) async fn assess_priced_tx(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    on: NaiveDate,
    requested_on: NaiveDate,
    priced: bool,
) -> StoreResult<Option<Assessment>> {
    let sub = &details.subscription;
    let Some(row) = db(SubscriptionTermRow::find(conn, &sub.tenant_id, sub.id).await)? else {
        return Ok(None);
    };
    let cancellation = Cancellation::from_columns(
        &row.cancellation,
        row.termination_fee_subunit,
        row.termination_fee_percent,
    );
    let billing_start = sub.billing_start_date.unwrap_or(sub.start_date);
    let in_trial = sub.status == meteroid_domain::SubscriptionStatusEnum::TrialActive;
    let free_on = free_end(&row, u32::from(sub.billing_day_anchor), on, requested_on);
    let early = !in_trial && on >= billing_start && free_on.is_some_and(|free| on < free);
    let (Some(free_on), true, false) = (free_on, early, cancellation.is_anytime()) else {
        return Ok(None);
    };
    if !priced {
        return Ok(Some(Assessment {
            cancellation,
            free_on,
            fee_subunit: None,
            milestones_subunit: 0,
        }));
    }
    let fee_subunit = match cancellation {
        Cancellation::WithFee { fee } => Some(
            termination_fee_tx(
                conn,
                sub.tenant_id,
                sub.id,
                &sub.timezone_history,
                fee,
                on,
                free_on,
            )
            .await?,
        ),
        _ => None,
    };
    let milestones_subunit = db(SubscriptionMilestoneRow::list(conn, sub.tenant_id, sub.id).await)?
        .iter()
        .filter(|m| pending_on(m, on))
        .map(|m| m.amount_subunit)
        .sum();
    Ok(Some(Assessment {
        cancellation,
        free_on,
        fee_subunit,
        milestones_subunit,
    }))
}

/// Not billed nor waived, and not left to a day of its own before `on`.
fn pending_on(milestone: &SubscriptionMilestoneRow, on: NaiveDate) -> bool {
    milestone.component_id.is_none()
        && milestone.billed_at.is_none()
        && milestone.waived_at.is_none()
        && milestone.due_date.is_none_or(|due| due >= on)
}

/// What a cancellation ending on `on`, requested on `requested_on`, owes the subscription's term:
/// `None` when it is not early (R-195). A customer never ends a locked term early; an operator
/// does with `over`, which may refund the advance and waive the fee and milestones.
pub(in crate::services) async fn early_ending_tx(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    on: NaiveDate,
    requested_on: NaiveDate,
    customer: bool,
    over: Option<&LockInOverride>,
) -> StoreResult<Option<EarlyEnding>> {
    let Some(assessed) = assess_tx(conn, details, on, requested_on).await? else {
        return refuse_unneeded(over).map(|_| None);
    };
    let free_on = assessed.free_on;
    if customer {
        return Err(conflict(format!(
            "Your contract runs until {free_on}: the subscription can be cancelled on that date, \
             or ended earlier by your account manager"
        )));
    }
    if let Some(over) = over
        && !(1..=500).contains(&over.reason.trim().chars().count())
    {
        return Err(Report::new(StoreError::InvalidArgument(
            "ending a term early gives its reason, at most 500 characters".to_string(),
        )));
    }
    if assessed.cancellation == Cancellation::AtTermEnd && over.is_none() {
        return Err(conflict(format!(
            "The contract term locks this subscription until {free_on}: cancel it on that date, \
             or end it early with a reason"
        )));
    }
    let waived = over.is_some_and(|over| over.waive_charges);
    Ok(Some(EarlyEnding {
        cancellation: assessed.cancellation,
        free_on,
        keeps_advance: !over.is_some_and(|over| over.refund_unused),
        fee_subunit: assessed.fee_subunit.filter(|fee| *fee > 0 && !waived),
        bills_milestones: !waived,
        milestones_subunit: if waived {
            0
        } else {
            assessed.milestones_subunit
        },
        override_reason: over.map(|over| over.reason.trim().to_string()),
    }))
}

fn refuse_unneeded(over: Option<&LockInOverride>) -> StoreResult<()> {
    match over {
        Some(_) => Err(Report::new(StoreError::InvalidArgument(
            "nothing to override: the term lets the subscription end on this date".to_string(),
        ))),
        None => Ok(()),
    }
}

/// The fee of an ending on `on` before `free_on`: fixed, or a percent of the fixed fees the facts
/// bill from `on` up to `free_on` with no ending, rounded toward zero (R-196).
async fn termination_fee_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    timezone_history: &TimezoneHistory,
    fee: TerminationFee,
    on: NaiveDate,
    free_on: NaiveDate,
) -> StoreResult<i64> {
    let percent = match fee {
        TerminationFee::Fixed { amount_subunit } => return Ok(amount_subunit),
        TerminationFee::Remaining { percent } => percent,
    };
    let remaining = fixed_fees_between_tx(
        conn,
        tenant_id,
        subscription_id,
        timezone_history,
        on,
        free_on,
    )
    .await?;
    Ok((Decimal::from(remaining) * percent / Decimal::ONE_HUNDRED)
        .trunc()
        .to_i64()
        .unwrap_or(0)
        .max(0))
}

/// What the fixed fees bill for the periods starting in `[from, until)`, the subscription's
/// cancellation left out: the term it would have run.
async fn fixed_fees_between_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    timezone_history: &TimezoneHistory,
    from: NaiveDate,
    until: NaiveDate,
) -> StoreResult<i64> {
    use billing_core::charge::{ChargeKind, Denomination};
    let mut loaded = crate::services::evaluate::load::load_facts(
        conn,
        tenant_id,
        subscription_id,
        timezone_history.day_of(common_clock::now()),
        None,
    )
    .await?;
    loaded.facts.ending = None;
    loaded.facts.ending_keeps_advance = false;
    let evaluation = billing_core::evaluate::evaluate(
        &loaded.facts,
        timezone_history.start_of(until),
        None,
        &crate::services::evaluate::pricer::StorePricer,
    )
    .map_err(crate::services::invoice_lines::fees::pricing_error)?;
    Ok(evaluation
        .charges
        .iter()
        .filter(|charge| {
            charge.key.kind == ChargeKind::Fee
                && charge.key.denomination == Denomination::Money
                && charge.key.from >= from
                && charge.key.from < until
        })
        .map(|charge| charge.amount)
        .sum())
}

/// The fee row of the subscription's termination: one per subscription, replaced by each
/// cancellation.
pub(crate) fn termination_fee_row_id(
    subscription_id: SubscriptionId,
) -> SubscriptionPriceComponentId {
    SubscriptionPriceComponentId::from(uuid::Uuid::new_v5(
        &subscription_id.as_uuid(),
        b"termination_fee",
    ))
}

/// The one-time rows a cancellation wrote on its day: its fee, the milestones it billed.
pub(crate) async fn rows_of_ending_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<uuid::Uuid>> {
    let mut rows: Vec<uuid::Uuid> =
        db(SubscriptionMilestoneRow::list(conn, tenant_id, subscription_id).await)?
            .into_iter()
            .filter(|milestone| milestone.on_ending)
            .filter_map(|milestone| milestone.component_id.map(|id| id.as_uuid()))
            .collect();
    rows.push(termination_fee_row_id(subscription_id).as_uuid());
    Ok(rows)
}

/// The milestone's fee row once billed, the same for every write of it.
pub(crate) fn milestone_row_id(milestone_id: uuid::Uuid) -> SubscriptionPriceComponentId {
    SubscriptionPriceComponentId::from(uuid::Uuid::new_v5(&milestone_id, b"milestone"))
}

/// A one-time fee row of `amount_subunit` in the subscription's currency from `on`.
pub(crate) fn one_time_row(
    subscription_id: SubscriptionId,
    id: SubscriptionPriceComponentId,
    name: &str,
    amount_subunit: i64,
    currency: &str,
    on: NaiveDate,
) -> StoreResult<diesel_models::subscription_components::SubscriptionComponentRowNew> {
    use meteroid_domain::subscription_components::{
        SubscriptionComponentNew, SubscriptionComponentNewInternal, SubscriptionFee,
    };
    let precision = meteroid_domain::subscription_phases::precision_of(currency);
    let rate = Decimal::new(amount_subunit, precision);
    let mut row: diesel_models::subscription_components::SubscriptionComponentRowNew =
        SubscriptionComponentNew {
            subscription_id,
            internal: SubscriptionComponentNewInternal {
                price_component_id: None,
                product_id: None,
                name: name.to_string(),
                period: meteroid_domain::SubscriptionFeeBillingPeriod::OneTime,
                fee: SubscriptionFee::OneTime {
                    rate,
                    quantity: 1,
                    model: None,
                },
                is_override: false,
                price_id: None,
                effective_from: on,
            },
        }
        .try_into()?;
    row.id = id;
    row.added_by_amendment = true;
    Ok(row)
}

/// What the subscription's last cancellation wrote for its term taken back: its fee row, and the
/// milestones its ending billed or waived, pending again. Before a cancellation replaces it, and
/// when it is withdrawn.
pub(crate) async fn release_ending_tx(
    conn: &mut PgConn,
    subscription_id: SubscriptionId,
) -> StoreResult<()> {
    let mut rows = db(SubscriptionMilestoneRow::release_ending(conn, subscription_id).await)?;
    rows.push(termination_fee_row_id(subscription_id));
    db(SubscriptionComponentRow::delete_by_ids(conn, &rows).await)
}

/// Writes what an early ending on `on` owes: its fee row on that day, and each pending milestone
/// billed on it (one dated before it is left to its day), or waived.
pub(in crate::services) async fn write_early_ending_tx(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    on: NaiveDate,
    ending: &EarlyEnding,
) -> StoreResult<()> {
    let sub = &details.subscription;
    if let Some(fee) = ending.fee_subunit {
        let row = one_time_row(
            sub.id,
            termination_fee_row_id(sub.id),
            TERMINATION_FEE_NAME,
            fee,
            &sub.currency,
            on,
        )?;
        db(row.insert(conn).await)?;
    }
    let now = common_clock::now().naive_utc();
    for milestone in db(SubscriptionMilestoneRow::list(conn, sub.tenant_id, sub.id).await)? {
        if !pending_on(&milestone, on) {
            continue;
        }
        if ending.bills_milestones {
            let id = milestone_row_id(milestone.id);
            let row = one_time_row(
                sub.id,
                id,
                &milestone.label,
                milestone.amount_subunit,
                &sub.currency,
                on,
            )?;
            db(row.insert(conn).await)?;
            db(SubscriptionMilestoneRow::mark_billed(conn, milestone.id, id, true, now).await)?;
        } else {
            let reason = ending.override_reason.as_deref().unwrap_or("Ended early");
            db(SubscriptionMilestoneRow::waive(conn, milestone.id, reason, now).await)?;
            db(SubscriptionMilestoneRow::mark_ending_waived(conn, milestone.id).await)?;
        }
    }
    Ok(())
}
