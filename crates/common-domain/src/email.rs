/// Canonical form of a login email: what accounts are stored and matched under.
pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// RFC 2606 reserved TLDs: seeded and sandbox customers use them, nothing is ever delivered.
pub fn is_test_address(email: &str) -> bool {
    let email = email.trim().to_ascii_lowercase();
    email.ends_with(".test") || email.ends_with(".invalid")
}

#[cfg(test)]
mod tests {
    use super::{is_test_address, normalize_email};

    #[test]
    fn trims_and_lowercases() {
        assert_eq!(normalize_email("  Alice@Acme.COM "), "alice@acme.com");
        assert_eq!(normalize_email("bob@acme.com"), "bob@acme.com");
    }

    #[test]
    fn only_reserved_test_domains_are_test_addresses() {
        assert!(is_test_address("ops@acme.test"));
        assert!(is_test_address("x@y.INVALID"));
        assert!(!is_test_address("someone@testing.com"));
    }
}
