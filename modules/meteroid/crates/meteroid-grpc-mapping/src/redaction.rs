//! Stored outbound secrets (webhook URLs, tokens) shown to callers who may read but not manage
//! them: a hint recognisable at a glance, which an edit sends back to keep the stored value.

use serde_json::Value;

const HIDDEN: char = '…';

/// The scheme and host of a URL, and the last 4 characters of a long enough value.
pub fn secret_hint(value: &str) -> String {
    let value = value.trim();
    let count = value.chars().count();
    let tail: String = if count > 12 {
        value.chars().skip(count - 4).collect()
    } else {
        String::new()
    };
    match value.split_once("://") {
        Some((scheme, rest)) => {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            let host = authority.rsplit('@').next().unwrap_or_default();
            format!("{scheme}://{host}/{HIDDEN}{tail}")
        }
        None => format!("{HIDDEN}{tail}"),
    }
}

/// `submitted`, or `stored` when `submitted` is the hint a read showed for it.
pub fn restore_secret(submitted: &str, stored: &str) -> String {
    if submitted == secret_hint(stored) {
        stored.to_string()
    } else {
        submitted.to_string()
    }
}

/// Replaces the string values of `keys` in a JSON object by their hint.
pub fn redact_keys(config: &mut Value, keys: &[&str]) {
    if let Some(object) = config.as_object_mut() {
        for key in keys {
            if let Some(Value::String(secret)) = object.get_mut(*key) {
                *secret = secret_hint(secret);
            }
        }
    }
}

/// Puts back the stored value of each of `keys` that `submitted` carries as its hint.
pub fn restore_keys(submitted: &mut Value, stored: &Value, keys: &[&str]) {
    let Some(object) = submitted.as_object_mut() else {
        return;
    };
    for key in keys {
        if let (Some(Value::String(new)), Some(Value::String(old))) =
            (object.get_mut(*key), stored.get(*key))
        {
            *new = restore_secret(new, old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SLACK: &str = "https://hooks.slack.com/services/T000/B000/XXXXabcd";

    #[test]
    fn a_hint_keeps_the_host_and_the_last_characters_only() {
        let hint = secret_hint(SLACK);
        assert_eq!(hint, "https://hooks.slack.com/…abcd");
        assert!(!hint.contains("T000"));
        assert_eq!(
            secret_hint("https://user:pass@example.com/hook?token=abcdefgh1234"),
            "https://example.com/…1234"
        );
        assert_eq!(secret_hint("short"), "…");
        assert_eq!(secret_hint("xoxb-0123456789-wxyz"), "…wxyz");
    }

    #[test]
    fn the_hint_sent_back_keeps_the_stored_secret() {
        assert_eq!(restore_secret(&secret_hint(SLACK), SLACK), SLACK);
        let replaced = "https://hooks.slack.com/services/T000/B000/YYYY";
        assert_eq!(restore_secret(replaced, SLACK), replaced);
    }

    #[test]
    fn configs_redact_and_restore_by_key() {
        let stored = json!({"url": SLACK, "template": "{{name}}"});
        let mut shown = stored.clone();
        redact_keys(&mut shown, &["url", "token"]);
        assert_eq!(shown["url"], "https://hooks.slack.com/…abcd");
        assert_eq!(shown["template"], "{{name}}");

        let mut edited = shown.clone();
        edited["template"] = json!("{{severity}}");
        restore_keys(&mut edited, &stored, &["url", "token"]);
        assert_eq!(edited["url"], SLACK);
        assert_eq!(edited["template"], "{{severity}}");
    }
}
