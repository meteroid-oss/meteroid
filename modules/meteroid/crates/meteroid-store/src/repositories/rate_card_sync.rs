//! Rate cards kept in sync with a price source (`domain::rate_card_sync`). The module owning the
//! source reads it and applies it here; core keeps the settings and pins what users set by hand.
use chrono::NaiveDate;
use common_domain::ids::{BaseId, RateCardId, TenantId};
use diesel_models::rate_cards::{RateCardRow, RateCardSyncApprovalRow, RateCardSyncRow};
use error_stack::Report;
use scoped_futures::ScopedFutureExt;

use meteroid_domain::StoreResult;
use meteroid_domain::entity_activity::{Activity, ActivityType, Actor, AuditInput, EntityType};
use std::collections::BTreeMap;

use rust_decimal::Decimal;

use crate::repositories::RateCardsInterface;
use crate::repositories::credit_units::CreditUnitsInterface;
use crate::repositories::historical_rates::HistoricalRatesInterface;
use crate::store::Store;
use meteroid_domain::errors::StoreError;
use meteroid_domain::rate_card_sync::{
    CREDITS, RateCardSync, RateCardSyncApproval, RateCardSyncSettings, SourceChangesApproved,
    SourceRate, SyncCurrency,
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

    /// The sync with its conversions at today's market, as its next sync writes with them.
    async fn anchor_rate_card_sync(
        &self,
        card: &RateCard,
        sync: RateCardSync,
    ) -> StoreResult<RateCardSync>;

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

    async fn get_rate_card_sync_approval(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
    ) -> StoreResult<Option<RateCardSyncApproval>>;

    async fn list_rate_card_sync_approvals(
        &self,
        tenant_id: TenantId,
    ) -> StoreResult<Vec<RateCardSyncApproval>>;

    /// Takes `source_rates` as approved unless the card has an approval: a card synced before
    /// approvals existed. The card's approval either way.
    async fn adopt_rate_card_sync_approval(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
        source_rates: serde_json::Value,
        source_version: &str,
    ) -> StoreResult<RateCardSyncApproval>;

    /// Replaces what the card was approved at, nothing left pending: a user starting to follow
    /// the source, or following more of it.
    async fn set_rate_card_sync_approval(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        id: RateCardId,
        source_rates: serde_json::Value,
        source_version: &str,
    ) -> StoreResult<RateCardSyncApproval>;

    /// Approves the source's pending changes, `changes` rates, recorded in the card's activity.
    async fn approve_rate_card_sync_changes(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        id: RateCardId,
        source_rates: serde_json::Value,
        source_version: &str,
        changes: u32,
    ) -> StoreResult<RateCardSyncApproval>;

    /// Whether the source differs from `approval`, last seen at `pending_version`; left alone
    /// once the card was approved again.
    async fn set_rate_card_sync_pending(
        &self,
        approval: &RateCardSyncApproval,
        pending_version: Option<&str>,
    ) -> StoreResult<()>;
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
            follows_rate_card_id: settings.follows,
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

    async fn anchor_rate_card_sync(
        &self,
        card: &RateCard,
        sync: RateCardSync,
    ) -> StoreResult<RateCardSync> {
        self.anchored(card, sync).await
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

    async fn get_rate_card_sync_approval(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
    ) -> StoreResult<Option<RateCardSyncApproval>> {
        let mut conn = self.get_conn().await?;
        Ok(RateCardSyncApprovalRow::find(&mut conn, tenant_id, id)
            .await?
            .map(Into::into))
    }

    async fn list_rate_card_sync_approvals(
        &self,
        tenant_id: TenantId,
    ) -> StoreResult<Vec<RateCardSyncApproval>> {
        let mut conn = self.get_conn().await?;
        Ok(
            RateCardSyncApprovalRow::list_by_tenant(&mut conn, tenant_id)
                .await?
                .into_iter()
                .map(Into::into)
                .collect(),
        )
    }

    async fn adopt_rate_card_sync_approval(
        &self,
        tenant_id: TenantId,
        id: RateCardId,
        source_rates: serde_json::Value,
        source_version: &str,
    ) -> StoreResult<RateCardSyncApproval> {
        let mut conn = self.get_conn().await?;
        approval_row(&Actor::System, tenant_id, id, source_rates, source_version)
            .insert_if_absent(&mut conn)
            .await?;
        RateCardSyncApprovalRow::find(&mut conn, tenant_id, id)
            .await?
            .map(Into::into)
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!(
                    "rate card sync approval {id}"
                )))
            })
    }

    async fn set_rate_card_sync_approval(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        id: RateCardId,
        source_rates: serde_json::Value,
        source_version: &str,
    ) -> StoreResult<RateCardSyncApproval> {
        let mut conn = self.get_conn().await?;
        Ok(
            approval_row(actor, tenant_id, id, source_rates, source_version)
                .upsert(&mut conn)
                .await?
                .into(),
        )
    }

    async fn approve_rate_card_sync_changes(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        id: RateCardId,
        source_rates: serde_json::Value,
        source_version: &str,
        changes: u32,
    ) -> StoreResult<RateCardSyncApproval> {
        self.transaction(|conn| {
            let actor = &actor;
            async move {
                let sync: RateCardSync = RateCardSyncRow::find_for_update(conn, tenant_id, id)
                    .await?
                    .ok_or_else(|| {
                        Report::new(StoreError::ValueNotFound(format!("rate card sync {id}")))
                    })?
                    .try_into()?;
                let approval: RateCardSyncApproval =
                    approval_row(actor, tenant_id, id, source_rates, source_version)
                        .upsert(conn)
                        .await?
                        .into();
                let metadata = serialized(
                    &SourceChangesApproved {
                        source: sync.source,
                        source_version: source_version.to_owned(),
                        changes,
                    },
                    "an approval of a source's changes",
                )?;
                let activity = Activity::new(
                    ActivityType::RateCardSourceChangesApproved,
                    EntityType::RateCard,
                    id.as_uuid(),
                )
                .with_metadata(metadata);
                self.internal
                    .record_audit_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                    .await?;
                Ok(approval)
            }
            .scope_boxed()
        })
        .await
    }

    async fn set_rate_card_sync_pending(
        &self,
        approval: &RateCardSyncApproval,
        pending_version: Option<&str>,
    ) -> StoreResult<()> {
        let pending_since =
            pending_version.map(|_| approval.pending_since.unwrap_or_else(common_clock::now));
        if pending_since == approval.pending_since
            && pending_version == approval.pending_version.as_deref()
        {
            return Ok(());
        }
        let mut conn = self.get_conn().await?;
        Ok(RateCardSyncApprovalRow::set_pending(
            &mut conn,
            approval.tenant_id,
            approval.rate_card_id,
            approval.approved_at,
            pending_since,
            pending_version,
        )
        .await?)
    }
}

fn approval_row(
    actor: &Actor,
    tenant_id: TenantId,
    id: RateCardId,
    source_rates: serde_json::Value,
    source_version: &str,
) -> RateCardSyncApprovalRow {
    RateCardSyncApprovalRow {
        rate_card_id: id,
        tenant_id,
        source_rates,
        source_version: source_version.to_owned(),
        approved_at: common_clock::now(),
        approved_by: match actor {
            Actor::User { id } => Some(*id),
            _ => None,
        },
        pending_since: None,
        pending_version: None,
    }
}

/// The source's currency: the catalogs Meteroid syncs with price in it.
const SOURCE_CURRENCY: &str = "USD";

fn no_rate(to: &str) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(format!(
        "No exchange rate from {SOURCE_CURRENCY} to {to} yet: give the card a fixed rate"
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
                            "The card's credit unit has no price to convert provider prices with"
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
