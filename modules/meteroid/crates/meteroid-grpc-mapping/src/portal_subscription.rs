//! A subscription's fees and quantities as the customer portal shows them.
use common_domain::ids::{CreditUnitId, ManagedQuantityId, SubscriptionId, TenantId};
use common_domain::timezone_history::TimezoneHistory;
use meteroid_app::conversions::ProtoConv;
use meteroid_domain::credit_units::CreditUnitsById;
use meteroid_domain::enums::SubscriptionFeeBillingPeriod;
use meteroid_domain::subscription_components::SubscriptionFee;
use meteroid_grpc::meteroid::api::prices::v1 as prices_proto;
use meteroid_grpc::meteroid::api::subscriptions::v1 as sub_proto;
use meteroid_grpc::meteroid::portal::subscription::v1::{ComponentFee, ScheduledSeats};
use meteroid_store::Store;
use meteroid_store::repositories::CreditUnitsInterface;
use tonic::Status;

use crate::wallets::portal::credit_unit_label;

fn store_status(report: error_stack::Report<meteroid_domain::errors::StoreError>) -> Status {
    meteroid_app::errors::store_status("Error reading the subscription", &report)
}

pub fn sub_billing_period_to_proto(period: &SubscriptionFeeBillingPeriod) -> i32 {
    match period {
        SubscriptionFeeBillingPeriod::OneTime => {
            sub_proto::SubscriptionFeeBillingPeriod::OneTime.into()
        }
        SubscriptionFeeBillingPeriod::Monthly => {
            sub_proto::SubscriptionFeeBillingPeriod::Monthly.into()
        }
        SubscriptionFeeBillingPeriod::Quarterly => {
            sub_proto::SubscriptionFeeBillingPeriod::Quarterly.into()
        }
        SubscriptionFeeBillingPeriod::Semiannual => {
            sub_proto::SubscriptionFeeBillingPeriod::Semiannual.into()
        }
        SubscriptionFeeBillingPeriod::Annual => {
            sub_proto::SubscriptionFeeBillingPeriod::Yearly.into()
        }
    }
}

pub fn fee_to_proto(fee: &SubscriptionFee, period: &SubscriptionFeeBillingPeriod) -> ComponentFee {
    use meteroid_domain::price_components::fixed_quantity_amount;
    let (fee_type, amount, unit) = match fee {
        SubscriptionFee::Rate { rate } => (prices_proto::FeeType::Rate, rate.to_string(), None),
        SubscriptionFee::OneTime {
            rate,
            quantity,
            model,
        } => (
            prices_proto::FeeType::OneTime,
            fixed_quantity_amount(
                *rate,
                rust_decimal::Decimal::from(*quantity),
                model.as_ref(),
            )
            .to_string(),
            None,
        ),
        SubscriptionFee::Credit { rate, quantity, .. } => (
            prices_proto::FeeType::Credit,
            (rate * rust_decimal::Decimal::from(*quantity)).to_string(),
            None,
        ),
        SubscriptionFee::Recurring {
            rate,
            quantity,
            model,
            ..
        } => (
            prices_proto::FeeType::ExtraRecurring,
            fixed_quantity_amount(
                *rate,
                rust_decimal::Decimal::from(*quantity),
                model.as_ref(),
            )
            .to_string(),
            None,
        ),
        SubscriptionFee::Capacity { rate, .. } => {
            (prices_proto::FeeType::Capacity, rate.to_string(), None)
        }
        SubscriptionFee::Slot { model, unit, .. } => (
            prices_proto::FeeType::Slot,
            model.headline_rate().to_string(),
            Some(unit.clone()),
        ),
        SubscriptionFee::Usage { .. } => (prices_proto::FeeType::Usage, String::new(), None),
    };

    ComponentFee {
        fee_type: fee_type.into(),
        amount,
        cadence: sub_billing_period_to_proto(period),
        unit,
        credit_unit: fee_credit_unit_to_proto(fee),
        credit_unit_label: None,
        credit_amount: match fee {
            SubscriptionFee::Credit {
                credit_amount,
                quantity,
                ..
            } => Some((credit_amount * rust_decimal::Decimal::from(*quantity)).to_string()),
            _ => None,
        },
    }
}

/// The credit unit a usage/capacity overage is billed at, or a credit pack's granted unit (no
/// rate: the pack itself is paid in money), same resolution the dashboard shows.
fn fee_credit_unit_to_proto(
    fee: &SubscriptionFee,
) -> Option<sub_proto::subscription_fee::FeeCreditUnit> {
    match fee {
        SubscriptionFee::Usage {
            credit_unit: Some(unit),
            ..
        }
        | SubscriptionFee::Capacity {
            credit_unit: Some(unit),
            ..
        } => Some(sub_proto::subscription_fee::FeeCreditUnit {
            credit_unit_id: unit.unit_id.as_proto(),
            code: unit.code.clone(),
            precision: u32::from(unit.precision),
            rate: Some(unit.rate.to_string()),
            name: None,
            plural_name: None,
        }),
        SubscriptionFee::Credit {
            credit_unit: Some(unit),
            ..
        } => Some(sub_proto::subscription_fee::FeeCreditUnit {
            credit_unit_id: unit.unit_id.as_proto(),
            code: unit.code.clone(),
            precision: u32::from(unit.precision),
            rate: None,
            name: None,
            plural_name: None,
        }),
        _ => None,
    }
}

pub fn label_fee_unit(fee: &mut ComponentFee, units: &CreditUnitsById) -> Result<(), Status> {
    if let Some(unit) = &fee.credit_unit {
        let id = CreditUnitId::from_proto(&unit.credit_unit_id)?;
        fee.credit_unit_label = units.get(&id).map(credit_unit_label);
    }
    Ok(())
}

/// Names each fee's credit unit as the customer reads it; its code is internal.
pub async fn label_fee_units(
    store: &Store,
    tenant_id: TenantId,
    fees: Vec<&mut ComponentFee>,
) -> Result<(), Status> {
    let ids = fees
        .iter()
        .filter_map(|fee| fee.credit_unit.as_ref())
        .map(|unit| CreditUnitId::from_proto(&unit.credit_unit_id))
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() {
        return Ok(());
    }
    let units = store
        .get_credit_units_by_ids(tenant_id, ids)
        .await
        .map_err(store_status)?;
    for fee in fees {
        label_fee_unit(fee, &units)?;
    }
    Ok(())
}

pub fn charged_period_to_proto(
    period: &meteroid_domain::subscription_changes::ChargedPeriod,
) -> sub_proto::ChargedPeriod {
    use meteroid_domain::subscription_changes::PeriodShare;
    sub_proto::ChargedPeriod {
        from: period.from.to_string(),
        until: period.until.to_string(),
        prorated: period.share == PeriodShare::Prorated,
    }
}

pub fn pack_change_to_proto(
    change: &meteroid_domain::subscription_changes::PackChange,
) -> sub_proto::PlanChangePackLine {
    use meteroid_domain::subscription_changes::PackChangeKind;
    sub_proto::PlanChangePackLine {
        name: change.name.clone(),
        kind: match change.kind {
            PackChangeKind::Charge => sub_proto::plan_change_pack_line::Kind::Charge,
            PackChangeKind::CreditRemoved => sub_proto::plan_change_pack_line::Kind::CreditRemoved,
            PackChangeKind::FeeCredit => sub_proto::plan_change_pack_line::Kind::FeeCredit,
        }
        .into(),
        amount_cents: change.amount_cents,
        credit_amount: rust_decimal::Decimal::new(
            change.credit_minor,
            u32::from(change.credit_precision),
        )
        .normalize()
        .to_string(),
        credit_unit: change.credit_unit.as_ref().map(|unit| {
            sub_proto::subscription_fee::FeeCreditUnit {
                credit_unit_id: unit.unit_id.as_proto(),
                code: unit.code.clone(),
                precision: u32::from(unit.precision),
                rate: None,
                name: None,
                plural_name: None,
            }
        }),
        promotional: change.promotional,
    }
}

/// The count the seat changes of `quantity` waiting for their day (a decrease at the period's
/// end) leave from the last of them, and that day; None when none waits.
pub async fn scheduled_seats(
    store: &Store,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    quantity: ManagedQuantityId,
    current: i64,
    timezone_history: &TimezoneHistory,
) -> Result<Option<ScheduledSeats>, Status> {
    use meteroid_store::repositories::subscriptions::slots::SubscriptionSlotsInterfaceAuto;

    let now = common_clock::now().naive_utc();
    let last = store
        .list_slot_transactions(
            tenant_id,
            subscription_id,
            Some(quantity),
            Some(meteroid_domain::SlotTransactionStatusEnum::Active),
        )
        .await
        .map_err(store_status)?
        .into_iter()
        .filter(|row| row.delta != 0 && row.invoice_id.is_none() && row.effective_at > now)
        .map(|row| row.effective_at)
        .max();
    let Some(at) = last else {
        return Ok(None);
    };
    let count = store
        .get_active_slots_value(tenant_id, subscription_id, quantity, Some(at))
        .await
        .map_err(store_status)? as i64;
    Ok((count != current).then(|| ScheduledSeats {
        count,
        effective_date: timezone_history.day_of(at.and_utc()).as_proto(),
    }))
}
