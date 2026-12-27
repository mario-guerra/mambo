//! Deterministic verification-profile registry (MAMBO-3-49, ADR-0013
//! mechanical core).
//!
//! `config/verification-profiles.v1.toml` is the sole source of truth for
//! the execution verify stage: exact-match key = target repository (the
//! substring before the final `@` of the sole validated `target_refs`
//! entry), value = a profile id plus an ORDERED list of `{argv, cwd}`
//! commands whose clean pass is exit 0 for every command (the commands
//! carry their own warnings-as-errors flags, so exit 0 means zero
//! warnings). Resolution is a deterministic exact-key lookup — no
//! fallbacks, no precedence chains, no convention probing. Absent,
//! duplicate, or malformed entries fail closed BEFORE dispatch. The
//! resolved profile serializes as `verify-command.v1`
//! (`{"profile":"...","commands":[{"argv":[...],"cwd":"..."},...]}`), is
//! validated through the runner's own strict
//! `stage_runner::adapters::parse_verify_commands`, and is CAS-persisted
//! at admission. No model ever selects or edits a verify command
//! (ADR-0003: deterministic stages run no model).

use serde::Deserialize;

pub const VERIFICATION_PROFILES_VERSION: &str = "verification-profiles.v1";

#[derive(Debug, PartialEq, Eq)]
pub enum VerifyCommandError {
    /// Malformed TOML or a shape the version does not declare.
    Malformed(String),
    /// The registry declares a version this loader does not support.
    UnsupportedVersion(String),
    /// No entry exists for the repository key (fail closed, no fallback).
    MissingRepository(String),
    /// The resolved profile failed the runner's strict validation.
    InvalidCommand(String),
}

impl std::fmt::Display for VerifyCommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(detail) => {
                write!(
                    formatter,
                    "verification-profiles registry is malformed: {detail}"
                )
            }
            Self::UnsupportedVersion(version) => write!(
                formatter,
                "verification-profiles registry declares unsupported version {version:?} \
                 (this loader supports only {VERIFICATION_PROFILES_VERSION:?})"
            ),
            Self::MissingRepository(repository) => write!(
                formatter,
                "verification-profiles registry has no entry for repository {repository:?}"
            ),
            Self::InvalidCommand(detail) => {
                write!(formatter, "resolved verify profile is invalid: {detail}")
            }
        }
    }
}

impl std::error::Error for VerifyCommandError {}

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
    profile: String,
    commands: Vec<Command>,
    /// MAMBO-3-51: pinned mutation tooling for this profile (Rust only).
    #[serde(default)]
    mutation: Option<MutationEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MutationEntry {
    cargo_mutants_version: String,
    cwd: String,
    #[serde(default)]
    default_wall_time_secs: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    argv: Vec<String>,
    cwd: String,
}

/// Resolves the exact repository key against the registry bytes and
/// returns the canonical `verify-command.v1` JSON bytes (the profile id
/// plus the ordered command list), already validated by
/// `stage_runner::adapters::parse_verify_commands`.
pub fn resolve_verify_command(
    registry_toml: &[u8],
    repository_key: &str,
) -> Result<Vec<u8>, VerifyCommandError> {
    let text = std::str::from_utf8(registry_toml)
        .map_err(|error| VerifyCommandError::Malformed(error.to_string()))?;
    let registry: Registry =
        toml::from_str(text).map_err(|error| VerifyCommandError::Malformed(error.to_string()))?;
    if registry.version != VERIFICATION_PROFILES_VERSION {
        return Err(VerifyCommandError::UnsupportedVersion(registry.version));
    }
    // TOML tables cannot carry duplicate keys (the parser rejects them),
    // so key uniqueness is already fail-closed by the strict parse above.
    let value = registry
        .repositories
        .get(repository_key)
        .ok_or_else(|| VerifyCommandError::MissingRepository(repository_key.to_owned()))?;
    let entry: Entry = value
        .clone()
        .try_into()
        .map_err(|error: toml::de::Error| VerifyCommandError::Malformed(error.to_string()))?;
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
    let mut command_object = serde_json::json!({
        "profile": entry.profile,
        "commands": commands,
    });
    // MAMBO-3-51: the pinned mutation tooling travels beside the command
    // list; absent registry entry = no mutation key (the runner then fails
    // closed if a ticket declares a mutation policy anyway).
    if let Some(mutation) = &entry.mutation {
        let mut value = serde_json::json!({
            "cargo_mutants_version": mutation.cargo_mutants_version,
            "cwd": mutation.cwd,
        });
        if let Some(seconds) = mutation.default_wall_time_secs {
            value["default_wall_time_secs"] = serde_json::json!(seconds);
        }
        command_object["mutation"] = value;
    }
    let bytes = serde_json::to_vec(&command_object)
        .map_err(|error| VerifyCommandError::Malformed(error.to_string()))?;
    // Final validation through the runner's own strict parser: the exact
    // bytes persisted to CAS are the exact bytes the runner will accept.
    stage_runner::adapters::parse_verify_commands(&bytes)
        .map_err(VerifyCommandError::InvalidCommand)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{VerifyCommandError, resolve_verify_command};

    const REGISTRY: &str = r#"
version = "verification-profiles.v1"

[repositories."mario-guerra/mambo"]
profile = "rust"

[[repositories."mario-guerra/mambo".commands]]
argv = ["cargo", "fmt", "--check"]
cwd = "crates"

[[repositories."mario-guerra/mambo".commands]]
argv = ["cargo", "test", "--workspace"]
cwd = "crates"
"#;

    #[test]
    fn resolves_exact_repository_key_to_validated_ordered_bytes() {
        let bytes = resolve_verify_command(REGISTRY.as_bytes(), "mario-guerra/mambo").unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["profile"], "rust");
        let commands = value["commands"].as_array().unwrap();
        assert_eq!(commands.len(), 2, "order and arity preserved");
        assert_eq!(commands[0]["argv"][1], "fmt");
        assert_eq!(commands[0]["cwd"], "crates");
        assert_eq!(commands[1]["argv"][1], "test");
        let parsed = stage_runner::adapters::parse_verify_commands(&bytes).unwrap();
        assert_eq!(parsed.profile, "rust");
    }

    #[test]
    fn missing_repository_fails_closed_without_fallback() {
        assert_eq!(
            resolve_verify_command(REGISTRY.as_bytes(), "other/repo"),
            Err(VerifyCommandError::MissingRepository(
                "other/repo".to_owned()
            ))
        );
    }

    #[test]
    fn unknown_version_fails_closed() {
        let registry = REGISTRY.replace("verification-profiles.v1", "verification-profiles.v2");
        assert!(matches!(
            resolve_verify_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(VerifyCommandError::UnsupportedVersion(_))
        ));
    }

    #[test]
    fn duplicate_repository_keys_fail_closed_as_malformed() {
        let registry = format!(
            "{REGISTRY}\n[repositories.\"mario-guerra/mambo\"]\nprofile = \"other\"\ncommands = []\n"
        );
        assert!(matches!(
            resolve_verify_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(VerifyCommandError::Malformed(_))
        ));
    }

    #[test]
    fn missing_profile_fails_closed_as_malformed() {
        let registry = r#"
version = "verification-profiles.v1"

[[repositories."mario-guerra/mambo".commands]]
argv = ["true"]
cwd = "."
"#;
        assert!(matches!(
            resolve_verify_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(VerifyCommandError::Malformed(_))
        ));
    }

    #[test]
    fn empty_command_list_fails_the_runner_validation() {
        let registry = r#"
version = "verification-profiles.v1"

[repositories."mario-guerra/mambo"]
profile = "rust"
commands = []
"#;
        assert!(matches!(
            resolve_verify_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(VerifyCommandError::InvalidCommand(_))
        ));
    }

    #[test]
    fn invalid_argv_fails_the_runner_validation() {
        let registry = r#"
version = "verification-profiles.v1"

[repositories."mario-guerra/mambo"]
profile = "rust"

[[repositories."mario-guerra/mambo".commands]]
argv = []
cwd = "."
"#;
        assert!(matches!(
            resolve_verify_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(VerifyCommandError::InvalidCommand(_))
        ));
    }

    #[test]
    fn unknown_fields_fail_closed() {
        let registry = r#"
version = "verification-profiles.v1"

[repositories."mario-guerra/mambo"]
profile = "rust"
shell = "bash -c"

[[repositories."mario-guerra/mambo".commands]]
argv = ["true"]
cwd = "."
"#;
        assert!(matches!(
            resolve_verify_command(registry.as_bytes(), "mario-guerra/mambo"),
            Err(VerifyCommandError::Malformed(_))
        ));
    }

    /// AC4 (MAMBO-3-49): the SHIPPED registry resolves `mario-guerra/mambo`
    /// to the `rust` profile and exactly the three ordered green-and-clean
    /// commands — fmt --check, clippy with warnings-as-errors, test.
    #[test]
    fn shipped_registry_resolves_mambo_to_the_rust_profile() {
        let shipped = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/verification-profiles.v1.toml"
        ))
        .expect("shipped registry exists");
        let bytes = resolve_verify_command(&shipped, "mario-guerra/mambo").unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["profile"], "rust");
        let commands = value["commands"].as_array().unwrap();
        let expected_rust_prefix: [(&[&str], &str); 3] = [
            (&["cargo", "fmt", "--check"], "crates"),
            (
                &[
                    "cargo",
                    "clippy",
                    "--workspace",
                    "--all-targets",
                    "--",
                    "-D",
                    "warnings",
                ],
                "crates",
            ),
            (&["cargo", "test", "--workspace"], "crates"),
        ];
        assert!(commands.len() >= expected_rust_prefix.len());
        for (command, (argv, cwd)) in commands.iter().zip(expected_rust_prefix) {
            let got_argv: Vec<&str> = command["argv"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item.as_str().unwrap())
                .collect();
            assert_eq!(got_argv, argv);
            assert_eq!(command["cwd"], cwd);
        }
        // MAMBO-3-51: the shipped registry pins the mutation plane's
        // cargo-mutants version beside the profile entry.
        let mutation = stage_runner::adapters::parse_verify_commands(&bytes)
            .unwrap()
            .mutation
            .expect("shipped registry pins mutation tooling");
        assert!(!mutation.cargo_mutants_version.is_empty());
        assert_eq!(mutation.cwd, "crates");
    }

    /// MAMBO-3-51: a registry mutation table resolves into the
    /// `verify-command.v1` mutation object; a malformed table fails closed.
    #[test]
    fn mutation_table_resolves_and_fails_closed_when_malformed() {
        let registry = format!(
            "{REGISTRY}\n[repositories.\"mario-guerra/mambo\".mutation]\n\
             cargo_mutants_version = \"27.1.0\"\ncwd = \"crates\"\n\
             default_wall_time_secs = 600\n"
        );
        let bytes = resolve_verify_command(registry.as_bytes(), "mario-guerra/mambo").unwrap();
        let parsed = stage_runner::adapters::parse_verify_commands(&bytes).unwrap();
        let mutation = parsed.mutation.unwrap();
        assert_eq!(mutation.cargo_mutants_version, "27.1.0");
        assert_eq!(mutation.cwd, "crates");
        assert_eq!(mutation.default_wall_time_secs, Some(600));

        let unknown_key = format!(
            "{REGISTRY}\n[repositories.\"mario-guerra/mambo\".mutation]\n\
             cargo_mutants_version = \"27.1.0\"\ncwd = \"crates\"\ntool = \"other\"\n"
        );
        assert!(matches!(
            resolve_verify_command(unknown_key.as_bytes(), "mario-guerra/mambo"),
            Err(VerifyCommandError::Malformed(_))
        ));
        let bad_cwd = format!(
            "{REGISTRY}\n[repositories.\"mario-guerra/mambo\".mutation]\n\
             cargo_mutants_version = \"27.1.0\"\ncwd = \"/abs\"\n"
        );
        assert!(matches!(
            resolve_verify_command(bad_cwd.as_bytes(), "mario-guerra/mambo"),
            Err(VerifyCommandError::InvalidCommand(_))
        ));
    }
}
