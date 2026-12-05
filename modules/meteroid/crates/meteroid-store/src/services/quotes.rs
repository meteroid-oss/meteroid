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
use meteroid_domain::outbox_event::{OutboxEvent, QuoteStatusEvent};
use meteroid_domain::quote_document::{GrantNames, QuoteDocumentOffer};
use meteroid_domain::quotes::{
    DetailedQuote, FrozenOffer, FrozenQuoteOffer, QuoteCoupon, QuoteOfferAsk, QuoteOfferView,
};
use meteroid_domain::subscription_add_ons::SubscriptionAddOnNewInternal;
use meteroid_domain::subscription_components::SubscriptionComponentNewInternal;
use meteroid_domain::{CreateSubscriptionFromQuote, CreatedSubscription, SubscriptionNew};
use scoped_futures::ScopedFutureExt;
use std::collections::HashMap;

#[derive(Debug)]
pub struct QuoteConversionResult {
    pub subscription: CreatedSubscription,
    /// Converted before this call: its subscription is returned as it was created.
    pub already_converted: bool,
}

/// What converting an accepted quote did.
#[derive(Debug)]
pub enum QuoteConversion {
    Converted(Box<QuoteConversionResult>),
    /// Cancelled (or never accepted): there is no subscription to create.
    NotAccepted(QuoteStatusEnum),
}

impl ServicesEdge {
    /// Converts an accepted quote; one converted already returns its subscription.
    pub async fn convert_quote_to_subscription(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<QuoteConversionResult> {
        match self.convert_quote(actor, tenant_id, quote_id).await? {
            QuoteConversion::Converted(result) => Ok(*result),
            QuoteConversion::NotAccepted(status) => {
                Err(Report::new(StoreError::InvalidArgument(format!(
                    "Quote must be in Accepted status to convert to subscription. Current status: \
                     {status:?}"
                ))))
            }
        }
    }

    /// [`Self::convert_quote_to_subscription`], telling a quote no longer accepted apart from a
    /// failure: the conversion worker has nothing to do for a quote cancelled meanwhile.
    pub async fn convert_quote(
        &self,
        actor: Actor,
        tenant_id: TenantId,
        quote_id: QuoteId,
    ) -> StoreResult<QuoteConversion> {
        use crate::repositories::QuotesInterface;

        let detailed_quote = self
            .store
            .get_detailed_quote_by_id(tenant_id, quote_id)
            .await?;
        if let Some(settled) = self
            .settled_conversion(tenant_id, &detailed_quote.quote)
            .await?
        {
            return Ok(settled);
        }

        let converted = async {
            let mut create_subscription = build_subscription_from_quote(&detailed_quote)?;
            let carried = self
                .carried_custom_properties(tenant_id, &detailed_quote.quote.custom_properties)
                .await?;
            // A required property it lacks would refuse the create: written after it instead.
            let written_after = if carried.unset_required.is_empty() {
                create_subscription.subscription.custom_properties = carried.properties;
                None
            } else {
                Some(carried.properties).filter(|properties| properties.is_object())
            };
            let mut adjustments = carried.dropped;
            adjustments.extend(carried.unset_required.iter().map(|name| {
                format!("Custom property {name} is required: the quote does not set it")
            }));
            if let Some(adjusted) = self
                .kept_transfer_account(
                    tenant_id,
                    &mut create_subscription.subscription.payment_methods_config,
                    &detailed_quote.quote.currency,
                )
                .await?
            {
                adjustments.push(adjusted);
            }
            // Its lines are priced already: the plan's components are not processed again.
            self.insert_subscription_from_quote(
                actor.clone(),
                create_subscription,
                tenant_id,
                adjustments,
                written_after,
            )
            .await
        }
        .await;
        match converted {
            Ok(created) => Ok(QuoteConversion::Converted(Box::new(
                QuoteConversionResult {
                    subscription: created,
                    already_converted: false,
                },
            ))),
            Err(error) => {
                // Lost to a conversion or a cancellation committed meanwhile: not a failure.
                let settled = match self.store.get_quote_by_id(tenant_id, quote_id).await {
                    Ok(now) => self.settled_conversion(tenant_id, &now).await,
                    Err(reading) => Err(reading),
                };
                match settled {
                    Ok(Some(settled)) => return Ok(settled),
                    Ok(None) => {}
                    Err(reading) => log::warn!(
                        "quote {quote_id:?} not read after its conversion failed: {reading:?}"
                    ),
                }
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

    /// The bank account a signed bank transfer names, or the invoicing entity's once it is gone or
    /// in another currency: where to pay is not a priced term, so it never blocks a conversion.
    async fn kept_transfer_account(
        &self,
        tenant_id: TenantId,
        config: &mut Option<meteroid_domain::PaymentMethodsConfig>,
        currency: &str,
    ) -> StoreResult<Option<String>> {
        let mut conn = self.store.get_conn().await?;
        match crate::repositories::bank_accounts::check_transfer_account_tx(
            &mut conn,
            tenant_id,
            config.as_ref(),
            currency,
        )
        .await
        {
            Ok(()) => Ok(None),
            Err(refused) if matches!(refused.current_context(), StoreError::InvalidArgument(_)) => {
                log::warn!("a quote's bank account is not kept: {refused:?}");
                *config =
                    Some(meteroid_domain::PaymentMethodsConfig::BankTransfer { account_id: None });
                Ok(Some(
                    "Bank transfers paid to the invoicing entity's account: the quote's account \
                     is no longer available in its currency"
                        .to_string(),
                ))
            }
            Err(error) => Err(error),
        }
    }

    /// The outcome of a quote with nothing left to convert: its subscription, or its status.
    async fn settled_conversion(
        &self,
        tenant_id: TenantId,
        quote: &meteroid_domain::Quote,
    ) -> StoreResult<Option<QuoteConversion>> {
        if let Some(subscription_id) = quote.converted_to_subscription_id {
            let mut conn = self.store.get_conn().await?;
            let row = diesel_models::subscriptions::SubscriptionRow::get_subscription_by_id(
                &mut conn,
                &tenant_id,
                subscription_id,
            )
            .await
            .map_err(Into::<Report<StoreError>>::into)?;
            return Ok(Some(QuoteConversion::Converted(Box::new(
                QuoteConversionResult {
                    subscription: row.subscription.into(),
                    already_converted: true,
                },
            ))));
        }
        if quote.status != QuoteStatusEnum::Accepted {
            return Ok(Some(QuoteConversion::NotAccepted(quote.status)));
        }
        Ok(None)
    }

    /// Kept with the quote while it waits for its subscription, checked under the quote's lock the
    /// conversion takes too; announced once per failure episode, the first recorded since a clear.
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
                    use diesel_models::quotes::QuoteRow;
                    let quote = QuoteRow::find_by_id_for_update(conn, tenant_id, quote_id)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    if quote.status != diesel_models::enums::QuoteStatusEnum::Accepted
                        || quote.converted_to_subscription_id.is_some()
                    {
                        return Ok(());
                    }
                    let failure = QuoteConversionFailureRow {
                        quote_id,
                        tenant_id,
                        error: reason.clone(),
                        failed_at: common_clock::now().naive_utc(),
                    };
                    let first = failure
                        .insert_first(conn)
                        .await
                        .map_err(Into::<Report<StoreError>>::into)?;
                    if !first {
                        return failure
                            .record(conn)
                            .await
                            .map_err(Into::<Report<StoreError>>::into);
                    }
                    self.store
                        .internal
                        .record_outbox_batch_tx(
                            conn,
                            tenant_id,
                            actor,
                            vec![OutboxEvent::quote_conversion_failed(QuoteStatusEvent::new(
                                quote_id,
                                tenant_id,
                                customer_id,
                                Some(reason),
                            ))],
                        )
                        .await
                }
                .scope_boxed()
            })
            .await
    }

    /// The quote's custom properties a live subscription property shares the key of, each valid
    /// one kept and normalised, the others dropped and named; the subscription's defaults fill
    /// the rest. A required property the quote lacks stays unset, named.
    async fn carried_custom_properties(
        &self,
        tenant_id: TenantId,
        quote_properties: &serde_json::Value,
    ) -> StoreResult<CarriedProperties> {
        use meteroid_domain::custom_property_definitions::{
            CustomPropertyMode, validate_and_normalize,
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
        drop(conn);
        let values = quote_properties.as_object();
        let mut carried = serde_json::Map::new();
        let mut dropped = Vec::new();
        let mut unset_required = Vec::new();
        for definition in definitions.iter() {
            let value = values
                .and_then(|values| values.get(&definition.key))
                .filter(|value| !value.is_null());
            let Some(value) = value else {
                if let Some(default) = &definition.default_value {
                    carried.insert(definition.key.clone(), default.clone());
                } else if definition.required {
                    unset_required.push(definition.name.clone());
                }
                continue;
            };
            let one = serde_json::Value::Object(serde_json::Map::from_iter([(
                definition.key.clone(),
                value.clone(),
            )]));
            match validate_and_normalize(
                std::slice::from_ref(definition),
                &one,
                &serde_json::json!({}),
                CustomPropertyMode::Merge,
            ) {
                Ok(serde_json::Value::Object(normalised)) => carried.extend(normalised),
                Ok(_) => {}
                Err(error) => {
                    log::warn!(
                        "quote property {} not carried to its subscription: {error:?}",
                        definition.key
                    );
                    dropped.push(format!(
                        "Custom property {} not kept: its value is not valid for a subscription",
                        definition.name
                    ));
                    if let Some(default) = &definition.default_value {
                        carried.insert(definition.key.clone(), default.clone());
                    } else if definition.required {
                        unset_required.push(definition.name.clone());
                    }
                }
            }
        }
        Ok(CarriedProperties {
            properties: if carried.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::Object(carried)
            },
            dropped,
            unset_required,
        })
    }
}

struct CarriedProperties {
    properties: serde_json::Value,
    dropped: Vec<String>,
    unset_required: Vec<String>,
}

impl ServicesEdge {
    /// The payment schedule and volume agreement a copy of `source` in `currency` takes: what it
    /// could still sign. A milestone dated today or before and an agreement no longer taking a
    /// member in that currency are left out, each named.
    pub async fn copied_quote_contract(
        &self,
        tenant_id: TenantId,
        source: &DetailedQuote,
        currency: &str,
        start: Option<chrono::NaiveDate>,
    ) -> StoreResult<(meteroid_domain::quotes::QuoteContractParts, Vec<String>)> {
        use meteroid_domain::subscription_phases::MilestoneDue;
        let today = common_clock::now().date_naive();
        let mut left_out = Vec::new();
        let milestones: Vec<_> = source
            .milestones
            .iter()
            .filter(|milestone| match milestone.due {
                MilestoneDue::Date { date } if date <= today => {
                    left_out.push(format!(
                        "Milestone {} not copied: it was dated {date}",
                        milestone.label.trim()
                    ));
                    false
                }
                _ => true,
            })
            .cloned()
            .collect();
        let agreement = match &source.volume_agreement {
            None => None,
            Some(named) => {
                let mut conn = self.store.get_conn().await?;
                let agreement = db(diesel_models::volume_agreements::VolumeAgreementRow::find(
                    &mut conn, tenant_id, named.id,
                )
                .await)?;
                let takes = crate::services::quote_volume_agreements::check_takes_quote(
                    &agreement, currency, start,
                );
                if takes.is_ok() {
                    Some(agreement.id)
                } else {
                    left_out.push(format!(
                        "Volume agreement {} not copied: it no longer takes this quote",
                        agreement.name
                    ));
                    None
                }
            }
        };
        Ok((
            meteroid_domain::quotes::QuoteContractParts {
                milestones: Some(milestones),
                volume_agreement: Some(agreement),
                purchase_order: None,
            },
            left_out,
        ))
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
        currency: quote.currency.clone(),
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
