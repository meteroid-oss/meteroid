use meteroid_app::conversions::ProtoConv;
use meteroid_domain::offers::{
    GrantStatus, GrantTarget, Offer, OfferSource, OfferTrial, OfferUse, SubscriptionGrant,
};
use meteroid_domain::trials::TrialEligibility;
use meteroid_grpc::meteroid::api::offers::v1 as proto;
use meteroid_grpc::meteroid::api::plans::v1 as plans_proto;
use tonic::Status;

use crate::plans::mapping::plans::{
    trial_eligibility_to_proto, trial_terms_from_proto, trial_terms_to_proto,
};
pub(crate) use meteroid_grpc_mapping::grants::{grant_to_proto, grants_from_proto};

pub(crate) fn eligibility_from_proto(value: i32) -> Result<TrialEligibility, Status> {
    use plans_proto::TrialEligibility as Proto;
    Ok(
        match Proto::try_from(value).map_err(|_| Status::invalid_argument("unknown eligibility"))? {
            Proto::None => TrialEligibility::None,
            Proto::Offer => TrialEligibility::Offer,
            Proto::Plan => TrialEligibility::Plan,
            Proto::ProductFamily => TrialEligibility::ProductFamily,
        },
    )
}

pub(crate) fn trial_from_proto(
    trial: Option<plans_proto::TrialTerms>,
) -> Result<Option<OfferTrial>, Status> {
    Ok(trial
        .map(trial_terms_from_proto)
        .transpose()?
        .map(OfferTrial::from_terms))
}

pub(crate) fn offer_to_proto(offer: Offer, used_by: OfferUse) -> proto::Offer {
    proto::Offer {
        id: offer.id.as_proto(),
        code: offer.code,
        name: offer.name,
        description: offer.description,
        trial: offer.trial.map(|trial| trial_terms_to_proto(trial.terms())),
        grants: offer.grants.iter().map(grant_to_proto).collect(),
        eligibility: trial_eligibility_to_proto(offer.eligibility) as i32,
        standalone: offer.standalone,
        archived: offer.archived_at.is_some(),
        used_by: Some(proto::OfferUse {
            plan_ids: used_by.plans.iter().map(|id| id.as_proto()).collect(),
            coupons: used_by
                .coupons
                .into_iter()
                .map(|coupon| proto::OfferCoupon {
                    id: coupon.id.as_proto(),
                    code: coupon.code,
                })
                .collect(),
            applications: used_by.applications,
            retention_offer_ids: used_by.retention.iter().map(|id| id.as_proto()).collect(),
        }),
    }
}

fn source_to_proto(source: OfferSource) -> proto::subscription_grant::Source {
    use proto::subscription_grant::Source;
    match source {
        OfferSource::Plan => Source::Plan,
        OfferSource::Operator => Source::Operator,
        OfferSource::Coupon => Source::Coupon,
        OfferSource::Retention => Source::Retention,
        OfferSource::Quote => Source::Quote,
        OfferSource::Api => Source::Api,
    }
}

fn status_to_proto(status: GrantStatus) -> proto::subscription_grant::Status {
    use proto::subscription_grant::Status as Proto;
    match status {
        GrantStatus::Scheduled => Proto::Scheduled,
        GrantStatus::Active => Proto::Active,
        GrantStatus::Ended => Proto::Ended,
        GrantStatus::Withdrawn => Proto::Withdrawn,
    }
}

/// A dated add-on's timeline item before it gives its add-on has no row to name.
fn target_to_proto(target: &GrantTarget) -> Option<proto::GrantRef> {
    use proto::grant_ref::Target;
    let target = match target {
        GrantTarget::AppliedCoupon(id) => Target::AppliedCouponId(id.as_proto()),
        GrantTarget::CreditGrant(id) => Target::CreditGrantId(id.as_proto()),
        GrantTarget::Entitlement(id) => Target::EntitlementId(id.as_proto()),
        GrantTarget::AddOn { add_on, .. } => Target::SubscriptionAddOnId((*add_on)?.as_proto()),
    };
    Some(proto::GrantRef {
        target: Some(target),
    })
}

pub(crate) fn subscription_grant_to_proto(
    grant: &SubscriptionGrant,
    offer_name: String,
    coupon_code: Option<String>,
) -> proto::SubscriptionGrant {
    proto::SubscriptionGrant {
        grant: Some(grant_to_proto(&grant.grant)),
        status: status_to_proto(grant.status) as i32,
        from: grant.from.as_proto(),
        until: grant.until.map(|until| until.as_proto()),
        source: match grant.application.phase_id {
            Some(_) => proto::subscription_grant::Source::Phase,
            None => source_to_proto(grant.application.source),
        } as i32,
        offer_id: grant.application.offer_id.as_proto(),
        coupon_id: grant.application.coupon_id.map(|id| id.as_proto()),
        application_id: grant.application.id.as_proto(),
        refs: grant.targets.iter().filter_map(target_to_proto).collect(),
        coupon_code,
        offer_name,
        phase_id: grant.application.phase_id.map(|id| id.as_proto()),
        phase_promotion: grant.application.phase_id.map(|_| grant.grant.seq),
    }
}
