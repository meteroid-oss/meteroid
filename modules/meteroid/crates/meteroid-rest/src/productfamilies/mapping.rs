use crate::productfamilies::model::{ProductFamily, ProductFamilyCreateRequest};
use common_domain::ids::TenantId;
use meteroid_domain as domain;
use meteroid_domain::ProductFamilyNew;

pub fn domain_to_rest(d: domain::ProductFamily) -> ProductFamily {
    ProductFamily {
        id: d.id,
        name: d.name,
    }
}

pub fn create_req_to_domain(
    req: ProductFamilyCreateRequest,
    tenant_id: TenantId,
) -> ProductFamilyNew {
    ProductFamilyNew {
        name: req.name,
        tenant_id,
    }
}
