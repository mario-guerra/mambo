fn json_string(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len() + 2);
    encoded.push('"');
    for character in value.chars() {
        match character {
            '"' => encoded.push_str("\\\""),
            '\\' => encoded.push_str("\\\\"),
            '\n' => encoded.push_str("\\n"),
            '\r' => encoded.push_str("\\r"),
            '\t' => encoded.push_str("\\t"),
            value if value.is_control() => {
                encoded.push_str(&format!("\\u{:04x}", u32::from(value)));
            }
            value => encoded.push(value),
        }
    }
    encoded.push('"');
    encoded
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticSegment(String);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaSegment(String);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSegment(String);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicSegment(String);

macro_rules! segment {
    ($name:ident) => {
        impl $name {
            pub fn new(content: impl Into<String>) -> Self {
                Self(content.into())
            }
        }
    };
}
segment!(StaticSegment);
segment!(SchemaSegment);
segment!(ContextSegment);
segment!(DynamicSegment);

/// Four segments whose private fields make volatility order unrepresentable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptAssembly {
    static_segment: StaticSegment,
    schema_segment: SchemaSegment,
    context_segment: ContextSegment,
    dynamic_segment: DynamicSegment,
}

impl PromptAssembly {
    pub fn new(
        static_segment: StaticSegment,
        schema_segment: SchemaSegment,
        context_segment: ContextSegment,
        dynamic_segment: DynamicSegment,
    ) -> Self {
        Self {
            static_segment,
            schema_segment,
            context_segment,
            dynamic_segment,
        }
    }

    /// Serialized bytes through the context segment, excluding all dynamic data.
    pub fn stable_prefix(&self) -> Vec<u8> {
        format!(
            "[{{\"role\":\"system\",\"content\":{}}},{{\"role\":\"system\",\"content\":{}}},{{\"role\":\"user\",\"content\":{}}}",
            json_string(&self.static_segment.0),
            json_string(&self.schema_segment.0),
            json_string(&self.context_segment.0),
        )
        .into_bytes()
    }

    pub(crate) fn messages_json(&self) -> String {
        let prefix = String::from_utf8(self.stable_prefix())
            .expect("prompt serialization emits valid UTF-8");
        format!(
            "{prefix},{{\"role\":\"user\",\"content\":{}}}]",
            json_string(&self.dynamic_segment.0)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(request_id: &str) -> PromptAssembly {
        PromptAssembly::new(
            StaticSegment::new("persona"),
            SchemaSegment::new("schema"),
            ContextSegment::new("artifact"),
            DynamicSegment::new(format!("request={request_id}")),
        )
    }

    #[test]
    fn dynamic_metadata_does_not_change_prefix_through_context() {
        let first = prompt("first");
        let second = prompt("second");
        assert_eq!(first.stable_prefix(), second.stable_prefix());
        assert_ne!(first.messages_json(), second.messages_json());
    }
}
