//! Billing periods between the store and the gRPC API.
use meteroid_domain as domain;
use meteroid_grpc::meteroid::api::shared::v1 as api_shared;

pub fn from_proto(period: api_shared::BillingPeriod) -> domain::enums::BillingPeriodEnum {
    match period {
        api_shared::BillingPeriod::Monthly => domain::enums::BillingPeriodEnum::Monthly,
        api_shared::BillingPeriod::Quarterly => domain::enums::BillingPeriodEnum::Quarterly,
        api_shared::BillingPeriod::Semiannual => domain::enums::BillingPeriodEnum::Semiannual,
        api_shared::BillingPeriod::Annual => domain::enums::BillingPeriodEnum::Annual,
    }
}

pub fn to_proto(period: domain::enums::BillingPeriodEnum) -> api_shared::BillingPeriod {
    match period {
        domain::enums::BillingPeriodEnum::Monthly => api_shared::BillingPeriod::Monthly,
        domain::enums::BillingPeriodEnum::Quarterly => api_shared::BillingPeriod::Quarterly,
        domain::enums::BillingPeriodEnum::Semiannual => api_shared::BillingPeriod::Semiannual,
        domain::enums::BillingPeriodEnum::Annual => api_shared::BillingPeriod::Annual,
    }
}
