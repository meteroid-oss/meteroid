pub mod products {
    use crate::billablemetrics::mapping::metric::unit_label_to_server;
    use crate::prices::mapping::prices::PriceWrapper;
    use meteroid_app::conversions::{AsProtoOpt, ProtoConv};

    use meteroid_domain as domain;
    use meteroid_domain::ProductWithLatestPrice;
    use meteroid_domain::enums::FeeTypeEnum;
    use meteroid_domain::prices::FeeStructure;
    use meteroid_grpc::meteroid::api::prices::v1 as prices_proto;
    use meteroid_grpc::meteroid::api::products::v1::{
        ListProductUsageResponse, Product, ProductAddOnUsage, ProductMeta, ProductPlanUsage,
        ProductWithPrice,
    };
    use tonic::Status;

    pub struct ProductWrapper(pub Product);

    /// A product has no fee structure: its charges own one. `fee_type`/`fee_structure` are set
    /// by `with_charges` when every charge using it bills it one way.
    impl From<domain::Product> for ProductWrapper {
        fn from(product: domain::Product) -> Self {
            ProductWrapper(Product {
                id: product.id.as_proto(),
                local_id: product.id.as_proto(),
                name: product.name,
                description: product.description,
                created_at: product.created_at.as_proto(),
                fee_type: None,
                fee_structure: None,
                catalog: product.catalog,
                tax_category_id: product.tax_category_id.map(|id| id.as_proto()),
                archived_at: product.archived_at.as_proto(),
                icon: product.icon,
                color: product.color,
            })
        }
    }

    pub struct ProductMetaWrapper(pub ProductMeta);
    impl From<domain::Product> for ProductMetaWrapper {
        fn from(product: domain::Product) -> Self {
            ProductMetaWrapper(ProductMeta {
                id: product.id.as_proto(),
                local_id: product.id.as_proto(),
                name: product.name,
                fee_type: None,
                description: product.description,
                created_at: product.created_at.as_proto(),
                catalog: product.catalog,
                archived_at: product.archived_at.as_proto(),
                icon: product.icon,
                color: product.color,
                latest_prices: vec![],
                feature_count: 0,
                plan_count: 0,
                metric_name: None,
                fee_structure: None,
                charge_structures: vec![],
                metric_unit_conversion_factor: None,
                metric_unit_label: None,
            })
        }
    }

    impl ProductWrapper {
        /// The product as its charges bill it: their one structure when they agree.
        pub fn with_charges(product: domain::Product, structures: &[FeeStructure]) -> Product {
            let single = domain::products::single_structure(structures);
            Product {
                fee_type: single.map(|fs| fee_type_to_proto(fs.fee_type())),
                fee_structure: single.cloned().map(fee_structure_to_proto),
                ..ProductWrapper::from(product).0
            }
        }
    }

    /// A catalog list row: the product with what the list says of it, how it is billed read
    /// from the charges using it.
    pub fn product_list_row(
        product: domain::Product,
        facts: Option<domain::ProductListFacts>,
        metric: Option<domain::BillableMetric>,
    ) -> ProductMeta {
        let facts = facts.unwrap_or_default();
        let single = domain::products::single_structure(&facts.charge_structures).cloned();
        ProductMeta {
            fee_type: single.as_ref().map(|fs| fee_type_to_proto(fs.fee_type())),
            fee_structure: single.map(fee_structure_to_proto),
            charge_structures: facts
                .charge_structures
                .into_iter()
                .map(fee_structure_to_proto)
                .collect(),
            latest_prices: facts
                .latest_prices
                .into_iter()
                .map(|p| PriceWrapper::from(p).0)
                .collect(),
            feature_count: u32::try_from(facts.feature_count).unwrap_or(u32::MAX),
            plan_count: u32::try_from(facts.plan_count).unwrap_or(u32::MAX),
            metric_unit_conversion_factor: metric.as_ref().and_then(|m| m.unit_conversion_factor),
            metric_unit_label: metric
                .as_ref()
                .and_then(|m| unit_label_to_server(m.unit_singular.clone(), m.unit_plural.clone())),
            metric_name: metric.map(|m| m.name),
            ..ProductMetaWrapper::from(product).0
        }
    }

    pub fn product_usage_to_proto(usage: domain::ProductUsage) -> ListProductUsageResponse {
        use crate::plans::mapping::plans::plan_option_to_proto;
        use crate::pricecomponents::mapping::components::domain_to_api;

        ListProductUsageResponse {
            plans: usage
                .plans
                .into_iter()
                .map(|plan| ProductPlanUsage {
                    plan_id: plan.plan_id.as_proto(),
                    plan_name: plan.plan_name,
                    plan_version_id: plan.plan_version_id.as_proto(),
                    version: u32::try_from(plan.version).unwrap_or_default(),
                    is_draft: plan.is_draft,
                    options: plan.options.iter().map(plan_option_to_proto).collect(),
                    currencies: plan.currencies,
                    components: plan.components.into_iter().map(domain_to_api).collect(),
                })
                .collect(),
            add_ons: usage
                .add_ons
                .into_iter()
                .map(|add_on| ProductAddOnUsage {
                    prices: add_on
                        .catalog_prices()
                        .into_iter()
                        .map(|p| PriceWrapper::from(p).0)
                        .collect(),
                    add_on_id: add_on.id.as_proto(),
                    fee_structure: add_on.fee_structure.clone().map(fee_structure_to_proto),
                    name: add_on.name,
                })
                .collect(),
        }
    }

    pub struct ProductWithPriceWrapper(pub ProductWithPrice);
    impl From<ProductWithLatestPrice> for ProductWithPriceWrapper {
        fn from(pwp: ProductWithLatestPrice) -> Self {
            ProductWithPriceWrapper(ProductWithPrice {
                product: Some(ProductWrapper::from(pwp.product).0),
                latest_price: pwp.latest_price.map(|p| PriceWrapper::from(p).0),
            })
        }
    }

    pub fn fee_type_to_proto(ft: FeeTypeEnum) -> i32 {
        match ft {
            FeeTypeEnum::Rate => prices_proto::FeeType::Rate.into(),
            FeeTypeEnum::Slot => prices_proto::FeeType::Slot.into(),
            FeeTypeEnum::Capacity => prices_proto::FeeType::Capacity.into(),
            FeeTypeEnum::Usage => prices_proto::FeeType::Usage.into(),
            FeeTypeEnum::ExtraRecurring => prices_proto::FeeType::ExtraRecurring.into(),
            FeeTypeEnum::OneTime => prices_proto::FeeType::OneTime.into(),
            FeeTypeEnum::Credit => prices_proto::FeeType::Credit.into(),
        }
    }

    pub fn fee_type_from_proto(value: i32) -> Result<FeeTypeEnum, Status> {
        match prices_proto::FeeType::try_from(value) {
            Ok(prices_proto::FeeType::Rate) => Ok(FeeTypeEnum::Rate),
            Ok(prices_proto::FeeType::Slot) => Ok(FeeTypeEnum::Slot),
            Ok(prices_proto::FeeType::Capacity) => Ok(FeeTypeEnum::Capacity),
            Ok(prices_proto::FeeType::Usage) => Ok(FeeTypeEnum::Usage),
            Ok(prices_proto::FeeType::ExtraRecurring) => Ok(FeeTypeEnum::ExtraRecurring),
            Ok(prices_proto::FeeType::OneTime) => Ok(FeeTypeEnum::OneTime),
            Ok(prices_proto::FeeType::Credit) => Ok(FeeTypeEnum::Credit),
            Err(_) => Err(Status::invalid_argument(format!(
                "Invalid fee_type value: {value}"
            ))),
        }
    }

    pub use meteroid_grpc_mapping::fee_structures::{
        fee_structure_from_proto, fee_structure_to_proto,
    };
}
