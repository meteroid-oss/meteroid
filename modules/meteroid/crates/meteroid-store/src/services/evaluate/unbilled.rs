//! Usage delivered but not invoiced at an instant (ADR-0014 §4): each usage period open across it,
//! priced by the path its period invoice is drafted on, metering read only up to the instant.

use common_domain::timezone_history::TimezoneHistory;
use std::collections::HashSet;
use std::sync::Arc;

use billing_core::evaluate::DocumentSlot;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use common_domain::ids::{
    BillableMetricId, CustomerId, InvoicingEntityId, ProductId, SubscriptionId, TenantId,
};
use common_domain::timezone::Timezone;
use diesel::{BoolExpressionMethods, ExpressionMethods, QueryDsl};
use diesel_models::errors::IntoDbResult;
use diesel_models::invoices::InvoiceRow;
use diesel_models::run::RunQueryDsl;
use error_stack::Report;
use rust_decimal::Decimal;

use super::load::load_facts;
use super::usage::plan_usage;
use crate::services::clients::usage::{
    EventSearchOptions, EventSearchResult, IngestEventsRequest, IngestEventsResult, UsageClient,
    UsageData, WindowedUsageData,
};
use crate::services::invoice_lines::component::is_usage_based_line;
use crate::services::invoice_lines::credit_units::CreditUnitCover;
use crate::services::invoices::upcoming::upcoming_invoice_details_on;
use crate::services::{Services, ServicesEdge};
use crate::store::PgConn;
use meteroid_domain::StoreResult;
use meteroid_domain::enums::InvoiceType;
use meteroid_domain::errors::StoreError;
use meteroid_domain::invoice_lines::SubLineItem;
use meteroid_domain::{Invoice, UsagePeriod};

/// A usage line of a period open at the instant, as its invoice would bill the usage so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnbilledUsage {
    pub customer_id: CustomerId,
    pub subscription_id: SubscriptionId,
    pub product_id: Option<ProductId>,
    pub metric_id: Option<BillableMetricId>,
    pub currency: String,
    /// The days the line bills, as its invoice dates them, and that invoice's date.
    pub period: (NaiveDate, NaiveDate),
    pub invoice_date: NaiveDate,
    /// Minor units, net of tax (and of the discounts and promotional credit the line carries).
    pub amount: i64,
    /// What the line's sub-lines bill before discounts, as its invoice itemizes them.
    pub sub_lines: Vec<SubLineItem>,
}

/// Whose usage periods open across an instant are priced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnbilledScope {
    Entity(InvoicingEntityId),
    Customers(Vec<CustomerId>),
}

/// `period` cut at `until`; None when nothing of it is left.
fn capped(period: UsagePeriod, until: NaiveDateTime) -> Option<UsagePeriod> {
    let end = period.end.min(until);
    (end > period.start).then_some(UsagePeriod {
        start: period.start,
        end,
    })
}

/// Metering as it stood at `until`: every read ends there at the latest.
struct UsageUntil {
    inner: Arc<dyn UsageClient>,
    until: NaiveDateTime,
}

impl UsageUntil {
    fn empty(period: UsagePeriod) -> UsageData {
        UsageData {
            data: Vec::new(),
            period,
        }
    }
}

#[async_trait::async_trait]
impl UsageClient for UsageUntil {
    async fn fetch_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &meteroid_domain::BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        match capped(period.clone(), self.until) {
            Some(period) => {
                self.inner
                    .fetch_usage(tenant_id, customer_id, metric, period)
                    .await
            }
            None => Ok(Self::empty(period)),
        }
    }

    async fn fetch_usage_grouped_by(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &meteroid_domain::BillableMetric,
        group_by: &str,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        match capped(period.clone(), self.until) {
            Some(period) => {
                self.inner
                    .fetch_usage_grouped_by(tenant_id, customer_id, metric, group_by, period)
                    .await
            }
            None => Ok(Self::empty(period)),
        }
    }

    async fn fetch_total_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &meteroid_domain::BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<Decimal> {
        match capped(period, self.until) {
            Some(period) => {
                self.inner
                    .fetch_total_usage(tenant_id, customer_id, metric, period)
                    .await
            }
            None => Ok(Decimal::ZERO),
        }
    }

    async fn fetch_windowed_usage(
        &self,
        tenant_id: &TenantId,
        customer_id: &CustomerId,
        metric: &meteroid_domain::BillableMetric,
        period: UsagePeriod,
        timezone_history: &TimezoneHistory,
    ) -> StoreResult<WindowedUsageData> {
        match capped(period.clone(), self.until) {
            Some(period) => {
                self.inner
                    .fetch_windowed_usage(tenant_id, customer_id, metric, period, timezone_history)
                    .await
            }
            None => Ok(WindowedUsageData {
                data: Vec::new(),
                period,
            }),
        }
    }

    async fn fetch_usage_summary(
        &self,
        tenant_id: &TenantId,
        customer_id: Option<&CustomerId>,
        metric: &meteroid_domain::BillableMetric,
        period: UsagePeriod,
    ) -> StoreResult<UsageData> {
        match capped(period.clone(), self.until) {
            Some(period) => {
                self.inner
                    .fetch_usage_summary(tenant_id, customer_id, metric, period)
                    .await
            }
            None => Ok(Self::empty(period)),
        }
    }

    async fn search_events(
        &self,
        tenant_id: &TenantId,
        mut options: EventSearchOptions,
    ) -> StoreResult<EventSearchResult> {
        let until = self.until.and_utc().timestamp();
        let to = options
            .to
            .as_ref()
            .map_or(until, |to| to.seconds.min(until));
        options.to = Some(prost_types::Timestamp {
            seconds: to,
            nanos: 0,
        });
        self.inner.search_events(tenant_id, options).await
    }

    async fn ingest_events(
        &self,
        _tenant_id: &TenantId,
        _request: IngestEventsRequest,
    ) -> StoreResult<IngestEventsResult> {
        Err(Report::new(StoreError::InvalidArgument(
            "metering read as of an instant takes no events".to_string(),
        )))
    }
}

/// A subscription that may hold a usage period open at an instant, with its customer's calendar.
struct OpenSubscription {
    id: SubscriptionId,
    timezone_history: TimezoneHistory,
}

impl Services {
    /// The subscriptions in `scope` that may hold a usage period open at `at`: started and not
    /// ended on the day `at` falls on in their customer's calendar.
    async fn subscriptions_open_at(
        conn: &mut PgConn,
        tenant_id: TenantId,
        scope: &UnbilledScope,
        at: DateTime<Utc>,
    ) -> StoreResult<Vec<OpenSubscription>> {
        use diesel_models::schema::{customer, subscription};
        // No calendar's day is more than one day from UTC's: the query keeps those days, each
        // subscription is then held to its own.
        let utc_day = Timezone::UTC.day_of(at);
        let (earliest, latest) = (
            utc_day - chrono::Days::new(1),
            utc_day + chrono::Days::new(1),
        );
        let mut query = subscription::table
            .inner_join(customer::table)
            .filter(subscription::tenant_id.eq(tenant_id))
            .into_boxed();
        query = match scope {
            UnbilledScope::Entity(entity_id) => {
                query.filter(customer::invoicing_entity_id.eq(*entity_id))
            }
            UnbilledScope::Customers(customers) => {
                query.filter(subscription::customer_id.eq_any(customers.clone()))
            }
        };
        let rows = query
            .filter(subscription::start_date.le(latest))
            .filter(
                subscription::end_date
                    .is_null()
                    .or(subscription::end_date.gt(earliest)),
            )
            .filter(
                subscription::terminated_at
                    .is_null()
                    .or(subscription::terminated_at.gt(at.naive_utc())),
            )
            .order(subscription::id.asc())
            .select((
                subscription::id,
                subscription::start_date,
                subscription::end_date,
                customer::timezone,
                customer::timezone_history,
            ))
            .load::<(
                SubscriptionId,
                NaiveDate,
                Option<NaiveDate>,
                common_domain::timezone::Timezone,
                Option<serde_json::Value>,
            )>(conn)
            .await
            .into_db_result()
            .map_err(Into::<Report<StoreError>>::into)?;
        let mut open = Vec::new();
        for (id, start_date, end_date, latest, earlier) in rows {
            let timezone_history = diesel_models::customers::stored_history(latest, earlier)?;
            let day = timezone_history.day_of(at);
            if start_date <= day && end_date.is_none_or(|end| end > day) {
                open.push(OpenSubscription {
                    id,
                    timezone_history,
                });
            }
        }
        Ok(open)
    }

    async fn unbilled_usage(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        scope: &UnbilledScope,
        at: DateTime<Utc>,
    ) -> StoreResult<Vec<UnbilledUsage>> {
        let as_of = self.reading_usage(Arc::new(UsageUntil {
            inner: self.usage_client.clone(),
            until: at.naive_utc(),
        }));
        let mut unbilled = Vec::new();
        for open_subscription in Self::subscriptions_open_at(conn, tenant_id, scope, at).await? {
            let subscription_id = open_subscription.id;
            let timezone_history = open_subscription.timezone_history;
            let day = timezone_history.day_of(at);
            let loaded = load_facts(conn, tenant_id, subscription_id, day, None).await?;
            let mut open: Vec<(NaiveDate, HashSet<BillableMetricId>)> = Vec::new();
            for need in plan_usage(&loaded, at)? {
                let window = need.read.window;
                let DocumentSlot::Recurring { period_start } = need.document else {
                    continue;
                };
                if window.from >= at || window.until <= at {
                    continue;
                }
                match open.iter_mut().find(|(on, _)| *on == period_start) {
                    Some((_, metrics)) => {
                        metrics.insert(need.read.metric);
                    }
                    None => open.push((period_start, HashSet::from([need.read.metric]))),
                }
            }
            if open.is_empty() {
                continue;
            }
            let details = self
                .store
                .subscription_details_before(conn, tenant_id, subscription_id, at)
                .await?;
            for (invoice_date, metrics) in open {
                let invoice: Option<Invoice> = InvoiceRow::find_existing_recurring_invoice(
                    conn,
                    tenant_id,
                    subscription_id,
                    invoice_date,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .filter(|row| {
                    !matches!(
                        row.status,
                        diesel_models::enums::InvoiceStatusEnum::Void
                            | diesel_models::enums::InvoiceStatusEnum::Closed
                    )
                })
                .map(TryInto::try_into)
                .transpose()?;
                let billed = match &invoice {
                    None if details.subscription.current_period_end == Some(invoice_date) => {
                        upcoming_invoice_details_on(conn, &details).await?.0
                    }
                    _ => details.clone(),
                };
                let content = as_of
                    .compute_invoice_from_facts(
                        conn,
                        &invoice_date,
                        &billed,
                        None,
                        invoice.as_ref(),
                        InvoiceType::Recurring,
                        CreditUnitCover::Estimate {
                            invoice_id: invoice.as_ref().map(|invoice| invoice.id),
                        },
                        None,
                    )
                    .await?;
                unbilled.extend(
                    content
                        .invoice_lines
                        .into_iter()
                        .filter(|line| {
                            is_usage_based_line(line)
                                && line.credit_unit.is_none()
                                && line.metric_id.is_some_and(|m| metrics.contains(&m))
                                && timezone_history.start_of(line.start_date) < at
                                && line.end_date >= day
                                && line.taxable_amount != 0
                        })
                        .map(|line| UnbilledUsage {
                            customer_id: details.subscription.customer_id,
                            subscription_id,
                            product_id: line.product_id,
                            metric_id: line.metric_id,
                            currency: details.subscription.currency.clone(),
                            period: (line.start_date, line.end_date),
                            invoice_date,
                            amount: line.taxable_amount,
                            sub_lines: line.sub_lines,
                        }),
                );
            }
        }
        Ok(unbilled)
    }
}

impl ServicesEdge {
    /// The usage of each period of the entity's subscriptions open across `at` (started before,
    /// ending after), priced as its invoice would bill it had the period ended at `at`.
    pub async fn unbilled_usage_at(
        &self,
        tenant_id: TenantId,
        entity_id: InvoicingEntityId,
        at: DateTime<Utc>,
    ) -> StoreResult<Vec<UnbilledUsage>> {
        self.unbilled_usage_in(tenant_id, &UnbilledScope::Entity(entity_id), at)
            .await
    }

    /// The same for the subscriptions of `scope`.
    pub async fn unbilled_usage_in(
        &self,
        tenant_id: TenantId,
        scope: &UnbilledScope,
        at: DateTime<Utc>,
    ) -> StoreResult<Vec<UnbilledUsage>> {
        let mut conn = self.store.get_conn().await?;
        self.services
            .unbilled_usage(&mut conn, tenant_id, scope, at)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::timezone::UtcDay;

    fn at(day: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 11, day)
            .unwrap()
            .utc_and_hms_opt(0, 0, 0)
            .unwrap()
    }

    #[test]
    fn a_read_ends_at_the_instant_at_the_latest() {
        let period = UsagePeriod {
            start: at(15),
            end: at(30),
        };
        assert_eq!(
            capped(period.clone(), at(20)).map(|p| (p.start, p.end)),
            Some((at(15), at(20)))
        );
        assert_eq!(capped(period.clone(), at(30)).map(|p| p.end), Some(at(30)));
        assert!(capped(period, at(15)).is_none());
    }
}
