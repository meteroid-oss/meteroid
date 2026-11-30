use crate::services::ServicesEdge;
use crate::services::offers::catalog;
use crate::services::offers::codes::CheckedCode;
use chrono::{DateTime, Utc};
use common_domain::ids::{AddOnId, CouponId, FeatureId, PlanVersionId, QuoteId, TenantId};
use diesel_models::PgConn;
use diesel_models::coupons::CouponRow;
use diesel_models::quote_coupons::QuoteCouponRow;
use diesel_models::quote_offers::QuoteOfferRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::coupons::{Coupon, CouponShape};
use meteroid_domain::entitlements::EntitlementSpec;
use meteroid_domain::entity_activity::Actor;
use meteroid_domain::enums::QuoteStatusEnum;
use meteroid_domain::errors::StoreError;
use meteroid_domain::offers::{Offer, OfferGrant, OfferRequest};
use meteroid_domain::quote_document::{GrantNames, QuoteDocumentOffer};
use meteroid_domain::quotes::{
    DetailedQuote, FrozenOffer, FrozenQuoteOffer, QuoteCoupon, QuoteOfferAsk, QuoteOfferView,
};
use meteroid_domain::subscription_add_ons::SubscriptionAddOnNewInternal;
use meteroid_domain::subscription_components::SubscriptionComponentNewInternal;
use meteroid_domain::{CreateSubscriptionFromQuote, CreatedSubscription, SubscriptionNew};
use scoped_futures::ScopedFutureExt;
use std::collections::HashMap;

/// Struct containing the result of a quote to subscription conversion
#[derive(Debug)]
pub struct QuoteConversionResult {
    pub subscription: CreatedSubscription,
}

impl ServicesEdge {
    pub async fn convert_quote_to_subscription(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<QuoteConversionResult> {
        use crate::repositories::QuotesInterface;

        // Fetch the detailed quote
        let detailed_quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await?;

        // Validate the quote is accepted
        if detailed_quote.quote.status != QuoteStatusEnum::Accepted {
            return Err(Report::new(StoreError::InvalidArgument(format!(
                "Quote must be in Accepted status to convert to subscription. Current status: {:?}",
                detailed_quote.quote.status
            ))));
        }

        // Check if quote is already converted
        if detailed_quote.quote.converted_to_subscription_id.is_some() {
            return Err(Report::new(StoreError::InvalidArgument(
                "Quote has already been converted to a subscription".to_string(),
            )));
        }

        let converted = async {
            let mut create_subscription = build_subscription_from_quote(&detailed_quote)?;
            create_subscription.subscription.custom_properties = self
                .carried_custom_properties(tenant_id, &detailed_quote.quote.custom_properties)
                .await?;
            // Its lines are priced already: the plan's components are not processed again.
            self.insert_subscription_from_quote(actor.clone(), create_subscription, tenant_id)
                .await
        }
        .await;
        let mut conn = self.store.get_conn().await?;
        match converted {
            Ok(created) => {
                diesel_models::quote_lifecycle::QuoteConversionFailureRow::clear(
                    &mut conn, tenant_id, quote_id,
                )
                .await
                .map_err(Into::<Report<StoreError>>::into)?;
                Ok(QuoteConversionResult {
                    subscription: created,
                })
            }
            Err(error) => {
                let reason = format!("{}", error.current_context());
                if let Err(recording) = self
                    .record_conversion_failure(
                        &actor,
                        tenant_id,
                        quote_id,
                        detailed_quote.quote.customer_id,
                        reason,
                    )
                    .await
                {
                    log::error!(
                        "quote {quote_id:?}'s failed conversion not recorded: {recording:?}"
                    );
                }
                Err(error)
            }
        }
    }

    /// Kept with the quote until it converts; its first failure is announced.
    async fn record_conversion_failure(
        &self,
        actor: &Actor,
        tenant_id: TenantId,
        quote_id: QuoteId,
        customer_id: common_domain::ids::CustomerId,
        reason: String,
    ) -> StoreResult<()> {
        use diesel_models::quote_lifecycle::QuoteConversionFailureRow;
        self.store
            .transaction(|conn| {
                async move {
                    let first = QuoteConversionFailureRow::list_for(conn, tenant_id, &[quote_id])
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?
                        .is_empty();
                    QuoteConversionFailureRow {
                        quote_id,
                        tenant_id,
                        error: reason.clone(),
                        failed_at: common_clock::now().naive_utc(),
                    }
                    .record(conn)
                    .await
                    .map_err(Into::<Report<StoreError>>::into)?;
                    if first {
                        self.store
                            .internal
                            .record_outbox_batch_tx(
                                conn,
                                tenant_id,
                                actor,
                                vec![meteroid_domain::outbox_event::OutboxEvent::quote_conversion_failed(
                                    meteroid_domain::outbox_event::QuoteStatusEvent::new(
                                        quote_id,
                                        tenant_id,
                                        customer_id,
                                        Some(reason),
                                    ),
                                )],
                            )
                            .await?;
                    }
                    Ok(())
                }
                .scope_boxed()
            })
            .await
    }

    /// The quote's custom properties a subscription property shares the key of, when they make
    /// a valid set of the subscription's; else none, as a subscription created by the system.
    async fn carried_custom_properties(
        &self,
        tenant_id: TenantId,
        quote_properties: &serde_json::Value,
    ) -> StoreResult<serde_json::Value> {
        use meteroid_domain::custom_property_definitions::{
            CustomPropertyMode, validate_and_normalize,
        };
        let Some(values) = quote_properties
            .as_object()
            .filter(|values| !values.is_empty())
        else {
            return Ok(serde_json::Value::Null);
        };
        let mut conn = self.store.get_conn().await?;
        let definitions = self
            .store
            .internal
            .custom_property_definitions
            .load_active(
                &mut conn,
                tenant_id,
                meteroid_domain::enums::CustomPropertyEntityType::Subscription,
            )
            .await?;
        let shared: serde_json::Map<_, _> = values
            .iter()
            .filter(|(key, _)| definitions.iter().any(|d| &d.key == *key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        if shared.is_empty() {
            return Ok(serde_json::Value::Null);
        }
        let shared = serde_json::Value::Object(shared);
        Ok(
            match validate_and_normalize(
                definitions.as_slice(),
                &shared,
                &serde_json::json!({}),
                CustomPropertyMode::Replace,
            ) {
                Ok(_) => shared,
                Err(error) => {
                    log::warn!("a quote's custom properties are not a subscription's: {error:?}");
                    serde_json::Value::Null
                }
            },
        )
    }
}

pub(super) fn build_subscription_from_quote(
    detailed_quote: &DetailedQuote,
) -> StoreResult<CreateSubscriptionFromQuote> {
    let quote = &detailed_quote.quote;
    let now = common_clock::now().naive_utc().date();

    // Without a start date it starts the day it was accepted, whenever it is converted.
    let start_date = quote
        .billing_start_date
        .or(quote.accepted_at.map(|at| at.date()))
        .unwrap_or(now);

    let subscription_new = SubscriptionNew {
        customer_id: quote.customer_id,
        plan_version_id: quote.plan_version_id,
        net_terms: Some(quote.net_terms as u32),
        invoice_memo: quote.invoice_memo.clone(),
        invoice_threshold: quote.invoice_threshold,
        start_date,
        end_date: quote.billing_end_date,
        billing_start_date: Some(start_date),
        activation_condition: quote.activation_condition.clone(),
        // The offer it froze at publish, none when it states none (R-187); its trial is its own,
        // as signed (R-155).
        offer: detailed_quote
            .offer
            .as_ref()
            .map_or(OfferRequest::None, QuoteOfferView::request),
        trial: quote.trial_request(),
        billing_day_anchor: quote.billing_day_anchor.map(|d| d as u16),
        // Pass through the quote's payment methods config to the subscription
        payment_methods_config: quote.payment_methods_config.clone(),
        auto_advance_invoices: quote.auto_advance_invoices,
        charge_automatically: quote.charge_automatically,
        purchase_order: quote.purchase_order.clone(),
        backdate_invoices: false,
        skip_checkout_session: false,
        skip_past_invoices: false,
        resource_id: quote.resource_id,
        custom_properties: serde_json::Value::Null,
        external_id: None,
    };

    let components: Vec<SubscriptionComponentNewInternal> = detailed_quote
        .components
        .iter()
        .map(|c| SubscriptionComponentNewInternal {
            price_component_id: c.price_component_id,
            product_id: c.product_id,
            name: c.name.clone(),
            period: c.period,
            fee: c.fee.clone(),
            is_override: c.is_override,
            price_id: c.price_id,
            effective_from: start_date,
        })
        .collect();

    let add_ons: Vec<SubscriptionAddOnNewInternal> = detailed_quote
        .add_ons
        .iter()
        .map(|a| SubscriptionAddOnNewInternal {
            add_on_id: a.add_on_id,
            name: a.name.clone(),
            period: a.period,
            fee: a.fee.clone(),
            product_id: a.product_id,
            price_id: a.price_id,
            quantity: a.quantity,
            effective_from: start_date,
        })
        .collect();

    let coupon_ids = detailed_quote.coupons.iter().map(|c| c.coupon_id).collect();

    let entitlements: Vec<EntitlementSpec> = detailed_quote
        .entitlements
        .iter()
        .map(EntitlementSpec::from)
        .collect();

    Ok(CreateSubscriptionFromQuote {
        subscription: subscription_new,
        option: quote
            .plan_option
            .clone()
            .map(meteroid_domain::plan_options::PlanOptionRef::Alias),
        components,
        add_ons,
        coupon_ids,
        quote_id: quote.id,
        entitlements,
        minimum_override: detailed_quote
            .minimum
            .as_ref()
            .map(|minimum| (minimum.amount_subunit, minimum.create_scope())),
    })
}

fn db<T>(result: diesel_models::DbResult<T>) -> StoreResult<T> {
    result.map_err(Into::into)
}

fn invalid(message: impl Into<String>) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.into()))
}

/// A quote may ask a live catalog offer of its tenant; the plan's start offer always.
pub(crate) async fn refuse_unaskable_offer_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ask: Option<QuoteOfferAsk>,
) -> StoreResult<()> {
    let Some(QuoteOfferAsk::Offer(id)) = ask else {
        return Ok(());
    };
    let offer = match catalog::find_tx(conn, tenant_id, id).await {
        Ok(offer) => offer,
        Err(e) if matches!(e.current_context(), StoreError::ValueNotFound(_)) => {
            return Err(invalid(format!("Offer not found: {id}")));
        }
        Err(e) => return Err(e),
    };
    refuse_unpublishable(&offer)
}

fn refuse_unpublishable(offer: &Offer) -> StoreResult<()> {
    if !offer.standalone {
        return Err(invalid(format!(
            "The offer {} is not in the catalog: a quote states a catalog offer or its plan's",
            offer.name
        )));
    }
    if offer.archived_at.is_some() {
        return Err(invalid(format!(
            "The offer {} is archived: choose another one",
            offer.name
        )));
    }
    Ok(())
}

/// The quote's ask written unfrozen, or removed when it states none.
pub(crate) async fn write_quote_offer_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    ask: Option<QuoteOfferAsk>,
) -> StoreResult<()> {
    match ask {
        Some(ask) => db(ask.row(tenant_id, quote_id).upsert(conn).await),
        None => db(QuoteOfferRow::delete(conn, tenant_id, quote_id).await),
    }
}

/// Freezes the offers the quote gives as they are now, its own and its coupons': each offer and
/// the grants it gives in the quote's currency, which its conversion gives whatever the offer
/// becomes (R-187). A quote stating none and without a coupon giving one is left as is.
pub(crate) async fn freeze_quote_offer_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    at: DateTime<Utc>,
) -> StoreResult<()> {
    let quote = db(diesel_models::quotes::QuoteRow::find_by_id(conn, tenant_id, quote_id).await)?;
    freeze_coupon_offers_tx(conn, tenant_id, quote_id, &quote.currency).await?;
    let Some(row) = db(QuoteOfferRow::find(conn, tenant_id, quote_id).await)? else {
        return Ok(());
    };
    let ask = QuoteOfferAsk::of_row(&row)?;
    let offer = live_offer_tx(conn, tenant_id, ask, quote.plan_version_id).await?;
    if let (QuoteOfferAsk::Offer(_), Some(offer)) = (ask, &offer) {
        refuse_unpublishable(offer)?;
    }
    let document = match &offer {
        Some(offer) => Some(document_offer_tx(conn, tenant_id, offer, &quote.currency).await?),
        None => None,
    };
    let offer_id = document.as_ref().map(|offer| offer.offer_id);
    let snapshot = FrozenQuoteOffer {
        offer: document.map(FrozenOffer::of),
    };
    let snapshot = serde_json::to_value(&snapshot)
        .map_err(|e| StoreError::SerdeError("Failed to serialize a quote's offer".into(), e))?;
    db(QuoteOfferRow::freeze(conn, tenant_id, quote_id, offer_id, snapshot, at).await)
}

/// Each coupon of the quote giving an offer gets that offer frozen; one giving a discount of
/// its own stays as it is. A coupon whose offer is archived is not published.
async fn freeze_coupon_offers_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    currency: &str,
) -> StoreResult<()> {
    let rows = db(QuoteCouponRow::list_by_quote_id(conn, quote_id).await)?;
    let ids: Vec<CouponId> = rows.iter().map(|row| row.coupon_id).collect();
    let coupons = offer_coupons_tx(conn, tenant_id, &ids).await?;
    for row in &rows {
        let Some((coupon, offer)) = coupons.get(&row.coupon_id) else {
            continue;
        };
        if !offer.standalone || offer.archived_at.is_some() {
            return Err(invalid(format!(
                "Coupon {} gives the offer {}, which is archived: remove the coupon or give it \
                 another offer",
                coupon.code, offer.name
            )));
        }
        let frozen = FrozenOffer::of(document_offer_tx(conn, tenant_id, offer, currency).await?);
        let snapshot = serde_json::to_value(&frozen).map_err(|e| {
            StoreError::SerdeError("Failed to serialize a quote coupon's offer".into(), e)
        })?;
        db(QuoteCouponRow::set_offer_snapshot(conn, row.id, Some(snapshot)).await)?;
    }
    Ok(())
}

/// The coupons of `ids` giving an offer, with that offer as it is now, archived or not.
async fn offer_coupons_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: &[CouponId],
) -> StoreResult<HashMap<CouponId, (Coupon, Offer)>> {
    let coupons = coupons_tx(conn, tenant_id, ids).await?;
    given_offers_tx(conn, tenant_id, coupons).await
}

async fn coupons_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ids: &[CouponId],
) -> StoreResult<Vec<Coupon>> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    db(CouponRow::list_by_ids(conn, ids, &tenant_id).await)?
        .into_iter()
        .map(TryInto::try_into)
        .collect()
}

/// An editor's coupons as its document would read them: their details, and a code giving an
/// offer with that offer's grants as they are now.
pub(crate) async fn unsaved_quote_coupons_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    currency: &str,
    mut coupons: Vec<QuoteCoupon>,
) -> StoreResult<(Vec<QuoteCoupon>, Vec<Coupon>)> {
    let ids: Vec<CouponId> = coupons.iter().map(|c| c.coupon_id).collect();
    let details = coupons_tx(conn, tenant_id, &ids).await?;
    let given = given_offers_tx(conn, tenant_id, details.clone()).await?;
    for coupon in &mut coupons {
        if let Some((_, offer)) = given.get(&coupon.coupon_id) {
            coupon.offer = Some(document_offer_tx(conn, tenant_id, offer, currency).await?);
        }
    }
    Ok((coupons, details))
}

async fn given_offers_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    coupons: Vec<Coupon>,
) -> StoreResult<HashMap<CouponId, (Coupon, Offer)>> {
    let mut given = HashMap::new();
    for coupon in coupons {
        if coupon.shape() != CouponShape::Offer {
            continue;
        }
        let Some(offer_id) = coupon.offer_id else {
            continue;
        };
        let offer = catalog::find_tx(conn, tenant_id, offer_id).await?;
        given.insert(coupon.id, (coupon, offer));
    }
    Ok(given)
}

/// The quote's coupons, a code giving an offer with that offer's grants: frozen at publish,
/// else as it is now (a draft, or published by a pod that knew no quote offers).
pub(crate) async fn quote_coupons_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    currency: &str,
    rows: Vec<QuoteCouponRow>,
) -> StoreResult<Vec<QuoteCoupon>> {
    let unfrozen: Vec<CouponId> = rows
        .iter()
        .filter(|row| row.offer_snapshot.is_none())
        .map(|row| row.coupon_id)
        .collect();
    let live = offer_coupons_tx(conn, tenant_id, &unfrozen).await?;
    let mut coupons = Vec::with_capacity(rows.len());
    for row in rows {
        let offer = match &row.offer_snapshot {
            Some(snapshot) => Some(
                serde_json::from_value::<FrozenOffer>(snapshot.clone())
                    .map_err(|e| {
                        StoreError::SerdeError("Failed to read a quote coupon's offer".into(), e)
                    })?
                    .document(),
            ),
            None => match live.get(&row.coupon_id) {
                Some((_, offer)) => {
                    Some(document_offer_tx(conn, tenant_id, offer, currency).await?)
                }
                None => None,
            },
        };
        let mut coupon: QuoteCoupon = row.into();
        coupon.offer = offer;
        coupons.push(coupon);
    }
    Ok(coupons)
}

/// A signed quote's codes giving an offer redeem the offer it froze for them, whatever the
/// offer or the coupon became (R-187); one frozen by no publish redeems its offer as it is.
pub(crate) async fn give_frozen_coupon_offers_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote_id: QuoteId,
    checked: &mut [CheckedCode],
) -> StoreResult<()> {
    let frozen: HashMap<CouponId, FrozenOffer> =
        db(QuoteCouponRow::list_by_quote_id(conn, quote_id).await)?
            .into_iter()
            .filter_map(|row| Some((row.coupon_id, row.offer_snapshot?)))
            .map(|(coupon_id, snapshot)| {
                serde_json::from_value::<FrozenOffer>(snapshot)
                    .map(|offer| (coupon_id, offer))
                    .map_err(|e| {
                        StoreError::SerdeError("Failed to read a quote coupon's offer".into(), e)
                    })
            })
            .collect::<Result<_, _>>()?;
    for one in checked
        .iter_mut()
        .filter(|one| one.coupon.shape() == CouponShape::Offer)
    {
        let Some(signed) = frozen.get(&one.coupon.id) else {
            continue;
        };
        let mut by_id = catalog::grants_by_ids_tx(conn, tenant_id, &signed.grant_ids).await?;
        let mut offer = catalog::find_tx(conn, tenant_id, signed.offer_id).await?;
        offer.grants = signed
            .grant_ids
            .iter()
            .filter_map(|id| by_id.remove(id))
            .collect();
        one.offer = offer;
    }
    Ok(())
}

/// The offer a stored quote states, frozen at publish, else as it is now; `None` when it
/// states none.
pub(crate) async fn quote_offer_view_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    quote: &meteroid_domain::Quote,
) -> StoreResult<Option<QuoteOfferView>> {
    let Some(row) = db(QuoteOfferRow::find(conn, tenant_id, quote.id).await)? else {
        return Ok(None);
    };
    let ask = QuoteOfferAsk::of_row(&row)?;
    let (Some(snapshot), Some(frozen_at)) = (row.offer_snapshot, row.frozen_at) else {
        // A draft, or published by a pod that knew no quote offers: as it is now.
        return live_offer_view_tx(conn, tenant_id, ask, quote.plan_version_id, &quote.currency)
            .await
            .map(Some);
    };
    let frozen: FrozenQuoteOffer = serde_json::from_value(snapshot)
        .map_err(|e| StoreError::SerdeError("Failed to read a quote's offer".into(), e))?;
    let Some(frozen) = frozen.offer else {
        return Ok(Some(QuoteOfferView {
            ask,
            offer_id: None,
            offer_name: None,
            grants: vec![],
            frozen_at: Some(frozen_at),
            document: None,
        }));
    };
    let mut by_id = catalog::grants_by_ids_tx(conn, tenant_id, &frozen.grant_ids).await?;
    let grants: Vec<OfferGrant> = frozen
        .grant_ids
        .iter()
        .filter_map(|id| by_id.remove(id))
        .collect();
    let document = frozen.document();
    Ok(Some(QuoteOfferView {
        ask,
        offer_id: Some(document.offer_id),
        offer_name: Some(document.name.clone()),
        grants,
        frozen_at: Some(frozen_at),
        document: Some(document),
    }))
}

/// The offer `ask` names on a quote of `plan_version_id` in `currency`, as it is now.
pub(crate) async fn live_offer_view_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ask: QuoteOfferAsk,
    plan_version_id: PlanVersionId,
    currency: &str,
) -> StoreResult<QuoteOfferView> {
    let offer = live_offer_tx(conn, tenant_id, ask, plan_version_id).await?;
    let document = match &offer {
        Some(offer) => Some(document_offer_tx(conn, tenant_id, offer, currency).await?),
        None => None,
    };
    Ok(QuoteOfferView {
        ask,
        offer_id: offer.as_ref().map(|offer| offer.id),
        offer_name: offer.as_ref().map(|offer| offer.name.clone()),
        grants: offer.map(|offer| offer.grants).unwrap_or_default(),
        frozen_at: None,
        document,
    })
}

/// The catalog offer named, archived or not, or the plan's live start offer.
async fn live_offer_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    ask: QuoteOfferAsk,
    plan_version_id: PlanVersionId,
) -> StoreResult<Option<Offer>> {
    match ask {
        QuoteOfferAsk::Offer(id) => catalog::find_tx(conn, tenant_id, id).await.map(Some),
        QuoteOfferAsk::Plan => {
            let plan_id = db(
                diesel_models::plan_versions::PlanVersionRow::find_by_id_and_tenant_id(
                    conn,
                    plan_version_id,
                    tenant_id,
                )
                .await,
            )?
            .plan_id;
            Ok(catalog::plan_start_offers_tx(conn, tenant_id, &[plan_id])
                .await?
                .remove(&plan_id)
                .map(|start| start.offer))
        }
    }
}

async fn document_offer_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    offer: &Offer,
    currency: &str,
) -> StoreResult<QuoteDocumentOffer> {
    let names = grant_names_tx(conn, tenant_id, &offer.grants).await?;
    Ok(QuoteDocumentOffer::of(
        offer.id,
        &offer.name,
        &offer.grants,
        currency,
        &names,
    ))
}

async fn grant_names_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    grants: &[OfferGrant],
) -> StoreResult<GrantNames> {
    use meteroid_domain::offers::GrantDefinition;
    let feature_ids: Vec<FeatureId> = grants
        .iter()
        .filter_map(|grant| match &grant.definition {
            GrantDefinition::Entitlement(entitlement) => Some(entitlement.feature_id),
            _ => None,
        })
        .collect();
    let add_on_ids: Vec<AddOnId> = grants
        .iter()
        .filter_map(|grant| match &grant.definition {
            GrantDefinition::AddOn(add_on) => Some(add_on.add_on_id),
            _ => None,
        })
        .collect();
    let mut names = GrantNames::default();
    if !feature_ids.is_empty() {
        names.features = db(diesel_models::entitlements::FeatureRow::find_by_ids(
            conn,
            tenant_id,
            &feature_ids,
        )
        .await)?
        .into_iter()
        .map(|row| (row.feature.id, row.feature.name))
        .collect();
    }
    if !add_on_ids.is_empty() {
        names.add_ons =
            db(diesel_models::add_ons::AddOnRow::list_by_ids(conn, &add_on_ids, &tenant_id).await)?
                .into_iter()
                .map(|row| (row.id, row.name))
                .collect();
    }
    Ok(names)
}
