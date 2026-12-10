//! Tax types and pure helpers: what a tax engine is asked and answers, how tax is rounded, and
//! which VAT numbers are well formed or VIES can verify. No network: the engines that call
//! out live in `meteroid-tax`.

pub mod model;

pub use model::*;
pub mod apply;
pub use apply::{
    LineToTax, TaxToApply, apply_taxes, effective_rate, largest_remainder, round_to_minor,
};
pub mod validation;
pub mod vies;
