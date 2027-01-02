use std::collections::HashMap;
use std::time::Duration;

use std::str::FromStr;

use common_domain::ids::{AddOnId, FeatureId, PlanId, ProductId, TenantId};
use meteroid_domain::offers::{GrantDefinition, Offer};
use meteroid_domain::purchase_links::{
    AllowedBuyerTypes, CheckoutChoice, InstanceId, TaxIdCollection,
};
use meteroid_domain::usage_levels::ChosenLevel;
use meteroid_grpc::meteroid::portal::purchase::v1::purchase_service_server::PurchaseService;
use meteroid_grpc::meteroid::portal::purchase::v1::{
    BuyerType, CheckoutChoice as ServerCheckoutChoice, GetPurchaseOfferRequest,
    GetPurchaseOfferResponse, LinkOffer, OfferComponent, PurchaseOffer, StartPurchaseRequest,
    StartPurchaseResponse, TaxIdCollection as ServerTaxIdCollection,
};
use meteroid_store::Store;
use meteroid_store::repositories::add_ons::AddOnInterfaceAuto;
use meteroid_store::repositories::invoicing_entities::InvoicingEntityInterfaceAuto;
use meteroid_store::repositories::{EntitlementsInterface, PlansInterface};
use tonic::{Request, Response, Status};

use super::PurchaseServiceComponents;
use crate::offers::mapping::grant_to_proto;
use crate::portal::branding::resolve_portal_branding;
use crate::subscriptions::mapping::price_components::{
    subscription_fee_billing_period_to_grpc, subscription_fee_to_grpc,
};
use meteroid_app::services::purchase_links::{
    BillingAddressInput, Buyer, PurchaseError, StartPurchase,
};
use meteroid_app::services::storage;

#[tonic::async_trait]
impl PurchaseService for PurchaseServiceComponents {
    #[tracing::instrument(skip_all)]
    async fn get_purchase_offer(
        &self,
        request: Request<GetPurchaseOfferRequest>,
    ) -> Result<Response<GetPurchaseOfferResponse>, Status> {
        let req = request.into_inner();
        let offer = match checkout_choice(req.choice)? {
            None => {
                self.purchases
                    .get_offer(&req.token, req.license_request.as_deref())
                    .await?
            }
            Some(choice) => {
                self.purchases
                    .get_hosted_offer(&req.token, &choice, req.license_request.as_deref())
                    .await?
            }
        };

        let tenant_id = offer.sale.tenant_id;
        let seller = self
            .store
            .get_invoicing_entity(tenant_id, None)
            .await
            .map_err(|e| {
                log::error!("Purchase offer without a default invoicing entity: {e:?}");
                Status::internal("Internal error")
            })?;
        let branding = resolve_portal_branding(&self.store, tenant_id, &seller)
            .await
            .ok();
        let seller_logo_url = match branding.as_ref().and_then(|b| b.logo_attachment_id) {
            Some(id) => storage::signed_logo_url(
                self.object_store.as_ref(),
                &self.store,
                tenant_id,
                id,
                Duration::from_secs(86400),
            )
            .await
            .ok()
            .flatten(),
            None => None,
        };

        let sale = offer.sale;
        // The link's catalog offer replaces the plan's start offer, trial included.
        let (trial_days, trial_free) = match offer.offer.as_ref() {
            Some(given) => (
                given.trial.as_ref().map(|trial| trial.days),
                given.trial.as_ref().is_some_and(|trial| trial.free),
            ),
            None => {
                let trial = self
                    .store
                    .plan_trial(tenant_id, sale.plan.id)
                    .await
                    .map_err(|e| {
                        log::error!("Purchase offer trial: {e:?}");
                        Status::internal("Internal error")
                    })?;
                (
                    trial.as_ref().map(|trial| trial.offer.duration_days),
                    trial.as_ref().is_some_and(|trial| trial.offer.free),
                )
            }
        };
        let link_offer = match offer.offer {
            Some(given) => Some(link_offer_to_grpc(&self.store, tenant_id, given).await?),
            None => None,
        };
        let buyer_types = match sale.settings.allowed_buyer_types {
            AllowedBuyerTypes::All => vec![BuyerType::Company, BuyerType::Individual],
            AllowedBuyerTypes::CompaniesOnly => vec![BuyerType::Company],
            AllowedBuyerTypes::IndividualsOnly => vec![BuyerType::Individual],
        };
        let tax_id_collection = match sale.settings.tax_id_collection {
            TaxIdCollection::Off => ServerTaxIdCollection::Off,
            TaxIdCollection::Optional => ServerTaxIdCollection::Optional,
            TaxIdCollection::Required => ServerTaxIdCollection::Required,
        };
        Ok(Response::new(GetPurchaseOfferResponse {
            offer: Some(PurchaseOffer {
                seller_name: seller.legal_name,
                seller_logo_url,
                seller_brand_color: branding.as_ref().and_then(|b| b.brand_color.clone()),
                theme_mode: branding.as_ref().and_then(|b| b.theme_mode.clone()),
                roundness: branding.and_then(|b| b.roundness),
                plan_name: sale.plan.name,
                plan_description: sale.plan.description,
                currency: offer.currency,
                trial_days,
                trial_free,
                components: offer
                    .components
                    .into_iter()
                    .map(|c| {
                        let period = c.period.as_billing_period_opt().unwrap_or_default();
                        OfferComponent {
                            name: c.name,
                            period: subscription_fee_billing_period_to_grpc(c.period).into(),
                            fee: Some(subscription_fee_to_grpc(&c.fee, period)),
                            product_id: c.product_id.map(|id| id.as_proto()),
                            levels: c
                                .levels
                                .iter()
                                .map(|fee| subscription_fee_to_grpc(fee, period))
                                .collect(),
                            unit: c.unit,
                            counts_money: c.counts_money,
                        }
                    })
                    .collect(),
                allow_coupon_codes: sale.settings.allow_coupon_codes,
                pow_challenge: offer.pow_challenge,
                for_installation: offer.installation_id.is_some(),
                installation_id: offer.installation_id.map(InstanceId::into_string),
                buyer_types: buyer_types.into_iter().map(Into::into).collect(),
                require_billing_address: sale.settings.require_billing_address
                    || seller.require_billing_information,
                require_billing_information: seller.require_billing_information,
                tax_id_collection: tax_id_collection.into(),
                tax_inclusive: sale.version.tax_inclusive,
                coupon_code: offer.coupon_code,
                option_name: offer.option_name,
                link_offer,
            }),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn start_purchase(
        &self,
        request: Request<StartPurchaseRequest>,
    ) -> Result<Response<StartPurchaseResponse>, Status> {
        let client_ip = meteroid_app::security_context::from_request(&request).ip_address;
        let req = request.into_inner();

        let buyer = match BuyerType::try_from(req.buyer_type) {
            Ok(BuyerType::Company) => Buyer::Company {
                name: req.company_name.unwrap_or_default(),
            },
            Ok(BuyerType::Individual) => Buyer::Individual {
                first_name: req.first_name.unwrap_or_default(),
                last_name: req.last_name.unwrap_or_default(),
            },
            Err(_) => return Err(Status::invalid_argument("Unknown buyer type")),
        };
        let levels = req
            .levels
            .iter()
            .map(|level| {
                Ok(ChosenLevel {
                    product_id: ProductId::from_proto_opt(level.product_id.as_deref())?,
                    included: level.included,
                })
            })
            .collect::<Result<Vec<_>, Status>>()?;
        let address = req
            .billing_address
            .map(|a| BillingAddressInput {
                line1: a.line1,
                line2: a.line2,
                city: a.city,
                state: a.state,
                zip_code: a.zip_code,
            })
            .unwrap_or_default();

        let choice = checkout_choice(req.choice)?;
        let input = StartPurchase {
            token: req.token,
            email: req.email,
            buyer,
            country: req.country,
            address,
            vat_number: req.vat_number,
            legal_number: req.legal_number,
            pow_solution: req.pow_solution,
            attempt_id: req.attempt_id,
            license_request: req.license_request,
            client_ip,
            coupon_code: req.coupon_code,
            levels,
            attribution: req.attribution.into_iter().collect(),
            timezone: req.timezone,
        };
        let started = match choice {
            None => self.purchases.start(input).await,
            Some(choice) => self.purchases.start_hosted(input, &choice).await,
        };

        // What the buyer entered is answered next to it, the page's challenge spent all the same.
        let refused = StartPurchaseResponse::default();
        Ok(Response::new(match started {
            Ok(started) => StartPurchaseResponse {
                checkout_url: started.checkout_url,
                ..refused
            },
            Err(PurchaseError::CouponCode(why)) => StartPurchaseResponse {
                coupon_code_error: Some(why),
                ..refused
            },
            Err(PurchaseError::Ineligible(why)) => StartPurchaseResponse {
                ineligible: Some(why),
                ..refused
            },
            Err(other) => return Err(other.into()),
        }))
    }
}

/// A hosted checkout's choice; a plan id that reads as none is an unknown link.
fn checkout_choice(choice: Option<ServerCheckoutChoice>) -> Result<Option<CheckoutChoice>, Status> {
    let Some(choice) = choice else {
        return Ok(None);
    };
    let plan_id = PlanId::from_str(choice.plan_id.trim())
        .map_err(|_| Status::from(PurchaseError::NotFound))?;
    Ok(Some(CheckoutChoice {
        plan_id,
        currency: choice.currency,
        option: choice.option,
    }))
}

/// The offer's grants, with the features and add-ons they give named for the buyer.
async fn link_offer_to_grpc(
    store: &Store,
    tenant_id: TenantId,
    offer: Offer,
) -> Result<LinkOffer, Status> {
    let mut feature_ids: Vec<FeatureId> = Vec::new();
    let mut add_on_ids: Vec<AddOnId> = Vec::new();
    for grant in &offer.grants {
        match &grant.definition {
            GrantDefinition::Entitlement(entitlement) => feature_ids.push(entitlement.feature_id),
            GrantDefinition::AddOn(add_on) => add_on_ids.push(add_on.add_on_id),
            GrantDefinition::Discount(_) | GrantDefinition::Credit(_) => {}
        }
    }
    let internal = |e: error_stack::Report<meteroid_domain::errors::StoreError>| {
        log::error!("Purchase offer grants: {e:?}");
        Status::internal("Internal error")
    };
    let mut names: HashMap<String, String> = HashMap::new();
    if !feature_ids.is_empty() {
        for feature in store
            .list_features_by_ids(&feature_ids, tenant_id)
            .await
            .map_err(internal)?
        {
            names.insert(feature.id.as_proto(), feature.name);
        }
    }
    if !add_on_ids.is_empty() {
        for add_on in store
            .list_add_ons_by_ids(tenant_id, add_on_ids)
            .await
            .map_err(internal)?
        {
            names.insert(add_on.id.as_proto(), add_on.name);
        }
    }
    Ok(LinkOffer {
        name: offer.name,
        grants: offer.grants.iter().map(grant_to_proto).collect(),
        names,
    })
}
