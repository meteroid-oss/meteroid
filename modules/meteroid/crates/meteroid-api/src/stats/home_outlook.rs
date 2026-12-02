use tonic::{Request, Response, Status};

use common_grpc::middleware::server::auth::RequestExt;
use meteroid_app::features::{gate_open_for_tenant, gates};
use meteroid_domain::home_outlook::{HomeOutlook, OutlookCustomer, OutlookDay, OutlookRow};
use meteroid_domain::home_rows::HomeRows;
use meteroid_grpc::meteroid::api::stats::v1 as grpc;
use meteroid_grpc::meteroid::api::stats::v1::home_outlook_response as outlook;
use meteroid_grpc_mapping::shared::mapping::date::chrono_to_proto;
use meteroid_grpc_mapping::utils::caller_permissions;

use super::StatsServiceComponents;

/// Open to every member: each row is read only for the members who can read its data.
pub(super) async fn home_outlook(
    c: &StatsServiceComponents,
    request: Request<grpc::HomeOutlookRequest>,
) -> Result<Response<grpc::HomeOutlookResponse>, Status> {
    let tenant_id = request.tenant()?;
    let rows = HomeRows::<OutlookRow>::readable_with(&caller_permissions(&request));

    // Renewals not dated by a contract term count under retention, as the renewals list does.
    let period_sources = if rows.any(&[OutlookRow::Renewals, OutlookRow::Ending]) {
        gate_open_for_tenant(
            c.feature_resolver.as_ref(),
            &c.store,
            tenant_id,
            gates::RETENTION,
        )
        .await
        .map_err(|e| Status::internal(format!("Failed to resolve the retention gate: {e}")))?
    } else {
        false
    };

    let home = c
        .services
        .home_outlook(tenant_id, &rows, period_sources)
        .await
        .map_err(|e| Status::internal(format!("Failed to fetch the next 30 days: {e}")))?;

    Ok(Response::new(to_response(home, &rows)))
}

fn to_response(home: HomeOutlook, rows: &HomeRows<OutlookRow>) -> grpc::HomeOutlookResponse {
    let HomeOutlook {
        currency,
        from,
        to,
        invoicing,
        renewals,
        ending,
        plan_changes,
        trials_converting,
        commitments,
        discounts_ending,
    } = home;

    grpc::HomeOutlookResponse {
        currency,
        from: Some(chrono_to_proto(from)),
        to: Some(chrono_to_proto(to)),
        invoicing: invoicing.map(|invoicing| outlook::ScheduledInvoicing {
            total: invoicing.total,
            days: invoicing.days.into_iter().map(day).collect(),
        }),
        renewals: renewals.map(|renewals| outlook::Renewals {
            subscriptions: renewals.subscriptions,
            arr: renewals.arr,
            with_price_change: renewals.with_price_change,
        }),
        ending: ending.map(|ending| outlook::Ending {
            subscriptions: ending.subscriptions,
            mrr: ending.mrr,
            customers: ending.customers.into_iter().map(customer).collect(),
        }),
        plan_changes: plan_changes.map(|plan_changes| outlook::PlanChanges {
            subscriptions: plan_changes.subscriptions,
            mrr_change: plan_changes.mrr_change,
        }),
        trials_converting: trials_converting.map(|trials| outlook::TrialsConverting {
            subscriptions: trials.subscriptions,
            mrr: trials.mrr,
        }),
        commitments: commitments.map(|commitments| outlook::Commitments {
            credit_grants: commitments.credit_grants,
            granted: commitments.granted,
            remaining: commitments.remaining,
            minimums_ending: commitments.minimums_ending,
            customers: commitments.customers.into_iter().map(customer).collect(),
        }),
        discounts_ending: discounts_ending.map(|discounts| outlook::DiscountsEnding {
            subscriptions: discounts.subscriptions,
            mrr_increase: discounts.mrr_increase,
        }),
        withheld: rows
            .withheld()
            .into_iter()
            .map(|row| outlook_row_to_server(row) as i32)
            .collect(),
    }
}

fn outlook_row_to_server(row: OutlookRow) -> grpc::HomeOutlookRowKey {
    match row {
        OutlookRow::Invoicing => grpc::HomeOutlookRowKey::Invoicing,
        OutlookRow::Renewals => grpc::HomeOutlookRowKey::Renewals,
        OutlookRow::Ending => grpc::HomeOutlookRowKey::Ending,
        OutlookRow::PlanChanges => grpc::HomeOutlookRowKey::PlanChanges,
        OutlookRow::TrialsConverting => grpc::HomeOutlookRowKey::TrialsConverting,
        OutlookRow::Commitments => grpc::HomeOutlookRowKey::Commitments,
        OutlookRow::DiscountsEnding => grpc::HomeOutlookRowKey::DiscountsEnding,
    }
}

fn day(day: OutlookDay) -> outlook::Day {
    outlook::Day {
        date: Some(chrono_to_proto(day.date)),
        amount: day.amount,
        subscriptions: day.subscriptions,
        top_customer: day.top_customer.map(customer),
    }
}

fn customer(customer: OutlookCustomer) -> outlook::Customer {
    outlook::Customer {
        id: customer.id.as_proto(),
        name: customer.name,
        amount: customer.amount,
    }
}
