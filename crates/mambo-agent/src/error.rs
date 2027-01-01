//! Typed error values for `mambo-agent`.

use std::fmt;

use serde::Serialize;

use crate::config::Secret;

/// Closed set of terminal error codes carried by [`AgentError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentErrorCode {
    /// CLI, environment, or instruction configuration was rejected.
    Config,
    /// The gateway response or wire payload was malformed.
    Protocol,
    /// A timeout, connect, send, or receive failure occurred.
    Transport,
    /// The gateway reported an exhausted stage budget.
    BudgetStop,
    /// The configured turn ceiling was reached.
    TurnCap,
    /// The doom-loop guard aborted the session.
    DoomLoop,
    /// Reserved for the T2 tools slice; no T2 tool behavior ships here.
    ToolFatal,
}

impl AgentErrorCode {
    /// Stable wire spelling used in typed JSONL events and error lines.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Protocol => "protocol",
            Self::Transport => "transport",
            Self::BudgetStop => "budget_stop",
            Self::TurnCap => "turn_cap",
            Self::DoomLoop => "doom_loop",
            Self::ToolFatal => "tool_fatal",
        }
    }
}

/// Error value carrying a code and a message.
///
/// Errors whose upstream text may contain the lease token are constructed via
/// [`AgentError::redacted`], which strips every occurrence of the token from
/// the message before the value exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentError {
    code: AgentErrorCode,
    message: String,
}

impl AgentError {
    /// Construct an error from text already known to be secret-free.
    #[must_use]
    pub fn new(code: AgentErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// Construct an error with every occurrence of the lease token redacted.
    #[must_use]
    pub fn redacted(code: AgentErrorCode, message: impl Into<String>, secret: &Secret) -> Self {
        let message = secret.redact(&message.into());
        Self { code, message }
    }

    /// The closed error code.
    #[must_use]
    pub const fn code(&self) -> AgentErrorCode {
        self.code
    }

    /// The human-readable, redacted message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// One compact JSON line for the terminal `error` event.
    #[must_use]
    pub fn event_line(&self) -> String {
        #[derive(Serialize)]
        struct ErrorEvent<'a> {
            #[serde(rename = "type")]
            kind: &'static str,
            code: &'a str,
            message: &'a str,
        }

        serde_json::to_string(&ErrorEvent {
            kind: "error",
            code: self.code.as_str(),
            message: &self.message,
        })
        .unwrap_or_else(|_| {
            "{\"type\":\"error\",\"code\":\"protocol\",\"message\":\"unserializable error\"}"
                .to_owned()
        })
    }
}

impl fmt::Display for AgentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for AgentError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_spell_the_frozen_wire_values() {
        assert_eq!(AgentErrorCode::Config.as_str(), "config");
        assert_eq!(AgentErrorCode::Protocol.as_str(), "protocol");
        assert_eq!(AgentErrorCode::Transport.as_str(), "transport");
        assert_eq!(AgentErrorCode::BudgetStop.as_str(), "budget_stop");
        assert_eq!(AgentErrorCode::TurnCap.as_str(), "turn_cap");
        assert_eq!(AgentErrorCode::DoomLoop.as_str(), "doom_loop");
        assert_eq!(AgentErrorCode::ToolFatal.as_str(), "tool_fatal");
    }

    #[test]
    fn redacted_construction_strips_the_lease_token() {
        let secret = Secret::new("test-token-placeholder").expect("valid secret");
        let error = AgentError::redacted(
            AgentErrorCode::Protocol,
            "upstream echoed Bearer test-token-placeholder in the body",
            &secret,
        );
        assert_eq!(error.code(), AgentErrorCode::Protocol);
        assert!(!error.message().contains("test-token-placeholder"));
        assert!(error.message().contains("[REDACTED]"));
        assert!(!error.to_string().contains("test-token-placeholder"));
    }

    #[test]
    fn event_line_is_one_compact_json_object_with_code_and_message() {
        let error = AgentError::new(AgentErrorCode::Config, "line one\nline two");
        let line = error.event_line();
        assert!(!line.contains('\n'));
        let parsed: serde_json::Value = serde_json::from_str(&line).expect("valid JSON line");
        assert_eq!(parsed["type"], "error");
        assert_eq!(parsed["code"], "config");
        assert_eq!(parsed["message"], "line one\nline two");
    }
}
