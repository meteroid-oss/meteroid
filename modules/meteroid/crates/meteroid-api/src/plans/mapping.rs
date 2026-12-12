pub mod plans {
    use meteroid_app::conversions::ProtoConv;
    use meteroid_domain as domain;
    use meteroid_domain::enums::{PlanStatusEnum, PlanTypeEnum};
    use meteroid_domain::plan_minimums::{MinimumScope, PlanMinimum};
    use meteroid_grpc::meteroid::api::plans::v1::minimum_commitment::Scope as MinScope;
    use meteroid_grpc::meteroid::api::plans::v1::minimum_commitment::scope::{
        Kind as MinScopeKind, Products as MinScopeProducts,
    };
    use meteroid_grpc::meteroid::api::plans::v1::plan_overview::ActiveVersionInfo;
    use meteroid_grpc::meteroid::api::plans::v1::{
        CreditCap, CreditExhaustedRule, MinimumCommitment, Plan, PlanBillingConfiguration,
        PlanStatus, PlanType, PlanVersion, PlanWithVersion, credit_exhausted_rule,
    };
    use meteroid_grpc::meteroid::api::plans::v1::{
        ListPlanVersion, PlanOption, PlanOverview, PricedOption,
        plan_billing_configuration as billing_config_grpc,
    };

    pub fn plan_option_to_proto(option: &domain::plan_options::PlanOption) -> PlanOption {
        PlanOption {
            id: option.id.as_proto(),
            name: option.name.clone(),
            alias: option.alias.clone(),
            position: option.position,
            hidden: option.hidden,
        }
    }

    /// An option asked by an integrator: its id when the text parses as one, else its alias.
    /// Blank or unset: none asked (the default option).
    pub fn option_ref_from_proto(
        value: Option<String>,
    ) -> Option<domain::plan_options::PlanOptionRef> {
        use domain::plan_options::PlanOptionRef;
        let value = value?.trim().to_string();
        if value.is_empty() {
            return None;
        }
        Some(
            match value.parse::<common_domain::ids::AliasOr<common_domain::ids::PlanOptionId>>() {
                Ok(common_domain::ids::AliasOr::Id(id)) => PlanOptionRef::Id(id),
                _ => PlanOptionRef::Alias(value),
            },
        )
    }

    pub fn minimum_commitment_to_proto(min: &PlanMinimum) -> MinimumCommitment {
        build_minimum_commitment_proto(min.amount_subunit, &min.scope)
    }

    pub fn subscription_minimum_to_proto(
        min: &meteroid_domain::SubscriptionMinimum,
    ) -> MinimumCommitment {
        build_minimum_commitment_proto(min.amount_subunit, &min.scope)
    }

    pub fn quote_minimum_to_proto(min: &meteroid_domain::QuoteMinimum) -> MinimumCommitment {
        let mut proto = build_minimum_commitment_proto(min.amount_subunit, &min.scope);
        // Surface unresolved new-product-extra names so a draft quote round-trips them (display
        // and re-editing). They resolve to product ids only at conversion.
        if !min.pending_extra_product_names.is_empty()
            && let Some(scope) = proto.scope.as_mut()
            && let Some(MinScopeKind::Products(p)) = scope.kind.as_mut()
        {
            p.pending_extra_product_names = min.pending_extra_product_names.clone();
        }
        proto
    }

    fn build_minimum_commitment_proto(
        amount_subunit: i64,
        scope: &MinimumScope,
    ) -> MinimumCommitment {
        let kind = match scope {
            MinimumScope::AllComponents => MinScopeKind::AllComponents(
                meteroid_grpc::meteroid::api::plans::v1::minimum_commitment::scope::AllComponents {},
            ),
            MinimumScope::Products(ids) => MinScopeKind::Products(MinScopeProducts {
                product_ids: ids.iter().map(|id| id.as_proto()).collect(),
                // Read/response path: resolved ids only, no unresolved create-time names.
                pending_extra_product_names: vec![],
            }),
        };
        MinimumCommitment {
            amount_subunit,
            scope: Some(MinScope { kind: Some(kind) }),
        }
    }

    pub fn minimum_commitment_from_proto(
        proto: MinimumCommitment,
    ) -> Result<(i64, MinimumScope), String> {
        if proto.amount_subunit <= 0 {
            return Err(format!(
                "amount_subunit must be > 0 (got {})",
                proto.amount_subunit
            ));
        }
        let scope_kind = proto
            .scope
            .and_then(|s| s.kind)
            .ok_or_else(|| "scope is required".to_string())?;
        let scope = match scope_kind {
            MinScopeKind::AllComponents(_) => MinimumScope::AllComponents,
            MinScopeKind::Products(p) => {
                let ids = p
                    .product_ids
                    .iter()
                    .map(common_domain::ids::ProductId::from_proto)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| format!("Invalid product id: {}", e))?;
                MinimumScope::Products(ids)
            }
        };
        Ok((proto.amount_subunit, scope))
    }

    /// Like [`minimum_commitment_from_proto`], but for the subscription create path: it preserves
    /// names of inline new-product extras (`pending_extra_product_names`) so they can be resolved
    /// to freshly-minted product ids inside the create transaction.
    pub fn create_minimum_from_proto(
        proto: MinimumCommitment,
    ) -> Result<(i64, domain::plan_minimums::CreateMinimumScope), String> {
        use domain::plan_minimums::CreateMinimumScope;
        if proto.amount_subunit <= 0 {
            return Err(format!(
                "amount_subunit must be > 0 (got {})",
                proto.amount_subunit
            ));
        }
        let scope_kind = proto
            .scope
            .and_then(|s| s.kind)
            .ok_or_else(|| "scope is required".to_string())?;
        let scope = match scope_kind {
            MinScopeKind::AllComponents(_) => CreateMinimumScope::AllComponents,
            MinScopeKind::Products(p) => {
                let product_ids = p
                    .product_ids
                    .iter()
                    .map(common_domain::ids::ProductId::from_proto)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| format!("Invalid product id: {}", e))?;
                CreateMinimumScope::Products {
                    product_ids,
                    extra_product_names: p.pending_extra_product_names,
                }
            }
        };
        Ok((proto.amount_subunit, scope))
    }

    pub struct PlanWithVersionWrapper(pub PlanWithVersion);

    pub struct PlanVersionWrapper(pub PlanVersion);

    pub struct PlanTypeWrapper(pub PlanType);

    pub struct PlanStatusWrapper(pub PlanStatus);

    pub struct ListPlanVersionWrapper(pub ListPlanVersion);

    pub struct PlanOverviewWrapper(pub PlanOverview);

    impl From<domain::PlanVersion> for ListPlanVersionWrapper {
        fn from(value: domain::PlanVersion) -> Self {
            Self(ListPlanVersion {
                id: value.id.as_proto(),
                is_draft: value.is_draft_version,
                version: value.version as u32,
                currency: value.currency,
                created_at: value.created_at.as_proto(),
            })
        }
    }

    impl From<domain::PlanVersion> for PlanVersionWrapper {
        fn from(value: domain::PlanVersion) -> Self {
            fn billing_config(version: &domain::PlanVersion) -> Option<PlanBillingConfiguration> {
                Some(PlanBillingConfiguration {
                    billing_cycles: Some(match version.billing_cycles {
                        Some(count) => {
                            billing_config_grpc::BillingCycles::Fixed(billing_config_grpc::Fixed {
                                count: count as u32,
                            })
                        }
                        None => billing_config_grpc::BillingCycles::Forever(
                            billing_config_grpc::Forever {},
                        ),
                    }),
                    net_terms: version.net_terms as u32,
                    service_period_start: Some(match version.period_start_day {
                        Some(day) => billing_config_grpc::ServicePeriodStart::DayOfMonth(
                            billing_config_grpc::DayOfMonth {
                                day_of_month: day as u32,
                            },
                        ),
                        None => billing_config_grpc::ServicePeriodStart::SubscriptionAnniversary(
                            billing_config_grpc::SubscriptionAnniversary {},
                        ),
                    }),
                })
            }
            let minimum_commitment = value.minimum.as_ref().map(minimum_commitment_to_proto);
            Self(PlanVersion {
                id: value.id.as_proto(),
                version: value.version as u32,
                is_draft: value.is_draft_version,
                billing_config: billing_config(&value),
                currency: value.currency,
                net_terms: value.net_terms,
                period_start_day: value.period_start_day.map(i32::from),
                uses_product_pricing: value.uses_product_pricing,
                minimum_commitment,
                tax_inclusive: value.tax_inclusive,
                created_at: value.created_at.as_proto(),
                credit_exhausted_rule: value
                    .credit_exhausted_rule
                    .as_ref()
                    .map(credit_exhausted_rule_to_proto),
                options: value.options.iter().map(plan_option_to_proto).collect(),
            })
        }
    }

    pub fn credit_exhausted_rule_to_proto(
        rule: &domain::credit_exhausted::CreditExhaustedRule,
    ) -> CreditExhaustedRule {
        use domain::credit_exhausted::CreditExhaustedRule as Rule;
        let (kind, caps) = match rule {
            Rule::Invoice => (credit_exhausted_rule::Kind::Invoice, Vec::new()),
            Rule::Pause => (credit_exhausted_rule::Kind::Pause, Vec::new()),
            Rule::InvoiceUpTo { caps } => (
                credit_exhausted_rule::Kind::InvoiceUpTo,
                caps.iter()
                    .map(|(denomination, amount)| CreditCap {
                        denomination: denomination.clone(),
                        amount: *amount,
                    })
                    .collect(),
            ),
        };
        CreditExhaustedRule {
            kind: kind.into(),
            caps,
        }
    }

    pub fn credit_exhausted_rule_from_proto(
        rule: CreditExhaustedRule,
    ) -> Result<domain::credit_exhausted::CreditExhaustedRule, tonic::Status> {
        use domain::credit_exhausted::CreditExhaustedRule as Rule;
        let rule = match rule.kind() {
            credit_exhausted_rule::Kind::Invoice => Rule::Invoice,
            credit_exhausted_rule::Kind::Pause => Rule::Pause,
            credit_exhausted_rule::Kind::InvoiceUpTo => Rule::InvoiceUpTo {
                caps: rule
                    .caps
                    .into_iter()
                    .map(|cap| (cap.denomination, cap.amount))
                    .collect(),
            },
        };
        rule.validated()
            .map_err(|error| tonic::Status::invalid_argument(error.to_string()))
    }

    pub fn plan_to_proto(plan: domain::Plan) -> Plan {
        Plan {
            id: plan.id.as_proto(),
            local_id: plan.id.as_proto(),
            name: plan.name,
            description: plan.description,
            plan_type: PlanTypeWrapper::from(plan.plan_type).0 as i32,
            plan_status: PlanStatusWrapper::from(plan.status).0 as i32,
            active_version_id: plan.active_version_id.map(|x| x.as_proto()),
            draft_version_id: plan.draft_version_id.map(|x| x.as_proto()),
            self_service_rank: plan.self_service_rank,
            issues_license: plan.issues_license,
            eligibility: plan.eligibility.map(crate::eligibility::to_proto),
            sold_for_resource_type_id: plan.sold_for_resource_type_id.map(|x| x.as_proto()),
            code: plan.code,
        }
    }

    impl From<domain::FullPlan> for PlanWithVersionWrapper {
        fn from(value: domain::FullPlan) -> Self {
            Self(PlanWithVersion {
                plan: Some(plan_to_proto(value.plan)),
                version: Some(PlanVersionWrapper::from(value.version).0),
                trial: None,
                bills_nothing: false,
            })
        }
    }

    impl From<domain::PlanWithVersion> for PlanWithVersionWrapper {
        fn from(value: domain::PlanWithVersion) -> Self {
            Self(PlanWithVersion {
                plan: Some(plan_to_proto(value.plan)),
                version: value.version.map(|v| PlanVersionWrapper::from(v).0),
                trial: None,
                bills_nothing: false,
            })
        }
    }

    impl From<PlanTypeWrapper> for PlanTypeEnum {
        fn from(val: PlanTypeWrapper) -> Self {
            match val.0 {
                PlanType::Standard => PlanTypeEnum::Standard,
                PlanType::Free => PlanTypeEnum::Free,
                PlanType::Custom => PlanTypeEnum::Custom,
            }
        }
    }

    impl From<PlanTypeEnum> for PlanTypeWrapper {
        fn from(e: PlanTypeEnum) -> Self {
            Self(match e {
                PlanTypeEnum::Standard => PlanType::Standard,
                PlanTypeEnum::Free => PlanType::Free,
                PlanTypeEnum::Custom => PlanType::Custom,
            })
        }
    }

    impl From<PlanStatusWrapper> for PlanStatusEnum {
        fn from(val: PlanStatusWrapper) -> Self {
            match val.0 {
                PlanStatus::Draft => PlanStatusEnum::Draft,
                PlanStatus::Active => PlanStatusEnum::Active,
                PlanStatus::Archived => PlanStatusEnum::Archived,
                PlanStatus::Inactive => PlanStatusEnum::Inactive,
            }
        }
    }

    impl From<PlanStatusEnum> for PlanStatusWrapper {
        fn from(e: PlanStatusEnum) -> Self {
            Self(match e {
                PlanStatusEnum::Draft => PlanStatus::Draft,
                PlanStatusEnum::Active => PlanStatus::Active,
                PlanStatusEnum::Archived => PlanStatus::Archived,
                PlanStatusEnum::Inactive => PlanStatus::Inactive,
            })
        }
    }

    impl From<domain::PlanOverview> for PlanOverviewWrapper {
        fn from(value: domain::PlanOverview) -> Self {
            Self(PlanOverview {
                id: value.id.as_proto(),
                name: value.name,
                local_id: value.id.as_proto(), //todo remove me
                description: value.description,
                plan_type: PlanTypeWrapper::from(value.plan_type).0 as i32,
                plan_status: PlanStatusWrapper::from(value.status).0 as i32,
                product_family_name: value.product_family_name,
                product_family_local_id: value.product_family_id.as_proto(), // todo rename product_family_local_id
                created_at: value.created_at.as_proto(),
                has_draft_version: value.has_draft_version,
                active_version: value.active_version.map(|v| ActiveVersionInfo {
                    id: v.id.as_proto(),
                    version: v.version as u32,
                    subscription_count: value
                        .active_version_subscription_count
                        .map_or(0, |x| x as u32),
                }),
                subscription_count: value.subscription_count.map_or(0, |x| x as u32),
                self_service_rank: value.self_service_rank,
                issues_license: value.issues_license,
                priced_options: value
                    .priced_options
                    .into_iter()
                    .map(|priced| PricedOption {
                        currency: priced.currency,
                        option_id: priced.option_id.as_proto(),
                        amount: priced.amount.map(|amount| amount.to_string()),
                        period: priced.period.map(|period| {
                            crate::domain_mapping::billing_period::to_proto(period).into()
                        }),
                        has_usage: priced.has_usage,
                        from_lowest: priced.from_lowest,
                        unit: priced.unit.clone(),
                    })
                    .collect(),
                eligibility: value.eligibility.map(crate::eligibility::to_proto),
                options: value.options.iter().map(plan_option_to_proto).collect(),
                sales_led: value.pricing_sales_led,
                hide_price: value.pricing_hide_price,
                unlisted: value.pricing_unlisted,
                mrr: value.mrr.map(|mrr| mrr.to_string()),
                free: value.free,
                unpriced: value.unpriced,
                sold_for_resource_type_id: value.sold_for_resource_type_id.map(|id| id.as_proto()),
                trial: value.trial.map(plan_trial_to_proto),
            })
        }
    }

    pub fn at_end_to_proto(
        action: &domain::trials::TrialEndAction,
    ) -> meteroid_grpc::meteroid::api::plans::v1::TrialAtEnd {
        use domain::trials::TrialEndAction;
        use meteroid_grpc::meteroid::api::plans::v1::trial_at_end::Kind;
        let kind = match action {
            TrialEndAction::Convert => Kind::Convert,
            TrialEndAction::Manual => Kind::Manual,
            TrialEndAction::Cancel => Kind::Cancel,
            TrialEndAction::Fallback { .. } => Kind::Switch,
        };
        meteroid_grpc::meteroid::api::plans::v1::TrialAtEnd {
            kind: kind as i32,
            plan_version_id: action.fallback_version().map(|id| id.as_proto()),
            option: action.option().map(str::to_owned),
        }
    }

    pub fn at_end_from_proto(
        at_end: Option<meteroid_grpc::meteroid::api::plans::v1::TrialAtEnd>,
    ) -> Result<domain::trials::TrialEndAction, tonic::Status> {
        use domain::trials::TrialEndAction;
        use meteroid_grpc::meteroid::api::plans::v1::trial_at_end::Kind;
        let Some(at_end) = at_end else {
            return Ok(TrialEndAction::Convert);
        };
        Ok(
            match Kind::try_from(at_end.kind)
                .map_err(|_| tonic::Status::invalid_argument("unknown end action"))?
            {
                Kind::Convert => TrialEndAction::Convert,
                Kind::Manual => TrialEndAction::Manual,
                Kind::Cancel => TrialEndAction::Cancel,
                Kind::Switch => TrialEndAction::Fallback {
                    plan_version_id: switched_to(at_end.plan_version_id)?,
                    option: named_option(at_end.option),
                },
            },
        )
    }

    pub fn without_card_to_proto(
        without_card: &domain::trials::TrialWithoutCard,
    ) -> meteroid_grpc::meteroid::api::plans::v1::TrialWithoutCard {
        use domain::trials::TrialWithoutCard;
        use meteroid_grpc::meteroid::api::plans::v1::trial_without_card::Kind;
        let kind = match without_card {
            TrialWithoutCard::AwaitPayment => Kind::AwaitPayment,
            TrialWithoutCard::Cancel => Kind::Cancel,
            TrialWithoutCard::Switch { .. } => Kind::Switch,
            TrialWithoutCard::Convert => Kind::Convert,
        };
        meteroid_grpc::meteroid::api::plans::v1::TrialWithoutCard {
            kind: kind as i32,
            plan_version_id: without_card.plan_version_id().map(|id| id.as_proto()),
            option: without_card.option().map(str::to_owned),
        }
    }

    pub fn without_card_from_proto(
        without_card: Option<meteroid_grpc::meteroid::api::plans::v1::TrialWithoutCard>,
    ) -> Result<domain::trials::TrialWithoutCard, tonic::Status> {
        use domain::trials::TrialWithoutCard;
        use meteroid_grpc::meteroid::api::plans::v1::trial_without_card::Kind;
        let Some(without_card) = without_card else {
            return Ok(TrialWithoutCard::AwaitPayment);
        };
        Ok(
            match Kind::try_from(without_card.kind)
                .map_err(|_| tonic::Status::invalid_argument("unknown end without a card"))?
            {
                Kind::AwaitPayment => TrialWithoutCard::AwaitPayment,
                Kind::Cancel => TrialWithoutCard::Cancel,
                Kind::Switch => TrialWithoutCard::Switch {
                    plan_version_id: switched_to(without_card.plan_version_id)?,
                    option: named_option(without_card.option),
                },
                Kind::Convert => TrialWithoutCard::Convert,
            },
        )
    }

    /// An option alias as the store keeps it; blank is none.
    fn named_option(option: Option<String>) -> Option<String> {
        option
            .map(|alias| alias.trim().to_ascii_lowercase())
            .filter(|alias| !alias.is_empty())
    }

    fn switched_to(
        plan_version_id: Option<String>,
    ) -> Result<common_domain::ids::PlanVersionId, tonic::Status> {
        common_domain::ids::PlanVersionId::from_proto(
            plan_version_id.as_deref().ok_or_else(|| {
                tonic::Status::invalid_argument("a switch names its plan version")
            })?,
        )
    }

    pub fn trial_terms_to_proto(
        terms: domain::trials::TrialTerms,
    ) -> meteroid_grpc::meteroid::api::plans::v1::TrialTerms {
        meteroid_grpc::meteroid::api::plans::v1::TrialTerms {
            duration_days: terms.duration_days,
            trial_plan_id: terms.trial_plan_id.map(|id| id.as_proto()),
            card_required: terms.card_required.unwrap_or(true),
            at_end: Some(at_end_to_proto(
                &terms
                    .end_action
                    .unwrap_or(domain::trials::TrialEndAction::Convert),
            )),
            without_card: Some(without_card_to_proto(
                &terms.without_card.unwrap_or_default(),
            )),
        }
    }

    /// The plan editor writes every term; a trial is free (R-153).
    pub fn trial_terms_from_proto(
        terms: meteroid_grpc::meteroid::api::plans::v1::TrialTerms,
    ) -> Result<domain::trials::TrialTerms, tonic::Status> {
        Ok(domain::trials::TrialTerms {
            duration_days: terms.duration_days,
            free: true,
            trial_plan_id: common_domain::ids::PlanId::from_proto_opt(terms.trial_plan_id)?,
            card_required: Some(terms.card_required),
            end_action: Some(at_end_from_proto(terms.at_end)?),
            without_card: Some(without_card_from_proto(terms.without_card)?),
        })
    }

    pub fn trial_eligibility_to_proto(
        eligibility: domain::trials::TrialEligibility,
    ) -> meteroid_grpc::meteroid::api::plans::v1::TrialEligibility {
        use domain::trials::TrialEligibility;
        use meteroid_grpc::meteroid::api::plans::v1::TrialEligibility as Proto;
        match eligibility {
            TrialEligibility::None => Proto::None,
            TrialEligibility::Offer => Proto::Offer,
            TrialEligibility::Plan => Proto::Plan,
            TrialEligibility::ProductFamily => Proto::ProductFamily,
        }
    }

    pub fn plan_trial_to_proto(
        trial: domain::trials::PlanTrial,
    ) -> meteroid_grpc::meteroid::api::plans::v1::PlanTrial {
        meteroid_grpc::meteroid::api::plans::v1::PlanTrial {
            trial_offer_id: trial.offer.id.as_proto(),
            name: trial.offer.name.clone(),
            terms: Some(trial_terms_to_proto(trial.offer.terms())),
            plans_sharing: u32::try_from(trial.plans.len()).unwrap_or(u32::MAX),
            eligibility: trial_eligibility_to_proto(trial.offer.eligibility) as i32,
        }
    }

    // pub mod parameters {
    //     use meteroid_grpc::meteroid::api::plans::v1 as grpc;
    //
    //     use crate::pricecomponents::ext::PlanParameter;
    //
    //     pub fn to_grpc(param: PlanParameter) -> grpc::PlanParameter {
    //         let param = match param {
    //             PlanParameter::BillingPeriodTerm => grpc::plan_parameter::Param::BillingPeriodTerm(
    //                 grpc::plan_parameter::BillingPeriodTerm {},
    //             ),
    //             PlanParameter::CapacityThresholdValue {
    //                 capacity_values,
    //                 component_id,
    //             } => grpc::plan_parameter::Param::CapacityThresholdValue(
    //                 grpc::plan_parameter::CapacityThresholdValue {
    //                     component_id,
    //                     capacity_values,
    //                 },
    //             ),
    //             PlanParameter::CommittedSlot { component_id } => {
    //                 grpc::plan_parameter::Param::CommittedSlot(
    //                     grpc::plan_parameter::CommittedSlot { component_id },
    //                 )
    //             }
    //         };
    //
    //         grpc::PlanParameter { param: Some(param) }
    //     }
    // }
}
