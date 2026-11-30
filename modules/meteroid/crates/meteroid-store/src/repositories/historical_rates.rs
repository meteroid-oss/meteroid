use crate::Store;
use crate::store::PgConn;
use cached::Cached;
use cached::proc_macro::cached;
use cached::proc_macro::once;
use chrono::NaiveDate;
use diesel_models::historical_rates_from_usd::{
    HistoricalRatesFromUsdRow, HistoricalRatesFromUsdRowNew,
};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::historical_rates::{
    HistoricalRate, HistoricalRatesFromUsd, HistoricalRatesFromUsdNew, convert_amount_with_rate,
};
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};

#[async_trait::async_trait]
pub trait HistoricalRatesInterface {
    async fn create_historical_rates_from_usd(
        &self,
        rates: Vec<HistoricalRatesFromUsdNew>,
    ) -> StoreResult<()>;

    async fn get_historical_rate_from_usd_by_date(
        &self,
        date: chrono::NaiveDate,
    ) -> StoreResult<Option<HistoricalRatesFromUsd>>;

    /// Resolve applicable historical rates for several dates in one call.
    /// Consults the per-date cache, then performs a single bounded DB lookup
    /// for the misses on one connection. Dates with no applicable rate are
    /// absent from the returned map.
    async fn find_historical_rates_by_dates(
        &self,
        dates: &[NaiveDate],
    ) -> StoreResult<HashMap<NaiveDate, HistoricalRatesFromUsd>>;

    async fn get_historical_rate(
        &self,
        from_currency: &str,
        to_currency: &str,
        date: chrono::NaiveDate,
    ) -> StoreResult<Option<HistoricalRate>>;

    async fn latest_rate(
        &self,
        from_currency: &str,
        to_currency: &str,
    ) -> StoreResult<Option<HistoricalRate>>;
}

#[async_trait::async_trait]
impl HistoricalRatesInterface for Store {
    async fn create_historical_rates_from_usd(
        &self,
        rates: Vec<HistoricalRatesFromUsdNew>,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;

        let batch = rates
            .into_iter()
            .map(std::convert::TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()?;

        HistoricalRatesFromUsdRowNew::insert_batch(&mut conn, batch)
            .await
            .map_err(Into::into)
    }

    async fn get_historical_rate_from_usd_by_date(
        &self,
        date: chrono::NaiveDate,
    ) -> StoreResult<Option<HistoricalRatesFromUsd>> {
        let mut conn = self.get_conn().await?;

        get_historical_rate_from_usd_by_date_cached(&mut conn, date).await
    }

    async fn find_historical_rates_by_dates(
        &self,
        dates: &[NaiveDate],
    ) -> StoreResult<HashMap<NaiveDate, HistoricalRatesFromUsd>> {
        if dates.is_empty() {
            return Ok(HashMap::new());
        }

        let unique: Vec<NaiveDate> = dates
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();

        let mut resolved: HashMap<NaiveDate, HistoricalRatesFromUsd> =
            HashMap::with_capacity(unique.len());
        let mut missing: Vec<NaiveDate> = Vec::new();

        {
            let mut cache = GET_HISTORICAL_RATE_FROM_USD_BY_DATE_CACHED.lock().await;
            for &d in &unique {
                match cache.cache_get(&d) {
                    Some(Some(rate)) => {
                        resolved.insert(d, rate.clone());
                    }
                    Some(None) => {}
                    None => missing.push(d),
                }
            }
        }

        if missing.is_empty() {
            return Ok(resolved);
        }

        let mut conn = self.get_conn().await?;
        let mut in_force: Vec<HistoricalRatesFromUsd> =
            HistoricalRatesFromUsdRow::list_in_force_on(&missing, &mut conn)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_, _>>()?;
        in_force.sort_by_key(|r| r.date);
        let mut fetched: Vec<(NaiveDate, Option<HistoricalRatesFromUsd>)> =
            Vec::with_capacity(missing.len());
        for d in &missing {
            let mapped = match in_force.partition_point(|r| r.date <= *d) {
                0 => None,
                n => Some(in_force[n - 1].clone()),
            };
            if let Some(ref m) = mapped {
                resolved.insert(*d, m.clone());
            }
            fetched.push((*d, mapped));
        }

        {
            let mut cache = GET_HISTORICAL_RATE_FROM_USD_BY_DATE_CACHED.lock().await;
            for (d, mapped) in fetched {
                cache.cache_set(d, mapped);
            }
        }

        Ok(resolved)
    }

    async fn get_historical_rate(
        &self,
        from_currency: &str,
        to_currency: &str,
        date: NaiveDate,
    ) -> StoreResult<Option<HistoricalRate>> {
        self.get_historical_rate_from_usd_by_date(date)
            .await
            .map(|rate| get_mapped_rates_for_currency(from_currency, to_currency, rate))
    }

    async fn latest_rate(
        &self,
        from_currency: &str,
        to_currency: &str,
    ) -> StoreResult<Option<HistoricalRate>> {
        let mut conn = self.get_conn().await?;

        get_latest_rate_from_usd_cached(&mut conn)
            .await
            .map(|rate| get_mapped_rates_for_currency(from_currency, to_currency, rate))
    }
}

#[cached(
    result = true,
    size = 10,
    time = 300, // 5min
    key = "NaiveDate",
    convert = r#"{ date }"#
)]
pub async fn get_historical_rate_from_usd_by_date_cached(
    conn: &mut PgConn,
    date: NaiveDate,
) -> StoreResult<Option<HistoricalRatesFromUsd>> {
    HistoricalRatesFromUsdRow::get_by_date(date, conn)
        .await
        .map_err(Into::into)
        .and_then(|row| row.map(TryInto::try_into).transpose())
}

#[once(
    result = true,
    time = 300, // 5min
)]
async fn get_latest_rate_from_usd_cached(
    conn: &mut PgConn,
) -> StoreResult<Option<HistoricalRatesFromUsd>> {
    HistoricalRatesFromUsdRow::latest(conn)
        .await
        .map_err(Into::into)
        .and_then(|row| row.map(TryInto::try_into).transpose())
}

fn get_mapped_rates_for_currency(
    from_currency: &str,
    to_currency: &str,
    rate: Option<HistoricalRatesFromUsd>,
) -> Option<HistoricalRate> {
    rate.and_then(|rate| {
        rate.rates.get(from_currency).and_then(|from_rate| {
            rate.rates.get(to_currency).map(|to_rate| HistoricalRate {
                id: rate.id,
                date: rate.date,
                updated_at: rate.updated_at,
                from_currency: from_currency.to_string(),
                to_currency: to_currency.to_string(),
                rate: to_rate / from_rate,
            })
        })
    })
}

/// Transaction-compatible version of get_historical_rate.
/// Use this when you need to get a historical rate within an existing transaction.
pub async fn get_historical_rate_tx(
    conn: &mut PgConn,
    from_currency: &str,
    to_currency: &str,
    date: NaiveDate,
) -> StoreResult<Option<HistoricalRate>> {
    let rate = get_historical_rate_from_usd_by_date_cached(conn, date).await?;
    Ok(get_mapped_rates_for_currency(
        from_currency,
        to_currency,
        rate,
    ))
}

/// Transaction-compatible version of latest_rate.
/// Use this when you need to get the latest exchange rate within an existing transaction.
pub async fn latest_rate_tx(
    conn: &mut PgConn,
    from_currency: &str,
    to_currency: &str,
) -> StoreResult<Option<HistoricalRate>> {
    let rate = get_latest_rate_from_usd_cached(conn).await?;
    Ok(get_mapped_rates_for_currency(
        from_currency,
        to_currency,
        rate,
    ))
}

/// Clears all cached historical rates.
///
/// # Warning
/// This function is intended for **testing purposes only**. Calling this in production
/// will cause a temporary performance degradation as the cache needs to be repopulated.
///
/// This should be called in tests before each test that uses a fresh database,
/// to avoid FK constraint violations from cached UUIDs that don't exist in the new database.
#[doc(hidden)]
pub async fn clear_historical_rates_cache() {
    // Clear the #[cached] cache (TimedSizedCache wrapped in async Mutex)
    GET_HISTORICAL_RATE_FROM_USD_BY_DATE_CACHED
        .lock()
        .await
        .cache_clear();

    // Clear the #[once] cache (RwLock wrapped in Lazy)
    // The #[once] macro stores Option<(Instant, T)>, setting to None clears it
    *GET_LATEST_RATE_FROM_USD_CACHED.write().await = None;
}

/// Converts an amount from one currency to another using the latest exchange rate.
/// If the currencies are the same, returns the original amount unchanged.
pub async fn convert_currency(
    conn: &mut PgConn,
    amount_cents: i64,
    from_currency: &str,
    to_currency: &str,
) -> StoreResult<i64> {
    if from_currency == to_currency {
        return Ok(amount_cents);
    }

    let rate = latest_rate_tx(conn, from_currency, to_currency)
        .await?
        .ok_or_else(|| {
            Report::new(StoreError::InvalidArgument(format!(
                "No exchange rate available from {} to {}",
                from_currency, to_currency
            )))
        })?;

    let rate_decimal = Decimal::try_from(rate.rate).map_err(|_| {
        Report::new(StoreError::InvalidArgument(format!(
            "Invalid exchange rate value: {}",
            rate.rate
        )))
    })?;

    convert_amount_with_rate(amount_cents, rate_decimal, from_currency, to_currency)
}
