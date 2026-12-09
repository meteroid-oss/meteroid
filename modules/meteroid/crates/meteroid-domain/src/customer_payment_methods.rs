use super::enums::PaymentMethodTypeEnum;
use chrono::NaiveDateTime;

use crate::ConnectorProviderEnum;
use common_domain::ids::{
    BankAccountId, ConnectorId, CustomerConnectionId, CustomerId, CustomerPaymentMethodId, TenantId,
};
use diesel_models::customer_payment_methods::{
    CustomerPaymentMethodRow, CustomerPaymentMethodRowNew,
};
use o2o::o2o;
use secrecy::SecretString;

#[derive(Clone, Debug, PartialEq, o2o)]
#[from_owned(CustomerPaymentMethodRow)]
pub struct CustomerPaymentMethod {
    pub id: CustomerPaymentMethodId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub connection_id: CustomerConnectionId,
    pub external_payment_method_id: String,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub archived_at: Option<NaiveDateTime>,
    #[map(~.into())]
    pub payment_method_type: PaymentMethodTypeEnum,
    pub account_number_hint: Option<String>,
    pub card_brand: Option<String>,
    pub card_last4: Option<String>,
    pub card_exp_month: Option<i32>,
    pub card_exp_year: Option<i32>,
    pub fingerprint: Option<String>,
}

impl CustomerPaymentMethod {
    /// As the customer knows it: "Visa •••• 4242", "SEPA Direct Debit •••• 1234".
    pub fn label(&self) -> String {
        use crate::enums::PaymentMethodTypeEnum as Type;
        let kind = match self.payment_method_type {
            Type::Card => {
                return card_label(self.card_brand.as_deref(), self.card_last4.as_deref());
            }
            Type::Transfer => "Bank transfer",
            Type::DirectDebitSepa => "SEPA Direct Debit",
            Type::DirectDebitAch => "ACH Direct Debit",
            Type::DirectDebitBacs => "Bacs Direct Debit",
            Type::Other => "Payment method",
        };
        match self
            .account_number_hint
            .as_deref()
            .filter(|hint| !hint.is_empty())
        {
            Some(hint) => format!("{kind} •••• {hint}"),
            None => kind.to_owned(),
        }
    }
}

/// A card is valid through the last day of its expiry month. Unknown expiry counts as valid.
pub fn card_expired(
    exp_month: Option<i32>,
    exp_year: Option<i32>,
    today: chrono::NaiveDate,
) -> bool {
    use chrono::Datelike;
    match (exp_year, exp_month) {
        (Some(year), Some(month)) => (year, month) < (today.year(), today.month() as i32),
        _ => false,
    }
}

#[derive(Clone, Debug, o2o)]
#[owned_into(CustomerPaymentMethodRowNew)]
pub struct CustomerPaymentMethodNew {
    pub id: CustomerPaymentMethodId,
    pub tenant_id: TenantId,
    pub customer_id: CustomerId,
    pub connection_id: CustomerConnectionId,
    pub external_payment_method_id: String,
    #[map(~.into())]
    pub payment_method_type: PaymentMethodTypeEnum,
    pub account_number_hint: Option<String>,
    pub card_brand: Option<String>,
    pub card_last4: Option<String>,
    pub card_exp_month: Option<i32>,
    pub card_exp_year: Option<i32>,
    pub fingerprint: Option<String>,
    /// Saved to pay with right away: once that payment settles it becomes the default.
    #[ghost]
    pub saved_for_payment: bool,
}

pub struct SetupIntent {
    pub intent_id: String,
    pub client_secret: String,
    pub public_key: SecretString,
    pub provider: ConnectorProviderEnum,
    pub connector_id: ConnectorId,
    pub connection_id: CustomerConnectionId,
}

// pub struct ResolvedPaymentMethod {
//     subscription_payment_method: Option<PaymentMethodTypeEnum>,
//     subscription_bank_account_id: Option<BankAccountId>,
//     customer_bank_account_id: Option<BankAccountId>,
//     invoicing_entity_bank_account_id: Option<BankAccountId>,
//     subscription_payment_method_id: Option<CustomerPaymentMethodId>,
//     customer_payment_method_id: Option<CustomerPaymentMethodId>,
// }

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedPaymentMethod {
    CustomerPaymentMethod(CustomerPaymentMethodId),
    BankTransfer(BankAccountId),
    NotConfigured, // TODO we could separate NotConfigured and RequiresCheckout (for the first there's no connector), or it's done elsewhere
}

pub struct CustomerPaymentMethodFromProvider {
    pub external_payment_method_id: String,
    pub payment_method_type: PaymentMethodTypeEnum,
    pub account_number_hint: Option<String>,
    pub card_brand: Option<String>,
    pub card_last4: Option<String>,
    pub card_exp_month: Option<i32>,
    pub card_exp_year: Option<i32>,
}

/// "Visa •••• 4242", as the customer knows the card.
pub fn card_label(brand: Option<&str>, last4: Option<&str>) -> String {
    let brand = brand
        .filter(|b| !b.trim().is_empty())
        .map(|b| {
            let mut chars = b.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .unwrap_or_else(|| "Card".to_owned());
    match last4 {
        Some(last4) => format!("{brand} •••• {last4}"),
        None => brand,
    }
}

#[cfg(test)]
mod tests {
    use super::card_expired;
    use chrono::NaiveDate;

    #[test]
    fn a_card_is_valid_through_its_expiry_month() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        assert!(!card_expired(Some(12), Some(2026), today));
        assert!(card_expired(Some(11), Some(2026), today));
        assert!(card_expired(Some(12), Some(2025), today));
        assert!(!card_expired(Some(1), Some(2027), today));
        assert!(!card_expired(None, Some(2020), today));
    }
}
