use common_domain::rbac::{ResolvedPermissions, RolePermissions};
use common_grpc::meteroid::common::v1::{Pagination, PaginationResponse};
use tonic::{Request, Status};

pub mod uuid_gen {

    pub fn v7() -> uuid::Uuid {
        uuid::Uuid::from_bytes(*uuid::Uuid::now_v7().as_bytes())
    }
}

/// An IANA timezone name sent as `timezone`, refused when unknown.
pub fn timezone_from_proto(
    name: Option<String>,
) -> Result<Option<common_domain::timezone::Timezone>, Status> {
    name.map(|name| {
        name.parse()
            .map_err(|error| Status::invalid_argument(format!("timezone: {error}")))
    })
    .transpose()
}

/// A patch's timezone move: `None` leaves it, `Some(None)` cancels the pending one.
pub fn timezone_change_from_proto(
    change: Option<meteroid_grpc::meteroid::api::customers::v1::update_customer::TimezoneChange>,
) -> Result<Option<Option<meteroid_domain::TimezoneChangeRequest>>, Status> {
    use meteroid_grpc::meteroid::api::customers::v1::update_customer::TimezoneChange;
    match change {
        None => Ok(None),
        Some(TimezoneChange::CancelTimezoneChange(true)) => Ok(Some(None)),
        Some(TimezoneChange::CancelTimezoneChange(false)) => Ok(None),
        Some(TimezoneChange::ScheduleTimezoneChange(change)) => {
            let timezone = change
                .timezone
                .parse()
                .map_err(|error| Status::invalid_argument(format!("timezone: {error}")))?;
            let effective_on = change
                .effective_on
                .map(|day| {
                    chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").map_err(|_| {
                        Status::invalid_argument("effective_on: expected a YYYY-MM-DD date")
                    })
                })
                .transpose()?;
            Ok(Some(Some(meteroid_domain::TimezoneChangeRequest {
                timezone,
                effective_on,
            })))
        }
    }
}

/// Most explicit ids a bulk call takes; the web client sends page selections of 200 at most.
pub const MAX_BULK_IDS: usize = 1000;

pub fn check_bulk_ids(field: &str, len: usize) -> Result<(), Status> {
    if len > MAX_BULK_IDS {
        return Err(Status::invalid_argument(format!(
            "too many {field}: {len} (max {MAX_BULK_IDS})"
        )));
    }
    Ok(())
}

pub fn parse_uuid(uuid: &str, resource_name: &str) -> Result<uuid::Uuid, Status> {
    uuid::Uuid::parse_str(uuid).map_err(|e| {
        Status::invalid_argument(format!("Failed to parse UUID at {resource_name}: {e}"))
    })
}

#[macro_export]
macro_rules! parse_uuid {
    ($uuid:expr) => {
        $crate::utils::parse_uuid(&$uuid, stringify!($uuid))
    };
}

// let's do a parse_uuid_opt
pub fn parse_uuid_opt(
    uuid: &Option<String>,
    resource_name: &str,
) -> Result<Option<uuid::Uuid>, Status> {
    match uuid {
        Some(uuid_str) if !uuid_str.is_empty() => {
            uuid::Uuid::parse_str(uuid_str).map(Some).map_err(|e| {
                Status::invalid_argument(format!("Failed to parse UUID at {resource_name}: {e}"))
            })
        }
        _ => Ok(None),
    }
}

/// The caller's permissions as the auth middleware resolved them, for in-handler data
/// scoping. Anything unresolved gets no permission.
pub fn caller_permissions<T>(request: &Request<T>) -> RolePermissions {
    request
        .extensions()
        .get::<ResolvedPermissions>()
        .map(|ResolvedPermissions(permissions)| permissions.clone())
        .unwrap_or_else(RolePermissions::none)
}

pub trait PaginationExt {
    #[allow(clippy::wrong_self_convention)]
    fn into_response(
        &self,
        total_pages: u32,
        total_items: u64,
        total_is_lower_bound: bool,
    ) -> Option<PaginationResponse>;

    #[allow(clippy::wrong_self_convention)]
    fn into_domain(&self) -> meteroid_domain::PaginationRequest;
}

impl PaginationExt for Option<Pagination> {
    fn into_response(
        &self,
        total_pages: u32,
        total_items: u64,
        total_is_lower_bound: bool,
    ) -> Option<PaginationResponse> {
        self.as_ref().map(|p| PaginationResponse {
            page: p.page,
            per_page: p.per_page.unwrap_or(10),
            total_items: total_items as u32,
            total_pages,
            total_is_lower_bound,
        })
    }

    fn into_domain(&self) -> meteroid_domain::PaginationRequest {
        meteroid_domain::PaginationRequest {
            page: self.as_ref().map_or(0, |p| p.page),
            per_page: self.as_ref().and_then(|p| p.per_page),
            exact_total: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::timezone_change_from_proto;
    use meteroid_grpc::meteroid::api::customers::v1::update_customer::TimezoneChange;

    #[test]
    fn only_a_true_cancel_cancels_the_pending_move() {
        assert_eq!(
            timezone_change_from_proto(Some(TimezoneChange::CancelTimezoneChange(true))).unwrap(),
            Some(None)
        );
        assert_eq!(
            timezone_change_from_proto(Some(TimezoneChange::CancelTimezoneChange(false))).unwrap(),
            None
        );
    }
}
