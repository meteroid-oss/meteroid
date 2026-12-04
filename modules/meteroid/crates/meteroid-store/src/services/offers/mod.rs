//! Offers (ADR 0019): the catalog and plans' start offers (`catalog`), the one resolution of a
//! creation's offer with its trial (`resolve`), what an offer writes on a subscription and when
//! (`apply`), and a subscription's grants as read (`grants`).
pub(crate) mod apply;
pub(crate) mod catalog;
pub(crate) mod codes;
pub(crate) mod follow;
pub(crate) mod grants;
pub(crate) mod resolve;
pub(crate) mod running;

use std::collections::HashMap;

use chrono::NaiveDate;
use common_domain::actor::Actor;
use common_domain::ids::{
    CouponId, CustomerId, OfferApplicationId, OfferGrantId, OfferId, PlanId, PlanVersionId,
    SubscriptionId, TenantId,
};
use diesel_models::PgConn;
use scoped_futures::ScopedFutureExt;

use crate::services::{Services, ServicesEdge};
use codes::{CheckedCode, CodeAsk, Redeemed};
use meteroid_domain::StoreResult;
use meteroid_domain::offers::{
    Offer, OfferKeys, OfferNew, OfferPatch, OfferSource, OfferUse, PlanStartOffer,
    StartOfferChange, SubscriptionGrant,
};

pub(crate) use apply::end_with_subscription_tx;
pub(in crate::services) use apply::materialize_started_tx;
pub(crate) use resolve::resolve_tx;

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

fn invalid(message: impl Into<String>) -> error_stack::Report<meteroid_domain::errors::StoreError> {
    error_stack::Report::new(meteroid_domain::errors::StoreError::InvalidArgument(
        message.into(),
    ))
}

impl ServicesEdge {
    /// A page of the catalog's offers, by id after `after`.
    pub async fn list_offers(
        &self,
        tenant_id: TenantId,
        after: Option<OfferId>,
        newest_first: bool,
        include_archived: bool,
        limit: i64,
    ) -> StoreResult<Vec<Offer>> {
        let mut conn = self.store.get_conn().await?;
        let rows = db(
            diesel_models::trial_offers::TrialOfferRow::list_standalone_after(
                &mut conn,
                &tenant_id,
                after,
                newest_first,
                include_archived,
                limit,
            )
            .await,
        )?;
        catalog::offers_of_rows(&mut conn, tenant_id, rows).await
    }

    /// The name of the start offer of `plan_version_id`'s plan when `customer_id` already had it
    /// (R-173): a creation asking it by default gets neither it nor its trial.
    pub async fn start_offer_already_had(
        &self,
        tenant_id: TenantId,
        plan_version_id: PlanVersionId,
        customer_id: CustomerId,
    ) -> StoreResult<Option<String>> {
        let mut conn = self.store.get_conn().await?;
        let plan =
            crate::services::trials::PlanRef::of_version_tx(&mut conn, tenant_id, plan_version_id)
                .await?;
        let Some(id) = plan.trial_offer_id else {
            return Ok(None);
        };
        let offer = catalog::find_tx(&mut conn, tenant_id, id).await?;
        if offer.archived_at.is_some() {
            return Ok(None);
        }
        let had = resolve::given_tx(&mut conn, tenant_id, customer_id, &offer, &plan).await?;
        Ok(had.then_some(offer.name))
    }

    /// The tenant's offer `id`: a catalog offer, a plan's own or a coupon's.
    pub async fn find_offer(&self, tenant_id: TenantId, id: OfferId) -> StoreResult<Offer> {
        let mut conn = self.store.get_conn().await?;
        catalog::find_tx(&mut conn, tenant_id, id).await
    }

    /// The codes and names of the tenant's offers among `ids`, in one read; an id naming none is
    /// left out.
    pub async fn offer_keys(
        &self,
        tenant_id: TenantId,
        ids: &[OfferId],
    ) -> StoreResult<HashMap<OfferId, OfferKeys>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut conn = self.store.get_conn().await?;
        let rows = db(diesel_models::trial_offers::TrialOfferRow::list_by_ids(
            &mut conn, &tenant_id, ids,
        )
        .await)?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let keys = OfferKeys {
                    code: row.code,
                    name: row.name,
                };
                (row.id, keys)
            })
            .collect())
    }

    /// The codes of the tenant's coupons among `ids`, in one read; an id naming none, or a coupon
    /// without a code, is left out.
    pub async fn coupon_codes(
        &self,
        tenant_id: TenantId,
        ids: &[CouponId],
    ) -> StoreResult<HashMap<CouponId, String>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut conn = self.store.get_conn().await?;
        let rows =
            db(diesel_models::coupons::CouponRow::list_by_ids(&mut conn, ids, &tenant_id).await)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| Some((row.id, row.code?)))
            .collect())
    }

    pub async fn create_offer(&self, tenant_id: TenantId, offer: OfferNew) -> StoreResult<Offer> {
        self.create_offer_with_code(tenant_id, offer, None).await
    }

    /// A catalog offer under `code`, unique per tenant (ADR-0013); none: its name's slug.
    pub async fn create_offer_with_code(
        &self,
        tenant_id: TenantId,
        offer: OfferNew,
        code: Option<String>,
    ) -> StoreResult<Offer> {
        self.store
            .transaction(|conn| {
                async move { catalog::create_tx(conn, tenant_id, offer, code, true).await }
                    .scope_boxed()
            })
            .await
    }

    /// A catalog offer edited, for applications to come (R-170).
    pub async fn update_offer(
        &self,
        tenant_id: TenantId,
        id: OfferId,
        patch: OfferPatch,
    ) -> StoreResult<Offer> {
        self.store
            .transaction(|conn| {
                async move { catalog::update_tx(conn, tenant_id, id, patch).await }.scope_boxed()
            })
            .await
    }

    /// Archived, a catalog offer is given no more; the plans it was the start offer of.
    pub async fn archive_offer(
        &self,
        tenant_id: TenantId,
        id: OfferId,
    ) -> StoreResult<Vec<PlanId>> {
        self.store
            .transaction(|conn| {
                async move { catalog::archive_tx(conn, tenant_id, id).await }.scope_boxed()
            })
            .await
    }

    /// Unarchived, a catalog offer is given again; no plan names it again.
    pub async fn unarchive_offer(&self, tenant_id: TenantId, id: OfferId) -> StoreResult<Offer> {
        self.store
            .transaction(|conn| {
                async move { catalog::unarchive_tx(conn, tenant_id, id).await }.scope_boxed()
            })
            .await
    }

    pub async fn offers_used_by(
        &self,
        tenant_id: TenantId,
        offers: &[OfferId],
    ) -> StoreResult<HashMap<OfferId, OfferUse>> {
        let mut conn = self.store.get_conn().await?;
        catalog::used_by_tx(&mut conn, tenant_id, offers).await
    }

    /// The start offer of each of `plans` that has one.
    pub async fn plan_start_offers(
        &self,
        tenant_id: TenantId,
        plans: &[PlanId],
    ) -> StoreResult<HashMap<PlanId, PlanStartOffer>> {
        let mut conn = self.store.get_conn().await?;
        catalog::plan_start_offers_tx(&mut conn, tenant_id, plans).await
    }

    pub async fn set_plan_start_offer(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        plan_id: PlanId,
        change: StartOfferChange,
    ) -> StoreResult<Option<PlanStartOffer>> {
        self.services
            .set_plan_start_offer(actor, tenant_id, plan_id, change)
            .await
    }

    /// A catalog offer applied to a running subscription now, its discounts from the next period
    /// (R-184); the grants it gave.
    pub async fn apply_offer(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        offer_id: OfferId,
        source: OfferSource,
    ) -> StoreResult<Vec<SubscriptionGrant>> {
        self.services
            .apply_offer(actor, tenant_id, subscription_id, offer_id, source)
            .await
    }

    /// [`Self::apply_offer`] in the caller's transaction, so what records the reason for it
    /// commits with it; the application made.
    pub async fn apply_offer_tx(
        &self,
        conn: &mut PgConn,
        actor: &Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        offer_id: OfferId,
        source: OfferSource,
    ) -> StoreResult<OfferApplicationId> {
        // Boxed so callers hold a pointer, not this state machine; see services/mod.rs.
        Box::pin(running::apply_now_tx(
            &self.services,
            conn,
            actor,
            tenant_id,
            subscription_id,
            offer_id,
            source,
        ))
        .await
    }

    /// What a catalog offer would give a running subscription now, with the day its discounts
    /// start, or why it is refused (the inner error); nothing is locked or written. A
    /// subscription not running is an error, as for `apply_offer`.
    pub async fn check_apply_offer_now(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        offer_id: OfferId,
    ) -> StoreResult<StoreResult<(Offer, NaiveDate)>> {
        let mut conn = self.store.get_conn().await?;
        running::check_apply_now_tx(
            &self.services,
            &mut conn,
            tenant_id,
            subscription_id,
            offer_id,
        )
        .await
    }

    /// A code redeemed on a running subscription now (R-181, R-184).
    pub async fn redeem_now(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        code: CodeAsk<'_>,
        source: OfferSource,
    ) -> StoreResult<Redeemed> {
        self.services
            .redeem_now(actor, tenant_id, subscription_id, code, source)
            .await
    }

    /// Whether the coupon `code` names gives a catalog offer rather than a discount: the
    /// `offers` gate's on a running subscription. An unknown code gives none, refused on redeem.
    pub async fn code_gives_offer(
        &self,
        tenant_id: TenantId,
        code: CodeAsk<'_>,
    ) -> StoreResult<bool> {
        let mut conn = self.store.get_conn().await?;
        let (named, rows) =
            codes::named_rows_tx(&mut conn, tenant_id, std::slice::from_ref(&code), false).await?;
        Ok(named
            .first()
            .and_then(|named| named.as_ref().ok())
            .and_then(|id| rows.iter().find(|row| row.id == *id))
            .is_some_and(|row| row.discount.is_none()))
    }

    /// What a code would give a running subscription now, or why it is refused; nothing is
    /// locked or written. A subscription not running is an error, as for `redeem_now`.
    pub async fn check_redeem_now(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        code: CodeAsk<'_>,
    ) -> StoreResult<Result<CheckedCode, codes::CodeRefusal>> {
        let mut conn = self.store.get_conn().await?;
        running::check_redeem_now_tx(&self.services, &mut conn, tenant_id, subscription_id, &code)
            .await
    }

    /// What a code would give in `ctx`, or why it is refused (R-181); nothing is locked.
    pub async fn check_coupon_code(
        &self,
        tenant_id: TenantId,
        code: CodeAsk<'_>,
        ctx: codes::CodeContext<'_>,
    ) -> StoreResult<Result<CheckedCode, codes::CodeRefusal>> {
        self.services.check_coupon_code(tenant_id, code, ctx).await
    }

    /// A grant of a subscription ended now, in every edition (R-185).
    pub async fn end_grant(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        grant_id: OfferGrantId,
    ) -> StoreResult<()> {
        self.services
            .end_grant(actor, tenant_id, subscription_id, grant_id)
            .await
    }

    /// A code's redemption on a subscription ended now, in every edition (R-185).
    pub async fn end_coupon(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        coupon_id: CouponId,
    ) -> StoreResult<()> {
        self.services
            .end_coupon(actor, tenant_id, subscription_id, coupon_id)
            .await
    }

    pub async fn subscription_grants(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Vec<SubscriptionGrant>> {
        Ok(self
            .subscriptions_grants(tenant_id, &[subscription_id])
            .await?
            .remove(&subscription_id)
            .unwrap_or_default())
    }

    pub async fn subscriptions_grants(
        &self,
        tenant_id: TenantId,
        subscriptions: &[SubscriptionId],
    ) -> StoreResult<HashMap<SubscriptionId, Vec<SubscriptionGrant>>> {
        let mut conn = self.store.get_conn().await?;
        grants::subscription_grants_tx(&mut conn, tenant_id, subscriptions).await
    }

    /// The applications naming a coupon on each of `subscriptions`, withdrawn ones included: the
    /// codes redeemed there (R-176), whether or not their offer gives grants.
    pub async fn subscriptions_coupon_applications(
        &self,
        tenant_id: TenantId,
        subscriptions: &[SubscriptionId],
    ) -> StoreResult<HashMap<SubscriptionId, Vec<meteroid_domain::offers::OfferApplication>>> {
        if subscriptions.is_empty() {
            return Ok(HashMap::new());
        }
        let mut conn = self.store.get_conn().await?;
        let mut applications: HashMap<
            SubscriptionId,
            Vec<meteroid_domain::offers::OfferApplication>,
        > = HashMap::new();
        for row in db(
            diesel_models::offers::OfferApplicationRow::list_by_subscriptions(
                &mut conn,
                &tenant_id,
                subscriptions,
            )
            .await,
        )? {
            if row.coupon_id.is_none() {
                continue;
            }
            let application = meteroid_domain::offers::OfferApplication::try_from(row)?;
            applications
                .entry(application.subscription_id)
                .or_default()
                .push(application);
        }
        Ok(applications)
    }
}

impl Services {
    pub(in crate::services) async fn set_plan_start_offer(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        plan_id: PlanId,
        change: StartOfferChange,
    ) -> StoreResult<Option<PlanStartOffer>> {
        self.store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    catalog::set_plan_start_offer_tx(
                        &self.store.internal,
                        conn,
                        actor,
                        tenant_id,
                        plan_id,
                        change,
                    )
                    .await?;
                    Ok(catalog::plan_start_offers_tx(conn, tenant_id, &[plan_id])
                        .await?
                        .remove(&plan_id))
                }
                .scope_boxed()
            })
            .await
    }

    pub(in crate::services) async fn apply_offer(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        offer_id: OfferId,
        source: OfferSource,
    ) -> StoreResult<Vec<SubscriptionGrant>> {
        self.store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    let application = running::apply_now_tx(
                        self,
                        conn,
                        actor,
                        tenant_id,
                        subscription_id,
                        offer_id,
                        source,
                    )
                    .await?;
                    Ok(
                        grants::subscription_grants_tx(conn, tenant_id, &[subscription_id])
                            .await?
                            .remove(&subscription_id)
                            .unwrap_or_default()
                            .into_iter()
                            .filter(|grant| grant.application.id == application)
                            .collect(),
                    )
                }
                .scope_boxed()
            })
            .await
    }

    pub(in crate::services) async fn redeem_now(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        code: CodeAsk<'_>,
        source: OfferSource,
    ) -> StoreResult<Redeemed> {
        let code = &code;
        self.store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    running::redeem_now_tx(
                        self,
                        conn,
                        actor,
                        tenant_id,
                        subscription_id,
                        code,
                        source,
                    )
                    .await
                }
                .scope_boxed()
            })
            .await
    }

    pub(crate) async fn check_coupon_code(
        &self,
        tenant_id: TenantId,
        code: CodeAsk<'_>,
        ctx: codes::CodeContext<'_>,
    ) -> StoreResult<Result<CheckedCode, codes::CodeRefusal>> {
        let ctx = codes::CodeContext { tenant_id, ..ctx };
        let mut conn = self.store.get_conn().await?;
        codes::check_explained_tx(&mut conn, &ctx, &[code], false)
            .await?
            .pop()
            .ok_or_else(|| invalid("no code was checked"))
    }

    pub(in crate::services) async fn end_grant(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        grant_id: OfferGrantId,
    ) -> StoreResult<()> {
        self.store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    running::end_grant_tx(self, conn, actor, tenant_id, subscription_id, grant_id)
                        .await
                }
                .scope_boxed()
            })
            .await
    }

    pub(in crate::services) async fn end_coupon(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
        coupon_id: CouponId,
    ) -> StoreResult<()> {
        self.store
            .transaction(|conn| {
                let actor = &actor;
                async move {
                    running::end_coupon_tx(self, conn, actor, tenant_id, subscription_id, coupon_id)
                        .await
                }
                .scope_boxed()
            })
            .await
    }
}
