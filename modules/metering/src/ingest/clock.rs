use chrono::Duration;
use common_grpc::middleware::client::LayeredClientService;
use meteroid_grpc::meteroid::internal::v1::GetBillingClockRequest;
use meteroid_grpc::meteroid::internal::v1::internal_service_client::InternalServiceClient;
use tonic::Status;

/// How far billing's present is ahead of the wall clock. Asked of meteroid on each request, so
/// events sent right after an advance are dated on its result, only by an instance running a test
/// clock: elsewhere it is zero.
pub async fn billing_offset(
    internal_client: &InternalServiceClient<LayeredClientService>,
    test_clock: bool,
) -> Result<Duration, Status> {
    if !test_clock {
        return Ok(Duration::zero());
    }
    let clock = internal_client
        .clone()
        .get_billing_clock(GetBillingClockRequest {})
        .await?
        .into_inner();
    Ok(Duration::microseconds(clock.offset_micros))
}
