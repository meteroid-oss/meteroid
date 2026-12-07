//! How customers move through a product family's self-serve offers.
use common_domain::ids::{PlanId, ProductFamilyId};
use diesel_models::product_family_journeys::ProductFamilyJourneyRow;

use crate::purchase_links::{AllowedBuyerTypes, CheckoutSettings};

/// A sign-up URL's longest form.
pub const MAX_SIGNUP_URL_LENGTH: usize = 2048;

/// Where a self-serve card of the pricing page sends a visitor, its plan, currency, option and
/// level appended as `plan`, `currency`, `option` and `capacity`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GetStarted {
    /// The merchant's own sign-up page (`signup_url`).
    #[default]
    Signup,
    /// Meteroid's hosted checkout of the product line, selling whatever the visitor picked.
    Checkout,
}

impl GetStarted {
    pub fn as_db(self) -> &'static str {
        match self {
            GetStarted::Signup => "signup",
            GetStarted::Checkout => "checkout",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "checkout" => GetStarted::Checkout,
            _ => GetStarted::Signup,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProductFamilyJourney {
    pub product_family_id: ProductFamilyId,
    /// The plan a sign-up asking for it starts on; none: sign-ups pick a plan.
    pub signup_plan_id: Option<PlanId>,
    /// The option a sign-up starts on, by alias (kept across versions); none: the plan's default
    /// in the customer's currency.
    pub signup_option: Option<String>,
    pub get_started: GetStarted,
    /// An absolute http(s) URL, kept while the hosted checkout is the destination.
    pub signup_url: Option<String>,
    /// Names the hosted checkout in its URL: made when it is first the destination, then kept.
    /// Never taken from a save.
    pub checkout_token: Option<String>,
    /// The hosted checkout's, kept while the sign-up is the destination.
    pub checkout: CheckoutSettings,
    /// A subscription of the product line cancelled since this was turned on returns its customer
    /// to the sign-up plan, which is free. Not the sign-up plan's own.
    pub returns_cancelled: bool,
}

impl ProductFamilyJourney {
    pub fn default_for(product_family_id: ProductFamilyId) -> Self {
        ProductFamilyJourney {
            product_family_id,
            signup_plan_id: None,
            signup_option: None,
            get_started: GetStarted::Signup,
            signup_url: None,
            checkout_token: None,
            checkout: CheckoutSettings::default(),
            returns_cancelled: false,
        }
    }

    /// The hosted checkout's URL before a card's parameters; none until it has a token.
    pub fn checkout_url(&self, public_url: &str) -> Option<String> {
        self.checkout_token
            .as_deref()
            .map(|token| hosted_checkout_url(public_url, token))
    }

    /// Where a self-serve card's button leads, before its parameters; none when the destination
    /// is the merchant's sign-up and it has no URL yet.
    pub fn get_started_url(&self, public_url: &str) -> Option<String> {
        match self.get_started {
            GetStarted::Signup => self.signup_url.clone(),
            GetStarted::Checkout => self.checkout_url(public_url),
        }
    }
}

/// The public page of a product line's hosted checkout, the purchase page a purchase link opens.
pub fn hosted_checkout_url(public_url: &str, token: &str) -> String {
    format!("{}/purchase/{token}", public_url.trim_end_matches('/'))
}

/// `base` with what a card's button passes appended: `plan` (its id as the API writes it),
/// `currency` and `option` (an alias). A usage-levels card's button adds `capacity`, the units
/// the level picked includes. None when `base` is no URL.
pub fn with_card_params(
    base: &str,
    plan_id: PlanId,
    currency: &str,
    option: Option<&str>,
) -> Option<String> {
    let mut url = url::Url::parse(base).ok()?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("plan", &plan_id.to_string());
        query.append_pair("currency", currency);
        if let Some(option) = option {
            query.append_pair("option", option);
        }
    }
    Some(url.into())
}

impl From<ProductFamilyJourneyRow> for ProductFamilyJourney {
    fn from(row: ProductFamilyJourneyRow) -> Self {
        ProductFamilyJourney {
            product_family_id: row.product_family_id,
            signup_plan_id: row.signup_plan_id,
            signup_option: row.signup_option,
            get_started: GetStarted::from_db(&row.get_started),
            signup_url: row.signup_url,
            checkout_token: row.checkout_token,
            checkout: CheckoutSettings {
                allow_coupon_codes: row.checkout_allow_coupon_codes,
                require_billing_address: row.checkout_require_billing_address,
                tax_id_collection: row.checkout_tax_id_collection.into(),
                allowed_buyer_types: AllowedBuyerTypes::from_row(row.checkout_only_buyer_type),
                success_url: row.checkout_success_url,
                cancel_url: row.checkout_cancel_url,
            },
            returns_cancelled: row.cancelled_return_since.is_some(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    #[test]
    fn a_cards_parameters_are_appended_to_the_url() {
        let plan = PlanId::new();
        let url = with_card_params(
            "https://acme.test/signup?ref=pricing#top",
            plan,
            "EUR",
            Some("annual"),
        )
        .expect("a URL");
        assert_eq!(
            url,
            format!(
                "https://acme.test/signup?ref=pricing&plan={plan}&currency=EUR&option=annual#top"
            )
        );
        assert_eq!(
            with_card_params("https://acme.test/signup", plan, "USD", None).as_deref(),
            Some(format!("https://acme.test/signup?plan={plan}&currency=USD").as_str())
        );
        assert_eq!(with_card_params("not a url", plan, "USD", None), None);
    }

    #[test]
    fn the_destination_reads_its_own_url() {
        let mut journey = ProductFamilyJourney::default_for(ProductFamilyId::new());
        assert_eq!(journey.get_started_url("https://app.test/"), None);
        journey.signup_url = Some("https://acme.test/signup".to_string());
        assert_eq!(
            journey.get_started_url("https://app.test/").as_deref(),
            Some("https://acme.test/signup")
        );
        journey.get_started = GetStarted::Checkout;
        assert_eq!(journey.get_started_url("https://app.test/"), None);
        journey.checkout_token = Some("abc".to_string());
        assert_eq!(
            journey.get_started_url("https://app.test/").as_deref(),
            Some("https://app.test/purchase/abc")
        );
    }
}
