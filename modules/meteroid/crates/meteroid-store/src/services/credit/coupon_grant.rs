//! Promotional credit coupons: each redemption (an applied coupon) funds one promotional grant
//! on the customer's wallet in the coupon currency, and never discounts an invoice.
use crate::hooks::CreditControlHooks;
use crate::repositories::credit::customer_credit::{
    self as credit, CreditFunding, DEFAULT_PRIORITY,
};
use crate::services::ServicesEdge;
use crate::services::credit::{invalid, precondition};
use crate::services::offers::codes::{self, Anchoring, CodeAsk, CodeContext, CodeUse, Redemption};
use crate::store::PgConn;
use chrono::{DateTime, Utc};
use common_domain::ids::{BaseId, CouponId, CustomerId, SubscriptionId, TenantId};
use diesel_models::applied_coupons::{
    AppliedCouponDetailedRow, AppliedCouponRow, AppliedCouponRowNew,
};
use diesel_models::coupons::CouponRow;
use diesel_models::customer_credit::CustomerCreditGrantRow;
use diesel_models::enums::SubscriptionStatusEnum;
use diesel_models::plan_versions::PlanVersionRow;
use diesel_models::subscription_add_ons::SubscriptionAddOnRow;
use diesel_models::subscriptions::SubscriptionRow;
use error_stack::Report;
use itertools::Itertools;
use meteroid_domain::StoreResult;
use meteroid_domain::coupons::{
    Coupon, CouponCreditRedemption, CouponCreditScope, CouponDiscount, RedeemableSubscription,
    SubscriptionRequired,
};
use meteroid_domain::credit::source;
use meteroid_domain::credit::{CreditCost, GrantClassification, GrantScope};
use meteroid_domain::errors::{OfferRefusal, StoreError};
use meteroid_domain::offers::OfferSource;
use scoped_futures::ScopedFutureExt;
use std::collections::HashMap;

/// Whether a subscription has started: before that (pending checkout, start date or payment),
/// a promo code's credit waits, and an abandoned or cancelled subscription never gets it. A trial
/// still waiting for checkout has not started; an active subscription has, whatever it awaits.
pub(crate) fn has_started(subscription: &SubscriptionRow) -> bool {
    match subscription.status {
        SubscriptionStatusEnum::Active => true,
        SubscriptionStatusEnum::TrialActive => !subscription.pending_checkout,
        _ => false,
    }
}

/// Funds the promo credit of the coupons applied to a subscription once it has started, at `at`.
/// Every transition that starts a subscription calls it; replays fund nothing more.
pub(crate) async fn mint_started_subscription_coupon_credit_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    tenant_id: TenantId,
    subscription_id: SubscriptionId,
    at: DateTime<Utc>,
) -> StoreResult<()> {
    let applied: Vec<AppliedCouponRowNew> =
        AppliedCouponDetailedRow::list_by_subscription_id(conn, &subscription_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .filter(|row| row.applied_coupon.is_active)
            .map(|row| AppliedCouponRowNew {
                id: row.applied_coupon.id,
                subscription_id: row.applied_coupon.subscription_id,
                coupon_id: row.applied_coupon.coupon_id,
                customer_id: row.applied_coupon.customer_id,
                is_active: row.applied_coupon.is_active,
                applied_amount: row.applied_coupon.applied_amount,
                applied_count: row.applied_coupon.applied_count,
                last_applied_at: row.applied_coupon.last_applied_at,
                effective_from: row.applied_coupon.effective_from,
                discounts_from: row.applied_coupon.discounts_from,
                discounts_until: row.applied_coupon.discounts_until,
            })
            .collect();
    let refs: Vec<&AppliedCouponRowNew> = applied.iter().collect();
    mint_coupon_credit_tx(conn, controls, tenant_id, &refs, at)
        .await
        .map(|_| ())
}

/// Funds the credit of the promotional credit coupons among `applied`, one grant per applied
/// coupon (its `source_id`), so a replay funds nothing more. Other coupons, and coupons of a
/// subscription that has not started, fund nothing yet. `at` is when the credit is added, in
/// business time: its term runs from then.
pub(crate) async fn mint_coupon_credit_tx(
    conn: &mut PgConn,
    controls: &dyn CreditControlHooks,
    tenant_id: TenantId,
    applied: &[&AppliedCouponRowNew],
    at: DateTime<Utc>,
) -> StoreResult<Vec<CouponCreditRedemption>> {
    if applied.is_empty() {
        return Ok(Vec::new());
    }
    let coupon_ids: Vec<CouponId> = applied.iter().map(|a| a.coupon_id).unique().collect();
    let coupons: HashMap<CouponId, Coupon> = CouponRow::list_by_ids(conn, &coupon_ids, &tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .into_iter()
        .map(|row| TryInto::<Coupon>::try_into(row).map(|coupon| (coupon.id, coupon)))
        .collect::<Result<_, _>>()?;
    // A credit grant's own coupon row is funded by its offer, by the grant's window (R-174).
    let grant_definitions: Vec<CouponId> =
        diesel_models::offers::OfferGrantRow::list_by_coupons(conn, &coupon_ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .filter(|grant| {
                grant.coupon_id.is_some_and(|id| {
                    coupons
                        .get(&id)
                        .is_some_and(|coupon| coupon.offer_id != Some(grant.offer_id))
                })
            })
            .filter_map(|grant| grant.coupon_id)
            .collect();
    let credited: Vec<(&AppliedCouponRowNew, &Coupon)> = applied
        .iter()
        .filter_map(|a| {
            coupons
                .get(&a.coupon_id)
                .filter(|coupon| coupon.is_credit())
                .filter(|coupon| !grant_definitions.contains(&coupon.id))
                .map(|coupon| (*a, coupon))
        })
        .collect();
    if credited.is_empty() {
        return Ok(Vec::new());
    }
    // Serializes funding per coupon, so the once-per-customer and redemption-limit checks below see
    // the grants of concurrent settlements that applied the code without validating it again.
    let credit_coupon_ids: Vec<CouponId> = credited.iter().map(|(_, c)| c.id).unique().collect();
    CouponRow::lock_redemption_funding(conn, &credit_coupon_ids)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

    let subscription_ids: Vec<_> = credited
        .iter()
        .map(|(a, _)| a.subscription_id)
        .unique()
        .collect();
    let subscriptions: HashMap<_, SubscriptionRow> =
        SubscriptionRow::list_by_ids(conn, &subscription_ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .filter(|row| row.subscription.tenant_id == tenant_id)
            .map(|row| (row.subscription.id, row.subscription))
            .collect();

    let mut redemptions = Vec::with_capacity(credited.len());
    for (applied_coupon, coupon) in credited {
        if !coupon.is_credit() {
            continue;
        }
        let subscription = subscriptions
            .get(&applied_coupon.subscription_id)
            .ok_or_else(|| precondition("the subscription of a redeemed coupon was not found"))?;
        let subscription_currency = &subscription.currency;
        let resolved = coupon.discount_in(subscription_currency);
        let Some(
            discount @ CouponDiscount::Credit {
                currency,
                expires_in_days,
                scope,
                ..
            },
        ) = &resolved
        else {
            continue;
        };
        if subscription_currency != currency {
            return Err(invalid(format!(
                "coupon {} grants credit with no amount in {subscription_currency}, the subscription's currency",
                coupon.code
            )));
        }
        if !has_started(subscription) {
            continue;
        }
        // Every transition that starts the subscription comes here: the first one's grant stands.
        if let Some(grant) = CustomerCreditGrantRow::find_by_source(
            conn,
            tenant_id,
            source::COUPON,
            applied_coupon.id.as_uuid(),
        )
        .await?
        {
            redemptions.push(CouponCreditRedemption {
                applied_coupon_id: applied_coupon.id,
                amount_minor: grant.amount,
                currency: currency.clone(),
                expires_at: grant.expires_at,
            });
            continue;
        }
        if AppliedCouponRow::customer_redemption_funded(
            conn,
            tenant_id,
            coupon.id,
            applied_coupon.customer_id,
            source::COUPON,
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        {
            unfunded(conn, applied_coupon, "already funded for this customer").await?;
            continue;
        }
        if let Some(limit) = coupon.redemption_limit
            && AppliedCouponRow::count_funded_redemptions(
                conn,
                tenant_id,
                coupon.id,
                source::COUPON,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?
                >= i64::from(limit)
        {
            unfunded(conn, applied_coupon, "redemption limit reached").await?;
            continue;
        }
        let amount_minor = discount.credit_minor().ok_or_else(|| {
            invalid("promotional credit has more decimal places than its currency allows")
        })?;
        // The caller holds the customer's lock: re-taking it reads the zones the grant lapses in.
        let lock = crate::repositories::credit::customer_credit::lock_customer_tx(
            conn,
            tenant_id,
            applied_coupon.customer_id,
        )
        .await?;
        let expires_at = expires_in_days
            .map(|days| {
                meteroid_domain::credit::CreditTerm::Days(days)
                    .lapses_at(lock.timezone_history(), at)
                    .ok_or_else(|| invalid("the promotional credit expiry is out of range"))
            })
            .transpose()?;
        let reason = format!("Promo code {}", coupon.code);
        let grant = credit::fund_tx(
            conn,
            controls,
            CreditFunding {
                tenant_id,
                customer_id: applied_coupon.customer_id,
                currency: currency.clone(),
                scope: match scope {
                    CouponCreditScope::Customer => GrantScope::customer_wide(),
                    CouponCreditScope::Subscription => GrantScope {
                        subscription_id: Some(applied_coupon.subscription_id),
                        ..GrantScope::customer_wide()
                    },
                },
                amount_minor,
                classification: GrantClassification::Promotional,
                priority: DEFAULT_PRIORITY,
                effective_at: at,
                expires_at,
                occurred_at: at,
                now: at,
                source_kind: source::COUPON,
                source_id: applied_coupon.id.as_uuid(),
                cost: Some(CreditCost::given(currency)),
                rollover: None,
                invoice_id: None,
                line_local_id: None,
                credit_note_id: None,
                reason,
                reference: Some(coupon.code.clone()),
                created_by: None,
                pays_usage_from: None,
            },
        )
        .await?;
        redemptions.push(CouponCreditRedemption {
            applied_coupon_id: applied_coupon.id,
            amount_minor: grant.amount,
            currency: currency.clone(),
            expires_at: grant.expires_at,
        });
    }
    Ok(redemptions)
}

/// A redemption applied without validation (an asynchronous checkout settling) that may not fund
/// its credit: it is deactivated, so the subscription shows it never applied.
async fn unfunded(
    conn: &mut PgConn,
    applied_coupon: &AppliedCouponRowNew,
    reason: &str,
) -> StoreResult<()> {
    log::warn!(
        "promo credit of coupon {} not funded for customer {} ({reason}); applied coupon {} deactivated",
        applied_coupon.coupon_id,
        applied_coupon.customer_id,
        applied_coupon.id
    );
    AppliedCouponRow::deactivate(conn, applied_coupon.id)
        .await
        .map_err(Into::<Report<StoreError>>::into)
}

/// Customer-facing: the portal shows these messages as they are.
fn refused(message: &str) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.to_owned()))
}

/// One answer for every code that cannot be redeemed, so codes cannot be probed.
pub const CODE_NOT_REDEEMABLE: &str = "This code can't be redeemed on your account.";
pub const CODE_ALREADY_REDEEMED: &str = "You've already redeemed this code.";
pub const NO_ACTIVE_SUBSCRIPTION: &str = "You need an active subscription to redeem a code.";
/// A code for one subscription, with several it may apply to: the refusal carries them
/// (`SubscriptionRequired`), and naming one redeems it there.
pub const SUBSCRIPTION_REQUIRED: &str = "Choose the subscription this code applies to.";
/// Matches the longest code a coupon can be created with.
pub const MAX_CODE_LENGTH: usize = 64;

impl ServicesEdge {
    /// Redeems a promotional credit code on the customer's own behalf, with every check of a code
    /// (R-181), on `subscription_id` or else the oldest started subscription it applies to,
    /// recorded as an application naming it (R-183). A code for one subscription needs it named
    /// when several qualify.
    pub async fn redeem_coupon_credit_code(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        code: &str,
        subscription_id: Option<SubscriptionId>,
    ) -> StoreResult<CouponCreditRedemption> {
        self.redeem_coupon_credit_code_on(
            tenant_id,
            customer_id,
            code,
            subscription_id,
            common_clock::now(),
            false,
        )
        .await
    }

    /// `redeem_coupon_credit_code` at `at`: the code must have existed and been valid then, and its
    /// credit is funded from then. Past moments are a sandbox replay's only.
    pub(crate) async fn redeem_coupon_credit_code_on(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
        code: &str,
        subscription_id: Option<SubscriptionId>,
        at: DateTime<Utc>,
        replayed: bool,
    ) -> StoreResult<CouponCreditRedemption> {
        if at > common_clock::now() {
            return Err(invalid("a code cannot be redeemed at a future moment"));
        }
        // Matched as every code is (R-181): exactly, trimmed, then ignoring ASCII case.
        let code = code.trim().to_owned();
        if code.is_empty() || code.chars().count() > MAX_CODE_LENGTH {
            return Err(refused(CODE_NOT_REDEEMABLE));
        }
        self.store
            .transaction(|conn| {
                let code = &code;
                async move {
                    redeem_coupon_credit_code_tx(
                        &self.services,
                        conn,
                        tenant_id,
                        customer_id,
                        code,
                        subscription_id,
                        at,
                        replayed,
                    )
                    .await
                }
                .scope_boxed()
            })
            .await
    }
}

/// The portal's single answer to a refused code: already redeemed, else not redeemable.
fn portal_refusal(refusal: OfferRefusal) -> Report<StoreError> {
    match refusal {
        OfferRefusal::CodeAlreadyRedeemed
        | OfferRefusal::AlreadyGiven
        | OfferRefusal::AlreadyApplied => refused(CODE_ALREADY_REDEEMED),
        _ => refused(CODE_NOT_REDEEMABLE),
    }
}

#[allow(clippy::too_many_arguments)]
async fn redeem_coupon_credit_code_tx(
    services: &crate::services::Services,
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer_id: CustomerId,
    code: &str,
    subscription_id: Option<SubscriptionId>,
    at: DateTime<Utc>,
    replayed: bool,
) -> StoreResult<CouponCreditRedemption> {
    let lock = credit::lock_customer_tx(conn, tenant_id, customer_id).await?;
    let mut subscriptions = SubscriptionRow::find_active_by_customer(conn, customer_id, tenant_id)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;
    subscriptions.retain(has_started);
    if subscriptions.is_empty() {
        return Err(refused(NO_ACTIVE_SUBSCRIPTION));
    }
    subscriptions.sort_by_key(|subscription| (subscription.start_date, subscription.id.as_uuid()));

    let not_redeemable = || refused(CODE_NOT_REDEEMABLE);
    let coupon = codes::resolve_tx(conn, tenant_id, &[CodeAsk::Code(code)])
        .await?
        .pop()
        .and_then(Result::ok)
        .ok_or_else(not_redeemable)?;
    let Some(CouponDiscount::Credit { scope, .. }) = coupon.discount.clone() else {
        return Err(not_redeemable());
    };

    subscriptions.retain(|subscription| coupon.amount_in(&subscription.currency).is_some());
    let scoped = !coupon.plan_ids.is_empty() || !coupon.add_on_ids.is_empty();
    let mut plans = HashMap::new();
    let mut add_ons: HashMap<SubscriptionId, Vec<common_domain::ids::AddOnId>> = HashMap::new();
    if !subscriptions.is_empty() {
        let version_ids: Vec<_> = subscriptions.iter().map(|s| s.plan_version_id).collect();
        plans = PlanVersionRow::get_plan_ids_by_version_ids(conn, &version_ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
    }
    if scoped && !coupon.add_on_ids.is_empty() {
        let ids: Vec<SubscriptionId> = subscriptions.iter().map(|s| s.id).collect();
        let rows = SubscriptionAddOnRow::list_all_by_subscriptions(conn, tenant_id, &ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        for row in rows.into_iter().filter(|row| row.effective_to.is_none()) {
            add_ons
                .entry(row.subscription_id)
                .or_default()
                .push(row.add_on_id);
        }
    }
    subscriptions.retain(|subscription| {
        coupon.applies_to(
            plans.get(&subscription.plan_version_id).copied(),
            add_ons
                .get(&subscription.id)
                .map(Vec::as_slice)
                .unwrap_or_default(),
        )
    });
    if let Some(named) = subscription_id {
        subscriptions.retain(|subscription| subscription.id == named);
    } else if scope == CouponCreditScope::Subscription && subscriptions.len() > 1 {
        let ids: Vec<SubscriptionId> = subscriptions.iter().map(|s| s.id).collect();
        let plans: HashMap<SubscriptionId, String> = SubscriptionRow::list_by_ids(conn, &ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|row| (row.subscription.id, row.plan_name))
            .collect();
        let choices = subscriptions
            .iter()
            .map(|subscription| RedeemableSubscription {
                id: subscription.id,
                plan_name: plans.get(&subscription.id).cloned().unwrap_or_default(),
                start_date: subscription.start_date,
            })
            .collect();
        return Err(refused(SUBSCRIPTION_REQUIRED).attach_opaque(SubscriptionRequired(choices)));
    }
    let subscription = subscriptions
        .into_iter()
        .next()
        .ok_or_else(not_redeemable)?;

    // Every check of a code (R-181), under its lock, on the subscription chosen.
    let add_on_ids: Vec<common_domain::ids::AddOnId> =
        add_ons.get(&subscription.id).cloned().unwrap_or_default();
    let ctx = CodeContext {
        tenant_id,
        customer: Some(customer_id),
        plan: plans
            .get(&subscription.plan_version_id)
            .map(|plan_id| (*plan_id, subscription.plan_version_id)),
        add_on_ids: &add_on_ids,
        currency: Some(subscription.currency.as_str()),
        at,
        use_: if replayed {
            CodeUse::Replay { at }
        } else {
            CodeUse::Running {
                subscription: subscription.id,
            }
        },
    };
    let checked = match codes::check_tx(conn, &ctx, &[CodeAsk::Id(coupon.id)], true)
        .await?
        .pop()
    {
        Some(Ok(checked)) => checked,
        Some(Err(refusal)) => return Err(portal_refusal(refusal)),
        None => return Err(not_redeemable()),
    };
    let redeemed = codes::redeem_tx(
        services,
        conn,
        &common_domain::actor::Actor::Customer { id: customer_id },
        &[Redemption {
            subscription_id: subscription.id,
            tenant_id,
            checked: &checked,
            source: OfferSource::Coupon,
            anchoring: Anchoring::Running {
                discounts_from: lock.timezone_history().day_of(at),
            },
        }],
        at,
    )
    .await?
    .pop()
    .ok_or_else(|| precondition("the code was not redeemed"))?;
    let applied_coupon_id = redeemed
        .applied_coupon_id
        .ok_or_else(|| precondition("a credit code wrote no applied coupon"))?;
    let grant = CustomerCreditGrantRow::find_by_source(
        conn,
        tenant_id,
        source::COUPON,
        applied_coupon_id.as_uuid(),
    )
    .await?
    .ok_or_else(|| precondition("the promotional credit was not funded"))?;
    Ok(CouponCreditRedemption {
        applied_coupon_id,
        amount_minor: grant.amount,
        currency: subscription.currency,
        expires_at: grant.expires_at,
    })
}
