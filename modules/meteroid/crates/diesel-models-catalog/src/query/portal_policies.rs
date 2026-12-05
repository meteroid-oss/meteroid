use crate::errors::IntoDbResult;
use crate::portal_policies::{
    CustomerPortalOverrideRow, NamedPortalPolicyRow, PlanPortalPolicyRow, PortalAccountRow,
    QuotePortalAccessRow, SubscriptionPortalAccessRow,
};
use crate::{DbResult, PgConn};
use common_domain::ids::{
    CustomerId, PlanId, PortalPolicyId, ProductFamilyId, QuoteId, SubscriptionId, TenantId,
};
use diesel::sql_types::{BigInt, Bool, Jsonb, Nullable, Text, Timestamptz, Uuid};
use diesel::{
    ExpressionMethods, JoinOnDsl, OptionalExtension, PgSortExpressionMethods, QueryDsl,
    QueryableByName, SelectableHelper,
};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

impl NamedPortalPolicyRow {
    pub async fn list(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<Vec<Self>> {
        use crate::schema::named_portal_policy::dsl as n;
        n::named_portal_policy
            .filter(n::tenant_id.eq(tenant_id))
            .order((n::built_in.desc().nulls_last(), n::name.asc()))
            .select(Self::as_select())
            .load(conn)
            .await
            .attach("Error while listing portal policies")
            .into_db_result()
    }

    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: PortalPolicyId,
    ) -> DbResult<Option<Self>> {
        use crate::schema::named_portal_policy::dsl as n;
        n::named_portal_policy
            .filter(n::tenant_id.eq(tenant_id))
            .filter(n::id.eq(id))
            .select(Self::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a portal policy")
            .into_db_result()
    }

    /// The built-in `built_in` (`self_serve` or `sales_led`), when written.
    pub async fn find_built_in(
        conn: &mut PgConn,
        tenant_id: TenantId,
        built_in: &str,
    ) -> DbResult<Option<Self>> {
        use crate::schema::named_portal_policy::dsl as n;
        n::named_portal_policy
            .filter(n::tenant_id.eq(tenant_id))
            .filter(n::built_in.eq(built_in))
            .select(Self::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while finding a built-in portal policy")
            .into_db_result()
    }

    /// Writes a built-in unless already there: the row as stored either way.
    pub async fn insert_built_in(&self, conn: &mut PgConn) -> DbResult<Self> {
        diesel::sql_query(
            "INSERT INTO named_portal_policy
                 (id, tenant_id, name, built_in, actions, increase_payment, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $7)
             ON CONFLICT (tenant_id, built_in) WHERE built_in IS NOT NULL DO NOTHING",
        )
        .bind::<Uuid, _>(self.id)
        .bind::<Uuid, _>(self.tenant_id)
        .bind::<Text, _>(&self.name)
        .bind::<Nullable<Text>, _>(&self.built_in)
        .bind::<Jsonb, _>(&self.actions)
        .bind::<Text, _>(&self.increase_payment)
        .bind::<Timestamptz, _>(common_clock::now())
        .execute(conn)
        .await
        .attach("Error while writing a built-in portal policy")
        .into_db_result()?;
        let built_in = self.built_in.as_deref().unwrap_or_default();
        Self::find_built_in(conn, self.tenant_id, built_in)
            .await?
            .ok_or_else(|| crate::errors::DatabaseError::NotFound.into())
    }

    pub async fn insert(&self, conn: &mut PgConn) -> DbResult<Self> {
        use crate::schema::named_portal_policy::dsl as n;
        diesel::insert_into(n::named_portal_policy)
            .values(self)
            .returning(Self::as_returning())
            .get_result(conn)
            .await
            .attach("Error while creating a portal policy")
            .into_db_result()
    }

    pub async fn update(&self, conn: &mut PgConn) -> DbResult<Self> {
        use crate::schema::named_portal_policy::dsl as n;
        diesel::update(n::named_portal_policy)
            .filter(n::tenant_id.eq(self.tenant_id))
            .filter(n::id.eq(self.id))
            .set((
                n::name.eq(&self.name),
                n::actions.eq(&self.actions),
                n::increase_payment.eq(&self.increase_payment),
                n::updated_at.eq(common_clock::now()),
            ))
            .returning(Self::as_returning())
            .get_result(conn)
            .await
            .attach("Error while updating a portal policy")
            .into_db_result()
    }

    /// Plans and subscriptions on it fall back to their plan's default, or the built-in.
    pub async fn delete(
        conn: &mut PgConn,
        tenant_id: TenantId,
        id: PortalPolicyId,
    ) -> DbResult<()> {
        use crate::schema::named_portal_policy::dsl as n;
        diesel::delete(n::named_portal_policy)
            .filter(n::tenant_id.eq(tenant_id))
            .filter(n::id.eq(id))
            .filter(n::built_in.is_null())
            .execute(conn)
            .await
            .attach("Error while deleting a portal policy")
            .into_db_result()
            .map(|_| ())
    }
}

/// How many plans default to a policy and how many live subscriptions follow it. A plan or
/// subscription with none follows the built-in matching how the plan is sold (`built_in`).
#[derive(QueryableByName, Debug, Clone, PartialEq, Eq)]
pub struct PortalPolicyUse {
    #[diesel(sql_type = Nullable<Uuid>)]
    pub policy_id: Option<PortalPolicyId>,
    #[diesel(sql_type = Nullable<Text>)]
    pub built_in: Option<String>,
    #[diesel(sql_type = BigInt)]
    pub plans: i64,
    #[diesel(sql_type = BigInt)]
    pub subscriptions: i64,
}

pub async fn portal_policy_uses(
    conn: &mut PgConn,
    tenant_id: TenantId,
) -> DbResult<Vec<PortalPolicyUse>> {
    diesel::sql_query(
        "WITH uses AS (
             SELECT ppp.portal_policy_id AS policy_id,
                    CASE WHEN ppp.portal_policy_id IS NULL
                         THEN CASE WHEN p.pricing_sales_led THEN 'sales_led' ELSE 'self_serve' END
                    END AS built_in,
                    1 AS plans, 0 AS subscriptions
             FROM plan p
             LEFT JOIN plan_portal_policy ppp ON ppp.plan_id = p.id
             WHERE p.tenant_id = $1 AND p.archived_at IS NULL
             UNION ALL
             SELECT coalesce(spa.portal_policy_id, ppp.portal_policy_id),
                    CASE WHEN coalesce(spa.portal_policy_id, ppp.portal_policy_id) IS NULL
                         THEN CASE WHEN p.pricing_sales_led THEN 'sales_led' ELSE 'self_serve' END
                    END,
                    0, 1
             FROM subscription s
             JOIN plan_version pv ON pv.id = s.plan_version_id
             JOIN plan p ON p.id = pv.plan_id
             LEFT JOIN subscription_portal_access spa ON spa.subscription_id = s.id
             LEFT JOIN plan_portal_policy ppp ON ppp.plan_id = p.id
             WHERE s.tenant_id = $1 AND s.status NOT IN ('CANCELLED', 'ABORTED', 'COMPLETED'))
         SELECT policy_id, built_in, sum(plans)::bigint AS plans,
                sum(subscriptions)::bigint AS subscriptions
         FROM uses
         GROUP BY policy_id, built_in",
    )
    .bind::<Uuid, _>(tenant_id)
    .get_results(conn)
    .await
    .attach("Error while counting the uses of portal policies")
    .into_db_result()
}

impl PlanPortalPolicyRow {
    pub async fn list_by_family(
        conn: &mut PgConn,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> DbResult<Vec<Self>> {
        use crate::schema::plan::dsl as p;
        use crate::schema::plan_portal_policy::dsl as d;
        d::plan_portal_policy
            .inner_join(p::plan.on(p::id.eq(d::plan_id)))
            .filter(d::tenant_id.eq(tenant_id))
            .filter(p::product_family_id.eq(product_family_id))
            .select(Self::as_select())
            .load(conn)
            .await
            .attach("Error while listing the plans' portal policies")
            .into_db_result()
    }

    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<()> {
        use crate::schema::plan_portal_policy::dsl as d;
        diesel::insert_into(d::plan_portal_policy)
            .values(self)
            .on_conflict(d::plan_id)
            .do_update()
            .set(d::portal_policy_id.eq(self.portal_policy_id))
            .execute(conn)
            .await
            .attach("Error while setting a plan's portal policy")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn delete(conn: &mut PgConn, tenant_id: TenantId, plan_id: PlanId) -> DbResult<()> {
        use crate::schema::plan_portal_policy::dsl as d;
        diesel::delete(d::plan_portal_policy)
            .filter(d::tenant_id.eq(tenant_id))
            .filter(d::plan_id.eq(plan_id))
            .execute(conn)
            .await
            .attach("Error while clearing a plan's portal policy")
            .into_db_result()
            .map(|_| ())
    }
}

/// What decides a subscription's policy: its own, its plan's default, how its plan is sold.
#[derive(QueryableByName, Debug, Clone)]
pub struct SubscriptionPortalContext {
    #[diesel(sql_type = Nullable<Uuid>)]
    pub own_policy_id: Option<PortalPolicyId>,
    #[diesel(sql_type = Nullable<Jsonb>)]
    pub overrides: Option<serde_json::Value>,
    #[diesel(sql_type = Nullable<Uuid>)]
    pub plan_policy_id: Option<PortalPolicyId>,
    #[diesel(sql_type = Bool)]
    pub plan_sales_led: bool,
    #[diesel(sql_type = Uuid)]
    pub customer_id: CustomerId,
}

pub async fn subscription_portal_context(
    conn: &mut PgConn,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
) -> DbResult<Option<SubscriptionPortalContext>> {
    diesel::sql_query(
        "SELECT spa.portal_policy_id AS own_policy_id, spa.actions AS overrides,
                ppp.portal_policy_id AS plan_policy_id, p.pricing_sales_led AS plan_sales_led,
                s.customer_id
         FROM subscription s
         JOIN plan_version pv ON pv.id = s.plan_version_id
         JOIN plan p ON p.id = pv.plan_id
         LEFT JOIN subscription_portal_access spa ON spa.subscription_id = s.id
         LEFT JOIN plan_portal_policy ppp ON ppp.plan_id = p.id
         WHERE s.tenant_id = $1 AND s.id = $2",
    )
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(subscription_id)
    .get_result(conn)
    .await
    .optional()
    .attach("Error while reading a subscription's portal policy")
    .into_db_result()
}

/// A plan's default policy and how it is sold.
#[derive(QueryableByName, Debug, Clone)]
pub struct PlanPortalContext {
    #[diesel(sql_type = Nullable<Uuid>)]
    pub plan_policy_id: Option<PortalPolicyId>,
    #[diesel(sql_type = Bool)]
    pub plan_sales_led: bool,
}

pub async fn plan_portal_context(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_id: PlanId,
) -> DbResult<Option<PlanPortalContext>> {
    diesel::sql_query(
        "SELECT ppp.portal_policy_id AS plan_policy_id, p.pricing_sales_led AS plan_sales_led
         FROM plan p
         LEFT JOIN plan_portal_policy ppp ON ppp.plan_id = p.id
         WHERE p.tenant_id = $1 AND p.id = $2",
    )
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(plan_id)
    .get_result(conn)
    .await
    .optional()
    .attach("Error while reading a plan's portal policy")
    .into_db_result()
}

impl SubscriptionPortalAccessRow {
    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<()> {
        use crate::schema::subscription_portal_access::dsl as a;
        diesel::insert_into(a::subscription_portal_access)
            .values(self)
            .on_conflict(a::subscription_id)
            .do_update()
            .set((
                a::portal_policy_id.eq(self.portal_policy_id),
                a::actions.eq(&self.actions),
                a::updated_at.eq(self.updated_at),
            ))
            .execute(conn)
            .await
            .attach("Error while saving a subscription's portal policy")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn delete(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> DbResult<()> {
        use crate::schema::subscription_portal_access::dsl as a;
        diesel::delete(a::subscription_portal_access)
            .filter(a::tenant_id.eq(tenant_id))
            .filter(a::subscription_id.eq(subscription_id))
            .execute(conn)
            .await
            .attach("Error while clearing a subscription's portal policy")
            .into_db_result()
            .map(|_| ())
    }
}

impl QuotePortalAccessRow {
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> DbResult<Option<Self>> {
        use crate::schema::quote_portal_access::dsl as a;
        a::quote_portal_access
            .filter(a::tenant_id.eq(tenant_id))
            .filter(a::quote_id.eq(quote_id))
            .select(Self::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while reading a quote's portal policy")
            .into_db_result()
    }

    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<()> {
        use crate::schema::quote_portal_access::dsl as a;
        diesel::insert_into(a::quote_portal_access)
            .values(self)
            .on_conflict(a::quote_id)
            .do_update()
            .set((
                a::portal_policy_id.eq(self.portal_policy_id),
                a::actions.eq(&self.actions),
                a::updated_at.eq(self.updated_at),
            ))
            .execute(conn)
            .await
            .attach("Error while saving a quote's portal policy")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn delete(conn: &mut PgConn, tenant_id: TenantId, quote_id: QuoteId) -> DbResult<()> {
        use crate::schema::quote_portal_access::dsl as a;
        diesel::delete(a::quote_portal_access)
            .filter(a::tenant_id.eq(tenant_id))
            .filter(a::quote_id.eq(quote_id))
            .execute(conn)
            .await
            .attach("Error while clearing a quote's portal policy")
            .into_db_result()
            .map(|_| ())
    }
}

impl PortalAccountRow {
    pub async fn find(conn: &mut PgConn, tenant_id: TenantId) -> DbResult<Option<Self>> {
        use crate::schema::portal_policy::dsl as p;
        p::portal_policy
            .filter(p::tenant_id.eq(tenant_id))
            .select(Self::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while reading the portal account settings")
            .into_db_result()
    }

    /// The account keys of `actions` replace the stored ones; others stored are kept.
    pub async fn upsert(&self, conn: &mut PgConn, account_keys: &[&str]) -> DbResult<()> {
        diesel::sql_query(
            "INSERT INTO portal_policy (tenant_id, actions, spend_limit_stops, updated_at)
             VALUES ($1, $2, $3, $5)
             ON CONFLICT (tenant_id) DO UPDATE
                 SET actions = (portal_policy.actions - $4::text[]) || excluded.actions,
                     spend_limit_stops = excluded.spend_limit_stops,
                     updated_at = excluded.updated_at",
        )
        .bind::<Uuid, _>(self.tenant_id)
        .bind::<Jsonb, _>(&self.actions)
        .bind::<Bool, _>(self.spend_limit_stops)
        .bind::<diesel::sql_types::Array<Text>, _>(account_keys)
        .bind::<Timestamptz, _>(common_clock::now())
        .execute(conn)
        .await
        .attach("Error while saving the portal account settings")
        .into_db_result()
        .map(|_| ())
    }
}

impl CustomerPortalOverrideRow {
    pub async fn find(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> DbResult<Option<Self>> {
        use crate::schema::customer_portal_override::dsl as o;
        o::customer_portal_override
            .filter(o::tenant_id.eq(tenant_id))
            .filter(o::customer_id.eq(customer_id))
            .select(Self::as_select())
            .first(conn)
            .await
            .optional()
            .attach("Error while reading a customer's portal override")
            .into_db_result()
    }

    pub async fn upsert(&self, conn: &mut PgConn) -> DbResult<()> {
        use crate::schema::customer_portal_override::dsl as o;
        diesel::insert_into(o::customer_portal_override)
            .values(self)
            .on_conflict(o::customer_id)
            .do_update()
            .set((
                o::actions.eq(&self.actions),
                o::updated_at.eq(self.updated_at),
            ))
            .execute(conn)
            .await
            .attach("Error while saving a customer's portal override")
            .into_db_result()
            .map(|_| ())
    }

    pub async fn delete(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> DbResult<()> {
        use crate::schema::customer_portal_override::dsl as o;
        diesel::delete(o::customer_portal_override)
            .filter(o::tenant_id.eq(tenant_id))
            .filter(o::customer_id.eq(customer_id))
            .execute(conn)
            .await
            .attach("Error while clearing a customer's portal override")
            .into_db_result()
            .map(|_| ())
    }
}

#[derive(QueryableByName)]
struct PlanIdRow {
    #[diesel(sql_type = Uuid)]
    plan_id: PlanId,
}

/// The plan a quote sells.
pub async fn quote_plan_id(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
) -> DbResult<Option<PlanId>> {
    diesel::sql_query(
        "SELECT pv.plan_id FROM quote q JOIN plan_version pv ON pv.id = q.plan_version_id
         WHERE q.tenant_id = $1 AND q.id = $2",
    )
    .bind::<Uuid, _>(tenant_id)
    .bind::<Uuid, _>(quote_id)
    .get_result::<PlanIdRow>(conn)
    .await
    .optional()
    .map(|row| row.map(|row| row.plan_id))
    .attach("Error while reading a quote's plan")
    .into_db_result()
}
