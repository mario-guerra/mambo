//! MAMBO-6-07 — the pass-1 deterministic ticket-shape heuristic
//! (`docs/enterprise-gap-ledger.md` gap #90, remedy refinement
//! 2026-12-06): at intake time, recommend whether a ticket should run
//! as one pipeline or as a program fleet of member pipelines.
//!
//! The function is pure — text in, recommendation out. No model calls,
//! no IO, no clock, no environment: repository facts the signals need
//! (which product roots exist) are supplied by the caller as
//! [`RepoShapeFacts`]. The recommendation is strictly advisory: the
//! classifier recommends, the operator decides, and admission is never
//! blocked, delayed, or re-routed by it (the callers in `mambo-cli`
//! and `mcp-operator` enforce that posture; this module only computes).
//!
//! Calibration (gap #90's labeled example): the MAMBO-10-01 ticket
//! text MUST classify as [`ShapeRecommendation::ProgramFleet`] and a
//! representative small phase-6 factory ticket MUST classify as
//! [`ShapeRecommendation::SinglePipeline`]. Both fixtures are the
//! real, committed ticket files under `docs/tickets/`, asserted in the
//! unit tests below.

use std::collections::BTreeSet;

/// Acceptance-criteria count at or above which the size signal fires.
///
/// Gap #90's labeled fleet example, MAMBO-10-01, carries exactly ten
/// checklist acceptance criteria; the phase-6 single-pipeline factory
/// tickets carry five to eight. Ten is the smallest value that fires
/// on the labeled example without firing on any committed
/// single-pipeline ticket.
pub const ACCEPTANCE_CRITERIA_FLEET_THRESHOLD: usize = 10;

/// Distinct deliverable-layer count at or above which the
/// enumerated-subsystem-density signal fires.
///
/// Gap #90's operator ruling decomposes product-scale work into five
/// member pipelines (scaffold/config, capture layer, realtime session
/// plus spend accounting, evaluation pipeline, UI shell); a ticket
/// naming five or more distinct layers from [`SUBSYSTEM_LAYERS`] is
/// enumerating a fleet. MAMBO-10-01 names ten; phase-6 factory
/// tickets name zero to two.
pub const SUBSYSTEM_DENSITY_FLEET_THRESHOLD: usize = 5;

/// Distinct workspace crate count (`crates/<name>/...`) at or above which
/// the cross-crate span signal can fire (when paired with
/// [`CROSS_CRATE_FILES_FLEET_THRESHOLD`] distinct deliverable paths).
pub const CROSS_CRATE_COUNT_FLEET_THRESHOLD: usize = 2;

/// Distinct deliverable/source path count under `Deliverable paths:` (or
/// `crates/<name>/...` references) at or above which a multi-crate ticket
/// triggers the cross-crate span signal.
pub const CROSS_CRATE_FILES_FLEET_THRESHOLD: usize = 8;

/// Number of fired signals at or above which they corroborate into a
/// fleet recommendation even without the greenfield signal.
///
/// One size signal alone can be an artifact of ticket style; two
/// independent signals agreeing is the pass-1 corroboration rule
/// (gap #90: the deterministic heuristic errs toward the operator's
/// judgment — it recommends, never decides).
pub const CORROBORATING_SIGNALS_FLEET_THRESHOLD: usize = 2;

/// The deliverable-layer vocabulary behind the subsystem-density
/// signal: one entry per distinct layer, each with the lowercase
/// word tokens that evidence it. The vocabulary is drawn from
/// gap #90's own enumeration of product-scale surface ("capture,
/// realtime session, spend accounting, evaluation, UI, tests") and
/// its fleet decomposition ("scaffold/config, capture layer, realtime
/// session + spend accounting, evaluation pipeline, UI shell"), plus
/// the deliverable layers MAMBO-10-01 (the labeled example) names:
/// credential handling, persistence, and deployment/hosting.
pub const SUBSYSTEM_LAYERS: &[(&str, &[&str])] = &[
    ("scaffold", &["scaffold", "scaffolding"]),
    ("ui", &["ui", "frontend", "screen", "screens"]),
    ("server", &["server", "backend"]),
    (
        "realtime",
        &["realtime", "webrtc", "websocket", "websockets"],
    ),
    ("capture", &["capture", "camera", "microphone"]),
    ("evaluation", &["evaluation", "scorecard", "scoring"]),
    ("accounting", &["spend", "accounting", "billing"]),
    (
        "credential",
        &["credential", "credentials", "authentication"],
    ),
    ("persistence", &["database", "storage", "persistence"]),
    ("deployment", &["deployment", "hosting"]),
];

/// Repository facts the heuristic needs, supplied by the caller so the
/// classification stays pure: the `products/<name>` roots that exist
/// in the target repository at submission time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoShapeFacts {
    /// Every existing top-level product root, in the exact
    /// `products/<name>` form [`referenced_product_roots`] produces.
    pub existing_product_roots: BTreeSet<String>,
}

/// The advisory shape recommendation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeRecommendation {
    /// The ticket is sized for one plan/execute pipeline.
    SinglePipeline,
    /// The ticket enumerates product-scale surface and should enter as
    /// a program fleet of member pipelines (gap #90 operator ruling).
    ProgramFleet,
}

impl ShapeRecommendation {
    /// The stable wire token recorded in measures and rendered on
    /// every operator surface.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SinglePipeline => "single-pipeline",
            Self::ProgramFleet => "program-fleet",
        }
    }
}

/// One fired pass-1 signal, carrying the facts it fired on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShapeSignal {
    /// The ticket carries [`ACCEPTANCE_CRITERIA_FLEET_THRESHOLD`] or
    /// more checklist acceptance criteria. Justification: every
    /// acceptance criterion is surface each downstream stage inherits
    /// (gap #90: "every downstream stage inherits product-scale
    /// surface"); the labeled fleet example carries ten.
    AcceptanceCriteriaCount {
        /// The counted checklist items.
        count: usize,
    },
    /// The ticket targets a `products/<name>` root the repository does
    /// not yet contain. Justification: gap #90's remedy refinement —
    /// "greenfield path + absent product directory ... is nearly a
    /// regex and gets most of the value free"; a ticket building a
    /// product from nothing is the exact shape that overloaded every
    /// stage of MAMBO-10-01.
    GreenfieldProduct {
        /// The referenced root absent from [`RepoShapeFacts`].
        missing_root: String,
    },
    /// The ticket names [`SUBSYSTEM_DENSITY_FLEET_THRESHOLD`] or more
    /// distinct deliverable layers from [`SUBSYSTEM_LAYERS`].
    /// Justification: gap #90's fleet decomposition is one member
    /// pipeline per deliverable layer; a ticket enumerating many
    /// layers is enumerating a fleet.
    SubsystemDensity {
        /// The distinct matched layer names, in vocabulary order.
        layers: Vec<&'static str>,
    },
    /// The ticket declares deliverables spanning at least
    /// [`CROSS_CRATE_COUNT_FLEET_THRESHOLD`] workspace crates and at least
    /// [`CROSS_CRATE_FILES_FLEET_THRESHOLD`] distinct deliverable paths.
    /// Multi-crate tickets of this size routinely exhaust a single `code`
    /// session and belong in a program DAG.
    CrossCrateSpan {
        /// Sorted distinct workspace crate names (`crates/<name>`).
        crates: Vec<String>,
        /// Distinct deliverable/crate file paths counted in the ticket.
        files: usize,
    },
}

impl ShapeSignal {
    /// The stable signal name recorded in measures.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::AcceptanceCriteriaCount { .. } => "acceptance-criteria-count",
            Self::GreenfieldProduct { .. } => "greenfield-product",
            Self::SubsystemDensity { .. } => "subsystem-density",
            Self::CrossCrateSpan { .. } => "cross-crate-span",
        }
    }

    /// The compact `name:detail` token the measures grammar records
    /// (detail never contains a comma, so fired signals join on `,`).
    #[must_use]
    pub fn token(&self) -> String {
        match self {
            Self::AcceptanceCriteriaCount { count } => {
                format!("acceptance-criteria-count:{count}")
            }
            Self::GreenfieldProduct { missing_root } => {
                format!("greenfield-product:{missing_root}")
            }
            Self::SubsystemDensity { layers } => format!("subsystem-density:{}", layers.len()),
            Self::CrossCrateSpan { crates, files } => {
                format!("cross-crate-span:{}c-{}f", crates.len(), files)
            }
        }
    }

    /// The operator-facing one-line description of why this signal
    /// fired, identical on every surface.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::AcceptanceCriteriaCount { count } => format!(
                "{count} checklist acceptance criteria (fleet threshold \
                 {ACCEPTANCE_CRITERIA_FLEET_THRESHOLD})"
            ),
            Self::GreenfieldProduct { missing_root } => format!(
                "targets product root {missing_root}, which the repository does not yet contain"
            ),
            Self::SubsystemDensity { layers } => format!(
                "names {} distinct deliverable layers ({}) (fleet threshold \
                 {SUBSYSTEM_DENSITY_FLEET_THRESHOLD})",
                layers.len(),
                layers.join(", ")
            ),
            Self::CrossCrateSpan { crates, files } => format!(
                "{files} deliverable paths spanning {} workspace crates ({}) \
                 (fleet threshold >= {CROSS_CRATE_COUNT_FLEET_THRESHOLD} crates and >= \
                 {CROSS_CRATE_FILES_FLEET_THRESHOLD} paths)",
                crates.len(),
                crates.join(", ")
            ),
        }
    }
}

/// The classification result: the advisory recommendation plus every
/// fired signal (empty for an unremarkable single-pipeline ticket).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeAssessment {
    pub recommendation: ShapeRecommendation,
    pub signals: Vec<ShapeSignal>,
}

/// Classifies one ticket's shape from its text and the supplied
/// repository facts. Pure and deterministic: same inputs, same output.
///
/// Decision rule: [`ShapeRecommendation::ProgramFleet`] when the
/// greenfield-product signal fires (gap #90's near-regex core case),
/// or when at least [`CORROBORATING_SIGNALS_FLEET_THRESHOLD`] signals
/// fire together; otherwise [`ShapeRecommendation::SinglePipeline`].
#[must_use]
pub fn classify_ticket_shape(ticket_text: &str, repo: &RepoShapeFacts) -> ShapeAssessment {
    let mut signals = Vec::new();
    let count = acceptance_criteria_count(ticket_text);
    if count >= ACCEPTANCE_CRITERIA_FLEET_THRESHOLD {
        signals.push(ShapeSignal::AcceptanceCriteriaCount { count });
    }
    let mut greenfield = false;
    for root in referenced_product_roots(ticket_text) {
        if !repo.existing_product_roots.contains(&root) {
            greenfield = true;
            signals.push(ShapeSignal::GreenfieldProduct { missing_root: root });
        }
    }
    let layers = distinct_subsystem_layers(ticket_text);
    if layers.len() >= SUBSYSTEM_DENSITY_FLEET_THRESHOLD {
        signals.push(ShapeSignal::SubsystemDensity { layers });
    }
    let (crates, files) = deliverable_crate_span(ticket_text);
    if crates.len() >= CROSS_CRATE_COUNT_FLEET_THRESHOLD
        && files >= CROSS_CRATE_FILES_FLEET_THRESHOLD
    {
        signals.push(ShapeSignal::CrossCrateSpan { crates, files });
    }
    let recommendation = if greenfield || signals.len() >= CORROBORATING_SIGNALS_FLEET_THRESHOLD {
        ShapeRecommendation::ProgramFleet
    } else {
        ShapeRecommendation::SinglePipeline
    };
    ShapeAssessment {
        recommendation,
        signals,
    }
}

/// Counts checklist acceptance criteria: lines that are a bullet
/// (`- ` / `* `) or ordered (`1. `) list item whose content starts
/// with a Markdown checkbox (`[ ]`, `[x]`, `[X]`). Both committed
/// ticket families use exactly these forms (phase-6 tickets use
/// `- [ ]`; MAMBO-10-01 uses `1. [ ]`).
#[must_use]
pub fn acceptance_criteria_count(ticket_text: &str) -> usize {
    ticket_text
        .lines()
        .filter(|line| is_checklist_item(line))
        .count()
}

fn is_checklist_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    let content = if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
    {
        rest
    } else {
        let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return false;
        }
        match trimmed[digits..].strip_prefix(". ") {
            Some(rest) => rest,
            None => return false,
        }
    };
    let content = content.trim_start();
    content.starts_with("[ ]") || content.starts_with("[x]") || content.starts_with("[X]")
}

/// Every `products/<name>` root the ticket text references, sorted and
/// deduplicated. A reference is the literal `products/` (not preceded
/// by another path or word character) followed by one path segment;
/// trailing sentence punctuation is not part of the segment.
#[must_use]
pub fn referenced_product_roots(ticket_text: &str) -> BTreeSet<String> {
    const MARKER: &str = "products/";
    let mut roots = BTreeSet::new();
    let bytes = ticket_text.as_bytes();
    let mut from = 0;
    while let Some(found) = ticket_text[from..].find(MARKER) {
        let start = from + found;
        from = start + MARKER.len();
        // Reject matches embedded in a longer word or path, e.g.
        // `byproducts/` or `old/products/`.
        if start > 0 {
            let before = bytes[start - 1];
            if before.is_ascii_alphanumeric() || before == b'/' || before == b'-' || before == b'_'
            {
                continue;
            }
        }
        let segment: String = ticket_text[from..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            .collect();
        let segment = segment.trim_end_matches('.');
        if !segment.is_empty() {
            roots.insert(format!("products/{segment}"));
        }
    }
    roots
}

/// The distinct deliverable layers from [`SUBSYSTEM_LAYERS`] the
/// ticket names, in vocabulary order. Matching is whole-word over
/// lowercased alphanumeric tokens — never substring — so e.g.
/// `observers` does not evidence the `server` layer.
#[must_use]
pub fn distinct_subsystem_layers(ticket_text: &str) -> Vec<&'static str> {
    let lowered = ticket_text.to_lowercase();
    let tokens: BTreeSet<&str> = lowered
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();
    SUBSYSTEM_LAYERS
        .iter()
        .filter(|(_, words)| words.iter().any(|word| tokens.contains(word)))
        .map(|(layer, _)| *layer)
        .collect()
}

/// Parses the ticket's `Deliverable paths:` block (if present) and extracts
/// the sorted distinct `crates/<name>` workspace crates it touches along with
/// the distinct deliverable path count. Returns `(Vec::new(), 0)` when no
/// `Deliverable paths:` block is declared.
#[must_use]
pub fn deliverable_crate_span(ticket_text: &str) -> (Vec<String>, usize) {
    let mut in_block = false;
    let mut crates = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for line in ticket_text.lines() {
        let trimmed = line.trim();
        if !in_block {
            if trimmed.eq_ignore_ascii_case("Deliverable paths:") {
                in_block = true;
            }
            continue;
        }
        if trimmed.is_empty() {
            if !paths.is_empty() {
                break;
            }
            continue;
        }
        let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        else {
            break;
        };
        let path = rest
            .trim()
            .trim_matches('`')
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches('`');
        if path.is_empty() {
            continue;
        }
        paths.insert(path.to_owned());
        if let Some(after_crates) = path.strip_prefix("crates/")
            && let Some(crate_name) = after_crates.split('/').next()
            && !crate_name.is_empty()
        {
            crates.insert(crate_name.to_owned());
        }
    }
    (crates.into_iter().collect(), paths.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The labeled fleet example (gap #90): the real, committed
    /// MAMBO-10-01 ticket text.
    const MAMBO_10_01: &str = include_str!(
        "../../../docs/tickets/program-10/MAMBO-10-01-ai-video-call-evaluation-prototype.md"
    );
    /// A representative small single-pipeline factory ticket: the
    /// real, committed MAMBO-6-03 ticket text.
    const MAMBO_6_03: &str =
        include_str!("../../../docs/tickets/phase-6/MAMBO-6-03-budget-class-rearm.md");

    fn no_products() -> RepoShapeFacts {
        RepoShapeFacts::default()
    }

    /// A synthetic ticket body with `criteria` checklist items and no
    /// other signal material.
    fn checklist_ticket(criteria: usize) -> String {
        let mut text = String::from("# T — fixture\n\n## Acceptance criteria\n\n");
        for index in 0..criteria {
            text.push_str(&format!("- [ ] criterion {index}\n"));
        }
        text
    }

    // ---- signal: acceptance-criteria count ----

    #[test]
    fn acceptance_criteria_counts_bullet_and_ordered_checkboxes() {
        let text = "- [ ] a\n* [x] b\n3. [ ] c\n10. [X] d\n- not a box\n1. also not\n[ ] bare\n";
        assert_eq!(acceptance_criteria_count(text), 4);
    }

    #[test]
    fn criteria_signal_fires_at_threshold_and_not_below() {
        let below = classify_ticket_shape(
            &checklist_ticket(ACCEPTANCE_CRITERIA_FLEET_THRESHOLD - 1),
            &no_products(),
        );
        assert!(below.signals.is_empty());
        let at = classify_ticket_shape(
            &checklist_ticket(ACCEPTANCE_CRITERIA_FLEET_THRESHOLD),
            &no_products(),
        );
        assert_eq!(
            at.signals,
            vec![ShapeSignal::AcceptanceCriteriaCount {
                count: ACCEPTANCE_CRITERIA_FLEET_THRESHOLD
            }]
        );
        // One size signal alone does not tip the recommendation.
        assert_eq!(at.recommendation, ShapeRecommendation::SinglePipeline);
    }

    // ---- signal: greenfield product ----

    #[test]
    fn greenfield_fires_for_an_absent_product_root_and_alone_tips_fleet() {
        let text = "Build everything under `products/widget/` from nothing.";
        let assessment = classify_ticket_shape(text, &no_products());
        assert_eq!(
            assessment.signals,
            vec![ShapeSignal::GreenfieldProduct {
                missing_root: "products/widget".to_owned()
            }]
        );
        assert_eq!(assessment.recommendation, ShapeRecommendation::ProgramFleet);
    }

    #[test]
    fn greenfield_does_not_fire_when_the_product_root_exists() {
        let text = "Amend the parser in products/widget/src/parse.ts.";
        let facts = RepoShapeFacts {
            existing_product_roots: ["products/widget".to_owned()].into(),
        };
        let assessment = classify_ticket_shape(text, &facts);
        assert!(assessment.signals.is_empty());
        assert_eq!(
            assessment.recommendation,
            ShapeRecommendation::SinglePipeline
        );
    }

    #[test]
    fn product_root_extraction_rejects_embedded_words_and_trims_punctuation() {
        let text = "byproducts/x and old/products/y are not references; products/real. is.";
        assert_eq!(
            referenced_product_roots(text),
            BTreeSet::from(["products/real".to_owned()])
        );
    }

    // ---- signal: enumerated-subsystem density ----

    #[test]
    fn subsystem_density_fires_at_threshold_and_matches_whole_words_only() {
        let five = "scaffold the ui with a server, realtime webrtc, and camera capture";
        assert_eq!(
            distinct_subsystem_layers(five),
            vec!["scaffold", "ui", "server", "realtime", "capture"]
        );
        let assessment = classify_ticket_shape(five, &no_products());
        assert_eq!(
            assessment.signals,
            vec![ShapeSignal::SubsystemDensity {
                layers: vec!["scaffold", "ui", "server", "realtime", "capture"]
            }]
        );
        assert_eq!(
            assessment.recommendation,
            ShapeRecommendation::SinglePipeline
        );
        // Substrings never match: `observers` is not `server`.
        assert!(distinct_subsystem_layers("observers of the uis").is_empty());
    }

    #[test]
    fn subsystem_density_below_threshold_does_not_fire() {
        let four = "the ui talks to the server over realtime webrtc with camera capture";
        assert_eq!(distinct_subsystem_layers(four).len(), 4);
        assert!(
            classify_ticket_shape(four, &no_products())
                .signals
                .is_empty()
        );
    }

    // ---- combined thresholds ----

    #[test]
    fn two_corroborating_size_signals_tip_fleet_without_greenfield() {
        let mut text = checklist_ticket(ACCEPTANCE_CRITERIA_FLEET_THRESHOLD);
        text.push_str("\nscaffold the ui with a server, realtime webrtc, camera capture\n");
        let assessment = classify_ticket_shape(&text, &no_products());
        assert_eq!(assessment.signals.len(), 2);
        assert_eq!(assessment.recommendation, ShapeRecommendation::ProgramFleet);
    }

    #[test]
    fn no_signals_means_single_pipeline() {
        let assessment = classify_ticket_shape("# T\n\nFix one typo.\n", &no_products());
        assert!(assessment.signals.is_empty());
        assert_eq!(
            assessment.recommendation,
            ShapeRecommendation::SinglePipeline
        );
    }

    #[test]
    fn cross_crate_deliverable_span_corroborates_into_program_fleet() {
        let mut text = checklist_ticket(ACCEPTANCE_CRITERIA_FLEET_THRESHOLD);
        text.push_str(
            "\nDeliverable paths:\n\
             - crates/orchestration/src/workflow.rs\n\
             - crates/orchestration/src/decomposition.rs\n\
             - crates/orchestration/src/program.rs\n\
             - crates/dashboard/src/api.rs\n\
             - crates/dashboard/src/transcript.rs\n\
             - crates/dashboard/src/lib.rs\n\
             - crates/dashboard/assets/workbench.js\n\
             - crates/dashboard/tests/fidelity.rs\n",
        );
        let assessment = classify_ticket_shape(&text, &no_products());
        assert_eq!(assessment.recommendation, ShapeRecommendation::ProgramFleet);
        assert!(assessment.signals.contains(&ShapeSignal::CrossCrateSpan {
            crates: vec!["dashboard".to_owned(), "orchestration".to_owned()],
            files: 8,
        }));
    }

    #[test]
    fn single_crate_ticket_does_not_fire_cross_crate_span() {
        let mut text = checklist_ticket(5);
        text.push_str(
            "\nDeliverable paths:\n\
             - crates/dashboard/src/api.rs\n\
             - crates/dashboard/src/lib.rs\n\
             - crates/dashboard/src/transcript.rs\n\
             - crates/dashboard/assets/workbench.css\n\
             - crates/dashboard/assets/workbench.js\n\
             - crates/dashboard/templates/workbench.html\n\
             - crates/dashboard/tests/fidelity.rs\n\
             - crates/dashboard/tests/source_guard.rs\n",
        );
        let assessment = classify_ticket_shape(&text, &no_products());
        assert_eq!(
            assessment.recommendation,
            ShapeRecommendation::SinglePipeline
        );
        assert!(assessment.signals.is_empty());
    }

    // ---- calibration fixtures (gap #90 requirement) ----

    /// MAMBO-10-01 — the labeled "should have been a fleet" example —
    /// classifies as a program fleet with all three signals fired. The
    /// repo facts mirror its admission: `products/video-call-evaluation`
    /// did not exist at the pinned base commit.
    #[test]
    fn mambo_10_01_classifies_as_program_fleet() {
        let assessment = classify_ticket_shape(MAMBO_10_01, &no_products());
        assert_eq!(assessment.recommendation, ShapeRecommendation::ProgramFleet);
        let names: Vec<&str> = assessment.signals.iter().map(ShapeSignal::name).collect();
        assert_eq!(
            names,
            vec![
                "acceptance-criteria-count",
                "greenfield-product",
                "subsystem-density"
            ]
        );
        assert!(
            assessment
                .signals
                .contains(&ShapeSignal::GreenfieldProduct {
                    missing_root: "products/video-call-evaluation".to_owned()
                })
        );
    }

    /// A representative small factory ticket classifies as a single
    /// pipeline with no fired signals.
    #[test]
    fn mambo_6_03_classifies_as_single_pipeline() {
        let assessment = classify_ticket_shape(MAMBO_6_03, &no_products());
        assert_eq!(
            assessment.recommendation,
            ShapeRecommendation::SinglePipeline
        );
        assert!(assessment.signals.is_empty());
    }

    // ---- rendering ----

    #[test]
    fn tokens_and_descriptions_are_stable() {
        let signal = ShapeSignal::AcceptanceCriteriaCount { count: 11 };
        assert_eq!(signal.token(), "acceptance-criteria-count:11");
        let signal = ShapeSignal::GreenfieldProduct {
            missing_root: "products/widget".to_owned(),
        };
        assert_eq!(signal.token(), "greenfield-product:products/widget");
        let signal = ShapeSignal::SubsystemDensity {
            layers: vec!["ui", "server"],
        };
        assert_eq!(signal.token(), "subsystem-density:2");
        assert!(signal.describe().contains("ui, server"));
        assert_eq!(ShapeRecommendation::ProgramFleet.as_str(), "program-fleet");
        assert_eq!(
            ShapeRecommendation::SinglePipeline.as_str(),
            "single-pipeline"
        );
    }
}
