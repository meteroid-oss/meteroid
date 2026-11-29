//! The prices a request creates or reuses, between the store and the gRPC API.
use crate::billing_period;
use crate::prices::{
    cadence_from_proto, price_credit_unit_from_proto, price_credit_unit_to_proto,
    pricing_from_proto, pricing_to_proto,
};
use common_domain::ids::PriceId;
use meteroid_grpc::meteroid::api::components::v1 as api;
use meteroid_grpc::meteroid::api::prices::v1 as proto;
use meteroid_store::domain::price_components as domain;
use meteroid_store::repositories::price_components::PriceInput;
use tonic::Status;

pub fn price_entry_from_proto(entry: api::PriceEntry) -> Result<domain::PriceEntry, Status> {
    match entry.entry {
        Some(api::price_entry::Entry::ExistingPriceId(id)) => {
            let price_id = PriceId::from_proto(id)?;
            Ok(domain::PriceEntry::Existing(price_id))
        }
        Some(api::price_entry::Entry::NewPrice(pi)) => {
            let price_input = price_input_from_proto(pi)?;
            Ok(domain::PriceEntry::New(price_input))
        }
        None => Err(Status::invalid_argument(
            "price entry must specify existing_price_id or new_price",
        )),
    }
}

pub fn price_entries_from_proto(
    entries: Vec<api::PriceEntry>,
) -> Result<Vec<domain::PriceEntry>, Status> {
    entries.into_iter().map(price_entry_from_proto).collect()
}

pub fn price_entry_to_proto(entry: &domain::PriceEntry) -> api::PriceEntry {
    api::PriceEntry {
        entry: Some(match entry {
            domain::PriceEntry::Existing(id) => {
                api::price_entry::Entry::ExistingPriceId(id.as_proto())
            }
            domain::PriceEntry::New(input) => {
                api::price_entry::Entry::NewPrice(price_input_to_proto(input))
            }
        }),
    }
}

pub fn price_inputs_from_proto(inputs: Vec<api::PriceInput>) -> Result<Vec<PriceInput>, Status> {
    inputs.into_iter().map(price_input_from_proto).collect()
}

pub fn price_input_from_proto(pi: api::PriceInput) -> Result<PriceInput, Status> {
    let cadence = cadence_from_proto(pi.cadence)?;
    let pricing = pricing_from_proto(pi.pricing)?;
    Ok(PriceInput {
        cadence,
        currency: pi.currency,
        pricing,
        credit_unit: price_credit_unit_from_proto(pi.credit_unit)?,
    })
}

pub fn price_input_to_proto(input: &PriceInput) -> api::PriceInput {
    api::PriceInput {
        cadence: billing_period::to_proto(input.cadence).into(),
        currency: input.currency.clone(),
        pricing: pricing_to_proto(&input.pricing).map(input_pricing),
        credit_unit: input.credit_unit.as_ref().map(price_credit_unit_to_proto),
    }
}

/// A price's pricing as the same pricing of a price input.
fn input_pricing(pricing: proto::price::Pricing) -> api::price_input::Pricing {
    use api::price_input::Pricing as I;
    use proto::price::Pricing as P;
    match pricing {
        P::RatePricing(p) => I::RatePricing(p),
        P::SlotPricing(p) => I::SlotPricing(p),
        P::CapacityPricing(p) => I::CapacityPricing(p),
        P::UsagePricing(p) => I::UsagePricing(p),
        P::ExtraRecurringPricing(p) => I::ExtraRecurringPricing(p),
        P::OneTimePricing(p) => I::OneTimePricing(p),
        P::CreditPricing(p) => I::CreditPricing(p),
    }
}
