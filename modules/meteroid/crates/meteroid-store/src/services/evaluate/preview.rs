//! Previews of what is not written yet: the subscription's facts with the rows a change would
//! write laid over them, evaluated at the change's instant and billed through the same pipeline
//! as the change itself (evaluate, reconcile, assemble, settle). Nothing is written.

use common_domain::timezone_history::TimezoneHistory;
use std::collections::{BTreeMap, HashMap};

use crate::services::invoices::AdjustmentCoupons;
use billing_core::charge::ChargeKey;
use billing_core::evaluate::{Charge, DocumentSlot, evaluate};
use billing_core::pricer::UsageReads;
use chrono::{Datelike, NaiveDate};
use common_domain::actor::ActorType;
use common_domain::ids::{
    BaseId, BillableMetricId, InvoiceId, PlanVersionId, PriceComponentId, ScheduledEventId,
    SubscriptionId, TenantId,
};
use common_utils::decimals::ToSubunit;
use error_stack::Report;
use rust_decimal::Decimal;

use super::bill::{
    Order, OrderKey, as_written, evaluated_at, lineages_of, nominals, render, row_of,
};
use super::change::{Change, change_documents, credit_context_of};
use super::load::{LoadedFacts, Overlay, facts_of_details, load_facts_on_rows, load_facts_with};
use super::pricer::StorePricer;
use super::usage::read_usage;
use crate::repositories::SubscriptionInterface;
use crate::repositories::credit_notes::CreditLineItem;
use crate::repositories::subscriptions::SubscriptionSlotsInterface;
use crate::services::Services;
use crate::services::credit::forecast::CreditBooks;
use crate::services::facts::pending::{amendment_cadence_window_tx, resolve_change_tx};
use crate::services::invoice_lines::charges::{Lineages, disambiguate};
use crate::services::invoice_lines::credit_units::CreditUnitCover;
use crate::services::invoice_lines::fees::pricing_error;
use crate::services::invoice_lines::invoice_lines::{
    BilledSpan, PricedLines, apply_temporal_date_range_to_names, totals_of,
};
use crate::services::invoices::upcoming::upcoming_invoice_details_on;
use crate::services::subscriptions::amendment::PeriodCreditContext;
use crate::services::subscriptions::plan_change::PreparedPlanChange;
use crate::store::PgConn;
use meteroid_domain::StoreResult;
use meteroid_domain::constants::Currencies;
use meteroid_domain::enums::InvoiceType;
use meteroid_domain::errors::StoreError;
use meteroid_domain::invoice_lines::ComputedInvoiceContent;
use meteroid_domain::scheduled_events::{ScheduledEvent, ScheduledEventData};
use meteroid_domain::slot_transactions::SlotUpdatePreview;
use meteroid_domain::subscription_add_ons::CreateSubscriptionAddOn;
use meteroid_domain::{LineItem, SubscriptionAddOn, SubscriptionDetails, SubscriptionFee};

/// What a change not yet written issues on its date.
#[derive(Clone, Debug)]
pub(in crate::services) struct ChangeDocuments {
    /// The adjustment invoice, taxed, the credit it draws estimated, what the change's notes
    /// return to the balance among it.
    pub adjustment: Option<ComputedInvoiceContent>,
    /// What the notes take back of the finalized invoices, as one document.
    pub credit_note: Option<ComputedInvoiceContent>,
    /// What the adjustment bills, before tax.
    pub charged: i64,
    /// What reconcile takes back of issued lines, net.
    pub credited: i64,
    /// What the adjustment bills, as the invoices after the change read its lines.
    pub billed: Vec<billing_core::IssuedLine>,
}

impl ChangeDocuments {
    /// What paying for the change settles: its adjustment, nothing when it bills nothing.
    pub(in crate::services) fn quote(&self) -> ComputedInvoiceContent {
        self.adjustment
            .clone()
            .unwrap_or_else(ComputedInvoiceContent::empty)
    }
}

/// A change requested for `on`, as the event scheduling it would carry it: never stored.
pub(in crate::services) fn change_event(
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    timezone_history: &TimezoneHistory,
    on: NaiveDate,
    event_data: ScheduledEventData,
) -> ScheduledEvent {
    let now = common_clock::now().naive_utc();
    ScheduledEvent {
        id: ScheduledEventId::new(),
        subscription_id,
        tenant_id,
        event_type: event_data.to_event_type_enum(),
        scheduled_time: timezone_history.start_of(on).naive_utc(),
        event_data,
        created_at: now,
        updated_at: now,
        withdrawn_at: None,
        source: "preview".to_owned(),
        created_by_customer: false,
        actor_type: ActorType::System,
        actor_uuid: None,
        actor_alias: None,
    }
}

/// The subscription as a change leaves it from its date, its new rows priced on that date and a
/// plan change's coupons rescoped to its plan (B13), in memory.
pub(in crate::services) async fn details_after(
    conn: &mut PgConn,
    details: &SubscriptionDetails,
    overlay: &Overlay,
) -> StoreResult<SubscriptionDetails> {
    let rows = &overlay.rows;
    let mut after = details.clone();
    after
        .price_components
        .retain(|c| !rows.closes_components.contains(&c.id));
    after
        .add_ons
        .retain(|a| !rows.closes_add_ons.contains(&a.id));
    let (components, add_ons) = crate::repositories::subscriptions::resolve_rows_on(
        conn,
        details.subscription.tenant_id,
        rows.opens_components
            .iter()
            .map(super::load::component_row_of)
            .collect(),
        rows.opens_add_ons
            .iter()
            .map(super::load::add_on_row_of)
            .collect(),
        // The prices in force when the change applies: a successor may take over before it.
        rows.on,
    )
    .await?;
    after.price_components.extend(components);
    after.add_ons.extend(add_ons);
    if let Some(window) = &rows.plan_window {
        if overlay.rescopes_coupons {
            let rescoped = crate::services::subscriptions::utils::coupons_rescoped_to_plan(
                conn,
                details.subscription.id,
                window.plan_version_id,
                rows.on,
            )
            .await?;
            for rescope in rescoped {
                if let Some(applied) = after
                    .applied_coupons
                    .iter_mut()
                    .find(|a| a.applied_coupon.id == rescope.applied_coupon_id)
                {
                    applied.applied_coupon.off_plan = rescope.windows;
                }
            }
        }
        after.subscription.plan_version_id = window.plan_version_id;
        after.subscription.period = window.cadence;
        if let Some(day) = overlay.billing_day_anchor {
            after.subscription.billing_day_anchor = day as u16;
        }
    }
    Ok(after)
}

/// `after` billing from `on`, on its day, as a change starting billing writes its row.
pub(in crate::services) fn billing_from_change(after: &mut SubscriptionDetails, on: NaiveDate) {
    after.subscription.billing_start_date = Some(on);
    after.subscription.billing_day_anchor = on.day() as u16;
}

/// `after`, the subscription a change dated `on` leaves, put on the period that change stores:
/// the one its facts hold at `on`, read as the step writing the change derives it. A change of
/// cadence inside the period moves it onto the new cadence's period, whose end is the renewal.
pub(in crate::services) async fn on_period_after(
    conn: &mut PgConn,
    after: &mut SubscriptionDetails,
    overlay: &Overlay,
    on: NaiveDate,
) -> StoreResult<()> {
    let sub = &mut after.subscription;
    let loaded = load_facts_with(conn, sub.tenant_id, sub.id, on, None, Some(overlay)).await?;
    let state = evaluate(
        &loaded.facts,
        loaded.facts.timezone_history.start_of(on),
        None,
        &StorePricer,
    )
    .map_err(pricing_error)?
    .state;
    let Some((start, Some(end))) = state.current_period else {
        return Ok(());
    };
    sub.current_period_start = start;
    sub.current_period_end = Some(end);
    // Whole periods since billing started, as a stored subscription counts its cycle.
    sub.cycle_index = sub.billing_start_date.map(|billing_start| {
        meteroid_domain::utils::periods::calculate_elapsed_cycles(
            billing_start,
            start,
            &sub.period,
            u32::from(sub.billing_day_anchor),
        )
    });
    Ok(())
}

/// The keys of `charges`, in their order.
fn keys_in(charges: &[&Charge]) -> Vec<ChargeKey> {
    let mut keys: Vec<ChargeKey> = Vec::new();
    for charge in charges {
        if !keys.contains(&charge.key) {
            keys.push(charge.key.clone());
        }
    }
    keys
}

/// The lines of `charges` for the amounts `to_bill`, in the order a period invoice lists them.
fn rendered_lines(
    loaded: &LoadedFacts,
    details: &SubscriptionDetails,
    charges: &[&Charge],
    to_bill: &[(ChargeKey, i64)],
    precision: u8,
) -> StoreResult<Vec<LineItem>> {
    let sub = &details.subscription;
    let lineages = lineages_of(&loaded.facts);
    let order = Order::of(details, &loaded.facts);
    let mut rendered: Vec<(OrderKey, LineItem)> = Vec::new();
    for (key, amount) in to_bill {
        let of_key: Vec<&Charge> = charges
            .iter()
            .copied()
            .filter(|charge| charge.key == *key)
            .collect();
        let Some(first) = of_key.first().copied() else {
            continue;
        };
        let Some(row) = row_of(&loaded.facts, first) else {
            continue;
        };
        let line = render(
            &of_key,
            *amount,
            row,
            precision,
            sub.id,
            &HashMap::new(),
            &lineages,
        )?;
        rendered.push((order.key(row, first), line));
    }
    rendered.sort_by(|a, b| a.0.cmp(&b.0));
    let mut lines: Vec<LineItem> = rendered.into_iter().map(|(_, line)| line).collect();
    apply_temporal_date_range_to_names(&mut lines);
    disambiguate(&mut lines, &Lineages::of(details));
    Ok(lines)
}

impl Services {
    /// The rows `event` would write on its date, laid over the stored ones: resolved as a
    /// scheduled change is written, read and never written.
    pub(in crate::services) async fn overlay_of_change(
        &self,
        conn: &mut PgConn,
        event: &ScheduledEvent,
    ) -> StoreResult<Overlay> {
        let rows = match resolve_change_tx(conn, event).await? {
            Ok(rows) => rows,
            Err(why) => {
                return Err(Report::new(StoreError::InvalidArgument(format!(
                    "the change cannot be previewed: {why:?}"
                ))));
            }
        };
        let mut overlay = Overlay::of(rows);
        overlay.rescopes_coupons =
            matches!(event.event_data, ScheduledEventData::ApplyPlanChange { .. });
        if overlay.rows.plan_window.is_none()
            && matches!(event.event_data, ScheduledEventData::ApplyAmendment { .. })
        {
            overlay.rows.plan_window = amendment_cadence_window_tx(
                conn,
                event.tenant_id,
                event.subscription_id,
                overlay.rows.on,
                Some(&overlay.rows),
            )
            .await?;
        }
        Ok(overlay)
    }

    /// What `change` issues on its date, its rows laid over the facts: what the change itself
    /// computes (`change_documents`), its adjustment taxed and its notes as one document, with
    /// `also` credited on them (the old packs' fees). `details` are the subscription before it.
    pub(in crate::services) async fn preview_change_documents(
        &self,
        conn: &mut PgConn,
        details: &SubscriptionDetails,
        overlay: &Overlay,
        change: Change,
        also: Vec<(InvoiceId, CreditLineItem)>,
        coupons: AdjustmentCoupons<'_>,
    ) -> StoreResult<ChangeDocuments> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let sub = &details.subscription;
            let documents = change_documents(
                conn,
                sub.tenant_id,
                sub.id,
                &change,
                Some(overlay),
                Some(self.usage_client.as_ref()),
            )
            .await?;
            self.preview_documents(conn, details, change.on, documents, also, coupons)
                .await
        })
        .await
    }

    /// What `documents`, those of a change on `on` not written yet, issue: the adjustment taxed
    /// and its credit estimated, the notes as one document with `also` credited on them. A change
    /// and a seat purchase preview through it.
    pub(in crate::services) async fn preview_documents(
        &self,
        conn: &mut PgConn,
        details: &SubscriptionDetails,
        on: NaiveDate,
        documents: super::change::ChangeDocuments,
        also: Vec<(InvoiceId, CreditLineItem)>,
        coupons: AdjustmentCoupons<'_>,
    ) -> StoreResult<ChangeDocuments> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let sub = &details.subscription;
            let (tenant_id, subscription_id) = (sub.tenant_id, sub.id);
            let precision = Currencies::resolve_currency_precision(&sub.currency).unwrap_or(2);
            let credits: Vec<(InvoiceId, CreditLineItem)> =
                documents.credits.into_iter().chain(also).collect();
            let mut invoices: Vec<InvoiceId> = credits.iter().map(|(id, _)| *id).collect();
            invoices.sort_by_key(|id| id.as_uuid());
            invoices.dedup();
            let ctx = credit_context_of(conn, tenant_id, subscription_id, &invoices).await?;
            let items: Vec<CreditLineItem> = credits.into_iter().map(|(_, item)| item).collect();
            let (credit_note, to_balance) =
                credit_note_preview(conn, tenant_id, &ctx, &items, precision).await?;

            let mut adjustment = if documents.bills.is_empty() {
                None
            } else {
                Some(
                    self.change_adjustment_content(
                        conn,
                        sub,
                        &details.customer,
                        on,
                        &documents.bills,
                        coupons,
                    )
                    .await?
                    .computed,
                )
            };
            // The notes go first: what they return to the balance pays the adjustment.
            if let Some(adjustment) = adjustment.as_mut() {
                let drawn = to_balance.min(adjustment.amount_due).max(0);
                adjustment.applied_credits += drawn;
                adjustment.amount_due -= drawn;
            }
            Ok(ChangeDocuments {
                adjustment,
                credit_note,
                charged: documents.charged,
                credited: documents.credited,
                billed: documents.billed,
            })
        })
        .await
    }

    /// The renewal once a change is in force: `after` renewed at the end of its period, its rows
    /// laid over the facts.
    pub(in crate::services) async fn preview_next_invoice(
        &self,
        conn: &mut PgConn,
        after: &SubscriptionDetails,
        overlay: &Overlay,
        book: Option<&CreditBooks>,
    ) -> StoreResult<ComputedInvoiceContent> {
        let (renewal, invoice_date) = upcoming_invoice_details_on(conn, after).await?;
        self.compute_invoice_from_facts_with(
            conn,
            &invoice_date,
            &renewal,
            None,
            None,
            InvoiceType::Recurring,
            CreditUnitCover::Estimate { invoice_id: None },
            book,
            Some(overlay),
        )
        .await
    }

    /// The rows an immediate plan change prepared as `prepared` writes on `change_date`: those a
    /// scheduled one would, a component billed as before continuing its lineage, and a change
    /// starting billing starting the grid on its day, as created (R-084).
    pub(in crate::services) async fn plan_change_overlay(
        &self,
        conn: &mut PgConn,
        prepared: &PreparedPlanChange,
        new_plan_version_id: PlanVersionId,
        change_date: NaiveDate,
    ) -> StoreResult<Overlay> {
        let sub = &prepared.subscription_details.subscription;
        let event = change_event(
            sub.tenant_id,
            sub.id,
            &sub.timezone_history,
            change_date,
            ScheduledEventData::ApplyPlanChange {
                source_plan_version_id: Some(sub.plan_version_id),
                new_plan_version_id,
                new_plan_option_id: prepared.target_option.as_ref().map(|o| o.id),
                component_mappings: prepared.component_mappings().to_vec(),
                addon_close: Vec::new(),
                addon_insert: Vec::new(),
            },
        );
        let mut overlay = self.overlay_of_change(conn, &event).await?;
        for row in &mut overlay.rows.opens_components {
            if let Some(root) = row
                .price_component_id
                .and_then(|target: PriceComponentId| prepared.carried.get(&target))
            {
                row.lineage_id = Some(*root);
            }
        }
        let reset = prepared.cycle_reset_on(change_date);
        if prepared.starts_billing_on(change_date) {
            let first_period_start = reset.map(|reset| reset.first_period_start);
            if let Some(window) = overlay.rows.plan_window.as_mut() {
                window.cadence_origin = first_period_start.unwrap_or(window.from_date);
                window.cadence = crate::services::facts::cadence_of_change(
                    conn,
                    sub.id,
                    change_date,
                    window.cadence.into(),
                    true,
                    &overlay.rows.closes_add_ons,
                )
                .await?
                .into();
            }
            overlay.billing_day_anchor = Some(first_period_start.unwrap_or(change_date).day());
            if !prepared.is_trial() {
                overlay.settled_before = Some(change_date);
            }
        } else if let Some(reset) = reset
            && let Some(window) = overlay.rows.plan_window.as_mut()
        {
            // As the change records it: the grid from the first period, the earlier periods
            // billed on the old day settled.
            window.cadence_origin = reset.first_period_start;
            overlay.billing_day_anchor = Some(reset.first_period_start.day());
            overlay.restart = Some(super::load::Restart {
                on: change_date,
                cut_period_start: reset.cut_period_start.unwrap_or(change_date),
            });
        }
        Ok(overlay)
    }

    /// What paying for an immediate plan change settles, with the checkout's `coupons`: the first
    /// invoice of the new plan when it starts billing, else its adjustment, after what its notes
    /// return to the balance.
    pub(in crate::services) async fn plan_change_quote(
        &self,
        conn: &mut PgConn,
        prepared: &PreparedPlanChange,
        new_plan_version_id: PlanVersionId,
        change_date: NaiveDate,
        coupons: &[meteroid_domain::AppliedCouponDetailed],
    ) -> StoreResult<ComputedInvoiceContent> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let overlay = self
                .plan_change_overlay(conn, prepared, new_plan_version_id, change_date)
                .await?;
            if prepared.starts_billing() {
                let mut after =
                    details_after(conn, &prepared.subscription_details, &overlay).await?;
                after.applied_coupons.extend(coupons.iter().cloned());
                billing_from_change(&mut after, change_date);
                after.subscription.current_period_start = change_date;
                after.subscription.cycle_index = Some(0);
                return self
                    .compute_invoice_from_facts_with(
                        conn,
                        &change_date,
                        &after,
                        None,
                        None,
                        InvoiceType::Recurring,
                        CreditUnitCover::Estimate { invoice_id: None },
                        None,
                        Some(&overlay),
                    )
                    .await;
            }
            let packs = self
                .outgoing_pack_credits_tx(conn, prepared, change_date)
                .await?;
            let plan = match coupons.is_empty() {
                true => None,
                false => diesel_models::plan_versions::PlanVersionRow::get_plan_ids_by_version_ids(
                    conn,
                    &[new_plan_version_id],
                )
                .await?
                .remove(&new_plan_version_id),
            };
            Ok(self
                .preview_change_documents(
                    conn,
                    &prepared.subscription_details,
                    &overlay,
                    prepared.billing_change(change_date),
                    packs,
                    AdjustmentCoupons {
                        coupons,
                        plan,
                        add_ons: &[],
                    },
                )
                .await?
                .quote())
        })
        .await
    }

    /// What buying `add_ons` on `on` bills with the code typed, as the purchase's completion
    /// prices it; and the add-ons as the purchase stores them.
    pub(in crate::services) async fn add_on_purchase_quote(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        add_ons: &[CreateSubscriptionAddOn],
        on: NaiveDate,
        coupon_code: Option<&str>,
        session: Option<common_domain::ids::CheckoutSessionId>,
    ) -> StoreResult<(ComputedInvoiceContent, Vec<SubscriptionAddOn>)> {
        let rows = crate::repositories::subscription_add_ons::checkout_add_on_rows(
            conn,
            tenant_id,
            subscription_id,
            add_ons,
            on,
        )
        .await?;
        let (_, bought) = crate::repositories::subscriptions::resolve_rows_on(
            conn,
            tenant_id,
            Vec::new(),
            rows.iter().map(super::load::add_on_row_of).collect(),
            on,
        )
        .await?;
        let asks: Vec<crate::services::offers::codes::CodeAsk<'_>> = coupon_code
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(crate::services::offers::codes::CodeAsk::Code)
            .into_iter()
            .collect();
        let coupons = self
            .add_on_purchase_coupons_tx(
                conn,
                tenant_id,
                subscription_id,
                &rows,
                &asks,
                session,
                false,
                on,
            )
            .await?;
        let quote = self
            .compute_addon_purchase_invoice(conn, tenant_id, subscription_id, &rows, on, &coupons)
            .await?
            .invoice_content;
        Ok((quote, bought))
    }

    /// A change of the seats of the slot fee of `charge` (a plan charge or an add-on), by a
    /// number or to a count, priced today: an increase recorded today laid over the facts and
    /// billed as the change bills it, by every fee counting its quantity; a decrease taking
    /// effect at the end of the fee's period, billing nothing now. Its delta is counted as the
    /// change counts it (`seats_counted`): a count holds the seats still paying as held.
    pub(in crate::services) async fn preview_seat_change(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        charge: impl Into<meteroid_domain::slot_transactions::SeatCharge>,
        change: meteroid_domain::managed_quantities::SeatChange,
    ) -> StoreResult<SlotUpdatePreview> {
        let charge = charge.into();
        if change == meteroid_domain::managed_quantities::SeatChange::By(0) {
            return Err(StoreError::InvalidArgument(
                "Delta cannot be zero - no slot change requested".to_string(),
            )
            .into());
        }
        let mut conn = self.store.get_conn().await?;
        let details = self
            .store
            .get_subscription_details_with_conn(&mut conn, tenant_id, subscription_id)
            .await?;
        let sub = &details.subscription;
        let (lineage, fee) =
            crate::services::subscriptions::slots::seat_charge_of(&details, charge)?;
        let SubscriptionFee::Slot { unit, model, .. } = fee else {
            return Err(Report::new(StoreError::InvalidArgument(format!(
                "{charge:?} does not charge per seat"
            ))));
        };
        let slot = self.extract_slot(&details, charge)?;
        let current = self
            .store
            .get_active_slots_value_with_conn(
                &mut conn,
                tenant_id,
                subscription_id,
                slot.quantity_id,
                None,
            )
            .await? as i32;
        let (held, delta) = crate::services::subscriptions::slots::seats_counted(
            &mut conn,
            tenant_id,
            subscription_id,
            slot.quantity_id,
            change,
            current,
        )
        .await?;
        let delta = delta.ok_or_else(|| {
            Report::new(StoreError::InvalidArgument(format!(
                "the subscription already holds {held} {}",
                slot.unit
            )))
        })?;
        // Seats bought and still paying count against the maximum, as the change counts them.
        let paying = if delta > 0 {
            diesel_models::slot_transactions::SlotTransactionRow::pending_upgrades(
                &mut conn,
                tenant_id,
                subscription_id,
                slot.quantity_id,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?
        } else {
            0
        };
        crate::repositories::subscriptions::slots::validate_slot_limits(
            &slot,
            delta,
            current + paying,
        )?;
        let precision = Currencies::resolve_currency_precision(&sub.currency).unwrap_or(2);
        let today = sub.timezone_history.day_of(common_clock::now());
        let new_slots = current + delta;
        let period_total = |count: i32| {
            Decimal::new(
                model.period_total_minor(u64::try_from(count).unwrap_or(0), precision),
                u32::from(precision),
            )
        };
        let full_period_amount = period_total(new_slots) - period_total(current);
        let unit_rate = model
            .per_unit_rate()
            .unwrap_or_else(|| full_period_amount / Decimal::from(delta));

        // The fee's period holding today, from its charge there.
        let loaded =
            load_facts_with(&mut conn, tenant_id, subscription_id, today, None, None).await?;
        let evaluation = evaluate(
            &loaded.facts,
            loaded.facts.timezone_history.start_of(today),
            None,
            &StorePricer,
        )
        .map_err(pricing_error)?;
        let (period_start, period_end) = evaluation
            .charges
            .iter()
            .filter(|charge| charge.key.fee == lineage)
            .find(|charge| charge.key.from <= today && today < charge.key.until)
            .map(|charge| (charge.key.from, charge.key.until))
            .or_else(|| {
                sub.current_period_end
                    .map(|end| (sub.current_period_start, end))
            })
            .ok_or_else(|| {
                Report::new(StoreError::InvalidArgument(
                    "Cannot modify slots for subscription without active billing period"
                        .to_string(),
                ))
            })?;

        let deferred = crate::services::subscriptions::slots::deferred_to_period_end(
            &mut conn,
            tenant_id,
            slot.quantity_id,
            delta,
        )
        .await?;
        let (prorated_amount, adjustment_invoice) = if deferred {
            (Decimal::ZERO, None)
        } else if delta < 0 {
            // Removed at once, what their unused time gives back.
            let given_back = self
                .seat_purchase_documents(&mut conn, &details, slot.quantity_id, delta, today)
                .await?;
            let given_back = Decimal::new(
                given_back.map_or(0, |given_back| given_back.purchase.amount.min(0)),
                u32::from(precision),
            );
            (given_back, None)
        } else if delta > 0 {
            // What the purchase bills, from the facts, and the adjustment it issues for it.
            let bought = self
                .seat_purchase_documents(&mut conn, &details, slot.quantity_id, delta, today)
                .await?;
            let prorated = Decimal::new(
                bought
                    .as_ref()
                    .map_or(0, |bought| bought.purchase.amount.max(0)),
                u32::from(precision),
            );
            let documents = bought.map(|bought| bought.documents).unwrap_or_default();
            let previewed = self
                .preview_documents(
                    &mut conn,
                    &details,
                    today,
                    documents,
                    Vec::new(),
                    Default::default(),
                )
                .await?;
            (prorated, previewed.adjustment)
        } else {
            (Decimal::ZERO, None)
        };

        // The MRR once the count is held: every fee counting the quantity bills it (R-137).
        let mrr_after_cents = match self
            .mrr_after_change(
                &mut conn,
                &details,
                &details,
                today,
                HashMap::from([(slot.quantity_id, i64::from(new_slots))]),
            )
            .await
        {
            Ok(mrr) => Some(mrr),
            Err(error) => {
                log::warn!(
                    "The MRR after a seat change of subscription {subscription_id} was not previewed: {error:?}"
                );
                None
            }
        };

        Ok(SlotUpdatePreview {
            mrr_after_cents,
            current_slots: current,
            new_slots,
            delta,
            unit: unit.clone(),
            unit_rate,
            prorated_amount,
            full_period_amount,
            days_remaining: (period_end - today).num_days() as i32,
            days_total: (period_end - period_start).num_days() as i32,
            effective_at: if deferred { period_end } else { today },
            deferred,
            current_period_end: period_end,
            next_invoice_delta: prorated_amount,
            adjustment_invoice,
        })
    }

    /// The first invoice of a subscription not created yet, from the facts `details` would
    /// record: its opening charges on its billing start, rendered, discounted, taxed and its
    /// credit estimated as the period invoices are.
    pub(in crate::services) async fn preview_new_subscription_invoice(
        &self,
        conn: &mut PgConn,
        details: &SubscriptionDetails,
    ) -> StoreResult<ComputedInvoiceContent> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let sub = &details.subscription;
            let currency = Currencies::resolve_currency(&sub.currency).ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!(
                    "Currency {} not found",
                    sub.currency
                )))
            })?;
            let loaded = facts_of_details(conn, details).await?;
            let start = loaded.facts.start.date;
            let opening = DocumentSlot::Recurring {
                period_start: start,
            };
            let evaluation = evaluate(
                &loaded.facts,
                loaded.facts.timezone_history.start_of(start),
                None,
                &StorePricer,
            )
            .map_err(pricing_error)?;
            let charges: Vec<&Charge> = evaluation
                .charges
                .iter()
                .filter(|charge| charge.document == opening && !charge.is_commitment())
                .collect();
            let to_bill: Vec<(ChargeKey, i64)> = keys_in(&charges)
                .into_iter()
                .map(|key| {
                    let amount = charges
                        .iter()
                        .filter(|charge| charge.key == key)
                        .map(|charge| charge.amount)
                        .sum();
                    (key, amount)
                })
                .collect();
            let lines = rendered_lines(&loaded, details, &charges, &to_bill, currency.precision)?;
            let mut priced = PricedLines {
                lines,
                invoice_date: start,
                currency_precision: currency.precision,
                tax_inclusive: sub.tax_inclusive,
                invoice_type: InvoiceType::Recurring,
                prepaid_amount: None,
                invoice_id: None,
                true_up: None,
                reopened: Box::default(),
                span: BilledSpan::of(&InvoiceType::Recurring),
                pool_bases: Vec::new(),
                usage_reads: Vec::new(),
            };
            let cover = CreditUnitCover::Estimate { invoice_id: None };
            self.cover_credit_unit_lines_on(conn, cover, &mut [priced.cover_target(details)], None)
                .await?;
            self.finish_invoice_content(conn, details, priced, common_clock::now(), None)
                .await
        })
        .await
    }

    /// The stored subscription's recurring invoice of `period_start` billed on the rows of
    /// `details` instead of its own (`load_facts_on_rows`): every charge of the period with its
    /// usage, reconciled against no issued invoice, the minimum trued up as on `details`.
    pub(in crate::services) async fn preview_period_invoice_on_rows(
        &self,
        conn: &mut PgConn,
        details: &SubscriptionDetails,
        period_start: NaiveDate,
    ) -> StoreResult<ComputedInvoiceContent> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(async move {
            let sub = &details.subscription;
            let currency = Currencies::resolve_currency(&sub.currency).ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!(
                    "Currency {} not found",
                    sub.currency
                )))
            })?;
            let mut loaded = load_facts_on_rows(conn, details, period_start).await?;
            let now = evaluated_at(&loaded.facts, period_start);
            as_written(&mut loaded.facts, now);
            let slot = DocumentSlot::Recurring { period_start };
            let planned =
                evaluate(&loaded.facts, now, None, &StorePricer).map_err(pricing_error)?;
            let needs: Vec<_> = planned
                .usage_needed
                .iter()
                .filter(|need| need.document == slot && need.read.window.until <= now)
                .cloned()
                .collect();
            let reads = read_usage(conn, self.usage_client.as_ref(), &loaded, &needs).await?;
            let evaluation =
                evaluate(&loaded.facts, now, Some(&reads), &StorePricer).map_err(pricing_error)?;
            let charges: Vec<&Charge> = evaluation
                .charges
                .iter()
                .filter(|charge| charge.document == slot && !charge.is_commitment())
                .collect();
            let to_bill: Vec<(ChargeKey, i64)> = keys_in(&charges)
                .into_iter()
                .map(|key| {
                    let amount = charges
                        .iter()
                        .filter(|charge| charge.key == key)
                        .map(|charge| charge.amount)
                        .sum();
                    (key, amount)
                })
                .collect();
            let lines = rendered_lines(&loaded, details, &charges, &to_bill, currency.precision)?;
            let nominals = nominals(details, &loaded.facts, &planned, currency.precision);
            let true_up = crate::services::invoice_lines::minimum::load_period_true_up_priced(
                conn,
                details,
                period_start,
                sub.cycle_index.unwrap_or(0),
                None,
                &nominals,
            )
            .await?;
            let mut priced = PricedLines {
                lines,
                invoice_date: period_start,
                currency_precision: currency.precision,
                tax_inclusive: sub.tax_inclusive,
                invoice_type: InvoiceType::Recurring,
                prepaid_amount: None,
                invoice_id: None,
                true_up,
                reopened: Box::default(),
                span: BilledSpan::of(&InvoiceType::Recurring),
                pool_bases: Vec::new(),
                usage_reads: Vec::new(),
            };
            let cover = CreditUnitCover::Estimate { invoice_id: None };
            self.cover_credit_unit_lines_on(conn, cover, &mut [priced.cover_target(details)], None)
                .await?;
            self.finish_invoice_content(conn, details, priced, common_clock::now(), None)
                .await
        })
        .await
    }
}

/// Where the usage of a virtual subscription's period comes from.
#[derive(Clone, Copy, Debug)]
pub enum PeriodUsage<'a> {
    /// One quantity per metric for the period, as another system counted it.
    Supplied(&'a HashMap<BillableMetricId, Decimal>),
    /// Meteroid's metering, for the subscription's customer.
    Metering,
}

/// A recurring invoice of a subscription that exists only in memory.
pub struct VirtualPeriodInvoice {
    pub content: ComputedInvoiceContent,
    /// Whether a recurring period of the subscription starts on the date asked: without one,
    /// nothing is billed on it.
    pub period_starts: bool,
    /// Metrics the period bills usage of that a supplied `usage` had no quantity for: billed as
    /// zero.
    pub missing_usage: Vec<BillableMetricId>,
    /// The currency the subscription bills in, as its insert would choose it.
    pub currency: String,
}

impl Services {
    /// The recurring invoice of `period_start` of the virtual subscription `details` (as
    /// `virtual_subscription_details` builds it), its usage of each metric over the period
    /// taken from `usage`. Nothing is reconciled against issued invoices.
    pub(in crate::services) async fn preview_period_invoice_of_details(
        &self,
        conn: &mut PgConn,
        details: &SubscriptionDetails,
        period_start: NaiveDate,
        usage: PeriodUsage<'_>,
    ) -> StoreResult<VirtualPeriodInvoice> {
        Box::pin(async move {
            let sub = &details.subscription;
            let currency = Currencies::resolve_currency(&sub.currency).ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(format!(
                    "Currency {} not found",
                    sub.currency
                )))
            })?;
            let mut loaded = facts_of_details(conn, details).await?;
            let now = evaluated_at(&loaded.facts, period_start);
            as_written(&mut loaded.facts, now);
            let slot = DocumentSlot::Recurring { period_start };
            let planned =
                evaluate(&loaded.facts, now, None, &StorePricer).map_err(pricing_error)?;
            let needs: Vec<_> = planned
                .usage_needed
                .iter()
                .filter(|need| need.document == slot && need.read.window.until <= now)
                .cloned()
                .collect();
            let mut missing_usage = Vec::new();
            let reads = match usage {
                PeriodUsage::Metering => {
                    read_usage(conn, self.usage_client.as_ref(), &loaded, &needs).await?
                }
                PeriodUsage::Supplied(usage) => {
                    let mut reads = UsageReads::new();
                    for need in &needs {
                        let quantity = usage.get(&need.read.metric).copied().unwrap_or_else(|| {
                            missing_usage.push(need.read.metric);
                            Decimal::ZERO
                        });
                        reads.insert(need.read, vec![(BTreeMap::new(), quantity)]);
                    }
                    reads
                }
            };
            missing_usage.sort();
            missing_usage.dedup();
            let evaluation =
                evaluate(&loaded.facts, now, Some(&reads), &StorePricer).map_err(pricing_error)?;
            let charges: Vec<&Charge> = evaluation
                .charges
                .iter()
                .filter(|charge| charge.document == slot && !charge.is_commitment())
                .collect();
            let period_starts = !charges.is_empty();
            let to_bill: Vec<(ChargeKey, i64)> = keys_in(&charges)
                .into_iter()
                .map(|key| {
                    let amount = charges
                        .iter()
                        .filter(|charge| charge.key == key)
                        .map(|charge| charge.amount)
                        .sum();
                    (key, amount)
                })
                .collect();
            let lines = rendered_lines(&loaded, details, &charges, &to_bill, currency.precision)?;
            let priced = PricedLines {
                lines,
                invoice_date: period_start,
                currency_precision: currency.precision,
                tax_inclusive: sub.tax_inclusive,
                invoice_type: InvoiceType::Recurring,
                prepaid_amount: None,
                invoice_id: None,
                true_up: None,
                reopened: Box::default(),
                span: BilledSpan::of(&InvoiceType::Recurring),
                pool_bases: Vec::new(),
                usage_reads: Vec::new(),
            };
            let content = self
                .finish_invoice_content(conn, details, priced, common_clock::now(), None)
                .await?;
            Ok(VirtualPeriodInvoice {
                content,
                period_starts,
                missing_usage,
                currency: details.subscription.currency.clone(),
            })
        })
        .await
    }
}

/// What the notes of `credits` take back, as one document, and what they return to the balance:
/// a note on an invoice paid, being paid or with nothing left to collect credits the balance.
async fn credit_note_preview(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ctx: &PeriodCreditContext,
    credits: &[CreditLineItem],
    precision: u8,
) -> StoreResult<(Option<ComputedInvoiceContent>, i64)> {
    if ctx.invoices.is_empty() || credits.is_empty() {
        return Ok((None, 0));
    }
    let line_by_id: HashMap<&str, &LineItem> = ctx
        .all_lines
        .iter()
        .map(|l| (l.local_id.as_str(), l))
        .collect();
    // Each credit as the issued note resolves it, refusing what it would refuse.
    let mut credited = Vec::new();
    for item in credits {
        let Some(orig) = line_by_id.get(item.local_id()).copied() else {
            continue;
        };
        let already = ctx
            .already_credited
            .get(&orig.local_id)
            .copied()
            .unwrap_or(0);
        let remaining = (orig.amount_subtotal - already).max(0);
        let amount = match item {
            CreditLineItem::Line { quantity, .. } => {
                if let Some(credit) = &orig.credit_unit {
                    return Err(Report::new(StoreError::InvalidArgument(format!(
                        "Line item '{}' is priced in {}: credit its money overage by amount; credits come back by voiding the invoice or a manual grant",
                        orig.local_id, credit.code
                    ))));
                }
                let amount = (orig.unit_price.unwrap_or(Decimal::ZERO) * *quantity)
                    .to_subunit_opt(precision)
                    .unwrap_or(0);
                if amount > remaining {
                    return Err(Report::new(StoreError::InvalidArgument(format!(
                        "Credit amount {} for line item '{}' exceeds remaining {}",
                        amount, orig.local_id, remaining
                    ))));
                }
                amount
            }
            CreditLineItem::Amount { amount_cents, .. } => (*amount_cents).min(remaining),
            CreditLineItem::SubLines { .. } => continue,
        };
        if amount > 0 {
            credited.push((orig.local_id.clone(), amount));
        }
    }
    let lines = crate::repositories::credit_notes::credited_lines(
        &ctx.all_lines,
        &credited,
        &ctx.already_credited,
        &ctx.returned,
        precision,
    );
    if lines.is_empty() {
        return Ok((None, 0));
    }

    let mut to_balance = 0;
    for invoice in &ctx.invoices {
        let returned: i64 = lines
            .iter()
            .filter(|line| ctx.line_to_invoice.get(&line.local_id) == Some(&invoice.id))
            .map(|line| line.amount_total)
            .sum();
        if returned == 0 {
            continue;
        }
        to_balance += crate::repositories::credit_notes::change_note_to_balance(
            conn, tenant_id, invoice, returned,
        )
        .await?;
    }

    let promotional_credits = crate::services::credit::promotional::net_total(&lines)?;
    let discount = lines
        .iter()
        .map(|l| l.amount_subtotal - l.taxable_amount)
        .sum::<i64>()
        - promotional_credits;
    let totals = totals_of(&lines, discount);
    // The note states the tax position of the invoices it corrects, in their words.
    let mut tax_breakdown = crate::repositories::invoices::compute_tax_breakdown(&lines);
    crate::repositories::invoices::carry_over_tax_findings(
        &ctx.invoices
            .iter()
            .flat_map(|invoice| invoice.tax_breakdown.iter().cloned())
            .collect::<Vec<_>>(),
        &mut tax_breakdown,
    );
    Ok((
        Some(ComputedInvoiceContent {
            amount_due: 0,
            ..ComputedInvoiceContent::of(lines, totals, vec![], tax_breakdown, 0, 0)
        }),
        to_balance,
    ))
}
