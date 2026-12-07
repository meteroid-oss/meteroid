//! A product line's self-serve journey, its defaults until saved.
use crate::repositories::price_components::PriceComponentInterface;
use crate::repositories::purchase_links::validate_redirect_url;
use crate::store::{PgConn, Store};
use common_domain::ids::{ProductFamilyId, TenantId};
use diesel_models::enums::PlanTypeEnum;
use diesel_models::plan_versions::PlanVersionFilter;
use diesel_models::plans::PlanRow;
use diesel_models::product_families::ProductFamilyRow;
use diesel_models::product_family_journeys::ProductFamilyJourneyRow;
use error_stack::Report;
use meteroid_domain::StoreResult;
use meteroid_domain::errors::StoreError;
use meteroid_domain::plan_options::PlanOptionRef;
use meteroid_domain::price_cells::{priced_options, resolve_option};
use meteroid_domain::price_components::{PriceComponent, needs_no_payment_method};
use meteroid_domain::product_family_journeys::{
    GetStarted, MAX_SIGNUP_URL_LENGTH, ProductFamilyJourney,
};
use meteroid_domain::purchase_links::generate_purchase_link_token;

#[async_trait::async_trait]
pub trait ProductFamilyJourneysInterface {
    async fn get_product_family_journey(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<ProductFamilyJourney>;

    /// A sign-up plan is one of the family's, free or starting with a trial, its option sold in
    /// some currency (a sign-up subscribes in the customer's). A sign-up URL is an absolute
    /// http(s) URL. The hosted checkout gets its token when it is first the destination.
    async fn save_product_family_journey(
        &self,
        tenant_id: TenantId,
        journey: ProductFamilyJourney,
    ) -> StoreResult<ProductFamilyJourney>;
}

fn invalid(message: &str) -> Report<StoreError> {
    Report::new(StoreError::InvalidArgument(message.to_owned()))
}

#[async_trait::async_trait]
impl ProductFamilyJourneysInterface for Store {
    async fn get_product_family_journey(
        &self,
        tenant_id: TenantId,
        product_family_id: ProductFamilyId,
    ) -> StoreResult<ProductFamilyJourney> {
        let mut conn = self.get_conn().await?;
        ProductFamilyRow::find_by_id(&mut conn, product_family_id, tenant_id).await?;
        journey_tx(&mut conn, tenant_id, product_family_id).await
    }

    async fn save_product_family_journey(
        &self,
        tenant_id: TenantId,
        journey: ProductFamilyJourney,
    ) -> StoreResult<ProductFamilyJourney> {
        let signup_url = checked_signup_url(journey.signup_url.as_deref())?;
        let success_url =
            checked_redirect_url("The success URL", journey.checkout.success_url.as_deref())?;
        let cancel_url =
            checked_redirect_url("The cancel URL", journey.checkout.cancel_url.as_deref())?;
        let mut conn = self.get_conn().await?;
        ProductFamilyRow::find_by_id(&mut conn, journey.product_family_id, tenant_id).await?;
        let mut signup_option = journey.signup_option.clone();
        let mut returns_to_free = false;
        if let Some(plan_id) = journey.signup_plan_id {
            let plan = PlanRow::get_with_version_by_id(
                &mut conn,
                plan_id,
                tenant_id,
                PlanVersionFilter::Active,
            )
            .await?;
            if plan.plan.product_family_id != journey.product_family_id {
                return Err(invalid("Pick a sign-up plan of this product line"));
            }
            if plan.plan.pricing_sales_led {
                return Err(invalid(
                    "Pick a self-serve sign-up plan, not one sold by sales",
                ));
            }
            let version = plan
                .version
                .ok_or_else(|| invalid("Publish the sign-up plan first"))?;
            let components = self
                .list_price_components_with_conn(&mut conn, version.id, tenant_id)
                .await?;
            let has_minimum = crate::repositories::plans::load_plan_minimum(&mut conn, version.id)
                .await?
                .is_some();
            signup_ready(
                plan.plan.plan_type.clone(),
                crate::services::trials::resolve::starts_free_tx(
                    &mut conn,
                    tenant_id,
                    version.plan_id,
                )
                .await?,
                &components,
                has_minimum,
            )
            .map_err(invalid)?;
            returns_to_free = crate::services::signup::writes_no_document(&components, has_minimum);
            if let Some(alias) = signup_option.as_deref() {
                let options = crate::services::subscriptions::currency::plan_options_of(
                    &mut conn,
                    tenant_id,
                    &[version.id],
                )
                .await?
                .remove(&version.id)
                .unwrap_or_default();
                let option = resolve_option(&options, Some(&PlanOptionRef::Alias(alias.into())))?;
                // A plan billing nothing sells each option in every currency (ADR-0028).
                if !meteroid_domain::price_components::bills_nothing(&components, has_minimum)
                    && components.iter().any(|c| !c.prices.is_empty())
                    && !priced_options(&options, &components)
                        .iter()
                        .any(|(_, id)| *id == option.id)
                {
                    return Err(invalid("The sign-up plan does not sell this option"));
                }
                signup_option = Some(option.alias.clone());
            }
        } else if signup_option.is_some() {
            return Err(invalid("Pick a sign-up plan first"));
        }
        if journey.returns_cancelled && !returns_to_free {
            return Err(invalid(
                "Only a free sign-up plan takes back cancelled customers: this one charges, grants \
                 credit, reads usage or has a minimum commitment",
            ));
        }
        Ok(ProductFamilyJourneyRow {
            product_family_id: journey.product_family_id,
            tenant_id,
            signup_plan_id: journey.signup_plan_id,
            signup_option,
            period_switch: true,
            self_serve_downgrade: true,
            updated_at: common_clock::now(),
            get_started: journey.get_started.as_db().to_owned(),
            signup_url,
            // Kept by the upsert when the journey has one already.
            checkout_token: (journey.get_started == GetStarted::Checkout)
                .then(generate_purchase_link_token),
            checkout_allow_coupon_codes: journey.checkout.allow_coupon_codes,
            checkout_require_billing_address: journey.checkout.require_billing_address,
            checkout_tax_id_collection: journey.checkout.tax_id_collection.into(),
            checkout_only_buyer_type: journey.checkout.allowed_buyer_types.to_row(),
            checkout_success_url: success_url,
            checkout_cancel_url: cancel_url,
            // Kept by the upsert while on.
            cancelled_return_since: journey.returns_cancelled.then(common_clock::now),
        }
        .upsert(&mut conn)
        .await?
        .into())
    }
}

/// Trimmed, none when blank; an absolute http(s) URL of at most `MAX_SIGNUP_URL_LENGTH`.
fn checked_signup_url(url: Option<&str>) -> StoreResult<Option<String>> {
    let Some(url) = url.map(str::trim).filter(|url| !url.is_empty()) else {
        return Ok(None);
    };
    if url.chars().count() > MAX_SIGNUP_URL_LENGTH {
        return Err(invalid(&format!(
            "Keep the sign-up URL under {MAX_SIGNUP_URL_LENGTH} characters"
        )));
    }
    validate_redirect_url("The sign-up URL", Some(url)).map_err(Report::new)?;
    Ok(Some(url.to_owned()))
}

/// Trimmed, none when blank; an absolute http(s) URL, as a purchase link's.
fn checked_redirect_url(what: &str, url: Option<&str>) -> StoreResult<Option<String>> {
    let url = url.map(str::trim).filter(|url| !url.is_empty());
    validate_redirect_url(what, url).map_err(Report::new)?;
    Ok(url.map(str::to_owned))
}

/// The family's journey, its defaults until saved. One whose destination is the hosted checkout
/// without a token (a tenant copy's) gets one.
pub(crate) async fn journey_tx(
    conn: &mut PgConn,
    tenant_id: TenantId,
    product_family_id: ProductFamilyId,
) -> StoreResult<ProductFamilyJourney> {
    let Some(row) = ProductFamilyJourneyRow::find(conn, tenant_id, product_family_id).await? else {
        return Ok(ProductFamilyJourney::default_for(product_family_id));
    };
    let journey: ProductFamilyJourney = row.into();
    if journey.get_started != GetStarted::Checkout || journey.checkout_token.is_some() {
        return Ok(journey);
    }
    let token = generate_purchase_link_token();
    match ProductFamilyJourneyRow::set_checkout_token_if_missing(
        conn,
        tenant_id,
        product_family_id,
        &token,
    )
    .await?
    {
        Some(row) => Ok(row.into()),
        // Set meanwhile.
        None => Ok(
            ProductFamilyJourneyRow::find(conn, tenant_id, product_family_id)
                .await?
                .map_or_else(
                    || ProductFamilyJourney::default_for(product_family_id),
                    Into::into,
                ),
        ),
    }
}

/// A new customer has no payment method: they start on a plan needing none
/// (`needs_no_payment_method`), or on a trial billed nothing until it ends.
pub(crate) fn signup_ready(
    plan_type: PlanTypeEnum,
    free_trial: bool,
    components: &[PriceComponent],
    has_minimum: bool,
) -> Result<(), &'static str> {
    if needs_no_payment_method(plan_type == PlanTypeEnum::Free, components, has_minimum)
        || free_trial
    {
        Ok(())
    } else {
        Err("Pick a free plan or one with a free trial: a new customer has no payment method yet")
    }
}
