//! Which VAT numbers VIES can verify. The verification itself calls VIES and lives in
//! `meteroid-tax`.

/// Member-state codes covered by VIES (EU-27, Greece as `EL`, plus Northern
/// Ireland `XI`). Notably excludes `GB`, `CH`, `NO`, which are not part of VIES.
pub const VIES_COUNTRIES: &[&str] = &[
    "AT", "BE", "BG", "CY", "CZ", "DE", "DK", "EE", "EL", "ES", "FI", "FR", "HR", "HU", "IE", "IT",
    "LT", "LU", "LV", "MT", "NL", "PL", "PT", "RO", "SE", "SI", "SK", "XI",
];

/// A VAT number split into its 2-letter country prefix and the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VatNumberParts<'a> {
    pub country: &'a str,
    pub number: &'a str,
}

impl VatNumberParts<'_> {
    /// Whether VIES covers the number's country.
    pub fn in_vies(&self) -> bool {
        VIES_COUNTRIES.contains(&self.country)
    }
}

/// Whether a VAT number belongs to a country VIES can verify (EU-27 + `XI`).
/// Used to decide whether external validation is worth attempting at all.
pub fn is_vies_eligible(vat_number: &str) -> bool {
    split_vat_number(vat_number).is_some_and(|parts| parts.in_vies())
}

/// Splits a full VAT number into its 2-letter country prefix and the remainder.
pub fn split_vat_number(vat_number: &str) -> Option<VatNumberParts<'_>> {
    let trimmed = vat_number.trim();
    if trimmed.len() < 3 || !trimmed.is_char_boundary(2) {
        return None;
    }
    let (country, number) = trimmed.split_at(2);
    Some(VatNumberParts { country, number })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_vat_number() {
        assert_eq!(
            split_vat_number("FR12345678901"),
            Some(VatNumberParts {
                country: "FR",
                number: "12345678901"
            })
        );
        assert_eq!(
            split_vat_number(" DE123456789 "),
            Some(VatNumberParts {
                country: "DE",
                number: "123456789"
            })
        );
        assert_eq!(split_vat_number("FR"), None);
        assert_eq!(split_vat_number(""), None);
    }
}
