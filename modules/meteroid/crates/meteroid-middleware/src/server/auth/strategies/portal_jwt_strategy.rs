use http::HeaderMap;
use secrecy::SecretString;
use tonic::Status;
use tracing::log;

use chrono::{DateTime, NaiveDate, Utc};
use common_domain::auth::PortalScope;
use common_domain::ids::TenantId;
use common_grpc::GrpcServiceMethod;
use common_grpc::middleware::common::auth::PORTAL_KEY_HEADER;
use common_grpc::middleware::server::AuthorizedState;
use common_grpc::middleware::server::auth::{
    AuthenticatedState, AuthorizedAsPortalUser, ResourceAccess as GrpcResourceAccess,
};
use meteroid_domain::jwt_claims::{PortalJwtClaims, PortalTokenError, ResourceAccess};
use meteroid_domain::portal_tokens::{PORTAL_LINK_EXPIRED, PortalTokenStatus, is_portal_token};
use meteroid_store::Store;
use meteroid_store::repositories::portal_tokens::PortalTokensInterface;

/// Customer portal methods open to a token without the `manage` scope. Fails closed: any other
/// method, including one added later, requires `manage`.
const CUSTOMER_READ_METHODS: &[(&str, &[&str])] = &[
    (
        "meteroid.portal.customer.v1.PortalCustomerService",
        &[
            "GetCustomerPortalOverview",
            "ListInvoices",
            "ListLicenses",
            "ListUsageLimits",
            "ListFeatureRequests",
        ],
    ),
    (
        "meteroid.portal.subscription.v1.PortalSubscriptionService",
        &[
            "GetSubscriptionDetails",
            "GetUpcomingInvoice",
            "GetSubscriptionComponentUsage",
            "ListAdjustableComponents",
        ],
    ),
    (
        "meteroid.portal.invoice.v1.PortalInvoiceService",
        &["GetInvoicePayment"],
    ),
    (
        "meteroid.portal.wallets.v1.PortalWalletsService",
        &[
            "GetBalances",
            "GetCreditOverview",
            "ListLedger",
            "QuoteTopUp",
            "GetTopUp",
        ],
    ),
    (
        "meteroid.portal.walletcontrols.v1.PortalWalletControlsService",
        &["PreviewAutoTopUp"],
    ),
    (
        "meteroid.portal.spendlimits.v1.PortalSpendLimitsService",
        &["ListSpendLimits"],
    ),
];

/// The writes a `payment_methods` token adds to the read methods: saving, removing and choosing
/// the default card. Fails closed like the read allowlist.
const PAYMENT_METHOD_METHODS: &[(&str, &[&str])] = &[(
    "meteroid.portal.shared.v1.PortalSharedService",
    &[
        "SetupIntent",
        "AddPaymentMethod",
        "SetDefaultPaymentMethod",
        "RemovePaymentMethod",
    ],
)];

/// Read methods EE modules serve, so absent from the core protos.
const MODULE_CUSTOMER_READ_METHODS: &[(&str, &[&str])] = &[
    (
        "meteroid.portal.migration.v1.PortalMigrationService",
        &["GetPaymentMethodRequest"],
    ),
    (
        "meteroid.portal.selfservice.v1.PortalSelfServiceService",
        &[
            "ListAvailablePlans",
            "PreviewPlanChange",
            "ListAvailableAddOns",
            "PreviewAddOnQuantity",
            "PreviewSeats",
            "PreviewLevelChange",
        ],
    ),
];

/// Read by every customer-facing page, whatever the token opens.
const ANY_PORTAL_SERVICE_PREFIX: &str = "meteroid.portal.branding.";

/// Services whose writes buy or grant credit or set spending controls. A delegated session may
/// only read them, as its credentials cannot reach the matching REST routes.
const DELEGATED_READ_ONLY_SERVICES: &[&str] = &[
    "meteroid.portal.wallets.v1.PortalWalletsService",
    "meteroid.portal.walletcontrols.v1.PortalWalletControlsService",
    "meteroid.portal.spendlimits.v1.PortalSpendLimitsService",
];

fn delegated_allows(gm: &GrpcServiceMethod) -> bool {
    !DELEGATED_READ_ONLY_SERVICES.contains(&gm.service.as_str()) || is_customer_read_method(gm)
}

fn listed(allowlist: &[(&str, &[&str])], gm: &GrpcServiceMethod) -> bool {
    allowlist
        .iter()
        .any(|(service, methods)| gm.service == *service && methods.contains(&gm.method.as_str()))
}

fn is_customer_read_method(gm: &GrpcServiceMethod) -> bool {
    listed(CUSTOMER_READ_METHODS, gm) || listed(MODULE_CUSTOMER_READ_METHODS, gm)
}

/// `None` is a legacy token minted before scopes, which keeps full access.
fn customer_scopes_allow(scopes: Option<&[PortalScope]>, gm: &GrpcServiceMethod) -> bool {
    match scopes {
        None => true,
        Some(scopes) if scopes.contains(&PortalScope::Manage) => true,
        Some(scopes) if scopes.contains(&PortalScope::PaymentMethods) => {
            is_customer_read_method(gm) || listed(PAYMENT_METHOD_METHODS, gm)
        }
        Some(scopes) => scopes.contains(&PortalScope::Read) && is_customer_read_method(gm),
    }
}

pub async fn validate_portal_token(
    header_map: &HeaderMap,
    jwt_secret: SecretString,
    store: &Store,
) -> Result<AuthenticatedState, Status> {
    let token = header_map
        .get(PORTAL_KEY_HEADER)
        .ok_or(Status::unauthenticated("Missing portal token"))?
        .to_str()
        .map_err(|_| Status::unauthenticated("Invalid portal token"))?;

    if is_portal_token(token) {
        return validate_stored_portal_token(token, store).await;
    }
    validate_portal_jwt(
        token,
        &jwt_secret,
        store.settings.portal_legacy_tokens_until,
        Utc::now(),
    )
}

async fn validate_stored_portal_token(
    token: &str,
    store: &Store,
) -> Result<AuthenticatedState, Status> {
    let portal_token = store
        .authenticate_portal_token(token)
        .await
        .map_err(|err| {
            log::error!("Error resolving portal token: {err:?}");
            Status::internal("Failed to resolve portal token")
        })?
        .ok_or_else(|| Status::unauthenticated("Invalid portal token"))?;

    match portal_token.status(Utc::now()) {
        PortalTokenStatus::Active => {}
        PortalTokenStatus::Expired => return Err(Status::unauthenticated(PORTAL_LINK_EXPIRED)),
        PortalTokenStatus::Revoked => return Err(Status::unauthenticated("Invalid portal token")),
    }

    Ok(AuthenticatedState::Shared {
        tenant_id: portal_token.tenant_id,
        resource_access: to_grpc_resource(portal_token.resource),
        scopes: portal_token.scopes,
        delegated: portal_token.delegated,
        return_url: portal_token.return_url,
    })
}

/// Tokens minted before stored portal tokens. The non-expiring ones (invoice, quote, checkout
/// and dashboard links) stop working after `legacy_until`.
fn validate_portal_jwt(
    token: &str,
    jwt_secret: &SecretString,
    legacy_until: Option<NaiveDate>,
    now: DateTime<Utc>,
) -> Result<AuthenticatedState, Status> {
    let decoded = PortalJwtClaims::decode(token, jwt_secret).map_err(|err| match err {
        PortalTokenError::Expired => Status::unauthenticated("JWT expired"),
        PortalTokenError::Invalid => Status::unauthenticated("Invalid JWT"),
    })?;

    // A customer token minted before scopes and this claim existed cannot prove it was not
    // opened by delegated credentials.
    let delegated = decoded.delegated
        || matches!(decoded.resource, ResourceAccess::Customer(_)) && decoded.scopes.is_none();
    if decoded.exp.is_none() {
        if legacy_until
            .is_some_and(|until| common_domain::timezone::Timezone::UTC.day_of(now) > until)
        {
            return Err(Status::unauthenticated("JWT expired"));
        }
        log::info!(
            "Legacy non-expiring portal JWT used (tenant {})",
            decoded.tenant_id
        );
    }

    Ok(AuthenticatedState::Shared {
        tenant_id: decoded.tenant_id,
        resource_access: to_grpc_resource(decoded.resource),
        scopes: decoded.scopes,
        delegated,
        return_url: None,
    })
}

fn to_grpc_resource(resource: ResourceAccess) -> GrpcResourceAccess {
    match resource {
        ResourceAccess::CheckoutSession(id) => GrpcResourceAccess::CheckoutSession(id),
        ResourceAccess::Customer(id) => GrpcResourceAccess::CustomerPortal(id),
        ResourceAccess::Invoice(id) => GrpcResourceAccess::InvoicePortal(id),
        ResourceAccess::Quote {
            quote_id,
            recipient_email,
        } => GrpcResourceAccess::QuotePortal {
            quote_id,
            recipient_email,
        },
        ResourceAccess::Dashboard(id) => GrpcResourceAccess::DashboardPortal(id),
    }
}

pub fn authorize_portal(
    tenant_id: TenantId,
    resource_access: common_grpc::middleware::server::auth::ResourceAccess,
    scopes: Option<Vec<PortalScope>>,
    delegated: bool,
    return_url: Option<String>,
    gm: GrpcServiceMethod,
) -> Result<AuthorizedState, Status> {
    if gm.service.starts_with(ANY_PORTAL_SERVICE_PREFIX) {
        return Ok(AuthorizedState::Shared(AuthorizedAsPortalUser {
            tenant_id,
            resource_access,
            scopes,
            delegated,
            return_url,
        }));
    }
    match resource_access {
        common_grpc::middleware::server::auth::ResourceAccess::QuotePortal { .. } => {
            if !gm.service.starts_with("meteroid.portal.quotes.") {
                return Err(Status::permission_denied("Unauthorized"));
            }
        }
        common_grpc::middleware::server::auth::ResourceAccess::InvoicePortal { .. } => {
            if !gm.service.starts_with("meteroid.portal.invoice.")
                && !gm.service.starts_with("meteroid.portal.shared.")
            {
                return Err(Status::permission_denied("Unauthorized"));
            }
        }
        common_grpc::middleware::server::auth::ResourceAccess::CheckoutSession { .. } => {
            if !gm.service.starts_with("meteroid.portal.checkout.")
                && !gm.service.starts_with("meteroid.portal.shared.")
            {
                return Err(Status::permission_denied("Unauthorized"));
            }
        }
        common_grpc::middleware::server::auth::ResourceAccess::CustomerPortal { .. } => {
            if !gm.service.starts_with("meteroid.portal.invoice.")
                && !gm.service.starts_with("meteroid.portal.checkout.")
                && !gm.service.starts_with("meteroid.portal.shared.")
                && !gm.service.starts_with("meteroid.portal.customer.")
                && !gm.service.starts_with("meteroid.portal.subscription.")
                && !gm.service.starts_with("meteroid.portal.wallets.")
                && !gm.service.starts_with("meteroid.portal.walletcontrols.")
                && !gm.service.starts_with("meteroid.portal.spendlimits.")
                && !gm.service.starts_with("meteroid.portal.retention.")
                && !gm.service.starts_with("meteroid.portal.migration.")
                && !gm.service.starts_with("meteroid.portal.selfservice.")
            {
                return Err(Status::permission_denied("Unauthorized"));
            }
            if !customer_scopes_allow(scopes.as_deref(), &gm) {
                return Err(Status::permission_denied(
                    "The token's scopes do not allow this operation.",
                ));
            }
            if delegated && !delegated_allows(&gm) {
                return Err(Status::permission_denied(
                    "This operation is not available in a portal session opened by a platform.",
                ));
            }
        }
        common_grpc::middleware::server::auth::ResourceAccess::DashboardPortal { .. } => {
            if !gm.service.starts_with("meteroid.portal.dashboard.") {
                return Err(Status::permission_denied("Unauthorized"));
            }
        }
    }

    Ok(AuthorizedState::Shared(AuthorizedAsPortalUser {
        tenant_id,
        resource_access,
        scopes,
        delegated,
        return_url,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use common_domain::ids::{BaseId, CustomerId, InvoiceId};
    use common_grpc::middleware::server::auth::ResourceAccess as PortalResource;
    use meteroid_domain::jwt_claims::generate_portal_token;
    use prost::Message;
    use prost_types::FileDescriptorSet;
    use tonic::Code;

    const SUBSCRIPTION: &str = "meteroid.portal.subscription.v1.PortalSubscriptionService";
    const SELF_SERVICE: &str = "meteroid.portal.selfservice.v1.PortalSelfServiceService";
    const SHARED: &str = "meteroid.portal.shared.v1.PortalSharedService";
    const WALLETS: &str = "meteroid.portal.wallets.v1.PortalWalletsService";
    const WALLET_CONTROLS: &str = "meteroid.portal.walletcontrols.v1.PortalWalletControlsService";

    fn gm(service: &str, method: &str) -> GrpcServiceMethod {
        GrpcServiceMethod {
            service: service.to_string(),
            method: method.to_string(),
        }
    }

    fn secret() -> SecretString {
        SecretString::from("test-secret".to_string())
    }

    fn authorize_customer(
        scopes: Option<Vec<PortalScope>>,
        service: &str,
        method: &str,
    ) -> Result<AuthorizedState, Status> {
        authorize_portal(
            TenantId::new(),
            PortalResource::CustomerPortal(CustomerId::new()),
            scopes,
            false,
            None,
            gm(service, method),
        )
    }

    fn validate(token: &str) -> Result<AuthenticatedState, Status> {
        validate_portal_jwt(token, &secret(), None, Utc::now())
    }

    #[test]
    fn read_token_is_limited_to_the_allowlist() {
        let read = Some(vec![PortalScope::Read]);

        assert!(authorize_customer(read.clone(), SUBSCRIPTION, "GetSubscriptionDetails").is_ok());
        assert!(authorize_customer(read.clone(), WALLETS, "GetBalances").is_ok());
        assert!(authorize_customer(read.clone(), WALLETS, "GetCreditOverview").is_ok());
        assert!(authorize_customer(read.clone(), WALLET_CONTROLS, "PreviewAutoTopUp").is_ok());
        assert!(
            authorize_customer(
                read.clone(),
                "meteroid.portal.customer.v1.PortalCustomerService",
                "ListUsageLimits"
            )
            .is_ok()
        );
        for (service, method) in [
            (WALLETS, "TopUpWallet"),
            (WALLET_CONTROLS, "SetAutoTopUp"),
            (SELF_SERVICE, "ConfirmPlanChange"),
            (SUBSCRIPTION, "CancelSubscription"),
            (SHARED, "SetupIntent"),
            (SHARED, "UpdateCustomer"),
            (
                "meteroid.portal.invoice.v1.PortalInvoiceService",
                "ConfirmInvoicePayment",
            ),
        ] {
            let denied = authorize_customer(read.clone(), service, method).err();
            assert_eq!(
                denied.map(|s| s.code()),
                Some(Code::PermissionDenied),
                "{service}/{method}"
            );
        }
    }

    #[test]
    fn payment_methods_token_reads_and_updates_the_card_only() {
        let card = Some(vec![PortalScope::PaymentMethods]);
        for (service, method) in [
            (SHARED, "SetupIntent"),
            (SHARED, "AddPaymentMethod"),
            (SHARED, "SetDefaultPaymentMethod"),
            (SHARED, "RemovePaymentMethod"),
            (SUBSCRIPTION, "GetSubscriptionDetails"),
            (
                "meteroid.portal.customer.v1.PortalCustomerService",
                "GetCustomerPortalOverview",
            ),
        ] {
            assert!(
                authorize_customer(card.clone(), service, method).is_ok(),
                "{service}/{method}"
            );
        }
        for (service, method) in [
            (SHARED, "UpdateCustomer"),
            (SELF_SERVICE, "ConfirmPlanChange"),
            (SUBSCRIPTION, "CancelSubscription"),
            (WALLETS, "TopUpWallet"),
            (WALLET_CONTROLS, "SetAutoTopUp"),
            (
                "meteroid.portal.invoice.v1.PortalInvoiceService",
                "ConfirmInvoicePayment",
            ),
            (
                "meteroid.portal.retention.v1.PortalRetentionService",
                "Confirm",
            ),
        ] {
            let denied = authorize_customer(card.clone(), service, method).err();
            assert_eq!(
                denied.map(|s| s.code()),
                Some(Code::PermissionDenied),
                "{service}/{method}"
            );
        }
    }

    #[test]
    fn manage_token_has_full_customer_access() {
        for scopes in [PortalScope::ALL.to_vec(), vec![PortalScope::Manage]] {
            for (service, method) in [
                (SUBSCRIPTION, "GetSubscriptionDetails"),
                (SELF_SERVICE, "ConfirmPlanChange"),
                (SHARED, "SetupIntent"),
            ] {
                assert!(
                    authorize_customer(Some(scopes.clone()), service, method).is_ok(),
                    "{scopes:?} {service}/{method}"
                );
            }
        }
    }

    #[test]
    fn legacy_customer_token_keeps_full_access() {
        assert!(authorize_customer(None, SELF_SERVICE, "ConfirmPlanChange").is_ok());
        assert!(authorize_customer(None, SHARED, "SetupIntent").is_ok());
    }

    #[test]
    fn scopes_do_not_widen_the_customer_services() {
        let denied = authorize_customer(
            Some(PortalScope::ALL.to_vec()),
            "meteroid.portal.quotes.v1.PortalQuoteService",
            "SignQuote",
        )
        .err();
        assert_eq!(denied.map(|s| s.code()), Some(Code::PermissionDenied));

        let empty = authorize_customer(Some(vec![]), SUBSCRIPTION, "GetSubscriptionDetails").err();
        assert_eq!(empty.map(|s| s.code()), Some(Code::PermissionDenied));
    }

    #[test]
    fn other_resources_keep_their_rules() {
        let invoice = authorize_portal(
            TenantId::new(),
            PortalResource::InvoicePortal(InvoiceId::new()),
            None,
            false,
            None,
            gm(SHARED, "SetupIntent"),
        );
        assert!(invoice.is_ok());
    }

    #[test]
    fn token_scopes_reach_the_authenticated_state() {
        let token = generate_portal_token(
            &secret(),
            TenantId::new(),
            meteroid_domain::jwt_claims::ResourceAccess::Customer(CustomerId::new()),
            Some(vec![PortalScope::Read]),
            Some(chrono::Duration::hours(1)),
            false,
        )
        .unwrap();

        match validate(&token).ok() {
            Some(AuthenticatedState::Shared { scopes, .. }) => {
                assert_eq!(scopes, Some(vec![PortalScope::Read]))
            }
            _ => panic!("expected a portal state"),
        }
    }

    #[test]
    fn a_delegated_session_only_reads_credit_and_spending_controls() {
        let token = PortalJwtClaims::new(
            TenantId::new(),
            meteroid_domain::jwt_claims::ResourceAccess::Customer(CustomerId::new()),
            None,
            Some(chrono::Duration::hours(1)),
        )
        .unwrap()
        .with_delegated(true)
        .encode(&secret())
        .unwrap();
        let Some(AuthenticatedState::Shared {
            tenant_id,
            resource_access,
            scopes,
            delegated,
            ..
        }) = validate(&token).ok()
        else {
            panic!("expected a portal state");
        };
        assert!(delegated);
        let authorize = |service: &str, method: &str| {
            authorize_portal(
                tenant_id,
                resource_access.clone(),
                scopes.clone(),
                delegated,
                None,
                gm(service, method),
            )
            .map(|_| ())
            .map_err(|status| status.code())
        };
        const SPEND_LIMITS: &str = "meteroid.portal.spendlimits.v1.PortalSpendLimitsService";
        for (service, method) in [
            (WALLETS, "TopUpWallet"),
            (WALLET_CONTROLS, "SetAutoTopUp"),
            (SPEND_LIMITS, "CreateSpendLimit"),
            (SPEND_LIMITS, "UpdateSpendLimit"),
            (SPEND_LIMITS, "DeleteSpendLimit"),
        ] {
            assert_eq!(
                authorize(service, method),
                Err(Code::PermissionDenied),
                "{service}/{method}"
            );
        }
        for (service, method) in [
            (WALLETS, "GetBalances"),
            (WALLETS, "QuoteTopUp"),
            (SPEND_LIMITS, "ListSpendLimits"),
            (SELF_SERVICE, "ConfirmPlanChange"),
            (SHARED, "SetupIntent"),
        ] {
            assert_eq!(authorize(service, method), Ok(()), "{service}/{method}");
        }

        let direct = generate_portal_token(
            &secret(),
            TenantId::new(),
            meteroid_domain::jwt_claims::ResourceAccess::Customer(CustomerId::new()),
            None,
            Some(chrono::Duration::hours(1)),
            false,
        )
        .unwrap();
        assert!(matches!(
            validate(&direct).ok(),
            Some(AuthenticatedState::Shared {
                delegated: false,
                ..
            })
        ));
        assert!(authorize_customer(None, WALLETS, "TopUpWallet").is_ok());
    }

    #[test]
    fn a_legacy_customer_token_is_treated_as_delegated() {
        let mut legacy = PortalJwtClaims::new(
            TenantId::new(),
            meteroid_domain::jwt_claims::ResourceAccess::Customer(CustomerId::new()),
            None,
            Some(chrono::Duration::hours(1)),
        )
        .unwrap();
        legacy.scopes = None;
        let legacy = legacy.encode(&secret()).unwrap();
        assert!(matches!(
            validate(&legacy).ok(),
            Some(AuthenticatedState::Shared {
                delegated: true,
                ..
            })
        ));
    }

    #[test]
    fn bad_tokens_are_unauthenticated() {
        let expired = generate_portal_token(
            &secret(),
            TenantId::new(),
            meteroid_domain::jwt_claims::ResourceAccess::Customer(CustomerId::new()),
            None,
            Some(chrono::Duration::seconds(-10)),
            false,
        )
        .unwrap();

        for token in [expired.as_str(), "not-a-jwt"] {
            assert_eq!(
                validate(token).err().map(|s| s.code()),
                Some(Code::Unauthenticated)
            );
        }
    }

    #[test]
    fn non_expiring_legacy_tokens_stop_after_the_cutoff() {
        let invoice_token = generate_portal_token(
            &secret(),
            TenantId::new(),
            meteroid_domain::jwt_claims::ResourceAccess::Invoice(InvoiceId::new()),
            None,
            None,
            false,
        )
        .unwrap();
        let sdk_token = generate_portal_token(
            &secret(),
            TenantId::new(),
            meteroid_domain::jwt_claims::ResourceAccess::Customer(CustomerId::new()),
            None,
            Some(chrono::Duration::hours(1)),
            false,
        )
        .unwrap();
        let cutoff = NaiveDate::from_ymd_opt(2026, 6, 30);
        let before = Utc.with_ymd_and_hms(2026, 6, 1, 0, 0, 0).unwrap();
        let after = Utc.with_ymd_and_hms(2026, 7, 1, 0, 0, 0).unwrap();

        assert!(validate_portal_jwt(&invoice_token, &secret(), cutoff, before).is_ok());
        assert_eq!(
            validate_portal_jwt(&invoice_token, &secret(), cutoff, after)
                .err()
                .map(|s| s.code()),
            Some(Code::Unauthenticated)
        );
        assert!(validate_portal_jwt(&sdk_token, &secret(), cutoff, after).is_ok());
    }

    #[test]
    fn a_read_token_previews_self_service_changes() {
        let read = Some(vec![PortalScope::Read]);
        assert!(authorize_customer(read.clone(), SELF_SERVICE, "PreviewPlanChange").is_ok());
        assert!(authorize_customer(read, SELF_SERVICE, "RedeemCode").is_err());
    }

    #[test]
    fn a_read_token_reads_the_migration_banner() {
        let read = Some(vec![PortalScope::Read]);
        let service = "meteroid.portal.migration.v1.PortalMigrationService";
        assert!(authorize_customer(read.clone(), service, "GetPaymentMethodRequest").is_ok());
        assert!(authorize_customer(read, service, "Anything").is_err());
    }

    #[test]
    fn read_allowlist_matches_the_protos() {
        let set = FileDescriptorSet::decode(meteroid_grpc::_reflection::FILE_DESCRIPTOR_SET)
            .expect("decode descriptor set");
        let known: Vec<(String, String)> = set
            .file
            .iter()
            .flat_map(|file| {
                file.service.iter().flat_map(move |service| {
                    let full = format!("{}.{}", file.package(), service.name());
                    service
                        .method
                        .iter()
                        .map(move |method| (full.clone(), method.name().to_string()))
                })
            })
            .collect();

        for (service, methods) in CUSTOMER_READ_METHODS.iter().chain(PAYMENT_METHOD_METHODS) {
            for method in *methods {
                assert!(
                    known.contains(&(service.to_string(), method.to_string())),
                    "{service}/{method} is not a known RPC"
                );
            }
        }
    }
}
