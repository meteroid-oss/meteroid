//! What usage charged in a denomination does once its credit runs out (ADR 0011 §3.15): the plan
//! version's rule, replaced for a credit unit by the live features counted from it. Every reader of
//! a rule (subscriptions' and versions') resolves it through `effective_rule`.
use crate::errors::IntoDbResult;
use crate::{DbResult, PgConn};
use common_domain::ids::{
    AddOnId, BaseId, CreditUnitId, CustomerId, FeatureId, PlanVersionId, PriceId, SubscriptionId,
    TenantId,
};
use diesel::{QueryableByName, sql_types};
use diesel_models_core::run::RunQueryDsl;
use error_stack::ResultExt;

/// One row per credit unit counted by a live feature of the tenant `$1`: whether its features
/// allow overage (they agree), and the oldest of them, which the rule is said to be set by, named
/// by its code when it has no name.
pub(crate) const CREDIT_FEATURE_RULES: &str = "
    SELECT f.credit_unit_id,
           COALESCE(bool_or(f.policy ->> 'at_limit' = 'ALLOW_AND_BILL'), false) AS allows,
           (array_agg(f.id ORDER BY f.created_at, f.id))[1] AS feature_id,
           (array_agg(COALESCE(NULLIF(btrim(f.name), ''), f.code) ORDER BY f.created_at, f.id))[1]
               AS feature_name
    FROM feature f
    WHERE f.tenant_id = $1 AND f.credit_unit_id IS NOT NULL AND f.status <> 'ARCHIVED'
    GROUP BY f.credit_unit_id";

/// The rule in effect for usage charged in `denomination` (an upper-case code) on a version whose
/// rule and caps are `rule` and `caps`; `allows` is the unit's features' choice, NULL without a
/// live feature on it: deny is `PAUSE`, allow is `INVOICE`, keeping the version's cap on the unit.
pub(crate) fn effective_rule(rule: &str, caps: &str, denomination: &str, allows: &str) -> String {
    format!(
        "(CASE
              WHEN {allows} IS NULL THEN COALESCE({rule}, 'INVOICE'::\"CreditExhaustedRuleEnum\")
              WHEN NOT {allows} THEN 'PAUSE'::\"CreditExhaustedRuleEnum\"
              WHEN {rule} = 'INVOICE_UP_TO' AND {caps} ? {denomination}
                  THEN 'INVOICE_UP_TO'::\"CreditExhaustedRuleEnum\"
              ELSE 'INVOICE'::\"CreditExhaustedRuleEnum\"
          END)"
    )
}

/// Whether the rule stops usage charged in `denomination` at zero: nothing is invoiced past it.
pub(crate) fn pauses_at_zero(rule: &str, caps: &str, denomination: &str) -> String {
    format!("({rule} = 'PAUSE' OR ({rule} = 'INVOICE_UP_TO' AND NOT {caps} ? {denomination}))")
}

/// What a plan version does once the credit of one denomination runs out, and the feature
/// setting it when one does.
#[derive(Debug, Clone, QueryableByName)]
pub struct PlanVersionCreditRuleRow {
    #[diesel(sql_type = sql_types::Uuid)]
    pub plan_version_id: PlanVersionId,
    /// Upper-case currency or credit unit code.
    #[diesel(sql_type = sql_types::Text)]
    pub denomination: String,
    #[diesel(sql_type = crate::schema::sql_types::CreditExhaustedRuleEnum)]
    pub credit_exhausted_rule: crate::enums::CreditExhaustedRuleEnum,
    #[diesel(sql_type = sql_types::Jsonb)]
    pub credit_exhausted_caps: serde_json::Value,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Uuid>)]
    pub set_by_feature_id: Option<FeatureId>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Text>)]
    pub set_by_feature_name: Option<String>,
}

impl PlanVersionCreditRuleRow {
    /// The rule of each of `version_ids` for each of `denominations` (trimmed and upper-cased).
    pub async fn list(
        conn: &mut PgConn,
        tenant_id: TenantId,
        version_ids: &[PlanVersionId],
        denominations: &[String],
    ) -> DbResult<Vec<Self>> {
        Self::list_as_published(conn, tenant_id, version_ids, denominations, false).await
    }

    /// `list`, a draft's unset rule read as publishing settles it for usage priced in a credit
    /// unit: `PAUSE` when `unset_pauses` (`settle_credit_exhausted_rule`'s `pause_by_default`).
    pub async fn list_as_published(
        conn: &mut PgConn,
        tenant_id: TenantId,
        version_ids: &[PlanVersionId],
        denominations: &[String],
        unset_pauses: bool,
    ) -> DbResult<Vec<Self>> {
        if version_ids.is_empty() || denominations.is_empty() {
            return Ok(Vec::new());
        }
        let denominations: Vec<String> = denominations
            .iter()
            .map(|code| code.trim().to_uppercase())
            .collect();
        let rule = effective_rule(
            "COALESCE(pv.credit_exhausted_rule, CASE WHEN $4 AND cu.id IS NOT NULL
                 THEN 'PAUSE'::\"CreditExhaustedRuleEnum\" END)",
            "pv.credit_exhausted_caps",
            "d.code",
            "cf.allows",
        );
        diesel::sql_query(format!(
            "WITH cf AS ({CREDIT_FEATURE_RULES})
             SELECT pv.id AS plan_version_id, d.code AS denomination,
                    {rule} AS credit_exhausted_rule, pv.credit_exhausted_caps,
                    cf.feature_id AS set_by_feature_id, cf.feature_name AS set_by_feature_name
             FROM plan_version pv
             CROSS JOIN unnest($3::text[]) AS d(code)
             LEFT JOIN credit_unit cu ON cu.tenant_id = pv.tenant_id AND upper(btrim(cu.code)) = d.code
             LEFT JOIN cf ON cf.credit_unit_id = cu.id
             WHERE pv.tenant_id = $1 AND pv.id = ANY($2)
             ORDER BY pv.id, d.code"
        ))
        .bind::<sql_types::Uuid, _>(tenant_id.as_uuid())
        .bind::<sql_types::Array<sql_types::Uuid>, _>(
            version_ids
                .iter()
                .map(|id| id.as_uuid())
                .collect::<Vec<_>>(),
        )
        .bind::<sql_types::Array<sql_types::Text>, _>(denominations)
        .bind::<sql_types::Bool, _>(unset_pauses)
        .load(conn)
        .await
        .attach("Error while listing the credit rules of plan versions")
        .into_db_result()
    }
}

#[derive(QueryableByName)]
struct LockedUnit {
    #[diesel(sql_type = sql_types::Uuid)]
    id: CreditUnitId,
}

/// Locks, in id order, the credit units the prices of `version_id` charge usage in, and those the
/// add-ons' prices with no overage price do (sold to its subscriptions): a feature write on one of
/// them, a change of its values or an add-on's prices wait for the version's publish.
pub async fn lock_units_priced_by_version(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version_id: PlanVersionId,
) -> DbResult<Vec<CreditUnitId>> {
    let locked: Vec<LockedUnit> = diesel::sql_query(
        "SELECT cu.id
         FROM credit_unit cu
         WHERE cu.tenant_id = $1
           AND (cu.id IN (SELECT pr.credit_unit_id
                          FROM price_component pc
                          JOIN plan_component_price pcp ON pcp.plan_component_id = pc.id
                          JOIN price pr ON pr.id = pcp.price_id
                          WHERE pc.plan_version_id = $2 AND pr.credit_unit_id IS NOT NULL)
                OR cu.id IN (SELECT pr.credit_unit_id
                             FROM add_on a
                             JOIN add_on_price ap ON ap.add_on_id = a.id
                             JOIN price pr ON pr.id = ap.price_id
                             WHERE a.tenant_id = $1 AND a.archived_at IS NULL
                               AND pr.credit_unit_rate = 0
                             UNION
                             SELECT pr.credit_unit_id
                             FROM add_on a
                             JOIN price pr ON pr.id = a.price_id
                             WHERE a.tenant_id = $1 AND a.archived_at IS NULL
                               AND pr.credit_unit_rate = 0))
         ORDER BY cu.id
         FOR UPDATE OF cu",
    )
    .bind::<sql_types::Uuid, _>(tenant_id.as_uuid())
    .bind::<sql_types::Uuid, _>(version_id.as_uuid())
    .load(conn)
    .await
    .attach("Error while locking the credit units a plan version prices usage in")
    .into_db_result()?;
    Ok(locked.into_iter().map(|unit| unit.id).collect())
}

/// Shares, in id order, the locks of credit units an add-on, a subscription or a wallet is about
/// to bill usage in: a feature write on one of them, or a change of its values, waits for it.
/// Taken last, after the customer and any version.
pub async fn share_unit_locks(
    conn: &mut PgConn,
    tenant_id: TenantId,
    unit_ids: &[CreditUnitId],
) -> DbResult<Vec<CreditUnitId>> {
    if unit_ids.is_empty() {
        return Ok(Vec::new());
    }
    let locked: Vec<LockedUnit> = diesel::sql_query(
        "SELECT cu.id
         FROM credit_unit cu
         WHERE cu.tenant_id = $1 AND cu.id = ANY($2)
         ORDER BY cu.id
         FOR SHARE OF cu",
    )
    .bind::<sql_types::Uuid, _>(tenant_id.as_uuid())
    .bind::<sql_types::Array<sql_types::Uuid>, _>(
        unit_ids.iter().map(|id| id.as_uuid()).collect::<Vec<_>>(),
    )
    .load(conn)
    .await
    .attach("Error while sharing the locks of credit units")
    .into_db_result()?;
    Ok(locked.into_iter().map(|unit| unit.id).collect())
}

/// Usage priced in a credit unit that would be billed past zero at no money: no overage price
/// (rate 0) and no value of the unit in the currency. The version is the one whose rule applies;
/// an add-on's price is billed under any version selling its currency, a subscription's under its
/// own version, for its customer (`customer_name` set, `add_on_name` when an add-on's).
#[derive(Debug, Clone, QueryableByName)]
pub struct UnpricedOverageRow {
    #[diesel(sql_type = sql_types::Uuid)]
    pub plan_version_id: PlanVersionId,
    #[diesel(sql_type = sql_types::Text)]
    pub plan_name: String,
    #[diesel(sql_type = sql_types::Integer)]
    pub version: i32,
    #[diesel(sql_type = sql_types::Text)]
    pub unit_code: String,
    /// The unit's plural name, as users read it.
    #[diesel(sql_type = sql_types::Text)]
    pub unit_name: String,
    #[diesel(sql_type = sql_types::Text)]
    pub currency: String,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Text>)]
    pub add_on_name: Option<String>,
    #[diesel(sql_type = sql_types::Nullable<sql_types::Text>)]
    pub customer_name: Option<String>,
}

/// The sources of one scan, each a condition (`None`: not scanned). `usage_at_zero` is the
/// subscriptions' wallet override, an SQL text expression over the wallet `a`.
struct Sources<'a> {
    /// The versions an add-on's price is billed under (a condition on `pv`).
    selling: &'a str,
    plans: Option<&'a str>,
    add_ons: Option<&'a str>,
    subscriptions: Option<&'a str>,
    usage_at_zero: &'a str,
    /// The version whose rule a subscription's usage follows, an SQL uuid expression over `s`.
    subscription_version: &'a str,
}

/// Every source shares the columns of `u`; prices with a rate are left out here, prices whose
/// unit has a value in the currency by the caller.
fn unpriced_sources(sources: &Sources<'_>) -> String {
    const NO_CUSTOMER: &str = "NULL::text AS add_on_name, NULL::text AS customer_name, \
                               NULL::text AS usage_at_zero";
    let mut parts = Vec::new();
    if let Some(filter) = sources.plans {
        parts.push(format!(
            "SELECT pv.id AS plan_version_id, p.name AS plan_name, pv.version,
                    pr.credit_unit_id, upper(btrim(pr.currency)) AS currency,
                    pv.credit_exhausted_rule, pv.credit_exhausted_caps, {NO_CUSTOMER}
             FROM plan_version pv
             JOIN plan p ON p.id = pv.plan_id
             JOIN price_component pc ON pc.plan_version_id = pv.id
             JOIN plan_component_price pcp ON pcp.plan_component_id = pc.id
             JOIN price pr ON pr.id = pcp.price_id
             WHERE pv.tenant_id = $1 AND pr.credit_unit_rate = 0 AND {filter}"
        ));
    }
    if let Some(filter) = sources.add_ons {
        parts.push(format!(
            "SELECT pv.id AS plan_version_id, p.name AS plan_name, pv.version,
                    pr.credit_unit_id, upper(btrim(pr.currency)) AS currency,
                    pv.credit_exhausted_rule, pv.credit_exhausted_caps,
                    ao.name AS add_on_name, NULL::text AS customer_name,
                    NULL::text AS usage_at_zero
             FROM add_on ao
             JOIN (SELECT a.id AS add_on_id, a.price_id FROM add_on a WHERE a.tenant_id = $1
                   UNION
                   SELECT ap.add_on_id, ap.price_id
                   FROM add_on_price ap JOIN add_on a ON a.id = ap.add_on_id
                   WHERE a.tenant_id = $1) aop ON aop.add_on_id = ao.id
             JOIN price pr ON pr.id = aop.price_id
             JOIN vc ON vc.currency = upper(btrim(pr.currency))
             JOIN plan_version pv ON pv.id = vc.plan_version_id
             JOIN plan p ON p.id = pv.plan_id
             WHERE ao.tenant_id = $1 AND ao.archived_at IS NULL AND pr.credit_unit_rate = 0
               AND {filter}"
        ));
    }
    if let Some(filter) = sources.subscriptions {
        let usage_at_zero = sources.usage_at_zero;
        let version = sources.subscription_version;
        parts.push(format!(
            "SELECT pv.id AS plan_version_id, p.name AS plan_name, pv.version,
                    pr.credit_unit_id, upper(btrim(s.currency)) AS currency,
                    pv.credit_exhausted_rule, pv.credit_exhausted_caps,
                    sp.add_on_name, c.name AS customer_name, {usage_at_zero} AS usage_at_zero
             FROM subscription s
             JOIN plan_version pv ON pv.id = {version}
             JOIN plan p ON p.id = pv.plan_id
             JOIN customer c ON c.id = s.customer_id
             JOIN (SELECT sc.subscription_id, sc.price_id, NULL::text AS add_on_name
                   FROM subscription_component sc
                   UNION ALL
                   SELECT sa.subscription_id, sa.price_id, sa.name AS add_on_name
                   FROM subscription_add_on sa) sp ON sp.subscription_id = s.id
             JOIN price pr ON pr.id = sp.price_id
             LEFT JOIN customer_credit_account a
                 ON a.tenant_id = s.tenant_id AND a.customer_id = s.customer_id
                AND a.credit_unit_id = pr.credit_unit_id
             WHERE s.tenant_id = $1 AND s.status NOT IN ('CANCELLED', 'ABORTED', 'COMPLETED')
               AND pr.credit_unit_rate = 0
               AND NOT COALESCE(a.unit_price > 0
                                AND upper(btrim(a.unit_price_currency)) = upper(btrim(s.currency)),
                                false)
               AND {filter}"
        ));
    }
    parts.join(" UNION ALL ")
}

/// The scan of `sources`, under the unit features' choice `allows` (an SQL boolean over `cf`, or
/// a bound parameter), in `order`.
fn unpriced_query(sources: &Sources<'_>, allows: &str, order: &str) -> String {
    let rule = effective_rule(
        "u.credit_exhausted_rule",
        "u.credit_exhausted_caps",
        "u.unit_code",
        allows,
    );
    let pauses = pauses_at_zero(&rule, "u.credit_exhausted_caps", "u.unit_code");
    format!(
        "WITH cf AS ({CREDIT_FEATURE_RULES}),
              vc AS (SELECT pv.id AS plan_version_id, upper(btrim(pv.currency)) AS currency
                     FROM plan_version pv
                     WHERE pv.tenant_id = $1 AND {selling}
                     UNION
                     SELECT pc.plan_version_id, upper(btrim(pr.currency))
                     FROM price_component pc
                     JOIN plan_version pv ON pv.id = pc.plan_version_id
                     JOIN plan_component_price pcp ON pcp.plan_component_id = pc.id
                     JOIN price pr ON pr.id = pcp.price_id
                     WHERE pv.tenant_id = $1 AND {selling}),
              src AS ({sources}),
              u AS (SELECT src.*, upper(btrim(cu.code)) AS unit_code, cu.plural_name AS unit_name
                    FROM src
                    JOIN credit_unit cu ON cu.id = src.credit_unit_id
                    LEFT JOIN credit_unit_price cup
                        ON cup.credit_unit_id = src.credit_unit_id AND cup.archived_at IS NULL
                       AND upper(btrim(cup.currency)) = src.currency
                    WHERE cup.id IS NULL)
         SELECT DISTINCT u.plan_version_id, u.plan_name, u.version, u.unit_code, u.unit_name,
                u.currency, u.add_on_name, u.customer_name
         FROM u LEFT JOIN cf ON cf.credit_unit_id = u.credit_unit_id
         WHERE NOT (CASE u.usage_at_zero
                        WHEN 'ALWAYS_PAUSE' THEN true
                        WHEN 'NEVER_PAUSE' THEN false
                        ELSE {pauses}
                    END)
         ORDER BY {order}",
        selling = sources.selling,
        sources = unpriced_sources(sources),
    )
}

const WALLET_USAGE_AT_ZERO: &str = "a.usage_at_zero::text";
const PUBLISHED: &str = "NOT pv.is_draft_version";
const SUBSCRIPTION_VERSION: &str = "s.plan_version_id";

impl UnpricedOverageRow {
    /// What the version's publish would bill at no money: its own prices, and the add-ons'
    /// in a currency it sells, under its rule.
    pub async fn of_version(
        conn: &mut PgConn,
        tenant_id: TenantId,
        version_id: PlanVersionId,
    ) -> DbResult<Vec<Self>> {
        let sources = Sources {
            selling: "pv.id = $2",
            plans: Some("pv.id = $2"),
            add_ons: Some("pv.id = $2"),
            subscriptions: None,
            usage_at_zero: WALLET_USAGE_AT_ZERO,
            subscription_version: SUBSCRIPTION_VERSION,
        };
        diesel::sql_query(unpriced_query(
            &sources,
            "cf.allows",
            "u.unit_code, u.currency, u.add_on_name NULLS FIRST",
        ))
        .bind::<sql_types::Uuid, _>(tenant_id.as_uuid())
        .bind::<sql_types::Uuid, _>(version_id.as_uuid())
        .load(conn)
        .await
        .attach("Error while reading the unpriced credit overage of a plan version")
        .into_db_result()
    }

    /// What would be billed at no money in `unit_id` once the unit's features say `allows`
    /// (`None`: no live feature, the versions' own rules): the published versions' prices, the
    /// add-ons', and the active subscriptions'. An archived plan's count: its subscriptions bill.
    pub async fn of_unit_under(
        conn: &mut PgConn,
        tenant_id: TenantId,
        unit_id: CreditUnitId,
        allows: Option<bool>,
    ) -> DbResult<Vec<Self>> {
        let sources = Sources {
            selling: PUBLISHED,
            plans: Some("pr.credit_unit_id = $2 AND NOT pv.is_draft_version"),
            add_ons: Some("pr.credit_unit_id = $2"),
            subscriptions: Some("pr.credit_unit_id = $2"),
            usage_at_zero: WALLET_USAGE_AT_ZERO,
            subscription_version: SUBSCRIPTION_VERSION,
        };
        diesel::sql_query(unpriced_query(
            &sources,
            "$3::bool",
            "u.customer_name NULLS FIRST, u.add_on_name NULLS FIRST, u.plan_name, u.version, \
             u.currency",
        ))
        .bind::<sql_types::Uuid, _>(tenant_id.as_uuid())
        .bind::<sql_types::Uuid, _>(unit_id.as_uuid())
        .bind::<sql_types::Nullable<sql_types::Bool>, _>(allows)
        .load(conn)
        .await
        .attach("Error while reading the unpriced credit overage of a credit unit")
        .into_db_result()
    }

    /// What the add-on's prices would bill at no money under the published versions.
    pub async fn of_add_on(
        conn: &mut PgConn,
        tenant_id: TenantId,
        add_on_id: AddOnId,
    ) -> DbResult<Vec<Self>> {
        let sources = Sources {
            selling: PUBLISHED,
            plans: None,
            add_ons: Some("ao.id = $2"),
            subscriptions: None,
            usage_at_zero: WALLET_USAGE_AT_ZERO,
            subscription_version: SUBSCRIPTION_VERSION,
        };
        diesel::sql_query(unpriced_query(
            &sources,
            "cf.allows",
            "u.unit_code, u.currency, u.plan_name, u.version",
        ))
        .bind::<sql_types::Uuid, _>(tenant_id.as_uuid())
        .bind::<sql_types::Uuid, _>(add_on_id.as_uuid())
        .load(conn)
        .await
        .attach("Error while reading the unpriced credit overage of an add-on")
        .into_db_result()
    }

    /// What `subscription_ids` would bill at no money through `price_ids`, under their wallets,
    /// on `version` when given (a plan change moving them to it), else their own.
    pub async fn of_subscription_prices(
        conn: &mut PgConn,
        tenant_id: TenantId,
        subscription_ids: &[SubscriptionId],
        price_ids: &[PriceId],
        version: Option<PlanVersionId>,
    ) -> DbResult<Vec<Self>> {
        if subscription_ids.is_empty() || price_ids.is_empty() {
            return Ok(Vec::new());
        }
        let sources = Sources {
            selling: PUBLISHED,
            plans: None,
            add_ons: None,
            subscriptions: Some("s.id = ANY($2) AND pr.id = ANY($3)"),
            usage_at_zero: WALLET_USAGE_AT_ZERO,
            subscription_version: "COALESCE($4::uuid, s.plan_version_id)",
        };
        diesel::sql_query(unpriced_query(
            &sources,
            "cf.allows",
            "u.customer_name, u.plan_name, u.unit_code, u.currency",
        ))
        .bind::<sql_types::Uuid, _>(tenant_id.as_uuid())
        .bind::<sql_types::Array<sql_types::Uuid>, _>(
            subscription_ids
                .iter()
                .map(|id| id.as_uuid())
                .collect::<Vec<_>>(),
        )
        .bind::<sql_types::Array<sql_types::Uuid>, _>(
            price_ids.iter().map(|id| id.as_uuid()).collect::<Vec<_>>(),
        )
        .bind::<sql_types::Nullable<sql_types::Uuid>, _>(version.map(|id| id.as_uuid()))
        .load(conn)
        .await
        .attach("Error while reading the unpriced credit overage of subscription prices")
        .into_db_result()
    }

    /// What the customer's subscriptions would bill at no money in `unit_id` once its wallet
    /// says `usage_at_zero` (`FOLLOW_PLAN`, `ALWAYS_PAUSE` or `NEVER_PAUSE`).
    pub async fn of_wallet_under(
        conn: &mut PgConn,
        tenant_id: TenantId,
        customer_id: CustomerId,
        unit_id: CreditUnitId,
        usage_at_zero: &str,
    ) -> DbResult<Vec<Self>> {
        let sources = Sources {
            selling: PUBLISHED,
            plans: None,
            add_ons: None,
            subscriptions: Some("s.customer_id = $2 AND pr.credit_unit_id = $3"),
            usage_at_zero: "$4::text",
            subscription_version: SUBSCRIPTION_VERSION,
        };
        diesel::sql_query(unpriced_query(
            &sources,
            "cf.allows",
            "u.plan_name, u.version, u.currency",
        ))
        .bind::<sql_types::Uuid, _>(tenant_id.as_uuid())
        .bind::<sql_types::Uuid, _>(customer_id.as_uuid())
        .bind::<sql_types::Uuid, _>(unit_id.as_uuid())
        .bind::<sql_types::Text, _>(usage_at_zero)
        .load(conn)
        .await
        .attach("Error while reading the unpriced credit overage of a wallet")
        .into_db_result()
    }
}
