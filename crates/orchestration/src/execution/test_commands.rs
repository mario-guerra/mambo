//! Deterministic test-command registry v2 (SALSA-3-43; supersedes the
//! single-command v1 registry of SALSA-2-11/E-SALSA-2-11-04).
//!
//! `config/test-commands.v2.toml` is the sole source of truth for the
//! execution test stage: exact-match key = target repository (the
//! substring before the final `@` of the sole validated `target_refs`
//! entry), value = an ORDERED list of `{argv, cwd}` commands. Resolution
//! is a deterministic exact-key lookup — no fallbacks, no precedence
//! chains, no convention probing. Absent, duplicate, or malformed
//! entries fail closed BEFORE dispatch, and a registry still declaring
//! the superseded `test-commands.v1` version refuses with a version
//! error (never a silent single-command fallback). The resolved list
//! serializes as `test-command.v2`
//! (`{"commands":[{"argv":[...],"cwd":"..."},...]}`), is validated
//! through the runner's own strict
//! `stage_runner::adapters::parse_test_commands`, and is CAS-persisted
//! at dispatch. No model ever selects or edits a test command.

use serde::Deserialize;

pub const TEST_COMMANDS_VERSION: &str = "test-commands.v2";

#[derive(Debug, PartialEq, Eq)]
pub enum TestCommandError {
    /// Malformed TOML or a shape the version does not declare.
    Malformed(String),
    /// The registry declares a version this loader does not support
    /// (including the superseded `test-commands.v1`).
    UnsupportedVersion(String),
    /// No entry exists for the repository key (fail closed, no fallback).
    MissingRepository(String),
    /// The resolved command list failed the runner's strict validation.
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
                "test-commands registry declares unsupported version {version:?} \
                 (this loader supports only {TEST_COMMANDS_VERSION:?})"
            ),
            Self::MissingRepository(repository) => write!(
                formatter,
                "test-commands registry has no entry for repository {repository:?}"
            ),
            Self::InvalidCommand(detail) => {
                write!(formatter, "resolved test command list is invalid: {detail}")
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
    commands: Vec<Command>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    argv: Vec<String>,
    cwd: String,
}

/// Resolves the exact repository key against the registry bytes and
/// returns the canonical `test-command.v2` JSON bytes (the ordered
/// command list), already validated by
/// `stage_runner::adapters::parse_test_commands`.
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
    let commands: Vec<serde_json::Value> = entry
        .commands
        .iter()
        .map(|command| {
            serde_json::json!({
                "argv": command.argv,
                "cwd": command.cwd,
            })
        })
        .collect();
    let bytes = serde_json::to_vec(&serde_json::json!({ "commands": commands }))
        .map_err(|error| TestCommandError::Malformed(error.to_string()))?;
    // Final validation through the runner's own strict parser: the exact
    // bytes persisted to CAS are the exact bytes the runner will accept.
    stage_runner::adapters::parse_test_commands(&bytes)
        .map_err(TestCommandError::InvalidCommand)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{TestCommandError, resolve_test_command};

    const REGISTRY: &str = r#"
version = "test-commands.v2"

[[repositories."mario-guerra/mambo".commands]]
argv = ["cargo", "test", "--workspace"]
cwd = "crates"

[[repositories."mario-guerra/mambo".commands]]
argv = ["npm", "test"]
cwd = "products/video-call-evaluation"
"#;

    #[test]
    fn resolves_exact_repository_key_to_validated_ordered_bytes() {
        let bytes = resolve_test_command(REGISTRY.as_bytes(), "mario-guerra/mambo").unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let commands = value["commands"].as_array().unwrap();
        assert_eq!(commands.len(), 2, "order and arity preserved");
        assert_eq!(commands[0]["argv"][0], "cargo");
        assert_eq!(commands[0]["cwd"], "crates");
        assert_eq!(commands[1]["argv"][0], "npm");
        assert_eq!(commands[1]["cwd"], "products/video-call-evaluation");
        stage_runner::adapters::parse_test_commands(&bytes).unwrap();
    }

    #[test]
    fn missing_repository_fails_closed_without_fallback() {
        assert_eq!(
            resolve_test_command(REGISTRY.as_bytes(), "other/repo"),
            Err(TestCommandError::MissingRepository("other/repo".to_owned()))
        );
    }

    #[test]
    fn v1_registry_file_refuses_with_a_version_error() {
        // The exact superseded v1 shape: single-command entries under a
        // v1 version marker. The loader must refuse on the version, never
        // fall back to parsing the single-command shape.
        let v1 = r#"
version = "test-commands.v1"

[repositories."mario-guerra/mambo"]
argv = ["cargo", "test", "--workspace"]
cwd = "crates"
"#;
        assert_eq!(
            resolve_test_command(v1.as_bytes(), "mario-guerra/mambo"),
            Err(TestCommandError::UnsupportedVersion(
                "test-commands.v1".to_owned()
            ))
        );
    }

    #[test]
    fn unknown_future_version_fails_closed() {
        let registry = REGISTRY.replace("test-commands.v2", "test-commands.v3");
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(TestCommandError::UnsupportedVersion(_))
        ));
    }

    #[test]
    fn duplicate_repository_keys_fail_closed_as_malformed() {
        let registry =
            format!("{REGISTRY}\n[repositories.\"mario-guerra/mambo\"]\ncommands = []\n");
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(TestCommandError::Malformed(_))
        ));
    }

    #[test]
    fn empty_command_list_fails_the_runner_validation() {
        let registry = r#"
version = "test-commands.v2"

[repositories."mario-guerra/mambo"]
commands = []
"#;
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(TestCommandError::InvalidCommand(_))
        ));
    }

    #[test]
    fn invalid_argv_fails_the_runner_validation() {
        let registry = r#"
version = "test-commands.v2"

[[repositories."mario-guerra/mambo".commands]]
argv = []
cwd = "."
"#;
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(TestCommandError::InvalidCommand(_))
        ));
    }

    #[test]
    fn unknown_fields_fail_closed() {
        let registry = r#"
version = "test-commands.v2"

[[repositories."mario-guerra/mambo".commands]]
argv = ["true"]
cwd = "."
shell = "bash -c"
"#;
        assert!(matches!(
            resolve_test_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(TestCommandError::Malformed(_))
        ));
    }

    /// AC4 (SALSA-3-43): the SHIPPED registry resolves `mario-guerra/mambo`
    /// to exactly the ordered offline commands, in order. The `npm run lint`
    /// entry is temporarily withdrawn (see config/test-commands.v2.toml:
    /// re-add once no in-flight program pins a pre-e8938f6 base). The e2e
    /// smoke entry is intentionally absent until the product ships
    /// `test:e2e` (MAMBO-10-05, ticket §4). The v4 block opens with its
    /// `pnpm install --frozen-lockfile --ignore-workspace` entry, so that
    /// product's build/test/lint entries always run against the locked
    /// dependency set installed inside the product root.
    #[test]
    fn shipped_registry_resolves_mambo_to_the_ordered_offline_commands() {
        let shipped = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/test-commands.v2.toml"
        ))
        .expect("shipped registry exists");
        let bytes = resolve_test_command(&shipped, "mario-guerra/mambo").unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let commands = value["commands"].as_array().unwrap();
        let expected: [(&[&str], &str); 20] = [
            (&["cargo", "test", "--workspace"], "crates"),
            (&["npm", "ci"], "products/video-call-evaluation"),
            (&["npm", "test"], "products/video-call-evaluation"),
            (&["npm", "run", "build"], "products/video-call-evaluation"),
            (&["npm", "ci"], "products/video-call-evaluation-v2"),
            (&["npm", "test"], "products/video-call-evaluation-v2"),
            (&["npm", "run", "lint"], "products/video-call-evaluation-v2"),
            (
                &["npm", "run", "build"],
                "products/video-call-evaluation-v2",
            ),
            (&["npm", "ci"], "products/video-call-evaluation-v3"),
            (&["npm", "test"], "products/video-call-evaluation-v3"),
            (&["npm", "run", "lint"], "products/video-call-evaluation-v3"),
            (
                &["npm", "run", "build"],
                "products/video-call-evaluation-v3",
            ),
            (
                &["pnpm", "install", "--frozen-lockfile", "--ignore-workspace"],
                "products/video-call-evaluation-v4",
            ),
            (
                &["pnpm", "run", "build"],
                "products/video-call-evaluation-v4",
            ),
            (
                &["pnpm", "run", "test"],
                "products/video-call-evaluation-v4",
            ),
            (
                &["pnpm", "run", "lint"],
                "products/video-call-evaluation-v4",
            ),
            (
                &["pnpm", "install", "--frozen-lockfile", "--ignore-workspace"],
                "products/video-call-evaluation-v5",
            ),
            (
                &["pnpm", "run", "build"],
                "products/video-call-evaluation-v5",
            ),
            (
                &["pnpm", "run", "test"],
                "products/video-call-evaluation-v5",
            ),
            (
                &["pnpm", "run", "lint"],
                "products/video-call-evaluation-v5",
            ),
        ];
        assert_eq!(commands.len(), expected.len());
        for (command, (argv, cwd)) in commands.iter().zip(expected) {
            let got_argv: Vec<&str> = command["argv"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item.as_str().unwrap())
                .collect();
            assert_eq!(got_argv, argv);
            assert_eq!(command["cwd"], cwd);
        }
        assert!(
            !serde_json::to_string(&value).unwrap().contains("test:e2e"),
            "the e2e smoke entry ships only with MAMBO-10-05 (ticket §4)"
        );
    }
}
