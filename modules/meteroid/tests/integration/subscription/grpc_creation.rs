//! A subscription created through the gRPC API (the web app's) asks what REST v2 asks: the plan's
//! start offer explicitly with `plan` and by default when unset, a trial of its own with what its
//! end does and what it does without a payment method, a bank account for bank transfer.

use common_domain::actor::Actor;
use common_domain::country::CountryCode;
use common_domain::ids::{BankAccountId, BaseId, CustomerId, PlanVersionId, SubscriptionId};
use meteroid_app::conversions::ProtoConv;
use meteroid_domain::BankAccountNew;
use meteroid_domain::enums::BankAccountFormat;
use meteroid_domain::errors::StoreError;
use meteroid_domain::offers::{Keep, StartOfferChange};
use meteroid_domain::subscriptions::PaymentMethodsConfig;
use meteroid_domain::trials::{SubscriptionTrial, TrialEnd, TrialTerms, TrialWithoutCard};
use meteroid_grpc::meteroid::api::plans::v1::{
    TrialAtEnd, TrialWithoutCard as GrpcWithoutCard, trial_at_end, trial_without_card,
};
use meteroid_grpc::meteroid::api::subscriptions::v1 as grpc;
use meteroid_grpc::meteroid::api::subscriptions::v1::subscriptions_service_client::SubscriptionsServiceClient;
use meteroid_store::repositories::SubscriptionInterface;
use meteroid_store::repositories::bank_accounts::BankAccountsInterface;
use rstest::rstest;
use tonic::Code;

use crate::data::ids::*;
use crate::harness::{TestEnv, subscription, test_env};
use crate::helpers::phases::{at, day};
use crate::meteroid_it;
use crate::meteroid_it::clients::{AllClients, TestLayeredClientService};

type Subscriptions = SubscriptionsServiceClient<TestLayeredClientService>;

/// Logged in on the real clock, before a test moves it: the token is checked against it.
async fn subscriptions(env: &TestEnv) -> Subscriptions {
    let auth = meteroid_it::svc_auth::login(env.setup.channel.clone()).await;
    AllClients::from_channel(
        env.setup.channel.clone(),
        &auth.token,
        "TESTORG",
        "testslug",
    )
    .subscriptions
}

/// LeetCode (35.00 a month) from January 1, 2024, for `customer`, nothing charged automatically.
fn leetcode(customer: CustomerId) -> grpc::CreateSubscription {
    grpc::CreateSubscription {
        plan_version_id: PLAN_VERSION_1_LEETCODE_ID.as_proto(),
        customer_id: customer.as_proto(),
        start_date: Some(day(1, 1).as_proto()),
        activation_condition: grpc::ActivationCondition::OnStart as i32,
        charge_automatically: Some(false),
        ..Default::default()
    }
}

async fn create(
    client: &mut Subscriptions,
    subscription: grpc::CreateSubscription,
) -> Result<SubscriptionId, tonic::Status> {
    let created = client
        .create_subscription(grpc::CreateSubscriptionRequest {
            subscription: Some(subscription),
            portal: None,
        })
        .await?
        .into_inner()
        .subscription
        .expect("the subscription created");
    Ok(SubscriptionId::from_proto(created.id).expect("its id"))
}

async fn trial_of(env: &TestEnv, id: SubscriptionId) -> Option<SubscriptionTrial> {
    env.services()
        .subscription_trial(TENANT_ID, id)
        .await
        .expect("its trial read")
        .map(|(trial, _)| trial)
}

/// The plan's start offer the preview of LeetCode for `customer` names as already had.
async fn already_had(client: &mut Subscriptions, customer: CustomerId) -> Option<String> {
    client
        .preview_create_subscription(grpc::PreviewCreateSubscriptionRequest {
            subscription: Some(leetcode(customer)),
        })
        .await
        .expect("the preview")
        .into_inner()
        .start_offer_already_had
}

fn plan_asked() -> Option<grpc::OfferRequest> {
    Some(grpc::OfferRequest {
        offer: Some(grpc::offer_request::Offer::Plan(true)),
    })
}

fn own_trial(
    at_end: Option<TrialAtEnd>,
    missing_payment_method: Option<GrpcWithoutCard>,
) -> Option<grpc::TrialRequest> {
    Some(grpc::TrialRequest {
        trial: Some(grpc::trial_request::Trial::Custom(
            grpc::trial_request::Custom {
                length: Some(grpc::trial_request::custom::Length::Days(10)),
                trial_plan_id: None,
                own_features: false,
                at_end,
                missing_payment_method,
            },
        )),
    })
}

fn at_end(kind: trial_at_end::Kind, plan_version: Option<PlanVersionId>) -> TrialAtEnd {
    TrialAtEnd {
        kind: kind as i32,
        plan_version_id: plan_version.map(|id| id.as_proto()),
        option: None,
    }
}

/// LeetCode's start offer is a 14-day trial, given once per product family. Asked by default, a
/// customer gets it once, then the creation goes ahead without it and the preview names it as
/// already had; `plan` asks it explicitly and is refused once had, as REST v2's `plan`.
/// Rules: R-170, R-159
#[rstest]
#[tokio::test]
async fn the_plans_offer_asked_over_grpc_is_refused_once_had_and_left_out_by_default(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let mut client = subscriptions(&env).await;
    env.set_now(at(1, 1, 12));
    let offer = env
        .services()
        .set_plan_start_offer(
            Actor::System,
            TENANT_ID,
            PLAN_LEETCODE_ID,
            StartOfferChange::Inline {
                trial: Keep::Set(Some(TrialTerms::days(14, None))),
                grants: Keep::Set(vec![]),
                eligibility: None,
            },
        )
        .await
        .expect("LeetCode's start offer")
        .expect("a start offer")
        .offer;

    assert_eq!(
        already_had(&mut client, CUST_UBER_ID).await,
        None,
        "nothing had yet"
    );
    let first = create(&mut client, leetcode(CUST_UBER_ID))
        .await
        .expect("the plan's offer by default");
    assert_eq!(trial_of(&env, first).await.map(|t| t.days()), Some(14));

    assert_eq!(
        already_had(&mut client, CUST_UBER_ID).await,
        Some(offer.name.clone())
    );
    let asked = create(
        &mut client,
        grpc::CreateSubscription {
            offer: plan_asked(),
            ..leetcode(CUST_UBER_ID)
        },
    )
    .await
    .expect_err("the plan's offer asked once had");
    assert!(asked.message().contains("already had"), "{asked:?}");
    let by_default = create(&mut client, leetcode(CUST_UBER_ID))
        .await
        .expect("by default, created without it");
    assert!(trial_of(&env, by_default).await.is_none());

    assert_eq!(already_had(&mut client, CUST_SPOTIFY_ID).await, None);
    let asked = create(
        &mut client,
        grpc::CreateSubscription {
            offer: plan_asked(),
            ..leetcode(CUST_SPOTIFY_ID)
        },
    )
    .await
    .expect("asked by a customer who never had it");
    assert_eq!(trial_of(&env, asked).await.map(|t| t.days()), Some(14));
}

/// A trial of its own asked over gRPC carries what its end does and what it does without a
/// payment method, and lasts days or until a date; a switch to a paid plan is the Enterprise
/// `offers` gate's, to Free is Core.
/// Rules: R-153, R-179
#[rstest]
#[tokio::test]
async fn a_trial_of_its_own_over_grpc_carries_its_end_and_its_end_without_a_payment_method(
    #[future] test_env: TestEnv,
) {
    let env = test_env.await;
    let mut client = subscriptions(&env).await;
    env.set_now(at(1, 1, 12));

    let cancels = create(
        &mut client,
        grpc::CreateSubscription {
            trial: own_trial(Some(at_end(trial_at_end::Kind::Cancel, None)), None),
            ..leetcode(CUST_UBER_ID)
        },
    )
    .await
    .expect("a trial cancelling at its end");
    let trial = trial_of(&env, cancels).await.expect("its trial");
    assert_eq!((trial.days(), trial.end_action), (10, TrialEnd::Cancel));

    let decides = create(
        &mut client,
        grpc::CreateSubscription {
            trial: own_trial(
                Some(at_end(trial_at_end::Kind::Convert, None)),
                Some(GrpcWithoutCard {
                    kind: trial_without_card::Kind::Cancel as i32,
                    plan_version_id: None,
                    option: None,
                }),
            ),
            ..leetcode(CUST_SPOTIFY_ID)
        },
    )
    .await
    .expect("a converting trial cancelling without a payment method");
    let trial = trial_of(&env, decides).await.expect("its trial");
    assert_eq!(
        (trial.end_action, trial.without_card),
        (TrialEnd::Convert, TrialWithoutCard::Cancel)
    );

    let unset = create(
        &mut client,
        grpc::CreateSubscription {
            trial: own_trial(None, None),
            ..leetcode(CUST_COMODO_ID)
        },
    )
    .await
    .expect("a trial of its own, its end left out");
    let trial = trial_of(&env, unset).await.expect("its trial");
    assert_eq!(
        (trial.end_action, trial.without_card),
        (TrialEnd::Convert, TrialWithoutCard::AwaitPayment),
        "no offer's trial to read them from: convert, await payment"
    );

    let until = create(
        &mut client,
        grpc::CreateSubscription {
            trial: Some(grpc::TrialRequest {
                trial: Some(grpc::trial_request::Trial::Custom(
                    grpc::trial_request::Custom {
                        length: Some(grpc::trial_request::custom::Length::Until(
                            day(1, 15).as_proto(),
                        )),
                        trial_plan_id: None,
                        own_features: false,
                        at_end: None,
                        missing_payment_method: None,
                    },
                )),
            }),
            ..leetcode(CUST_SPOTIFY_ID)
        },
    )
    .await
    .expect("a trial of its own until a date");
    let trial = trial_of(&env, until).await.expect("its trial");
    assert_eq!((trial.until, trial.days()), (day(1, 15), 14));

    let to_paid = create(
        &mut client,
        grpc::CreateSubscription {
            trial: own_trial(
                Some(at_end(
                    trial_at_end::Kind::Switch,
                    Some(PLAN_VERSION_NOTION_ID),
                )),
                None,
            ),
            ..leetcode(CUST_UBER_ID)
        },
    )
    .await
    .expect_err("a switch to a paid plan without the offers gate");
    assert_eq!(to_paid.code(), Code::PermissionDenied, "{to_paid:?}");

    let to_free = create(
        &mut client,
        grpc::CreateSubscription {
            trial: own_trial(
                Some(at_end(
                    trial_at_end::Kind::Switch,
                    Some(PLAN_VERSION_FREE_ID),
                )),
                None,
            ),
            ..leetcode(CUST_UBER_ID)
        },
    )
    .await
    .expect("a switch to a free plan is Core");
    assert_eq!(
        trial_of(&env, to_free).await.map(|t| t.end_action),
        Some(TrialEnd::Fallback)
    );
}

/// Bank transfer over gRPC carries the bank account picked, or none for the invoicing entity's,
/// and reads it back. The store refuses an account the tenant does not have, or in another
/// currency, on creation and on an edit; an edit leaving the payment methods out keeps them.
#[rstest]
#[tokio::test]
async fn bank_transfer_over_grpc_carries_its_bank_account(#[future] test_env: TestEnv) {
    let env = test_env.await;
    let mut client = subscriptions(&env).await;
    env.set_now(at(1, 1, 12));
    env.seed_bank_account().await;
    let own = env
        .store()
        .insert_bank_account(
            Actor::System,
            BankAccountNew {
                id: BankAccountId::new(),
                tenant_id: TENANT_ID,
                currency: "EUR".to_string(),
                country: CountryCode::default(),
                bank_name: "Second Bank".to_string(),
                format: BankAccountFormat::IbanBicSwift,
                account_numbers: "DE89370400440532013000".to_string(),
            },
        )
        .await
        .expect("a second account")
        .id;
    let transfer = |account: Option<BankAccountId>| {
        Some(grpc::PaymentMethodsConfig {
            config: Some(grpc::payment_methods_config::Config::BankTransfer(
                grpc::BankTransfer {
                    bank_account_id: account.map(|id| id.as_proto()),
                },
            )),
        })
    };

    let picked = create(
        &mut client,
        grpc::CreateSubscription {
            payment_methods_config: transfer(Some(own)),
            ..leetcode(CUST_UBER_ID)
        },
    )
    .await
    .expect("bank transfer to the account picked");
    let stored = env
        .store()
        .get_subscription(TENANT_ID, picked)
        .await
        .expect("the subscription")
        .payment_methods_config;
    assert_eq!(
        stored,
        Some(PaymentMethodsConfig::BankTransfer {
            account_id: Some(own)
        })
    );
    let read = client
        .get_subscription_details(grpc::GetSubscriptionDetailsRequest {
            subscription_id: picked.as_proto(),
        })
        .await
        .expect("its details")
        .into_inner()
        .subscription
        .and_then(|s| s.payment_methods_config)
        .and_then(|c| c.config);
    assert_eq!(
        read,
        Some(grpc::payment_methods_config::Config::BankTransfer(
            grpc::BankTransfer {
                bank_account_id: Some(own.as_proto())
            }
        ))
    );

    let entity = create(
        &mut client,
        grpc::CreateSubscription {
            payment_methods_config: transfer(None),
            ..leetcode(CUST_SPOTIFY_ID)
        },
    )
    .await
    .expect("bank transfer to the invoicing entity's account");
    assert_eq!(
        env.store()
            .get_subscription(TENANT_ID, entity)
            .await
            .expect("the subscription")
            .payment_methods_config,
        Some(PaymentMethodsConfig::BankTransfer { account_id: None })
    );

    let unknown = create(
        &mut client,
        grpc::CreateSubscription {
            payment_methods_config: transfer(Some(BankAccountId::new())),
            ..leetcode(CUST_COMODO_ID)
        },
    )
    .await
    .expect_err("an account the tenant does not have");
    assert_eq!(unknown.code(), Code::InvalidArgument, "{unknown:?}");
    assert!(unknown.message().contains("bank_account"), "{unknown:?}");

    let dollars = env
        .store()
        .insert_bank_account(
            Actor::System,
            BankAccountNew {
                id: BankAccountId::new(),
                tenant_id: TENANT_ID,
                currency: "USD".to_string(),
                country: CountryCode::default(),
                bank_name: "Dollar Bank".to_string(),
                format: BankAccountFormat::AccountRouting,
                account_numbers: "000123456789 110000000".to_string(),
            },
        )
        .await
        .expect("an account in USD")
        .id;
    let other_currency = create(
        &mut client,
        grpc::CreateSubscription {
            payment_methods_config: transfer(Some(dollars)),
            ..leetcode(CUST_COMODO_ID)
        },
    )
    .await
    .expect_err("an account in another currency than the subscription's");
    assert_eq!(
        other_currency.code(),
        Code::InvalidArgument,
        "{other_currency:?}"
    );

    // The store refuses it whatever the API: REST and quote conversions create through it too.
    let mut request = subscription()
        .customer(CUST_COMODO_ID)
        .plan_version(PLAN_VERSION_1_LEETCODE_ID)
        .start_date(day(1, 1))
        .on_start()
        .no_trial()
        .request();
    request.subscription.payment_methods_config = Some(PaymentMethodsConfig::BankTransfer {
        account_id: Some(BankAccountId::new()),
    });
    let refused = env
        .services()
        .insert_subscription(Actor::System, request, TENANT_ID)
        .await
        .expect_err("an unknown account, in the store");
    assert!(
        matches!(refused.current_context(), StoreError::InvalidArgument(_)),
        "{refused:?}"
    );

    // Edited without its payment methods, it keeps its account; an unknown one is refused.
    let edit = |payment_methods_config| grpc::UpdateSubscriptionRequest {
        subscription_id: picked.as_proto(),
        net_terms: Some(30),
        payment_methods_config,
        ..Default::default()
    };
    client
        .update_subscription(edit(None))
        .await
        .expect("its net terms edited");
    let kept = || async {
        env.store()
            .get_subscription(TENANT_ID, picked)
            .await
            .expect("the subscription")
            .payment_methods_config
    };
    assert_eq!(
        kept().await,
        Some(PaymentMethodsConfig::BankTransfer {
            account_id: Some(own)
        })
    );
    let unknown = client
        .update_subscription(edit(transfer(Some(BankAccountId::new()))))
        .await
        .expect_err("an unknown account edited in");
    assert_eq!(unknown.code(), Code::InvalidArgument, "{unknown:?}");
    assert_eq!(
        kept().await,
        Some(PaymentMethodsConfig::BankTransfer {
            account_id: Some(own)
        })
    );
}
