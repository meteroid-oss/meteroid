//! Rate cards kept in sync with a price source (`domain::rate_card_sync`). The module owning the
//! source reads it and applies it here; core keeps the settings and pins what users set by hand.
use chrono::NaiveDate;
use common_domain::ids::{RateCardId, TenantId};
use diesel_models::rate_cards::{RateCardRow, RateCardSyncRow};
use error_stack::Report;

use meteroid_domain::StoreResult;
use meteroid_domain::entity_activity::Actor;
use std::collections::BTreeMap;

use rust_decimal::Decimal;

use crate::repositories::RateCardsInterface;
use crate::repositories::credit_units::CreditUnitsInterface;
use crate::repositories::historical_rates::HistoricalRatesInterface;
use crate::store::Store;
use meteroid_domain::errors::StoreError;
use meteroid_domain::rate_card_sync::{
    CREDITS, RateCardSync, RateCardSyncSettings, SourceRate, SyncCurrency,
};
use meteroid_domain::rate_cards::{
    RateCard, RateCardDenomination, RateCardEntry, RateCardRatesSet, RateCardUpsert,
};

fn serialized<T: serde::Serialize>(value: &T, what: &str) -> Result<serde_json::Value, StoreError> {
    serde_json::to_value(value)
        .map_err(|e| StoreError::SerdeError(format!("Failed to write {what}"), e))
}

#[async_trait::async_trait]
pub trait RateCardSyncInterface {
    async fn get_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
    ) -> StoreResult<Option<RateCardSync>>;

    async fn list_rate_card_syncs(&self, tenant_id: TenantId) -> StoreResult<Vec<RateCardSync>>;

    /// Every tenant's unpaused syncs of `source` on live cards, for the source's sync job.
    async fn list_live_rate_card_syncs(&self, source: &str) -> StoreResult<Vec<RateCardSync>>;

    /// Starts or changes the card's sync; its rates change at the next sync.
    async fn set_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
        settings: RateCardSyncSettings,
    ) -> StoreResult<RateCardSync>;

    /// Stops the sync: the card keeps its rates. False when it was not synced.
    async fn remove_rate_card_sync(&self, tenant_id: TenantId, id: RateCardId)
    -> StoreResult<bool>;

    /// The card, its entries and the batches of rates `source` would write on `today`.
    async fn plan_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
        source: &[SourceRate],
        today: NaiveDate,
        first_from: NaiveDate,
    ) -> StoreResult<(RateCard, Vec<RateCardEntry>, Vec<RateCardRatesSet>)>;

    /// Writes what `source` changes (as the system, so nothing is pinned) and records the
    /// version synced. A first rate starting before today that another key's past usage refuses
    /// starts today instead.
    async fn apply_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
        source: &[SourceRate],
        source_version: &str,
        today: NaiveDate,
        first_from: NaiveDate,
    ) -> StoreResult<RateCardUpsert>;
}

#[async_trait::async_trait]
impl RateCardSyncInterface for Store {
    async fn get_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
    ) -> StoreResult<Option<RateCardSync>> {
        let mut conn = self.get_conn().await?;
        RateCardSyncRow::find(&mut conn, tenant_id, id)
            .await?
            .map(|row| row.try_into().map_err(Report::new))
            .transpose()
    }

    async fn list_rate_card_syncs(&self, tenant_id: TenantId) -> StoreResult<Vec<RateCardSync>> {
        let mut conn = self.get_conn().await?;
        RateCardSyncRow::list_by_tenant(&mut conn, tenant_id)
            .await?
            .into_iter()
            .map(|row| row.try_into().map_err(Report::new))
            .collect()
    }

    async fn list_live_rate_card_syncs(&self, source: &str) -> StoreResult<Vec<RateCardSync>> {
        let mut conn = self.get_conn().await?;
        RateCardSyncRow::list_live_of_source(&mut conn, source)
            .await?
            .into_iter()
            .map(|row| row.try_into().map_err(Report::new))
            .collect()
    }

    async fn set_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
        settings: RateCardSyncSettings,
    ) -> StoreResult<RateCardSync> {
        let mut conn = self.get_conn().await?;
        let card: RateCard = RateCardRow::find(&mut conn, tenant_id, id)
            .await?
            .ok_or_else(|| Report::new(StoreError::ValueNotFound(format!("rate card {id}"))))?
            .try_into()?;
        let settings = settings.checked(&card)?;
        let now = common_clock::now();
        let row = RateCardSyncRow {
            rate_card_id: id,
            tenant_id,
            source: settings.source,
            markup: settings.markup,
            currencies: serialized(&settings.currencies, "a sync's currencies")?,
            scope: settings.scope.into_iter().map(Some).collect(),
            overrides: serialized(&settings.overrides, "a sync's overrides")?,
            paused: settings.paused,
            synced_at: None,
            source_version: None,
            created_at: now,
            updated_at: now,
        };
        Ok(row.upsert(&mut conn).await?.try_into()?)
    }

    async fn remove_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
    ) -> StoreResult<bool> {
        let mut conn = self.get_conn().await?;
        Ok(RateCardSyncRow::delete(&mut conn, tenant_id, id).await?)
    }

    async fn plan_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
        source: &[SourceRate],
        today: NaiveDate,
        first_from: NaiveDate,
    ) -> StoreResult<(RateCard, Vec<RateCardEntry>, Vec<RateCardRatesSet>)> {
        let sync = self
            .get_rate_card_sync(tenant_id, id)
            .await?
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!("rate card sync {id}")))
            })?;
        let (card, entries) = self.get_rate_card(tenant_id, id).await?;
        let sync = self.anchored(&card, sync).await?;
        let planned = sync.plan(&card, &entries, source, today, first_from);
        Ok((card, entries, planned))
    }

    async fn apply_rate_card_sync(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
        source: &[SourceRate],
        source_version: &str,
        today: NaiveDate,
        first_from: NaiveDate,
    ) -> StoreResult<RateCardUpsert> {
        let sync = self
            .get_rate_card_sync(tenant_id, id)
            .await?
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!("rate card sync {id}")))
            })?;
        let (card, entries) = self.get_rate_card(tenant_id, id).await?;
        let anchored = self.anchored(&card, sync.clone()).await?;
        let planned = anchored.plan(&card, &entries, source, today, first_from);
        let mut upsert = RateCardUpsert::default();
        for batch in planned {
            let done = match self
                .set_rate_card_rates(Actor::System, tenant_id, id, batch.clone(), today)
                .await
            {
                Err(e)
                    if batch.effective_from < Some(today)
                        && matches!(e.current_context(), StoreError::InvalidArgument(_)) =>
                {
                    let from_today = RateCardRatesSet {
                        effective_from: Some(today),
                        ..batch
                    };
                    self.set_rate_card_rates(Actor::System, tenant_id, id, from_today, today)
                        .await?
                }
                done => done?,
            };
            upsert.inserted += done.inserted;
            upsert.removed += done.removed;
            upsert.unchanged += done.unchanged;
            upsert.replaced += done.replaced;
        }
        let mut conn = self.get_conn().await?;
        if anchored.currencies != sync.currencies {
            RateCardSyncRow::set_currencies(
                &mut conn,
                tenant_id,
                id,
                &serialized(&anchored.currencies, "a sync's currencies")?,
            )
            .await?;
        }
        RateCardSyncRow::mark_synced(
            &mut conn,
            tenant_id,
            id,
            source_version,
            common_clock::now(),
        )
        .await?;
        Ok(upsert)
    }
}

/// The source's currency: the catalogs Meteroid syncs with price in it.
const SOURCE_CURRENCY: &str = "USD";

fn no_rate(to: &str) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(format!(
        "no exchange rate from {SOURCE_CURRENCY} to {to} yet: give the card a fixed rate"
    )))
}

impl Store {
    async fn market_rate(&self, to: &str) -> StoreResult<Option<Decimal>> {
        if to == SOURCE_CURRENCY {
            return Ok(Some(Decimal::ONE));
        }
        Ok(self
            .latest_rate(SOURCE_CURRENCY, to)
            .await?
            .and_then(|rate| Decimal::from_f64_retain(rate.rate))
            .map(|rate| rate.round_dp(8))
            .filter(|rate| *rate > Decimal::ZERO))
    }

    /// The sync's conversions at today's market: each following the exchange rate re-anchored
    /// past [`FX_DRIFT`], a credit card's credits per source unit from its unit's price.
    async fn anchored(&self, card: &RateCard, mut sync: RateCardSync) -> StoreResult<RateCardSync> {
        match card.denomination {
            RateCardDenomination::Money => {
                for (code, conversion) in sync.currencies.iter_mut() {
                    if !conversion.follows_fx {
                        continue;
                    }
                    match self.market_rate(code).await? {
                        Some(market) => *conversion = conversion.anchored(market),
                        None if conversion.rate > Decimal::ZERO => {}
                        None => return Err(no_rate(code)),
                    }
                }
            }
            RateCardDenomination::CreditUnit(unit) => {
                let prices = self
                    .list_credit_unit_prices(card.tenant_id, vec![unit], false)
                    .await?;
                let price = prices
                    .iter()
                    .find(|price| price.currency == SOURCE_CURRENCY)
                    .or_else(|| prices.first())
                    .ok_or_else(|| {
                        Report::new(StoreError::InvalidArgument(
                            "the card's credit unit has no price: a synced credit card converts through it"
                                .to_owned(),
                        ))
                    })?;
                let previous = sync
                    .currencies
                    .get(CREDITS)
                    .copied()
                    .unwrap_or(SyncCurrency::fx());
                let conversion = if price.currency == SOURCE_CURRENCY {
                    SyncCurrency::fixed(Decimal::ONE / price.unit_price)
                } else {
                    let market = self
                        .market_rate(&price.currency)
                        .await?
                        .ok_or_else(|| no_rate(&price.currency))?;
                    SyncCurrency {
                        follows_fx: true,
                        ..previous
                    }
                    .anchored((market / price.unit_price).round_dp(8))
                };
                sync.currencies = BTreeMap::from([(CREDITS.to_owned(), conversion)]);
            }
        }
        Ok(sync)
    }
}

/// Pins the keys a user sets or removes on a synced card, in the write's transaction.
pub(crate) async fn pin_hand_set_keys(
    conn: &mut crate::store::PgConn,
    actor: &Actor,
    tenant_id: TenantId,
    id: RateCardId,
    keys: &[Vec<String>],
) -> StoreResult<()> {
    if *actor == Actor::System || keys.is_empty() {
        return Ok(());
    }
    let Some(row) = RateCardSyncRow::find_for_update(conn, tenant_id, id).await? else {
        return Ok(());
    };
    let sync: RateCardSync = row.try_into()?;
    if let Some(overrides) = sync.pinning(keys) {
        RateCardSyncRow::set_overrides(
            conn,
            tenant_id,
            id,
            &serialized(&overrides, "a sync's overrides")?,
        )
        .await?;
    }
    Ok(())
}
