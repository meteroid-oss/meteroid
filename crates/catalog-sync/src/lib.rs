//! Catalog as code: a tenant's resource types, products, the metrics its features count, features,
//! their default rows and custom properties, written from a file through API v2. Plans, add-ons and
//! overrides stay in the product.

pub mod catalog;
pub mod sync;

pub use catalog::Catalog;
pub use sync::{Client, Plan, apply, plan};
