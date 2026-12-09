//! The operator-authored evidence bar (`config/merge-bars.v1.toml`).
//!
//! ADR-0011 decision 2: the bar is data, not code. For each (workflow
//! type × risk tier) it names the evidence predicates that must hold and
//! the autonomy the operator has granted. Changing a bar changes a
//! verdict with no code change; the engine's job is to evaluate the bar
//! honestly, never to invent one.
//!
//! The loader is fail-closed in the house style: an unknown workflow
//! type, tier, autonomy word, or predicate id refuses the whole file, and
//! a refused bar file refuses every merge.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use contracts::RiskTier;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::predicates::Predicate;
use crate::tier::rank;

/// The repo-relative path of the bar file.
pub const BARS_RELATIVE_PATH: &str = "config/merge-bars.v1.toml";

/// The only bar-file version this engine understands.
pub const BARS_VERSION: &str = "merge-bars.v1";

/// The workflow types the merge engine keys bars and track records by.
///
/// This is the merge engine's own closed vocabulary rather than
/// [`policy::WorkflowType`], which is the planning-loop policy's subset
/// (`planning-loop` only). Merge decides published *execution* results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkflowType {
    /// The builder workflow: plan → execute → publish → merge.
    ExecutionLoop,
}

impl WorkflowType {
    /// Every workflow type, so a status surface can enumerate cells
    /// without hard-coding the vocabulary.
    pub const ALL: &'static [Self] = &[Self::ExecutionLoop];

    /// The canonical configuration and evidence spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ExecutionLoop => "execution-loop",
        }
    }

    /// Parses a configuration workflow-type name; anything outside the
    /// closed vocabulary is `None` and the loader fails closed on it.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "execution-loop" => Some(Self::ExecutionLoop),
            _ => None,
        }
    }
}

impl fmt::Display for WorkflowType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The merge autonomy of a (workflow × tier) cell, ordered weakest
/// first. `Mandatory` always parks for a human, `Sampled` merges under
/// the human-sampling floor, `Auto` merges on tripwires alone.
///
/// The ordering is load-bearing: every gate in the evaluator *lowers*
/// autonomy with [`Autonomy::min`], never raises it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Autonomy {
    /// Human review of every outcome before merge.
    Mandatory,
    /// Merge now; a sampled subset is reviewed after the fact.
    Sampled,
    /// Merge on tripwires alone.
    Auto,
}

impl Autonomy {
    /// The canonical configuration and evidence spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mandatory => "mandatory",
            Self::Sampled => "sampled",
            Self::Auto => "auto",
        }
    }

    /// Parses a configuration autonomy word; fail-closed on anything else.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "mandatory" => Some(Self::Mandatory),
            "sampled" => Some(Self::Sampled),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    /// The weaker of two autonomies — the only way the evaluator ever
    /// combines them.
    #[must_use]
    pub fn min(self, other: Self) -> Self {
        if self <= other { self } else { other }
    }
}

impl fmt::Display for Autonomy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One (workflow × tier) cell of the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    /// The autonomy the operator granted this cell — a ceiling.
    pub autonomy: Autonomy,
    /// The predicates that must all hold before merge or sample-merge.
    pub required: Vec<Predicate>,
}

/// A named service whose source lives behind one or more path prefixes.
/// A merged result touching a prefix records a redeploy obligation
/// (enterprise gap #34: merging is not deploying).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceMap {
    /// The service name recorded on the merge evidence record.
    pub name: String,
    /// The repo-relative path prefixes the service is built from.
    pub prefixes: Vec<String>,
}

/// The loaded, validated bar file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeBars {
    version: String,
    digest: String,
    target_branch: String,
    cells: BTreeMap<(WorkflowType, u8), Bar>,
    services: Vec<ServiceMap>,
}

/// Why a bar file was refused. Every variant refuses the whole file.
#[derive(Debug)]
pub enum BarsError {
    /// The file could not be read.
    Unreadable(String),
    /// The file is not well-formed TOML or has unknown fields.
    Malformed(String),
    /// The `version` key is not [`BARS_VERSION`].
    Version(String),
    /// A workflow type, tier, autonomy word, or predicate id is outside
    /// its closed vocabulary.
    Vocabulary(String),
    /// The file is structurally valid but incoherent.
    Incoherent(String),
}

impl fmt::Display for BarsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(detail) => write!(formatter, "merge bars unreadable: {detail}"),
            Self::Malformed(detail) => write!(formatter, "merge bars malformed: {detail}"),
            Self::Version(detail) => write!(formatter, "merge bars version: {detail}"),
            Self::Vocabulary(detail) => write!(formatter, "merge bars vocabulary: {detail}"),
            Self::Incoherent(detail) => write!(formatter, "merge bars incoherent: {detail}"),
        }
    }
}

impl std::error::Error for BarsError {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BarsFile {
    version: String,
    target_branch: String,
    bars: BTreeMap<String, BTreeMap<String, BarEntry>>,
    #[serde(default)]
    services: Vec<ServiceEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BarEntry {
    autonomy: String,
    required: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceEntry {
    name: String,
    prefixes: Vec<String>,
}

impl MergeBars {
    /// Loads the bar file at `path`, fail-closed.
    ///
    /// # Errors
    /// Returns [`BarsError`] when the file is unreadable, malformed, of a
    /// different version, uses a word outside a closed vocabulary, or is
    /// structurally incoherent.
    pub fn load(path: &Path) -> Result<Self, BarsError> {
        let contents = std::fs::read_to_string(path)
            .map_err(|error| BarsError::Unreadable(format!("{}: {error}", path.display())))?;
        Self::parse(&contents)
    }

    /// Loads the bar file from a trusted repository root.
    ///
    /// # Errors
    /// As [`MergeBars::load`].
    pub fn load_from_root(root: &Path) -> Result<Self, BarsError> {
        Self::load(&root.join(BARS_RELATIVE_PATH))
    }

    /// Parses bar-file contents, fail-closed.
    ///
    /// # Errors
    /// As [`MergeBars::load`], minus the unreadable case.
    pub fn parse(contents: &str) -> Result<Self, BarsError> {
        let file: BarsFile =
            toml::from_str(contents).map_err(|error| BarsError::Malformed(error.to_string()))?;
        if file.version != BARS_VERSION {
            return Err(BarsError::Version(format!(
                "expected {BARS_VERSION}, found {}",
                file.version
            )));
        }
        if file.target_branch.trim().is_empty() {
            return Err(BarsError::Incoherent("target_branch is empty".to_owned()));
        }
        let mut cells = BTreeMap::new();
        for (workflow_name, tiers) in &file.bars {
            let workflow = WorkflowType::from_name(workflow_name).ok_or_else(|| {
                BarsError::Vocabulary(format!("unknown workflow type `{workflow_name}`"))
            })?;
            for (tier_name, entry) in tiers {
                let tier = parse_tier(tier_name)?;
                let autonomy = Autonomy::from_name(&entry.autonomy).ok_or_else(|| {
                    BarsError::Vocabulary(format!(
                        "unknown autonomy `{}` for {workflow_name}/{tier_name}",
                        entry.autonomy
                    ))
                })?;
                let mut seen = BTreeSet::new();
                let mut required = Vec::with_capacity(entry.required.len());
                for name in &entry.required {
                    let predicate = Predicate::from_name(name).ok_or_else(|| {
                        BarsError::Vocabulary(format!(
                            "unknown predicate `{name}` for {workflow_name}/{tier_name}"
                        ))
                    })?;
                    if !seen.insert(predicate) {
                        return Err(BarsError::Incoherent(format!(
                            "duplicate predicate `{name}` for {workflow_name}/{tier_name}"
                        )));
                    }
                    required.push(predicate);
                }
                // A deterministic verdict needs a deterministic unmet
                // list; sorting here means bar authoring order can never
                // change a digest.
                required.sort_unstable();
                if cells
                    .insert((workflow, rank(tier)), Bar { autonomy, required })
                    .is_some()
                {
                    return Err(BarsError::Incoherent(format!(
                        "duplicate cell {workflow_name}/{tier_name}"
                    )));
                }
            }
        }
        if cells.is_empty() {
            return Err(BarsError::Incoherent("no bars declared".to_owned()));
        }
        let mut names = BTreeSet::new();
        let mut services = Vec::with_capacity(file.services.len());
        for entry in &file.services {
            if entry.name.trim().is_empty() {
                return Err(BarsError::Incoherent("service name is empty".to_owned()));
            }
            if !names.insert(entry.name.clone()) {
                return Err(BarsError::Incoherent(format!(
                    "duplicate service `{}`",
                    entry.name
                )));
            }
            if entry.prefixes.iter().any(|prefix| prefix.trim().is_empty()) {
                return Err(BarsError::Incoherent(format!(
                    "service `{}` has an empty prefix",
                    entry.name
                )));
            }
            services.push(ServiceMap {
                name: entry.name.clone(),
                prefixes: entry.prefixes.clone(),
            });
        }
        Ok(Self {
            version: file.version,
            digest: digest_of(contents),
            target_branch: file.target_branch,
            cells,
            services,
        })
    }

    /// The bar-file version, recorded on every verdict.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The `sha256:`-prefixed digest of the exact bar-file bytes, recorded on every
    /// verdict so a verdict can be replayed against the bar that produced
    /// it (ADR-0011 decision 6).
    #[must_use]
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// The branch published results merge into.
    #[must_use]
    pub fn target_branch(&self) -> &str {
        &self.target_branch
    }

    /// The bar for a (workflow × tier) cell, or `None` when the operator
    /// declared none — which the evaluator treats as hold-for-human.
    #[must_use]
    pub fn bar(&self, workflow: WorkflowType, tier: RiskTier) -> Option<&Bar> {
        self.cells.get(&(workflow, rank(tier)))
    }

    /// The redeploy obligations a changed-path set incurs, deduplicated
    /// and sorted. Longest matching prefix wins for each path, so a
    /// nested prefix can override a broader one.
    #[must_use]
    pub fn redeploy_obligations(&self, paths: &[String]) -> Vec<String> {
        let mut obligations = BTreeSet::new();
        for path in paths {
            let mut best: Option<(usize, &str)> = None;
            for service in &self.services {
                for prefix in &service.prefixes {
                    if path.starts_with(prefix.as_str())
                        && best.is_none_or(|(len, _)| prefix.len() > len)
                    {
                        best = Some((prefix.len(), service.name.as_str()));
                    }
                }
            }
            if let Some((_, name)) = best {
                obligations.insert(name.to_owned());
            }
        }
        obligations.into_iter().collect()
    }
}

fn parse_tier(name: &str) -> Result<RiskTier, BarsError> {
    match name {
        "T0" => Ok(RiskTier::T0),
        "T1" => Ok(RiskTier::T1),
        "T2" => Ok(RiskTier::T2),
        "T3" => Ok(RiskTier::T3),
        other => Err(BarsError::Vocabulary(format!("unknown tier `{other}`"))),
    }
}

/// The house digest form: `sha256:` plus 64 lowercase hex, the same
/// shape every other digest in the evidence contracts takes.
fn digest_of(contents: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(contents.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T0]
autonomy = "sampled"
required = ["chain-verified", "terminal-outcome-accepted"]

[[services]]
name = "cli"
prefixes = ["crates/mambo-cli/"]
"#;

    #[test]
    fn parses_a_minimal_bar_file() {
        let bars = MergeBars::parse(MINIMAL).expect("minimal bar file parses");
        assert_eq!(bars.version(), BARS_VERSION);
        assert_eq!(bars.target_branch(), "main");
        let bar = bars
            .bar(WorkflowType::ExecutionLoop, RiskTier::T0)
            .expect("T0 cell");
        assert_eq!(bar.autonomy, Autonomy::Sampled);
        // Sorted, not authoring order.
        assert_eq!(
            bar.required,
            vec![Predicate::TerminalOutcomeAccepted, Predicate::ChainVerified]
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
        );
        assert!(
            bars.bar(WorkflowType::ExecutionLoop, RiskTier::T2)
                .is_none()
        );
    }

    #[test]
    fn digest_covers_the_exact_bytes() {
        let first = MergeBars::parse(MINIMAL).expect("parses");
        let second = MergeBars::parse(MINIMAL).expect("parses");
        assert_eq!(first.digest(), second.digest());
        let edited = MINIMAL.replace("sampled", "mandatory");
        let third = MergeBars::parse(&edited).expect("parses");
        assert_ne!(first.digest(), third.digest());
    }

    #[test]
    fn refuses_unknown_vocabulary() {
        for (needle, replacement) in [
            ("execution-loop", "planning-loop"),
            ("T0]", "T9]"),
            ("\"sampled\"", "\"always\""),
            ("\"chain-verified\"", "\"vibes\""),
        ] {
            let broken = MINIMAL.replacen(needle, replacement, 1);
            let error = MergeBars::parse(&broken).expect_err("closed vocabulary refuses");
            assert!(
                matches!(error, BarsError::Vocabulary(_)),
                "{needle}: {error}"
            );
        }
    }

    #[test]
    fn refuses_a_different_version() {
        let broken = MINIMAL.replace("merge-bars.v1", "merge-bars.v2");
        assert!(matches!(
            MergeBars::parse(&broken),
            Err(BarsError::Version(_))
        ));
    }

    #[test]
    fn refuses_unknown_fields() {
        let broken = format!("{MINIMAL}\nmerge_everything = true\n");
        assert!(matches!(
            MergeBars::parse(&broken),
            Err(BarsError::Malformed(_))
        ));
    }

    #[test]
    fn refuses_duplicate_predicates() {
        let broken = MINIMAL.replace(
            r#"required = ["chain-verified", "terminal-outcome-accepted"]"#,
            r#"required = ["chain-verified", "chain-verified"]"#,
        );
        assert!(matches!(
            MergeBars::parse(&broken),
            Err(BarsError::Incoherent(_))
        ));
    }

    #[test]
    fn longest_prefix_wins_for_redeploy_obligations() {
        let contents = MINIMAL.replace(
            "[[services]]\nname = \"cli\"\nprefixes = [\"crates/mambo-cli/\"]",
            "[[services]]\nname = \"crates\"\nprefixes = [\"crates/\"]\n\n\
             [[services]]\nname = \"cli\"\nprefixes = [\"crates/mambo-cli/\"]",
        );
        let bars = MergeBars::parse(&contents).expect("parses");
        assert_eq!(
            bars.redeploy_obligations(&["crates/mambo-cli/src/lib.rs".to_owned()]),
            vec!["cli".to_owned()]
        );
        assert_eq!(
            bars.redeploy_obligations(&["crates/evidence/src/lib.rs".to_owned()]),
            vec!["crates".to_owned()]
        );
        assert!(
            bars.redeploy_obligations(&["README.md".to_owned()])
                .is_empty()
        );
    }

    #[test]
    fn shipped_bar_file_loads_and_grants_no_auto() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let bars = MergeBars::load_from_root(&root).expect("shipped bar file loads");
        assert_eq!(bars.version(), BARS_VERSION);
        for tier in [RiskTier::T0, RiskTier::T1, RiskTier::T2, RiskTier::T3] {
            let bar = bars
                .bar(WorkflowType::ExecutionLoop, tier)
                .unwrap_or_else(|| panic!("shipped bar file declares execution-loop/{tier:?}"));
            assert_ne!(
                bar.autonomy,
                Autonomy::Auto,
                "shipped posture grants no `auto` (ADR-0011 decision 8): {tier:?}"
            );
            assert!(
                bar.required.contains(&Predicate::ChainVerified),
                "every shipped bar requires a verified chain: {tier:?}"
            );
        }
        assert_eq!(
            bars.bar(WorkflowType::ExecutionLoop, RiskTier::T3)
                .map(|bar| bar.autonomy),
            Some(Autonomy::Mandatory)
        );
    }
}
