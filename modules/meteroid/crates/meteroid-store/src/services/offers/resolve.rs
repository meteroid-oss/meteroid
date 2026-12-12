//! The one resolution of a creation's offer and trial (R-170, R-172): every entry point asks
//! through `resolve_tx`, which gives the trial through `trials::resolve_trial_tx`.
use chrono::NaiveDate;
use common_domain::ids::{CustomerId, OfferId, TenantId};
use diesel_models::PgConn;
use diesel_models::offers::OfferApplicationRow;
use diesel_models::query::trial_offers::RedemptionScope;
use diesel_models::trial_offers::TrialRedemptionRow;

use super::{catalog, db};
use crate::services::trials::PlanRef;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::{NotApplicable, OfferRefusal};
use meteroid_domain::offers::{
    GrantDefinition, Offer, OfferGrant, OfferRequest, OfferSource, ResolvedOffer,
};
use meteroid_domain::trials::{ResolvedTrial, TrialEligibility, TrialRequest};

/// The trial and the offer a creation on `plan` in `currency` gets (R-153, R-172, R-173): an
/// offer already had gives nothing asked by default, else is refused; a grant not givable in
/// `currency` is left out of an offer asked by default or a quote's, else refused (R-189).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn resolve_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan: &PlanRef,
    billing_start: NaiveDate,
    currency: &str,
    customer: Option<CustomerId>,
    offer: OfferRequest,
    trial: &TrialRequest,
    signed: bool,
) -> StoreResult<(Option<ResolvedTrial>, Option<ResolvedOffer>)> {
    let plan_offer = plan_offer_tx(conn, tenant_id, plan).await?;
    let mut frozen = None;
    let no_offer = matches!(offer, OfferRequest::None);
    let (asked, named, explicit) = match offer {
        OfferRequest::Plan => (plan_offer.clone(), false, false),
        OfferRequest::PlanAsked => (plan_offer.clone(), false, true),
        OfferRequest::Offer(id) => (
            Some(catalog_offer_tx(conn, tenant_id, id).await?),
            true,
            true,
        ),
        OfferRequest::None => (None, false, false),
        // A signed quote's: the grants it froze, whatever the offer became, eligibility not
        // checked (R-187); its trial is the quote's own.
        OfferRequest::Frozen(snapshot) => {
            frozen = Some(snapshot);
            (None, false, false)
        }
    };
    let asked = match asked {
        Some(offer) if explicit => {
            if let Some((grant, reason)) = ungivable(&offer.grants, currency).next() {
                return Err(
                    OfferRefusal::NotApplicable(reason).report(not_givable_message(
                        &offer.name,
                        grant,
                        currency,
                    )),
                );
            }
            Some(offer)
        }
        Some(mut offer) => {
            offer.grants.retain(|grant| {
                let left_out = not_givable_in(grant, currency);
                if let Some(reason) = &left_out {
                    log::warn!(
                        "offer {} ({}): a grant is left out in {currency}: {reason:?} (R-189)",
                        offer.name,
                        offer.id
                    );
                }
                left_out.is_none()
            });
            Some(offer)
        }
        None => None,
    };
    let explicit = explicit || matches!(trial, TrialRequest::Plan);
    let chosen = match (&asked, customer) {
        (Some(offer), Some(customer)) => {
            if !given_tx(conn, tenant_id, customer, offer, plan).await? {
                asked.clone()
            } else if explicit {
                return Err(OfferRefusal::AlreadyGiven.report(format!(
                    "the customer has already had this offer ({})",
                    offer.name
                )));
            } else {
                None
            }
        }
        (asked, _) => asked.clone(),
    };

    let with_trial = |offer: &Option<Offer>| {
        offer
            .as_ref()
            .filter(|offer| offer.trial.is_some())
            .map(|offer| offer.id)
    };
    // The chosen offer's trial; a custom trial's defaults are read from the offer asked, else
    // the plan's, none when no offer is asked (convert, await payment).
    let (trial_offer, asked_trial) = match trial {
        TrialRequest::Custom { .. } if no_offer => (None, trial.clone()),
        TrialRequest::Custom { .. } => (
            with_trial(&asked).or_else(|| with_trial(&plan_offer)),
            trial.clone(),
        ),
        TrialRequest::Default if explicit => (with_trial(&chosen), TrialRequest::Plan),
        _ => (with_trial(&chosen), trial.clone()),
    };
    let trial = crate::services::trials::resolve_trial_tx(
        conn,
        tenant_id,
        &PlanRef {
            trial_offer_id: trial_offer,
            ..*plan
        },
        billing_start,
        customer,
        &asked_trial,
        signed,
    )
    .await?;
    if let Some(trial) = &trial {
        crate::services::trials::catalog::switches_sold_in_tx(conn, tenant_id, trial, currency)
            .await?;
    }

    if let Some(snapshot) = frozen {
        let mut by_id = catalog::grants_by_ids_tx(conn, tenant_id, &snapshot.grant_ids).await?;
        let mut grants: Vec<_> = snapshot
            .grant_ids
            .iter()
            .filter_map(|id| by_id.remove(id))
            .collect();
        grants.retain(|grant| match not_givable_in(grant, currency) {
            None => true,
            Some(_) => {
                log::warn!(
                    "Grant {} of the quoted offer {} is not given: it cannot be in {currency} (customer {customer:?}, plan {})",
                    grant.id,
                    snapshot.offer_id,
                    plan.plan_id
                );
                false
            }
        });
        let resolved = (!grants.is_empty()).then_some(ResolvedOffer {
            offer_id: snapshot.offer_id,
            source: OfferSource::Quote,
            grants,
        });
        return Ok((trial, resolved));
    }
    let resolved = chosen
        .filter(|offer| !offer.grants.is_empty())
        .map(|offer| ResolvedOffer {
            offer_id: offer.id,
            source: if named {
                OfferSource::Operator
            } else {
                OfferSource::Plan
            },
            grants: offer.grants,
        });
    Ok((trial, resolved))
}

/// Why `grant` cannot be given on a subscription in `currency` (R-189): credit in another
/// currency, a fixed discount with no amount in it.
pub(crate) fn not_givable_in(grant: &OfferGrant, currency: &str) -> Option<NotApplicable> {
    definition_not_givable_in(&grant.definition, currency)
}

pub(crate) fn definition_not_givable_in(
    definition: &GrantDefinition,
    currency: &str,
) -> Option<NotApplicable> {
    use meteroid_domain::coupons::CouponDiscount;
    match definition {
        GrantDefinition::Credit(credit) if credit.amount_in(currency).is_none() => {
            Some(NotApplicable::Currency)
        }
        GrantDefinition::Discount(discount) => match &discount.discount {
            CouponDiscount::Fixed { currency: own, .. }
                if own != currency && !discount.fixed_amounts.contains_key(currency) =>
            {
                Some(NotApplicable::NoAmountIn)
            }
            _ => None,
        },
        _ => None,
    }
}

fn ungivable<'a>(
    grants: &'a [OfferGrant],
    currency: &'a str,
) -> impl Iterator<Item = (&'a OfferGrant, NotApplicable)> + 'a {
    grants
        .iter()
        .filter_map(move |grant| not_givable_in(grant, currency).map(|reason| (grant, reason)))
}

fn not_givable_message(offer: &str, grant: &OfferGrant, currency: &str) -> String {
    match &grant.definition {
        GrantDefinition::Credit(_) => format!(
            "the offer {offer} gives credit with no amount in {currency}, the subscription's currency"
        ),
        _ => format!(
            "the offer {offer} gives a fixed discount with no amount in {currency}, the subscription's currency"
        ),
    }
}

/// The plan's start offer, when live.
async fn plan_offer_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    plan: &PlanRef,
) -> StoreResult<Option<Offer>> {
    let Some(id) = plan.trial_offer_id else {
        return Ok(None);
    };
    Ok(Some(catalog::find_tx(conn, tenant_id, id).await?).filter(|o| o.archived_at.is_none()))
}

/// A live catalog offer named at a creation.
pub(crate) async fn catalog_offer_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    id: OfferId,
) -> StoreResult<Offer> {
    catalog::find_tx(conn, tenant_id, id)
        .await
        .ok()
        .filter(|offer| offer.standalone && offer.archived_at.is_none())
        .ok_or_else(|| OfferRefusal::Unavailable.report(format!("no offer {id} to give")))
}

/// Whether `customer` was already given what `offer` gives once (R-173): its trial as trials are
/// recorded (R-159), or the offer itself, or a plan's start offer on the same plan or family.
pub(crate) async fn given_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer: CustomerId,
    offer: &Offer,
    plan: &PlanRef,
) -> StoreResult<bool> {
    given_once_tx(conn, tenant_id, customer, offer.id, offer.eligibility, plan).await
}

/// [`given_tx`] for the offer `offer_id` given once as `eligibility` says: the one check of what a
/// customer had, whichever path gives the offer or its trial.
pub(crate) async fn given_once_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    customer: CustomerId,
    offer_id: OfferId,
    eligibility: TrialEligibility,
    plan: &PlanRef,
) -> StoreResult<bool> {
    let scope = match eligibility {
        TrialEligibility::None => return Ok(false),
        TrialEligibility::Offer => RedemptionScope::Offer(offer_id),
        TrialEligibility::Plan => RedemptionScope::Plan(plan.plan_id),
        TrialEligibility::ProductFamily => RedemptionScope::ProductFamily(plan.product_family_id),
    };
    if db(TrialRedemptionRow::count_given(conn, &tenant_id, customer, scope).await)? > 0 {
        return Ok(true);
    }
    let given = match scope {
        RedemptionScope::Offer(id) => {
            db(OfferApplicationRow::count_given(conn, &tenant_id, customer, id).await)?
        }
        scope => db(OfferApplicationRow::count_given_in_scope(
            conn, &tenant_id, customer, offer_id, scope,
        )
        .await)?,
    };
    Ok(given > 0)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use common_domain::ids::{BaseId, OfferGrantId, OfferId};
    use rust_decimal::Decimal;

    use super::not_givable_in;
    use meteroid_domain::coupons::CouponDiscount;
    use meteroid_domain::errors::NotApplicable;
    use meteroid_domain::offers::{
        GrantAnchor, GrantCredit, GrantDefinition, GrantDiscount, GrantDuration, GrantWindow,
        OfferGrant,
    };

    fn grant(definition: GrantDefinition) -> OfferGrant {
        OfferGrant {
            id: OfferGrantId::new(),
            offer_id: OfferId::new(),
            seq: 0,
            window: GrantWindow {
                anchor: GrantAnchor::BillingStart,
                duration: GrantDuration::Forever,
            },
            definition,
            coupon_id: None,
            removed_at: None,
        }
    }

    fn fixed(amounts: &[(&str, i64)]) -> GrantDefinition {
        GrantDefinition::Discount(GrantDiscount {
            discount: CouponDiscount::Fixed {
                currency: "EUR".to_string(),
                amount: Decimal::from(5),
            },
            fixed_amounts: amounts
                .iter()
                .map(|(currency, amount)| (currency.to_string(), Decimal::from(*amount)))
                .collect::<BTreeMap<_, _>>(),
            add_on_ids: vec![],
        })
    }

    #[test]
    fn a_grant_not_givable_in_the_currency_names_why() {
        let credit = grant(GrantDefinition::Credit(GrantCredit {
            currency: "EUR".to_string(),
            amount: Decimal::from(25),
            scope: Default::default(),
            amounts: Default::default(),
        }));
        assert_eq!(not_givable_in(&credit, "EUR"), None);
        assert_eq!(
            not_givable_in(&credit, "USD"),
            Some(NotApplicable::Currency)
        );
        assert_eq!(not_givable_in(&grant(fixed(&[])), "EUR"), None);
        assert_eq!(
            not_givable_in(&grant(fixed(&[])), "USD"),
            Some(NotApplicable::NoAmountIn)
        );
        assert_eq!(not_givable_in(&grant(fixed(&[("USD", 6)])), "USD"), None);
        let percentage = grant(GrantDefinition::Discount(GrantDiscount {
            discount: CouponDiscount::Percentage(Decimal::from(20)),
            fixed_amounts: BTreeMap::new(),
            add_on_ids: vec![],
        }));
        assert_eq!(not_givable_in(&percentage, "USD"), None);
    }
}
