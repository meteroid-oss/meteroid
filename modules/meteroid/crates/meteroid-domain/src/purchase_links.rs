//! Purchase links: public, reusable links to buy a plan. Each purchase started from one
//! creates a customer and a SelfServe checkout session (not to be confused with the
//! checkout session itself, which is single-use).

use chrono::NaiveDateTime;
use common_domain::ids::{
    CheckoutSessionId, CustomerId, OfferId, PlanId, ProductFamilyId, PurchaseLinkId,
    PurchaseLinkSessionId, SubscriptionId, TenantId,
};
use diesel_models::enums::{CustomerTypeEnum, TaxIdCollectionEnum};
use diesel_models::purchase_links::{PurchaseLinkRow, PurchaseLinkSessionRow};
use o2o::o2o;

use crate::enums::CustomerType;
use crate::errors::{NotRedeemable, OfferRefusal, StoreError};
use crate::offers::OfferRequest;
use crate::{Plan, PlanVersion};

pub const PURCHASE_LINK_TOKEN_LENGTH: usize = 32;

/// An installation's id as it reports it: a UUID for Meteroid, any opaque string otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct InstanceId(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "an instance id has 1 to {} characters, without spaces",
    InstanceId::MAX_LEN
)]
pub struct InvalidInstanceId;

impl InstanceId {
    pub const MAX_LEN: usize = 255;

    /// Spaces are refused: they separate the fields of a signed usage file.
    pub fn parse(id: &str) -> Result<Self, InvalidInstanceId> {
        let valid = !id.is_empty()
            && id.chars().count() <= Self::MAX_LEN
            && !id.chars().any(|c| c.is_whitespace() || c.is_control());
        valid.then(|| Self(id.to_owned())).ok_or(InvalidInstanceId)
    }

    /// For an id read back from storage, validated when it was written.
    pub fn stored(id: String) -> Self {
        Self(id)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl From<uuid::Uuid> for InstanceId {
    fn from(id: uuid::Uuid) -> Self {
        Self(id.to_string())
    }
}

impl std::fmt::Display for InstanceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Who may buy from a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AllowedBuyerTypes {
    #[default]
    All,
    CompaniesOnly,
    IndividualsOnly,
}

impl AllowedBuyerTypes {
    pub fn allows(self, customer_type: CustomerType) -> bool {
        match self {
            AllowedBuyerTypes::All => true,
            AllowedBuyerTypes::CompaniesOnly => customer_type == CustomerType::Company,
            AllowedBuyerTypes::IndividualsOnly => customer_type == CustomerType::Individual,
        }
    }

    pub fn from_row(only: Option<CustomerTypeEnum>) -> Self {
        match only {
            None => AllowedBuyerTypes::All,
            Some(CustomerTypeEnum::Company) => AllowedBuyerTypes::CompaniesOnly,
            Some(CustomerTypeEnum::Individual) => AllowedBuyerTypes::IndividualsOnly,
        }
    }

    pub fn to_row(self) -> Option<CustomerTypeEnum> {
        match self {
            AllowedBuyerTypes::All => None,
            AllowedBuyerTypes::CompaniesOnly => Some(CustomerTypeEnum::Company),
            AllowedBuyerTypes::IndividualsOnly => Some(CustomerTypeEnum::Individual),
        }
    }
}

/// Whether companies are asked for a VAT / tax ID; individuals never are.
#[derive(o2o, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[map_owned(TaxIdCollectionEnum)]
pub enum TaxIdCollection {
    Off,
    #[default]
    Optional,
    Required,
}

#[derive(Debug, Clone)]
pub struct PurchaseLink {
    pub id: PurchaseLinkId,
    pub tenant_id: TenantId,
    pub plan_id: PlanId,
    pub name: String,
    pub token: String,
    pub allow_coupon_codes: bool,
    pub listed: bool,
    pub success_url: Option<String>,
    pub cancel_url: Option<String>,
    /// When false, only the billing country is required from buyers.
    pub require_billing_address: bool,
    pub tax_id_collection: TaxIdCollection,
    pub allowed_buyer_types: AllowedBuyerTypes,
    /// The plan option it sells, by alias (kept across versions); `None`: the plan's default in
    /// the buyer's currency.
    pub option: Option<String>,
    /// The coupon a purchase redeems when the buyer enters no code, as the coupon spells it.
    pub coupon_code: Option<String>,
    /// The catalog offer every purchase is given, in place of the plan's start offer.
    pub offer_id: Option<OfferId>,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub archived_at: Option<NaiveDateTime>,
}

impl From<PurchaseLinkRow> for PurchaseLink {
    fn from(row: PurchaseLinkRow) -> Self {
        Self {
            id: row.id,
            tenant_id: row.tenant_id,
            plan_id: row.plan_id,
            name: row.name,
            token: row.token,
            allow_coupon_codes: row.allow_coupon_codes,
            listed: row.listed,
            success_url: row.success_url,
            cancel_url: row.cancel_url,
            require_billing_address: row.require_billing_address,
            tax_id_collection: row.tax_id_collection.into(),
            allowed_buyer_types: AllowedBuyerTypes::from_row(row.only_buyer_type),
            option: row.plan_option,
            coupon_code: row.promotion_code,
            offer_id: row.offer_id,
            created_at: row.created_at,
            updated_at: row.updated_at,
            archived_at: row.archived_at,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PurchaseLinkNew {
    pub tenant_id: TenantId,
    pub plan_id: PlanId,
    pub name: String,
    pub allow_coupon_codes: bool,
    pub listed: bool,
    pub success_url: Option<String>,
    pub cancel_url: Option<String>,
    pub require_billing_address: bool,
    pub tax_id_collection: TaxIdCollection,
    pub allowed_buyer_types: AllowedBuyerTypes,
    pub option: Option<String>,
    pub coupon_code: Option<String>,
    pub offer_id: Option<OfferId>,
}

#[derive(Debug, Clone)]
pub struct PurchaseLinkUpdate {
    pub name: String,
    pub allow_coupon_codes: bool,
    pub listed: bool,
    pub success_url: Option<String>,
    pub cancel_url: Option<String>,
    pub require_billing_address: bool,
    pub tax_id_collection: TaxIdCollection,
    pub allowed_buyer_types: AllowedBuyerTypes,
    pub option: Option<String>,
    pub coupon_code: Option<String>,
    pub offer_id: Option<OfferId>,
}

#[derive(Debug, Clone)]
pub struct PurchaseLinkWithStats {
    pub link: PurchaseLink,
    pub plan_name: String,
    pub started_count: u32,
    pub completed_count: u32,
    /// The name of the link's catalog offer.
    pub offer_name: Option<String>,
    /// Its offer or coupon is archived: purchases go without it.
    pub applied_archived: bool,
}

/// A link applies its catalog offer or its coupon, never both.
pub fn ensure_one_applied(
    offer_id: Option<OfferId>,
    coupon_code: Option<&str>,
) -> Result<(), StoreError> {
    if offer_id.is_some() && coupon_code.is_some_and(|code| !code.trim().is_empty()) {
        return Err(StoreError::InvalidArgument(
            "A purchase link applies an offer or a coupon, not both".to_string(),
        ));
    }
    Ok(())
}

/// The coupon code a purchase redeems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurchaseCode<'a> {
    /// The link's own coupon: skipped once archived.
    Own(&'a str),
    /// Entered by the buyer, in place of the link's coupon.
    Entered(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Coupon codes are not accepted for this purchase")]
pub struct CodesNotAccepted;

/// Why the coupon code of a purchase is refused, in words for the buyer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseCodeRefusal {
    pub refusal: OfferRefusal,
    pub message: String,
}

impl PurchaseCodeRefusal {
    /// The coupon no longer exists or is archived, as the dashboard flags its link.
    pub fn is_archived(&self) -> bool {
        matches!(
            self.refusal,
            OfferRefusal::CodeUnknown | OfferRefusal::NotRedeemable(NotRedeemable::Archived)
        )
    }
}

/// The code a purchase redeems: one the buyer entered, in place of the `own` coupon, taken when
/// codes are accepted or when it is the own one; else the own coupon.
pub fn purchase_code<'a>(
    allow_coupon_codes: bool,
    own: Option<&'a str>,
    entered: Option<&'a str>,
) -> Result<Option<PurchaseCode<'a>>, CodesNotAccepted> {
    match entered.map(str::trim).filter(|code| !code.is_empty()) {
        None => Ok(own.map(PurchaseCode::Own)),
        Some(code)
            if allow_coupon_codes || own.is_some_and(|own| own.eq_ignore_ascii_case(code)) =>
        {
            Ok(Some(PurchaseCode::Entered(code)))
        }
        Some(_) => Err(CodesNotAccepted),
    }
}

impl PurchaseLink {
    /// [`purchase_code`] with the link's coupon.
    pub fn purchase_code<'a>(
        &'a self,
        entered: Option<&'a str>,
    ) -> Result<Option<PurchaseCode<'a>>, CodesNotAccepted> {
        purchase_code(
            self.allow_coupon_codes,
            self.coupon_code.as_deref(),
            entered,
        )
    }

    pub fn checkout_settings(&self) -> CheckoutSettings {
        CheckoutSettings {
            allow_coupon_codes: self.allow_coupon_codes,
            require_billing_address: self.require_billing_address,
            tax_id_collection: self.tax_id_collection,
            allowed_buyer_types: self.allowed_buyer_types,
            success_url: self.success_url.clone(),
            cancel_url: self.cancel_url.clone(),
        }
    }

    /// The offer a purchase is given: the link's whatever code is redeemed, unless it was
    /// archived (`live` false); else the plan's start offer.
    pub fn purchase_offer(&self, live: bool) -> OfferRequest {
        match self.offer_id {
            Some(id) if live => OfferRequest::Offer(id),
            _ => OfferRequest::Plan,
        }
    }
}

/// A link that can be bought from right now, with the plan version a purchase subscribes to.
#[derive(Debug, Clone)]
pub struct LivePurchaseLink {
    pub link: PurchaseLink,
    pub plan: Plan,
    pub version: PlanVersion,
}

/// What a visitor picked on a pricing page card, as a product line's hosted checkout URL carries
/// it (`plan`, `currency`, `option`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutChoice {
    pub plan_id: PlanId,
    pub currency: String,
    /// An option alias; none: the plan's first option sold in the currency, as its card shows.
    pub option: Option<String>,
}

/// A product line's hosted checkout selling the plan, option and currency picked, with the line's
/// checkout settings.
#[derive(Debug, Clone)]
pub struct HostedCheckout {
    pub product_family_id: ProductFamilyId,
    pub plan: Plan,
    pub version: PlanVersion,
    /// The option sold, by alias.
    pub option: String,
    pub currency: String,
    pub settings: CheckoutSettings,
}

/// What a purchase is started from: a purchase link, or a product line's hosted checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurchaseSource {
    Link(PurchaseLinkId),
    ProductLine(ProductFamilyId),
}

impl PurchaseSource {
    pub fn link_id(self) -> Option<PurchaseLinkId> {
        match self {
            PurchaseSource::Link(id) => Some(id),
            PurchaseSource::ProductLine(_) => None,
        }
    }

    pub fn product_family_id(self) -> Option<ProductFamilyId> {
        match self {
            PurchaseSource::Link(_) => None,
            PurchaseSource::ProductLine(id) => Some(id),
        }
    }
}

/// What a purchase asks of the buyer and where its checkout returns them: a purchase link's, or a
/// product line's hosted checkout's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutSettings {
    pub allow_coupon_codes: bool,
    /// When false, only the billing country is required from buyers.
    pub require_billing_address: bool,
    pub tax_id_collection: TaxIdCollection,
    pub allowed_buyer_types: AllowedBuyerTypes,
    pub success_url: Option<String>,
    pub cancel_url: Option<String>,
}

impl Default for CheckoutSettings {
    fn default() -> Self {
        CheckoutSettings {
            allow_coupon_codes: false,
            require_billing_address: true,
            tax_id_collection: TaxIdCollection::Optional,
            allowed_buyer_types: AllowedBuyerTypes::All,
            success_url: None,
            cancel_url: None,
        }
    }
}

/// A link offered to licensed software (see `listed`).
#[derive(Debug, Clone)]
pub struct ListedPurchaseLink {
    pub id: PurchaseLinkId,
    pub name: String,
    pub plan_name: String,
    pub plan_description: Option<String>,
    pub token: String,
}

/// The installation that started a purchase, bound to the subscription it produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurchaseBinding {
    pub subscription_id: SubscriptionId,
    pub instance_id: InstanceId,
    pub instance_public_key: String,
}

#[derive(Debug, Clone)]
pub struct PurchaseLinkSessionNew {
    pub tenant_id: TenantId,
    pub source: PurchaseSource,
    pub customer_id: CustomerId,
    pub checkout_session_id: CheckoutSessionId,
    pub attempt_id: String,
    pub license_instance_id: Option<InstanceId>,
    pub license_instance_public_key: Option<String>,
}

/// Points an attempt whose checkout closed unpaid at a new checkout.
#[derive(Debug, Clone)]
pub struct PurchaseAttemptRestart {
    pub customer_id: CustomerId,
    pub checkout_session_id: CheckoutSessionId,
    pub license_instance_id: Option<InstanceId>,
    pub license_instance_public_key: Option<String>,
}

/// The attempt was recorded or moved concurrently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PurchaseRecordConflict;

#[derive(Debug, Clone)]
pub struct PurchaseLinkSession {
    pub id: PurchaseLinkSessionId,
    pub tenant_id: TenantId,
    /// Exactly one of the link and the product line is set.
    pub purchase_link_id: Option<PurchaseLinkId>,
    pub product_family_id: Option<ProductFamilyId>,
    pub customer_id: CustomerId,
    pub checkout_session_id: Option<CheckoutSessionId>,
    pub attempt_id: String,
    pub license_instance_id: Option<InstanceId>,
    pub created_at: NaiveDateTime,
    pub cleaned_up_at: Option<NaiveDateTime>,
}

impl From<PurchaseLinkSessionRow> for PurchaseLinkSession {
    fn from(row: PurchaseLinkSessionRow) -> Self {
        Self {
            id: row.id,
            tenant_id: row.tenant_id,
            purchase_link_id: row.purchase_link_id,
            product_family_id: row.product_family_id,
            customer_id: row.customer_id,
            checkout_session_id: row.checkout_session_id,
            attempt_id: row.attempt_id,
            license_instance_id: row.license_instance_id.map(InstanceId::stored),
            created_at: row.created_at,
            cleaned_up_at: row.cleaned_up_at,
        }
    }
}

pub fn generate_purchase_link_token() -> String {
    use rand::RngExt;
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut rng = rand::rng();
    (0..PURCHASE_LINK_TOKEN_LENGTH)
        .map(|_| ALPHABET[rng.random_range(0..ALPHABET.len())] as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use common_domain::ids::BaseId;

    fn link(coupon_code: Option<&str>, offer_id: Option<OfferId>, allow: bool) -> PurchaseLink {
        PurchaseLink {
            id: PurchaseLinkId::new(),
            tenant_id: TenantId::new(),
            plan_id: PlanId::new(),
            name: "Pro".to_string(),
            token: generate_purchase_link_token(),
            allow_coupon_codes: allow,
            listed: false,
            success_url: None,
            cancel_url: None,
            require_billing_address: true,
            tax_id_collection: TaxIdCollection::Optional,
            allowed_buyer_types: AllowedBuyerTypes::All,
            option: None,
            coupon_code: coupon_code.map(str::to_owned),
            offer_id,
            created_at: NaiveDateTime::default(),
            updated_at: NaiveDateTime::default(),
            archived_at: None,
        }
    }

    #[test]
    fn a_link_applies_an_offer_or_a_coupon_not_both() {
        let offer = Some(OfferId::new());
        assert!(ensure_one_applied(None, None).is_ok());
        assert!(ensure_one_applied(offer, None).is_ok());
        assert!(ensure_one_applied(None, Some("SPRING")).is_ok());
        assert!(ensure_one_applied(offer, Some("  ")).is_ok());
        assert!(ensure_one_applied(offer, Some("SPRING")).is_err());
    }

    #[test]
    fn the_buyer_code_replaces_the_link_coupon() {
        let accepting = link(Some("SPRING"), None, true);
        assert_eq!(
            accepting.purchase_code(None),
            Ok(Some(PurchaseCode::Own("SPRING")))
        );
        assert_eq!(
            accepting.purchase_code(Some("  ")),
            Ok(Some(PurchaseCode::Own("SPRING")))
        );
        assert_eq!(
            accepting.purchase_code(Some(" WELCOME ")),
            Ok(Some(PurchaseCode::Entered("WELCOME")))
        );

        let refusing = link(Some("SPRING"), None, false);
        assert_eq!(
            refusing.purchase_code(Some("spring")),
            Ok(Some(PurchaseCode::Entered("spring")))
        );
        assert_eq!(
            refusing.purchase_code(Some("WELCOME")),
            Err(CodesNotAccepted)
        );
        assert_eq!(link(None, None, false).purchase_code(None), Ok(None));
    }

    #[test]
    fn the_link_offer_applies_whatever_code_unless_archived() {
        let id = OfferId::new();
        let with_offer = link(None, Some(id), true);
        assert_eq!(with_offer.purchase_offer(true), OfferRequest::Offer(id));
        assert_eq!(with_offer.purchase_offer(false), OfferRequest::Plan);
        assert_eq!(
            with_offer.purchase_code(Some("WELCOME")),
            Ok(Some(PurchaseCode::Entered("WELCOME")))
        );
        assert_eq!(
            link(None, None, true).purchase_offer(true),
            OfferRequest::Plan
        );
    }

    #[test]
    fn an_unknown_or_archived_link_coupon_reads_as_archived() {
        let refused = |refusal| PurchaseCodeRefusal {
            refusal,
            message: String::new(),
        };
        assert!(refused(OfferRefusal::CodeUnknown).is_archived());
        assert!(refused(OfferRefusal::NotRedeemable(NotRedeemable::Archived)).is_archived());
        assert!(!refused(OfferRefusal::NotRedeemable(NotRedeemable::Expired)).is_archived());
        assert!(!refused(OfferRefusal::NotEligible).is_archived());
    }

    #[test]
    fn tokens_are_long_base62_and_distinct() {
        let a = generate_purchase_link_token();
        let b = generate_purchase_link_token();
        assert_eq!(a.len(), PURCHASE_LINK_TOKEN_LENGTH);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(a, b);
    }
}
