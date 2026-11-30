//! Meteroid counts amounts in ISO 4217 minor units; Stripe's API counts ISK and UGX with two
//! decimals (a multiple of 100) and MGA with none. Every amount sent to or read from Stripe
//! converts here.
use meteroid_domain::constants::Currencies;

/// Three-decimal currencies Stripe takes only in multiples of 10 (docs.stripe.com/currencies).
const IN_TENS: [&str; 5] = ["BHD", "JOD", "KWD", "OMR", "TND"];

/// Stripe's decimals and Meteroid's for `currency`, when they differ.
fn decimals(currency: &str) -> Option<(u32, u32)> {
    let currency = currency.to_ascii_uppercase();
    let api = match currency.as_str() {
        "ISK" | "UGX" => 2,
        "MGA" => 0,
        _ => return None,
    };
    let iso = u32::from(Currencies::resolve_currency_precision(&currency)?);
    (api != iso).then_some((api, iso))
}

/// An amount as Stripe states it, in Meteroid's minor units. A rest below one minor unit rounds
/// half away from zero (R-001).
pub fn from_stripe(amount: i64, currency: &str) -> i64 {
    match decimals(currency) {
        Some((api, iso)) if api > iso => {
            let factor = 10_i64.pow(api - iso);
            let (whole, rest) = (amount / factor, amount % factor);
            if rest.abs() * 2 >= factor {
                whole + rest.signum()
            } else {
                whole
            }
        }
        Some((api, iso)) => amount.saturating_mul(10_i64.pow(iso - api)),
        None => amount,
    }
}

/// A Meteroid amount as Stripe's API takes it; `None` when Stripe cannot take it exactly (MGA
/// with a fraction of an ariary, a three-decimal amount not ending in 0) or it overflows. Never
/// rounded: the charge must equal the invoice.
pub fn to_stripe(amount: i64, currency: &str) -> Option<i64> {
    match decimals(currency) {
        Some((api, iso)) if api > iso => amount.checked_mul(10_i64.pow(api - iso)),
        Some((api, iso)) => {
            let factor = 10_i64.pow(iso - api);
            (amount % factor == 0).then_some(amount / factor)
        }
        None if IN_TENS.iter().any(|c| c.eq_ignore_ascii_case(currency)) => {
            (amount % 10 == 0).then_some(amount)
        }
        None => Some(amount),
    }
}

#[cfg(test)]
mod tests {
    use super::{from_stripe, to_stripe};

    #[test]
    fn a_currency_stripe_counts_like_iso_is_unchanged() {
        for currency in ["EUR", "usd", "JPY", "KWD"] {
            assert_eq!(to_stripe(4900, currency), Some(4900), "{currency}");
            assert_eq!(from_stripe(4900, currency), 4900, "{currency}");
        }
        assert_eq!(to_stripe(i64::MAX, "EUR"), Some(i64::MAX));
    }

    #[test]
    fn icelandic_kronur_go_to_stripe_with_two_decimals() {
        assert_eq!(to_stripe(4900, "ISK"), Some(490_000));
        assert_eq!(to_stripe(4900, "isk"), Some(490_000));
        assert_eq!(to_stripe(-4900, "ISK"), Some(-490_000));
        assert_eq!(from_stripe(490_000, "ISK"), 4900);
        assert_eq!(from_stripe(490_000, "isk"), 4900);
        assert_eq!(from_stripe(490_050, "ISK"), 4901);
        assert_eq!(from_stripe(490_049, "ISK"), 4900);
        assert_eq!(to_stripe(i64::MAX, "ISK"), None);
        for amount in [0, 1, 4900, 99_999_999] {
            assert_eq!(
                from_stripe(to_stripe(amount, "ISK").unwrap(), "ISK"),
                amount
            );
        }
    }

    #[test]
    fn ugandan_shillings_go_to_stripe_with_two_decimals() {
        assert_eq!(to_stripe(2, "UGX"), Some(200));
        assert_eq!(to_stripe(37_000, "ugx"), Some(3_700_000));
        assert_eq!(from_stripe(3_700_000, "UGX"), 37_000);
        assert_eq!(from_stripe(150, "UGX"), 2);
        assert_eq!(from_stripe(-150, "UGX"), -2);
        assert_eq!(from_stripe(149, "UGX"), 1);
    }

    #[test]
    fn three_decimal_amounts_go_to_stripe_in_tens() {
        for currency in ["BHD", "JOD", "kwd", "OMR", "TND"] {
            assert_eq!(to_stripe(12_340, currency), Some(12_340), "{currency}");
            assert_eq!(to_stripe(-12_340, currency), Some(-12_340), "{currency}");
            assert_eq!(
                to_stripe(12_345, currency),
                None,
                "{currency} is never rounded"
            );
            assert_eq!(from_stripe(12_345, currency), 12_345, "{currency}");
        }
        assert_eq!(to_stripe(12_345, "EUR"), Some(12_345));
    }

    #[test]
    fn malagasy_ariary_go_to_stripe_in_whole_ariary() {
        assert_eq!(to_stripe(500_000, "MGA"), Some(5000));
        assert_eq!(to_stripe(500_000, "mga"), Some(5000));
        assert_eq!(to_stripe(-500_000, "MGA"), Some(-5000));
        assert_eq!(
            to_stripe(12_345, "MGA"),
            None,
            "a fraction of an ariary is never rounded"
        );
        assert_eq!(from_stripe(5000, "MGA"), 500_000);
        assert_eq!(from_stripe(5000, "mga"), 500_000);
        for amount in [0, 100, 500_000] {
            assert_eq!(
                from_stripe(to_stripe(amount, "MGA").unwrap(), "MGA"),
                amount
            );
        }
    }
}
