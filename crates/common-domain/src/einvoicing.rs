//! BT-34 / BT-49 — where a party receives e-invoices.

use en16931::codes::guard;
use serde::{Deserialize, Serialize};
use std::fmt;

/// CEF EAS `0225`: an address in the French e-invoicing (PPF) directory.
pub const EAS_FR_DIRECTORY: &str = "0225";

const MAX_VALUE_LEN: usize = 256;

/// An electronic address under a CEF EAS scheme, e.g. `0225` + `552100554_55210055400013`.
///
/// Built through [`ElectronicAddress::parse`] from operator input. Values read back from
/// our own storage were parsed on their way in, so [`ElectronicAddress::from_stored`]
/// does not check them again: a scheme later withdrawn from the list still loads.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ElectronicAddress {
    scheme: String,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElectronicAddressError {
    Scheme(String),
    EmptyValue,
    ValueTooLong,
    Whitespace,
    Value(String),
}

impl fmt::Display for ElectronicAddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scheme(e) | Self::Value(e) => write!(f, "{e}"),
            Self::EmptyValue => write!(f, "the electronic address must not be empty"),
            Self::ValueTooLong => write!(
                f,
                "the electronic address must be at most {MAX_VALUE_LEN} characters"
            ),
            Self::Whitespace => write!(f, "the electronic address must not contain spaces"),
        }
    }
}

impl std::error::Error for ElectronicAddressError {}

impl ElectronicAddress {
    pub fn parse(scheme: &str, value: &str) -> Result<Self, ElectronicAddressError> {
        let scheme = scheme.trim().to_ascii_uppercase();
        let value = value.trim();

        guard::eas(&scheme).map_err(|e| ElectronicAddressError::Scheme(e.to_string()))?;
        if value.is_empty() {
            return Err(ElectronicAddressError::EmptyValue);
        }
        if value.chars().count() > MAX_VALUE_LEN {
            return Err(ElectronicAddressError::ValueTooLong);
        }
        if value.chars().any(char::is_whitespace) {
            return Err(ElectronicAddressError::Whitespace);
        }
        guard::eas_value(&scheme, value)
            .map_err(|e| ElectronicAddressError::Value(e.to_string()))?;
        if scheme == EAS_FR_DIRECTORY {
            french_directory_problem(value)
                .map_or(Ok(()), |p| Err(ElectronicAddressError::Value(p)))?;
        }

        Ok(Self {
            scheme,
            value: value.to_owned(),
        })
    }

    /// Parses an optional pair, where both halves blank means no address.
    pub fn parse_optional(
        scheme: Option<&str>,
        value: Option<&str>,
    ) -> Result<Option<Self>, ElectronicAddressError> {
        let scheme = scheme.map(str::trim).filter(|s| !s.is_empty());
        let value = value.map(str::trim).filter(|v| !v.is_empty());
        match (scheme, value) {
            (None, None) => Ok(None),
            (None, Some(_)) => Err(ElectronicAddressError::Scheme(
                "an electronic address needs a scheme".to_owned(),
            )),
            (Some(_), None) => Err(ElectronicAddressError::EmptyValue),
            (Some(scheme), Some(value)) => Self::parse(scheme, value).map(Some),
        }
    }

    /// The pair as stored; the database keeps both halves set or both null.
    pub fn from_stored(scheme: Option<String>, value: Option<String>) -> Option<Self> {
        Some(Self {
            scheme: scheme?,
            value: value?,
        })
    }

    /// `(scheme, value)` columns for an optional address.
    pub fn to_stored(address: Option<&Self>) -> (Option<String>, Option<String>) {
        address.map_or((None, None), |a| {
            (Some(a.scheme.clone()), Some(a.value.clone()))
        })
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// The SIREN an address in the French directory starts with.
    pub fn french_siren(&self) -> Option<&str> {
        (self.scheme == EAS_FR_DIRECTORY).then(|| self.value.split('_').next().unwrap_or_default())
    }
}

impl fmt::Display for ElectronicAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.scheme, self.value)
    }
}

/// `SIREN` or `SIREN_XXX` (XP Z12-012, BR-FR-12/13), in `A-Z a-z 0-9 - _ .` (BR-FR-23) and
/// at most 125 characters (BR-FR-25). A 14-digit part right after the SIREN is a SIRET,
/// which must belong to it (BR-FR-09).
fn french_directory_problem(value: &str) -> Option<String> {
    const MAX_LEN: usize = 125;
    let siren = value.get(..9).unwrap_or(value);
    let rest = value.get(9..).unwrap_or_default();

    if value.len() > MAX_LEN {
        return Some(format!(
            "a French directory address is at most {MAX_LEN} characters"
        ));
    }
    if let Some(c) = value
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
    {
        return Some(format!(
            "a French directory address only uses letters, digits, '-', '_' and '.', not '{c}'"
        ));
    }
    if !(siren.len() == 9 && siren.bytes().all(|b| b.is_ascii_digit())) {
        return Some(format!(
            "a French directory address starts with a SIREN (9 digits), not \"{value}\""
        ));
    }
    if rest.is_empty() {
        return None;
    }
    let Some(suffix) = rest.strip_prefix('_').filter(|suffix| !suffix.is_empty()) else {
        return Some("a French directory address is SIREN or SIREN_XXX".to_owned());
    };
    let siret = suffix.split('_').next().unwrap_or_default();
    (siret.len() == 14 && siret.bytes().all(|b| b.is_ascii_digit()) && !siret.starts_with(siren))
        .then(|| format!("the SIRET {siret} does not belong to the SIREN {siren}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_directory_addresses() {
        for ok in [
            "552100554",
            "552100554_55210055400013",
            "552100554_55210055400013_COMPTA",
            "552100554_FACTURES",
            "552100554_achats.paris-1",
            "552100554_55210055400013_SERVICE_ACHATS",
        ] {
            assert!(ElectronicAddress::parse("0225", ok).is_ok(), "{ok}");
        }
        for bad in [
            "55210055",
            "5521005540",
            "552100554_",
            "552100554_88912345600015",
            "552100554_SERVICE/ACHATS",
            "552100554_COMPTABILITÉ",
            "SIREN",
        ] {
            assert!(ElectronicAddress::parse("0225", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn scheme_is_checked_against_eas_and_normalized() {
        let em = ElectronicAddress::parse(" em ", " billing@acme.fr ").unwrap();
        assert_eq!((em.scheme(), em.value()), ("EM", "billing@acme.fr"));

        let withdrawn = ElectronicAddress::parse("9958", "991-01234-56").unwrap_err();
        assert!(withdrawn.to_string().contains("0204"), "{withdrawn}");
        assert!(ElectronicAddress::parse("XX", "abc").is_err());
    }

    #[test]
    fn value_shape() {
        assert_eq!(
            ElectronicAddress::parse("EM", "a b@c.d"),
            Err(ElectronicAddressError::Whitespace)
        );
        assert!(ElectronicAddress::parse("0088", "4012345000008").is_err());
        assert!(ElectronicAddress::parse("0088", "4012345000009").is_ok());

        let at_limit = format!("552100554_{}", "A".repeat(115));
        assert!(ElectronicAddress::parse("0225", &at_limit).is_ok());
        assert!(ElectronicAddress::parse("0225", &format!("{at_limit}A")).is_err());
    }

    #[test]
    fn optional_pair() {
        assert_eq!(ElectronicAddress::parse_optional(Some(" "), None), Ok(None));
        assert!(ElectronicAddress::parse_optional(None, Some("552100554")).is_err());
        assert!(ElectronicAddress::parse_optional(Some("0225"), Some("")).is_err());
    }

    #[test]
    fn french_siren() {
        let a = ElectronicAddress::parse("0225", "552100554_55210055400013").unwrap();
        assert_eq!(a.french_siren(), Some("552100554"));
        assert_eq!(
            ElectronicAddress::parse("EM", "a@b.c")
                .unwrap()
                .french_siren(),
            None
        );
    }
}
