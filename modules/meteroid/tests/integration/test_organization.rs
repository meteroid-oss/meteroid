use crate::helpers;
use crate::helpers::tenants::{add_customer, production_tenant};
use crate::meteroid_it;
use crate::meteroid_it::container::SeedLevel;
use meteroid_grpc::meteroid::api;

#[tokio::test]
async fn test_delete_organization() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;

    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    // The admin user starts as a member of the seeded organization.
    let before = clients
        .organizations
        .clone()
        .list_organizations(api::organizations::v1::ListOrganizationsRequest {})
        .await
        .unwrap()
        .into_inner()
        .organizations;
    assert_eq!(before.len(), 1);

    clients
        .organizations
        .clone()
        .delete_organization(api::organizations::v1::DeleteOrganizationRequest {})
        .await
        .unwrap();

    // Everything under it is gone: the user is no longer a member of any org.
    let after = clients
        .organizations
        .clone()
        .list_organizations(api::organizations::v1::ListOrganizationsRequest {})
        .await
        .unwrap()
        .into_inner()
        .organizations;
    assert!(after.is_empty());
}

/// Every new organization gets a Production tenant: while it has no customer nor invoice, the
/// organization can still be deleted, the tenant leaving production first.
#[tokio::test]
async fn test_delete_organization_with_an_empty_production_tenant() {
    use common_domain::ids::TenantId;
    use diesel_models::tenants::TenantRow;
    use std::str::FromStr;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    let prod = production_tenant(&clients).await;

    clients
        .organizations
        .clone()
        .delete_organization(api::organizations::v1::DeleteOrganizationRequest {})
        .await
        .unwrap();

    let orgs = clients
        .organizations
        .clone()
        .list_organizations(api::organizations::v1::ListOrganizationsRequest {})
        .await
        .unwrap()
        .into_inner()
        .organizations;
    assert!(orgs.is_empty());
    let row = TenantRow::find_by_id(
        &mut setup.store.get_conn().await.unwrap(),
        TenantId::from_str(&prod.id).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        (row.environment, row.status),
        (
            diesel_models::enums::TenantEnvironmentEnum::Development,
            diesel_models::enums::TenantStatusEnum::PendingDeletion
        )
    );
}

/// A Production tenant that has billed someone keeps its organization.
#[tokio::test]
async fn test_delete_organization_blocked_by_a_production_tenant_with_customers() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    let prod = production_tenant(&clients).await;
    add_customer(&meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        &prod.slug,
    ))
    .await;

    let err = clients
        .organizations
        .clone()
        .delete_organization(api::organizations::v1::DeleteOrganizationRequest {})
        .await
        .unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
    assert!(
        err.message().contains("has customers or invoices"),
        "{err:?}"
    );

    // The organization is untouched.
    let orgs = clients
        .organizations
        .clone()
        .list_organizations(api::organizations::v1::ListOrganizationsRequest {})
        .await
        .unwrap()
        .into_inner()
        .organizations;
    assert_eq!(orgs.len(), 1);
}

#[tokio::test]
async fn test_oss_holds_one_workspace_tenant() {
    helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let modules = meteroid::module::Modules::core();
    let instance = modules.edition.instance();
    let setup = meteroid_it::container::start_meteroid_with_modules(
        database,
        SeedLevel::MINIMAL,
        instance,
        modules,
    )
    .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    );

    // The seed's Development tenant is the one.
    let refused = clients
        .tenants
        .clone()
        .create_tenant(api::tenants::v1::CreateTenantRequest {
            name: "Staging".to_string(),
            environment: api::tenants::v1::TenantEnvironmentEnum::Staging as i32,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: None,
            sandbox_template: None,
        })
        .await
        .unwrap_err();
    assert_eq!(
        refused.code(),
        tonic::Code::FailedPrecondition,
        "{refused:?}"
    );
}

#[tokio::test]
async fn test_delete_tenant_and_last_drops_organization() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;

    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    // 1 == STAGING (non-prod, no sandbox seeding). The seed already has one
    // Development tenant ("testslug"), so the org now has two tenants.
    clients
        .tenants
        .clone()
        .create_tenant(api::tenants::v1::CreateTenantRequest {
            name: "Staging".to_string(),
            environment: 1,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: None,
            sandbox_template: None,
        })
        .await
        .unwrap();

    let tenants = clients
        .tenants
        .clone()
        .list_tenants(api::tenants::v1::ListTenantsRequest {})
        .await
        .unwrap()
        .into_inner()
        .tenants;
    assert_eq!(tenants.len(), 2);

    // Delete the non-active tenant first (keeps the request's tenant context valid).
    let staging = tenants.iter().find(|t| t.slug != "testslug").unwrap();
    let deleted = clients
        .tenants
        .clone()
        .delete_tenant(api::tenants::v1::DeleteTenantRequest {
            tenant_id: staging.id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(!deleted.organization_deleted);

    let remaining = clients
        .tenants
        .clone()
        .list_tenants(api::tenants::v1::ListTenantsRequest {})
        .await
        .unwrap()
        .into_inner()
        .tenants;
    assert_eq!(remaining.len(), 1);

    // Dropping the last tenant drops the organization.
    let deleted_last = clients
        .tenants
        .clone()
        .delete_tenant(api::tenants::v1::DeleteTenantRequest {
            tenant_id: remaining[0].id.clone(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(deleted_last.organization_deleted);

    let orgs = clients
        .organizations
        .clone()
        .list_organizations(api::organizations::v1::ListOrganizationsRequest {})
        .await
        .unwrap()
        .into_inner()
        .organizations;
    assert!(orgs.is_empty());
}

#[tokio::test]
async fn test_cancel_tenant_deletion_within_restore_window() {
    use common_domain::ids::{BaseId, TenantId};
    use diesel_models::run::RunQueryDsl;
    use meteroid_store::repositories::tenants::TenantInterface;
    use std::str::FromStr;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );
    let tenants = clients.tenants.clone();

    let staging = tenants
        .clone()
        .create_tenant(api::tenants::v1::CreateTenantRequest {
            name: "Staging".to_string(),
            environment: 1,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: None,
            sandbox_template: None,
        })
        .await
        .unwrap()
        .into_inner()
        .tenant
        .unwrap();
    let staging_id = TenantId::from_str(&staging.id).unwrap();

    tenants
        .clone()
        .delete_tenant(api::tenants::v1::DeleteTenantRequest {
            tenant_id: staging.id.clone(),
        })
        .await
        .unwrap();

    let pending = tenants
        .clone()
        .list_pending_deletion_tenants(api::tenants::v1::ListPendingDeletionTenantsRequest {})
        .await
        .unwrap()
        .into_inner()
        .tenants;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].tenant.as_ref().unwrap().id, staging.id);
    assert!(
        !setup
            .store
            .list_tenants_pending_deletion(100)
            .await
            .unwrap()
            .contains(&staging_id),
        "the cleanup worker must not purge a tenant still in its restore window"
    );

    let restored = tenants
        .clone()
        .cancel_tenant_deletion(api::tenants::v1::CancelTenantDeletionRequest {
            tenant_id: staging.id.clone(),
        })
        .await
        .unwrap()
        .into_inner()
        .tenant
        .unwrap();
    assert_eq!(
        restored.status,
        api::tenants::v1::TenantStatusEnum::Active as i32
    );
    let listed = tenants
        .clone()
        .list_tenants(api::tenants::v1::ListTenantsRequest {})
        .await
        .unwrap()
        .into_inner()
        .tenants;
    assert!(listed.iter().any(|t| t.id == staging.id));

    // Past the restore window the deletion is final and the worker picks it up.
    tenants
        .clone()
        .delete_tenant(api::tenants::v1::DeleteTenantRequest {
            tenant_id: staging.id.clone(),
        })
        .await
        .unwrap();
    diesel::sql_query(
        "UPDATE tenant SET archived_at = archived_at - interval '2 days' WHERE id = $1",
    )
    .bind::<diesel::sql_types::Uuid, _>(staging_id.as_uuid())
    .execute(&mut setup.store.get_conn().await.unwrap())
    .await
    .unwrap();

    let err = tenants
        .clone()
        .cancel_tenant_deletion(api::tenants::v1::CancelTenantDeletionRequest {
            tenant_id: staging.id.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
    let pending = tenants
        .clone()
        .list_pending_deletion_tenants(api::tenants::v1::ListPendingDeletionTenantsRequest {})
        .await
        .unwrap()
        .into_inner()
        .tenants;
    assert!(pending.is_empty());
    assert!(
        setup
            .store
            .list_tenants_pending_deletion(100)
            .await
            .unwrap()
            .contains(&staging_id)
    );

    let err = tenants
        .clone()
        .resume_tenant(api::tenants::v1::ResumeTenantRequest {
            tenant_id: staging.id.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
}

#[tokio::test]
async fn test_delete_production_tenant_blocked() {
    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;

    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;

    let clients = meteroid_it::clients::AllClients::from_channel(
        setup.channel.clone(),
        auth.token.clone().as_str(),
        "TESTORG",
        "testslug",
    );

    // 0 == PRODUCTION
    let prod = clients
        .tenants
        .clone()
        .create_tenant(api::tenants::v1::CreateTenantRequest {
            name: "Production".to_string(),
            environment: 0,
            disable_emails: None,
            email_delivery_mode: None,
            sandbox_preset: 0,
            copy_from: None,
            sandbox_template: None,
        })
        .await
        .unwrap()
        .into_inner()
        .tenant
        .unwrap();

    let err = clients
        .tenants
        .clone()
        .delete_tenant(api::tenants::v1::DeleteTenantRequest {
            tenant_id: prod.id.clone(),
        })
        .await
        .unwrap_err();

    assert_eq!(err.code(), tonic::Code::FailedPrecondition);
}

/// A restore brings back the status the tenant had, and the organization its last tenant took.
#[tokio::test]
async fn test_restoring_the_last_tenant_brings_back_its_status_and_organization() {
    use crate::data::ids;
    use diesel_models::organizations::OrganizationRow;
    use meteroid_domain::enums::TenantStatusEnum;
    use meteroid_domain::org_security_audit_log::SecurityRequestContext;
    use meteroid_store::repositories::tenants::TenantInterface;

    helpers::init::logging();
    let postgres_connection_string =
        meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup =
        meteroid_it::container::start_meteroid(postgres_connection_string, SeedLevel::MINIMAL)
            .await;
    let store = &setup.store;

    store.pause_tenant(ids::TENANT_ID).await.unwrap();
    let organization_archived = store
        .schedule_tenant_deletion(
            ids::USER_ID,
            ids::ORGANIZATION_ID,
            ids::TENANT_ID,
            SecurityRequestContext::default(),
        )
        .await
        .unwrap();
    assert!(
        organization_archived,
        "the last tenant takes its organization"
    );

    let restored = store
        .cancel_tenant_deletion(
            ids::USER_ID,
            ids::ORGANIZATION_ID,
            ids::TENANT_ID,
            true,
            SecurityRequestContext::default(),
        )
        .await
        .expect("the last tenant of an organization can be restored");
    assert_eq!(restored.status, TenantStatusEnum::Paused);
    assert_eq!(restored.archived_at, None);

    let organization =
        OrganizationRow::get_by_id(&mut store.get_conn().await.unwrap(), ids::ORGANIZATION_ID)
            .await
            .unwrap();
    assert_eq!(organization.archived_at, None);
}

mod signup_production_tenant {
    use std::sync::Arc;

    use common_domain::ids::OrganizationId;
    use error_stack::Report;
    use meteroid::api::organizations::signup_production_tenant;
    use meteroid_app::features::{
        Entitlements, FeatureGate, OssEntitlements, ResolvedEntitlements, quotas,
    };
    use meteroid_domain::StoreResult;
    use meteroid_domain::TenantEnvironmentEnum;
    use meteroid_domain::errors::StoreError;
    use meteroid_store::hooks::OrganizationHooks;
    use meteroid_store::repositories::tenants::TenantInterface;

    use crate::data::ids::ORGANIZATION_ID;
    use crate::helpers;
    use crate::meteroid_it;
    use crate::meteroid_it::container::SeedLevel;

    struct NoProduction;

    #[async_trait::async_trait]
    impl OrganizationHooks for NoProduction {
        async fn ensure_production_tenant_allowed(&self, _: OrganizationId) -> StoreResult<()> {
            Err(Report::new(StoreError::FailedPrecondition(
                "subscription required".to_string(),
            )))
        }
    }

    struct OneProduction;

    #[async_trait::async_trait]
    impl Entitlements for OneProduction {
        async fn resolve(&self, _: OrganizationId) -> ResolvedEntitlements {
            ResolvedEntitlements::open()
        }
        async fn limit(
            &self,
            _: OrganizationId,
            _: Option<common_domain::ids::TenantId>,
            gate: &FeatureGate,
        ) -> Option<u32> {
            (*gate == quotas::PRODUCTION_TENANTS).then_some(1)
        }
    }

    async fn production_count(store: &meteroid_store::Store) -> usize {
        store
            .list_tenants_by_organization_id(ORGANIZATION_ID)
            .await
            .unwrap()
            .iter()
            .filter(|t| t.environment == TenantEnvironmentEnum::Production)
            .count()
    }

    #[tokio::test]
    async fn created_where_allowed_and_skipped_otherwise() {
        helpers::init::logging();
        let database =
            meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
        let setup = meteroid_it::container::start_meteroid(database, SeedLevel::MINIMAL).await;
        let store = setup.store.clone();
        let entitlements = OssEntitlements;
        let before = production_count(&store).await;

        let mut refusing = store.clone();
        refusing.organization_hooks = Arc::new(NoProduction);
        assert!(
            signup_production_tenant(&refusing, &entitlements, ORGANIZATION_ID, None)
                .await
                .is_none(),
            "a refusing edition hook skips the Production tenant"
        );
        assert_eq!(production_count(&store).await, before);

        let created = signup_production_tenant(&store, &entitlements, ORGANIZATION_ID, None)
            .await
            .expect("OSS creates the organization's Production tenant");
        assert_eq!(created.environment, TenantEnvironmentEnum::Production);
        assert_eq!(created.name, "Production");
        assert_eq!(production_count(&store).await, before + 1);

        assert!(
            signup_production_tenant(&store, &entitlements, ORGANIZATION_ID, None)
                .await
                .is_none(),
            "OSS holds one Production tenant"
        );

        assert!(
            signup_production_tenant(&store, &OneProduction, ORGANIZATION_ID, None)
                .await
                .is_none(),
            "the Production cap is respected"
        );
        assert_eq!(production_count(&store).await, before + 1);
    }
}

/// The organizations a user administers count against their cap, one deleted within the day too.
#[tokio::test]
async fn the_organizations_a_user_administers_count_against_their_cap() {
    use crate::data::ids::{ORGANIZATION_ID, USER_ID};
    use diesel_models::organizations::OrganizationRow;

    helpers::init::logging();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::MINIMAL).await;
    let setup = meteroid_it::container::start_meteroid(database, SeedLevel::MINIMAL).await;
    let mut conn = setup.store.get_conn().await.unwrap();
    let now = chrono::Utc::now().naive_utc();
    let day_ago = now - chrono::Duration::days(1);

    assert_eq!(
        OrganizationRow::lock_and_count_administered_by(&mut conn, USER_ID, day_ago)
            .await
            .unwrap(),
        1
    );
    OrganizationRow::set_archived_at(&mut conn, ORGANIZATION_ID, now)
        .await
        .unwrap();
    assert_eq!(
        OrganizationRow::lock_and_count_administered_by(&mut conn, USER_ID, day_ago)
            .await
            .unwrap(),
        1,
        "deleted today, still counted"
    );
    OrganizationRow::set_archived_at(&mut conn, ORGANIZATION_ID, now - chrono::Duration::days(2))
        .await
        .unwrap();
    assert_eq!(
        OrganizationRow::lock_and_count_administered_by(&mut conn, USER_ID, day_ago)
            .await
            .unwrap(),
        0
    );
}
