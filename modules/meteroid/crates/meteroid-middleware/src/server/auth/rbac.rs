//! Central route → permission registry.
//!
//! Every `meteroid.api.*` RPC is classified here exactly once. Enforcement is
//! structural, not per-handler: [`enforce`] runs inside `authorize_user` for
//! every user-authenticated request, so a handler cannot forget to check.
//!
//! Two properties make this fail-proof going forward:
//!   1. Default-deny — an unclassified route resolves to `None` and is denied.
//!   2. The `every_api_method_is_classified` test walks the compiled gRPC
//!      descriptor set and fails CI the moment a new RPC is added without a
//!      classification here.
//!
//! Resource services are classified by verb (read vs. manage), so a new method
//! added to an existing service inherits the *manage* permission by default and
//! therefore fails closed for restricted roles rather than open.

use common_domain::rbac::Permission::{self, *};
use common_domain::rbac::RolePermissions;
use common_grpc::GrpcServiceMethod;
use tonic::Status;

/// What a route requires of its caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteAuth {
    /// No authentication (anonymous).
    Public,
    /// Authenticated user, no specific capability (e.g. pre-org flows).
    Authenticated,
    /// A specific capability.
    Requires(Permission),
    /// Any one of these capabilities, for reference data several areas read.
    RequiresAny(&'static [Permission]),
}

/// Enforce the registry for a resolved actor. Called from `authorize_user`.
///
/// Unclassified `meteroid.api.*` routes are denied — the test below guarantees
/// this never happens for a real method, so a `None` at runtime means a genuine
/// gap and failing closed is correct.
pub fn enforce(sm: &GrpcServiceMethod, permissions: &RolePermissions) -> Result<(), Status> {
    enforce_with(sm, permissions, &[])
}

/// What a module requires of the callers of a service whose proto it owns (full service name),
/// per method. `None` is an unclassified method: denied, and failing the edition's test.
#[derive(Debug, Clone, Copy)]
pub struct RoutePolicy {
    pub service: &'static str,
    pub auth: fn(method: &str) -> Option<RouteAuth>,
}

/// What a route requires: core's registry first, then the policy of the module owning it.
pub fn route_auth(sm: &GrpcServiceMethod, module_policies: &[RoutePolicy]) -> Option<RouteAuth> {
    method_auth(sm).or_else(|| {
        module_policies
            .iter()
            .find(|policy| policy.service == sm.service)
            .and_then(|policy| (policy.auth)(sm.method.as_str()))
    })
}

/// [`enforce`], with the policies of the edition's modules for the services core does not know.
pub fn enforce_with(
    sm: &GrpcServiceMethod,
    permissions: &RolePermissions,
    module_policies: &[RoutePolicy],
) -> Result<(), Status> {
    match route_auth(sm, module_policies) {
        Some(RouteAuth::Requires(permission)) => {
            if permissions.contains(permission) {
                Ok(())
            } else {
                Err(Status::permission_denied(format!(
                    "Missing permission '{}' for this operation.",
                    permission.code()
                )))
            }
        }
        Some(RouteAuth::RequiresAny(any)) => {
            if any
                .iter()
                .any(|permission| permissions.contains(*permission))
            {
                Ok(())
            } else {
                let codes: Vec<_> = any.iter().map(|p| format!("'{}'", p.code())).collect();
                Err(Status::permission_denied(format!(
                    "Missing permission for this operation: one of {}.",
                    codes.join(", ")
                )))
            }
        }
        Some(RouteAuth::Public) | Some(RouteAuth::Authenticated) => Ok(()),
        None => Err(Status::permission_denied(
            "This operation is not authorized.",
        )),
    }
}

fn short_service(sm: &GrpcServiceMethod) -> &str {
    sm.service.rsplit('.').next().unwrap_or(sm.service.as_str())
}

/// Read verbs. Anything else is treated as a mutation (fail-safe: unknown → manage).
fn is_read(method: &str) -> bool {
    const READ_PREFIXES: [&str; 10] = [
        "Get",
        "List",
        "BatchList",
        "Search",
        "Query",
        "Count",
        "Preview",
        "Export",
        "Check",
        "Lookup",
    ];
    READ_PREFIXES.iter().any(|p| method.starts_with(p))
}

fn rw(method: &str, read: Permission, manage: Permission) -> RouteAuth {
    RouteAuth::Requires(if is_read(method) { read } else { manage })
}

/// The single source of truth. `None` = unclassified (denied + test failure).
pub fn method_auth(sm: &GrpcServiceMethod) -> Option<RouteAuth> {
    let method = sm.method.as_str();
    Some(match short_service(sm) {
        // ---- customer records ----
        "CustomersService"
        | "SpendLimitsService"
        | "ResourcesService"
        | "FeatureRequestsService" => rw(method, CustomersRead, CustomersManage),

        // ---- billing operations, split per sub-area ----
        "SubscriptionsService"
        | "SubscriptionPhasesService"
        | "RolloutsService"
        | "SubscriptionTrialsService"
        | "RetentionService" => rw(method, SubscriptionsRead, SubscriptionsManage),
        // The agreement a quote's subscription joins is quote work.
        "VolumeAgreementsService" => match method {
            "GetQuoteAgreement" | "SetQuoteAgreement" => rw(method, QuotesRead, QuotesManage),
            _ => rw(method, SubscriptionsRead, SubscriptionsManage),
        },
        // Offers are catalog; what a subscription is given, or no longer, is not.
        "OffersService" => match method {
            "ApplyOffer" | "RedeemCoupon" | "EndGrant" | "EndCouponRedemption" | "ListGrants" => {
                rw(method, SubscriptionsRead, SubscriptionsManage)
            }
            _ => rw(method, CatalogRead, CatalogManage),
        },
        // The notice policy is a policy; a subscription's renewal is subscription data.
        "RenewalsService" => match method {
            "GetRenewalSettings" => RouteAuth::Requires(PoliciesRead),
            "UpdateRenewalSettings" => RouteAuth::Requires(PoliciesManage),
            _ => rw(method, SubscriptionsRead, SubscriptionsManage),
        },
        // Money received or returned is payments; a payment link is sent to the customer.
        "InvoicesService" => match method {
            "AddManualPaymentTransaction"
            | "MarkInvoiceAsPaid"
            | "RefundTransaction"
            | "RecordOfflineRefund"
            | "ReverseManualPayment"
            | "SimulateTestGatewayEvent" => RouteAuth::Requires(PaymentsManage),
            "GenerateInvoicePaymentToken" => RouteAuth::Requires(InvoicesSend),
            _ => rw(method, InvoicesRead, InvoicesManage),
        },
        // Credit notes are invoice corrections and share the invoices area.
        "CreditNotesService" => rw(method, InvoicesRead, InvoicesManage),
        // A customer's credit is read with the invoices that draw it; adjusting it is payments.
        "WalletsService" | "WalletControlsService" => rw(method, InvoicesRead, PaymentsManage),
        "QuotesService"
        | "QuoteDocumentsService"
        | "QuoteTemplatesService"
        | "QuoteAnalyticsService"
        | "QuoteCommentsService" => rw(method, QuotesRead, QuotesManage),
        // Rules are a policy; requesting and deciding approvals is quote work.
        "QuoteApprovalsService" => match method {
            "ListQuoteApprovalRules" => RouteAuth::Requires(PoliciesRead),
            "CreateQuoteApprovalRule" | "UpdateQuoteApprovalRule" | "ArchiveQuoteApprovalRule" => {
                RouteAuth::Requires(PoliciesManage)
            }
            _ => rw(method, QuotesRead, QuotesManage),
        },

        // ---- product catalog ----
        "PlansService"
        | "PriceComponentsService"
        | "PricesService"
        | "ProductsService"
        | "ProductFamiliesService"
        | "AddOnsService"
        | "CouponsService"
        | "BillableMetricsService"
        | "ManagedQuantitiesService"
        | "RateCardsService"
        | "PricingPageService"
        | "EntitlementsService"
        | "ResourceTypesService"
        | "PurchaseLinksService" => rw(method, CatalogRead, CatalogManage),

        "PortalAccountService" => rw(method, PoliciesRead, PoliciesManage),
        "SelfServeJourneyService" => match method {
            // Starting customers on the sign-up plan subscribes them.
            "StartSignupPlanBackfill" => RouteAuth::Requires(SubscriptionsManage),
            // What customers may do in the portal is a policy; one customer's, the customer's.
            // Picked from on plans, subscriptions and quotes, not only in settings.
            "ListPortalPolicies" => {
                RouteAuth::RequiresAny(&[PoliciesRead, CatalogRead, SubscriptionsRead, QuotesRead])
            }
            "CreatePortalPolicy" | "UpdatePortalPolicy" | "DeletePortalPolicy" => {
                RouteAuth::Requires(PoliciesManage)
            }
            // Which policy a plan, subscription or quote follows is part of selling it.
            "ListPlanPortalPolicies" => RouteAuth::Requires(CatalogRead),
            "SetPlanPortalPolicy" => RouteAuth::Requires(CatalogManage),
            "GetSubscriptionPortal" => RouteAuth::Requires(SubscriptionsRead),
            "SaveSubscriptionPortal" => RouteAuth::Requires(SubscriptionsManage),
            "GetQuotePortal" => RouteAuth::Requires(QuotesRead),
            "SaveQuotePortal" => RouteAuth::Requires(QuotesManage),
            "GetCustomerPortalOverride" => RouteAuth::Requires(CustomersRead),
            "SaveCustomerPortalOverride" => RouteAuth::Requires(CustomersManage),
            // Read by the customer creation form.
            "ListSignupPlans" | "ListSignupPlanBackfillCustomers" => {
                RouteAuth::Requires(CustomersRead)
            }
            _ => rw(method, CatalogRead, CatalogManage),
        },

        // Who a rule picks: read with the customers, changed by those who manage them.
        "SegmentsService" => rw(method, CustomersRead, CustomersManage),

        // ---- alerting & Signals ----
        "AlertsService" | "SignalsService" => rw(method, AlertsRead, AlertsManage),
        // Apart from alerts: running monitors does not rewrite the plan. Actuals also need
        // analytics:read, checked in the handler.
        "TargetsService" => rw(method, TargetsRead, TargetsManage),

        // ---- the books ----
        "RevenueRecognitionService" | "DatevService" => {
            rw(method, AccountingRead, AccountingManage)
        }
        // Tax reports read the books' invoices; generating one writes nothing.
        "TaxReportsService" => match method {
            "GenerateTaxReport" => RouteAuth::Requires(AccountingRead),
            _ => rw(method, AccountingRead, AccountingManage),
        },
        // Registers and aging read invoices, credit notes and payments, which invoices:read covers.
        "FinanceExportsService" => RouteAuth::Requires(InvoicesRead),

        // ---- read-only analytics & reporting ----
        // Home's attention and outlook rows are filtered per permission by their handlers.
        "StatsService" => match method {
            "HomeAttention" | "HomeOutlook" => RouteAuth::Authenticated,
            _ => RouteAuth::Requires(AnalyticsRead),
        },
        "AnalyticsService" | "ActivityService" | "SavedViewsService" => {
            RouteAuth::Requires(AnalyticsRead)
        }
        // The tenant-wide feed is the audit log: who changed what, governance's to read.
        "ActivityFeedService" => RouteAuth::Requires(OrganizationManage),
        // The definition and the milestones decide every figure, past ones included: a policy.
        // A customer's acquisition is part of the customer record.
        "ActivationService" => match method {
            "UpdateCustomerAcquisition" => RouteAuth::Requires(CustomersManage),
            "UpdateActivationDefinition"
            | "ResetActivationDefinition"
            | "CreateMilestoneDefinition"
            | "UpdateMilestoneDefinition"
            | "ArchiveMilestoneDefinition" => RouteAuth::Requires(PoliciesManage),
            _ => rw(method, AnalyticsRead, AlertsManage),
        },
        // The Pricing Lab reads revenue per customer and writes nothing that bills: a plan draft
        // from a scenario, and a rollout planned from one (written by the rollouts module).
        "PricingSimulationService" => match method {
            "SaveScenarioAsDraft" => RouteAuth::Requires(CatalogManage),
            "CreateRollout" => RouteAuth::Requires(SubscriptionsManage),
            "CreateExperiment"
            | "ListExperiments"
            | "GetExperiment"
            | "UpdateExperiment"
            | "RerunExperiment"
            | "CancelExperiment"
            | "DeleteExperiment"
            | "AddScenario"
            | "UpdateScenario"
            | "RemoveScenario"
            | "ListLeverTargets"
            | "GetScenarioImpact"
            | "ListAccounts"
            | "GetUsageDistribution"
            | "ReplaySubscription" => RouteAuth::Requires(AnalyticsRead),
            _ => return None,
        },

        // SQL reads every billing table, beyond the per-area read permissions. Saved queries,
        // written by someone who holds it, are what dashboards show to analytics readers.
        "SqlQueriesService" => match method {
            "RunSqlSavedQuery" | "ListSqlSavedQueries" => RouteAuth::Requires(AnalyticsRead),
            _ => RouteAuth::Requires(SqlQuery),
        },

        // Raw usage/metering events explorer. Read-only: event ingestion and CSV
        // import run through the metering pipeline and BatchJobsService (developers),
        // not here. Separate from developers so a role can inspect usage without
        // seeing connectors, webhooks or API keys.
        "EventsService" => RouteAuth::Requires(EventsRead),

        // What core screens read from raw events: discovery is part of reading events, a metric's
        // usage part of the catalog, a customer's usage part of the customer record.
        "EventInsightsService" => match method {
            "DiscoverEventCodes"
            | "DiscoverProperties"
            | "DiscoverPropertyValues"
            | "ProfileEventProperties" => RouteAuth::Requires(EventsRead),
            "QueryMetricUsage" => RouteAuth::Requires(CatalogRead),
            "GetCustomerUsage" => RouteAuth::Requires(CustomersRead),
            _ => return None,
        },

        // ---- finance configuration ----
        "BankAccountsService" | "TaxesService" | "CreditUnitsService" => {
            rw(method, BillingSettingsRead, BillingSettingsManage)
        }
        // A correction's annexes are part of the invoice: rebuilding them edits the draft.
        "AnnexTemplatesService" => match method {
            "RegenerateInvoiceAnnexes" => RouteAuth::Requires(InvoicesManage),
            _ => rw(method, BillingSettingsRead, BillingSettingsManage),
        },

        // ---- the workspace ----
        // Channels deliver signals, monitors and reports to the team, configured with them.
        "NotificationChannelsService"
        | "CustomPropertiesService"
        | "CustomPropertyDefinitionsService" => rw(method, SettingsRead, SettingsManage),

        // ---- developers ----
        "ConnectorsService" => match method {
            // Payment methods pick from the connectors, as Integrations lists them.
            "ListConnectors" => RouteAuth::RequiresAny(&[DevelopersRead, BillingSettingsRead]),
            _ => rw(method, DevelopersRead, DevelopersManage),
        },
        "ConnectAdminService" | "ApiTokensService" | "BatchJobsService" | "DataPipelineService" => {
            rw(method, DevelopersRead, DevelopersManage)
        }
        // A workflow acts with the tenant's authority, as an API key does; its definitions and
        // runs hold customer and invoice data and secrets, so reading them is managing too.
        "WorkflowsService" => match method {
            "GetWorkflowCatalog" | "CheckWorkflowDraft" => RouteAuth::Requires(DevelopersRead),
            _ => RouteAuth::Requires(DevelopersManage),
        },
        // Outbound webhooks. The `Get` prefix heuristic would hand the plaintext
        // signing secret (forgeable events) and the stored event payload (customer and
        // invoice data) to a developers:read holder, so both are pinned to manage.
        "WebhooksService" => match method {
            "GetWebhookEndpointSecret" | "GetWebhookDelivery" => {
                RouteAuth::Requires(DevelopersManage)
            }
            _ => rw(method, DevelopersRead, DevelopersManage),
        },

        // Tenant context + reference data every authenticated page needs to
        // render (current tenant, tenant list for the switcher, sandbox seeding
        // banner, available currencies for money formatting). Management stays
        // behind settings. Classifying these as read-gated would 403 restricted
        // roles on the app shell itself, stalling every page.
        "TenantsService" => match method {
            "ListTenants"
            | "GetTenantById"
            | "ActiveTenant"
            | "GetTenantSeedingStatus"
            | "ListTenantCurrencies" => RouteAuth::Authenticated,
            _ => rw(method, SettingsRead, SettingsManage),
        },

        // Invoicing entities: reading the entity (legal name, country, branding,
        // currency) is reference data used across customer/invoice/quote views;
        // creating and editing them, their branding included, is finance configuration.
        "InvoicingEntitiesService" => match method {
            "GetInvoicingEntity" | "ListInvoicingEntities" => RouteAuth::Authenticated,
            _ => rw(method, BillingSettingsRead, BillingSettingsManage),
        },
        // An invoicing-entity setting, served by the consolidation module.
        "InvoiceConsolidationService" => rw(method, BillingSettingsRead, BillingSettingsManage),
        "MultiEntityService" => RouteAuth::Requires(BillingSettingsManage),
        // A customer's parent, served by the account-hierarchy module.
        "CustomerHierarchyService" => RouteAuth::Requires(CustomersManage),

        // ---- customer emails & payment reminders ----
        // Per-invoice and per-customer operations follow their resource; sequences and the
        // dunning policy are policies; sender settings and kind toggles are settings.
        "PaymentRemindersService" => match method {
            "GetInvoiceReminders"
            | "PreviewInvoiceReminderResolution"
            | "GetInvoiceCollection"
            | "GetDunningRecoveryStats" => RouteAuth::Requires(InvoicesRead),
            "PauseInvoiceReminders"
            | "ResumeInvoiceReminders"
            | "StopInvoiceReminders"
            | "RestartInvoiceReminders"
            | "SendInvoiceReminderNow" => RouteAuth::Requires(InvoicesSend),
            "GetCustomerReminderPreference" => RouteAuth::Requires(CustomersRead),
            "SetCustomerReminderPreference" => RouteAuth::Requires(CustomersManage),
            _ => rw(method, PoliciesRead, PoliciesManage),
        },
        // PreviewEmail renders synthetic data (read); PreviewInvoiceEmail reads a real invoice.
        "CustomerEmailsService" => match method {
            "ListSentEmails" | "ListSkippedEmails" | "GetSentEmail" | "PreviewInvoiceEmail" => {
                RouteAuth::Requires(InvoicesRead)
            }
            "ResendEmail" | "ResendUnknownEmail" => RouteAuth::Requires(InvoicesSend),
            "GetPaymentRemindersEnabled" => RouteAuth::Requires(PoliciesRead),
            "SetPaymentRemindersEnabled" => RouteAuth::Requires(PoliciesManage),
            _ => rw(method, SettingsRead, SettingsManage),
        },

        // Gates drive which screens render, for any member.
        "FeaturesService" => RouteAuth::Authenticated,
        // Saved list views hold only per-user UI state (filters/columns/sort), never entity data;
        // the lists they drive stay gated by their own services. Private/shared visibility is
        // enforced in the store.
        "ListViewsService" => RouteAuth::Authenticated,

        // ---- governance ----
        "SecurityAuditService" => RouteAuth::Requires(OrganizationManage),
        "SsoService" => RouteAuth::Requires(OrganizationManage),
        "DomainsService" => RouteAuth::Requires(OrganizationManage),

        "OrganizationsService" => match method {
            // Org selection / creation happen before an org context exists.
            "ListOrganizations" | "CreateOrganization" | "GetCurrentOrganizations" => {
                RouteAuth::Authenticated
            }
            _ => RouteAuth::Requires(OrganizationManage),
        },

        "RbacService" => match method {
            // Role names & the permission vocabulary aren't sensitive: any member
            // may read them to render role badges and populate assignment pickers.
            "ListRoles" | "ListPermissions" => RouteAuth::Authenticated,
            // Assigning a role to a member is a members concern, not a roles one.
            _ => RouteAuth::Requires(MembersManage),
        },
        "CustomRolesService" => RouteAuth::Requires(RolesManage),

        "UsersService" => match method {
            // anonymous
            "InitRegistration"
            | "CompleteRegistration"
            | "InitResetPassword"
            | "ResetPassword"
            | "Login"
            | "VerifyMfa"
            | "StartMfaChallenge"
            | "StartPasskeyLogin"
            | "FinishPasskeyLogin" => RouteAuth::Public,
            // authenticated, user-global or pre-org
            "Me"
            | "AcceptInvite"
            | "OnboardMe"
            | "UpdateUserPreferences"
            | "InitMfaEnrollment"
            | "ConfirmMfaEnrollment"
            | "DisableMfa"
            | "RegenerateMfaRecoveryCodes"
            | "ListPasskeys"
            | "StartPasskeyRegistration"
            | "FinishPasskeyRegistration"
            | "RenamePasskey"
            | "DeletePasskey"
            | "GetUserById"
            | "ListUsers"
            | "LeaveOrganization" => RouteAuth::Authenticated,
            // member governance
            "InviteMember" | "ResendInvite" | "RevokeInvite" | "ListPendingInvites"
            | "RemoveMember" => RouteAuth::Requires(MembersManage),
            // Unlisted: fail closed AND fail CI. A catch-all granting a real
            // permission is what silently gated UpdateUserPreferences behind
            // members:manage — governance a plain Member never holds.
            _ => return None,
        },

        // Licenses a tenant issues to its customers. The activation code is a bearer secret;
        // the signing key is what the tenant's software verifies licenses with.
        "LicensesService" => match method {
            "RotateSigningKey" => RouteAuth::Requires(DevelopersManage),
            "GetActivationCode" => RouteAuth::Requires(SubscriptionsManage),
            _ => rw(method, SubscriptionsRead, SubscriptionsManage),
        },

        // The instance license governs every organization on the instance. Every member sees its
        // status, so the settings tab can say who manages it.
        "LicensingService" => match method {
            "GetLicenseStatus" => RouteAuth::Authenticated,
            _ => RouteAuth::Requires(OrganizationManage),
        },

        "InstanceService" => match method {
            "GetInstance" | "GetInviteDetails" | "GetCountries" => RouteAuth::Public,
            _ => RouteAuth::Authenticated,
        },

        "ConnectClientService" => match method {
            "GetOnboardingInfo" => RouteAuth::Public,
            _ => RouteAuth::Authenticated,
        },

        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;
    use prost_types::FileDescriptorSet;

    fn gm(service: &str, method: &str) -> GrpcServiceMethod {
        GrpcServiceMethod {
            service: service.to_string(),
            method: method.to_string(),
        }
    }

    #[test]
    fn analytics_readers_run_saved_queries_but_never_write_sql() {
        let service = "meteroid.api.sqlqueries.v1.SqlQueriesService";
        for method in ["RunSqlSavedQuery", "ListSqlSavedQueries"] {
            assert_eq!(
                method_auth(&gm(service, method)),
                Some(RouteAuth::Requires(AnalyticsRead)),
                "{method}"
            );
        }
        for method in [
            "RunSqlQuery",
            "ExportSqlQuery",
            "GetSqlSavedQuery",
            "UpdateSqlSavedQuery",
            "GetSqlQueryRun",
        ] {
            assert_eq!(
                method_auth(&gm(service, method)),
                Some(RouteAuth::Requires(SqlQuery)),
                "{method}"
            );
        }
    }

    #[test]
    fn the_books_need_the_accounting_permission() {
        let service = "meteroid.api.revenuerecognition.v1.RevenueRecognitionService";
        assert_eq!(
            method_auth(&gm(service, "GetRevenueRecognitionSetup")),
            Some(RouteAuth::Requires(AccountingRead))
        );
        for method in [
            "CloseMonth",
            "ApproveJournalEntry",
            "UpdateRevenueRecognitionSettings",
        ] {
            assert_eq!(
                method_auth(&gm(service, method)),
                Some(RouteAuth::Requires(AccountingManage)),
                "{method}"
            );
        }
        assert_eq!(
            method_auth(&gm(service, "ExportJournal")),
            Some(RouteAuth::Requires(AccountingRead))
        );
        let datev = "meteroid.api.datev.v1.DatevService";
        assert_eq!(
            method_auth(&gm(datev, "ExportDatevMonth")),
            Some(RouteAuth::Requires(AccountingRead))
        );
        assert_eq!(
            method_auth(&gm(datev, "UpdateDatevSettings")),
            Some(RouteAuth::Requires(AccountingManage))
        );
    }

    /// The fail-proof guarantee: every RPC under `meteroid.api.*` must be
    /// classified. Adding an RPC without a classification here fails CI.
    #[test]
    fn every_api_method_is_classified() {
        let set = FileDescriptorSet::decode(meteroid_grpc::_reflection::FILE_DESCRIPTOR_SET)
            .expect("decode descriptor set");

        let mut unclassified = Vec::new();
        for file in &set.file {
            let package = file.package();
            if !package.starts_with("meteroid.api.") {
                continue;
            }
            for service in &file.service {
                let full_service = format!("{package}.{}", service.name());
                for method in &service.method {
                    if method_auth(&gm(&full_service, method.name())).is_none() {
                        unclassified.push(format!("{full_service}/{}", method.name()));
                    }
                }
            }
        }

        assert!(
            unclassified.is_empty(),
            "these meteroid.api.* RPCs have no RBAC classification in method_auth() — \
             add each to server/auth/rbac.rs:\n{}",
            unclassified.join("\n")
        );
    }

    /// A user editing their own row is not governance. These are keyed by the
    /// caller's own id, so requiring a permission locks a plain Member out of
    /// their own account.
    #[test]
    fn self_service_user_routes_need_no_permission() {
        let member = RolePermissions::from_codes(Vec::<&str>::new());
        for method in [
            "Me",
            "OnboardMe",
            "UpdateUserPreferences",
            "InitMfaEnrollment",
            "DisableMfa",
            "LeaveOrganization",
        ] {
            let sm = gm("meteroid.api.users.v1.UsersService", method);
            assert_eq!(
                method_auth(&sm),
                Some(RouteAuth::Authenticated),
                "{method} should not require a permission"
            );
            assert!(enforce(&sm, &member).is_ok(), "{method} denied to a member");
        }

        // Governance on the same service still is.
        let sm = gm("meteroid.api.users.v1.UsersService", "RemoveMember");
        assert_eq!(method_auth(&sm), Some(RouteAuth::Requires(MembersManage)));
        assert!(enforce(&sm, &member).is_err());
    }

    #[test]
    fn webhook_secrets_and_payloads_need_developers_manage() {
        let reader = RolePermissions::Set(vec![DevelopersRead]);
        let legacy_reader = RolePermissions::from_codes(["settings:read"]);
        for method in ["GetWebhookEndpointSecret", "GetWebhookDelivery"] {
            let sm = gm("meteroid.api.webhooks.out.v1.WebhooksService", method);
            assert_eq!(
                method_auth(&sm),
                Some(RouteAuth::Requires(DevelopersManage)),
                "{method} must not be a read"
            );
            assert!(
                enforce(&sm, &reader).is_err(),
                "{method} was granted to developers:read"
            );
            assert!(enforce(&sm, &legacy_reader).is_err(), "{method}");
        }

        let list = gm(
            "meteroid.api.webhooks.out.v1.WebhooksService",
            "ListWebhookEndpoints",
        );
        assert_eq!(
            method_auth(&list),
            Some(RouteAuth::Requires(DevelopersRead))
        );
        assert!(enforce(&list, &reader).is_ok());
        assert!(enforce(&list, &legacy_reader).is_ok());
        assert!(enforce(&list, &RolePermissions::Set(vec![SettingsManage])).is_err());
    }

    /// Where each service of the former `settings:*` went. A role stored with the legacy
    /// code reaches every one of them; a role holding one piece reaches only its own.
    #[test]
    fn settings_split_into_developers_finance_policies_and_settings() {
        let cases: &[(&str, &str, Permission)] = &[
            ("ApiTokensService", "ListApiTokens", DevelopersRead),
            ("ApiTokensService", "CreateApiToken", DevelopersManage),
            ("WebhooksService", "CreateWebhookEndpoint", DevelopersManage),
            ("ConnectorsService", "ConnectHubspot", DevelopersManage),
            ("ConnectAdminService", "ListOAuthApps", DevelopersRead),
            ("BatchJobsService", "CreateBatchJob", DevelopersManage),
            ("BatchJobsService", "ListBatchJobs", DevelopersRead),
            ("DataPipelineService", "GetDataPipeline", DevelopersRead),
            ("DataPipelineService", "RunDataPipeline", DevelopersManage),
            ("WorkflowsService", "GetWorkflowCatalog", DevelopersRead),
            ("WorkflowsService", "ListWorkflows", DevelopersManage),
            ("LicensesService", "RotateSigningKey", DevelopersManage),
            (
                "BankAccountsService",
                "ListBankAccounts",
                BillingSettingsRead,
            ),
            ("TaxesService", "CreateTaxRate", BillingSettingsManage),
            ("CreditUnitsService", "ListCreditUnits", BillingSettingsRead),
            (
                "InvoicingEntitiesService",
                "UpdateInvoicingEntity",
                BillingSettingsManage,
            ),
            (
                "InvoicingEntitiesService",
                "UploadInvoicingEntityLogo",
                BillingSettingsManage,
            ),
            (
                "MultiEntityService",
                "CreateInvoicingEntity",
                BillingSettingsManage,
            ),
            (
                "InvoiceConsolidationService",
                "GetInvoiceConsolidation",
                BillingSettingsRead,
            ),
            (
                "AnnexTemplatesService",
                "CreateAnnexTemplate",
                BillingSettingsManage,
            ),
            (
                "PaymentRemindersService",
                "ListPaymentReminderSequences",
                PoliciesRead,
            ),
            (
                "PaymentRemindersService",
                "UpdateDunningPolicy",
                PoliciesManage,
            ),
            (
                "CustomerEmailsService",
                "SetPaymentRemindersEnabled",
                PoliciesManage,
            ),
            ("RenewalsService", "GetRenewalSettings", PoliciesRead),
            ("RenewalsService", "UpdateRenewalSettings", PoliciesManage),
            (
                "QuoteApprovalsService",
                "ListQuoteApprovalRules",
                PoliciesRead,
            ),
            (
                "QuoteApprovalsService",
                "CreateQuoteApprovalRule",
                PoliciesManage,
            ),
            (
                "ActivationService",
                "UpdateActivationDefinition",
                PoliciesManage,
            ),
            (
                "ActivationService",
                "CreateMilestoneDefinition",
                PoliciesManage,
            ),
            ("TenantsService", "UpdateTenant", SettingsManage),
            (
                "CustomerEmailsService",
                "UpdateEmailSettings",
                SettingsManage,
            ),
            (
                "NotificationChannelsService",
                "ListNotificationChannels",
                SettingsRead,
            ),
            (
                "CustomPropertyDefinitionsService",
                "CreateCustomPropertyDefinition",
                SettingsManage,
            ),
            (
                "CustomPropertiesService",
                "ListCustomPropertyDefinitions",
                SettingsRead,
            ),
        ];
        let legacy = RolePermissions::from_codes(["settings:manage"]);
        let legacy_reader = RolePermissions::from_codes(["settings:read"]);
        for &(service, method, permission) in cases {
            let sm = gm(service, method);
            assert_eq!(
                method_auth(&sm),
                Some(RouteAuth::Requires(permission)),
                "{service}/{method}"
            );
            assert!(
                enforce(&sm, &legacy).is_ok(),
                "{method} denied to settings:manage"
            );
            assert_eq!(
                enforce(&sm, &legacy_reader).is_ok(),
                permission.code().ends_with(":read"),
                "{method} for legacy settings:read"
            );
            assert!(enforce(&sm, &RolePermissions::Set(vec![permission])).is_ok());
            for other in [
                SettingsManage,
                DevelopersManage,
                BillingSettingsManage,
                PoliciesManage,
            ] {
                if !permission.is_implied_by(other) && permission != other {
                    assert!(
                        enforce(&sm, &RolePermissions::Set(vec![other])).is_err(),
                        "{method} granted to {other:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn connectors_are_listed_for_developers_and_payment_methods() {
        let sm = gm(
            "meteroid.api.connectors.v1.ConnectorsService",
            "ListConnectors",
        );
        assert_eq!(
            method_auth(&sm),
            Some(RouteAuth::RequiresAny(&[
                DevelopersRead,
                BillingSettingsRead
            ]))
        );
        assert!(enforce(&sm, &RolePermissions::Set(vec![DevelopersRead])).is_ok());
        assert!(enforce(&sm, &RolePermissions::Set(vec![BillingSettingsManage])).is_ok());
        assert!(enforce(&sm, &RolePermissions::Set(vec![SettingsManage])).is_err());
        assert!(enforce(&sm, &RolePermissions::Set(vec![CustomersRead])).is_err());
    }

    #[test]
    fn payments_and_sending_are_apart_from_editing_invoices() {
        let invoices = |m| gm("meteroid.api.invoices.v1.InvoicesService", m);
        for (sm, permission) in [
            (invoices("AddManualPaymentTransaction"), PaymentsManage),
            (invoices("MarkInvoiceAsPaid"), PaymentsManage),
            (invoices("RefundTransaction"), PaymentsManage),
            (invoices("RecordOfflineRefund"), PaymentsManage),
            (invoices("ReverseManualPayment"), PaymentsManage),
            (invoices("GenerateInvoicePaymentToken"), InvoicesSend),
            (invoices("FinalizeInvoice"), InvoicesManage),
            (invoices("VoidInvoice"), InvoicesManage),
            (invoices("CreateInvoice"), InvoicesManage),
            (invoices("GetInvoice"), InvoicesRead),
            (
                gm(
                    "meteroid.api.creditnotes.v1.CreditNotesService",
                    "CreateCreditNote",
                ),
                InvoicesManage,
            ),
            (
                gm("meteroid.api.wallets.v1.WalletsService", "GrantCredit"),
                PaymentsManage,
            ),
            (
                gm("meteroid.api.wallets.v1.WalletsService", "RemoveCredit"),
                PaymentsManage,
            ),
            (
                gm(
                    "meteroid.api.wallets.v1.WalletsService",
                    "ListCustomerWallets",
                ),
                InvoicesRead,
            ),
            (
                gm(
                    "meteroid.api.customeremails.v1.CustomerEmailsService",
                    "ResendEmail",
                ),
                InvoicesSend,
            ),
            (
                gm(
                    "meteroid.api.paymentreminders.v1.PaymentRemindersService",
                    "PauseInvoiceReminders",
                ),
                InvoicesSend,
            ),
        ] {
            assert_eq!(
                method_auth(&sm),
                Some(RouteAuth::Requires(permission)),
                "{}",
                sm.method
            );
        }

        let editor = RolePermissions::Set(vec![InvoicesManage]);
        let sender = RolePermissions::Set(vec![InvoicesSend]);
        let cashier = RolePermissions::Set(vec![PaymentsManage]);
        assert!(enforce(&invoices("FinalizeInvoice"), &editor).is_ok());
        assert!(enforce(&invoices("MarkInvoiceAsPaid"), &editor).is_err());
        assert!(enforce(&invoices("GenerateInvoicePaymentToken"), &editor).is_err());
        assert!(enforce(&invoices("MarkInvoiceAsPaid"), &cashier).is_ok());
        assert!(enforce(&invoices("FinalizeInvoice"), &cashier).is_err());
        // Sending implies reading the invoice, never editing or paying it.
        assert!(enforce(&invoices("GetInvoice"), &sender).is_ok());
        assert!(enforce(&invoices("ListInvoices"), &sender).is_ok());
        assert!(enforce(&invoices("FinalizeInvoice"), &sender).is_err());
        assert!(enforce(&invoices("RefundTransaction"), &sender).is_err());

        // A role stored before the split keeps paying, refunding and sending.
        let legacy = RolePermissions::from_codes(["billing:invoices:manage"]);
        for method in [
            "RefundTransaction",
            "MarkInvoiceAsPaid",
            "GenerateInvoicePaymentToken",
        ] {
            assert!(enforce(&invoices(method), &legacy).is_ok(), "{method}");
        }
        let stored_now = RolePermissions::from_codes([Permission::InvoicesManage.stored_code()]);
        assert!(enforce(&invoices("RefundTransaction"), &stored_now).is_err());
    }

    #[test]
    fn tax_reports_are_read_with_the_books() {
        let service = "meteroid.api.taxreports.v1.TaxReportsService";
        for method in [
            "GenerateTaxReport",
            "ExportTaxReport",
            "ListTaxReportTransactions",
            "ExportTaxReportFile",
        ] {
            let sm = gm(service, method);
            assert_eq!(
                method_auth(&sm),
                Some(RouteAuth::Requires(AccountingRead)),
                "{method}"
            );
            assert!(enforce(&sm, &RolePermissions::read_only()).is_ok());
            assert!(enforce(&sm, &RolePermissions::Set(vec![BillingSettingsManage])).is_err());
        }
    }

    #[test]
    fn finance_exports_are_read_with_the_invoices() {
        let service = "meteroid.api.financeexports.v1.FinanceExportsService";
        for method in [
            "ExportInvoiceRegister",
            "ExportArAging",
            "ExportPaymentRegister",
            "GetFinanceExport",
        ] {
            let sm = gm(service, method);
            assert_eq!(
                method_auth(&sm),
                Some(RouteAuth::Requires(InvoicesRead)),
                "{method}"
            );
            assert!(enforce(&sm, &RolePermissions::read_only()).is_ok());
            assert!(enforce(&sm, &RolePermissions::Set(vec![AccountingRead])).is_err());
        }
    }

    #[test]
    fn the_audit_log_is_governance_and_customer_activity_analytics() {
        let feed = gm(
            "meteroid.api.activity.v1.ActivityFeedService",
            "ListActivity",
        );
        assert_eq!(
            method_auth(&feed),
            Some(RouteAuth::Requires(OrganizationManage))
        );
        assert!(enforce(&feed, &RolePermissions::member_default()).is_err());
        assert!(enforce(&feed, &RolePermissions::read_only()).is_err());
        assert!(enforce(&feed, &RolePermissions::Set(vec![OrganizationManage])).is_ok());
        for method in ["ListEntityActivity", "GetSentEmail"] {
            let sm = gm("meteroid.api.activity.v1.ActivityService", method);
            assert_eq!(method_auth(&sm), Some(RouteAuth::Requires(AnalyticsRead)));
        }
        for service in [
            "meteroid.api.security.v1.SecurityAuditService",
            "meteroid.api.sso.v1.SsoService",
        ] {
            assert_eq!(
                method_auth(&gm(service, "Any")),
                Some(RouteAuth::Requires(OrganizationManage))
            );
        }
    }

    #[test]
    fn home_figures_need_analytics_and_its_lists_any_member() {
        let stats = |m| gm("meteroid.api.stats.v1.StatsService", m);
        let nobody = RolePermissions::none();
        for method in ["HomeFigures", "HomeMovers", "GeneralStats", "MrrLog"] {
            assert_eq!(
                method_auth(&stats(method)),
                Some(RouteAuth::Requires(AnalyticsRead)),
                "{method}"
            );
            assert!(enforce(&stats(method), &nobody).is_err(), "{method}");
        }
        for method in ["HomeAttention", "HomeOutlook"] {
            assert_eq!(
                method_auth(&stats(method)),
                Some(RouteAuth::Authenticated),
                "{method}"
            );
            assert!(enforce(&stats(method), &nobody).is_ok(), "{method}");
        }
    }

    #[test]
    fn resource_read_write_split() {
        assert_eq!(
            method_auth(&gm(
                "meteroid.api.customers.v1.CustomersService",
                "ListCustomers"
            )),
            Some(RouteAuth::Requires(CustomersRead))
        );
        assert_eq!(
            method_auth(&gm(
                "meteroid.api.customers.v1.CustomersService",
                "CreateCustomer"
            )),
            Some(RouteAuth::Requires(CustomersManage))
        );
        // Account ownership: assigning is a mutation -> customers:manage;
        // reading the owner rides customers:read via the Customer read path. Verb-based,
        // so no new permission code.
        assert_eq!(
            method_auth(&gm(
                "meteroid.api.customers.v1.CustomersService",
                "AssignCustomerOwner"
            )),
            Some(RouteAuth::Requires(CustomersManage))
        );
        assert_eq!(
            method_auth(&gm(
                "meteroid.api.spendlimits.v1.SpendLimitsService",
                "ListSpendLimits"
            )),
            Some(RouteAuth::Requires(CustomersRead))
        );
        let consolidation = "meteroid.api.consolidation.v1.InvoiceConsolidationService";
        assert_eq!(
            method_auth(&gm(consolidation, "GetInvoiceConsolidation")),
            Some(RouteAuth::Requires(BillingSettingsRead))
        );
        // Same permission as editing the invoicing entity it used to be a field of.
        assert_eq!(
            method_auth(&gm(consolidation, "SetInvoiceConsolidation")),
            Some(RouteAuth::Requires(BillingSettingsManage))
        );
    }

    #[test]
    fn starting_customers_on_the_signup_plan_subscribes_them() {
        let service = "meteroid.api.selfserve.v1.SelfServeJourneyService";
        assert_eq!(
            method_auth(&gm(service, "StartSignupPlanBackfill")),
            Some(RouteAuth::Requires(SubscriptionsManage))
        );
        assert_eq!(
            method_auth(&gm(service, "PreviewSignupPlanBackfill")),
            Some(RouteAuth::Requires(CatalogRead))
        );
        assert_eq!(
            method_auth(&gm(service, "ListSignupPlans")),
            Some(RouteAuth::Requires(CustomersRead))
        );
        assert_eq!(
            method_auth(&gm(service, "ListSignupPlanBackfillCustomers")),
            Some(RouteAuth::Requires(CustomersRead))
        );
        assert_eq!(
            method_auth(&gm(service, "UpdatePortalPolicy")),
            Some(RouteAuth::Requires(PoliciesManage))
        );
        assert_eq!(
            method_auth(&gm(service, "SaveSubscriptionPortal")),
            Some(RouteAuth::Requires(SubscriptionsManage))
        );
        assert_eq!(
            method_auth(&gm(
                "meteroid.api.selfserve.v1.PortalAccountService",
                "SavePortalAccount"
            )),
            Some(RouteAuth::Requires(PoliciesManage))
        );
        assert_eq!(
            method_auth(&gm(service, "SaveCustomerPortalOverride")),
            Some(RouteAuth::Requires(CustomersManage))
        );
    }

    #[test]
    fn billing_areas_require_their_own_permission() {
        let create_sub = gm(
            "meteroid.api.subscriptions.v1.SubscriptionsService",
            "CreateSubscription",
        );
        assert_eq!(
            method_auth(&create_sub),
            Some(RouteAuth::Requires(SubscriptionsManage))
        );
        // A subscriptions-only role cannot touch invoices, and vice versa.
        let subs_only = RolePermissions::from_codes(["billing:subscriptions:manage"]);
        assert!(enforce(&create_sub, &subs_only).is_ok());
        let end_trial = gm(
            "meteroid.api.trials.v1.SubscriptionTrialsService",
            "EndTrial",
        );
        assert_eq!(
            method_auth(&end_trial),
            Some(RouteAuth::Requires(SubscriptionsManage))
        );
        assert!(enforce(&end_trial, &subs_only).is_ok());
        let offers = |m| gm("meteroid.api.offers.v1.OffersService", m);
        for (method, permission) in [
            ("ApplyOffer", SubscriptionsManage),
            ("RedeemCoupon", SubscriptionsManage),
            ("EndGrant", SubscriptionsManage),
            ("EndCouponRedemption", SubscriptionsManage),
            ("ListGrants", SubscriptionsRead),
            ("CreateOffer", CatalogManage),
            ("UnarchiveOffer", CatalogManage),
            ("SetPlanStartOffer", CatalogManage),
            ("GetPlanStartOffer", CatalogRead),
        ] {
            assert_eq!(
                method_auth(&offers(method)),
                Some(RouteAuth::Requires(permission)),
                "{method}"
            );
        }
        assert!(enforce(&offers("ApplyOffer"), &subs_only).is_ok());
        assert!(enforce(&offers("CreateOffer"), &subs_only).is_err());
        for (service, method, read) in [
            (
                "meteroid.api.invoices.v1.InvoicesService",
                "ListInvoices",
                InvoicesRead,
            ),
            (
                "meteroid.api.creditnotes.v1.CreditNotesService",
                "ListCreditNotes",
                InvoicesRead,
            ),
            (
                "meteroid.api.quotes.v1.QuotesService",
                "ListQuotes",
                QuotesRead,
            ),
            (
                "meteroid.api.quotes.v1.QuotesService",
                "PreviewQuotePortal",
                QuotesRead,
            ),
            (
                "meteroid.api.wallets.v1.WalletsService",
                "ListCustomerWallets",
                InvoicesRead,
            ),
            (
                "meteroid.api.walletcontrols.v1.WalletControlsService",
                "ListCustomerCreditOutlooks",
                InvoicesRead,
            ),
        ] {
            let sm = gm(service, method);
            assert_eq!(method_auth(&sm), Some(RouteAuth::Requires(read)));
            assert!(enforce(&sm, &subs_only).is_err());
        }
        // Pre-split roles retain access to every billing area.
        let legacy = RolePermissions::from_codes(["billing:manage"]);
        assert!(enforce(&create_sub, &legacy).is_ok());
        assert!(
            enforce(
                &gm("meteroid.api.invoices.v1.InvoicesService", "RefreshInvoice"),
                &legacy
            )
            .is_ok()
        );
    }

    #[test]
    fn event_insights_follow_what_they_read() {
        let service = "meteroid.api.eventinsights.v1.EventInsightsService";
        for (method, permission) in [
            ("DiscoverEventCodes", EventsRead),
            ("DiscoverProperties", EventsRead),
            ("DiscoverPropertyValues", EventsRead),
            ("ProfileEventProperties", EventsRead),
            ("QueryMetricUsage", CatalogRead),
            ("GetCustomerUsage", CustomersRead),
        ] {
            assert_eq!(
                method_auth(&gm(service, method)),
                Some(RouteAuth::Requires(permission)),
                "{method}"
            );
        }
        assert_eq!(method_auth(&gm(service, "Unknown")), None);
    }

    #[test]
    fn events_require_events_read_not_settings() {
        let sm = gm("meteroid.api.events.v1.EventsService", "SearchEvents");
        assert_eq!(method_auth(&sm), Some(RouteAuth::Requires(EventsRead)));
        // A settings role no longer implies visibility into raw usage events.
        assert!(enforce(&sm, &RolePermissions::from_codes(["settings:manage"])).is_err());
        assert!(enforce(&sm, &RolePermissions::from_codes(["events:read"])).is_ok());
    }

    #[test]
    fn signals_classification() {
        let alerts = |m| gm("meteroid.api.alerts.v1.AlertsService", m);
        let signals = |m| gm("meteroid.api.signals.v1.SignalsService", m);
        let support = RolePermissions::read_only();

        for sm in [
            signals("ListSignals"),
            signals("GetSignal"),
            signals("GetSignalReplay"),
        ] {
            assert_eq!(method_auth(&sm), Some(RouteAuth::Requires(AlertsRead)));
            assert!(
                enforce(&sm, &support).is_ok(),
                "{} denied read-only",
                sm.method
            );
        }

        for sm in [signals("DismissSignals"), alerts("UpdateBuiltinSignal")] {
            assert_eq!(method_auth(&sm), Some(RouteAuth::Requires(AlertsManage)));
            assert!(
                enforce(&sm, &support).is_err(),
                "{} allowed read-only",
                sm.method
            );
            assert!(enforce(&sm, &RolePermissions::from_codes(["alerts:manage"])).is_ok());
        }

        // A monitor's chart is a read; muting it is managing it.
        assert_eq!(
            method_auth(&alerts("GetMonitorSeries")),
            Some(RouteAuth::Requires(AlertsRead))
        );
        assert_eq!(
            method_auth(&alerts("MuteAlertDefinition")),
            Some(RouteAuth::Requires(AlertsManage))
        );
        assert_eq!(
            method_auth(&alerts("PreviewMonitorSeries")),
            Some(RouteAuth::Requires(AlertsRead))
        );

        let targets = |m| gm("meteroid.api.targets.v1.TargetsService", m);
        for sm in [
            targets("ListTargets"),
            targets("GetTarget"),
            targets("ListTargetPeriods"),
            targets("ListPlanChanges"),
        ] {
            assert_eq!(method_auth(&sm), Some(RouteAuth::Requires(TargetsRead)));
            assert!(
                enforce(&sm, &support).is_ok(),
                "{} denied read-only",
                sm.method
            );
        }
        let monitors_only = RolePermissions::from_codes(["alerts:manage", "analytics:read"]);
        for sm in [
            targets("CreateTarget"),
            targets("UpdateTarget"),
            targets("DeleteTarget"),
            targets("ImportTargets"),
            targets("LoadDemoPlan"),
        ] {
            assert_eq!(method_auth(&sm), Some(RouteAuth::Requires(TargetsManage)));
            assert!(
                enforce(&sm, &support).is_err(),
                "{} allowed read-only",
                sm.method
            );
            assert!(
                enforce(&sm, &monitors_only).is_err(),
                "{} allowed to a role that manages alerts only",
                sm.method
            );
        }

        let assign_owner = gm(
            "meteroid.api.customers.v1.CustomersService",
            "AssignCustomerOwner",
        );
        assert_eq!(
            method_auth(&assign_owner),
            Some(RouteAuth::Requires(CustomersManage))
        );
        assert!(
            enforce(
                &assign_owner,
                &RolePermissions::from_codes(["alerts:manage"])
            )
            .is_err()
        );
    }

    #[test]
    fn customer_emails_split_between_settings_and_invoices() {
        const SVC: &str = "meteroid.api.customeremails.v1.CustomerEmailsService";
        let settings_read = RolePermissions::Set(vec![SettingsRead]);
        let invoices_read = RolePermissions::Set(vec![InvoicesRead]);

        for (method, permission) in [
            ("GetEmailSettings", SettingsRead),
            ("ListEmailVariables", SettingsRead),
            ("PreviewEmail", SettingsRead),
            ("UpdateEmailSettings", SettingsManage),
            ("SetEmailKindEnabled", SettingsManage),
            ("GetPaymentRemindersEnabled", PoliciesRead),
            ("SetPaymentRemindersEnabled", PoliciesManage),
            ("SetEmailKindAudience", SettingsManage),
            ("ClearEmailKindAudience", SettingsManage),
            ("PreviewEmailKindAudience", SettingsRead),
            ("SendTestEmail", SettingsManage),
            ("ListSentEmails", InvoicesRead),
            ("ListSkippedEmails", InvoicesRead),
            ("GetSentEmail", InvoicesRead),
            ("PreviewInvoiceEmail", InvoicesRead),
            ("ResendEmail", InvoicesSend),
            ("ResendUnknownEmail", InvoicesSend),
        ] {
            assert_eq!(
                method_auth(&gm(SVC, method)),
                Some(RouteAuth::Requires(permission)),
                "{method}"
            );
        }

        // Synthetic previews are a settings read; previews of a real invoice are not.
        assert!(enforce(&gm(SVC, "PreviewEmail"), &settings_read).is_ok());
        assert!(enforce(&gm(SVC, "PreviewInvoiceEmail"), &settings_read).is_err());
        assert!(enforce(&gm(SVC, "PreviewInvoiceEmail"), &invoices_read).is_ok());
        assert!(enforce(&gm(SVC, "GetSentEmail"), &invoices_read).is_ok());
        assert!(enforce(&gm(SVC, "GetEmailSettings"), &invoices_read).is_err());
        // "Send to" rules are entity settings: a settings reader previews, only a manager writes.
        assert!(enforce(&gm(SVC, "PreviewEmailKindAudience"), &settings_read).is_ok());
        assert!(enforce(&gm(SVC, "SetEmailKindAudience"), &settings_read).is_err());
        assert!(enforce(&gm(SVC, "ClearEmailKindAudience"), &settings_read).is_err());
        // Recovering a delivery-unknown email is sending an invoice, like a resend.
        let sender = RolePermissions::Set(vec![InvoicesSend]);
        assert!(enforce(&gm(SVC, "ResendUnknownEmail"), &sender).is_ok());
        assert!(
            enforce(
                &gm(SVC, "ResendUnknownEmail"),
                &RolePermissions::Set(vec![InvoicesManage])
            )
            .is_err()
        );
        assert!(enforce(&gm(SVC, "ResendUnknownEmail"), &invoices_read).is_err());
        assert!(enforce(&gm(SVC, "ResendUnknownEmail"), &settings_read).is_err());
    }

    #[test]
    fn payment_reminders_follow_their_resource() {
        const SVC: &str = "meteroid.api.paymentreminders.v1.PaymentRemindersService";
        for (method, permission) in [
            ("ListPaymentReminderSequences", PoliciesRead),
            ("GetPaymentReminderSequence", PoliciesRead),
            ("PreviewPaymentReminderAudience", PoliciesRead),
            ("CreatePaymentReminderSequence", PoliciesManage),
            ("UpdatePaymentReminderSequence", PoliciesManage),
            ("ReorderPaymentReminderSequences", PoliciesManage),
            ("ArchivePaymentReminderSequence", PoliciesManage),
            ("GetDunningPolicy", PoliciesRead),
            ("UpdateDunningPolicy", PoliciesManage),
            ("GetInvoiceReminders", InvoicesRead),
            ("PreviewInvoiceReminderResolution", InvoicesRead),
            ("GetInvoiceCollection", InvoicesRead),
            ("GetDunningRecoveryStats", InvoicesRead),
            ("PauseInvoiceReminders", InvoicesSend),
            ("ResumeInvoiceReminders", InvoicesSend),
            ("StopInvoiceReminders", InvoicesSend),
            ("RestartInvoiceReminders", InvoicesSend),
            ("SendInvoiceReminderNow", InvoicesSend),
            ("GetCustomerReminderPreference", CustomersRead),
            ("SetCustomerReminderPreference", CustomersManage),
        ] {
            assert_eq!(
                method_auth(&gm(SVC, method)),
                Some(RouteAuth::Requires(permission)),
                "{method}"
            );
        }

        let customers_only = RolePermissions::from_codes(["customers:read"]);
        assert!(enforce(&gm(SVC, "GetCustomerReminderPreference"), &customers_only).is_ok());
        assert!(enforce(&gm(SVC, "ListPaymentReminderSequences"), &customers_only).is_err());
    }

    #[test]
    fn unknown_service_is_denied() {
        assert_eq!(
            method_auth(&gm("meteroid.api.unknown.v1.GhostService", "Do")),
            None
        );
    }

    #[test]
    fn member_denied_governance_admin_allowed() {
        let sm = gm(
            "meteroid.api.rbac.v1.CustomRolesService",
            "CreateCustomRole",
        );
        assert!(enforce(&sm, &RolePermissions::All).is_ok());
        assert!(enforce(&sm, &RolePermissions::member_default()).is_err());
    }

    #[test]
    fn module_owned_services_follow_their_module_policy() {
        let sm = gm(
            "meteroid.admin.platform.v1.PlatformAdminService",
            "ListOrganizations",
        );
        let policies = [RoutePolicy {
            service: "meteroid.admin.platform.v1.PlatformAdminService",
            auth: |_| Some(RouteAuth::Authenticated),
        }];
        assert!(enforce(&sm, &RolePermissions::member_default()).is_err());
        assert!(enforce_with(&sm, &RolePermissions::member_default(), &policies).is_ok());
    }

    #[test]
    fn a_method_a_module_leaves_unclassified_is_denied_even_to_admins() {
        let policies = [RoutePolicy {
            service: "meteroid.api.ghost.v1.GhostService",
            auth: |method| match method {
                "GetGhost" => Some(RouteAuth::Authenticated),
                _ => None,
            },
        }];
        let get = gm("meteroid.api.ghost.v1.GhostService", "GetGhost");
        let other = gm("meteroid.api.ghost.v1.GhostService", "DeleteGhost");
        assert_eq!(route_auth(&get, &policies), Some(RouteAuth::Authenticated));
        assert_eq!(route_auth(&other, &policies), None);
        assert!(enforce_with(&other, &RolePermissions::All, &policies).is_err());
    }
}
