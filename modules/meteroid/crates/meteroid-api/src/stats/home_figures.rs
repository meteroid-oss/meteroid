use tonic::{Request, Response, Status};

use common_domain::rbac::Permission;
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_domain::home_stats::{
    HomeFigureValues, HomeGrain, HomeRange, HomeWindow, mrr_figures,
};
use meteroid_grpc::meteroid::api::stats::v1 as grpc;
use meteroid_grpc_mapping::shared::mapping::date::chrono_to_proto;
use meteroid_grpc_mapping::utils::caller_permissions;
use meteroid_store::repositories::home_figures::HomeFiguresInterface;
use meteroid_store::repositories::tenants::TenantInterface;

use super::{StatsServiceComponents, mapping};

pub(super) async fn home_figures(
    c: &StatsServiceComponents,
    request: Request<grpc::HomeFiguresRequest>,
) -> Result<Response<grpc::HomeFiguresResponse>, Status> {
    require_analytics(&request)?;
    let tenant_id = request.tenant()?;
    let range = home_range(request.get_ref().range());

    let reporting = c
        .store
        .get_reporting_currency_by_tenant_id(tenant_id)
        .await
        .map_err(|e| Status::internal(format!("Failed to resolve reporting currency: {e}")))?;
    let code = reporting.code;

    let today = common_domain::timezone::Timezone::UTC.day_of(common_clock::now());
    let window = HomeWindow::resolve(range, today);

    let (mrr_rows, billed_daily, ledger) = tokio::try_join!(
        c.revenue_stats.mrr_timeseries(
            tenant_id,
            window.previous_from,
            window.to,
            &[],
            false,
            code
        ),
        c.revenue_stats
            .revenue_daily(tenant_id, window.previous_from, window.to, &[], code),
        c.store.home_ledger_figures(tenant_id, &window, code),
    )
    .map_err(|e| Status::internal(format!("Failed to fetch home figures: {e}")))?;

    let mrr = mrr_figures(&window, &mrr_rows);
    let billed = window.flow(
        billed_daily
            .iter()
            .map(|point| (point.date, point.net_revenue_cents)),
    );

    Ok(Response::new(grpc::HomeFiguresResponse {
        currency: code.to_string(),
        from: Some(chrono_to_proto(window.from)),
        to: Some(chrono_to_proto(window.to)),
        previous_from: Some(chrono_to_proto(window.previous_from)),
        previous_to: Some(chrono_to_proto(window.previous_to)),
        grain: home_grain(window.grain).into(),
        buckets: window
            .buckets
            .iter()
            .copied()
            .map(chrono_to_proto)
            .collect(),
        mrr: Some(figure(mrr.mrr)),
        net_new_mrr: Some(figure(mrr.net_new)),
        net_new_breakdown: Some(mapping::mrr_breakdown_to_server(&mrr.breakdown)),
        mrr_buckets: mrr
            .buckets
            .iter()
            .map(mapping::mrr_breakdown_to_server)
            .collect(),
        usage_revenue: Some(figure(ledger.usage_revenue)),
        paying_customers: Some(figure(ledger.paying_customers)),
        cash_collected: Some(figure(ledger.cash_collected)),
        invoiced: Some(figure(ledger.invoiced)),
        billed: Some(figure(billed)),
        overdue: Some(figure(ledger.overdue)),
        overdue_invoices: ledger.overdue_invoices,
    }))
}

pub(super) fn home_range(range: grpc::HomeRange) -> HomeRange {
    match range {
        grpc::HomeRange::HomeRange7d => HomeRange::Days7,
        grpc::HomeRange::HomeRange30d => HomeRange::Days30,
        grpc::HomeRange::HomeRange90d => HomeRange::Days90,
        grpc::HomeRange::HomeRange12m => HomeRange::Months12,
    }
}

fn home_grain(grain: HomeGrain) -> grpc::HomeGrain {
    match grain {
        HomeGrain::Day => grpc::HomeGrain::Day,
        HomeGrain::Week => grpc::HomeGrain::Week,
        HomeGrain::Month => grpc::HomeGrain::Month,
    }
}

fn figure(values: HomeFigureValues) -> grpc::HomeFigure {
    grpc::HomeFigure {
        value: values.value,
        comparison: values.comparison,
        series: values.series,
    }
}

/// The revenue figures and moves are analytics, whatever route lets the call through.
pub(super) fn require_analytics<T>(request: &Request<T>) -> Result<(), Status> {
    if caller_permissions(request).contains(Permission::AnalyticsRead) {
        Ok(())
    } else {
        Err(Status::permission_denied(format!(
            "Missing permission '{}' for this operation.",
            Permission::AnalyticsRead.code()
        )))
    }
}
