use tonic::{Request, Response, Status};

use common_grpc::middleware::server::auth::RequestExt;
use meteroid_domain::home_stats::{HomeMoveReason, HomeMover, HomeWindow};
use meteroid_grpc::meteroid::api::stats::v1 as grpc;
use meteroid_store::repositories::home_figures::HomeFiguresInterface;
use meteroid_store::repositories::tenants::TenantInterface;

use super::StatsServiceComponents;
use super::home_figures::{home_range, require_analytics};

const DEFAULT_LIMIT: u32 = 6;
const MAX_LIMIT: u32 = 10;

pub(super) async fn home_movers(
    c: &StatsServiceComponents,
    request: Request<grpc::HomeMoversRequest>,
) -> Result<Response<grpc::HomeMoversResponse>, Status> {
    require_analytics(&request)?;
    let tenant_id = request.tenant()?;
    let req = request.into_inner();
    let range = home_range(req.range());
    let limit = match req.limit {
        0 => DEFAULT_LIMIT,
        limit => limit.min(MAX_LIMIT),
    };

    let reporting = c
        .store
        .get_reporting_currency_by_tenant_id(tenant_id)
        .await
        .map_err(|e| Status::internal(format!("Failed to resolve reporting currency: {e}")))?;
    let code = reporting.code;

    let today = common_domain::timezone::Timezone::UTC.day_of(common_clock::now());
    let window = HomeWindow::resolve(range, today);

    let movers = c
        .store
        .home_movers(tenant_id, &window, limit as usize, code)
        .await
        .map_err(|e| Status::internal(format!("Failed to fetch home movers: {e}")))?;

    Ok(Response::new(grpc::HomeMoversResponse {
        currency: code.to_string(),
        gains: movers.gains.into_iter().map(mover).collect(),
        losses: movers.losses.into_iter().map(mover).collect(),
    }))
}

fn mover(mover: HomeMover) -> grpc::HomeMover {
    grpc::HomeMover {
        customer_id: mover.customer_id.to_string(),
        customer_name: mover.customer_name,
        change: mover.change,
        reason: reason(mover.reason).into(),
        plan_name: mover.plan_name,
        trend: mover.trend,
    }
}

fn reason(reason: HomeMoveReason) -> grpc::HomeMoveReason {
    match reason {
        HomeMoveReason::New => grpc::HomeMoveReason::New,
        HomeMoveReason::Reactivation => grpc::HomeMoveReason::Reactivation,
        HomeMoveReason::Upgrade => grpc::HomeMoveReason::Upgrade,
        HomeMoveReason::Downgrade => grpc::HomeMoveReason::Downgrade,
        HomeMoveReason::Expansion => grpc::HomeMoveReason::Expansion,
        HomeMoveReason::Contraction => grpc::HomeMoveReason::Contraction,
        HomeMoveReason::Churn => grpc::HomeMoveReason::Churn,
    }
}
