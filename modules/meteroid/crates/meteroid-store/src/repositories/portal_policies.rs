//! Portal policies: named choices for subscription actions, the policy a plan's subscriptions
//! follow, a subscription's or quote's own, and the tenant's and a customer's account choices.
use crate::store::Store;
use common_domain::ids::{
    BaseId, CustomerId, PlanId, PortalPolicyId, ProductFamilyId, QuoteId, SubscriptionId, TenantId,
};
use diesel_models::PgConn;
use diesel_models::portal_policies::{
    CustomerPortalOverrideRow, NamedPortalPolicyRow, PlanPortalPolicyRow, PortalAccountRow,
    QuotePortalAccessRow, SubscriptionPortalAccessRow,
};
use diesel_models::query::portal_policies::{
    plan_portal_context, portal_policy_uses, quote_plan_id, subscription_portal_context,
};
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::entity_activity::{Activity, ActivityType, Actor, AuditInput, EntityType};
use meteroid_domain::errors::StoreError;
use meteroid_domain::portal_policy::{
    AccountAction, AccountActions, Action, BuiltInPortalPolicy, IncreasePayment, NamedPortalPolicy,
    PortalAccount, PortalAccountSettings, PortalActions, PortalAssignment, PortalChoice,
    PortalPolicy, PortalPolicyUse,
};
use scoped_futures::ScopedFutureExt;

const MAX_POLICIES: usize = 50;
const MAX_NAME: usize = 100;

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

fn not_found(what: &str) -> Report<StoreError> {
    Report::new(StoreError::ValueNotFound(what.to_owned()))
}

fn named_of(row: NamedPortalPolicyRow) -> StoreResult<NamedPortalPolicy> {
    Ok(NamedPortalPolicy {
        id: row.id,
        name: row.name,
        built_in: row.built_in.as_deref().and_then(BuiltInPortalPolicy::parse),
        policy: PortalPolicy::new(
            &PortalActions::try_from(row.actions)?,
            IncreasePayment::parse(&row.increase_payment),
        ),
    })
}

/// The built-in as stored, else its defaults (with a fresh id: nothing refers to it yet).
async fn built_in_or_defaults(
    conn: &mut PgConn,
    tenant_id: TenantId,
    built_in: BuiltInPortalPolicy,
) -> StoreResult<NamedPortalPolicy> {
    match NamedPortalPolicyRow::find_built_in(conn, tenant_id, built_in.as_str()).await? {
        Some(row) => named_of(row),
        None => Ok(NamedPortalPolicy {
            id: PortalPolicyId::new(),
            name: built_in.name().to_owned(),
            built_in: Some(built_in),
            policy: built_in.defaults(),
        }),
    }
}

/// Both built-ins written, so plans and subscriptions can refer to them.
async fn ensure_built_ins(conn: &mut PgConn, tenant_id: TenantId) -> StoreResult<()> {
    for built_in in BuiltInPortalPolicy::ALL {
        if NamedPortalPolicyRow::find_built_in(conn, tenant_id, built_in.as_str())
            .await?
            .is_none()
        {
            let defaults = built_in.defaults();
            NamedPortalPolicyRow {
                id: PortalPolicyId::new(),
                tenant_id,
                name: built_in.name().to_owned(),
                built_in: Some(built_in.as_str().to_owned()),
                actions: defaults.actions().to_json(),
                increase_payment: defaults.increase_payment.as_str().to_owned(),
                created_at: common_clock::now(),
                updated_at: common_clock::now(),
            }
            .insert_built_in(conn)
            .await?;
        }
    }
    Ok(())
}

/// The policy followed with no choice of one's own: the plan's default, else by how it is sold.
async fn plan_default(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_policy_id: Option<PortalPolicyId>,
    plan_sales_led: bool,
) -> StoreResult<NamedPortalPolicy> {
    if let Some(id) = plan_policy_id
        && let Some(row) = NamedPortalPolicyRow::find(conn, tenant_id, id).await?
    {
        return named_of(row);
    }
    built_in_or_defaults(
        conn,
        tenant_id,
        BuiltInPortalPolicy::of_plan(plan_sales_led),
    )
    .await
}

async fn choice(
    conn: &mut PgConn,
    tenant_id: TenantId,
    assignment: PortalAssignment,
    default_policy: NamedPortalPolicy,
) -> StoreResult<PortalChoice> {
    let followed = match assignment.policy_id {
        Some(id) => match NamedPortalPolicyRow::find(conn, tenant_id, id).await? {
            Some(row) => named_of(row)?.policy,
            None => default_policy.policy.clone(),
        },
        None => default_policy.policy.clone(),
    };
    Ok(PortalChoice {
        effective: followed.with_overrides(&assignment.overrides),
        assignment,
        default_policy,
    })
}

async fn ensure_policy_of(
    conn: &mut PgConn,
    tenant_id: TenantId,
    policy_id: Option<PortalPolicyId>,
) -> StoreResult<()> {
    if let Some(id) = policy_id
        && NamedPortalPolicyRow::find(conn, tenant_id, id)
            .await?
            .is_none()
    {
        return Err(not_found("portal policy"));
    }
    Ok(())
}

fn checked_name(name: &str, built_in: Option<BuiltInPortalPolicy>) -> StoreResult<String> {
    if let Some(built_in) = built_in {
        return Ok(built_in.name().to_owned());
    }
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("A portal policy needs a name"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(invalid(format!(
            "A portal policy's name has at most {MAX_NAME} characters"
        )));
    }
    if BuiltInPortalPolicy::ALL
        .iter()
        .any(|b| b.name().eq_ignore_ascii_case(name))
    {
        return Err(invalid(format!(
            "\"{name}\" is the name of a built-in policy"
        )));
    }
    Ok(name.to_owned())
}

fn duplicate_name(report: Report<StoreError>, name: &str) -> Report<StoreError> {
    if matches!(report.current_context(), StoreError::DuplicateValue { .. }) {
        invalid(format!("A portal policy named \"{name}\" exists"))
    } else {
        report
    }
}

/// None: the subscription follows its default.
async fn policy_name(
    conn: &mut PgConn,
    tenant_id: TenantId,
    policy_id: Option<PortalPolicyId>,
) -> StoreResult<Option<String>> {
    let Some(id) = policy_id else {
        return Ok(None);
    };
    Ok(NamedPortalPolicyRow::find(conn, tenant_id, id)
        .await?
        .map(|row| row.name))
}

/// Writes `assignment` as `subscription_id`'s: none at all clears it. For use in the transaction
/// that creates the subscription.
pub async fn assign_subscription_portal_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    assignment: &PortalAssignment,
) -> StoreResult<()> {
    ensure_policy_of(conn, tenant_id, assignment.policy_id).await?;
    if assignment.policy_id.is_none() && assignment.overrides.is_empty() {
        SubscriptionPortalAccessRow::delete(conn, tenant_id, subscription_id).await?;
        return Ok(());
    }
    SubscriptionPortalAccessRow {
        subscription_id,
        tenant_id,
        portal_policy_id: assignment.policy_id,
        actions: assignment.overrides.to_json(),
        updated_at: common_clock::now(),
    }
    .upsert(conn)
    .await?;
    Ok(())
}

/// A subscription sold on a quote or by the team, as it is created: the sales-led policy, unless it
/// names its own or its plan names one. Those created before keep the plan's.
pub async fn sold_by_team_portal_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> StoreResult<()> {
    let context = subscription_portal_context(conn, tenant_id, subscription_id)
        .await?
        .ok_or_else(|| not_found("subscription"))?;
    if context.own_policy_id.is_some() || context.plan_policy_id.is_some() || context.plan_sales_led
    {
        return Ok(());
    }
    ensure_built_ins(conn, tenant_id).await?;
    let sales_led = NamedPortalPolicyRow::find_built_in(
        conn,
        tenant_id,
        BuiltInPortalPolicy::SalesLed.as_str(),
    )
    .await?
    .ok_or_else(|| not_found("portal policy"))?;
    let assignment = PortalAssignment {
        policy_id: Some(sales_led.id),
        overrides: context
            .overrides
            .map(PortalActions::try_from)
            .transpose()?
            .unwrap_or_default(),
    };
    assign_subscription_portal_tx(conn, tenant_id, subscription_id, &assignment).await
}

/// A quote's choice, when it set one, for the subscription it becomes.
pub async fn quote_portal_assignment_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> StoreResult<Option<PortalAssignment>> {
    QuotePortalAccessRow::find(conn, tenant_id, quote_id)
        .await?
        .map(|row| {
            Ok(PortalAssignment {
                policy_id: row.portal_policy_id,
                overrides: PortalActions::try_from(row.actions)?,
            })
        })
        .transpose()
}

async fn account_settings_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> StoreResult<PortalAccountSettings> {
    let Some(row) = PortalAccountRow::find(conn, tenant_id).await? else {
        return Ok(PortalAccountSettings::default());
    };
    Ok(PortalAccountSettings {
        actions: AccountActions::try_from(row.actions)?,
        spend_limit_stops: row.spend_limit_stops,
    })
}

/// What the customer may do on their account in the portal, on `conn`.
pub async fn resolve_portal_account_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
) -> StoreResult<PortalAccount> {
    let settings = account_settings_tx(conn, tenant_id).await?;
    let own = CustomerPortalOverrideRow::find(conn, tenant_id, customer_id)
        .await?
        .map_or(Ok(AccountActions::default()), |row| {
            AccountActions::try_from(row.actions)
        })?;
    Ok(PortalAccount::resolve(&settings, &own))
}

/// The tenant's account choices, as a customer with no override of their own gets them.
pub async fn tenant_portal_account_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> StoreResult<PortalAccount> {
    let settings = account_settings_tx(conn, tenant_id).await?;
    Ok(PortalAccount::resolve(
        &settings,
        &AccountActions::default(),
    ))
}

#[async_trait::async_trait]
pub trait PortalPoliciesInterface {
    /// Both built-ins first, then the tenant's own by name, each with its uses.
    async fn list_portal_policies(&self, tenant_id: TenantId) -> StoreResult<Vec<PortalPolicyUse>>;

    async fn create_portal_policy(
        &self,
        tenant_id: TenantId,
        name: String,
        policy: PortalPolicy,
    ) -> StoreResult<NamedPortalPolicy>;

    /// A built-in keeps its name.
    async fn update_portal_policy(
        &self,
        tenant_id: TenantId,
        id: PortalPolicyId,
        name: String,
        policy: PortalPolicy,
    ) -> StoreResult<NamedPortalPolicy>;

    /// Plans and subscriptions on it follow their default again; a built-in is never deleted.
    async fn delete_portal_policy(
        &self,
        tenant_id: TenantId,
        id: PortalPolicyId,
    ) -> StoreResult<()>;

    /// The plans of `product_family_id` given a default policy.
    async fn plan_portal_policies(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<Vec<(PlanId, PortalPolicyId)>>;

    /// None: the plan's subscriptions follow the built-in matching how it is sold.
    async fn set_plan_portal_policy(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
        policy_id: Option<PortalPolicyId>,
    ) -> StoreResult<()>;

    /// Writes nothing: a built-in not yet written is shown at its defaults.
    async fn subscription_portal(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<PortalChoice>;

    /// Refuses a policy that is not the tenant's, before a subscription is made with it.
    async fn check_portal_assignment(
        &self,
        tenant_id: TenantId,
        assignment: &PortalAssignment,
    ) -> StoreResult<()>;

    /// Recorded in the subscription's activity when it changes.
    async fn save_subscription_portal(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        assignment: PortalAssignment,
    ) -> StoreResult<PortalChoice>;

    async fn quote_portal(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<PortalChoice>;

    async fn save_quote_portal(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        assignment: PortalAssignment,
    ) -> StoreResult<PortalChoice>;

    /// What the subscription's customer may do with it in the portal. Writes nothing.
    async fn resolve_subscription_portal_policy(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<PortalPolicy>;

    async fn portal_account_settings(
        &self,
        tenant_id: TenantId,
    ) -> StoreResult<PortalAccountSettings>;

    async fn save_portal_account_settings(
        &self,
        tenant_id: TenantId,
        settings: PortalAccountSettings,
    ) -> StoreResult<PortalAccountSettings>;

    async fn customer_portal_override(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<AccountActions>;

    /// An override setting nothing is removed.
    async fn save_customer_portal_override(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        actions: AccountActions,
    ) -> StoreResult<AccountActions>;

    /// What the customer may do on their account in the portal.
    async fn resolve_portal_account(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<PortalAccount>;
}

#[async_trait::async_trait]
impl PortalPoliciesInterface for Store {
    async fn list_portal_policies(&self, tenant_id: TenantId) -> StoreResult<Vec<PortalPolicyUse>> {
        let mut conn = self.get_conn().await?;
        ensure_built_ins(&mut conn, tenant_id).await?;
        let rows = NamedPortalPolicyRow::list(&mut conn, tenant_id).await?;
        let uses = portal_policy_uses(&mut conn, tenant_id).await?;
        rows.into_iter()
            .map(|row| {
                let built_in = row.built_in.clone();
                let id = row.id;
                let (plans, subscriptions) = uses
                    .iter()
                    .filter(|u| {
                        u.policy_id == Some(id)
                            || (u.policy_id.is_none()
                                && u.built_in.is_some()
                                && u.built_in == built_in)
                    })
                    .fold((0i64, 0i64), |(p, s), u| (p + u.plans, s + u.subscriptions));
                Ok(PortalPolicyUse {
                    policy: named_of(row)?,
                    plans: u32::try_from(plans).unwrap_or(u32::MAX),
                    subscriptions: u32::try_from(subscriptions).unwrap_or(u32::MAX),
                })
            })
            .collect()
    }

    async fn create_portal_policy(
        &self,
        tenant_id: TenantId,
        name: String,
        policy: PortalPolicy,
    ) -> StoreResult<NamedPortalPolicy> {
        let name = checked_name(&name, None)?;
        let mut conn = self.get_conn().await?;
        ensure_built_ins(&mut conn, tenant_id).await?;
        if NamedPortalPolicyRow::list(&mut conn, tenant_id)
            .await?
            .len()
            >= MAX_POLICIES
        {
            return Err(invalid(format!("At most {MAX_POLICIES} portal policies")));
        }
        let row = NamedPortalPolicyRow {
            id: PortalPolicyId::new(),
            tenant_id,
            name: name.clone(),
            built_in: None,
            actions: policy.actions().to_json(),
            increase_payment: policy.increase_payment.as_str().to_owned(),
            created_at: common_clock::now(),
            updated_at: common_clock::now(),
        }
        .insert(&mut conn)
        .await
        .map_err(|e| duplicate_name(e.into(), &name))?;
        named_of(row)
    }

    async fn update_portal_policy(
        &self,
        tenant_id: TenantId,
        id: PortalPolicyId,
        name: String,
        policy: PortalPolicy,
    ) -> StoreResult<NamedPortalPolicy> {
        let mut conn = self.get_conn().await?;
        let existing = NamedPortalPolicyRow::find(&mut conn, tenant_id, id)
            .await?
            .ok_or_else(|| not_found("portal policy"))?;
        let built_in = existing
            .built_in
            .as_deref()
            .and_then(BuiltInPortalPolicy::parse);
        let name = checked_name(&name, built_in)?;
        let row = NamedPortalPolicyRow {
            name: name.clone(),
            actions: policy.actions().to_json(),
            increase_payment: policy.increase_payment.as_str().to_owned(),
            ..existing
        }
        .update(&mut conn)
        .await
        .map_err(|e| duplicate_name(e.into(), &name))?;
        named_of(row)
    }

    async fn delete_portal_policy(
        &self,
        tenant_id: TenantId,
        id: PortalPolicyId,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        let existing = NamedPortalPolicyRow::find(&mut conn, tenant_id, id)
            .await?
            .ok_or_else(|| not_found("portal policy"))?;
        if existing.built_in.is_some() {
            return Err(invalid("A built-in portal policy can't be deleted"));
        }
        NamedPortalPolicyRow::delete(&mut conn, tenant_id, id).await?;
        Ok(())
    }

    async fn plan_portal_policies(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<Vec<(PlanId, PortalPolicyId)>> {
        let mut conn = self.get_conn().await?;
        Ok(
            PlanPortalPolicyRow::list_by_family(&mut conn, tenant_id, product_family_id)
                .await?
                .into_iter()
                .map(|row| (row.plan_id, row.portal_policy_id))
                .collect(),
        )
    }

    async fn set_plan_portal_policy(
        &self,
        tenant_id: TenantId,
        plan_id: PlanId,
        policy_id: Option<PortalPolicyId>,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        plan_portal_context(&mut conn, tenant_id, plan_id)
            .await?
            .ok_or_else(|| not_found("plan"))?;
        match policy_id {
            None => PlanPortalPolicyRow::delete(&mut conn, tenant_id, plan_id).await?,
            Some(portal_policy_id) => {
                ensure_policy_of(&mut conn, tenant_id, Some(portal_policy_id)).await?;
                PlanPortalPolicyRow {
                    plan_id,
                    tenant_id,
                    portal_policy_id,
                }
                .upsert(&mut conn)
                .await?
            }
        }
        Ok(())
    }

    async fn subscription_portal(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<PortalChoice> {
        let mut conn = self.get_conn().await?;
        let context = subscription_portal_context(&mut conn, tenant_id, subscription_id)
            .await?
            .ok_or_else(|| not_found("subscription"))?;
        let assignment = PortalAssignment {
            policy_id: context.own_policy_id,
            overrides: context
                .overrides
                .map(PortalActions::try_from)
                .transpose()?
                .unwrap_or_default(),
        };
        let default_policy = plan_default(
            &mut conn,
            tenant_id,
            context.plan_policy_id,
            context.plan_sales_led,
        )
        .await?;
        choice(&mut conn, tenant_id, assignment, default_policy).await
    }

    async fn check_portal_assignment(
        &self,
        tenant_id: TenantId,
        assignment: &PortalAssignment,
    ) -> StoreResult<()> {
        let mut conn = self.get_conn().await?;
        ensure_policy_of(&mut conn, tenant_id, assignment.policy_id).await
    }

    async fn save_subscription_portal(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        assignment: PortalAssignment,
    ) -> StoreResult<PortalChoice> {
        self.transaction(|conn| {
            async move {
                let context = subscription_portal_context(conn, tenant_id, subscription_id)
                    .await?
                    .ok_or_else(|| not_found("subscription"))?;
                assign_subscription_portal_tx(conn, tenant_id, subscription_id, &assignment)
                    .await?;
                let before_overrides = context
                    .overrides
                    .map(PortalActions::try_from)
                    .transpose()?
                    .unwrap_or_default();
                let mut changes = Vec::new();
                if context.own_policy_id != assignment.policy_id {
                    changes.push(serde_json::json!({
                        "field": "portal_policy",
                        "from": policy_name(conn, tenant_id, context.own_policy_id).await?,
                        "to": policy_name(conn, tenant_id, assignment.policy_id).await?,
                    }));
                }
                if before_overrides != assignment.overrides {
                    changes.push(serde_json::json!({ "field": "portal_overrides" }));
                }
                if changes.is_empty() {
                    return Ok(());
                }
                let activity = Activity::new(
                    ActivityType::EntityUpdated,
                    EntityType::Subscription,
                    subscription_id.as_uuid(),
                )
                .agg_customer(context.customer_id)
                .with_metadata(serde_json::json!({ "changes": changes }));
                self.internal
                    .record_audit_tx(conn, tenant_id, actor, AuditInput::Activity(activity))
                    .await
            }
            .scope_boxed()
        })
        .await?;
        self.subscription_portal(tenant_id, subscription_id).await
    }

    async fn quote_portal(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<PortalChoice> {
        let mut conn = self.get_conn().await?;
        let plan_id = quote_plan_id(&mut conn, tenant_id, quote_id)
            .await?
            .ok_or_else(|| not_found("quote"))?;
        let plan = plan_portal_context(&mut conn, tenant_id, plan_id)
            .await?
            .ok_or_else(|| not_found("plan"))?;
        let assignment = quote_portal_assignment_tx(&mut conn, tenant_id, quote_id)
            .await?
            .unwrap_or_default();
        let default_policy = plan_default(&mut conn, tenant_id, plan.plan_policy_id, true).await?;
        choice(&mut conn, tenant_id, assignment, default_policy).await
    }

    async fn save_quote_portal(
        &self,
        tenant_id: TenantId,
        quote_id: QuoteId,
        assignment: PortalAssignment,
    ) -> StoreResult<PortalChoice> {
        {
            let mut conn = self.get_conn().await?;
            quote_plan_id(&mut conn, tenant_id, quote_id)
                .await?
                .ok_or_else(|| not_found("quote"))?;
            ensure_policy_of(&mut conn, tenant_id, assignment.policy_id).await?;
            if assignment.policy_id.is_none() && assignment.overrides.is_empty() {
                QuotePortalAccessRow::delete(&mut conn, tenant_id, quote_id).await?;
            } else {
                QuotePortalAccessRow {
                    quote_id,
                    tenant_id,
                    portal_policy_id: assignment.policy_id,
                    actions: assignment.overrides.to_json(),
                    updated_at: common_clock::now(),
                }
                .upsert(&mut conn)
                .await?;
            }
        }
        self.quote_portal(tenant_id, quote_id).await
    }

    async fn resolve_subscription_portal_policy(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<PortalPolicy> {
        let mut conn = self.get_conn().await?;
        let context = subscription_portal_context(&mut conn, tenant_id, subscription_id)
            .await?
            .ok_or_else(|| not_found("subscription"))?;
        let default_policy = plan_default(
            &mut conn,
            tenant_id,
            context.plan_policy_id,
            context.plan_sales_led,
        )
        .await?;
        let assignment = PortalAssignment {
            policy_id: context.own_policy_id,
            overrides: context
                .overrides
                .map(PortalActions::try_from)
                .transpose()?
                .unwrap_or_default(),
        };
        Ok(choice(&mut conn, tenant_id, assignment, default_policy)
            .await?
            .effective)
    }

    async fn portal_account_settings(
        &self,
        tenant_id: TenantId,
    ) -> StoreResult<PortalAccountSettings> {
        let mut conn = self.get_conn().await?;
        account_settings_tx(&mut conn, tenant_id).await
    }

    async fn save_portal_account_settings(
        &self,
        tenant_id: TenantId,
        settings: PortalAccountSettings,
    ) -> StoreResult<PortalAccountSettings> {
        let mut conn = self.get_conn().await?;
        let keys: Vec<String> = AccountAction::ALL
            .iter()
            .filter_map(|a| serde_json::to_value(a).ok()?.as_str().map(str::to_owned))
            .collect();
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        PortalAccountRow {
            tenant_id,
            actions: settings.actions.to_json(),
            spend_limit_stops: settings.spend_limit_stops,
        }
        .upsert(&mut conn, &keys)
        .await?;
        Ok(settings)
    }

    async fn customer_portal_override(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<AccountActions> {
        let mut conn = self.get_conn().await?;
        CustomerPortalOverrideRow::find(&mut conn, tenant_id, customer_id)
            .await?
            .map_or(Ok(AccountActions::default()), |row| {
                AccountActions::try_from(row.actions)
            })
    }

    async fn save_customer_portal_override(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        actions: AccountActions,
    ) -> StoreResult<AccountActions> {
        let mut conn = self.get_conn().await?;
        if actions.is_empty() {
            CustomerPortalOverrideRow::delete(&mut conn, tenant_id, customer_id).await?;
            return Ok(actions);
        }
        CustomerPortalOverrideRow {
            customer_id,
            tenant_id,
            actions: actions.to_json(),
            updated_at: common_clock::now(),
        }
        .upsert(&mut conn)
        .await?;
        Ok(actions)
    }

    async fn resolve_portal_account(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<PortalAccount> {
        let mut conn = self.get_conn().await?;
        resolve_portal_account_tx(&mut conn, tenant_id, customer_id).await
    }
}
