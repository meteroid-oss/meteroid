//! A plan's trial switching plans in the open-source edition: to a free plan only; a paid plan
//! needs the Enterprise `offers` gate.
use meteroid::module::Modules;
use meteroid_grpc::meteroid::api::offers::v1::offers_service_client::OffersServiceClient;
use meteroid_grpc::meteroid::api::offers::v1::set_plan_start_offer_request::inline::TrialChange;
use meteroid_grpc::meteroid::api::offers::v1::set_plan_start_offer_request::{Change, Inline};
use meteroid_grpc::meteroid::api::offers::v1::{
    GetPlanStartOfferRequest, SetPlanStartOfferRequest,
};
use meteroid_grpc::meteroid::api::plans::v1::{
    TrialAtEnd, TrialTerms, TrialWithoutCard, trial_at_end, trial_without_card,
};
use tonic::Code;

use crate::data::ids::{PLAN_STARTER_ID, PLAN_VERSION_FREE_ID, PLAN_VERSION_NOTION_ID};
use crate::helpers;
use crate::meteroid_it;
use crate::meteroid_it::clients::AllClients;
use crate::meteroid_it::container::SeedLevel;

fn trial(terms: TrialTerms) -> SetPlanStartOfferRequest {
    SetPlanStartOfferRequest {
        plan_id: PLAN_STARTER_ID.as_proto(),
        change: Some(Change::Inline(Inline {
            trial_change: Some(TrialChange::Trial(terms)),
            grants: None,
            eligibility: None,
        })),
    }
}

fn terms(at_end: TrialAtEnd, without_card: TrialWithoutCard) -> TrialTerms {
    TrialTerms {
        duration_days: 14,
        trial_plan_id: None,
        card_required: true,
        at_end: Some(at_end),
        without_card: Some(without_card),
    }
}

fn switch_at_end(to: common_domain::ids::PlanVersionId) -> TrialAtEnd {
    TrialAtEnd {
        kind: trial_at_end::Kind::Switch as i32,
        plan_version_id: Some(to.as_proto()),
        option: None,
    }
}

fn convert() -> TrialAtEnd {
    TrialAtEnd {
        kind: trial_at_end::Kind::Convert as i32,
        plan_version_id: None,
        option: None,
    }
}

fn switch_without_card(to: common_domain::ids::PlanVersionId) -> TrialWithoutCard {
    TrialWithoutCard {
        kind: trial_without_card::Kind::Switch as i32,
        plan_version_id: Some(to.as_proto()),
        option: None,
    }
}

fn await_payment() -> TrialWithoutCard {
    TrialWithoutCard {
        kind: trial_without_card::Kind::AwaitPayment as i32,
        plan_version_id: None,
        option: None,
    }
}

/// Switching to Free at the trial's end or without a card is Core; to Notion (paid), at the end
/// or without a card, is refused as not in the plan, and the trial is left as it was.
#[tokio::test]
async fn a_trial_switches_to_a_paid_plan_only_with_the_phases_gate() {
    helpers::init::logging();
    let modules = Modules::core();
    let database = meteroid_it::container::create_seeded_test_database(SeedLevel::PLANS).await;
    let instance = modules.edition.instance();
    let setup = meteroid_it::container::start_meteroid_with_modules(
        database,
        SeedLevel::PLANS,
        instance,
        modules,
    )
    .await;
    let auth = meteroid_it::svc_auth::login(setup.channel.clone()).await;
    let mut offers = OffersServiceClient::new(AllClients::build_layered_client_service(
        setup.channel.clone(),
        auth.token.as_str(),
        "TESTORG",
        "testslug",
    ));

    let free = offers
        .set_plan_start_offer(trial(terms(
            switch_at_end(PLAN_VERSION_FREE_ID),
            switch_without_card(PLAN_VERSION_FREE_ID),
        )))
        .await
        .expect("a free plan is Core")
        .into_inner()
        .start_offer
        .and_then(|start| start.offer)
        .and_then(|offer| offer.trial)
        .expect("its trial");

    let paid_at_end = offers
        .set_plan_start_offer(trial(terms(
            switch_at_end(PLAN_VERSION_NOTION_ID),
            await_payment(),
        )))
        .await
        .expect_err("a paid plan at the end");
    assert_eq!(
        paid_at_end.code(),
        Code::PermissionDenied,
        "{paid_at_end:?}"
    );
    let paid_without_card = offers
        .set_plan_start_offer(trial(terms(
            convert(),
            switch_without_card(PLAN_VERSION_NOTION_ID),
        )))
        .await
        .expect_err("a paid plan without a card");
    assert_eq!(
        paid_without_card.code(),
        Code::PermissionDenied,
        "{paid_without_card:?}"
    );
    let kept = offers
        .get_plan_start_offer(GetPlanStartOfferRequest {
            plan_id: PLAN_STARTER_ID.as_proto(),
        })
        .await
        .expect("the plan's start offer")
        .into_inner()
        .start_offer
        .and_then(|start| start.offer)
        .and_then(|offer| offer.trial)
        .expect("its trial");
    assert_eq!(kept, free, "a refused switch leaves the trial as it was");

    // Its days edited, the switches to Free kept.
    let edited = offers
        .set_plan_start_offer(trial(TrialTerms {
            duration_days: 21,
            ..free.clone()
        }))
        .await
        .expect("an edit keeping its switches")
        .into_inner()
        .start_offer
        .and_then(|start| start.offer)
        .and_then(|offer| offer.trial)
        .expect("its trial");
    assert_eq!(edited.duration_days, 21);
    assert_eq!(edited.at_end, free.at_end);
    assert_eq!(edited.without_card, free.without_card);
}
