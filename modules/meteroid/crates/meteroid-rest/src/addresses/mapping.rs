pub mod address {
    use crate::addresses::model::Address;
    use meteroid_domain as domain;

    pub fn domain_to_rest(d: domain::Address) -> Address {
        Address {
            line1: d.line1,
            line2: d.line2,
            city: d.city,
            country: d.country,
            state: d.state,
            zip_code: d.zip_code,
        }
    }

    pub fn rest_to_domain(r: Address) -> domain::Address {
        domain::Address {
            line1: r.line1,
            line2: r.line2,
            city: r.city,
            country: r.country,
            state: r.state,
            zip_code: r.zip_code,
        }
    }
}

pub mod shipping_address {
    use crate::addresses::mapping;
    use crate::addresses::model::ShippingAddress;
    use meteroid_domain as domain;

    pub fn domain_to_rest(d: domain::ShippingAddress) -> ShippingAddress {
        ShippingAddress {
            address: d.address.map(mapping::address::domain_to_rest),
            same_as_billing: d.same_as_billing,
        }
    }

    pub fn rest_to_domain(r: ShippingAddress) -> domain::ShippingAddress {
        domain::ShippingAddress {
            address: r.address.map(mapping::address::rest_to_domain),
            same_as_billing: r.same_as_billing,
        }
    }
}
