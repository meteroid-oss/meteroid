use chrono::NaiveDateTime;
use diesel_models::plan_versions::PlanVersionRow;
use diesel_models::plan_versions::PlanVersionRowNew;
use diesel_models::plan_versions::PlanVersionRowOverview;
use diesel_models::plan_versions::PlanVersionRowPatch;
use diesel_models::plans::PlanFilters as PlanFiltersDb;
use diesel_models::plans::PlanRow;
use diesel_models::plans::PlanRowForSubscription;
use diesel_models::plans::PlanRowNew;
use diesel_models::plans::PlanRowOverview;
use diesel_models::plans::PlanRowPatch;
use diesel_models::plans::PlanVersionRowInfo;
use diesel_models::plans::PlanWithVersionRow;

use super::entitlements::Entitlement;
use super::enums::{BillingPeriodEnum, PlanStatusEnum, PlanTypeEnum};
use super::plan_options::PlanOption;
use common_domain::ids::{
    BaseId, PlanId, PlanOptionId, PlanVersionId, ProductFamilyId, ProductId, ResourceTypeId,
    TenantId,
};
use o2o::o2o;
use rust_decimal::Decimal;
use std::collections::HashMap;

use crate::ProductFamilyOverview;
use crate::credit_exhausted::CreditExhaustedRule;
use crate::price_components::{PriceComponent, PriceComponentNewInternal};
use crate::products::Product;

#[derive(Debug, Clone)]
pub enum PlanVersionFilter {
    Draft,
    Active,
    Version(i32),
}
impl From<PlanVersionFilter> for diesel_models::plan_versions::PlanVersionFilter {
    fn from(val: PlanVersionFilter) -> Self {
        match val {
            PlanVersionFilter::Draft => diesel_models::plan_versions::PlanVersionFilter::Draft,
            PlanVersionFilter::Active => diesel_models::plan_versions::PlanVersionFilter::Active,
            PlanVersionFilter::Version(v) => {
                diesel_models::plan_versions::PlanVersionFilter::Version(v)
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlanNew {
    pub name: String,
    pub description: Option<String>,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    pub plan_type: PlanTypeEnum,
    pub status: PlanStatusEnum,
    /// The resource type its subscriptions are for; `None` for the customer.
    pub sold_for_resource_type_id: Option<ResourceTypeId>,
}

impl PlanNew {
    pub fn into_raw(self, product_family_id: ProductFamilyId) -> PlanRowNew {
        PlanRowNew {
            id: PlanId::new(),
            name: self.name,
            description: self.description,
            tenant_id: self.tenant_id,
            product_family_id,
            plan_type: self.plan_type.into(),
            status: self.status.into(),
        }
    }
}

pub struct FullPlanNew {
    pub plan: PlanNew,
    pub version: PlanVersionNewInternal,
    pub price_components: Vec<PriceComponentNewInternal>,
}

#[derive(Debug, Clone)]
pub struct PlanVersionNewInternal {
    pub is_draft_version: bool,
    pub period_start_day: Option<i16>,
    pub net_terms: i32,
    pub currency: Option<String>,
    pub billing_cycles: Option<i32>,
    /// The plan's trial, live on every version, set with it: `None` leaves it, `Some(None)`
    /// removes it (R-153).
    pub trial: Option<Option<crate::trials::TrialTerms>>,
    pub entitlements: Vec<crate::entitlements::EntitlementSpec>,
    /// The version's amounts are quoted tax-included. See `PlanVersion::tax_inclusive`.
    pub tax_inclusive: bool,
    /// Unset leaves a draft to the default its components give when it is published.
    pub credit_exhausted_rule: Option<CreditExhaustedRule>,
}

#[derive(Debug, Clone)]
pub struct PlanVersionNew {
    pub plan_id: PlanId,
    pub version: i32,
    pub tenant_id: TenantId,
    pub internal: PlanVersionNewInternal,
}

impl PlanVersionNew {
    pub fn into_raw(self, tenant_currency: String) -> PlanVersionRowNew {
        let (credit_exhausted_rule, credit_exhausted_caps) = self
            .internal
            .credit_exhausted_rule
            .map(|rule| rule.to_row())
            .unzip();
        PlanVersionRowNew {
            id: PlanVersionId::new(),
            plan_id: self.plan_id,
            version: self.version,
            tenant_id: self.tenant_id,
            is_draft_version: self.internal.is_draft_version,
            period_start_day: self.internal.period_start_day,
            net_terms: self.internal.net_terms,
            currency: self.internal.currency.unwrap_or(tenant_currency),
            billing_cycles: self.internal.billing_cycles,
            uses_product_pricing: true,
            tax_inclusive: self.internal.tax_inclusive,
            credit_exhausted_rule,
            credit_exhausted_caps: credit_exhausted_caps.unwrap_or_else(|| serde_json::json!({})),
        }
    }
}

#[derive(Debug, Clone, PartialEq, o2o)]
#[from_owned(PlanRow)]
pub struct Plan {
    pub id: PlanId,
    /// Unique per tenant and immutable (ADR-0013).
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    pub created_at: NaiveDateTime,
    pub tenant_id: TenantId,
    pub product_family_id: ProductFamilyId,
    #[from(~.into())]
    pub plan_type: PlanTypeEnum,
    #[from(~.into())]
    pub status: PlanStatusEnum,
    pub active_version_id: Option<PlanVersionId>,
    pub draft_version_id: Option<PlanVersionId>,
    pub self_service_rank: Option<i32>,
    pub issues_license: bool,
    /// Who may see or get it; live, never versioned. `None`: anyone.
    #[from(crate::eligibility::Eligibility::from_row(~))]
    pub eligibility: Option<crate::eligibility::Eligibility>,
    /// Sold by contacting sales: on the pricing page, never offered self-serve.
    pub pricing_sales_led: bool,
    /// Filters the subscription wizard and drives warnings, never a block (§3.5).
    pub sold_for_resource_type_id: Option<ResourceTypeId>,
    /// Its trial: the offer it names, live on every version (R-153).
    pub trial_offer_id: Option<common_domain::ids::OfferId>,
}

#[derive(Debug, Clone, PartialEq, o2o)]
#[from_owned(PlanVersionRow)]
pub struct PlanVersion {
    pub id: PlanVersionId,
    pub is_draft_version: bool,
    pub plan_id: PlanId,
    pub version: i32,
    pub tenant_id: TenantId,
    pub period_start_day: Option<i16>,
    pub net_terms: i32,
    pub currency: String,
    pub billing_cycles: Option<i32>,
    pub created_at: NaiveDateTime,
    pub uses_product_pricing: bool,
    /// How this version's amounts read: tax-included ("9.99 incl. VAT") rather than net.
    /// It belongs with `currency` — both say what a number on the plan means. Subscriptions
    /// snapshot it at creation, so changing it here never re-reads what is already sold.
    pub tax_inclusive: bool,
    /// What usage does once the credit it draws on runs out. Unset on a draft whose rule was not
    /// chosen: publishing sets the default its components give (see `default_for`).
    #[from(@.credit_exhausted_rule.map(|rule| CreditExhaustedRule::from_row(rule, &@.credit_exhausted_caps)))]
    pub credit_exhausted_rule: Option<CreditExhaustedRule>,
    #[ghost({vec![]})]
    pub entitlements: Vec<Entitlement>,
    /// Plan-level minimum commitment. Populated by enriched loaders only (e.g. `FullPlan`
    /// via `convert_full_plan_row`); other loaders leave this as `None`.
    #[ghost({None})]
    pub minimum: Option<crate::plan_minimums::PlanMinimum>,
    /// What a buyer picks, by position; the first is the default. Loaded with the components
    /// (`FullPlan`, `PlanWithVersion`); other loaders leave it empty.
    #[ghost({vec![]})]
    pub options: Vec<PlanOption>,
}

#[derive(Clone, Debug, o2o)]
#[from_owned(PlanRowOverview)]
pub struct PlanOverview {
    pub id: PlanId,
    pub name: String,
    pub description: Option<String>,
    pub created_at: NaiveDateTime,
    #[from(~.into())]
    pub plan_type: PlanTypeEnum,
    #[from(~.into())]
    pub status: PlanStatusEnum,
    pub product_family_name: String,
    pub product_family_id: ProductFamilyId,
    #[from(~.map(| v | v.into()))]
    pub active_version: Option<PlanVersionInfo>,
    // pub draft_version: Option<Uuid>,
    #[from(draft_version, ~.is_some())]
    pub has_draft_version: bool,
    /// Its pending, trialing and active subscriptions; filled by `list_plans` and `get_plan_overview`.
    #[ghost({None})]
    pub subscription_count: Option<i64>,
    /// Those of them on its active version; filled with `subscription_count`.
    #[ghost({None})]
    pub active_version_subscription_count: Option<i64>,
    pub self_service_rank: Option<i32>,
    pub issues_license: bool,
    #[from(crate::eligibility::Eligibility::from_row(~))]
    pub eligibility: Option<crate::eligibility::Eligibility>,
    pub pricing_sales_led: bool,
    pub pricing_hide_price: bool,
    pub sold_for_resource_type_id: Option<ResourceTypeId>,
    pub pricing_unlisted: bool,
    /// The options of its active version, by position.
    #[ghost({Vec::new()})]
    pub options: Vec<PlanOption>,
    /// The `(currency, option)` its active version is sold in (`price_cells`), each priced.
    #[ghost({Vec::new()})]
    pub priced_options: Vec<PricedOption>,
    /// Its active subscriptions' MRR in the tenant's reporting currency; filled by `list_plans`.
    #[ghost({None})]
    pub mrr: Option<Decimal>,
    /// Typed free, or its active version charges nothing; filled by `list_plans`.
    #[ghost({false})]
    pub free: bool,
    /// Nothing of its active version is priced: free, and sold in every currency; filled by
    /// `list_plans`.
    #[ghost({false})]
    pub unpriced: bool,
    /// The plan's trial; filled by `list_plans`.
    #[ghost({None})]
    pub trial: Option<crate::trials::PlanTrial>,
}

/// A currency an option is sold in, with its headline price as a pricing page card reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricedOption {
    pub currency: String,
    pub option_id: PlanOptionId,
    /// Its fixed recurring total on `period`, zero when free; none when nothing fixed recurs
    /// beside seats or usage, or a charge can't be read.
    pub amount: Option<Decimal>,
    /// None for an option billing only usage or one-time charges.
    pub period: Option<BillingPeriodEnum>,
    /// Usage charges come on top of the amount.
    pub has_usage: bool,
    /// The amount is the lowest of several capacity levels: "from".
    pub from_lowest: bool,
    /// The amount is per this unit (a seat) when nothing fixed is due but seats.
    pub unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, o2o)]
#[from_owned(PlanVersionRowOverview)]
pub struct PlanVersionOverview {
    pub id: PlanVersionId,
    pub plan_id: PlanId,
    pub plan_name: String,
    pub version: i32,
    pub period_start_day: Option<i16>,
    pub net_terms: i32,
    pub currency: String,
    pub product_family_id: ProductFamilyId,
    pub product_family_name: String,
}

#[derive(Clone, Debug, o2o)]
#[from_owned(PlanVersionRowInfo)]
pub struct PlanVersionInfo {
    pub id: PlanVersionId,
    pub version: i32,
}

#[derive(Clone, Debug, o2o)]
#[from_owned(PlanRowForSubscription)]
pub struct PlanForSubscription {
    pub version_id: PlanVersionId,
    pub net_terms: i32,
    pub name: String,
    pub currency: String,
    #[from(~.into())]
    pub plan_type: PlanTypeEnum,
    pub plan_id: PlanId,
    pub trial_offer_id: Option<common_domain::ids::OfferId>,
    pub product_family_id: ProductFamilyId,
    pub tax_inclusive: bool,
}

#[derive(Clone, Debug)]
pub struct PlanVersionPatch {
    pub id: PlanVersionId,
    pub tenant_id: TenantId,
    pub currency: Option<String>,
    pub net_terms: Option<i32>,
    pub tax_inclusive: Option<bool>,
    pub credit_exhausted_rule: Option<CreditExhaustedRule>,
}

impl From<PlanVersionPatch> for PlanVersionRowPatch {
    fn from(patch: PlanVersionPatch) -> Self {
        let (credit_exhausted_rule, credit_exhausted_caps) = patch
            .credit_exhausted_rule
            .map(|rule| rule.to_row())
            .unzip();
        Self {
            id: patch.id,
            tenant_id: patch.tenant_id,
            currency: patch.currency,
            net_terms: patch.net_terms,
            tax_inclusive: patch.tax_inclusive,
            credit_exhausted_rule,
            credit_exhausted_caps,
        }
    }
}

pub struct PlanAndVersionPatch {
    pub version: PlanVersionPatch,
    pub name: Option<String>,
    pub description: Option<Option<String>>,
}

#[derive(Debug, o2o)]
#[owned_into(PlanRowPatch)]
#[ghosts(draft_version_id: {None})]
pub struct PlanPatch {
    pub id: PlanId,
    pub tenant_id: TenantId,
    pub name: Option<String>,
    pub description: Option<Option<String>>,
    pub active_version_id: Option<Option<PlanVersionId>>,
    pub self_service_rank: Option<Option<i32>>,
    pub issues_license: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, o2o)]
#[from_owned(PlanWithVersionRow)]
pub struct PlanWithVersion {
    #[from(~.into())]
    pub plan: Plan,
    #[from(~.map(| v | v.into()))]
    pub version: Option<PlanVersion>,
}

#[derive(Debug, Clone)]
pub struct FullPlan {
    pub plan: Plan,
    pub version: PlanVersion,
    pub price_components: Vec<PriceComponent>,
    pub product_family: ProductFamilyOverview,
    pub products: HashMap<ProductId, Product>,
}

#[derive(Debug, Clone)]
pub struct SelfServicePlan {
    pub plan_id: PlanId,
    pub plan_name: String,
    pub description: Option<String>,
    pub plan_version_id: PlanVersionId,
    pub self_service_rank: i32,
}

#[derive(Debug, o2o)]
#[owned_into(PlanFiltersDb)]
pub struct PlanFilters {
    pub search: Option<String>,
    #[into(~.into_iter().map(| v | v.into()).collect::< Vec < _ >> ())]
    pub filter_status: Vec<PlanStatusEnum>,
    #[into(~.into_iter().map(| v | v.into()).collect::< Vec < _ >> ())]
    pub filter_type: Vec<PlanTypeEnum>,
    pub filter_currency: Option<String>,
}
