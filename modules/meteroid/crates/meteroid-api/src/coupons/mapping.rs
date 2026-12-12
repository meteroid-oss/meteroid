pub mod applied {
    use meteroid_app::conversions::{AsProtoOpt, ProtoConv};
    use meteroid_domain as domain;
    use meteroid_grpc::meteroid::api::coupons::v1 as server;

    pub struct AppliedCouponForDisplayWrapper(pub server::AppliedCouponForDisplay);
    impl From<domain::AppliedCouponForDisplay> for AppliedCouponForDisplayWrapper {
        fn from(value: domain::AppliedCouponForDisplay) -> Self {
            Self(server::AppliedCouponForDisplay {
                id: value.id.as_proto(),
                coupon_id: value.coupon_id.as_proto(),
                customer_name: value.customer_name,
                customer_local_id: value.customer_id.as_proto(),
                customer_id: value.customer_id.as_proto(),
                subscription_id: value.subscription_id.as_proto(),
                plan_name: value.plan_name,
                plan_local_id: value.plan_id.as_proto(),
                plan_version: value.plan_version,
                is_active: value.is_active,
                applied_amount: value.applied_amount.as_proto(),
                applied_count: value.applied_count,
                last_applied_at: value.last_applied_at.as_proto(),
                created_at: value.created_at.as_proto(),
            })
        }
    }
}
pub mod coupons {
    use std::collections::HashMap;

    use common_domain::ids::OfferId;
    use meteroid_app::conversions::{AsProtoOpt, ProtoConv};
    use meteroid_domain as domain;
    use meteroid_domain::coupons::CouponShape;
    use meteroid_domain::offers::OfferKeys;
    use meteroid_grpc::meteroid::api::coupons::v1 as server;
    use meteroid_grpc::meteroid::api::offers::v1::OfferRef;

    pub struct CouponWrapper(pub server::Coupon);
    impl From<domain::coupons::Coupon> for CouponWrapper {
        fn from(value: domain::coupons::Coupon) -> Self {
            Self(coupon_to_proto(value, &HashMap::new()))
        }
    }

    /// `offer_keys`: the codes and names of the catalog offers coupons giving one give.
    pub fn coupon_to_proto(
        value: domain::coupons::Coupon,
        offer_keys: &HashMap<OfferId, OfferKeys>,
    ) -> server::Coupon {
        let offer = value
            .offer_id
            .filter(|_| value.shape() == CouponShape::Offer)
            .map(|id| {
                let keys = offer_keys.get(&id);
                OfferRef {
                    id: id.as_proto(),
                    name: keys.map(|k| k.name.clone()).unwrap_or_default(),
                    code: keys.map_or_else(|| id.as_proto(), |k| k.code.clone()),
                }
            });
        let mut coupon_discount = value.discount.as_ref().map(discount::to_server);
        let amounts = || {
            value
                .fixed_amounts
                .iter()
                .map(
                    |(currency, amount)| server::coupon_discount::CurrencyAmount {
                        currency: currency.clone(),
                        amount: amount.as_proto(),
                    },
                )
                .collect()
        };
        match coupon_discount
            .as_mut()
            .and_then(|discount| discount.discount_type.as_mut())
        {
            Some(server::coupon_discount::DiscountType::Fixed(fixed)) => fixed.amounts = amounts(),
            Some(server::coupon_discount::DiscountType::Credit(credit)) => {
                credit.amounts = amounts();
            }
            _ => {}
        }
        server::Coupon {
            id: value.id.as_proto(),
            local_id: value.id.as_proto(), //todo remove me
            description: value.description,
            code: value.code,
            discount: coupon_discount,
            expires_at: value.expires_at.as_proto(),
            redemption_limit: value.redemption_limit,
            created_at: value.created_at.as_proto(),
            disabled: value.disabled,
            last_redemption_at: value.last_redemption_at.as_proto(),
            redemption_count: value.redemption_count as u32,
            archived_at: value.archived_at.as_proto(),
            recurring_value: value.recurring_value,
            reusable: value.reusable,
            plan_ids: value.plan_ids.into_iter().map(|id| id.as_proto()).collect(),
            add_on_ids: value
                .add_on_ids
                .into_iter()
                .map(|id| id.as_proto())
                .collect(),
            eligibility: value.eligibility.map(crate::eligibility::to_proto),
            valid_from: value.valid_from.as_proto(),
            duration_months: value.duration_months,
            offer,
            charges: charges::to_server(&value.charges),
        }
    }

    /// The catalog offer of each coupon giving one, to name them.
    pub fn offer_ids<'a>(
        coupons: impl IntoIterator<Item = &'a domain::coupons::Coupon>,
    ) -> Vec<OfferId> {
        coupons
            .into_iter()
            .filter(|coupon| coupon.shape() == CouponShape::Offer)
            .filter_map(|coupon| coupon.offer_id)
            .collect()
    }

    pub fn to_server(value: domain::coupons::Coupon) -> server::Coupon {
        CouponWrapper::from(value).0
    }

    pub mod charges {
        use common_domain::ids::ProductId;
        use meteroid_domain::ChargeKind;
        use meteroid_domain::coupons::CouponCharges;
        use meteroid_grpc::meteroid::api::coupons::v1 as server;
        use server::coupon_charges::{Kinds, Products, Scope};
        use tonic::Status;

        fn kind_to_server(kind: ChargeKind) -> server::ChargeKind {
            match kind {
                ChargeKind::Fixed => server::ChargeKind::Fixed,
                ChargeKind::Seats => server::ChargeKind::Seats,
                ChargeKind::Usage => server::ChargeKind::Usage,
                ChargeKind::Credit => server::ChargeKind::Credit,
            }
        }

        fn kind_from_server(kind: i32) -> Result<ChargeKind, Status> {
            match server::ChargeKind::try_from(kind) {
                Ok(server::ChargeKind::Fixed) => Ok(ChargeKind::Fixed),
                Ok(server::ChargeKind::Seats) => Ok(ChargeKind::Seats),
                Ok(server::ChargeKind::Usage) => Ok(ChargeKind::Usage),
                Ok(server::ChargeKind::Credit) => Ok(ChargeKind::Credit),
                _ => Err(Status::invalid_argument("unknown charge kind")),
            }
        }

        pub fn to_server(value: &CouponCharges) -> Option<server::CouponCharges> {
            let scope = match value {
                CouponCharges::All => return None,
                CouponCharges::Kinds(kinds) => Scope::Kinds(Kinds {
                    kinds: kinds
                        .iter()
                        .map(|kind| kind_to_server(*kind) as i32)
                        .collect(),
                }),
                CouponCharges::Products(products) => Scope::Products(Products {
                    product_ids: products.iter().map(|id| id.as_proto()).collect(),
                }),
            };
            Some(server::CouponCharges { scope: Some(scope) })
        }

        pub fn to_domain(value: server::CouponCharges) -> Result<CouponCharges, Status> {
            Ok(match value.scope {
                None => CouponCharges::All,
                Some(Scope::Kinds(kinds)) => CouponCharges::Kinds(
                    kinds
                        .kinds
                        .into_iter()
                        .map(kind_from_server)
                        .collect::<Result<_, _>>()?,
                ),
                Some(Scope::Products(products)) => CouponCharges::Products(
                    products
                        .product_ids
                        .iter()
                        .map(ProductId::from_proto)
                        .collect::<Result<_, _>>()?,
                ),
            }
            .normalized())
        }
    }

    pub mod filter {
        use meteroid_domain::coupons::CouponFilter;
        use meteroid_grpc::meteroid::api::coupons::v1::list_coupon_request::CouponFilter as ServerCouponFilter;

        pub fn from_server(value: ServerCouponFilter) -> CouponFilter {
            match value {
                ServerCouponFilter::All => CouponFilter::ALL,
                ServerCouponFilter::Active => CouponFilter::ACTIVE,
                ServerCouponFilter::Inactive => CouponFilter::INACTIVE,
                ServerCouponFilter::Archived => CouponFilter::ARCHIVED,
            }
        }
    }

    pub mod discount {
        use meteroid_app::conversions::ProtoConv;
        use meteroid_domain as domain;
        use meteroid_grpc::meteroid::api::coupons::v1 as server;
        use rust_decimal::Decimal;
        use tonic::Status;

        pub fn to_server(value: &domain::coupons::CouponDiscount) -> server::CouponDiscount {
            match value {
                domain::coupons::CouponDiscount::Percentage(value) => server::CouponDiscount {
                    discount_type: Some(server::coupon_discount::DiscountType::Percentage(
                        server::coupon_discount::PercentageDiscount {
                            percentage: value.as_proto(),
                        },
                    )),
                },
                domain::coupons::CouponDiscount::Fixed { currency, amount } => {
                    server::CouponDiscount {
                        discount_type: Some(server::coupon_discount::DiscountType::Fixed(
                            server::coupon_discount::FixedDiscount {
                                currency: currency.clone(),
                                amount: amount.as_proto(),
                                amounts: vec![],
                            },
                        )),
                    }
                }
                domain::coupons::CouponDiscount::Credit {
                    currency,
                    amount,
                    expires_in_days,
                    scope,
                } => server::CouponDiscount {
                    discount_type: Some(server::coupon_discount::DiscountType::Credit(
                        server::coupon_discount::CreditDiscount {
                            currency: currency.clone(),
                            amount: amount.as_proto(),
                            expires_in_days: *expires_in_days,
                            scope: match scope {
                                domain::coupons::CouponCreditScope::Customer => {
                                    server::coupon_discount::CreditScope::Customer
                                }
                                domain::coupons::CouponCreditScope::Subscription => {
                                    server::coupon_discount::CreditScope::Subscription
                                }
                            }
                            .into(),
                            amounts: vec![],
                        },
                    )),
                },
            }
        }

        /// A fixed discount's or credit's amounts in currencies other than its own; one repeating
        /// its own amount is dropped.
        pub fn fixed_amounts_to_domain(
            value: Option<&server::CouponDiscount>,
        ) -> Result<std::collections::BTreeMap<String, Decimal>, Status> {
            let mut amounts = std::collections::BTreeMap::new();
            let (own_currency, own_amount, entries) =
                match value.and_then(|x| x.discount_type.as_ref()) {
                    Some(server::coupon_discount::DiscountType::Fixed(fixed)) => {
                        (&fixed.currency, &fixed.amount, &fixed.amounts)
                    }
                    Some(server::coupon_discount::DiscountType::Credit(credit)) => {
                        (&credit.currency, &credit.amount, &credit.amounts)
                    }
                    _ => return Ok(amounts),
                };
            let own = Decimal::from_proto_ref(own_amount)?;
            for entry in entries {
                let amount = Decimal::from_proto_ref(&entry.amount)?;
                if entry.currency == *own_currency && amount == own {
                    continue;
                }
                if amounts.insert(entry.currency.clone(), amount).is_some() {
                    return Err(Status::invalid_argument(format!(
                        "{} is given more than one amount",
                        entry.currency
                    )));
                }
            }
            Ok(amounts)
        }

        pub fn to_domain(
            value: Option<server::CouponDiscount>,
        ) -> Result<domain::coupons::CouponDiscount, Status> {
            match value.as_ref().and_then(|x| x.discount_type.as_ref()) {
                Some(server::coupon_discount::DiscountType::Percentage(value)) => {
                    Ok(domain::coupons::CouponDiscount::Percentage(
                        Decimal::from_proto_ref(&value.percentage)?,
                    ))
                }
                Some(server::coupon_discount::DiscountType::Fixed(value)) => {
                    Ok(domain::coupons::CouponDiscount::Fixed {
                        currency: value.currency.clone(),
                        amount: Decimal::from_proto_ref(&value.amount)?,
                    })
                }
                Some(server::coupon_discount::DiscountType::Credit(value)) => {
                    Ok(domain::coupons::CouponDiscount::Credit {
                        currency: value.currency.clone(),
                        amount: Decimal::from_proto_ref(&value.amount)?,
                        expires_in_days: value.expires_in_days,
                        scope: match value.scope() {
                            server::coupon_discount::CreditScope::Unspecified
                            | server::coupon_discount::CreditScope::Customer => {
                                domain::coupons::CouponCreditScope::Customer
                            }
                            server::coupon_discount::CreditScope::Subscription => {
                                domain::coupons::CouponCreditScope::Subscription
                            }
                        },
                    })
                }
                None => Err(Status::invalid_argument("discount_type is missing")),
            }
        }
    }
}
