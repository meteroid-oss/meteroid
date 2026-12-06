use std::sync::Arc;

use common_domain::ids::{OrganizationId, TenantId};
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_domain::enums::TenantEnvironmentEnum;
use meteroid_grpc::meteroid::api::features::v1::EntitlementGrant as ProtoGrant;
use meteroid_grpc::meteroid::api::features::v1::features_service_server::{
    FeaturesService, FeaturesServiceServer,
};
use meteroid_grpc::meteroid::api::features::v1::{
    FeatureEntitlement, FeatureProduct, GetFeaturesRequest, GetFeaturesResponse,
};
use meteroid_store::Store;
use meteroid_store::repositories::tenants::TenantInterface;
use tonic::{Request, Response, Status};

use crate::features::{Entitlements, FeatureGate, ResolvedEntitlements, quotas};

/// Lists the entitlements of `gates`, the gates the edition's modules declare.
pub fn service(
    store: Store,
    feature_resolver: Arc<dyn Entitlements>,
    gates: Arc<[FeatureGate]>,
) -> FeaturesServiceServer<FeaturesServiceComponents> {
    FeaturesServiceServer::new(FeaturesServiceComponents {
        store,
        feature_resolver,
        gates,
    })
}

pub struct FeaturesServiceComponents {
    store: Store,
    feature_resolver: Arc<dyn Entitlements>,
    gates: Arc<[FeatureGate]>,
}

impl FeaturesServiceComponents {
    /// The tenant's gates as a Production tenant would read them, for a sandbox or demo tenant,
    /// which our catalog opens beyond the plan. `None` elsewhere, or when nothing is known.
    async fn production_baseline(
        &self,
        organization: OrganizationId,
        tenant_id: TenantId,
        resolved: &ResolvedEntitlements,
    ) -> Option<ResolvedEntitlements> {
        if resolved.is_outage() || resolved.is_open() {
            return None;
        }
        let environment = match self.store.find_tenant_by_id(tenant_id).await {
            Ok(tenant) => tenant.tenant.environment,
            Err(e) => {
                tracing::warn!("features: no environment for tenant {tenant_id}: {e:?}");
                return None;
            }
        };
        if !matches!(
            environment,
            TenantEnvironmentEnum::Sandbox | TenantEnvironmentEnum::Demo
        ) {
            return None;
        }
        Some(
            self.feature_resolver
                .resolve_tenant_as(organization, tenant_id, TenantEnvironmentEnum::Production)
                .await,
        )
    }
}

/// `Environment` for a gate the tenant reads enabled but `production` doesn't; no baseline, or
/// one that is open or an outage, says nothing of the plan.
fn granted_by(
    gate: &FeatureGate,
    resolved: &ResolvedEntitlements,
    production: Option<&ResolvedEntitlements>,
) -> ProtoGrant {
    if !resolved.enabled(gate) {
        return ProtoGrant::Unspecified;
    }
    let beyond_plan = !resolved.is_open()
        && !resolved.is_outage()
        && production.is_some_and(|p| !p.is_open() && !p.is_outage() && !p.enabled(gate));
    if beyond_plan {
        ProtoGrant::Environment
    } else {
        ProtoGrant::Entitlement
    }
}

#[tonic::async_trait]
impl FeaturesService for FeaturesServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn get_features(
        &self,
        request: Request<GetFeaturesRequest>,
    ) -> Result<Response<GetFeaturesResponse>, Status> {
        let organization = request.organization()?;
        // Per tenant when the request names one: per-tenant gates follow their conditions on it.
        let tenant = request.tenant().ok();
        let resolved = match tenant {
            Some(tenant_id) => {
                self.feature_resolver
                    .resolve_tenant(organization, tenant_id)
                    .await
            }
            None => self.feature_resolver.resolve(organization).await,
        };
        let production = match tenant {
            Some(tenant_id) => {
                self.production_baseline(organization, tenant_id, &resolved)
                    .await
            }
            None => None,
        };

        let entitlements = self
            .gates
            .iter()
            .zip(resolved.all_entitlements(&self.gates))
            .map(|(gate, e)| FeatureEntitlement {
                unlisted: resolved.is_unlisted(&e.code),
                product: resolved.product_of(&e.code).map(|p| FeatureProduct {
                    code: p.code.clone(),
                    name: p.name.clone(),
                    description: p.description.clone(),
                }),
                name: resolved.catalog_of(&e.code).map(|f| f.name.clone()),
                description: resolved
                    .catalog_of(&e.code)
                    .and_then(|f| f.description.clone()),
                properties: resolved
                    .catalog_of(&e.code)
                    .map(|f| f.properties.clone().into_iter().collect())
                    .unwrap_or_default(),
                code: e.code.to_string(),
                enabled: e.enabled,
                limit: e.limit.map(|x| x.to_string()),
                remaining: e.remaining.map(|x| x.to_string()),
                granted_by: granted_by(gate, &resolved, production.as_ref()) as i32,
            })
            .collect();

        let invoicing_entity_limit = self
            .feature_resolver
            .limit(organization, tenant, &quotas::INVOICING_ENTITIES)
            .await;

        let product_line_limit = self
            .feature_resolver
            .limit(organization, tenant, &quotas::PRODUCT_LINES)
            .await;

        let production_tenant_limit = self
            .feature_resolver
            .limit(organization, None, &quotas::PRODUCTION_TENANTS)
            .await;

        Ok(Response::new(GetFeaturesResponse {
            entitlements,
            invoicing_entity_limit,
            production_tenant_limit,
            product_line_limit,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::FeatureCode;

    const ANALYTICS: FeatureCode = FeatureCode::new("analytics");
    const SSO: FeatureCode = FeatureCode::new("sso");

    #[test]
    fn a_gate_open_only_beyond_production_is_granted_by_the_environment() {
        let (analytics, sso) = (FeatureGate::new(ANALYTICS), FeatureGate::new(SSO));
        let sandbox = ResolvedEntitlements::with_enabled(&[ANALYTICS, SSO]);
        let production = ResolvedEntitlements::with_enabled(&[SSO]);

        assert_eq!(
            granted_by(&analytics, &sandbox, Some(&production)),
            ProtoGrant::Environment
        );
        assert_eq!(
            granted_by(&sso, &sandbox, Some(&production)),
            ProtoGrant::Entitlement
        );
        assert_eq!(
            granted_by(&analytics, &sandbox, None),
            ProtoGrant::Entitlement
        );
        assert_eq!(
            granted_by(&analytics, &production, Some(&production)),
            ProtoGrant::Unspecified
        );
        for unknown in [ResolvedEntitlements::outage(), ResolvedEntitlements::open()] {
            assert_eq!(
                granted_by(&analytics, &sandbox, Some(&unknown)),
                ProtoGrant::Entitlement,
                "an outage or open baseline says nothing of the plan"
            );
        }
        assert_eq!(
            granted_by(&analytics, &ResolvedEntitlements::open(), Some(&production)),
            ProtoGrant::Entitlement
        );
    }
}
