//! Deterministic test-command registry (SALSA-2-11, E-SALSA-2-11-04).
//!
//! `config/test-commands.v1.toml` is the sole source of truth for the
//! execution test command: exact-match key = target repository (the
//! substring before the final `@` of the sole validated `target_refs`
//! entry), value = `{argv, cwd}`. Resolution is a deterministic
//! exact-key lookup — no fallbacks, no precedence chains, no convention
//! probing. Absent, duplicate, or malformed entries fail closed BEFORE
//! dispatch. The resolved command serializes as `test-command.v1`
//! (`{"argv":[...],"cwd":"..."}`), is validated through the runner's own
//! strict `stage_runner::adapters::parse_test_command`, and is
//! CAS-persisted at dispatch. No model ever selects or edits the command.

use serde::Deserialize;

pub const TEST_COMMANDS_VERSION: &str = "test-commands.v1";

#[derive(Debug, PartialEq, Eq)]
pub enum TestCommandError {
    /// Malformed TOML or a shape the version does not declare.
    Malformed(String),
    /// The registry declares a version this loader does not support.
    UnsupportedVersion(String),
    /// No entry exists for the repository key (fail closed, no fallback).
    MissingRepository(String),
    /// The resolved command failed the runner's strict validation.
    InvalidCommand(String),
}

impl std::fmt::Display for TestCommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(detail) => {
                write!(formatter, "test-commands registry is malformed: {detail}")
            }
            Self::UnsupportedVersion(version) => write!(
                formatter,
                "test-commands registry declares unsupported version {version:?}"
            ),
            Self::MissingRepository(repository) => write!(
                formatter,
                "test-commands registry has no entry for repository {repository:?}"
            ),
            Self::InvalidCommand(detail) => {
                write!(formatter, "resolved test command is invalid: {detail}")
            }
        }
    }
}

impl std::error::Error for TestCommandError {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: String,
    #[serde(default)]
    repositories: toml::value::Table,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    argv: Vec<String>,
    cwd: String,
}

/// Resolves the exact repository key against the registry bytes and
/// returns the canonical `test-command.v1` JSON bytes, already validated
/// by `stage_runner::adapters::parse_test_command`.
pub fn resolve_test_command(
    registry_toml: &[u8],
    repository_key: &str,
) -> Result<Vec<u8>, TestCommandError> {
    let text = std::str::from_utf8(registry_toml)
        .map_err(|error| TestCommandError::Malformed(error.to_string()))?;
    let registry: Registry =
        toml::from_str(text).map_err(|error| TestCommandError::Malformed(error.to_string()))?;
    if registry.version != TEST_COMMANDS_VERSION {
        return Err(TestCommandError::UnsupportedVersion(registry.version));
    }
    // TOML tables cannot carry duplicate keys (the parser rejects them),
    // so key uniqueness is already fail-closed by the strict parse above.
    let value = registry
        .repositories
        .get(repository_key)
        .ok_or_else(|| TestCommandError::MissingRepository(repository_key.to_owned()))?;
    let entry: Entry = value
        .clone()
        .try_into()
        .map_err(|error: toml::de::Error| TestCommandError::Malformed(error.to_string()))?;
    let bytes = serde_json::to_vec(&serde_json::json!({
        "argv": entry.argv,
        "cwd": entry.cwd,
    }))
    .map_err(|error| TestCommandError::Malformed(error.to_string()))?;
    // Final validation through the runner's own strict parser: the exact
    // bytes persisted to CAS are the exact bytes the runner will accept.
    stage_runner::adapters::parse_test_command(&bytes).map_err(TestCommandError::InvalidCommand)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{TestCommandError, resolve_test_command};

    const REGISTRY: &str = r#"
version = "test-commands.v1"

[repositories."mario-guerra/salsa"]
argv = ["cargo", "test", "--workspace"]
cwd = "crates"
"#;

    #[test]
    fn resolves_exact_repository_key_to_validated_bytes() {
        let bytes = resolve_test_command(REGISTRY.as_bytes(), "mario-guerra/salsa").unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["argv"][0], "cargo");
        assert_eq!(value["cwd"], "crates");
        stage_runner::adapters::parse_test_command(&bytes).unwrap();
    }

    #[test]
    fn missing_repository_fails_closed_without_fallback() {
        assert_eq!(
            resolve_test_command(REGISTRY.as_bytes(), "other/repo"),
            Err(TestCommandError::MissingRepository("other/repo".to_owned()))
        );
    }

    #[test]
    fn unsupported_version_fails_closed() {
        let registry = REGISTRY.replace("test-commands.v1", "test-commands.v2");
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/salsa"),
            Err(TestCommandError::UnsupportedVersion(_))
        ));
    }

    #[test]
    fn duplicate_repository_keys_fail_closed_as_malformed() {
        let registry = format!(
            "{REGISTRY}\n[repositories.\"mario-guerra/salsa\"]\nargv = [\"true\"]\ncwd = \".\"\n"
        );
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/salsa"),
            Err(TestCommandError::Malformed(_))
        ));
    }

    #[test]
    fn invalid_argv_fails_the_runner_validation() {
        let registry = r#"
version = "test-commands.v1"

[repositories."mario-guerra/salsa"]
argv = []
cwd = "."
"#;
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/salsa"),
            Err(TestCommandError::InvalidCommand(_))
        ));
    }

    #[test]
    fn unknown_fields_fail_closed() {
        let registry = r#"
version = "test-commands.v1"

[repositories."mario-guerra/salsa"]
argv = ["true"]
cwd = "."
shell = "bash -c"
"#;
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/salsa"),
            Err(TestCommandError::Malformed(_))
        ));
    }
}
