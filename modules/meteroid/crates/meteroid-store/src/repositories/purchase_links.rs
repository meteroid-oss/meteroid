use std::collections::{HashMap, HashSet};

use chrono::NaiveDateTime;
use common_domain::ids::{
    BaseId, CheckoutSessionId, CustomerId, OfferId, PlanId, ProductFamilyId, PurchaseLinkId,
    PurchaseLinkSessionId, SubscriptionId, TenantId,
};
use diesel_models::checkout_sessions::CheckoutSessionRow;
use diesel_models::coupons::CouponRow;
use diesel_models::customers::CustomerRow;
use diesel_models::plans::PlanRow;
use diesel_models::product_family_journeys::ProductFamilyJourneyRow;
use diesel_models::purchase_links::{
    PurchaseBindingRow, PurchaseLinkRow, PurchaseLinkRowNew, PurchaseLinkRowUpdate,
    PurchaseLinkSessionRestart, PurchaseLinkSessionRow, PurchaseLinkSessionRowNew,
    PurchasePowSpentRowNew, PurchaseSessionSource,
};
use diesel_models::query::coupons::CodeMatch;
use diesel_models::trial_offers::TrialOfferRow;
use error_stack::Report;
use scoped_futures::ScopedFutureExt;

use crate::Store;
use crate::repositories::plans::PlansInterface;
use crate::repositories::price_components::PriceComponentInterface;
use crate::services::offers::resolve::not_givable_in;
use crate::services::offers::{catalog, codes};
use crate::store::PgConn;
use meteroid_domain::StoreResult;
use meteroid_domain::constants::Currencies;
use meteroid_domain::coupons::Coupon;
use meteroid_domain::eligibility::CustomerFacts;
use meteroid_domain::enums::{PlanStatusEnum, PlanTypeEnum};
use meteroid_domain::errors::{OfferRefusal, StoreError};
use meteroid_domain::offers::Offer;
use meteroid_domain::plan_options::PlanOptionRef;
use meteroid_domain::price_cells::{
    OptionPricing, currencies, priced_options, resolve_option, sold_options,
};
use meteroid_domain::product_family_journeys::{GetStarted, ProductFamilyJourney};
use meteroid_domain::purchase_links::{
    CheckoutChoice, HostedCheckout, InstanceId, LivePurchaseLink, PURCHASE_LINK_TOKEN_LENGTH,
    PurchaseAttemptRestart, PurchaseCodeRefusal, PurchaseLink, PurchaseLinkNew,
    PurchaseLinkSession, PurchaseLinkSessionNew, PurchaseLinkUpdate, PurchaseLinkWithStats,
    PurchaseRecordConflict, PurchaseSource, ensure_one_applied, generate_purchase_link_token,
};
pub use meteroid_domain::purchase_links::{ListedPurchaseLink, PurchaseBinding};
use meteroid_domain::{Plan, PlanVersion, PlanVersionFilter};

const MAX_NAME_LENGTH: usize = 200;

#[async_trait::async_trait]
pub trait PurchaseLinksInterface {
    async fn create_purchase_link(
        &self,
        link: PurchaseLinkNew,
    ) -> StoreResult<PurchaseLinkWithStats>;

    async fn list_purchase_links(
        &self,
        tenant_id: TenantId,
        plan_id: Option<PlanId>,
        include_archived: bool,
    ) -> StoreResult<Vec<PurchaseLinkWithStats>>;

    async fn get_purchase_link(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkId,
    ) -> StoreResult<PurchaseLinkWithStats>;

    async fn update_purchase_link(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkId,
        update: PurchaseLinkUpdate,
    ) -> StoreResult<PurchaseLinkWithStats>;

    /// Replaces the token: the previous URL stops working.
    async fn regenerate_purchase_link_token(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkId,
    ) -> StoreResult<PurchaseLinkWithStats>;

    async fn archive_purchase_link(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkId,
    ) -> StoreResult<PurchaseLinkWithStats>;

    /// The link behind a public token, when it can be bought from (not archived, plan
    /// active with a published version). `None` otherwise, whatever the reason.
    async fn find_live_purchase_link(&self, token: &str) -> StoreResult<Option<LivePurchaseLink>>;

    /// A product line's hosted checkout, by its checkout token, selling `choice`: a plan of the
    /// line's self-serve ladder sold self-serve, active and published, in an option and currency
    /// it sells. `None` otherwise, whatever the reason, as an unknown link.
    async fn find_hosted_checkout(
        &self,
        token: &str,
        choice: &CheckoutChoice,
    ) -> StoreResult<Option<HostedCheckout>>;

    async fn find_purchase_attempt(
        &self,
        tenant_id: TenantId,
        source: PurchaseSource,
        attempt_id: &str,
    ) -> StoreResult<Option<PurchaseLinkSession>>;

    /// Purchases started from the product line's hosted checkout, and how many completed.
    async fn hosted_checkout_counts(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<(u32, u32)>;

    /// Records a proof-of-work challenge as used; `false` when it already was (a replay).
    async fn spend_pow_challenge(
        &self,
        challenge: &str,
        expires_at: NaiveDateTime,
    ) -> StoreResult<bool>;

    async fn purge_spent_pow_challenges(&self) -> StoreResult<usize>;

    /// Declined checkout charges of a purchase customer, across its restarts.
    async fn count_purchase_declines(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<i64>;

    async fn insert_purchase_link_session(
        &self,
        session: PurchaseLinkSessionNew,
    ) -> StoreResult<Result<PurchaseLinkSession, PurchaseRecordConflict>>;

    /// Points the attempt at a new checkout, unless it moved since it was read (its checkout
    /// is no longer `previous_checkout`, or the reused customer was cleaned up meanwhile).
    async fn restart_purchase_attempt(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkSessionId,
        previous_checkout: Option<CheckoutSessionId>,
        reuses_customer: bool,
        restart: PurchaseAttemptRestart,
    ) -> StoreResult<Result<(), PurchaseRecordConflict>>;

    /// The coupon a buyer with `facts` redeems with `code` on the plan of a link in
    /// `currency`; `Err` with why they cannot, in words for them.
    async fn check_coupon_code(
        &self,
        tenant_id: TenantId,
        code: &str,
        plan_id: PlanId,
        currency: &str,
        facts: &CustomerFacts,
    ) -> StoreResult<Result<Coupon, PurchaseCodeRefusal>>;

    /// The catalog offer `offer_id` (a link's) gives a purchase in `currency`: `None` without one
    /// or once it is archived (purchases go without it); `Err` with why when it cannot be given in
    /// `currency`.
    async fn purchase_offer(
        &self,
        tenant_id: TenantId,
        offer_id: Option<OfferId>,
        currency: &str,
    ) -> StoreResult<Result<Option<Offer>, String>>;

    /// False only for checkout sessions started from a link that refuses coupon codes.
    async fn checkout_accepts_coupon_codes(
        &self,
        tenant_id: TenantId,
        checkout_session_id: CheckoutSessionId,
    ) -> StoreResult<bool>;

    /// Archives the customers of purchases abandoned before `older_than`. Returns how many.
    async fn cleanup_abandoned_purchases(
        &self,
        older_than: NaiveDateTime,
        batch_size: i64,
    ) -> StoreResult<usize>;

    async fn list_listed_purchase_links(
        &self,
        tenant_id: TenantId,
    ) -> StoreResult<Vec<ListedPurchaseLink>>;

    /// Binding of a completed purchase (checkout_session.subscription_id set) started by licensed software.
    async fn find_purchase_binding_by_subscription(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Option<PurchaseBinding>>;

    /// Every completed purchase started by an installation id, newest first. Ids are not
    /// secret: callers keep the one whose key proves the claim.
    async fn find_purchase_binding_by_instance(
        &self,
        tenant_id: TenantId,
        instance_id: &InstanceId,
    ) -> StoreResult<Vec<PurchaseBinding>>;
}

#[async_trait::async_trait]
impl PurchaseLinksInterface for Store {
    async fn create_purchase_link(
        &self,
        link: PurchaseLinkNew,
    ) -> StoreResult<PurchaseLinkWithStats> {
        let name = validate_name(&link.name)?;
        validate_redirect_url("success_url", link.success_url.as_deref())?;
        validate_redirect_url("cancel_url", link.cancel_url.as_deref())?;

        let plan = self
            .get_plan(link.plan_id, link.tenant_id, PlanVersionFilter::Active)
            .await
            .map_err(|_| {
                Report::new(StoreError::InvalidArgument(
                    "The plan has no published version".to_string(),
                ))
            })?;
        ensure_purchasable(&plan.plan, plan.version.as_ref())?;
        ensure_listable(link.listed, plan.plan.issues_license)?;

        let mut conn = self.get_conn().await?;
        let option = match plan.version.as_ref() {
            Some(version) => self.sold_option(&mut conn, version, link.option).await?,
            None => None,
        };
        let sold_in = match plan.version.as_ref() {
            Some(version) => {
                self.link_currencies(&mut conn, version, option.as_deref())
                    .await?
            }
            None => Vec::new(),
        };
        ensure_one_applied(link.offer_id, link.coupon_code.as_deref())?;
        let coupon_code = link_coupon_code(
            &mut conn,
            link.tenant_id,
            link.plan_id,
            plan.version.as_ref(),
            &sold_in,
            link.coupon_code,
        )
        .await?;
        let offer = link_offer(
            &mut conn,
            link.tenant_id,
            plan.version.as_ref(),
            &sold_in,
            link.offer_id,
        )
        .await?;
        let row = PurchaseLinkRowNew {
            id: PurchaseLinkId::new(),
            tenant_id: link.tenant_id,
            plan_id: link.plan_id,
            name,
            token: generate_purchase_link_token(),
            allow_coupon_codes: link.allow_coupon_codes,
            listed: link.listed,
            success_url: link.success_url,
            cancel_url: link.cancel_url,
            require_billing_address: link.require_billing_address,
            tax_id_collection: link.tax_id_collection.into(),
            only_buyer_type: link.allowed_buyer_types.to_row(),
            plan_option: option,
            promotion_code: coupon_code,
            offer_id: offer.as_ref().map(|offer| offer.id),
        }
        .insert(&mut conn)
        .await
        .map_err(Into::<Report<StoreError>>::into)?;

        Ok(PurchaseLinkWithStats {
            link: row.into(),
            plan_name: plan.plan.name,
            started_count: 0,
            completed_count: 0,
            offer_name: offer.map(|offer| offer.name),
            applied_archived: false,
        })
    }

    async fn list_purchase_links(
        &self,
        tenant_id: TenantId,
        plan_id: Option<PlanId>,
        include_archived: bool,
    ) -> StoreResult<Vec<PurchaseLinkWithStats>> {
        let mut conn = self.get_conn().await?;
        let rows = PurchaseLinkRow::list(&mut conn, tenant_id, plan_id, include_archived)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        with_stats(&mut conn, tenant_id, rows).await
    }

    async fn get_purchase_link(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkId,
    ) -> StoreResult<PurchaseLinkWithStats> {
        let mut conn = self.get_conn().await?;
        let row = PurchaseLinkRow::find_by_id(&mut conn, tenant_id, id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        with_plan_and_stats(self, &mut conn, row).await
    }

    async fn update_purchase_link(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkId,
        update: PurchaseLinkUpdate,
    ) -> StoreResult<PurchaseLinkWithStats> {
        let name = validate_name(&update.name)?;
        validate_redirect_url("success_url", update.success_url.as_deref())?;
        validate_redirect_url("cancel_url", update.cancel_url.as_deref())?;

        ensure_one_applied(update.offer_id, update.coupon_code.as_deref())?;

        let mut conn = self.get_conn().await?;
        let mut option = None;
        let mut coupon_code = None;
        let mut offer_id = None;
        let sells_offer = update.option.is_some();
        let applies_coupon = update
            .coupon_code
            .as_deref()
            .is_some_and(|code| !code.trim().is_empty());
        let gives_offer = update.offer_id.is_some();
        if update.listed || sells_offer || applies_coupon || gives_offer {
            let current = PurchaseLinkRow::find_by_id(&mut conn, tenant_id, id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
            if update.listed {
                let plan = self.get_plan_overview(current.plan_id, tenant_id).await?;
                ensure_listable(true, plan.issues_license)?;
            }
            if sells_offer || applies_coupon || gives_offer {
                let version = self
                    .get_plan(current.plan_id, tenant_id, PlanVersionFilter::Active)
                    .await
                    .ok()
                    .and_then(|plan| plan.version)
                    .ok_or_else(|| {
                        Report::new(StoreError::InvalidArgument(
                            "The plan has no published version".to_string(),
                        ))
                    })?;
                if sells_offer {
                    option = self.sold_option(&mut conn, &version, update.option).await?;
                }
                let sold_in = self
                    .link_currencies(&mut conn, &version, option.as_deref())
                    .await?;
                coupon_code = link_coupon_code(
                    &mut conn,
                    tenant_id,
                    current.plan_id,
                    Some(&version),
                    &sold_in,
                    update.coupon_code,
                )
                .await?;
                offer_id = link_offer(
                    &mut conn,
                    tenant_id,
                    Some(&version),
                    &sold_in,
                    update.offer_id,
                )
                .await?
                .map(|offer| offer.id);
            }
        }
        let row = PurchaseLinkRow::update(
            &mut conn,
            tenant_id,
            id,
            PurchaseLinkRowUpdate {
                name,
                allow_coupon_codes: update.allow_coupon_codes,
                listed: update.listed,
                success_url: update.success_url,
                cancel_url: update.cancel_url,
                require_billing_address: update.require_billing_address,
                tax_id_collection: update.tax_id_collection.into(),
                only_buyer_type: update.allowed_buyer_types.to_row(),
                plan_option: option,
                promotion_code: coupon_code,
                offer_id,
            },
        )
        .await
        .map_err(Into::<Report<StoreError>>::into)?
        .ok_or_else(not_found_or_archived)?;
        with_plan_and_stats(self, &mut conn, row).await
    }

    async fn regenerate_purchase_link_token(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkId,
    ) -> StoreResult<PurchaseLinkWithStats> {
        let mut conn = self.get_conn().await?;
        let row =
            PurchaseLinkRow::set_token(&mut conn, tenant_id, id, &generate_purchase_link_token())
                .await
                .map_err(Into::<Report<StoreError>>::into)?
                .ok_or_else(not_found_or_archived)?;
        with_plan_and_stats(self, &mut conn, row).await
    }

    async fn archive_purchase_link(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkId,
    ) -> StoreResult<PurchaseLinkWithStats> {
        let mut conn = self.get_conn().await?;
        let row = PurchaseLinkRow::archive(&mut conn, tenant_id, id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
        with_plan_and_stats(self, &mut conn, row).await
    }

    async fn find_live_purchase_link(&self, token: &str) -> StoreResult<Option<LivePurchaseLink>> {
        if token.len() != PURCHASE_LINK_TOKEN_LENGTH
            || !token.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return Ok(None);
        }

        let mut conn = self.get_conn().await?;
        let Some(row) = PurchaseLinkRow::find_unarchived_by_token(&mut conn, token)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
        else {
            return Ok(None);
        };
        drop(conn);

        let plan = match self
            .get_plan(row.plan_id, row.tenant_id, PlanVersionFilter::Active)
            .await
        {
            Ok(plan) => plan,
            Err(e) => {
                log::debug!("Purchase link {} has no buyable plan: {e:?}", row.id);
                return Ok(None);
            }
        };
        let Some(version) = plan.version.clone() else {
            return Ok(None);
        };
        if ensure_purchasable(&plan.plan, Some(&version)).is_err() {
            return Ok(None);
        }

        Ok(Some(LivePurchaseLink {
            link: row.into(),
            plan: plan.plan,
            version,
        }))
    }

    async fn find_hosted_checkout(
        &self,
        token: &str,
        choice: &CheckoutChoice,
    ) -> StoreResult<Option<HostedCheckout>> {
        if token.len() != PURCHASE_LINK_TOKEN_LENGTH
            || !token.chars().all(|c| c.is_ascii_alphanumeric())
        {
            return Ok(None);
        }
        let currency = choice.currency.trim().to_ascii_uppercase();
        if Currencies::resolve_currency_precision(&currency).is_none() {
            return Ok(None);
        }

        let mut conn = self.get_conn().await?;
        let Some(journey) = ProductFamilyJourneyRow::find_by_checkout_token(&mut conn, token)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
        else {
            return Ok(None);
        };
        let tenant_id = journey.tenant_id;
        let journey: ProductFamilyJourney = journey.into();
        if journey.get_started != GetStarted::Checkout {
            return Ok(None);
        }
        let on_ladder = PlanRow::list_ladder(&mut conn, tenant_id, journey.product_family_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .iter()
            .any(|plan| plan.id == choice.plan_id);
        if !on_ladder {
            return Ok(None);
        }
        drop(conn);

        let plan = match self
            .get_plan(choice.plan_id, tenant_id, PlanVersionFilter::Active)
            .await
        {
            Ok(plan) => plan,
            Err(e) => {
                log::debug!(
                    "Hosted checkout of plan {} not buyable: {e:?}",
                    choice.plan_id
                );
                return Ok(None);
            }
        };
        let Some(version) = plan.version.clone() else {
            return Ok(None);
        };
        if plan.plan.pricing_sales_led || ensure_purchasable(&plan.plan, Some(&version)).is_err() {
            return Ok(None);
        }

        let mut conn = self.get_conn().await?;
        let components = self
            .list_price_components_with_conn(&mut conn, version.id, tenant_id)
            .await?;
        // A plan billing nothing sells every option in any currency (ADR-0028).
        let sold: Vec<&meteroid_domain::plan_options::PlanOption> =
            if meteroid_domain::price_components::bills_nothing(
                &components,
                version.minimum.is_some(),
            ) {
                version.options.iter().collect()
            } else {
                sold_options(&version.options, &components, &currency)
            };
        // Named, a hidden option is sold as anywhere; else the one its card shows.
        let option = match choice
            .option
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
        {
            Some(alias) => {
                let asked = PlanOptionRef::Alias(alias.to_owned());
                sold.into_iter().find(|option| asked.matches(option))
            }
            None => sold.into_iter().find(|option| !option.hidden),
        };
        let Some(option) = option else {
            return Ok(None);
        };
        let option = option.alias.clone();

        Ok(Some(HostedCheckout {
            product_family_id: journey.product_family_id,
            plan: plan.plan,
            version,
            option,
            currency,
            settings: journey.checkout,
        }))
    }

    async fn find_purchase_attempt(
        &self,
        tenant_id: TenantId,
        source: PurchaseSource,
        attempt_id: &str,
    ) -> StoreResult<Option<PurchaseLinkSession>> {
        let source = match source {
            PurchaseSource::Link(id) => PurchaseSessionSource::Link(id),
            PurchaseSource::ProductLine(id) => PurchaseSessionSource::ProductFamily(id),
        };
        let mut conn = self.get_conn().await?;
        PurchaseLinkSessionRow::find_by_attempt(&mut conn, tenant_id, source, attempt_id)
            .await
            .map(|row| row.map(Into::into))
            .map_err(Into::<Report<StoreError>>::into)
    }

    async fn spend_pow_challenge(
        &self,
        challenge: &str,
        expires_at: NaiveDateTime,
    ) -> StoreResult<bool> {
        let mut conn = self.get_conn().await?;
        let spent = PurchasePowSpentRowNew {
            challenge: challenge.to_string(),
            expires_at,
        }
        .insert(&mut conn)
        .await
        .map_err(Into::<Report<StoreError>>::into);
        conflict_or(spent).map(|r| r.is_ok())
    }

    async fn purge_spent_pow_challenges(&self) -> StoreResult<usize> {
        let mut conn = self.get_conn().await?;
        PurchasePowSpentRowNew::delete_expired(&mut conn)
            .await
            .map_err(Into::<Report<StoreError>>::into)
    }

    async fn count_purchase_declines(
        &self,
        tenant_id: TenantId,
        customer_id: CustomerId,
    ) -> StoreResult<i64> {
        let mut conn = self.get_conn().await?;
        PurchaseLinkSessionRow::count_declines_for_customer(&mut conn, tenant_id, customer_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)
    }

    async fn hosted_checkout_counts(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<(u32, u32)> {
        let mut conn = self.get_conn().await?;
        let counts =
            PurchaseLinkSessionRow::product_family_counts(&mut conn, tenant_id, product_family_id)
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
        Ok((
            u32::try_from(counts.started).unwrap_or(u32::MAX),
            u32::try_from(counts.completed).unwrap_or(u32::MAX),
        ))
    }

    async fn insert_purchase_link_session(
        &self,
        session: PurchaseLinkSessionNew,
    ) -> StoreResult<Result<PurchaseLinkSession, PurchaseRecordConflict>> {
        let mut conn = self.get_conn().await?;
        let inserted = PurchaseLinkSessionRowNew {
            id: PurchaseLinkSessionId::new(),
            tenant_id: session.tenant_id,
            purchase_link_id: session.source.link_id(),
            product_family_id: session.source.product_family_id(),
            customer_id: session.customer_id,
            checkout_session_id: Some(session.checkout_session_id),
            attempt_id: session.attempt_id,
            license_instance_id: session.license_instance_id.map(InstanceId::into_string),
            license_instance_public_key: session.license_instance_public_key,
        }
        .insert(&mut conn)
        .await
        .map_err(Into::<Report<StoreError>>::into);
        conflict_or(inserted.map(Into::into))
    }

    async fn restart_purchase_attempt(
        &self,
        tenant_id: TenantId,
        id: PurchaseLinkSessionId,
        previous_checkout: Option<CheckoutSessionId>,
        reuses_customer: bool,
        restart: PurchaseAttemptRestart,
    ) -> StoreResult<Result<(), PurchaseRecordConflict>> {
        let mut conn = self.get_conn().await?;
        let updated = PurchaseLinkSessionRow::restart(
            &mut conn,
            tenant_id,
            id,
            previous_checkout,
            reuses_customer,
            PurchaseLinkSessionRestart {
                customer_id: restart.customer_id,
                checkout_session_id: restart.checkout_session_id,
                license_instance_id: restart.license_instance_id.map(InstanceId::into_string),
                license_instance_public_key: restart.license_instance_public_key,
            },
        )
        .await
        .map_err(Into::<Report<StoreError>>::into);
        match conflict_or(updated)? {
            Ok(1) => Ok(Ok(())),
            _ => Ok(Err(PurchaseRecordConflict)),
        }
    }

    async fn check_coupon_code(
        &self,
        tenant_id: TenantId,
        code: &str,
        plan_id: PlanId,
        currency: &str,
        facts: &CustomerFacts,
    ) -> StoreResult<Result<Coupon, PurchaseCodeRefusal>> {
        let mut conn = self.get_conn().await?;
        let Some(version) = PlanRow::list_by_ids(&mut conn, &[plan_id], tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .next()
            .and_then(|plan| plan.active_version_id)
        else {
            return Ok(Err(PurchaseCodeRefusal {
                refusal: OfferRefusal::Unavailable,
                message: "The plan has no published version".to_string(),
            }));
        };
        let ctx = codes::CodeContext {
            tenant_id,
            customer: None,
            plan: Some((plan_id, version)),
            add_on_ids: &[],
            currency: Some(currency),
            at: common_clock::now(),
            use_: codes::CodeUse::Buyer { facts },
        };
        Ok(
            codes::check_explained_tx(&mut conn, &ctx, &[codes::CodeAsk::Code(code)], false)
                .await?
                .pop()
                .ok_or_else(|| invalid("no code was checked".to_owned()))?
                .map(|checked| checked.coupon)
                .map_err(|refused| PurchaseCodeRefusal {
                    refusal: refused.refusal,
                    message: refused.message,
                }),
        )
    }

    async fn purchase_offer(
        &self,
        tenant_id: TenantId,
        offer_id: Option<OfferId>,
        currency: &str,
    ) -> StoreResult<Result<Option<Offer>, String>> {
        let Some(id) = offer_id else {
            return Ok(Ok(None));
        };
        let mut conn = self.get_conn().await?;
        let offer = catalog::find_tx(&mut conn, tenant_id, id).await?;
        if offer.archived_at.is_some() {
            return Ok(Ok(None));
        }
        let currencies = [currency.to_owned()];
        Ok(match ungivable_currency(&offer, &currencies) {
            Some(currency) => Err(format!(
                "the offer {} cannot be given in {currency}",
                offer.name
            )),
            None => Ok(Some(offer)),
        })
    }

    async fn checkout_accepts_coupon_codes(
        &self,
        tenant_id: TenantId,
        checkout_session_id: CheckoutSessionId,
    ) -> StoreResult<bool> {
        let mut conn = self.get_conn().await?;
        checkout_accepts_coupon_codes_tx(&mut conn, tenant_id, checkout_session_id).await
    }

    async fn cleanup_abandoned_purchases(
        &self,
        older_than: NaiveDateTime,
        batch_size: i64,
    ) -> StoreResult<usize> {
        let candidates = {
            let mut conn = self.get_conn().await?;
            PurchaseLinkSessionRow::list_abandoned(&mut conn, older_than, batch_size)
                .await
                .map_err(Into::<Report<StoreError>>::into)?
        };

        let mut cleaned = 0;
        for candidate in candidates {
            let result = self
                .transaction(|conn| {
                    let candidate = candidate.clone();
                    async move {
                        let lock =
                            CustomerRow::lock(conn, candidate.tenant_id, candidate.customer_id)
                                .await
                                .map_err(Into::<Report<StoreError>>::into)?;
                        let Some(candidate) = PurchaseLinkSessionRow::lock_abandoned(
                            conn, &lock, &candidate, older_than,
                        )
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?
                        else {
                            return Ok(false);
                        };
                        if let Some(checkout_session_id) = candidate.checkout_session_id {
                            CheckoutSessionRow::mark_cancelled(
                                conn,
                                candidate.tenant_id,
                                checkout_session_id,
                            )
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                        }
                        CustomerRow::archive(conn, candidate.customer_id, candidate.tenant_id)
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                        PurchaseLinkSessionRow::mark_cleaned_up(conn, &[candidate.id])
                            .await
                            .map_err(Into::<Report<StoreError>>::into)?;
                        Ok(true)
                    }
                    .scope_boxed()
                })
                .await;

            match result {
                Ok(true) => cleaned += 1,
                Ok(false) => {}
                Err(e) => log::warn!(
                    "Could not clean up abandoned purchase {}: {e:?}",
                    candidate.id
                ),
            }
        }

        Ok(cleaned)
    }

    async fn list_listed_purchase_links(
        &self,
        tenant_id: TenantId,
    ) -> StoreResult<Vec<ListedPurchaseLink>> {
        let mut conn = self.get_conn().await?;
        let rows = PurchaseLinkRow::list_listed(&mut conn, tenant_id)
            .await
            .map_err(Into::<Report<StoreError>>::into)?;

        Ok(rows
            .into_iter()
            .map(|row| ListedPurchaseLink {
                id: row.id,
                name: row.name,
                plan_name: row.plan_name,
                plan_description: row.plan_description,
                token: row.token,
            })
            .collect())
    }

    async fn find_purchase_binding_by_subscription(
        &self,
        tenant_id: TenantId,
        subscription_id: SubscriptionId,
    ) -> StoreResult<Option<PurchaseBinding>> {
        let mut conn = self.get_conn().await?;
        PurchaseLinkSessionRow::find_binding_by_subscription(&mut conn, tenant_id, subscription_id)
            .await
            .map(|row| row.map(binding_from_row))
            .map_err(Into::<Report<StoreError>>::into)
    }

    async fn find_purchase_binding_by_instance(
        &self,
        tenant_id: TenantId,
        instance_id: &InstanceId,
    ) -> StoreResult<Vec<PurchaseBinding>> {
        let mut conn = self.get_conn().await?;
        PurchaseLinkSessionRow::find_binding_by_instance(&mut conn, tenant_id, instance_id.as_str())
            .await
            .map(|rows| rows.into_iter().map(binding_from_row).collect())
            .map_err(Into::<Report<StoreError>>::into)
    }
}

/// The coupon code a link applies, as its coupon spells it: one a purchase can redeem now, on
/// this plan, in every currency the link checks out in (`sold_in`, as `Store::link_currencies`
/// reads them), checked as R-181 checks a link's own code. Blank: none.
async fn link_coupon_code(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan_id: PlanId,
    version: Option<&PlanVersion>,
    sold_in: &[String],
    code: Option<String>,
) -> StoreResult<Option<String>> {
    let Some(code) = code.map(|c| c.trim().to_owned()).filter(|c| !c.is_empty()) else {
        return Ok(None);
    };
    let version = version.ok_or_else(|| invalid("The plan has no published version".to_owned()))?;
    let fallback = [version.currency.clone()];
    let sold_in = if sold_in.is_empty() {
        &fallback[..]
    } else {
        sold_in
    };
    let ctx = codes::CodeContext {
        tenant_id,
        customer: None,
        plan: Some((plan_id, version.id)),
        add_on_ids: &[],
        currency: None,
        at: common_clock::now(),
        use_: codes::CodeUse::PurchaseLink {
            currencies: sold_in,
        },
    };
    let checked = codes::check_or_refuse_tx(conn, &ctx, &[codes::CodeAsk::Code(&code)], false)
        .await?
        .pop()
        .ok_or_else(|| invalid(format!("unknown coupon codes: {code}")))?;
    Ok(Some(checked.coupon.code))
}

/// The catalog offer a link gives: a live one, givable in every currency the link checks out in
/// (`sold_in`, as `Store::link_currencies` reads them). An archived one is refused, as cancel
/// offers refuse it.
async fn link_offer(
    conn: &mut PgConn,
    tenant_id: TenantId,
    version: Option<&PlanVersion>,
    sold_in: &[String],
    offer_id: Option<OfferId>,
) -> StoreResult<Option<Offer>> {
    let Some(id) = offer_id else {
        return Ok(None);
    };
    let version = version.ok_or_else(|| invalid("The plan has no published version".to_owned()))?;
    let offer = match catalog::find_tx(conn, tenant_id, id).await {
        Ok(offer) if offer.standalone => offer,
        Ok(_) => return Err(invalid(format!("Unknown offer {id}"))),
        Err(e) if matches!(e.current_context(), StoreError::ValueNotFound(_)) => {
            return Err(invalid(format!("Unknown offer {id}")));
        }
        Err(e) => return Err(e),
    };
    if offer.archived_at.is_some() {
        return Err(invalid(format!(
            "The offer {} is archived. Choose an active one.",
            offer.name
        )));
    }
    let fallback = [version.currency.clone()];
    let sold_in = if sold_in.is_empty() {
        &fallback[..]
    } else {
        sold_in
    };
    if let Some(currency) = ungivable_currency(&offer, sold_in) {
        return Err(invalid(format!(
            "The offer {} can't be given in {currency}, a currency the link sells in",
            offer.name
        )));
    }
    Ok(Some(offer))
}

/// The first of `currencies` one of the offer's grants cannot be given in.
fn ungivable_currency<'a>(offer: &Offer, currencies: &'a [String]) -> Option<&'a str> {
    currencies
        .iter()
        .find(|currency| {
            offer
                .grants
                .iter()
                .any(|grant| not_givable_in(grant, currency).is_some())
        })
        .map(String::as_str)
}

pub(crate) async fn checkout_accepts_coupon_codes_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    checkout_session_id: CheckoutSessionId,
) -> StoreResult<bool> {
    PurchaseLinkRow::coupon_codes_allowed_for_checkout(conn, tenant_id, checkout_session_id)
        .await
        .map(|allowed| allowed.unwrap_or(true))
        .map_err(Into::<Report<StoreError>>::into)
}

/// Only Active, non-Custom plans with a published version can be bought from a link.
pub fn ensure_purchasable(plan: &Plan, version: Option<&PlanVersion>) -> Result<(), StoreError> {
    if plan.status != PlanStatusEnum::Active {
        return Err(StoreError::InvalidArgument(
            "Only active plans can be sold through a purchase link".to_string(),
        ));
    }
    if plan.plan_type == PlanTypeEnum::Custom {
        return Err(StoreError::InvalidArgument(
            "Custom plans can't be sold through a purchase link".to_string(),
        ));
    }
    match version {
        Some(v) if !v.is_draft_version && plan.active_version_id == Some(v.id) => Ok(()),
        _ => Err(StoreError::InvalidArgument(
            "The plan has no published version".to_string(),
        )),
    }
}

fn invalid(message: String) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message))
}

impl Store {
    /// The option a link sells, by alias: one of `version`'s sold in some currency (the buyer's
    /// decides at checkout). None: the plan's default.
    async fn sold_option(
        &self,
        conn: &mut PgConn,
        version: &PlanVersion,
        asked: Option<String>,
    ) -> StoreResult<Option<String>> {
        let Some(asked) = asked else {
            return Ok(None);
        };
        let option = resolve_option(&version.options, Some(&PlanOptionRef::Alias(asked)))?;
        let components = self
            .list_price_components_with_conn(conn, version.id, version.tenant_id)
            .await?;
        // A plan billing nothing sells each option, in any currency (ADR-0028).
        if !meteroid_domain::price_components::bills_nothing(&components, version.minimum.is_some())
            && components.iter().any(|c| !c.prices.is_empty())
            && !priced_options(&version.options, &components)
                .iter()
                .any(|(_, id)| *id == option.id)
        {
            return Err(invalid(format!("The plan does not sell {}", option.name)));
        }
        Ok(Some(option.alias.clone()))
    }

    /// The currencies a link selling the option `alias` (None: the plan's default) checks out in:
    /// each the option is sold in, as a checkout sells in the buyer's when it can; the plan's when
    /// it is sold in none (a plan pricing nothing per currency).
    async fn link_currencies(
        &self,
        conn: &mut PgConn,
        version: &PlanVersion,
        alias: Option<&str>,
    ) -> StoreResult<Vec<String>> {
        let asked = alias.map(|alias| PlanOptionRef::Alias(alias.to_owned()));
        let Ok(option) = resolve_option(&version.options, asked.as_ref()) else {
            return Ok(vec![version.currency.clone()]);
        };
        let components = self
            .list_price_components_with_conn(conn, version.id, version.tenant_id)
            .await?;
        let sold: Vec<String> = currencies(&components)
            .into_iter()
            .filter(|currency| OptionPricing::new(option.id, currency).sells(&components))
            .collect();
        Ok(if sold.is_empty() {
            vec![version.currency.clone()]
        } else {
            sold
        })
    }
}

/// Listed links are offered to licensed software, so they must sell a license.
fn ensure_listable(listed: bool, issues_license: bool) -> Result<(), StoreError> {
    if listed && !issues_license {
        return Err(StoreError::InvalidArgument(
            "Only links to plans that issue a license can be listed".to_string(),
        ));
    }
    Ok(())
}

/// Redirect targets are reflected to the buyer's browser: absolute http(s) URLs only.
pub fn validate_redirect_url(field: &str, value: Option<&str>) -> Result<(), StoreError> {
    let Some(value) = value else {
        return Ok(());
    };
    let is_http = url::Url::parse(value)
        .map(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
        .unwrap_or(false);
    if is_http {
        Ok(())
    } else {
        Err(StoreError::InvalidArgument(format!(
            "{field} must be an absolute http(s) URL"
        )))
    }
}

fn validate_name(name: &str) -> Result<String, StoreError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_LENGTH {
        return Err(StoreError::InvalidArgument(format!(
            "name must be between 1 and {MAX_NAME_LENGTH} characters"
        )));
    }
    Ok(name.to_string())
}

fn not_found_or_archived() -> Report<StoreError> {
    Report::new(StoreError::ValueNotFound(
        "Purchase link not found or archived".to_string(),
    ))
}

fn binding_from_row(row: PurchaseBindingRow) -> PurchaseBinding {
    PurchaseBinding {
        subscription_id: row.subscription_id,
        instance_id: InstanceId::stored(row.instance_id),
        instance_public_key: row.instance_public_key,
    }
}

/// Unique violations (a replayed proof of work, a concurrent attempt) are expected outcomes.
fn conflict_or<T>(result: StoreResult<T>) -> StoreResult<Result<T, PurchaseRecordConflict>> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(e) if matches!(e.current_context(), StoreError::DuplicateValue { .. }) => {
            Ok(Err(PurchaseRecordConflict))
        }
        Err(e) => Err(e),
    }
}

async fn with_plan_and_stats(
    store: &Store,
    conn: &mut PgConn,
    row: PurchaseLinkRow,
) -> StoreResult<PurchaseLinkWithStats> {
    let plan = store.get_plan_overview(row.plan_id, row.tenant_id).await?;
    let tenant_id = row.tenant_id;
    with_stats(conn, tenant_id, vec![(row, plan.name)])
        .await?
        .pop()
        .ok_or_else(not_found_or_archived)
}

async fn with_stats(
    conn: &mut PgConn,
    tenant_id: TenantId,
    rows: Vec<(PurchaseLinkRow, String)>,
) -> StoreResult<Vec<PurchaseLinkWithStats>> {
    let ids: Vec<PurchaseLinkId> = rows.iter().map(|(row, _)| row.id).collect();
    let stats: HashMap<PurchaseLinkId, (i64, i64)> =
        PurchaseLinkSessionRow::stats(conn, tenant_id, &ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|s| (s.purchase_link_id, (s.started, s.completed)))
            .collect();

    let applied = applied_at_purchase(conn, tenant_id, &rows).await?;

    Ok(rows
        .into_iter()
        .map(|(row, plan_name)| {
            let (started, completed) = stats.get(&row.id).copied().unwrap_or((0, 0));
            let offer = row.offer_id.and_then(|id| applied.offers.get(&id));
            let applied_archived = match (offer, row.promotion_code.as_deref()) {
                (Some((_, archived)), _) => *archived,
                (None, Some(code)) => !applied.live_codes.contains(code),
                (None, None) => false,
            };
            PurchaseLinkWithStats {
                offer_name: offer.map(|(name, _)| name.clone()),
                applied_archived,
                link: PurchaseLink::from(row),
                plan_name,
                started_count: u32::try_from(started).unwrap_or(u32::MAX),
                completed_count: u32::try_from(completed).unwrap_or(u32::MAX),
            }
        })
        .collect())
}

/// The offers links apply, by id (name, archived), and the coupon codes they apply that a live
/// coupon still has, its offer not archived.
struct AppliedAtPurchase {
    offers: HashMap<OfferId, (String, bool)>,
    live_codes: HashSet<String>,
}

async fn applied_at_purchase(
    conn: &mut PgConn,
    tenant_id: TenantId,
    rows: &[(PurchaseLinkRow, String)],
) -> StoreResult<AppliedAtPurchase> {
    let codes: Vec<String> = rows
        .iter()
        .filter_map(|(row, _)| row.promotion_code.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let coupons = if codes.is_empty() {
        Vec::new()
    } else {
        CouponRow::candidates_by_codes(conn, tenant_id, &codes)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
    };
    let found: Vec<(&String, &CouponRow)> = codes
        .iter()
        .filter_map(|code| match CodeMatch::of(code, &coupons) {
            CodeMatch::Found(row) => Some((code, row)),
            CodeMatch::Unknown | CodeMatch::Ambiguous => None,
        })
        .collect();

    let offer_ids: Vec<OfferId> = rows
        .iter()
        .filter_map(|(row, _)| row.offer_id)
        .chain(found.iter().filter_map(|(_, coupon)| coupon.offer_id))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let offers: HashMap<OfferId, (String, bool)> = if offer_ids.is_empty() {
        HashMap::new()
    } else {
        TrialOfferRow::list_by_ids(conn, &tenant_id, &offer_ids)
            .await
            .map_err(Into::<Report<StoreError>>::into)?
            .into_iter()
            .map(|offer| (offer.id, (offer.name, offer.archived_at.is_some())))
            .collect()
    };
    let live_codes = found
        .into_iter()
        .filter(|(_, coupon)| {
            coupon
                .offer_id
                .and_then(|id| offers.get(&id))
                .is_none_or(|(_, archived)| !archived)
        })
        .map(|(code, _)| code.clone())
        .collect();
    Ok(AppliedAtPurchase { offers, live_codes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_urls_must_be_absolute_http() {
        assert!(validate_redirect_url("u", Some("https://example.com/ok")).is_ok());
        assert!(validate_redirect_url("u", None).is_ok());
        assert!(validate_redirect_url("u", Some("javascript:alert(1)")).is_err());
        assert!(validate_redirect_url("u", Some("/relative")).is_err());
    }

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(validate_name("  Pro  ").unwrap(), "Pro");
        assert!(validate_name("   ").is_err());
        assert!(validate_name(&"x".repeat(MAX_NAME_LENGTH + 1)).is_err());
    }
}
