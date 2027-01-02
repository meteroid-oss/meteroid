use crate::coupons::error::CouponApiError;
use crate::coupons::mapping::applied::AppliedCouponForDisplayWrapper;
use crate::coupons::{CouponsServiceComponents, mapping};
use crate::offers::{offer_keys, store_status};
use chrono::NaiveDateTime;
use common_domain::ids::{
    AddOnId, CouponId, CustomerId, OfferId, PlanId, PlanVersionId, SubscriptionId, TenantId,
};
use common_grpc::middleware::server::auth::RequestExt;
use meteroid_app::conversions::FromProtoOpt;
use meteroid_domain as domain;
use meteroid_domain::coupons::{Coupon, CouponShape, CouponTerms};
use meteroid_domain::errors::OfferRefusal;
use meteroid_grpc::meteroid::api::coupons::v1 as server;
use meteroid_grpc::meteroid::api::coupons::v1::coupons_service_server::CouponsService;
use meteroid_grpc::meteroid::api::coupons::v1::{
    CheckCouponCodeRequest, CheckCouponCodeResponse, CouponAction, CreateCouponRequest,
    CreateCouponResponse, EditCouponRequest, EditCouponResponse, GetCouponRequest,
    GetCouponResponse, ListAppliedCouponRequest, ListAppliedCouponResponse, ListCouponRequest,
    ListCouponResponse, RemoveCouponRequest, RemoveCouponResponse, UpdateCouponStatusRequest,
    UpdateCouponStatusResponse, check_coupon_code_response, create_coupon_request,
    edit_coupon_request,
};
use meteroid_grpc_mapping::utils::PaginationExt;
use meteroid_store::repositories::coupons::CouponInterface;
use meteroid_store::repositories::customers::CustomersInterfaceAuto;
use meteroid_store::repositories::plans::PlansInterface;
use meteroid_store::services::{CodeAsk, CodeContext, CodeUse};
use tonic::{Request, Response, Status};

impl CouponsServiceComponents {
    async fn coupons_to_proto(
        &self,
        tenant_id: TenantId,
        coupons: Vec<Coupon>,
    ) -> Result<Vec<server::Coupon>, Status> {
        let ids = mapping::coupons::offer_ids(&coupons);
        let keys = offer_keys(&self.services, tenant_id, &ids).await?;
        Ok(coupons
            .into_iter()
            .map(|coupon| mapping::coupons::coupon_to_proto(coupon, &keys))
            .collect())
    }

    async fn coupon_to_proto(
        &self,
        tenant_id: TenantId,
        coupon: Coupon,
    ) -> Result<server::Coupon, Status> {
        let ids = mapping::coupons::offer_ids(std::iter::once(&coupon));
        let keys = offer_keys(&self.services, tenant_id, &ids).await?;
        Ok(mapping::coupons::coupon_to_proto(coupon, &keys))
    }
}

#[tonic::async_trait]
impl CouponsService for CouponsServiceComponents {
    async fn get_coupon(
        &self,
        request: Request<GetCouponRequest>,
    ) -> Result<Response<GetCouponResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let coupon = self
            .store
            .get_listed_coupon(tenant_id, CouponId::from_proto(req.coupon_local_id)?)
            .await
            .map_err(Into::<CouponApiError>::into)?;

        Ok(Response::new(GetCouponResponse {
            coupon: Some(self.coupon_to_proto(tenant_id, coupon).await?),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn list_coupons(
        &self,
        request: Request<ListCouponRequest>,
    ) -> Result<Response<ListCouponResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let filter = mapping::coupons::filter::from_server(req.filter());

        let pagination_req = req.pagination.into_domain();
        let plan_id = PlanId::from_proto_opt(req.plan_id)?;

        let coupons = self
            .store
            .list_coupons(
                tenant_id,
                pagination_req,
                req.search,
                filter,
                req.order_by,
                plan_id,
                true,
            )
            .await
            .map_err(Into::<CouponApiError>::into)?;

        let response = ListCouponResponse {
            pagination_meta: req.pagination.into_response(
                coupons.total_pages,
                coupons.total_results,
                coupons.total_is_lower_bound,
            ),
            coupons: self.coupons_to_proto(tenant_id, coupons.items).await?,
        };

        Ok(Response::new(response))
    }

    async fn list_applied_coupons(
        &self,
        request: Request<ListAppliedCouponRequest>,
    ) -> Result<Response<ListAppliedCouponResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let pagination_req = req.pagination.into_domain();

        let coupons = self
            .store
            .list_applied_coupons_by_coupon_id(
                tenant_id,
                CouponId::from_proto(req.coupon_local_id)?,
                pagination_req,
            )
            .await
            .map_err(Into::<CouponApiError>::into)?;

        let response = ListAppliedCouponResponse {
            pagination_meta: req.pagination.into_response(
                coupons.total_pages,
                coupons.total_results,
                coupons.total_is_lower_bound,
            ),
            applied_coupons: coupons
                .items
                .into_iter()
                .map(|x| AppliedCouponForDisplayWrapper::from(x).0)
                .collect(),
        };

        Ok(Response::new(response))
    }

    #[tracing::instrument(skip_all)]
    async fn create_coupon(
        &self,
        request: Request<CreateCouponRequest>,
    ) -> Result<Response<CreateCouponResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;

        let req = request.into_inner();

        let (terms, fixed_amounts) = match req.terms {
            Some(create_coupon_request::Terms::Discount(discount)) => (
                CouponTerms::Discount(mapping::coupons::discount::to_domain(Some(
                    discount.clone(),
                ))?),
                mapping::coupons::discount::fixed_amounts_to_domain(Some(&discount))?,
            ),
            Some(create_coupon_request::Terms::OfferId(id)) => (
                CouponTerms::Offer(OfferId::from_proto(&id)?),
                Default::default(),
            ),
            None => {
                return Err(Status::invalid_argument(
                    "a coupon gives a discount or a catalog offer",
                ));
            }
        };
        // Counted in invoices, 3 would discount 3 years of an annual option: once, or months.
        if req.recurring_value.is_some_and(|invoices| invoices > 1) {
            return Err(Status::invalid_argument(
                "a coupon discounts once, for months or forever",
            ));
        }
        let plan_ids = req
            .plan_ids
            .into_iter()
            .map(|id| PlanId::from_proto(&id))
            .collect::<Result<Vec<_>, _>>()?;
        let options = domain::coupons::CouponOptions {
            add_on_ids: add_on_ids_from_proto(req.add_on_ids)?,
            eligibility: req.eligibility.map(crate::eligibility::from_proto),
            valid_from: NaiveDateTime::from_proto_opt(req.valid_from.filter(|v| !v.is_empty()))?,
            fixed_amounts,
            duration_months: req.duration_months,
            charges: req
                .charges
                .map(mapping::coupons::charges::to_domain)
                .transpose()?
                .unwrap_or_default(),
        };

        let new = domain::coupons::CouponNew {
            code: req.code,
            description: req.description,
            terms,
            expires_at: NaiveDateTime::from_proto_opt(req.expires_at)?,
            redemption_limit: req.redemption_limit,
            tenant_id,
            recurring_value: req.recurring_value,
            reusable: req.reusable,
            plan_ids,
        };

        let added = self
            .store
            .create_coupon_with_terms(actor, new, options)
            .await
            .map_err(Into::<CouponApiError>::into)?;

        Ok(Response::new(CreateCouponResponse {
            coupon: Some(self.coupon_to_proto(tenant_id, added).await?),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn remove_coupon(
        &self,
        request: Request<RemoveCouponRequest>,
    ) -> Result<Response<RemoveCouponResponse>, Status> {
        let tenant_id = request.tenant()?;

        let req = request.into_inner();

        let id = CouponId::from_proto(&req.coupon_id)?;

        self.store
            .delete_coupon(tenant_id, id)
            .await
            .map_err(Into::<CouponApiError>::into)?;

        Ok(Response::new(RemoveCouponResponse {}))
    }

    #[tracing::instrument(skip_all)]
    async fn edit_coupon(
        &self,
        request: Request<EditCouponRequest>,
    ) -> Result<Response<EditCouponResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;

        let req = request.into_inner();
        let coupon_id = CouponId::from_proto(&req.coupon_id)?;

        let (discount, fixed_amounts, offer_id) = match req.terms {
            Some(edit_coupon_request::Terms::Discount(discount)) => (
                Some(mapping::coupons::discount::to_domain(Some(
                    discount.clone(),
                ))?),
                Some(mapping::coupons::discount::fixed_amounts_to_domain(Some(
                    &discount,
                ))?),
                None,
            ),
            Some(edit_coupon_request::Terms::OfferId(id)) => {
                (None, None, Some(OfferId::from_proto(&id)?))
            }
            None => (None, None, None),
        };

        let plan_ids = req
            .plan_ids
            .into_iter()
            .map(|id| PlanId::from_proto(&id))
            .collect::<Result<Vec<_>, _>>()?;

        let duration_months = match (req.clear_duration_months, req.duration_months) {
            (true, Some(_)) => {
                return Err(Status::invalid_argument(
                    "a coupon lasts forever or a number of months, not both",
                ));
            }
            (true, None) => Some(None),
            (false, months) => months.map(Some),
        };

        let patch = domain::coupons::CouponPatch {
            id: coupon_id,
            tenant_id,
            description: Some(req.description),
            discount,
            plan_ids: Some(plan_ids),
            add_on_ids: Some(add_on_ids_from_proto(req.add_on_ids)?),
            eligibility: req
                .eligibility
                .map(|rule| Some(crate::eligibility::from_proto(rule))),
            valid_from: moment_patch(req.valid_from)?,
            expires_at: moment_patch(req.expires_at)?,
            fixed_amounts,
            duration_months,
            offer_id,
            charges: req
                .charges
                .map(mapping::coupons::charges::to_domain)
                .transpose()?,
        };

        let updated = self
            .store
            .update_coupon(actor, patch)
            .await
            .map_err(|report| {
                if OfferRefusal::of(&report).is_some() {
                    store_status(report)
                } else {
                    CouponApiError::from(report).into()
                }
            })?;

        Ok(Response::new(EditCouponResponse {
            coupon: Some(self.coupon_to_proto(tenant_id, updated).await?),
        }))
    }

    async fn update_coupon_status(
        &self,
        request: Request<UpdateCouponStatusRequest>,
    ) -> Result<Response<UpdateCouponStatusResponse>, Status> {
        let tenant_id = request.tenant()?;
        let actor = request.actor_typed()?;

        let req = request.into_inner();

        let id = CouponId::from_proto(&req.coupon_id)?;

        let (archived_at, disabled) = match req.action() {
            CouponAction::Archive => {
                let now = common_clock::now().naive_utc();
                (Some(Some(now)), None)
            }
            CouponAction::Disable => (None, Some(true)),
            CouponAction::Enable => (Some(None), Some(false)),
        };

        let patch = domain::coupons::CouponStatusPatch {
            id,
            tenant_id,
            archived_at,
            disabled,
        };

        let updated = self
            .store
            .update_coupon_status(actor, patch)
            .await
            .map_err(Into::<CouponApiError>::into)?;

        Ok(Response::new(UpdateCouponStatusResponse {
            coupon: Some(self.coupon_to_proto(tenant_id, updated).await?),
        }))
    }

    #[tracing::instrument(skip_all)]
    async fn check_coupon_code(
        &self,
        request: Request<CheckCouponCodeRequest>,
    ) -> Result<Response<CheckCouponCodeResponse>, Status> {
        let tenant_id = request.tenant()?;
        let req = request.into_inner();

        let checked = match SubscriptionId::from_proto_opt(req.subscription_id)? {
            Some(subscription_id) => self
                .services
                .check_redeem_now(tenant_id, subscription_id, CodeAsk::Code(&req.code))
                .await
                .map_err(store_status)?,
            None => {
                let version = match PlanVersionId::from_proto_opt(req.plan_version_id)? {
                    Some(id) => Some(
                        self.store
                            .get_plan_version_by_id(id, tenant_id)
                            .await
                            .map_err(store_status)?,
                    ),
                    None => None,
                };
                let customer = CustomerId::from_proto_opt(req.customer_id)?;
                // As a creation bills: the customer's currency before the plan's.
                let currency = match req.currency.filter(|currency| !currency.is_empty()) {
                    Some(currency) => Some(currency),
                    None => match customer {
                        Some(id) => {
                            self.store
                                .find_customer_by_id(id, tenant_id)
                                .await
                                .map_err(store_status)?
                                .currency
                        }
                        None => None,
                    }
                    .or_else(|| version.as_ref().map(|v| v.currency.clone())),
                };
                let add_on_ids = add_on_ids_from_proto(req.add_on_ids)?;
                let ctx = CodeContext {
                    tenant_id,
                    customer,
                    plan: version.map(|v| (v.plan_id, v.id)),
                    add_on_ids: &add_on_ids,
                    currency: currency.as_deref(),
                    at: common_clock::now(),
                    use_: CodeUse::Preview,
                };
                self.services
                    .check_coupon_code(tenant_id, CodeAsk::Code(&req.code), ctx)
                    .await
                    .map_err(store_status)?
            }
        };

        let response = match checked {
            Ok(checked) => {
                let offer = if checked.coupon.shape() == CouponShape::Offer {
                    let used_by = self
                        .services
                        .offers_used_by(tenant_id, &[checked.offer.id])
                        .await
                        .map_err(store_status)?
                        .remove(&checked.offer.id)
                        .unwrap_or_default();
                    Some(crate::offers::mapping::offer_to_proto(
                        checked.offer,
                        used_by,
                    ))
                } else {
                    None
                };
                CheckCouponCodeResponse {
                    valid: true,
                    coupon: Some(self.coupon_to_proto(tenant_id, checked.coupon).await?),
                    offer,
                    refusal: None,
                }
            }
            Err(refused) => CheckCouponCodeResponse {
                valid: false,
                coupon: match refused.coupon {
                    Some(coupon) => Some(self.coupon_to_proto(tenant_id, *coupon).await?),
                    None => None,
                },
                offer: None,
                refusal: Some(check_coupon_code_response::Refusal {
                    code: refused.refusal.field_code().to_owned(),
                    reason: refused.refusal.reason().map(str::to_owned),
                    message: refused.message,
                }),
            },
        };
        Ok(Response::new(response))
    }
}

fn add_on_ids_from_proto(ids: Vec<String>) -> Result<Vec<AddOnId>, Status> {
    ids.iter().map(AddOnId::from_proto).collect()
}

/// Unset leaves the moment as it is; an empty one clears it.
fn moment_patch(value: Option<String>) -> Result<Option<Option<NaiveDateTime>>, Status> {
    match value {
        None => Ok(None),
        Some(value) if value.is_empty() => Ok(Some(None)),
        Some(value) => NaiveDateTime::from_proto_opt(Some(value)).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::moment_patch;
    use chrono::NaiveDate;
    use common_domain::timezone::UtcDay;

    #[test]
    fn a_moment_with_a_zone_is_stored_as_its_utc_time() {
        let midnight = NaiveDate::from_ymd_opt(2026, 12, 1)
            .unwrap()
            .utc_and_hms_opt(0, 0, 0)
            .unwrap();
        for sent in [
            "2026-12-01T00:00:00Z",
            "2026-12-01T02:00:00+02:00",
            "2026-12-01T00:00:00",
        ] {
            assert_eq!(
                moment_patch(Some(sent.to_string())).unwrap(),
                Some(Some(midnight))
            );
        }
        assert_eq!(moment_patch(Some(String::new())).unwrap(), Some(None));
        assert_eq!(moment_patch(None).unwrap(), None);
    }
}
