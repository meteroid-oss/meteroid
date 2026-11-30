pub mod addons {
    use crate::prices::mapping::prices::PriceWrapper;
    use crate::productitems::mapping::products::{fee_structure_to_proto, fee_type_to_proto};
    use meteroid_app::conversions::{AsProtoOpt, ProtoConv};
    use meteroid_domain as domain;
    use meteroid_grpc::meteroid::api::addons::v1 as server;

    pub struct AddOnWrapper(pub server::AddOn);
    impl From<domain::add_ons::AddOn> for AddOnWrapper {
        fn from(value: domain::add_ons::AddOn) -> Self {
            let prices = value
                .prices
                .into_iter()
                .map(|p| PriceWrapper::from(p).0)
                .collect();
            let price = value.price.map(|p| PriceWrapper::from(p).0);
            Self(server::AddOn {
                id: value.id.to_string(),
                name: value.name,
                description: value.description,
                price_id: value.price_id.to_string(),
                product_id: value.product_id.to_string(),
                fee_type: value.fee_type.map(fee_type_to_proto).unwrap_or(0),
                prices,
                price,
                self_serviceable: value.self_serviceable,
                max_instances_per_subscription: value.max_instances_per_subscription,
                archived_at: value.archived_at.as_proto(),
                fee_structure: value.fee_structure.map(fee_structure_to_proto),
                created_at: value.created_at.as_proto(),
                product_icon: value.product_icon,
                product_color: value.product_color,
            })
        }
    }

    pub struct PlanVersionAddOnWrapper(pub server::PlanVersionAddOn);
    impl From<domain::plan_version_add_ons::PlanVersionAddOn> for PlanVersionAddOnWrapper {
        fn from(value: domain::plan_version_add_ons::PlanVersionAddOn) -> Self {
            Self(server::PlanVersionAddOn {
                id: value.id.to_string(),
                plan_version_id: value.plan_version_id.to_string(),
                add_on_id: value.add_on_id.to_string(),
                price_id: value.price_id.map(|p| p.to_string()),
                self_serviceable: value.self_serviceable,
                max_instances_per_subscription: value.max_instances_per_subscription,
            })
        }
    }
}
