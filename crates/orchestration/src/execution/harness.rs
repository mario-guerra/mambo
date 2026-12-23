//! Per-stage harness registry (SALSA-3-32, ADR-0003/ADR-0006).
//!
//! `config/harness.v1.toml` is the sole source of truth for which headless
//! agent runtime each probabilistic execution stage launches. Keys are the
//! probabilistic stage names (`code`, `review`, `fix`); values are harness
//! identifiers (`"codex"` or `"claude"`). A stage ABSENT from the file
//! defaults to Codex, so every configuration that predates this registry
//! behaves bit-identically. Anything else fails closed at load with a
//! named error: an unknown harness value, an unknown stage key (the
//! deterministic `test` stage launches no agent and may not declare one),
//! an undeclared version, or malformed TOML. No model ever selects or
//! edits the harness.

use std::collections::BTreeMap;

use serde::Deserialize;
use stage_runner::adapters::Harness;

pub const HARNESS_VERSION: &str = "harness.v1";

/// The only stage names that may declare a harness: the probabilistic
/// stages. `test` is deterministic and never launches an agent.
const PROBABILISTIC_STAGES: &[&str] = &["code", "review", "fix"];

#[derive(Debug, PartialEq, Eq)]
pub enum HarnessError {
    /// Malformed TOML or a shape the version does not declare.
    Malformed(String),
    /// The registry declares a version this loader does not support.
    UnsupportedVersion(String),
    /// A key that is not a probabilistic stage name.
    UnknownStage(String),
    /// A harness identifier this factory does not ship.
    UnknownHarness { stage: String, value: String },
}

impl std::fmt::Display for HarnessError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(detail) => {
                write!(formatter, "harness registry is malformed: {detail}")
            }
            Self::UnsupportedVersion(version) => write!(
                formatter,
                "harness registry declares unsupported version {version:?}"
            ),
            Self::UnknownStage(stage) => write!(
                formatter,
                "harness registry declares unknown stage {stage:?}: only probabilistic \
                 stages (code, review, fix) select a harness"
            ),
            Self::UnknownHarness { stage, value } => write!(
                formatter,
                "harness registry declares unknown harness {value:?} for stage {stage:?}: \
                 expected \"codex\" or \"claude\""
            ),
        }
    }
}

impl std::error::Error for HarnessError {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryFile {
    version: String,
    #[serde(default)]
    stages: BTreeMap<String, String>,
}

/// The validated per-stage harness selection. [`Default`] is the empty
/// registry: every stage resolves to Codex.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HarnessRegistry {
    stages: BTreeMap<String, Harness>,
}

impl HarnessRegistry {
    /// Parses and validates the registry bytes, fail closed.
    pub fn load(registry_toml: &[u8]) -> Result<Self, HarnessError> {
        let text = std::str::from_utf8(registry_toml)
            .map_err(|error| HarnessError::Malformed(error.to_string()))?;
        let file: RegistryFile =
            toml::from_str(text).map_err(|error| HarnessError::Malformed(error.to_string()))?;
        if file.version != HARNESS_VERSION {
            return Err(HarnessError::UnsupportedVersion(file.version));
        }
        let mut stages = BTreeMap::new();
        for (stage, value) in file.stages {
            if !PROBABILISTIC_STAGES.contains(&stage.as_str()) {
                return Err(HarnessError::UnknownStage(stage));
            }
            let harness = Harness::parse(&value).map_err(|_| HarnessError::UnknownHarness {
                stage: stage.clone(),
                value,
            })?;
            stages.insert(stage, harness);
        }
        Ok(Self { stages })
    }

    /// The harness a stage launches: its declared value, or Codex when the
    /// stage is absent from the registry (the compatibility default).
    #[must_use]
    pub fn resolve(&self, stage: &str) -> Harness {
        self.stages.get(stage).copied().unwrap_or_default()
    }

    /// Free-form outcome measures recording the configured harness for
    /// every probabilistic stage, `harness.<stage>=<harness_id>`. They land
    /// in the terminal evidence envelope through the same schema-conformant
    /// channel as the `admission.*` and `execution.*` measures — the frozen
    /// envelope schema admits no new fields, but `outcome.measures` is
    /// free-form by design.
    #[must_use]
    pub fn measures(&self) -> Vec<String> {
        PROBABILISTIC_STAGES
            .iter()
            .map(|stage| format!("harness.{stage}={}", self.resolve(stage).id()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{HARNESS_VERSION, Harness, HarnessError, HarnessRegistry};

    const REGISTRY: &str = r#"
version = "harness.v1"

[stages]
code = "claude"
review = "codex"
"#;

    #[test]
    fn declared_stages_resolve_and_absent_stages_default_to_codex() {
        let registry = HarnessRegistry::load(REGISTRY.as_bytes()).unwrap();
        assert_eq!(registry.resolve("code"), Harness::Claude);
        assert_eq!(registry.resolve("review"), Harness::Codex);
        // `fix` is undeclared: the compatibility default applies.
        assert_eq!(registry.resolve("fix"), Harness::Codex);
    }

    #[test]
    fn measures_name_the_configured_harness_for_every_probabilistic_stage() {
        let registry = HarnessRegistry::load(REGISTRY.as_bytes()).unwrap();
        assert_eq!(
            registry.measures(),
            vec![
                "harness.code=claude".to_owned(),
                "harness.review=codex".to_owned(),
                "harness.fix=codex".to_owned(),
            ]
        );
        // The empty registry records the compatibility default explicitly.
        assert_eq!(
            HarnessRegistry::default().measures(),
            vec![
                "harness.code=codex".to_owned(),
                "harness.review=codex".to_owned(),
                "harness.fix=codex".to_owned(),
            ]
        );
    }

    #[test]
    fn empty_registry_is_all_codex_bit_compatible_default() {
        let registry =
            HarnessRegistry::load(format!("version = \"{HARNESS_VERSION}\"\n").as_bytes()).unwrap();
        for stage in ["code", "review", "fix"] {
            assert_eq!(registry.resolve(stage), Harness::Codex);
        }
        assert_eq!(registry, HarnessRegistry::default());
    }

    #[test]
    fn unknown_harness_value_is_refused_with_a_named_error() {
        let registry = REGISTRY.replace("claude", "gemini");
        assert_eq!(
            HarnessRegistry::load(registry.as_bytes()),
            Err(HarnessError::UnknownHarness {
                stage: "code".to_owned(),
                value: "gemini".to_owned(),
            })
        );
    }

    #[test]
    fn unknown_stage_key_is_refused() {
        let registry = format!("{REGISTRY}test = \"codex\"\n");
        assert_eq!(
            HarnessRegistry::load(registry.as_bytes()),
            Err(HarnessError::UnknownStage("test".to_owned()))
        );
    }

    #[test]
    fn unsupported_version_fails_closed() {
        let registry = REGISTRY.replace("harness.v1", "harness.v2");
        assert!(matches!(
            HarnessRegistry::load(registry.as_bytes()),
            Err(HarnessError::UnsupportedVersion(_))
        ));
    }

    #[test]
    fn unknown_top_level_fields_and_bad_toml_fail_closed() {
        for bad in [
            "version = \"harness.v1\"\nfallback = \"codex\"\n",
            "not toml [",
        ] {
            assert!(matches!(
                HarnessRegistry::load(bad.as_bytes()),
                Err(HarnessError::Malformed(_))
            ));
        }
    }

    #[test]
    fn shipped_openrouter_harness_registry_assigns_all_stages_to_claude() {
        let bytes = include_bytes!("../../../../config/harness.openrouter.toml");
        let registry = HarnessRegistry::load(bytes).unwrap();
        for stage in ["code", "fix", "review"] {
            assert_eq!(registry.resolve(stage), Harness::Claude);
        }
    }
}
