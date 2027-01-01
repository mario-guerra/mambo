//! Exact-substring secret redaction over strings and JSON values.

use serde_json::Value;

use crate::config::Secret;

/// Replacement text for every exact secret occurrence.
const REDACTED: &str = "[REDACTED]";

/// Redacts exact occurrences of a [`Secret`] token from text and JSON data.
///
/// The wrapped [`Secret`] keeps the token out of this type's `Debug`
/// rendering, so logging a `Redactor` never prints the credential.
#[derive(Debug, Clone)]
pub struct Redactor {
    secret: Secret,
}

impl Redactor {
    /// Build a redactor for the given lease-token wrapper.
    #[must_use]
    pub fn new(secret: &Secret) -> Self {
        Self {
            secret: secret.clone(),
        }
    }

    /// Replace every exact occurrence of the secret in `input` with
    /// `[REDACTED]`.
    #[must_use]
    pub fn redact(&self, input: &str) -> String {
        if self.secret.expose().is_empty() {
            input.to_owned()
        } else {
            input.replace(self.secret.expose(), REDACTED)
        }
    }

    /// Recursively replace every exact occurrence of the secret in every
    /// string leaf (and object key) of `value`.
    pub fn redact_value(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.redact(text),
            Value::Array(items) => {
                for item in items {
                    self.redact_value(item);
                }
            }
            Value::Object(map) => {
                let entries = std::mem::take(map);
                for (key, mut item) in entries {
                    self.redact_value(&mut item);
                    let key = self.redact(&key);
                    map.insert(key, item);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Map, json};

    use super::*;

    const PLACEHOLDER: &str = "test-placeholder";

    fn redactor() -> Redactor {
        let secret = Secret::new(PLACEHOLDER).expect("valid placeholder secret");
        Redactor::new(&secret)
    }

    #[test]
    fn redacts_exact_occurrences_in_strings() {
        let redactor = redactor();
        assert_eq!(
            redactor.redact(&format!("before {PLACEHOLDER} after")),
            "before [REDACTED] after"
        );
        assert_eq!(
            redactor.redact(&format!("{PLACEHOLDER}{PLACEHOLDER}")),
            "[REDACTED][REDACTED]"
        );
        assert_eq!(redactor.redact("no secret here"), "no secret here");
        let redacted = redactor.redact(&format!("prefix-{PLACEHOLDER}-suffix"));
        assert_eq!(redacted, "prefix-[REDACTED]-suffix");
        assert!(!redacted.contains(PLACEHOLDER));
    }

    #[test]
    fn recursively_redacts_nested_json_values() {
        let redactor = redactor();
        let mut token_keyed = Map::new();
        token_keyed.insert(PLACEHOLDER.to_owned(), json!("token-shaped key"));
        let mut nested = Map::new();
        nested.insert("items".to_owned(), json!(["clean"]));
        nested.insert(
            "token_field".to_owned(),
            json!(format!("inner {PLACEHOLDER}")),
        );
        nested.insert("token-keyed".to_owned(), Value::Object(token_keyed));
        let mut value = Map::new();
        value.insert("message".to_owned(), json!(format!("leaked {PLACEHOLDER}")));
        value.insert("nested".to_owned(), Value::Object(nested));
        value.insert(
            "array".to_owned(),
            json!(["clean", format!("{PLACEHOLDER} in array")]),
        );
        value.insert("count".to_owned(), json!(7));
        value.insert("flag".to_owned(), json!(true));
        value.insert("nothing".to_owned(), Value::Null);
        let mut value = Value::Object(value);

        redactor.redact_value(&mut value);
        let serialized = serde_json::to_string(&value).expect("serialize redacted value");

        assert!(
            !serialized.contains(PLACEHOLDER),
            "serialized: {serialized}"
        );
        assert!(serialized.contains("[REDACTED]"));
        assert_eq!(value["count"], json!(7));
        assert_eq!(value["flag"], json!(true));
        assert_eq!(value["nested"]["items"][0], "clean");
        assert_eq!(value["nested"]["token_field"], "inner [REDACTED]");
        assert_eq!(value["array"][1], "[REDACTED] in array");
    }

    #[test]
    fn serialized_event_value_does_not_retain_the_placeholder() {
        let redactor = redactor();
        let mut event_value = json!({
            "type": "error",
            "code": "protocol",
            "message": format!("gateway echoed Bearer {PLACEHOLDER}")
        });
        redactor.redact_value(&mut event_value);
        let line = serde_json::to_string(&event_value).expect("serialize event value");
        assert!(!line.contains(PLACEHOLDER), "line: {line}");
        assert!(line.contains("[REDACTED]"));
    }

    #[test]
    fn debug_rendering_does_not_expose_the_secret() {
        let redactor = redactor();
        let rendered = format!("{redactor:?}");
        assert!(!rendered.contains(PLACEHOLDER));
        assert!(rendered.contains("[REDACTED]"));
    }
}
