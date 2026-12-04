//! What a quote adds up to, for display: its amounts by cadence and the first invoice of the
//! subscription it converts to.

use common_domain::ids::TenantId;
use common_utils::decimals::ToSubunit;
use error_stack::Report;
use rust_decimal::Decimal;

use crate::repositories::customers::CustomersInterface;
use crate::repositories::invoicing_entities::InvoicingEntityInterface;
use crate::repositories::plans::PlansInterface;
use crate::services::ServicesEdge;
use crate::services::subscriptions::utils::{fee_period_total_cents, scale_fee};
use meteroid_domain::StoreResult;
use meteroid_domain::constants::Currencies;
use meteroid_domain::errors::StoreError;
use meteroid_domain::quote_document::QuoteDocument;
use meteroid_domain::quote_minimums::{QuoteMinimum, QuoteMinimumNew};
use meteroid_domain::quotes::{
    DetailedQuote, Quote, QuoteAddOn, QuoteCoupon, QuotePriceComponent, QuoteRecurringTotal,
    QuoteTotals, UnsavedQuote,
};
use meteroid_domain::{SubscriptionFee, SubscriptionFeeBillingPeriod};

impl ServicesEdge {
    /// A stored quote's totals, with the contract value kept since its last write (R-165).
    pub async fn quote_totals(
        &self,
        tenant_id: TenantId,
        quote: &DetailedQuote,
    ) -> StoreResult<QuoteTotals> {
        self.totals(tenant_id, quote, false).await
    }

    async fn totals(
        &self,
        tenant_id: TenantId,
        quote: &DetailedQuote,
        live: bool,
    ) -> StoreResult<QuoteTotals> {
        let original = quote;
        let started = quote.at_start();
        let quote = &started;
        let mut conn = self.store.get_conn().await?;
        // The subscription bills in its plan's currency.
        let currency = self
            .store
            .get_plan_by_version_id_with_conn(&mut conn, quote.quote.plan_version_id, tenant_id)
            .await?
            .version
            .ok_or_else(|| {
                Report::new(StoreError::ValueNotFound(
                    "Plan version not found".to_string(),
                ))
            })?
            .currency;
        let precision = Currencies::resolve_currency_precision(&currency).ok_or_else(|| {
            Report::new(StoreError::InvalidArgument(format!(
                "Unknown currency {currency}"
            )))
        })?;
        let (recurring, has_usage) = recurring_totals(&totals_lines(quote), precision);

        let stored = if live {
            None
        } else {
            crate::services::quote_value::stored_contract_value(
                &mut conn,
                tenant_id,
                quote.quote.id,
            )
            .await?
        };
        drop(conn);
        let contract = match stored {
            Some(contract) => Some(contract),
            None => match self.quote_contract_value(tenant_id, original).await {
                Ok(contract) => Some(contract),
                Err(error) => {
                    log::warn!(
                        "no contract value for quote {:?}: {error:?}",
                        quote.quote.id
                    );
                    None
                }
            },
        };

        Ok(QuoteTotals {
            currency,
            recurring: recurring
                .into_iter()
                .map(|(period, amount, list_amount)| QuoteRecurringTotal {
                    period,
                    amount: major(amount, precision),
                    list_amount: major(list_amount, precision),
                })
                .collect(),
            has_usage,
            first_invoice_subtotal: contract.as_ref().and_then(|c| c.first_invoice),
            first_invoice_on: contract.as_ref().and_then(|c| c.first_invoice_on),
            contract,
        })
    }

    /// The totals of an editor's quote, as they would read once it is stored, and the quote they
    /// value. Writes nothing.
    pub async fn unsaved_quote_totals(
        &self,
        tenant_id: TenantId,
        unsaved: UnsavedQuote,
    ) -> StoreResult<(QuoteTotals, DetailedQuote)> {
        let (
            customer,
            invoicing_entity,
            (schedule, feature_names, milestones),
            offer,
            (coupons, coupon_details),
        ) = {
            let mut conn = self.store.get_conn().await?;
            // Unsaved, the offer reads as it is now; saved, a published quote freezes it (R-187).
            let offer = match unsaved.quote.offer {
                Some(ask) => Some(
                    crate::services::quotes::live_offer_view_tx(
                        &mut conn,
                        tenant_id,
                        ask,
                        unsaved.quote.plan_version_id,
                        &unsaved.quote.currency,
                    )
                    .await?,
                ),
                None => None,
            };
            // Unless the editor sends one, a draft edited keeps the schedule saved with it.
            let schedule = match unsaved.schedule.clone() {
                Some(schedule) => schedule,
                None => meteroid_domain::quotes::QuoteSchedule {
                    phases: crate::services::plan_phases::quote_phases_tx(
                        &mut conn,
                        tenant_id,
                        unsaved.quote.id,
                    )
                    .await?,
                    term: diesel_models::trial_offers::QuoteTermRow::find(
                        &mut conn,
                        tenant_id,
                        unsaved.quote.id,
                    )
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?
                    .as_ref()
                    .map(meteroid_domain::subscription_phases::QuoteTerm::from_row),
                },
            };
            let milestones = match unsaved.milestones.clone() {
                Some(milestones) => milestones,
                None => {
                    crate::services::contract_milestones::quote_milestones_tx(
                        &mut conn,
                        tenant_id,
                        unsaved.quote.id,
                    )
                    .await?
                }
            };
            let customer = self
                .store
                .find_customer_by_id_with_conn(&mut conn, unsaved.quote.customer_id, tenant_id)
                .await?;
            let invoicing_entity = self
                .store
                .get_invoicing_entity_with_conn(
                    &mut conn,
                    tenant_id,
                    Some(customer.invoicing_entity_id),
                )
                .await?;
            let feature_names = meteroid_domain::quotes::promoted_feature_names_tx(
                &mut conn,
                tenant_id,
                &schedule.phases,
            )
            .await?;
            // Display-only: the totals apply coupons by id.
            let coupons = crate::services::quotes::unsaved_quote_coupons_tx(
                &mut conn,
                tenant_id,
                &unsaved.quote.currency,
                unsaved
                    .coupons
                    .into_iter()
                    .map(QuoteCoupon::unsaved)
                    .collect(),
            )
            .await?;
            (
                customer,
                invoicing_entity,
                (schedule, feature_names, milestones),
                offer,
                coupons,
            )
        };
        let quote_id = unsaved.quote.id;
        let quote = DetailedQuote {
            quote: Quote::unsaved(unsaved.quote),
            customer,
            invoicing_entity,
            components: unsaved
                .components
                .into_iter()
                .map(QuotePriceComponent::unsaved)
                .collect(),
            add_ons: unsaved
                .add_ons
                .into_iter()
                .map(QuoteAddOn::unsaved)
                .collect(),
            coupons,
            coupon_details,
            signatures: vec![],
            // Entitlements carry no price: the totals never read them.
            entitlements: vec![],
            minimum: unsaved.minimum.map(|(amount_subunit, scope)| {
                QuoteMinimum::from(QuoteMinimumNew {
                    quote_id,
                    amount_subunit,
                    scope,
                })
            }),
            phases: schedule.phases,
            trial_plan_name: None,
            term: schedule.term,
            conversion_failure: None,
            feature_names,
            milestones,
            offer,
            volume_agreement: None,
        };
        let totals = self.totals(tenant_id, &quote, true).await?;
        Ok((totals, quote))
    }
}

/// What a published document adds up to by cadence, and whether a line bills usage: computed
/// from the document alone, so it reads the same as when it was published.
pub fn document_totals(document: &QuoteDocument) -> StoreResult<(Vec<QuoteRecurringTotal>, bool)> {
    let precision =
        Currencies::resolve_currency_precision(&document.currency).ok_or_else(|| {
            Report::new(StoreError::InvalidArgument(format!(
                "Unknown currency {}",
                document.currency
            )))
        })?;
    let lines: Vec<TotalsLine<'_>> = document
        .lines
        .iter()
        .map(|line| TotalsLine {
            period: line.period,
            fee: &line.fee,
            list_fee: line.list_fee.as_ref(),
            quantity: line.quantity.unwrap_or(1),
        })
        .collect();
    let (recurring, has_usage) = recurring_totals(&lines, precision);
    Ok((
        recurring
            .into_iter()
            .map(|(period, amount, list_amount)| QuoteRecurringTotal {
                period,
                amount: major(amount, precision),
                list_amount: major(list_amount, precision),
            })
            .collect(),
        has_usage,
    ))
}

fn major(subunits: i64, precision: u8) -> Decimal {
    Decimal::new(subunits, u32::from(precision))
}

struct TotalsLine<'a> {
    period: SubscriptionFeeBillingPeriod,
    fee: &'a SubscriptionFee,
    list_fee: Option<&'a SubscriptionFee>,
    quantity: i32,
}

fn totals_lines(quote: &DetailedQuote) -> Vec<TotalsLine<'_>> {
    quote
        .components
        .iter()
        .map(|c| TotalsLine {
            period: c.period,
            fee: &c.fee,
            list_fee: c.list_fee.as_ref(),
            quantity: 1,
        })
        .chain(quote.add_ons.iter().map(|a| TotalsLine {
            period: a.period,
            fee: &a.fee,
            list_fee: a.list_fee.as_ref(),
            quantity: a.quantity,
        }))
        .collect()
}

/// What one billing of the fee charges up front, in subunits, and whether it is charged once.
/// `None` for a fee billed on consumption only.
fn billed(fee: &SubscriptionFee, quantity: i32, precision: u8) -> Option<(i64, bool)> {
    let rounded = |amount: Decimal| amount.to_subunit_opt(precision).unwrap_or(0);
    match scale_fee(fee, quantity) {
        SubscriptionFee::Usage { .. } => None,
        SubscriptionFee::OneTime {
            rate,
            quantity,
            model,
        } => Some((
            meteroid_domain::price_components::fixed_quantity_minor(
                rate,
                Decimal::from(quantity),
                model.as_ref(),
                precision,
            ),
            true,
        )),
        SubscriptionFee::Credit {
            rate,
            quantity,
            once: true,
            ..
        } => Some((rounded(rate * Decimal::from(quantity)), true)),
        // Rounded once on the seats' total, as the invoice prices it.
        SubscriptionFee::Slot {
            model,
            initial_slots,
            ..
        } => Some((
            model
                .price(Decimal::from(initial_slots), precision)
                .ok()
                .map(|line| line.total)
                .unwrap_or(0),
            false,
        )),
        recurring => Some((fee_period_total_cents(&recurring, precision), false)),
    }
}

fn bills_usage(fee: &SubscriptionFee) -> bool {
    match fee {
        SubscriptionFee::Usage { .. } => true,
        SubscriptionFee::Capacity { overage_rate, .. } => *overage_rate > Decimal::ZERO,
        _ => false,
    }
}

/// `(period, amount, list amount)` in subunits by cadence, shortest first and one-time charges
/// last, and whether some line bills consumption.
fn recurring_totals(
    lines: &[TotalsLine<'_>],
    precision: u8,
) -> (Vec<(SubscriptionFeeBillingPeriod, i64, i64)>, bool) {
    let mut totals: Vec<(SubscriptionFeeBillingPeriod, i64, i64)> = vec![];
    let mut has_usage = false;
    for line in lines {
        has_usage |= bills_usage(line.fee);
        let Some((amount, once)) = billed(line.fee, line.quantity, precision) else {
            continue;
        };
        let list = line
            .list_fee
            .and_then(|fee| billed(fee, line.quantity, precision))
            .map_or(amount, |(list, _)| list);
        let period = if once {
            SubscriptionFeeBillingPeriod::OneTime
        } else {
            line.period
        };
        match totals.iter_mut().find(|(p, ..)| *p == period) {
            Some((_, total, total_list)) => {
                *total += amount;
                *total_list += list;
            }
            None => totals.push((period, amount, list)),
        }
    }
    totals.sort_by_key(|(period, ..)| period.as_months());
    (totals, has_usage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::{BaseId, BillableMetricId};
    use meteroid_domain::enums::BillingType;
    use rust_decimal_macros::dec;

    fn line<'a>(
        period: SubscriptionFeeBillingPeriod,
        fee: &'a SubscriptionFee,
        list_fee: Option<&'a SubscriptionFee>,
        quantity: i32,
    ) -> TotalsLine<'a> {
        TotalsLine {
            period,
            fee,
            list_fee,
            quantity,
        }
    }

    #[test]
    fn a_discounted_line_keeps_its_list_amount() {
        let fee = SubscriptionFee::Rate { rate: dec!(80) };
        let list = SubscriptionFee::Rate { rate: dec!(100) };
        let (totals, has_usage) = recurring_totals(
            &[line(
                SubscriptionFeeBillingPeriod::Monthly,
                &fee,
                Some(&list),
                1,
            )],
            2,
        );
        assert_eq!(
            totals,
            vec![(SubscriptionFeeBillingPeriod::Monthly, 8000, 10000)]
        );
        assert!(!has_usage);
    }

    #[test]
    fn slots_bill_their_seat_count() {
        let fee = SubscriptionFee::Slot {
            unit: "seat".to_string(),
            quantity_id: None,
            model: meteroid_domain::price_components::RatingModel::PerUnit { rate: dec!(12.50) },
            min_slots: None,
            max_slots: None,
            initial_slots: 5,
        };
        let (totals, _) = recurring_totals(
            &[line(SubscriptionFeeBillingPeriod::Monthly, &fee, None, 1)],
            2,
        );
        assert_eq!(
            totals,
            vec![(SubscriptionFeeBillingPeriod::Monthly, 6250, 6250)]
        );
    }

    #[test]
    fn an_add_on_bills_its_quantity() {
        let fee = SubscriptionFee::Rate { rate: dec!(15) };
        let list = SubscriptionFee::Rate { rate: dec!(20) };
        let (totals, _) = recurring_totals(
            &[line(
                SubscriptionFeeBillingPeriod::Monthly,
                &fee,
                Some(&list),
                3,
            )],
            2,
        );
        assert_eq!(
            totals,
            vec![(SubscriptionFeeBillingPeriod::Monthly, 4500, 6000)]
        );
    }

    #[test]
    fn usage_is_left_out_and_flagged() {
        let usage = SubscriptionFee::Usage {
            metric_id: BillableMetricId::new(),
            model: meteroid_domain::UsagePricingModel::PerUnit { rate: dec!(0.01) },
            credit_unit: None,
        };
        let rate = SubscriptionFee::Rate { rate: dec!(10) };
        let (totals, has_usage) = recurring_totals(
            &[
                line(SubscriptionFeeBillingPeriod::Monthly, &usage, None, 1),
                line(SubscriptionFeeBillingPeriod::Monthly, &rate, None, 1),
            ],
            2,
        );
        assert_eq!(
            totals,
            vec![(SubscriptionFeeBillingPeriod::Monthly, 1000, 1000)]
        );
        assert!(has_usage);
    }

    #[test]
    fn each_cadence_has_its_total_and_one_time_charges_come_last() {
        let annual = SubscriptionFee::Rate { rate: dec!(1200) };
        let setup = SubscriptionFee::OneTime {
            rate: dec!(500),
            quantity: 2,
            model: None,
        };
        let monthly = SubscriptionFee::Recurring {
            rate: dec!(30),
            quantity: 2,
            billing_type: BillingType::Advance,
            model: None,
        };
        let more_monthly = SubscriptionFee::Rate { rate: dec!(40) };
        let (totals, _) = recurring_totals(
            &[
                line(SubscriptionFeeBillingPeriod::Annual, &annual, None, 1),
                line(SubscriptionFeeBillingPeriod::OneTime, &setup, None, 1),
                line(SubscriptionFeeBillingPeriod::Monthly, &monthly, None, 1),
                line(
                    SubscriptionFeeBillingPeriod::Monthly,
                    &more_monthly,
                    None,
                    1,
                ),
            ],
            2,
        );
        assert_eq!(
            totals,
            vec![
                (SubscriptionFeeBillingPeriod::Monthly, 10000, 10000),
                (SubscriptionFeeBillingPeriod::Annual, 120000, 120000),
                (SubscriptionFeeBillingPeriod::OneTime, 100000, 100000),
            ]
        );
    }

    #[test]
    fn seats_round_once_on_their_total() {
        let fee = SubscriptionFee::Slot {
            unit: "seat".to_string(),
            quantity_id: None,
            model: meteroid_domain::price_components::RatingModel::PerUnit { rate: dec!(0.125) },
            min_slots: None,
            max_slots: None,
            initial_slots: 1000,
        };
        let (totals, _) = recurring_totals(
            &[line(SubscriptionFeeBillingPeriod::Monthly, &fee, None, 1)],
            2,
        );
        assert_eq!(
            totals,
            vec![(SubscriptionFeeBillingPeriod::Monthly, 12500, 12500)]
        );
    }
}
