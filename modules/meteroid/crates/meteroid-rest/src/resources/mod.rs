//! API v1 published no resource route at v2.3.3, and is frozen there: resource types and a
//! customer's resources are API v2's (`crate::v2::resource_types`, `crate::v2::customers`). What
//! stays is the error v1's entitlement writes answer a resource refusal with.
pub(crate) mod error;
