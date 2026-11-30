//! The rows a subscription bills over time, each read with where it comes from: its sale, a
//! phase, an amendment, a plan change or a dated add-on or discount.
use std::collections::HashMap;

use chrono::NaiveDate;
use common_domain::ids::{BaseId, SubscriptionId, TenantId};
use diesel_models::PgConn;
use diesel_models::enums::SubscriptionChangeKindEnum;
use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
use diesel_models::subscription_changes::SubscriptionChangeRow;
use diesel_models::subscription_components::SubscriptionComponentRow;
use diesel_models::subscription_facts::SubscriptionPlanWindowRow;
use diesel_models::subscriptions::SubscriptionRow;

use crate::services::Services;
use crate::services::subscriptions::phases::{
    TIMELINE_SOURCES, is_phase_add_on_row, is_phase_row, list_phases_tx,
};
use meteroid_domain::StoreResult;
use meteroid_domain::charge_sources::{ChargeRevision, ChargeSource, ChargeSourceKind};
use meteroid_domain::subscription_phases::SubscriptionPhase;

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

/// What wrote a row, read from the changes that opened it, then from its dates: a row no change
/// recorded was written with the subscription, by a plan change on its window's first day, or by
/// an amendment applied at once.
struct Sources {
    subscription_id: SubscriptionId,
    phases: Vec<SubscriptionPhase>,
    opened: HashMap<uuid::Uuid, SubscriptionChangeRow>,
    sold_from: NaiveDate,
    plan_changes: Vec<NaiveDate>,
}

impl Sources {
    async fn load(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Self> {
        let phases = list_phases_tx(conn, tenant_id, subscription_id).await?;
        let mut opened = HashMap::new();
        for change in db(SubscriptionChangeRow::list_live(conn, &tenant_id, subscription_id).await)?
        {
            let Some(written) = change.written_facts.clone().and_then(|record| {
                serde_json::from_value::<crate::services::facts::pending::WrittenFacts>(record).ok()
            }) else {
                continue;
            };
            for id in written
                .opened_components
                .iter()
                .chain(written.opened_add_ons.iter())
            {
                opened.insert(*id, change.clone());
            }
        }
        let windows =
            db(SubscriptionPlanWindowRow::list_by_subscription(conn, subscription_id).await)?;
        let subscription =
            db(SubscriptionRow::get_subscription_by_id(conn, &tenant_id, subscription_id).await)?
                .subscription;
        let sold_from = windows.first().map_or(
            subscription
                .billing_start_date
                .unwrap_or(subscription.start_date),
            |window| window.from_date,
        );
        Ok(Sources {
            subscription_id,
            phases,
            opened,
            sold_from,
            plan_changes: windows.iter().skip(1).map(|w| w.from_date).collect(),
        })
    }

    fn phase_source(&self, phase: Option<&SubscriptionPhase>, since: NaiveDate) -> ChargeSource {
        ChargeSource {
            kind: ChargeSourceKind::Phase,
            since,
            phase_id: phase.map(|phase| phase.id),
            phase_label: phase.and_then(|phase| phase.label.clone()),
        }
    }

    fn of(&self, row_id: uuid::Uuid, since: NaiveDate, written_by_phase: bool) -> ChargeSource {
        let plain = |kind| ChargeSource {
            kind,
            since,
            phase_id: None,
            phase_label: None,
        };
        if let Some(change) = self.opened.get(&row_id) {
            if change.source == TIMELINE_SOURCES[1] {
                return plain(ChargeSourceKind::Dated);
            }
            if change.kind == SubscriptionChangeKindEnum::Phase
                || change.source == TIMELINE_SOURCES[0]
            {
                let phase = self
                    .phases
                    .iter()
                    .find(|phase| phase.change_id == change.id)
                    .or_else(|| self.phases.iter().find(|phase| phase.start_date == since));
                return self.phase_source(phase, since);
            }
            return plain(match change.kind {
                SubscriptionChangeKindEnum::PlanChange => ChargeSourceKind::PlanChange,
                _ => ChargeSourceKind::Amendment,
            });
        }
        if written_by_phase {
            let phase = self.phases.iter().find(|phase| phase.start_date == since);
            return self.phase_source(phase, since);
        }
        if since <= self.sold_from {
            plain(ChargeSourceKind::AsSold)
        } else if self.plan_changes.contains(&since) {
            plain(ChargeSourceKind::PlanChange)
        } else {
            plain(ChargeSourceKind::Amendment)
        }
    }

    fn component(&self, row: &SubscriptionComponentRow) -> ChargeSource {
        self.of(
            row.id.as_uuid(),
            row.effective_from,
            is_phase_row(self.subscription_id, row),
        )
    }

    fn add_on(&self, row: &SubscriptionAddOnRow) -> ChargeSource {
        self.of(
            row.id.as_uuid(),
            row.effective_from,
            is_phase_add_on_row(self.subscription_id, row),
        )
    }
}

/// Every row of the subscription's charges and add-ons, earliest first, each with its fee and
/// where it comes from. A row whose fee cannot be read is left out, and logged.
pub(crate) async fn charge_history_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<Vec<ChargeRevision>> {
    let sources = Sources::load(conn, tenant_id, subscription_id).await?;
    let components = db(SubscriptionComponentRow::list_fact_rows(conn, subscription_id).await)?;
    let add_ons = db(SubscriptionAddOnRow::list_fact_rows(conn, subscription_id).await)?;
    // Each row read on its first day, as billing reads it: a price versioned since bills as then.
    let mut days: Vec<NaiveDate> = components
        .iter()
        .map(|row| row.effective_from)
        .chain(add_ons.iter().map(|row| row.effective_from))
        .collect();
    days.sort();
    days.dedup();
    let mut out: Vec<ChargeRevision> = Vec::new();
    for day in days {
        let day_components: Vec<SubscriptionComponentRow> = components
            .iter()
            .filter(|row| row.effective_from == day)
            .cloned()
            .collect();
        let day_add_ons: Vec<SubscriptionAddOnRow> = add_ons
            .iter()
            .filter(|row| row.effective_from == day)
            .cloned()
            .collect();
        let (resolved_components, resolved_add_ons) =
            crate::repositories::subscriptions::each_row_on(
                conn,
                tenant_id,
                day_components.clone(),
                day_add_ons.clone(),
                day,
            )
            .await?;
        for (row, resolved) in day_components.iter().zip(resolved_components) {
            let component = match resolved {
                Ok(component) => component,
                Err(error) => {
                    log::warn!(
                        "{} of {subscription_id} has no fee to read: {error:?}",
                        row.id
                    );
                    continue;
                }
            };
            out.push(ChargeRevision {
                row_id: row.id.as_uuid(),
                lineage_id: row.lineage_id.unwrap_or(row.id).as_uuid(),
                add_on_id: None,
                name: row.name.clone(),
                from: row.effective_from,
                until: row.effective_to,
                period: component.period,
                fee: component.fee,
                quantity: 1,
                source: sources.component(row),
            });
        }
        for (row, resolved) in day_add_ons.iter().zip(resolved_add_ons) {
            let add_on = match resolved {
                Ok(add_on) => add_on,
                Err(error) => {
                    log::warn!(
                        "{} of {subscription_id} has no fee to read: {error:?}",
                        row.id
                    );
                    continue;
                }
            };
            out.push(ChargeRevision {
                row_id: row.id.as_uuid(),
                lineage_id: row.lineage_id.unwrap_or(row.id).as_uuid(),
                add_on_id: Some(row.add_on_id),
                name: row.name.clone(),
                from: row.effective_from,
                until: row.effective_to,
                period: add_on.period,
                fee: add_on.fee,
                quantity: row.quantity,
                source: sources.add_on(row),
            });
        }
    }
    out.retain(|revision| revision.until.is_none_or(|until| until > revision.from));
    out.sort_by_key(|revision| (revision.from, revision.name.clone()));
    Ok(out)
}

impl Services {
    pub(in crate::services) async fn charge_history(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Vec<ChargeRevision>> {
        let mut conn = self.store.get_conn().await?;
        charge_history_tx(&mut conn, tenant_id, subscription_id).await
    }
}

impl crate::services::ServicesEdge {
    /// Every row of the subscription's charges and add-ons with where it comes from.
    pub async fn charge_history(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Vec<ChargeRevision>> {
        self.services
            .charge_history(tenant_id, subscription_id)
            .await
    }
}
