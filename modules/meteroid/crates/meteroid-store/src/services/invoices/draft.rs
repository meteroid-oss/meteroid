use crate::repositories::SubscriptionInterface;
use crate::repositories::invoices::insert_invoice_tx;
use crate::repositories::invoicing_entities::InvoicingEntityInterface;
use crate::services::Services;
use crate::services::evaluate::pricer::LeaveUnrated;
use crate::store::PgConn;
use chrono::{NaiveDate, NaiveTime};
use common_domain::ids::{BaseId, InvoiceId, SubscriptionId, TenantId};
use diesel_models::credit_notes::CreditNoteRow;
use diesel_models::invoices::InvoiceRow;
use error_stack::{Report, ResultExt, bail};
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::errors::{StoreError, StoreErrorReport};
use meteroid_domain::invoice_lines::ComputedInvoiceContent;
use meteroid_domain::subscription_changes::{ProrationLineItem, ProrationResult};
use meteroid_domain::{
    Customer, InlineCustomer, InlineInvoicingEntity, Invoice, InvoiceNew, InvoicePaymentStatus,
    InvoiceStatusEnum, InvoiceType, LineItem, Subscription, SubscriptionDetails,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::Zero;
use scoped_futures::ScopedFutureExt;

/// Map (already netted) proration lines to adjustment-invoice line items.
///
/// Effective-rate display: a tracked charge (`sub_component_id`/`sub_add_on_id` set,
/// amount > 0) shows its real unit count with `unit_price = amount / quantity`, so
/// `quantity × unit_price` reconciles to the line total; a single-unit tracked charge
/// falls back to `1 × total`. Credits (amount ≤ 0) carry no quantity/unit_price.
/// Prorated lines run to their stub's end (`period_end` by default); one-time charges end at
/// `invoice_date`. Pure (no I/O) so it can be unit-tested directly.
fn proration_lines_to_invoice_lines(
    lines: &[ProrationLineItem],
    invoice_date: NaiveDate,
    period_end: NaiveDate,
    precision: u8,
) -> Vec<LineItem> {
    lines
        .iter()
        .map(|line| {
            let amount_subtotal = line.amount_cents;
            let taxable_amount = if amount_subtotal > 0 {
                amount_subtotal
            } else {
                0
            };

            let end_date = if line.is_prorated {
                line.period_end.unwrap_or(period_end)
            } else {
                invoice_date
            };

            let billed_sub = line.sub_component_id.is_some() || line.sub_add_on_id.is_some();
            let (quantity, unit_price) =
                if let (Some(_), Some(q)) = (&line.pack, line.quantity.filter(|q| !q.is_zero())) {
                    (
                        Some(q),
                        Some(Decimal::new(amount_subtotal.max(0), u32::from(precision)) / q),
                    )
                } else if amount_subtotal > 0 {
                    match line.quantity.filter(|q| !q.is_zero()) {
                        // Real billed quantity: show N × (amount / N) so qty × unit reconciles.
                        Some(q) => {
                            let unit = line.unit_price.unwrap_or_else(|| {
                                Decimal::new(amount_subtotal, u32::from(precision)) / q
                            });
                            (Some(q), Some(unit))
                        }
                        // Single-unit tracked charge: 1 × total.
                        None if billed_sub => (
                            Some(Decimal::ONE),
                            Some(Decimal::new(amount_subtotal, u32::from(precision))),
                        ),
                        None => (None, None),
                    }
                } else {
                    (None, None)
                };

            LineItem {
                charge_kind: None,
                local_id: uuid::Uuid::now_v7().to_string(),
                name: line.name.clone(),
                charge_type: line.charge_type,
                amount_subtotal,
                tax_rate: Decimal::zero(),
                taxable_amount,
                tax_amount: 0,
                amount_total: amount_subtotal,
                tax_details: vec![],
                quantity,
                unit_price,
                list_unit_price: None,
                start_date: invoice_date,
                end_date,
                sub_lines: vec![],
                is_prorated: line.is_prorated,
                price_component_id: line.price_component_id,
                sub_component_id: line.sub_component_id,
                sub_add_on_id: line.sub_add_on_id,
                product_id: line.product_id,
                metric_id: None,
                description: None,
                group_by_dimensions: None,
                kind: if line.pack.is_some() {
                    meteroid_domain::LineItemKind::Credit
                } else {
                    meteroid_domain::LineItemKind::Regular
                },
                credit_grant_amount: line.pack.as_ref().map(|pack| pack.credit_minor),
                credit_grant_expiry: line.pack.as_ref().and_then(|pack| pack.expiry),
                credit_grant_included: line.pack.as_ref().is_some_and(|pack| pack.included),
                // A pack granting a credit unit is taxed when sold, as on a period invoice.
                taxed_at_purchase: line.pack.as_ref().is_some_and(|pack| pack.unit.is_some()),
                tax_inclusive_quote: None,
                credit_unit: None,
                credit_grant_unit: line.pack.as_ref().and_then(|pack| pack.unit.clone()),
                credit_grant_rollover: line.pack.as_ref().and_then(|pack| pack.rollover),
                credit_grant_products: line
                    .pack
                    .as_ref()
                    .map(|pack| pack.products.clone())
                    .unwrap_or_default(),
                unit_price_is_rate: false,
                promotional_credit: None,
                subscription_id: None,
                credited_period: None,
                usage_ends_at: None,
                usage_breakdown: None,
            }
        })
        .collect()
}

/// How billing a subscription period treats an invoice that period already has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PeriodBilling {
    /// The period's invoice stands, a voided one included: the period was handled.
    Bill,
    /// The operator bills a period whose invoice was voided again.
    RegenerateVoided,
    /// An immediate cancellation on the first day of a period already invoiced: what the period
    /// consumed until then goes on the subscription's final invoice, apart from the period's key.
    Final,
}

/// The coupons a checkout's own adjustment takes (R-089): the code typed at it, priced on
/// `plan`, the plan it moves to; `add_ons`, the rows it buys, not written yet. None for every
/// other adjustment.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AdjustmentCoupons<'a> {
    pub coupons: &'a [meteroid_domain::AppliedCouponDetailed],
    pub plan: Option<common_domain::ids::PlanId>,
    pub add_ons: &'a [diesel_models::subscription_add_ons::SubscriptionAddOnRowNew],
}

impl Services {
    /// `lines` discounted by `applicable` as a period invoice assembles them: the add-ons, periods
    /// and charges each coupon reads, the termination fee never.
    async fn discount_adjustment_lines(
        &self,
        conn: &mut PgConn,
        subscription: &Subscription,
        lines: &mut [LineItem],
        applicable: &[&meteroid_domain::AppliedCouponDetailed],
        coupons: AdjustmentCoupons<'_>,
    ) -> meteroid_domain::StoreResult<billing_core::assembly::Assembled> {
        use crate::services::invoice_lines::discount;
        let add_on_ids: discount::AddOnIds =
            diesel_models::subscription_add_ons::SubscriptionAddOnRow::list_all_by_subscriptions(
                conn,
                subscription.tenant_id,
                &[subscription.id],
            )
            .await?
            .into_iter()
            .map(|row| (row.id, row.add_on_id))
            .chain(coupons.add_ons.iter().map(|row| (row.id, row.add_on_id)))
            .collect();
        let inputs = billing_core::assembly::AssemblyInputs {
            currency: subscription.currency.clone(),
            coupons: discount::coupon_inputs(applicable, &subscription.currency, coupons.plan),
            discount: None,
            add_ons: discount::add_ons_of(lines.iter(), &add_on_ids),
            periods: lines
                .iter()
                .map(|line| Some((line.start_date, line.end_date)))
                .collect(),
            contract: discount::contract_of(lines.iter(), Some(subscription.id)),
            charges: lines.iter().map(LineItem::charge).collect(),
        };
        Ok(crate::services::invoice_lines::invoice_lines::assemble_lines(lines, &inputs))
    }
}

/// A subscription period's draft, and the reads its lines were priced from when it was priced in
/// this transaction (`None` for a draft found already written).
pub(in crate::services) struct SubscriptionDraft {
    pub invoice: Invoice,
    pub usage_reads: Option<Vec<meteroid_domain::usage_snapshots::LineUsageRead>>,
}

impl Services {
    pub(in crate::services) async fn create_subscription_draft_invoice(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_details: &SubscriptionDetails,
        customer: Customer,
        period_billing: PeriodBilling,
    ) -> Result<Option<Invoice>, StoreErrorReport> {
        Ok(self
            .create_subscription_draft_priced(
                conn,
                tenant_id,
                subscription_details,
                customer,
                period_billing,
            )
            .await?
            .map(|draft| draft.invoice))
    }

    /// [`Self::create_subscription_draft_invoice`], with the reads its lines were priced from when
    /// this call priced them.
    pub(in crate::services) async fn create_subscription_draft_priced(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_details: &SubscriptionDetails,
        customer: Customer,
        period_billing: PeriodBilling,
    ) -> Result<Option<SubscriptionDraft>, StoreErrorReport> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(self.create_subscription_draft_invoice_unboxed(
            conn,
            tenant_id,
            subscription_details,
            customer,
            period_billing,
        ))
        .await
    }

    async fn create_subscription_draft_invoice_unboxed(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_details: &SubscriptionDetails,
        customer: Customer,
        period_billing: PeriodBilling,
    ) -> Result<Option<SubscriptionDraft>, StoreErrorReport> {
        let subscription = &subscription_details.subscription;
        // A provisional subscription bills nothing and writes no document (R-212): one billing
        // has its currency fixed first.
        if subscription.currency_provisional {
            return Ok(None);
        }

        // A backdated cancellation's final invoice is dated the day it is issued, never before.
        let (backdated, ending_day_invoiced) = if period_billing == PeriodBilling::Final {
            let endings = diesel_models::subscription_facts::SubscriptionEndingRow::list_of(
                conn,
                subscription.tenant_id,
                subscription.id,
            )
            .await?;
            (
                backdated_cancellation(&endings),
                crate::services::subscriptions::terminate::ending_day_invoiced(
                    conn,
                    tenant_id,
                    subscription.id,
                    &endings,
                )
                .await?,
            )
        } else {
            (false, false)
        };
        let invoice_date = if backdated {
            common_clock::now().date_naive()
        } else {
            subscription.current_period_start
        };

        let invoice_type = match period_billing {
            PeriodBilling::Final => {
                // A subscription ends once: a retried termination finds its final invoice.
                if let Some(existing) =
                    InvoiceRow::find_final_invoice(conn, tenant_id, subscription.id).await?
                {
                    return Ok(Some(SubscriptionDraft {
                        invoice: existing.try_into()?,
                        usage_reads: None,
                    }));
                }
                // Its window runs from the period's start to the cancellation instant, or holds
                // what the ending cut after its day's invoice was written.
                if !backdated
                    && !ending_day_invoiced
                    && subscription
                        .terminated_at
                        .is_none_or(|at| at <= invoice_date.and_time(NaiveTime::MIN))
                {
                    return Ok(None);
                }
                InvoiceType::Final
            }
            PeriodBilling::Bill | PeriodBilling::RegenerateVoided => {
                // A period is billed once: cancelling a subscription already billed for its
                // current period, or whose invoice was voided, returns that invoice instead of
                // billing it again.
                if let Some(existing_invoice) = InvoiceRow::find_existing_recurring_invoice(
                    conn,
                    tenant_id,
                    subscription.id,
                    invoice_date,
                )
                .await?
                {
                    let voided =
                        existing_invoice.status == diesel_models::enums::InvoiceStatusEnum::Void;
                    if period_billing == PeriodBilling::Bill {
                        return Ok(Some(SubscriptionDraft {
                            invoice: existing_invoice.try_into()?,
                            usage_reads: None,
                        }));
                    }
                    if !voided {
                        bail!(StoreError::InvalidArgument(format!(
                            "The billing period starting {invoice_date} already has invoice {}",
                            existing_invoice.id
                        )));
                    }
                }
                InvoiceType::Recurring
            }
        };

        // Compute invoice lines for the period: a draft shows what is rated, its finalization waits
        // for the rest.
        let invoice_content = LeaveUnrated::scope(self.compute_invoice_from_facts(
            conn,
            &invoice_date,
            subscription_details,
            None,
            None,
            invoice_type.clone(),
            crate::services::invoice_lines::credit_units::CreditUnitCover::Estimate {
                invoice_id: None,
            },
            None,
        ))
        .await
        .change_context(StoreError::InvoiceComputationError)?;

        let lines = &invoice_content.invoice_lines;
        // R-104: a free plan's period billing nothing is skipped as an empty one is, except a
        // line granting credit, which is minted from the issued invoice.
        let may_skip = lines.is_empty()
            || (period_billing == PeriodBilling::Bill
                && lines
                    .iter()
                    .all(|line| line.amount_subtotal == 0 && line.credit_grant_amount.is_none())
                && self
                    .plan_is_free(conn, subscription.plan_version_id, tenant_id)
                    .await?);
        if may_skip {
            // An empty line set usually means nothing to bill. The exception is an *elapsed*
            // arrears period, whose usage may still be imported during grace: keep the empty draft
            // as the anchor that schedules finalization and captures that usage on refresh (still
            // empty at finalization → Closed, never billed). A period has elapsed on a renewal, or
            // whenever the subscription ends its current period early (including at cycle 0); a
            // brand-new subscription's first advance cycle has no elapsed period to settle. A final
            // invoice bills usage alone.
            let anchor_for_late_usage = if invoice_type == InvoiceType::Final {
                subscription_details
                    .price_components
                    .iter()
                    .any(|c| c.fee.metric_id().is_some())
                    || subscription_details
                        .add_ons
                        .iter()
                        .any(|a| a.fee.metric_id().is_some())
            } else {
                let settles_elapsed_period = subscription.cycle_index.unwrap_or(0) > 0
                    || subscription.status.settles_period_early();
                settles_elapsed_period
                    && (subscription_details.can_accrue_arrears()
                        || self
                            .reads_usage_on(conn, subscription_details, invoice_date)
                            .await?)
            };
            if !anchor_for_late_usage {
                log::info!(
                    "Nothing to bill for subscription {}. Skipping draft invoice creation.",
                    subscription.id
                );
                return Ok(None);
            }
        }

        let due_date = (invoice_date + chrono::Duration::days(i64::from(subscription.net_terms)))
            .and_time(NaiveTime::MIN);

        let invoicing_entity = self
            .store
            .get_invoicing_entity_with_conn(conn, tenant_id, Some(customer.invoicing_entity_id))
            .await?;

        // Draft invoice uses "draft" as invoice number
        let invoice_number = "draft";

        // Resolve event-detail annexes bound to this plan version, scoped to the billed period.
        let annexes = self
            .resolve_invoice_annexes(
                conn,
                tenant_id,
                Some(subscription.plan_version_id),
                subscription.customer_id,
                Some(subscription.id),
                &invoice_content.invoice_lines,
            )
            .await?;

        let invoice_new = InvoiceNew {
            tenant_id: subscription.tenant_id,
            customer_id: subscription.customer_id,
            subscription_id: Some(subscription.id),
            plan_version_id: Some(subscription.plan_version_id),
            invoice_type,
            // Pinned so a later refresh gates on this period, not the cycle reached by then.
            cycle_index: subscription.cycle_index,
            currency: subscription.currency.clone(),
            line_items: invoice_content.invoice_lines,
            coupons: invoice_content.applied_coupons,
            data_updated_at: None,
            status: InvoiceStatusEnum::Draft,
            invoice_date,
            billing_period_start: invoice_date,
            tax_inclusive: subscription.tax_inclusive,
            finalized_at: None,
            total: invoice_content.total,
            amount_due: invoice_content.amount_due,
            applied_credits: invoice_content.applied_credits,
            promotional_credits: invoice_content.promotional_credits,
            net_terms: subscription.net_terms as i32,
            subtotal: invoice_content.subtotal,
            reference: None,
            purchase_order: subscription.purchase_order.clone(),
            memo: subscription.invoice_memo.clone(),
            due_at: Some(due_date),
            plan_name: Some(subscription.plan_name.clone()),
            invoice_number: invoice_number.to_string(),
            customer_details: customer.into(),
            seller_details: invoicing_entity.into(),
            auto_advance: subscription.auto_advance_invoices,
            payment_status: InvoicePaymentStatus::Unpaid,
            discount: invoice_content.discount,
            tax_breakdown: invoice_content.tax_breakdown,
            tax_amount: invoice_content.tax_amount,
            manual: false,
            invoicing_entity_id: subscription.invoicing_entity_id,
            parent_invoice_id: None,
            consolidated_into_invoice_id: None,
            annexes,
            custom_properties: serde_json::Value::Null,
        };

        let inserted_invoice = insert_invoice_tx(&self.store, conn, invoice_new).await?;

        Ok(Some(SubscriptionDraft {
            invoice: inserted_invoice,
            usage_reads: Some(invoice_content.usage_reads),
        }))
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::services) async fn create_oneoff_draft_invoice(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        invoice_date: NaiveDate,
        invoice_lines: Vec<LineItem>,
        customer: &Customer,
        currency: String,
        discount: Option<u64>,
        prepaid_amount: Option<u64>,
        subscription_id: Option<SubscriptionId>,
        plan_version_id: Option<common_domain::ids::PlanVersionId>,
        parent_invoice_id: Option<common_domain::ids::InvoiceId>,
        memo: Option<String>,
        tax_inclusive: bool,
    ) -> Result<Option<Invoice>, StoreErrorReport> {
        let invoicing_entity = self
            .store
            .get_invoicing_entity_with_conn(conn, tenant_id, Some(customer.invoicing_entity_id))
            .await?;

        let invoice_content = self
            .compute_oneoff_invoice(
                conn,
                &invoice_date,
                invoice_lines,
                &invoicing_entity,
                customer,
                currency.clone(),
                discount,
                prepaid_amount,
                tax_inclusive,
            )
            .await
            .change_context(StoreError::InvoiceComputationError)?;

        let due_date = (invoice_date
            + chrono::Duration::days(i64::from(invoicing_entity.net_terms)))
        .and_time(NaiveTime::MIN);

        // Draft invoice uses "draft" as invoice number
        let invoice_number = "draft";

        let invoice_new = InvoiceNew {
            tenant_id: customer.tenant_id,
            customer_id: customer.id,
            subscription_id,
            plan_version_id,
            invoice_type: InvoiceType::OneOff,
            // Not a subscription period: never period-refreshed, so no cycle to pin.
            cycle_index: None,
            currency,
            line_items: invoice_content.invoice_lines,
            coupons: invoice_content.applied_coupons,
            data_updated_at: None,
            status: InvoiceStatusEnum::Draft,
            invoice_date,
            billing_period_start: invoice_date,
            tax_inclusive,
            finalized_at: None,
            total: invoice_content.total,
            amount_due: invoice_content.amount_due,
            applied_credits: invoice_content.applied_credits,
            promotional_credits: invoice_content.promotional_credits,
            net_terms: invoicing_entity.net_terms,
            subtotal: invoice_content.subtotal,
            reference: None,
            purchase_order: None,
            memo,
            due_at: Some(due_date),
            plan_name: None,
            invoice_number: invoice_number.to_string(),
            customer_details: InlineCustomer {
                id: customer.id,
                name: customer.name.clone(),
                billing_address: customer.billing_address.clone(),
                vat_number: customer.vat_number.clone(),
                legal_number: customer.legal_number.clone(),
                buyer_reference: customer.buyer_reference.clone(),
                electronic_address: customer.electronic_address.clone(),
                email: customer.billing_email.clone(),
                alias: customer.alias.clone(),
                snapshot_at: common_clock::now().naive_utc(),
                preferred_locales: customer.preferred_locales.clone(),
            },
            seller_details: InlineInvoicingEntity {
                id: invoicing_entity.id,
                legal_name: invoicing_entity.legal_name.clone(),
                vat_number: invoicing_entity.vat_number.clone(),
                address: invoicing_entity.address(),
                snapshot_at: common_clock::now().naive_utc(),
                invoicing_language: invoicing_entity.invoicing_language.clone(),
                legal_number: invoicing_entity.legal_number.clone(),
                contact_name: invoicing_entity.contact_name.clone(),
                contact_phone: invoicing_entity.contact_phone.clone(),
                contact_email: invoicing_entity.contact_email.clone(),
                electronic_address: invoicing_entity.electronic_address.clone(),
            },
            auto_advance: true,
            payment_status: InvoicePaymentStatus::Unpaid,
            discount: invoice_content.discount,
            tax_breakdown: invoice_content.tax_breakdown,
            tax_amount: invoice_content.tax_amount,
            manual: false,
            invoicing_entity_id: invoicing_entity.id,
            parent_invoice_id,
            consolidated_into_invoice_id: None,
            annexes: vec![],
            custom_properties: serde_json::Value::Null,
        };

        let inserted_invoice = insert_invoice_tx(&self.store, conn, invoice_new).await?;

        Ok(Some(inserted_invoice))
    }

    /// Creates a draft corrected invoice that replaces a previous invoice whose debt was
    /// cancelled via a DebtCancellation credit note. The new draft clones the parent's line
    /// items (with fresh local_ids) and annexes, preserves subscription_id/plan_version_id, and
    /// links back via parent_invoice_id. It is returned in Draft status so the user can edit
    /// quantities / line items / annexes before finalising.
    pub async fn create_corrected_invoice_from(
        &self,
        tenant_id: TenantId,
        parent_invoice_id: InvoiceId,
    ) -> Result<Invoice, StoreErrorReport> {
        self.store
            .transaction(|conn| {
                async move {
                    self.create_corrected_invoice_from_tx(conn, tenant_id, parent_invoice_id)
                        .await
                }
                .scope_boxed()
            })
            .await
    }

    pub(in crate::services) async fn create_corrected_invoice_from_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        parent_invoice_id: InvoiceId,
    ) -> Result<Invoice, StoreErrorReport> {
        // Lock the parent row for the duration of the tx. This serializes concurrent
        // correction attempts on the same invoice (double-click / two tabs) so the 1:1
        // child check below is race-free.
        let locked = InvoiceRow::select_for_update_by_id(conn, tenant_id, parent_invoice_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        diesel_models::query::credit_inputs::bump_customer(conn, &locked.lock).await?;
        let parent: Invoice = locked.invoice.try_into()?;

        if parent.status != InvoiceStatusEnum::Finalized {
            bail!(StoreError::InvalidArgument(format!(
                "Cannot create a corrected invoice: parent invoice {} must be finalized (current status: {:?})",
                parent.invoice_number, parent.status
            )));
        }

        // The parent must be fully credited: the sum of finalized (non-voided) credit
        // note totals on the parent must cover its total. This unifies the unpaid path
        // (full DebtCancellation CN) with the paid path (full Refund or CreditToBalance
        // CN), and rejects partial credits — reissuing off a partial CN would double-bill.
        let cns = CreditNoteRow::list_by_invoice_id(conn, tenant_id, parent.id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        let total_credited: i64 = cns
            .iter()
            .filter(|cn| cn.finalized_at.is_some() && cn.voided_at.is_none())
            .map(|cn| cn.total.unsigned_abs() as i64)
            .sum();
        if total_credited < parent.total {
            bail!(StoreError::InvalidArgument(format!(
                "Cannot create a corrected invoice: parent invoice {} is not fully credited ({} of {} {})",
                parent.invoice_number, total_credited, parent.total, parent.currency
            )));
        }

        // Enforce 1:1 — refuse if a corrected invoice already exists for this parent.
        if let Some(existing) = InvoiceRow::find_child_id_by_parent(conn, tenant_id, parent.id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
        {
            bail!(StoreError::InvalidArgument(format!(
                "A corrected invoice already exists for invoice {} (child: {})",
                parent.invoice_number, existing
            )));
        }

        // Clone line items with fresh local_ids so the new draft owns its identifiers; each keeps
        // the subscription it bills, read from older lines' components where not recorded.
        let owners = crate::services::credit::scope::LineOwners::load_tx(
            conn,
            tenant_id,
            &parent.line_items,
        )
        .await?;
        let cloned_lines: Vec<LineItem> = parent
            .line_items
            .iter()
            .map(|l| {
                let mut copy = l.clone();
                copy.local_id = uuid::Uuid::now_v7().to_string();
                copy.subscription_id = crate::services::credit::scope::line_subscription(
                    l,
                    parent.subscription_id,
                    &owners,
                );
                copy
            })
            .collect();

        let invoice_date = common_clock::now().date_naive();
        let due_date = (invoice_date + chrono::Duration::days(i64::from(parent.net_terms)))
            .and_time(NaiveTime::MIN);

        let invoice_new = InvoiceNew {
            tenant_id: parent.tenant_id,
            customer_id: parent.customer_id,
            subscription_id: parent.subscription_id,
            plan_version_id: parent.plan_version_id,
            // A correction is a one-time remediation, not recurring revenue: OneOff
            // skips process_mrr and find_existing_recurring_invoice cleanly.
            invoice_type: InvoiceType::OneOff,
            // Not a subscription period: never period-refreshed, so no cycle to pin.
            cycle_index: None,
            currency: parent.currency.clone(),
            line_items: cloned_lines,
            coupons: vec![],
            data_updated_at: None,
            status: InvoiceStatusEnum::Draft,
            invoice_date,
            billing_period_start: invoice_date,
            tax_inclusive: parent.tax_inclusive,
            finalized_at: None,
            total: parent.total,
            amount_due: parent.total,
            applied_credits: 0,
            promotional_credits: parent.promotional_credits,
            net_terms: parent.net_terms,
            subtotal: parent.subtotal,
            reference: parent.reference.clone(),
            purchase_order: parent.purchase_order.clone(),
            memo: None,
            due_at: Some(due_date),
            plan_name: parent.plan_name.clone(),
            invoice_number: "draft".to_string(),
            customer_details: parent.customer_details.clone(),
            seller_details: parent.seller_details.clone(),
            auto_advance: false,
            payment_status: InvoicePaymentStatus::Unpaid,
            discount: parent.discount,
            tax_breakdown: parent.tax_breakdown.clone(),
            tax_amount: parent.tax_amount,
            manual: true,
            invoicing_entity_id: parent.invoicing_entity_id,
            parent_invoice_id: Some(parent.id),
            consolidated_into_invoice_id: None,
            // The parent's frozen appendix, carried over as-is: the events it details were
            // already billed and issued, so it is copied, never re-derived (see
            // `build_invoice_lines_patch`). The operator edits it alongside the lines.
            annexes: parent.annexes.clone(),
            custom_properties: serde_json::Value::Null,
        };

        insert_invoice_tx(&self.store, conn, invoice_new).await
    }

    /// Atomically creates + finalizes a credit note and optionally issues a corrected
    /// draft invoice in the same transaction. When `reissue_as_draft` is true the CN
    /// must fully credit the parent — enforced by `create_corrected_invoice_from_tx`.
    pub async fn create_and_finalize_credit_note_with_reissue(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        params: crate::repositories::credit_notes::CreateCreditNoteParams,
        reissue_as_draft: bool,
        kind: meteroid_domain::enums::OperatorNoteKind,
    ) -> Result<(meteroid_domain::CreditNote, Option<Invoice>), StoreErrorReport> {
        use crate::repositories::credit_notes::{
            create_user_credit_note_tx, finalize_credit_note_tx,
        };
        // A reissue bills the invoice again: its note corrects what was billed (R-082).
        let kind = if reissue_as_draft {
            meteroid_domain::enums::OperatorNoteKind::Correction
        } else {
            kind
        };

        self.store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    let draft = create_user_credit_note_tx(
                        &self.store,
                        conn,
                        tenant_id,
                        actor,
                        params,
                        false,
                        false,
                        kind.into(),
                    )
                    .await?;
                    let invoice_id = draft.invoice_id;
                    let finalized =
                        finalize_credit_note_tx(&self.store, conn, tenant_id, actor, draft.id)
                            .await?;
                    let corrected = if reissue_as_draft {
                        Some(
                            self.create_corrected_invoice_from_tx(conn, tenant_id, invoice_id)
                                .await?,
                        )
                    } else {
                        None
                    };
                    Ok((finalized, corrected))
                }
                .scope_boxed()
            })
            .await
    }

    /// Creates a draft adjustment invoice for an immediate plan change based on proration results.
    /// Returns None if the net proration amount is zero (no adjustment needed).
    /// Creates an adjustment invoice for a plan change proration.
    /// If `plan_version_id_override` is Some, it's used instead of the subscription's
    /// current plan_version_id. This is used for pending-payment plan changes where the
    /// invoice references the TARGET plan version so the settlement handler can detect
    /// and apply the deferred plan change.
    /// Compute adjustment invoice content from proration without inserting.
    pub(in crate::services) async fn compute_adjustment_invoice_content(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription: &Subscription,
        customer: &Customer,
        proration: &ProrationResult,
        arrears: &[LineItem],
        coupons: AdjustmentCoupons<'_>,
    ) -> meteroid_domain::StoreResult<AdjustmentInvoiceContent> {
        use meteroid_domain::invoice_lines::ComputedInvoiceContent;

        // An included pack bills nothing yet grants its credit when the invoice is issued.
        if proration.lines.is_empty() && arrears.is_empty() {
            return Ok(AdjustmentInvoiceContent {
                computed: ComputedInvoiceContent {
                    invoice_lines: vec![],
                    subtotal: 0,
                    applied_coupons: vec![],
                    discount: 0,
                    tax_breakdown: vec![],
                    applied_credits: 0,
                    promotional_credits: 0,
                    total: 0,
                    tax_amount: 0,
                    amount_due: 0,
                    pool_bases: Vec::new(),
                    usage_reads: Vec::new(),
                },
                invoicing_entity: None,
            });
        }

        let invoice_date = proration.change_date;
        let period_end = proration.period_end;

        // Net override credit/charge pairs (a price override is decomposed into
        // an old-price credit + new-price charge) so tax applies to the delta
        // rather than to the gross charge beside an untaxed credit.
        let netted =
            crate::services::subscriptions::proration::net_override_lines(&proration.lines);

        let precision = meteroid_domain::constants::Currencies::resolve_currency_precision(
            &subscription.currency,
        )
        .unwrap_or(2);

        let mut invoice_lines =
            proration_lines_to_invoice_lines(&netted, invoice_date, period_end, precision);
        invoice_lines.extend(arrears.iter().cloned());
        for line in &mut invoice_lines {
            line.subscription_id = Some(subscription.id);
        }

        let scope = crate::services::credit::value_application::EstimateContext {
            tenant_id,
            customer_id: customer.id,
            currency: &subscription.currency,
            invoice_id: None,
            subscription_id: Some(subscription.id),
            periods: Vec::new(),
            at: common_clock::now(),
            book: None,
        };
        let invoicing_entity = self
            .store
            .get_invoicing_entity_with_conn(conn, tenant_id, Some(customer.invoicing_entity_id))
            .await?;

        // Proration credits and charges are priced off the subscription's own prices, so
        // they read the way it does. Only a checkout's own code discounts them (R-089).
        let applicable =
            crate::services::invoice_lines::discount::applicable_coupons(coupons.coupons);
        let discount = if applicable.is_empty() {
            None
        } else {
            Some(
                self.discount_adjustment_lines(
                    conn,
                    subscription,
                    &mut invoice_lines,
                    &applicable,
                    coupons,
                )
                .await?,
            )
        };
        let taxed = self
            .process_invoice_lines_taxes(
                conn,
                invoice_lines,
                &invoicing_entity,
                customer,
                subscription.currency.clone(),
                &invoice_date,
                subscription.tax_inclusive,
            )
            .await?;
        let (applied_coupons, discount_total) = match discount {
            Some(assembled) => {
                let mut rows = crate::services::invoice_lines::discount::coupon_rows(
                    &applicable,
                    &assembled.coupons,
                    &subscription.currency,
                );
                let total = taxed.net_discount(assembled.discount as i64, &mut rows)?;
                (rows, total)
            }
            None => (vec![], 0),
        };
        let (mut invoice_lines, mut tax_breakdown) = (taxed.lines, taxed.breakdown);
        let applied_credits = self
            .settle_taxed_lines(
                conn,
                &scope,
                &mut invoice_lines,
                &mut tax_breakdown,
                discount_total,
                subscription.tax_inclusive,
                0,
            )
            .await?;
        let totals = crate::services::invoice_lines::invoice_lines::totals_of(
            &invoice_lines,
            discount_total,
        );

        Ok(AdjustmentInvoiceContent {
            computed: ComputedInvoiceContent::of(
                invoice_lines,
                totals,
                applied_coupons,
                tax_breakdown,
                0,
                applied_credits,
            ),
            invoicing_entity: Some(invoicing_entity),
        })
    }

    pub(in crate::services) async fn create_adjustment_invoice(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription: &Subscription,
        customer: &Customer,
        proration: &ProrationResult,
        arrears: &[LineItem],
        coupons: AdjustmentCoupons<'_>,
    ) -> Result<Option<Invoice>, StoreErrorReport> {
        let content = self
            .compute_adjustment_invoice_content(
                conn,
                tenant_id,
                subscription,
                customer,
                proration,
                arrears,
                coupons,
            )
            .await?;

        self.create_adjustment_invoice_from_content(
            conn,
            subscription,
            customer,
            proration,
            content,
        )
        .await
    }

    pub(in crate::services) async fn create_adjustment_invoice_from_content(
        &self,
        conn: &mut PgConn,
        subscription: &Subscription,
        customer: &Customer,
        proration: &ProrationResult,
        content: AdjustmentInvoiceContent,
    ) -> Result<Option<Invoice>, StoreErrorReport> {
        if content.computed.total == 0 && content.computed.invoice_lines.is_empty() {
            return Ok(None);
        }

        let invoicing_entity = match content.invoicing_entity {
            Some(ie) => ie,
            None => {
                self.store
                    .get_invoicing_entity_with_conn(
                        conn,
                        subscription.tenant_id,
                        Some(customer.invoicing_entity_id),
                    )
                    .await?
            }
        };

        let invoice_date = proration.change_date;
        let due_date = (invoice_date + chrono::Duration::days(i64::from(subscription.net_terms)))
            .and_time(NaiveTime::MIN);

        let invoice_new = InvoiceNew {
            tenant_id: subscription.tenant_id,
            customer_id: subscription.customer_id,
            subscription_id: Some(subscription.id),
            plan_version_id: Some(subscription.plan_version_id),
            invoice_type: InvoiceType::Adjustment,
            // Not a subscription period: never period-refreshed, so no cycle to pin.
            cycle_index: None,
            currency: subscription.currency.clone(),
            line_items: content.computed.invoice_lines,
            coupons: content.computed.applied_coupons,
            data_updated_at: None,
            status: InvoiceStatusEnum::Draft,
            invoice_date,
            billing_period_start: invoice_date,
            tax_inclusive: subscription.tax_inclusive,
            finalized_at: None,
            total: content.computed.total,
            amount_due: content.computed.amount_due,
            applied_credits: content.computed.applied_credits,
            promotional_credits: content.computed.promotional_credits,
            net_terms: subscription.net_terms as i32,
            subtotal: content.computed.subtotal,
            reference: None,
            purchase_order: subscription.purchase_order.clone(),
            memo: subscription.invoice_memo.clone(),
            due_at: Some(due_date),
            plan_name: Some(subscription.plan_name.clone()),
            invoice_number: "draft".to_string(),
            customer_details: customer.clone().into(),
            seller_details: invoicing_entity.into(),
            auto_advance: false,
            // Its account decides once it is issued (R-125).
            payment_status: InvoicePaymentStatus::Unpaid,
            discount: content.computed.discount,
            tax_breakdown: content.computed.tax_breakdown,
            tax_amount: content.computed.tax_amount,
            manual: false,
            invoicing_entity_id: subscription.invoicing_entity_id,
            parent_invoice_id: None,
            consolidated_into_invoice_id: None,
            annexes: vec![],
            custom_properties: serde_json::Value::Null,
        };

        let inserted_invoice = insert_invoice_tx(&self.store, conn, invoice_new).await?;

        Ok(Some(inserted_invoice))
    }
}

pub(crate) struct AddonPurchaseInvoiceResult {
    pub invoice_content: ComputedInvoiceContent,
    pub customer: Customer,
    /// The subscription before the purchase.
    pub subscription: Subscription,
}

impl Services {
    /// The adjustment invoice buying the add-ons `rows` from `on` makes, nothing written: each
    /// one's stub from the facts with its row laid over, reconciled against what was billed
    /// (R-079, R-080), taxed and its credit estimated. A change's adjustment carries no coupon,
    /// as an amendment adding the same add-on does. The quote and the completions price it here.
    pub(crate) async fn compute_addon_purchase_invoice(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        rows: &[diesel_models::subscription_add_ons::SubscriptionAddOnRowNew],
        on: NaiveDate,
        coupons: &[meteroid_domain::AppliedCouponDetailed],
    ) -> Result<AddonPurchaseInvoiceResult, StoreErrorReport> {
        let details = self
            .store
            .get_subscription_details_minimal_with_conn(conn, tenant_id, subscription_id)
            .await?;
        let subscription = details.subscription;

        let customer: Customer = diesel_models::customers::CustomerRow::find_by_id(
            conn,
            &subscription.customer_id,
            &tenant_id,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .try_into()?;

        let mut change = crate::services::facts::pending::PendingFacts {
            event_id: common_domain::ids::ScheduledEventId::new(),
            tenant_id,
            subscription_id,
            on,
            plan_window: None,
            closes_components: Vec::new(),
            opens_components: Vec::new(),
            closes_add_ons: Vec::new(),
            opens_add_ons: rows.to_vec(),
            seat_seeds: Vec::new(),
            set_seats: Vec::new(),
            scheduled_at: None,
            minimum: crate::services::facts::pending::MinimumChange::Kept,
        };
        change.plan_window = crate::services::facts::pending::amendment_cadence_window_tx(
            conn,
            tenant_id,
            subscription_id,
            on,
            Some(&change),
        )
        .await?;
        let overlay = crate::services::evaluate::load::Overlay::of(change);
        let documents = crate::services::evaluate::change::add_on_purchase(
            conn,
            tenant_id,
            subscription_id,
            &overlay,
        )
        .await?;
        let content = self
            .change_adjustment_content(
                conn,
                &subscription,
                &customer,
                on,
                &documents.bills,
                AdjustmentCoupons {
                    coupons,
                    plan: Some(subscription.plan_id),
                    add_ons: rows,
                },
            )
            .await?;

        Ok(AddonPurchaseInvoiceResult {
            invoice_content: content.computed,
            customer,
            subscription,
        })
    }

    /// The add-ons a checkout bought, recorded with the codes it was charged with: redeemed on
    /// the subscription from `on`, its invoice then priced with them as stored (R-089).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn record_checkout_add_on_purchase_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        rows: &[diesel_models::subscription_add_ons::SubscriptionAddOnRowNew],
        on: NaiveDate,
        priced: Option<AddonPurchaseInvoiceResult>,
        coupon_ids: &[common_domain::ids::CouponId],
        use_: crate::services::offers::codes::CodeUse<'_>,
    ) -> Result<Option<Invoice>, StoreErrorReport> {
        if coupon_ids.is_empty() {
            let priced = match priced {
                Some(priced) => priced,
                None => {
                    self.compute_addon_purchase_invoice(
                        conn,
                        tenant_id,
                        subscription_id,
                        rows,
                        on,
                        &[],
                    )
                    .await?
                }
            };
            return self
                .record_addon_purchase_tx(conn, tenant_id, subscription_id, rows, on, priced)
                .await;
        }
        let bought: Vec<common_domain::ids::AddOnId> =
            rows.iter().map(|row| row.add_on_id).collect();
        crate::services::offers::running::redeem_on_plan_change_tx(
            self,
            conn,
            actor,
            tenant_id,
            subscription_id,
            coupon_ids,
            &bought,
            use_,
            on,
        )
        .await?;
        let coupons = crate::services::subscriptions::plan_change::applied_coupons_of(
            conn,
            subscription_id,
            coupon_ids,
        )
        .await?;
        let repriced = self
            .compute_addon_purchase_invoice(conn, tenant_id, subscription_id, rows, on, &coupons)
            .await?;
        if let Some(priced) = priced
            && repriced.invoice_content.amount_due != priced.invoice_content.amount_due
        {
            log::warn!(
                "add-on purchase of subscription {subscription_id} charged {} but bills {} with its coupons as stored",
                priced.invoice_content.amount_due,
                repriced.invoice_content.amount_due
            );
        }
        self.record_addon_purchase_tx(conn, tenant_id, subscription_id, rows, on, repriced)
            .await
    }

    /// Writes a purchase of the add-ons `rows` from `on`, priced as `priced`: the rows, written
    /// here only, the cadence window they open, the derived state, and its adjustment invoice
    /// as a draft framed by the subscription as they leave it.
    pub(crate) async fn record_addon_purchase_tx(
        &self,
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        rows: &[diesel_models::subscription_add_ons::SubscriptionAddOnRowNew],
        on: NaiveDate,
        priced: AddonPurchaseInvoiceResult,
    ) -> Result<Option<Invoice>, StoreErrorReport> {
        // An add-on bought at a price fixes a provisional currency (R-212), in the one it was
        // priced in, its price checked there (`checkout_add_on_rows`).
        let mut money = crate::services::subscriptions::provisional::Money::default();
        for row in rows {
            match row.price_id {
                Some(price_id) => {
                    if let Some(currency) =
                        crate::services::subscriptions::provisional::entry_money_tx(
                            conn,
                            tenant_id,
                            &meteroid_domain::price_components::PriceEntry::Existing(price_id),
                        )
                        .await?
                    {
                        money.add(Some(currency));
                    }
                }
                None => money.add(None),
            }
        }
        if money.bills {
            crate::services::subscriptions::provisional::bill_tx(
                conn,
                &*self.store.hooks.credit,
                tenant_id,
                subscription_id,
                Some(&priced.subscription.currency),
            )
            .await?;
        }
        diesel_models::subscription_add_ons::SubscriptionAddOnRow::insert_batch(
            conn,
            rows.iter().collect(),
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
        crate::repositories::credit_overage::ensure_subscription_overage_priced_tx(
            conn,
            tenant_id,
            None,
            rows.iter().map(|row| (row.subscription_id, row.price_id)),
        )
        .await?;
        // Settled days after it was priced, the purchase may date its rows before what another
        // subscription of the customer invoiced since.
        crate::repositories::subscriptions::usage_attribution::settle_late_change(
            conn,
            tenant_id,
            subscription_id,
            on,
            "The add-on purchase",
        )
        .await?;
        crate::services::facts::pending::record_amendment_cadence_tx(
            conn,
            tenant_id,
            subscription_id,
            on,
        )
        .await?;
        self.derive_state_tx(
            conn,
            &Actor::System,
            tenant_id,
            subscription_id,
            crate::services::evaluate::bill::midnight(on),
        )
        .await?;
        self.emit_subscription_updated_tx(
            conn,
            tenant_id,
            subscription_id,
            meteroid_domain::outbox_event::SubscriptionUpdateType::Amended,
        )
        .await?;
        let subscription = self
            .store
            .get_subscription_details_minimal_with_conn(conn, tenant_id, subscription_id)
            .await?
            .subscription;
        // Still provisional, the purchase bills nothing: no document (R-212).
        if subscription.currency_provisional {
            return Ok(None);
        }
        let frame = crate::services::evaluate::change::adjustment_dated(&subscription, on);
        self.create_adjustment_invoice_from_content(
            conn,
            &subscription,
            &priced.customer,
            &frame,
            AdjustmentInvoiceContent {
                computed: priced.invoice_content,
                invoicing_entity: None,
            },
        )
        .await
    }
}

pub(crate) struct AdjustmentInvoiceContent {
    pub computed: ComputedInvoiceContent,
    pub invoicing_entity: Option<meteroid_domain::InvoicingEntity>,
}

/// Whether the subscription's cancellation was requested after the day it ends.
fn backdated_cancellation(
    endings: &[diesel_models::subscription_facts::SubscriptionEndingRow],
) -> bool {
    endings
        .iter()
        .any(diesel_models::subscription_facts::SubscriptionEndingRow::is_backdated_cancellation)
}

#[cfg(test)]
mod proration_invoice_lines_tests {
    use super::*;
    use common_domain::ids::BaseId;
    use rust_decimal_macros::dec;

    fn proration_line(
        amount_cents: i64,
        quantity: Option<Decimal>,
        billed: bool,
    ) -> ProrationLineItem {
        ProrationLineItem {
            period_end: None,
            name: "Component".to_string(),
            amount_cents,
            full_period_amount_cents: amount_cents,
            is_credit: amount_cents < 0,
            is_prorated: true,
            quantity,
            unit_price: None,
            product_id: None,
            price_component_id: None,
            net_key: None,
            sub_component_id: billed.then(common_domain::ids::SubscriptionPriceComponentId::new),
            sub_add_on_id: None,
            charge_type: None,
            pack: None,
        }
    }

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2025, 1, d).unwrap()
    }

    #[test]
    fn multi_instance_charge_shows_count_and_effective_rate() {
        // 3 instances, prorated charge of 9600 cents → "3 × 32.00" (reconciles).
        let lines = [proration_line(9_600, Some(dec!(3)), true)];
        let out = proration_lines_to_invoice_lines(&lines, day(16), day(31), 2);
        let l = &out[0];
        assert_eq!(l.amount_subtotal, 9_600);
        assert_eq!(
            l.quantity,
            Some(dec!(3)),
            "shows the real instance count, not 1"
        );
        assert_eq!(
            (l.quantity.unwrap() * l.unit_price.unwrap()).round_dp(2),
            dec!(96.00),
            "qty × unit_price reconciles to the line total"
        );
        assert_eq!(l.end_date, day(31), "prorated line runs to period end");
    }

    #[test]
    fn multi_instance_charge_with_repeating_rate_reconciles() {
        // 6400 / 3 = 21.333…; quantity stays the integer 3, amount is authoritative.
        let lines = [proration_line(6_400, Some(dec!(3)), true)];
        let out = proration_lines_to_invoice_lines(&lines, day(16), day(31), 2);
        let l = &out[0];
        assert_eq!(l.amount_subtotal, 6_400);
        assert_eq!(l.quantity, Some(dec!(3)));
        assert_eq!(
            (l.quantity.unwrap() * l.unit_price.unwrap()).round_dp(2),
            dec!(64.00)
        );
    }

    #[test]
    fn single_unit_tracked_charge_is_one_times_total() {
        // Flat component (no count) but tracked → 1 × total.
        let lines = [proration_line(3_780, None, true)];
        let out = proration_lines_to_invoice_lines(&lines, day(16), day(31), 2);
        let l = &out[0];
        assert_eq!(l.quantity, Some(dec!(1)));
        assert_eq!(l.unit_price, Some(dec!(37.80)));
    }

    #[test]
    fn credit_line_carries_no_quantity_or_unit_price() {
        let lines = [proration_line(-2_500, Some(dec!(5)), true)];
        let out = proration_lines_to_invoice_lines(&lines, day(16), day(31), 2);
        let l = &out[0];
        assert_eq!(l.amount_subtotal, -2_500);
        assert_eq!(l.quantity, None);
        assert_eq!(l.unit_price, None);
    }

    #[test]
    fn untracked_charge_without_quantity_is_blank() {
        // Not billed and no quantity (e.g. a matched-component charge) → blank qty/unit.
        let lines = [proration_line(5_000, None, false)];
        let out = proration_lines_to_invoice_lines(&lines, day(16), day(31), 2);
        let l = &out[0];
        assert_eq!(l.quantity, None);
        assert_eq!(l.unit_price, None);
    }
}
