//! The volume agreement a quote's subscription joins when the quote converts (ADR-0021,
//! ADR-0022 §1): checked when it is saved and when the quote is sent, joined in the conversion's
//! transaction, whatever the gate.

use chrono::NaiveDate;
use common_domain::ids::{QuoteId, SubscriptionId, TenantId, VolumeAgreementId};
use common_domain::timezone_history::TimezoneHistory;
use diesel_models::PgConn;
use diesel_models::volume_agreements::{
    VolumeAgreementMetricRow, VolumeAgreementQuoteRow, VolumeAgreementRow,
};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::enums::SubscriptionActivationCondition;
use meteroid_domain::errors::StoreError;
use meteroid_domain::quotes::{DetailedQuote, QuoteVolumeAgreement};
use scoped_futures::ScopedFutureExt;

use crate::services::ServicesEdge;
use crate::services::quotes::build_subscription_from_quote;
use crate::services::volume_agreements::{
    join_tx, member_timezone_history, open_window, pooled_metrics,
};

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::<Report<StoreError>>::into)
}

fn invalid<T>(msg: String) -> StoreResult<T> {
    Err(Report::new(StoreError::InvalidArgument(msg)))
}

pub(crate) async fn quote_volume_agreement_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> StoreResult<Option<QuoteVolumeAgreement>> {
    let Some(agreement) = db(VolumeAgreementQuoteRow::find(conn, tenant_id, quote_id).await)?
    else {
        return Ok(None);
    };
    Ok(Some(QuoteVolumeAgreement {
        id: agreement.id,
        metrics: db(VolumeAgreementMetricRow::names_of(conn, agreement.id).await)?,
        name: agreement.name,
    }))
}

/// Refused when the agreement takes no new member on `day`, or bills in another currency.
fn check_open(agreement: &VolumeAgreementRow, currency: &str, day: NaiveDate) -> StoreResult<()> {
    let name = &agreement.name;
    if agreement.archived_at.is_some() || agreement.end_date.is_some_and(|end| end <= day) {
        return invalid(format!("The volume agreement {name} has ended"));
    }
    if agreement.currency != currency {
        return invalid(format!(
            "The volume agreement {name} bills in {}, the quote in {currency}",
            agreement.currency
        ));
    }
    Ok(())
}

/// Names, or clears, the agreement the subscription of a quote in `currency` starting on `start`
/// (when it is signed if unset) joins, refused when that agreement no longer takes it; the
/// caller locks the quote, a draft. The member check rolled back runs when it is sent.
pub(crate) async fn write_quote_agreement_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    currency: &str,
    start: Option<NaiveDate>,
    agreement_id: Option<VolumeAgreementId>,
) -> StoreResult<()> {
    let Some(agreement_id) = agreement_id else {
        return db(VolumeAgreementQuoteRow::delete(conn, tenant_id, quote_id).await);
    };
    let agreement = db(VolumeAgreementRow::find(conn, tenant_id, agreement_id).await)?;
    let quote = db(diesel_models::quotes::QuoteRow::find_by_id(conn, tenant_id, quote_id).await)?;
    let timezone_history = db(diesel_models::customers::CustomerRow::timezone_history_of(
        conn,
        tenant_id,
        quote.customer_id,
    )
    .await)?;
    check_takes_quote(&agreement, currency, start, &timezone_history)?;
    db(VolumeAgreementQuoteRow {
        quote_id,
        tenant_id,
        agreement_id,
    }
    .upsert(conn)
    .await)
}

/// Refused when the agreement no longer takes the subscription of a quote in `currency` starting
/// on `start` (when it is signed if unset): ended, archived, in another currency, or ending first.
/// Days are counted in the quote customer's `calendar`.
pub(crate) fn check_takes_quote(
    agreement: &VolumeAgreementRow,
    currency: &str,
    start: Option<NaiveDate>,
    timezone_history: &TimezoneHistory,
) -> StoreResult<()> {
    let today = timezone_history.day_of(common_clock::now());
    check_open(agreement, currency, today)?;
    let from = open_window(agreement, today.max(start.unwrap_or(today)))?.0;
    if agreement.end_date.is_some_and(|end| end <= from) {
        return invalid(format!(
            "The volume agreement {} ends before the quote's subscription starts",
            agreement.name
        ));
    }
    Ok(())
}

/// Adds the subscription a quote converted to as a member of the agreement the quote names,
/// from the agreement's period its subscription starts in, the open one at the earliest: as
/// [`ServicesEdge::check_quote_volume_agreement`] checked it.
pub(in crate::services) async fn join_quote_agreement_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    subscription_id: SubscriptionId,
    start_date: NaiveDate,
    trial_days: Option<i32>,
) -> StoreResult<()> {
    let Some(agreement) = db(VolumeAgreementQuoteRow::find(conn, tenant_id, quote_id).await)?
    else {
        return Ok(());
    };
    let timezone_history = member_timezone_history(conn, tenant_id, subscription_id).await?;
    let from = quote_join_from(&agreement, start_date, trial_days, &timezone_history)?;
    join_tx(conn, tenant_id, agreement.id, subscription_id, Some(from))
        .await
        .map(drop)
}

/// The agreement window a quote's subscription billing from `start` joins from: the one it starts
/// in, the open one at the earliest; in a trial, the first full window after it (ADR-0021 §1).
/// Days are counted in the customer's `calendar`.
fn quote_join_from(
    agreement: &VolumeAgreementRow,
    start: NaiveDate,
    trial_days: Option<i32>,
    timezone_history: &TimezoneHistory,
) -> StoreResult<NaiveDate> {
    let day = timezone_history.day_of(common_clock::now()).max(start);
    let trial_end = trial_days
        .filter(|days| *days > 0)
        .and_then(|days| start.checked_add_days(chrono::Days::new(days.unsigned_abs().into())))
        .filter(|end| *end > day);
    let from = match trial_end {
        Some(trial_end) => {
            let (window_start, window_end) = open_window(agreement, trial_end)?;
            if window_start == trial_end {
                window_start
            } else {
                window_end
            }
        }
        None => open_window(agreement, day)?.0,
    };
    if agreement.end_date.is_some_and(|end| end <= from) {
        return invalid(format!(
            "The volume agreement {} ends before the quote's subscription starts",
            agreement.name
        ));
    }
    Ok(from)
}

impl ServicesEdge {
    pub async fn get_quote_volume_agreement(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<Option<QuoteVolumeAgreement>> {
        let mut conn = self.store.get_conn().await?;
        quote_volume_agreement_tx(&mut conn, tenant_id, quote_id).await
    }

    /// Names, or clears, the agreement a draft quote's subscription joins: refused when the
    /// subscription it describes could not join it.
    pub async fn set_quote_volume_agreement(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        agreement_id: Option<VolumeAgreementId>,
    ) -> StoreResult<Option<QuoteVolumeAgreement>> {
        use crate::repositories::QuotesInterface;
        if let Some(agreement_id) = agreement_id {
            let quote = self
                .store
                .get_detailed_quote_by_id(tenant_id, quote_id)
                .await?;
            let mut conn = self.store.get_conn().await?;
            let agreement = db(VolumeAgreementRow::find(&mut conn, tenant_id, agreement_id).await)?;
            drop(conn);
            self.check_quote_joins(tenant_id, &quote, &agreement)
                .await?;
        }
        self.store
            .transaction(|conn| {
                async move {
                    crate::services::plan_phases::lock_draft_tx(
                        conn,
                        tenant_id,
                        quote_id,
                        "volume agreement is",
                    )
                    .await?;
                    match agreement_id {
                        Some(agreement_id) => db(VolumeAgreementQuoteRow {
                            quote_id,
                            tenant_id,
                            agreement_id,
                        }
                        .upsert(conn)
                        .await)?,
                        None => {
                            db(VolumeAgreementQuoteRow::delete(conn, tenant_id, quote_id).await)?
                        }
                    }
                    crate::repositories::quote_signing::refresh_quote_document_tx(
                        conn, tenant_id, quote_id,
                    )
                    .await?;
                    quote_volume_agreement_tx(conn, tenant_id, quote_id).await
                }
                .scope_boxed()
            })
            .await
    }

    /// Refused when the quote names an agreement its subscription could not join: checked
    /// before the quote is sent, so a signature never converts into a refused membership.
    pub async fn check_quote_volume_agreement(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<()> {
        use crate::repositories::QuotesInterface;
        let mut conn = self.store.get_conn().await?;
        let Some(agreement) =
            db(VolumeAgreementQuoteRow::find(&mut conn, tenant_id, quote_id).await)?
        else {
            return Ok(());
        };
        drop(conn);
        let quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await?;
        // A quote already sent is sent again as it was signed off.
        if quote.quote.status != meteroid_domain::enums::QuoteStatusEnum::Draft {
            return Ok(());
        }
        self.check_quote_joins(tenant_id, &quote, &agreement).await
    }

    /// The subscription the quote describes, written in a transaction rolled back, checked as a
    /// member of the agreement from the period it starts billing in, the open one at the latest.
    async fn check_quote_joins(
        &self,
        tenant_id: TenantId,
        quote: &DetailedQuote,
        agreement: &VolumeAgreementRow,
    ) -> StoreResult<()> {
        let timezone_history = &quote.customer.timezone_history;
        let today = timezone_history.day_of(common_clock::now());
        check_open(agreement, &quote.quote.currency, today)?;
        let mut params = build_subscription_from_quote(quote)?;
        let start = params
            .subscription
            .billing_start_date
            .unwrap_or(params.subscription.start_date);
        quote_join_from(agreement, start, None, timezone_history)?;
        // Checked as from its start, whatever activates it.
        params.subscription.activation_condition = SubscriptionActivationCondition::OnStart;
        let mut conn = self.store.get_conn().await?;
        let mut processed = self
            .processed_from_quote(&mut conn, &params, quote.phases.clone(), tenant_id)
            .await?;
        processed.dry_run();
        let metrics = pooled_metrics(&mut conn, agreement.id).await?;

        let mut checked = None;
        let rolled_back = self
            .store
            .transaction_with(&mut conn, |conn| {
                let checked = &mut checked;
                let processed = std::slice::from_ref(&processed);
                let metrics = &metrics;
                async move {
                    let (subscription_id, trial_days) = self
                        .services
                        .persist_subscriptions_skip_coupon_validation(
                            conn,
                            &Actor::System,
                            processed,
                            tenant_id,
                            &self.store.settings.public_url,
                        )
                        .await?
                        .first()
                        .map(|sub| (sub.id, sub.trial_duration))
                        .ok_or_else(|| Report::new(StoreError::InsertError))?;
                    *checked = Some(
                        match quote_join_from(agreement, start, trial_days, timezone_history) {
                            Ok(from) => {
                                crate::services::volume_agreements::check_member(
                                    conn,
                                    tenant_id,
                                    agreement,
                                    metrics,
                                    subscription_id,
                                    from,
                                    agreement.end_date,
                                )
                                .await
                            }
                            Err(refused) => Err(refused),
                        },
                    );
                    Err::<(), _>(Report::new(StoreError::FailedPrecondition(
                        "a quote's join check is rolled back".into(),
                    )))
                }
                .scope_boxed()
            })
            .await;
        match (checked, rolled_back) {
            (Some(Ok(())), _) => Ok(()),
            (Some(Err(refused)), _) => match refused.current_context() {
                StoreError::InvalidArgument(reason) => invalid(format!(
                    "The quote's subscription could not join the volume agreement {}: {reason}",
                    agreement.name
                )),
                _ => Err(refused),
            },
            (None, Err(error)) => Err(error),
            (None, Ok(())) => Err(Report::new(StoreError::FailedPrecondition(
                "a quote's join check was not rolled back".into(),
            ))),
        }
    }
}
