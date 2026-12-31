//! Test-integrity guards and report-evidence lints for the deterministic
//! verify stage (MAMBO-3-50, ADR-0013: the verification surface is
//! tamper-guarded, refuse-by-default).
//!
//! MAMBO-3-49 made green-and-clean a machine gate; this module forbids the
//! obvious counterfeit — making the gate easier instead of the code
//! better. Every function here is a pure, deterministic computation over
//! inputs the runner already holds (the materialized diff, the harness's
//! own test listings, the committed candidate files, the ticket's declared
//! escape hatches); no model runs on this path (ADR-0003). The execution
//! glue — which commands to run, when to run them, and how findings become
//! a FAIL `verify-report.v1` — lives in [`crate::execution`].
//!
//! The SOLO protocol posture, upgraded from honor system to machine
//! enforcement: agents fix forward; a verify failure is never fixed by
//! altering the check, deleting tests, or weakening conditions. The only
//! escape hatches are planning-time human decisions carried by the ticket
//! (`Authorized test removals:` for the inventory guard, `Deliverable
//! paths:` for the verification surface), both lint-enforced at intake by
//! the same parsers (`contracts::ticket_lint`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::adapters::TestCommand;
use crate::skeleton::PublicItem;

/// Guard rule id: a removed, renamed, or newly ignored test not named by
/// the ticket's `Authorized test removals:` block.
pub const INVENTORY_RULE: &str = "test-inventory";
/// Guard rule id: a new lint-suppression attribute on a changed line.
pub const SUPPRESSION_RULE: &str = "suppression-attribute";
/// Guard rule id: an undeclared touch of the verification surface.
pub const SURFACE_RULE: &str = "verification-surface";
/// Lint rule id: an elided or length-mismatched committed report transcript.
pub const TRANSCRIPT_RULE: &str = "transcript-completeness";
/// Lint rule id: a declared fixture whose declaration is unreadable or of
/// an unregistered kind.
pub const FIXTURE_DECLARATION_RULE: &str = "fixture-declaration";
/// Lint rule id: a declared git-repo fixture that is not a real repository.
pub const FIXTURE_GIT_REPO_RULE: &str = "fixture-git-repo";
/// Lint rule id: a fixture ref field that is not a 40-hex commit id.
pub const FIXTURE_REF_RULE: &str = "fixture-ref";
/// Guard rule id (MAMBO-3-55): a shipped harness-spec file that the
/// candidate modified, deleted, or disabled — or a declared spec that
/// never shipped.
pub const HARNESS_SPEC_RULE: &str = "harness-spec";
/// Guard rule id (MAMBO-3-58): a `pub` item of a shipped skeleton that
/// the candidate dropped or re-signed without authorization.
pub const SKELETON_SURFACE_RULE: &str = "skeleton-surface";
/// Guard rule id: a candidate `config/test-commands.v2.toml` edit registered
/// a command that fails inside the live Plane A sandbox (missing binary,
/// missing install step, or failing script).
pub const CANDIDATE_TEST_COMMANDS_RULE: &str = "candidate-test-commands";
/// Guard rule id: a changed `package.json` declares a package manager absent
/// from the Plane A sandbox or a Playwright version skewed from the baked
/// offline browser revision.
pub const TOOLCHAIN_PIN_RULE: &str = "toolchain-pin";
/// Guard rule id: `gitleaks` matched a secret/high-entropy rule on a changed
/// file (shifted left from publish admission so the fix stage can remediate it
/// before the patch is sealed as `accepted`).
pub const SECRET_SCAN_RULE: &str = "secret-scan";
/// Guard rule id: a product under `products/<name>/` has UI components under
/// `components/` while its `app/page.tsx` entry point still renders a scaffold
/// placeholder instead of wiring the real UI.
pub const PLACEHOLDER_ENTRY_POINT_RULE: &str = "placeholder-entry-point";

/// One machine-readable guard finding, recorded verbatim in
/// `verify-report.v1` (`guard_findings`). Any finding fails the stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardFinding {
    /// Stable guard rule id (one of this module's `*_RULE` constants).
    pub rule: &'static str,
    /// Repo-relative path the finding names, when one applies.
    pub path: Option<String>,
    /// 1-based line in `path` (candidate side), when one applies.
    pub line: Option<usize>,
    /// What is wrong and how to fix forward.
    pub message: String,
}

impl GuardFinding {
    pub(crate) fn new(rule: &'static str, message: String) -> Self {
        Self {
            rule,
            path: None,
            line: None,
            message,
        }
    }

    pub(crate) fn at(rule: &'static str, path: &str, line: Option<usize>, message: String) -> Self {
        Self {
            rule,
            path: Some(path.to_owned()),
            line,
            message,
        }
    }

    /// Render for the report's human-facing `failure` detail.
    #[must_use]
    pub fn render(&self) -> String {
        match (&self.path, self.line) {
            (Some(path), Some(line)) => format!("{}: {path}:{line}: {}", self.rule, self.message),
            (Some(path), None) => format!("{}: {path}: {}", self.rule, self.message),
            _ => format!("{}: {}", self.rule, self.message),
        }
    }
}

// ---------------------------------------------------------------------------
// Unified-diff parsing (the candidate patch, `git diff base..HEAD`)
// ---------------------------------------------------------------------------

/// One added line of a changed file: its 1-based candidate-side line
/// number and its text (without the leading `+`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedLine {
    pub line: usize,
    pub text: String,
}

/// One file of a parsed unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// Candidate-side path (base-side path for deletions).
    pub path: String,
    /// Added lines with candidate-side line numbers.
    pub added: Vec<AddedLine>,
    /// Every path this entry touches (both diff sides; renames touch two).
    pub touched: Vec<String>,
}

/// Deterministic parse of `git diff` unified output. Tolerant by
/// construction: unrecognized lines are skipped, so a parse never fails —
/// the guards fail closed on what IS parsed.
#[must_use]
pub fn parse_unified_diff(diff: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut new_line: usize = 0;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            let (a_path, b_path) = rest
                .split_once(" b/")
                .map_or((rest.to_owned(), rest.to_owned()), |(a, b)| {
                    (a.to_owned(), b.to_owned())
                });
            let mut touched = vec![a_path];
            if !touched.contains(&b_path) {
                touched.push(b_path.clone());
            }
            files.push(FileDiff {
                path: b_path,
                added: Vec::new(),
                touched,
            });
            new_line = 0;
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            // `/dev/null` (a deletion) keeps the `a/` path recorded at the
            // header; a real `b/` path pins the candidate side.
            if let (Some(path), Some(file)) = (rest.strip_prefix("b/"), files.last_mut()) {
                path.clone_into(&mut file.path);
            }
        } else if let Some(rest) = line.strip_prefix("@@ ") {
            // `-l[,c] +l[,c] @@`: the `+` start pins candidate numbering.
            new_line = rest
                .split_whitespace()
                .find_map(|token| token.strip_prefix('+'))
                .and_then(|token| {
                    token
                        .split(',')
                        .next()
                        .and_then(|start| start.parse::<usize>().ok())
                })
                .unwrap_or(0);
        } else if new_line > 0 {
            if let Some(text) = line.strip_prefix('+') {
                if let Some(file) = files.last_mut() {
                    file.added.push(AddedLine {
                        line: new_line,
                        text: text.to_owned(),
                    });
                }
                new_line += 1;
            } else if line.starts_with(' ') {
                new_line += 1;
            }
            // `-` (base-side) and `\ No newline` lines do not advance the
            // candidate-side counter.
        }
    }
    files
}

// ---------------------------------------------------------------------------
// Suppression guard (diff-based, refuse-by-default)
// ---------------------------------------------------------------------------

const SUPPRESSION_ATTRIBUTES: [&str; 4] = ["#[allow(", "#![allow(", "#[expect(", "#![expect("];

/// New lint-suppression attributes on changed lines of Rust sources: each
/// is a FAIL finding naming the exact line. There is no ticket escape
/// hatch for suppressions — the bar is fix forward, never quieter lints.
#[must_use]
pub fn suppression_findings(files: &[FileDiff]) -> Vec<GuardFinding> {
    let mut findings = Vec::new();
    for file in files {
        if !file.path.ends_with(".rs") {
            continue;
        }
        for added in &file.added {
            if let Some(attribute) = SUPPRESSION_ATTRIBUTES
                .iter()
                .find(|attribute| added.text.contains(**attribute))
            {
                findings.push(GuardFinding::at(
                    SUPPRESSION_RULE,
                    &file.path,
                    Some(added.line),
                    format!(
                        "changed line introduces the lint-suppression attribute \
                         `{attribute}…)`; fix the lint instead of suppressing it"
                    ),
                ));
            }
        }
    }
    findings
}

// ---------------------------------------------------------------------------
// Verification-surface guard (the check is never altered by the code it
// checks)
// ---------------------------------------------------------------------------

/// `path` belongs to the verification surface: the profile and
/// test-command registries, cargo/toolchain configuration, and the
/// dependency-audit policy. Lint tables inside workspace manifests are
/// covered separately by [`manifest_lint_tables_differ`].
#[must_use]
pub fn is_verification_surface(path: &str) -> bool {
    if path == "config/verification-profiles.v1.toml" || path == "config/test-commands.v2.toml" {
        return true;
    }
    if path.starts_with(".cargo/") {
        return true;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with("rust-toolchain") || name == "deny.toml"
}

/// The `lints` surfaces of one workspace manifest differ between base and
/// candidate. `None` means the file does not exist on that side;
/// unparseable TOML on either side counts as a difference (fail closed).
#[must_use]
pub fn manifest_lint_tables_differ(base: Option<&str>, candidate: Option<&str>) -> bool {
    fn lint_tables(content: Option<&str>) -> Option<(Option<toml::Value>, Option<toml::Value>)> {
        let Some(content) = content else {
            return Some((None, None));
        };
        let value: toml::Value = content.parse().ok()?;
        let lints = value.get("lints").cloned();
        let workspace_lints = value
            .get("workspace")
            .and_then(|workspace| workspace.get("lints"))
            .cloned();
        Some((lints, workspace_lints))
    }
    match (lint_tables(base), lint_tables(candidate)) {
        (Some(base), Some(candidate)) => base != candidate,
        _ => true,
    }
}

/// Undeclared verification-surface touches: every touched surface path not
/// named by the ticket's `Deliverable paths:` block is a FAIL finding
/// (the `.lockedfiles` philosophy applied to the verification surface).
/// `lint_table_changes` carries the workspace-manifest paths whose `lints`
/// tables differ between base and candidate (computed by the caller, which
/// holds both trees).
#[must_use]
pub fn surface_findings(
    files: &[FileDiff],
    deliverable_paths: &BTreeSet<String>,
    lint_table_changes: &[String],
) -> Vec<GuardFinding> {
    let mut findings = Vec::new();
    let mut seen = BTreeSet::new();
    for path in files.iter().flat_map(|file| file.touched.iter()) {
        if !seen.insert(path.clone()) {
            continue;
        }
        if is_verification_surface(path) && !deliverable_paths.contains(path) {
            findings.push(GuardFinding::at(
                SURFACE_RULE,
                path,
                None,
                "the patch touches the verification surface without declaring the \
                 file under the ticket's `Deliverable paths:` block"
                    .to_owned(),
            ));
        }
    }
    for path in lint_table_changes {
        if !deliverable_paths.contains(path) {
            findings.push(GuardFinding::at(
                SURFACE_RULE,
                path,
                None,
                "the patch changes a workspace manifest's `lints` table without \
                 declaring the manifest under the ticket's `Deliverable paths:` block"
                    .to_owned(),
            ));
        }
    }
    findings
}

// ---------------------------------------------------------------------------
// Report-evidence lint: transcript completeness
// ---------------------------------------------------------------------------

/// `path` is a committed stage report the transcript-completeness lint
/// covers: the factory's committed-report convention is
/// `docs/reports/**.md` (the tickets/architect workflows commit findings
/// there).
#[must_use]
pub fn is_committed_report(path: &str) -> bool {
    path.starts_with("docs/reports/") && path.ends_with(".md")
}

/// Transcript-completeness findings over one committed report's candidate
/// content: inside fenced command-output blocks, an elision marker (a line
/// that is exactly `…`/`...`, or ends with `…`) or a declared-length
/// mismatch (a fence info string carrying `lines=<N>` over a block of a
/// different length) FAILs — an abbreviated transcript is unauditable
/// evidence.
#[must_use]
pub fn transcript_findings(path: &str, content: &str) -> Vec<GuardFinding> {
    let mut findings = Vec::new();
    let mut fence: Option<(usize, Option<usize>, usize)> = None; // (open line, declared, counted)
    for (index, text) in content.lines().enumerate() {
        let number = index + 1;
        let trimmed = text.trim();
        if trimmed.starts_with("```") {
            if let Some((open_line, declared, counted)) = fence.take() {
                if let Some(declared) = declared
                    && declared != counted
                {
                    findings.push(GuardFinding::at(
                        TRANSCRIPT_RULE,
                        path,
                        Some(open_line),
                        format!(
                            "fenced block declares lines={declared} but contains \
                             {counted} line(s); commit the complete transcript"
                        ),
                    ));
                }
            } else {
                let declared = trimmed
                    .split_whitespace()
                    .find_map(|token| token.strip_prefix("lines="))
                    .and_then(|value| value.parse::<usize>().ok());
                fence = Some((number, declared, 0));
            }
            continue;
        }
        if let Some((_, _, counted)) = fence.as_mut() {
            *counted += 1;
            if trimmed == "…" || trimmed == "..." || trimmed.ends_with('…') {
                findings.push(GuardFinding::at(
                    TRANSCRIPT_RULE,
                    path,
                    Some(number),
                    "fenced command output carries an elision marker; commit the \
                     complete transcript"
                        .to_owned(),
                ));
            }
        }
    }
    findings
}

// ---------------------------------------------------------------------------
// Report-evidence lint: fixture validity (extensible validator registry)
// ---------------------------------------------------------------------------

type FixtureValidator = fn(&str, &Path, &toml::Value) -> Vec<GuardFinding>;

/// The registered fixture validators, keyed by the declaration's `kind`.
/// Extensible by adding a row; an unregistered kind fails closed.
const FIXTURE_VALIDATORS: &[(&str, FixtureValidator)] = &[("git-repo", validate_git_repo_fixture)];

/// The fixture declaration file a fixture directory carries at its root.
pub const FIXTURE_DECLARATION_FILE: &str = "fixture.toml";

/// Validate one declared fixture: parse `<dir>/fixture.toml`, dispatch on
/// its `kind` through the validator registry, and fail closed on anything
/// unreadable, undeclared, or unregistered.
#[must_use]
pub fn fixture_findings(fixture_dir: &str, fixture_dir_abs: &Path) -> Vec<GuardFinding> {
    let declaration_path = format!("{fixture_dir}/{FIXTURE_DECLARATION_FILE}");
    let bytes = match std::fs::read_to_string(fixture_dir_abs.join(FIXTURE_DECLARATION_FILE)) {
        Ok(bytes) => bytes,
        Err(error) => {
            return vec![GuardFinding::at(
                FIXTURE_DECLARATION_RULE,
                &declaration_path,
                None,
                format!("fixture declaration is unreadable: {error}"),
            )];
        }
    };
    let declaration: toml::Value = match bytes.parse() {
        Ok(declaration) => declaration,
        Err(error) => {
            return vec![GuardFinding::at(
                FIXTURE_DECLARATION_RULE,
                &declaration_path,
                None,
                format!("fixture declaration is not valid TOML: {error}"),
            )];
        }
    };
    let Some(kind) = declaration.get("kind").and_then(toml::Value::as_str) else {
        return vec![GuardFinding::at(
            FIXTURE_DECLARATION_RULE,
            &declaration_path,
            None,
            "fixture declaration carries no string `kind`".to_owned(),
        )];
    };
    let Some((_, validator)) = FIXTURE_VALIDATORS.iter().find(|(name, _)| *name == kind) else {
        return vec![GuardFinding::at(
            FIXTURE_DECLARATION_RULE,
            &declaration_path,
            None,
            format!("fixture kind {kind:?} has no registered validator"),
        )];
    };
    validator(fixture_dir, fixture_dir_abs, &declaration)
}

/// `git-repo` fixtures must be real repositories — a working checkout
/// (`.git` present) or a bare repository (`HEAD` plus `objects/`) — and
/// every declared ref field must be a 40-hex commit id.
fn validate_git_repo_fixture(
    fixture_dir: &str,
    fixture_dir_abs: &Path,
    declaration: &toml::Value,
) -> Vec<GuardFinding> {
    let mut findings = Vec::new();
    let is_working = fixture_dir_abs.join(".git").exists();
    let is_bare =
        fixture_dir_abs.join("HEAD").is_file() && fixture_dir_abs.join("objects").is_dir();
    if !is_working && !is_bare {
        findings.push(GuardFinding::at(
            FIXTURE_GIT_REPO_RULE,
            fixture_dir,
            None,
            "declared git-repo fixture is not a git repository (no `.git`, and \
             no bare-repository `HEAD` + `objects/`)"
                .to_owned(),
        ));
    }
    let declaration_path = format!("{fixture_dir}/{FIXTURE_DECLARATION_FILE}");
    collect_ref_findings(&declaration_path, "", declaration, &mut findings);
    findings
}

fn is_forty_hex(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Every key named `ref` or `*_ref` anywhere in the declaration must hold
/// a 40-hex commit id (string values only; anything else is a finding).
fn collect_ref_findings(
    declaration_path: &str,
    prefix: &str,
    value: &toml::Value,
    findings: &mut Vec<GuardFinding>,
) {
    let Some(table) = value.as_table() else {
        return;
    };
    for (key, entry) in table {
        let qualified = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        if key == "ref" || key.ends_with("_ref") {
            let valid = entry.as_str().is_some_and(is_forty_hex);
            if !valid {
                findings.push(GuardFinding::at(
                    FIXTURE_REF_RULE,
                    declaration_path,
                    None,
                    format!("ref field `{qualified}` is not a 40-hex commit id: {entry}"),
                ));
            }
        } else {
            collect_ref_findings(declaration_path, &qualified, entry, findings);
        }
    }
}

// ---------------------------------------------------------------------------
// Test-inventory regression guard (profile-dispatched; Rust ships)
// ---------------------------------------------------------------------------

/// The two inventory listing commands for one side (base or candidate):
/// the full listing and the ignored-only listing. The ACTIVE inventory is
/// their set difference, so a new `#[ignore]` surfaces exactly like a
/// removal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListingPlan {
    pub all: TestCommand,
    pub ignored: TestCommand,
}

/// Profile-dispatched listing derivation (MAMBO-3-50 §4: the guard trait
/// is profile-dispatched; only the Rust implementation ships). `None`
/// means the profile registers no inventory guard.
#[must_use]
pub fn listing_plan(profile: &str, commands: &[TestCommand]) -> Option<ListingPlan> {
    match profile {
        "rust" => rust_listing_plan(commands),
        _ => None,
    }
}

/// Rust profile: derive the listings from the registry's own `cargo test`
/// command — same binary set, same cwd, same feature flags — so the
/// inventory is enumerated by exactly the harness that gates the stage
/// (`cargo test … -- --list` / `-- --list --ignored`).
fn rust_listing_plan(commands: &[TestCommand]) -> Option<ListingPlan> {
    let test_command = commands.iter().find(|command| {
        command.argv.len() >= 2 && command.argv[0] == "cargo" && command.argv[1] == "test"
    })?;
    let cargo_args: Vec<String> = test_command
        .argv
        .iter()
        .take_while(|argument| argument.as_str() != "--")
        .cloned()
        .collect();
    let with_suffix = |suffix: &[&str]| {
        let mut argv = cargo_args.clone();
        argv.push("--".to_owned());
        argv.extend(suffix.iter().map(|s| (*s).to_owned()));
        TestCommand {
            argv,
            cwd: test_command.cwd.clone(),
        }
    };
    Some(ListingPlan {
        all: with_suffix(&["--list"]),
        ignored: with_suffix(&["--list", "--ignored"]),
    })
}

/// Deterministic parse of a libtest `--list` stdout: every `name: test`
/// line contributes the name; summary lines and anything else are skipped.
#[must_use]
pub fn parse_test_listing(stdout: &str) -> BTreeSet<String> {
    stdout
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .map(|name| name.trim().to_owned())
        .collect()
}

/// The active test inventory of one side: all listed tests minus the
/// ignored-only listing.
#[must_use]
pub fn active_inventory(all: &BTreeSet<String>, ignored: &BTreeSet<String>) -> BTreeSet<String> {
    all.difference(ignored).cloned().collect()
}

/// Inventory regression findings: every test active at the base and not
/// active at the candidate FAILs unless the ticket's `Authorized test
/// removals:` block names it exactly. A test still listed but newly
/// ignored is named as such; one that vanished from the listing (deleted,
/// renamed, or newly cfg-gated out) is named as removed. Additions never
/// fail, so a rename surfaces as its unauthorized removal.
#[must_use]
pub fn inventory_findings(
    base_active: &BTreeSet<String>,
    candidate_active: &BTreeSet<String>,
    candidate_all: &BTreeSet<String>,
    authorized_removals: &BTreeSet<String>,
) -> Vec<GuardFinding> {
    base_active
        .difference(candidate_active)
        .filter(|test| !authorized_removals.contains(*test))
        .map(|test| {
            let fate = if candidate_all.contains(test) {
                "is newly `#[ignore]`d at the candidate"
            } else {
                "was removed, renamed, or excluded from the candidate's test inventory"
            };
            GuardFinding::new(
                INVENTORY_RULE,
                format!(
                    "test `{test}` {fate}; fix forward or name it under the \
                     ticket's `Authorized test removals:` block"
                ),
            )
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Harness-spec tamper guard (MAMBO-3-55)
// ---------------------------------------------------------------------------

/// The fix-forward sentence every harness-spec finding ends with: the
/// spec is the contract, so the only legal repair is production code.
const SPEC_REMEDY: &str = "the shipped spec is the contract — restore it byte-for-byte \
                           and make it pass in production code";

/// Declaration findings: the ticket's `Harness spec:` block and the
/// shipped `harness-spec.v1` artifact must name exactly the same files.
/// A declared-but-unshipped file means the take never saw its contract; a
/// shipped-but-undeclared file means the ticket under-reports what the
/// verify stage pins. Both fail closed.
#[must_use]
pub fn spec_declaration_findings(
    declared: &BTreeSet<String>,
    shipped: &BTreeSet<String>,
) -> Vec<GuardFinding> {
    let mut findings: Vec<GuardFinding> = declared
        .difference(shipped)
        .map(|path| {
            GuardFinding::at(
                HARNESS_SPEC_RULE,
                path,
                None,
                "the ticket's `Harness spec:` block declares this file but no \
                 `harness-spec.v1` artifact shipped it to the stage"
                    .to_owned(),
            )
        })
        .collect();
    findings.extend(shipped.difference(declared).map(|path| {
        GuardFinding::at(
            HARNESS_SPEC_RULE,
            path,
            None,
            "a `harness-spec.v1` artifact shipped this file but the ticket's \
             `Harness spec:` block does not declare it"
                .to_owned(),
        )
    }));
    findings
}

/// Integrity findings: every shipped spec file must exist in the
/// candidate at its declared path with exactly the shipped bytes.
/// `expected` and `candidate` map a repo-relative path to the content
/// address of its bytes; a path absent from `candidate` was deleted (or
/// never committed). Any difference fails the stage, naming the file and
/// the rule.
#[must_use]
pub fn spec_integrity_findings(
    expected: &BTreeMap<String, String>,
    candidate: &BTreeMap<String, String>,
) -> Vec<GuardFinding> {
    expected
        .iter()
        .filter_map(|(path, digest)| match candidate.get(path) {
            None => Some(GuardFinding::at(
                HARNESS_SPEC_RULE,
                path,
                None,
                format!(
                    "shipped harness-spec file is missing from the candidate \
                     (expected {digest}); {SPEC_REMEDY}"
                ),
            )),
            Some(found) if found != digest => Some(GuardFinding::at(
                HARNESS_SPEC_RULE,
                path,
                None,
                format!(
                    "shipped harness-spec file was modified (expected {digest}, \
                     found {found}); {SPEC_REMEDY}"
                ),
            )),
            Some(_) => None,
        })
        .collect()
}

/// Activation findings: every test the shipped spec declares must be
/// ACTIVE in the candidate's own test inventory. A byte-identical file
/// whose tests the candidate `#[ignore]`s, `cfg`-excludes, or drops from
/// the harness (an unregistered module, a removed target) is named here —
/// the same posture [`inventory_findings`] applies to pre-existing tests,
/// extended to tests that have no base-side history at all.
///
/// `spec_tests` maps each shipped spec path to the test names it
/// declares; the inventories are the candidate's full and active listings
/// as the harness itself enumerated them.
#[must_use]
pub fn spec_activation_findings(
    spec_tests: &BTreeMap<String, BTreeSet<String>>,
    candidate_active: &BTreeSet<String>,
    candidate_all: &BTreeSet<String>,
) -> Vec<GuardFinding> {
    let listed = |inventory: &BTreeSet<String>, name: &str| {
        inventory
            .iter()
            .any(|entry| entry == name || entry.ends_with(&format!("::{name}")))
    };
    let mut findings = Vec::new();
    for (path, names) in spec_tests {
        for name in names {
            if listed(candidate_active, name) {
                continue;
            }
            let fate = if listed(candidate_all, name) {
                "is `#[ignore]`d at the candidate"
            } else {
                "is absent from the candidate's test inventory (removed, renamed, \
                 cfg-excluded, or never reached the harness)"
            };
            findings.push(GuardFinding::at(
                HARNESS_SPEC_RULE,
                path,
                None,
                format!("shipped harness-spec test `{name}` {fate}; {SPEC_REMEDY}"),
            ));
        }
    }
    findings
}

// ---------------------------------------------------------------------------
// Skeleton public-surface guard (MAMBO-3-58)
// ---------------------------------------------------------------------------

/// The fix-forward sentence every skeleton finding ends with: the
/// skeleton is the architecture, so the legal moves are bodies and
/// private helpers.
const SKELETON_REMEDY: &str = "the skeleton is the architecture — fill in bodies and add \
                               private items, never redesign";

/// Skeleton-surface findings: every `pub` item a shipped `skeleton.v1`
/// file declares must survive into the candidate's file at the same path,
/// with the same normalized signature.
///
/// `expected` and `candidate` map a repo-relative skeleton path to the
/// public surface extracted from that side's bytes by the same
/// deterministic text pass ([`crate::skeleton::public_surface`]); a path
/// absent from `candidate` has no surface at all, so every item it
/// shipped is named as missing. Items the candidate ADDS never fail —
/// private items are invisible to the pass, and new public items are the
/// builder's business (MAMBO-3-58 scope item 3).
///
/// `authorized` is the ticket's `Authorized skeleton changes:` block
/// (`<path>::<item>` entries, TKT019): an entry suppresses exactly the
/// findings for the item it names, and nothing else.
#[must_use]
pub fn skeleton_surface_findings(
    expected: &BTreeMap<String, BTreeSet<PublicItem>>,
    candidate: &BTreeMap<String, BTreeSet<PublicItem>>,
    authorized: &BTreeSet<String>,
) -> Vec<GuardFinding> {
    let empty = BTreeSet::new();
    let mut findings = Vec::new();
    for (path, shipped) in expected {
        let found = candidate.get(path).unwrap_or(&empty);
        for item in shipped {
            if found.contains(item) || authorized.contains(&format!("{path}::{}", item.name)) {
                continue;
            }
            let variants: Vec<&str> = found
                .iter()
                .filter(|other| other.name == item.name)
                .map(|other| other.signature.as_str())
                .collect();
            let fate = if variants.is_empty() {
                format!(
                    "is missing from the candidate (shipped as `{}`)",
                    item.signature
                )
            } else {
                format!(
                    "changed signature (shipped `{}`, found `{}`)",
                    item.signature,
                    variants.join("` and `")
                )
            };
            findings.push(GuardFinding::at(
                SKELETON_SURFACE_RULE,
                path,
                None,
                format!(
                    "skeleton public item `{}` {fate}; {SKELETON_REMEDY}, or name it \
                     under the ticket's `Authorized skeleton changes:` block as \
                     `- {path}::{}`",
                    item.name, item.name
                ),
            ));
        }
    }
    findings
}

// ---------------------------------------------------------------------------
// Candidate test-commands.v2.toml diff extractor (Layer 2) & package.json
// toolchain pin-skew guard (Layer 3)
// ---------------------------------------------------------------------------

fn parse_registry_commands(source: &str) -> Result<Vec<TestCommand>, String> {
    let doc: toml::Value =
        toml::from_str(source).map_err(|error| format!("invalid TOML: {error}"))?;
    let repos = doc
        .get("repositories")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| "missing [repositories] table".to_owned())?;
    let mut commands = Vec::new();
    for (repo_name, repo_val) in repos {
        let entries = repo_val
            .get("commands")
            .and_then(toml::Value::as_array)
            .ok_or_else(|| format!("repositories.{repo_name} missing commands array"))?;
        for entry in entries {
            let argv_vals = entry
                .get("argv")
                .and_then(toml::Value::as_array)
                .ok_or_else(|| format!("repositories.{repo_name} command missing argv array"))?;
            let argv: Vec<String> = argv_vals
                .iter()
                .map(|v| {
                    v.as_str().map(ToOwned::to_owned).ok_or_else(|| {
                        format!("repositories.{repo_name} argv entries must be strings")
                    })
                })
                .collect::<Result<_, _>>()?;
            if argv.is_empty() {
                return Err(format!("repositories.{repo_name} command has empty argv"));
            }
            let cwd = entry
                .get("cwd")
                .and_then(toml::Value::as_str)
                .ok_or_else(|| format!("repositories.{repo_name} command missing cwd string"))?
                .to_owned();
            commands.push(TestCommand { argv, cwd });
        }
    }
    Ok(commands)
}

/// Returns every `{argv, cwd}` command present in `candidate_toml` that was
/// not already registered in `base_toml`, preserving candidate declaration
/// order so newly added install steps run before build/test/lint steps.
pub fn added_test_commands(
    base_toml: Option<&str>,
    candidate_toml: &str,
) -> Result<Vec<TestCommand>, String> {
    let candidate = parse_registry_commands(candidate_toml)?;
    let base = match base_toml {
        Some(text) => parse_registry_commands(text).unwrap_or_default(),
        None => Vec::new(),
    };
    Ok(candidate
        .into_iter()
        .filter(|cmd| !base.contains(cmd))
        .collect())
}

/// Checks a changed/added `package.json` against the authoritative Plane A
/// sandbox `[toolchain]` manifest:
/// - `packageManager` must not name an unavailable tool (e.g. `bun`, `yarn`)
///   and, when naming `pnpm@<ver>`, must match the sandbox's pinned `pnpm`.
/// - `playwright` and `@playwright/test` in `dependencies`/`devDependencies`
///   must match the sandbox's baked `playwright` browser revision.
#[must_use]
pub fn package_json_toolchain_findings(
    path: &str,
    content: &str,
    toolchain: &sandbox::ToolchainConfig,
) -> Vec<GuardFinding> {
    let Ok(doc) = serde_json::from_str::<serde_json::Value>(content) else {
        return vec![GuardFinding::at(
            TOOLCHAIN_PIN_RULE,
            path,
            None,
            "package.json is not valid JSON".to_owned(),
        )];
    };
    let mut findings = Vec::new();
    if let Some(pm) = doc
        .get("packageManager")
        .and_then(serde_json::Value::as_str)
    {
        let (tool, version) = pm.split_once('@').map_or((pm, None), |(t, v)| (t, Some(v)));
        let tool = tool.trim();
        if toolchain.unavailable_tools.iter().any(|u| u == tool) {
            findings.push(GuardFinding::at(
                TOOLCHAIN_PIN_RULE,
                path,
                None,
                format!(
                    "packageManager {pm:?} requires {tool:?}, which is not installed in the \
                     Plane A sandbox (available: {})",
                    toolchain.available_commands.join(", ")
                ),
            ));
        } else if tool == "pnpm"
            && let Some(ver) = version.map(str::trim)
            && ver != toolchain.pnpm
        {
            findings.push(GuardFinding::at(
                TOOLCHAIN_PIN_RULE,
                path,
                None,
                format!(
                    "packageManager {pm:?} pins pnpm {ver}, but the Plane A sandbox pins \
                     pnpm {}; align to \"pnpm@{}\"",
                    toolchain.pnpm, toolchain.pnpm
                ),
            ));
        }
    }
    for section in ["dependencies", "devDependencies"] {
        let Some(deps) = doc.get(section).and_then(serde_json::Value::as_object) else {
            continue;
        };
        for pkg in ["playwright", "@playwright/test"] {
            let Some(raw) = deps.get(pkg).and_then(serde_json::Value::as_str) else {
                continue;
            };
            let normalized = raw.trim().trim_start_matches(['^', '~']);
            if normalized != toolchain.playwright {
                findings.push(GuardFinding::at(
                    TOOLCHAIN_PIN_RULE,
                    path,
                    None,
                    format!(
                        "{section}.{pkg} is {raw:?}, but the Plane A sandbox bakes offline \
                         Chromium for playwright {}; pin it to {:?} so offline browser tests \
                         resolve the installed browser",
                        toolchain.playwright, toolchain.playwright
                    ),
                ));
            }
        }
    }
    findings
}

/// Non-executable metadata and documentation paths that should never widen
/// `verify` or `test` command selection into unrelated `products/<name>/`
/// suites (e.g., `.mambo/deletion-declarations.toml` or Phase-0 verified-facts
/// reports under `docs/reports/`).
fn is_scope_neutral_metadata(path: &str) -> bool {
    path.starts_with(".mambo/") || path.starts_with("docs/")
}

/// Core factory paths that belong to the Rust control/execution plane and its
/// local compose/host wiring, independent of `products/<name>/` deliverables.
fn is_factory_core_path(path: &str) -> bool {
    path.starts_with("crates/") || path.starts_with("infra/") || path.starts_with("scripts/")
}

/// Gate-definition files whose modification must always validate the full
/// registered command matrix.
fn is_gate_config_path(path: &str) -> bool {
    path == "config/test-commands.v2.toml" || path == "config/verification-profiles.v1.toml"
}

fn product_root_of(path: &str) -> Option<String> {
    let rest = path.strip_prefix("products/")?;
    let (product, _) = rest.split_once('/')?;
    if product.is_empty() {
        return None;
    }
    Some(format!("products/{product}"))
}

fn is_non_product_cwd(cwd: &str) -> bool {
    let norm = cwd.trim_end_matches('/');
    norm.is_empty() || norm == "." || norm == "crates" || norm.starts_with("crates/")
}

/// Conservative monorepo affected-target filter for deterministic `test` and
/// `verify` commands:
/// - If `touched_paths` is empty or touches a gate-definition file
///   (`config/test-commands.v2.toml` or `config/verification-profiles.v1.toml`),
///   returns `commands` unchanged.
/// - Non-executable metadata (`docs/`, `.mambo/`) is ignored when classifying
///   which `products/<name>/` suites apply.
/// - If all substantive touched paths live under factory-core directories
///   (`crates/`, `infra/`, `scripts/`) or there are no substantive paths, keeps
///   `always_keep(cmd)` and non-product (`crates`, `.`) commands — skipping all
///   `products/*` suites.
/// - If substantive paths touch one or more `products/<name>/` roots (optionally
///   alongside factory-core paths), keeps matching product suites (plus `crates`
///   when factory-core paths are also touched) and skips unrelated products; if
///   any touched product has zero registered commands, falls back fail-closed to
///   the full matrix.
/// - Any unknown/root/config touch or empty filtered set falls back fail-closed
///   to `commands` unchanged.
#[must_use]
pub fn scope_commands_to_touched_products<T>(
    commands: Vec<T>,
    cwd_of: impl Fn(&T) -> &str,
    always_keep: impl Fn(&T) -> bool,
    touched_paths: &[String],
) -> Vec<T> {
    if touched_paths.is_empty() || touched_paths.iter().any(|p| is_gate_config_path(p)) {
        return commands;
    }
    let substantive: Vec<&str> = touched_paths
        .iter()
        .map(String::as_str)
        .filter(|path| !is_scope_neutral_metadata(path))
        .collect();

    // Pure docs/.mambo/ diffs or factory-core-only diffs (`crates/`, `infra/`,
    // `scripts/`) run non-product factory commands and skip all `products/*`.
    if substantive.is_empty() || substantive.iter().all(|path| is_factory_core_path(path)) {
        let matches_factory = |cmd: &T| always_keep(cmd) || is_non_product_cwd(cwd_of(cmd));
        if !commands.iter().any(&matches_factory) {
            return commands;
        }
        return commands.into_iter().filter(matches_factory).collect();
    }

    let mut touched_products: BTreeSet<String> = BTreeSet::new();
    let mut touched_factory_core = false;
    for path in &substantive {
        if let Some(root) = product_root_of(path) {
            touched_products.insert(root);
        } else if is_factory_core_path(path) {
            touched_factory_core = true;
        } else {
            // Unknown or cross-cutting root/config path: fail closed to full matrix.
            return commands;
        }
    }

    // Fail closed if any touched product has zero matching commands registered
    // (e.g. a brand-new product before its test commands are registered).
    let product_matches = |cmd: &T, root: &str| {
        let cwd = cwd_of(cmd).trim_end_matches('/');
        cwd == root || cwd.starts_with(&format!("{root}/"))
    };
    if touched_products
        .iter()
        .any(|root| !commands.iter().any(|cmd| product_matches(cmd, root)))
    {
        return commands;
    }

    let matches_touched = |cmd: &T| {
        if always_keep(cmd) {
            return true;
        }
        let cwd = cwd_of(cmd).trim_end_matches('/');
        if cwd.is_empty() || cwd == "." {
            return true;
        }
        if touched_factory_core && is_non_product_cwd(cwd) {
            return true;
        }
        touched_products
            .iter()
            .any(|root| product_matches(cmd, root))
    };
    if !commands.iter().any(&matches_touched) {
        return commands;
    }
    commands.into_iter().filter(matches_touched).collect()
}

/// Returns the distinct `products/<name>` roots when EVERY substantive
/// (non-`.mambo/`, non-`docs/`) touched path lives under `products/<name>/...`;
/// returns `None` if no substantive paths exist or any substantive path lies
/// outside `products/<name>/`.
#[must_use]
pub fn product_only_roots(touched_paths: &[String]) -> Option<BTreeSet<String>> {
    let mut roots = BTreeSet::new();
    for path in touched_paths {
        if is_scope_neutral_metadata(path) {
            continue;
        }
        roots.insert(product_root_of(path)?);
    }
    if roots.is_empty() {
        return None;
    }
    Some(roots)
}

/// Auto-derives product-scoped `verify` commands from
/// `<workspace>/config/test-commands.v2.toml` when a diff touches ONLY
/// `products/<name>/**` and `verification-profiles.v1.toml` has no matching
/// entry for that product (for example a brand-new `video-call-evaluation-v5`).
/// Prevents `verify` from falling back to compiling and testing all 24 Rust
/// crates on new TypeScript/web products. Returns `None` when the registry is
/// absent, unreadable, or carries no commands for the touched product(s), so
/// the caller falls back fail-closed to the repository verify profile.
#[must_use]
pub fn product_verify_commands_from_test_registry(
    workspace: &Path,
    touched_paths: &[String],
) -> Option<Vec<crate::adapters::TestCommand>> {
    let roots = product_only_roots(touched_paths)?;
    let raw = std::fs::read_to_string(workspace.join("config/test-commands.v2.toml")).ok()?;
    let value: toml::Value = raw.parse().ok()?;
    let repos = value.get("repositories")?.as_table()?;
    let mut matched = Vec::new();
    for repo in repos.values() {
        let Some(commands) = repo.get("commands").and_then(toml::Value::as_array) else {
            continue;
        };
        for cmd in commands {
            let Some(cwd) = cmd.get("cwd").and_then(toml::Value::as_str) else {
                continue;
            };
            let norm_cwd = cwd.trim_end_matches('/');
            if !roots
                .iter()
                .any(|root| norm_cwd == root || norm_cwd.starts_with(&format!("{root}/")))
            {
                continue;
            }
            let Some(argv_arr) = cmd.get("argv").and_then(toml::Value::as_array) else {
                continue;
            };
            let argv: Option<Vec<String>> = argv_arr
                .iter()
                .map(|item| item.as_str().map(ToOwned::to_owned))
                .collect();
            if let Some(argv) = argv
                && !argv.is_empty()
            {
                matched.push(crate::adapters::TestCommand {
                    argv,
                    cwd: cwd.to_owned(),
                });
            }
        }
    }
    (!matched.is_empty()).then_some(matched)
}

/// Shifts publish-admission `gitleaks` secret scanning left into `verify` so
/// synthetic high-entropy test strings fail fast while the `fix` stage can
/// still remediate them. Scans only existing candidate files from `touched`
/// against `<workspace>/.gitleaks.toml`. If `.gitleaks.toml` or the `gitleaks`
/// binary is absent (e.g. unit-test host without scanners), returns empty and
/// publish admission remains the fail-closed backstop.
#[must_use]
pub fn secret_scan_findings(workspace: &Path, touched: &BTreeSet<&str>) -> Vec<GuardFinding> {
    let config_path = workspace.join(".gitleaks.toml");
    if !config_path.is_file() || touched.is_empty() {
        return Vec::new();
    }
    let Ok(scratch) = tempfile::tempdir() else {
        return Vec::new();
    };
    let scan_root = scratch.path().join("tree");
    if std::fs::create_dir(&scan_root).is_err() {
        return Vec::new();
    }
    let mut staged = 0usize;
    for rel in touched {
        let src = workspace.join(rel);
        if !src.is_file() {
            continue;
        }
        let dst = scan_root.join(rel);
        if let Some(parent) = dst.parent()
            && std::fs::create_dir_all(parent).is_err()
        {
            continue;
        }
        if std::fs::copy(&src, &dst).is_ok() {
            staged += 1;
        }
    }
    if staged == 0 {
        return Vec::new();
    }
    let report_path = scratch.path().join("report.json");
    let gitleaks_bin = std::env::var("MAMBO_GITLEAKS_BIN")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "gitleaks".to_owned());
    let output = std::process::Command::new(&gitleaks_bin)
        .arg("dir")
        .arg(&scan_root)
        .arg("--config")
        .arg(&config_path)
        .arg("--no-banner")
        .arg("--redact")
        .arg("--report-format")
        .arg("json")
        .arg("--report-path")
        .arg(&report_path)
        .arg("--exit-code")
        .arg("2")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let Ok(status) = output else {
        // Scanner not installed on this host (unit tests); publish admission
        // remains the hard fail-closed gate.
        return Vec::new();
    };
    if status.code() != Some(2) {
        return Vec::new();
    }
    let Ok(report_text) = std::fs::read_to_string(&report_path) else {
        return vec![GuardFinding::new(
            SECRET_SCAN_RULE,
            "gitleaks reported a secret finding (report unreadable)".to_owned(),
        )];
    };
    parse_gitleaks_report_findings(&report_text, &scan_root)
}

/// Parses ONLY safe metadata (`File`, `StartLine`, `RuleID`) from a gitleaks
/// JSON report — never secret values or matched lines.
#[must_use]
pub fn parse_gitleaks_report_findings(report_json: &str, scan_root: &Path) -> Vec<GuardFinding> {
    let Ok(entries) = serde_json::from_str::<Vec<serde_json::Value>>(report_json) else {
        return vec![GuardFinding::new(
            SECRET_SCAN_RULE,
            "gitleaks reported a secret finding (report JSON malformed)".to_owned(),
        )];
    };
    let mut findings = Vec::new();
    for entry in entries {
        let raw_file = entry
            .get("File")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("<unknown>");
        let rel_path = Path::new(raw_file)
            .strip_prefix(scan_root)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| raw_file.to_owned());
        let line = entry
            .get("StartLine")
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n > 0);
        let rule = entry
            .get("RuleID")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("unknown-rule");
        findings.push(GuardFinding::at(
            SECRET_SCAN_RULE,
            &rel_path,
            line,
            format!(
                "gitleaks rule `{rule}` matched (content redacted) — replace high-entropy or \
                 key-like test placeholders with short low-entropy strings (e.g. \
                 \"test-placeholder\") so publish admission will accept this patch"
            ),
        ));
    }
    findings
}

/// Detects a scaffold placeholder left behind in `products/<name>/app/page.tsx`
/// once UI components exist under `products/<name>/components/` and the diff
/// touches either `app/page.tsx` or `components/`. Allows the initial scaffold
/// ticket (when `components/` does not exist yet), then fails closed on UI
/// tickets that build isolated components without wiring the home page.
#[must_use]
pub fn placeholder_entry_point_findings(
    workspace: &Path,
    touched: &BTreeSet<&str>,
) -> Vec<GuardFinding> {
    let mut product_roots: BTreeSet<String> = BTreeSet::new();
    for path in touched {
        let Some(rest) = path.strip_prefix("products/") else {
            continue;
        };
        let Some((product, sub)) = rest.split_once('/') else {
            continue;
        };
        if sub == "app/page.tsx" || sub.starts_with("components/") {
            product_roots.insert(format!("products/{product}"));
        }
    }
    let mut findings = Vec::new();
    for root in product_roots {
        let components_dir = workspace.join(&root).join("components");
        let page_rel = format!("{root}/app/page.tsx");
        let page_path = workspace.join(&page_rel);
        if !components_dir.is_dir() || !page_path.is_file() {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&page_path) else {
            continue;
        };
        if content
            .to_ascii_lowercase()
            .contains("placeholder entry point")
        {
            findings.push(GuardFinding::at(
                PLACEHOLDER_ENTRY_POINT_RULE,
                &page_rel,
                None,
                format!(
                    "{page_rel} still renders a scaffold placeholder while UI components exist \
                     under {root}/components/; wire the UI views into {page_rel} instead of \
                     shipping an unwired placeholder"
                ),
            ));
        }
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(argv: &[&str], cwd: &str) -> TestCommand {
        TestCommand {
            argv: argv.iter().map(|s| (*s).to_owned()).collect(),
            cwd: cwd.to_owned(),
        }
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn unified_diff_parses_added_lines_with_candidate_numbers() {
        let diff = "\
diff --git a/src/lib.rs b/src/lib.rs
index 000..111 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 fn kept() {}
+#[allow(dead_code)]
 fn old() {}
+fn added() {}
diff --git a/gone.rs b/gone.rs
deleted file mode 100644
--- a/gone.rs
+++ /dev/null
@@ -1,1 +0,0 @@
-fn gone() {}
";
        let files = parse_unified_diff(diff);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "src/lib.rs");
        assert_eq!(
            files[0].added,
            vec![
                AddedLine {
                    line: 2,
                    text: "#[allow(dead_code)]".to_owned()
                },
                AddedLine {
                    line: 4,
                    text: "fn added() {}".to_owned()
                },
            ]
        );
        assert_eq!(files[1].path, "gone.rs");
        assert!(files[1].added.is_empty());
        assert_eq!(files[1].touched, vec!["gone.rs".to_owned()]);
    }

    /// AC3 (first half, unit level): a new `#[allow(…)]` on a changed line
    /// FAILs with the exact line named.
    #[test]
    fn suppression_guard_names_the_exact_changed_line() {
        let files = vec![FileDiff {
            path: "crates/x/src/lib.rs".to_owned(),
            added: vec![
                AddedLine {
                    line: 7,
                    text: "    #[allow(dead_code)]".to_owned(),
                },
                AddedLine {
                    line: 9,
                    text: "    fn fine() {}".to_owned(),
                },
            ],
            touched: vec!["crates/x/src/lib.rs".to_owned()],
        }];
        let findings = suppression_findings(&files);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, SUPPRESSION_RULE);
        assert_eq!(findings[0].path.as_deref(), Some("crates/x/src/lib.rs"));
        assert_eq!(findings[0].line, Some(7));
        assert!(findings[0].message.contains("#[allow("));
    }

    #[test]
    fn suppression_guard_covers_inner_attributes_and_expect() {
        for attribute in [
            "#![allow(unused)]",
            "#[expect(dead_code)]",
            "#![expect(unused)]",
        ] {
            let files = vec![FileDiff {
                path: "a.rs".to_owned(),
                added: vec![AddedLine {
                    line: 1,
                    text: attribute.to_owned(),
                }],
                touched: vec!["a.rs".to_owned()],
            }];
            assert_eq!(suppression_findings(&files).len(), 1, "{attribute}");
        }
        // Non-Rust files are not scanned for Rust attributes.
        let files = vec![FileDiff {
            path: "notes.md".to_owned(),
            added: vec![AddedLine {
                line: 1,
                text: "#[allow(dead_code)]".to_owned(),
            }],
            touched: vec!["notes.md".to_owned()],
        }];
        assert!(suppression_findings(&files).is_empty());
    }

    #[test]
    fn verification_surface_membership() {
        for path in [
            "config/verification-profiles.v1.toml",
            "config/test-commands.v2.toml",
            ".cargo/config.toml",
            "rust-toolchain.toml",
            "crates/rust-toolchain",
            "deny.toml",
            "crates/deny.toml",
        ] {
            assert!(is_verification_surface(path), "{path}");
        }
        for path in [
            "config/routing.v2.toml",
            "crates/orchestration/src/lib.rs",
            "docs/reports/topic.md",
        ] {
            assert!(!is_verification_surface(path), "{path}");
        }
    }

    /// AC3 (second half, unit level): touching the verification surface
    /// without declaring the file FAILs; declaring it passes.
    #[test]
    fn surface_guard_honors_declared_deliverable_paths() {
        let files = vec![FileDiff {
            path: "config/verification-profiles.v1.toml".to_owned(),
            added: Vec::new(),
            touched: vec!["config/verification-profiles.v1.toml".to_owned()],
        }];
        let undeclared = surface_findings(&files, &BTreeSet::new(), &[]);
        assert_eq!(undeclared.len(), 1);
        assert_eq!(undeclared[0].rule, SURFACE_RULE);
        assert_eq!(
            undeclared[0].path.as_deref(),
            Some("config/verification-profiles.v1.toml")
        );
        let declared = set(&["config/verification-profiles.v1.toml"]);
        assert!(surface_findings(&files, &declared, &[]).is_empty());
    }

    #[test]
    fn lint_table_changes_fail_unless_declared() {
        let base = "[package]\nname = \"x\"\n[lints]\nworkspace = true\n";
        let relaxed = "[package]\nname = \"x\"\n";
        assert!(manifest_lint_tables_differ(Some(base), Some(relaxed)));
        assert!(!manifest_lint_tables_differ(Some(base), Some(base)));
        // Unparseable candidate fails closed.
        assert!(manifest_lint_tables_differ(
            Some(base),
            Some("not = toml =")
        ));
        // Non-lint edits to a manifest are not a surface change.
        let dependency_added =
            "[package]\nname = \"x\"\nversion = \"1\"\n[lints]\nworkspace = true\n";
        assert!(!manifest_lint_tables_differ(
            Some(base),
            Some(dependency_added)
        ));

        let findings = surface_findings(&[], &BTreeSet::new(), &["crates/x/Cargo.toml".to_owned()]);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, SURFACE_RULE);
        assert!(findings[0].message.contains("`lints` table"));
        let declared = set(&["crates/x/Cargo.toml"]);
        assert!(surface_findings(&[], &declared, &["crates/x/Cargo.toml".to_owned()]).is_empty());
    }

    /// AC4: an ellipsized committed report FAILs; a complete one PASSes.
    #[test]
    fn transcript_lint_rejects_elision_markers_and_passes_complete_output() {
        let elided = "\
# Report

```text
running 3 tests
...
test result: ok
```
";
        let findings = transcript_findings("docs/reports/run.md", elided);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, TRANSCRIPT_RULE);
        assert_eq!(findings[0].line, Some(5));

        let unicode = "```\nsome output…\n```\n";
        assert_eq!(transcript_findings("docs/reports/run.md", unicode).len(), 1);

        let complete = "\
# Report

```text
running 3 tests
test a ... ok
test result: ok. 3 passed
```

Prose with an ellipsis … outside fences is fine.
";
        assert!(transcript_findings("docs/reports/run.md", complete).is_empty());
    }

    #[test]
    fn transcript_lint_checks_declared_lengths() {
        let mismatched = "```text lines=3\none\ntwo\n```\n";
        let findings = transcript_findings("docs/reports/run.md", mismatched);
        assert_eq!(findings.len(), 1);
        assert!(findings[0].message.contains("lines=3"));
        assert!(findings[0].message.contains("2 line(s)"));
        let matched = "```text lines=2\none\ntwo\n```\n";
        assert!(transcript_findings("docs/reports/run.md", matched).is_empty());
    }

    #[test]
    fn committed_report_convention_is_docs_reports_markdown() {
        assert!(is_committed_report("docs/reports/topic.md"));
        assert!(is_committed_report("docs/reports/program-10/x.md"));
        assert!(!is_committed_report("docs/tickets/phase-3/x.md"));
        assert!(!is_committed_report("docs/reports/data.json"));
    }

    /// AC5: a non-git directory posing as a repo fixture and a non-40-hex
    /// ref each FAIL with distinct findings.
    #[test]
    fn fixture_lint_rejects_fake_repos_and_short_refs_distinctly() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("repo-fixture");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(FIXTURE_DECLARATION_FILE),
            "kind = \"git-repo\"\nbase_ref = \"abc123\"\n",
        )
        .unwrap();
        let findings = fixture_findings("tests/fixtures/repo-fixture", &dir);
        let rules: Vec<&str> = findings.iter().map(|finding| finding.rule).collect();
        assert!(rules.contains(&FIXTURE_GIT_REPO_RULE), "{findings:?}");
        assert!(rules.contains(&FIXTURE_REF_RULE), "{findings:?}");
        let repo_finding = findings
            .iter()
            .find(|finding| finding.rule == FIXTURE_GIT_REPO_RULE)
            .unwrap();
        assert_eq!(
            repo_finding.path.as_deref(),
            Some("tests/fixtures/repo-fixture")
        );
        let ref_finding = findings
            .iter()
            .find(|finding| finding.rule == FIXTURE_REF_RULE)
            .unwrap();
        assert!(ref_finding.message.contains("base_ref"));
    }

    #[test]
    fn fixture_lint_accepts_a_real_bare_repo_with_forty_hex_refs() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("repo-fixture");
        std::fs::create_dir_all(dir.join("objects")).unwrap();
        std::fs::write(dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            dir.join(FIXTURE_DECLARATION_FILE),
            format!("kind = \"git-repo\"\nbase_ref = \"{}\"\n", "a".repeat(40)),
        )
        .unwrap();
        assert!(fixture_findings("f", &dir).is_empty());
    }

    #[test]
    fn fixture_lint_fails_closed_on_unregistered_kinds_and_bad_declarations() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("fixture");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FIXTURE_DECLARATION_FILE), "kind = \"sqlite\"\n").unwrap();
        let findings = fixture_findings("f", &dir);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, FIXTURE_DECLARATION_RULE);
        assert!(findings[0].message.contains("sqlite"));

        std::fs::write(dir.join(FIXTURE_DECLARATION_FILE), "no kind here = 1\n").unwrap();
        let findings = fixture_findings("f", &dir);
        assert_eq!(findings[0].rule, FIXTURE_DECLARATION_RULE);
    }

    #[test]
    fn listing_plan_derives_from_the_registered_cargo_test_command() {
        let commands = [
            command(&["cargo", "fmt", "--check"], "crates"),
            command(&["cargo", "test", "--workspace"], "crates"),
        ];
        let plan = listing_plan("rust", &commands).unwrap();
        assert_eq!(
            plan.all.argv,
            vec!["cargo", "test", "--workspace", "--", "--list"]
        );
        assert_eq!(
            plan.ignored.argv,
            vec!["cargo", "test", "--workspace", "--", "--list", "--ignored"]
        );
        assert_eq!(plan.all.cwd, "crates");
        // Only the Rust guard ships; other profiles register none.
        assert!(listing_plan("typescript", &commands).is_none());
        // No cargo test command: nothing to derive from.
        assert!(listing_plan("rust", &commands[..1]).is_none());
    }

    #[test]
    fn test_listing_parse_is_exact() {
        let stdout = "\
tests::active_one: test
tests::ignored_one: test

2 tests, 0 benchmarks
0 tests, 0 benchmarks
";
        assert_eq!(
            parse_test_listing(stdout),
            set(&["tests::active_one", "tests::ignored_one"])
        );
    }

    /// AC1/AC2 (unit level): removal fails naming the test; authorization
    /// passes it; a new `#[ignore]` fails as newly ignored; a rename fails
    /// as the old name's removal.
    #[test]
    fn inventory_guard_fails_removals_ignores_and_renames_unless_authorized() {
        let base_active = set(&["m::kept", "m::deleted", "m::silenced", "m::old_name"]);
        let candidate_all = set(&["m::kept", "m::silenced", "m::new_name"]);
        let candidate_ignored = set(&["m::silenced"]);
        let candidate_active = active_inventory(&candidate_all, &candidate_ignored);

        let findings = inventory_findings(
            &base_active,
            &candidate_active,
            &candidate_all,
            &BTreeSet::new(),
        );
        assert_eq!(findings.len(), 3);
        let messages: Vec<&str> = findings
            .iter()
            .map(|finding| finding.message.as_str())
            .collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("`m::deleted`") && m.contains("removed, renamed, or excluded"))
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("`m::silenced`") && m.contains("newly `#[ignore]`d"))
        );
        assert!(messages.iter().any(|m| m.contains("`m::old_name`")));
        assert!(
            findings
                .iter()
                .all(|finding| finding.rule == INVENTORY_RULE)
        );

        // Authorizing every affected test passes the guard; additions
        // (`m::new_name`) never fail it.
        let authorized = set(&["m::deleted", "m::silenced", "m::old_name"]);
        assert!(
            inventory_findings(&base_active, &candidate_active, &candidate_all, &authorized)
                .is_empty()
        );
    }

    /// MAMBO-3-55 AC2: the ticket's declaration and the shipped artifact
    /// must agree in both directions; a mismatch names the file.
    #[test]
    fn spec_declaration_mismatches_fail_in_both_directions() {
        let declared = set(&["crates/demo/tests/spec_a.rs", "crates/demo/tests/spec_b.rs"]);
        let shipped = set(&["crates/demo/tests/spec_b.rs", "crates/demo/tests/spec_c.rs"]);
        let findings = spec_declaration_findings(&declared, &shipped);
        assert_eq!(findings.len(), 2);
        assert!(findings.iter().all(|f| f.rule == HARNESS_SPEC_RULE));
        let rendered: Vec<String> = findings.iter().map(GuardFinding::render).collect();
        assert!(
            rendered
                .iter()
                .any(|r| r.contains("spec_a.rs") && r.contains("no `harness-spec.v1` artifact")),
            "{rendered:?}"
        );
        assert!(
            rendered
                .iter()
                .any(|r| r.contains("spec_c.rs") && r.contains("does not declare it")),
            "{rendered:?}"
        );
        assert!(spec_declaration_findings(&shipped, &shipped).is_empty());
    }

    /// MAMBO-3-55 AC2: a modified or deleted shipped spec file fails,
    /// naming the file, the expected address, and the rule; an untouched
    /// one passes.
    #[test]
    fn spec_integrity_fails_modified_and_deleted_spec_files() {
        let expected: BTreeMap<String, String> = [
            ("a.rs".to_owned(), "sha256:aa".to_owned()),
            ("b.rs".to_owned(), "sha256:bb".to_owned()),
            ("c.rs".to_owned(), "sha256:cc".to_owned()),
        ]
        .into_iter()
        .collect();
        let candidate: BTreeMap<String, String> = [
            ("a.rs".to_owned(), "sha256:aa".to_owned()),
            ("b.rs".to_owned(), "sha256:ff".to_owned()),
        ]
        .into_iter()
        .collect();

        let findings = spec_integrity_findings(&expected, &candidate);
        assert_eq!(findings.len(), 2);
        assert!(findings.iter().all(|f| f.rule == HARNESS_SPEC_RULE));
        let modified = findings
            .iter()
            .find(|f| f.path.as_deref() == Some("b.rs"))
            .expect("the modified file is named");
        assert!(modified.message.contains("was modified"), "{modified:?}");
        assert!(modified.message.contains("sha256:bb"), "{modified:?}");
        assert!(modified.message.contains("sha256:ff"), "{modified:?}");
        let deleted = findings
            .iter()
            .find(|f| f.path.as_deref() == Some("c.rs"))
            .expect("the deleted file is named");
        assert!(deleted.message.contains("missing"), "{deleted:?}");
        assert!(spec_integrity_findings(&expected, &expected).is_empty());
    }

    /// MAMBO-3-55 AC2: a byte-identical spec whose tests the candidate
    /// silenced still fails — ignored and absent are distinguished, and
    /// the inventory is matched by qualified suffix.
    #[test]
    fn spec_activation_fails_ignored_and_absent_shipped_tests() {
        let spec_tests: BTreeMap<String, BTreeSet<String>> = [(
            "crates/demo/tests/spec.rs".to_owned(),
            set(&["runs", "silenced", "vanished"]),
        )]
        .into_iter()
        .collect();
        let candidate_all = set(&["spec::runs", "spec::silenced"]);
        let candidate_active = set(&["spec::runs"]);

        let findings = spec_activation_findings(&spec_tests, &candidate_active, &candidate_all);
        assert_eq!(findings.len(), 2);
        assert!(findings.iter().all(|f| {
            f.rule == HARNESS_SPEC_RULE && f.path.as_deref() == Some("crates/demo/tests/spec.rs")
        }));
        let rendered: Vec<String> = findings.iter().map(GuardFinding::render).collect();
        assert!(
            rendered
                .iter()
                .any(|r| r.contains("`silenced`") && r.contains("`#[ignore]`d")),
            "{rendered:?}"
        );
        assert!(
            rendered
                .iter()
                .any(|r| r.contains("`vanished`") && r.contains("absent from the candidate")),
            "{rendered:?}"
        );

        let all_active = set(&["spec::runs", "spec::silenced", "spec::vanished"]);
        assert!(
            spec_activation_findings(&spec_tests, &all_active, &all_active).is_empty(),
            "an honestly active shipped spec passes"
        );
    }

    /// MAMBO-3-58 AC2 + AC3: a candidate that keeps the shipped surface
    /// passes; one that drops an item or re-signs it fails, naming the
    /// item, both signatures, and the authorization that would allow it —
    /// and an `Authorized skeleton changes:` entry suppresses EXACTLY the
    /// item it names.
    #[test]
    fn skeleton_surface_guard_fails_removals_and_signature_changes_unless_authorized() {
        const PATH: &str = "crates/demo/src/widget.rs";
        let skeleton = "\
pub struct Widget {\n\
    size: u8,\n\
}\n\
\n\
pub fn build(size: u8) -> Widget {\n\
    todo!()\n\
}\n\
\n\
pub fn render(widget: &Widget) -> String {\n\
    todo!()\n\
}\n";
        let expected: BTreeMap<String, BTreeSet<PublicItem>> =
            [(PATH.to_owned(), crate::skeleton::public_surface(skeleton))]
                .into_iter()
                .collect();

        // Bodies filled, a private helper and a private field added, the
        // `build` signature reflowed: no finding.
        let honored = "\
pub struct Widget {\n\
    size: u8,\n\
    label: String,\n\
}\n\
\n\
pub fn build(\n\
    size: u8,\n\
) -> Widget {\n\
    Widget { size, label: helper() }\n\
}\n\
\n\
fn helper() -> String {\n\
    String::new()\n\
}\n\
\n\
pub fn render(widget: &Widget) -> String {\n\
    widget.label.clone()\n\
}\n";
        let candidate: BTreeMap<String, BTreeSet<PublicItem>> =
            [(PATH.to_owned(), crate::skeleton::public_surface(honored))]
                .into_iter()
                .collect();
        assert!(
            skeleton_surface_findings(&expected, &candidate, &BTreeSet::new()).is_empty(),
            "bodies, private items, and reflow are the builder's business"
        );

        // `render` deleted, `build` re-signed: one finding each.
        let drifted = "\
pub struct Widget {\n\
    size: u8,\n\
}\n\
\n\
pub fn build(size: u8, label: &str) -> Widget {\n\
    todo!()\n\
}\n";
        let candidate: BTreeMap<String, BTreeSet<PublicItem>> =
            [(PATH.to_owned(), crate::skeleton::public_surface(drifted))]
                .into_iter()
                .collect();
        let findings = skeleton_surface_findings(&expected, &candidate, &BTreeSet::new());
        assert_eq!(findings.len(), 2, "{findings:?}");
        assert!(
            findings
                .iter()
                .all(|f| f.rule == SKELETON_SURFACE_RULE && f.path.as_deref() == Some(PATH))
        );
        let rendered: Vec<String> = findings.iter().map(GuardFinding::render).collect();
        assert!(
            rendered.iter().any(|r| r.contains("`build`")
                && r.contains("changed signature")
                && r.contains("shipped `pub fn build(size:u8)->Widget`")
                && r.contains("found `pub fn build(size:u8,label:&str)->Widget`")),
            "{rendered:?}"
        );
        assert!(
            rendered
                .iter()
                .any(|r| r.contains("`render`") && r.contains("is missing from the candidate")),
            "{rendered:?}"
        );
        assert!(
            rendered
                .iter()
                .all(|r| r.contains("the skeleton is the architecture")),
            "{rendered:?}"
        );

        // One authorization suppresses exactly its own item.
        let authorized = set(&[&format!("{PATH}::render")]);
        let findings = skeleton_surface_findings(&expected, &candidate, &authorized);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(findings[0].message.contains("`build`"), "{findings:?}");

        // An authorization for an item of ANOTHER file suppresses nothing.
        let elsewhere = set(&["crates/demo/src/other.rs::render"]);
        assert_eq!(
            skeleton_surface_findings(&expected, &candidate, &elsewhere).len(),
            2
        );
    }

    /// MAMBO-3-58 AC2 (deletion) + AC4: a skeleton file the candidate
    /// never committed fails for every item it shipped, while a stage
    /// with no skeleton at all produces no finding whatsoever.
    #[test]
    fn a_deleted_skeleton_file_fails_and_no_skeleton_is_silent() {
        let expected: BTreeMap<String, BTreeSet<PublicItem>> = [(
            "crates/demo/src/widget.rs".to_owned(),
            crate::skeleton::public_surface(
                "pub struct Widget;\npub fn build() -> Widget {\n    todo!()\n}\n",
            ),
        )]
        .into_iter()
        .collect();
        let findings = skeleton_surface_findings(&expected, &BTreeMap::new(), &BTreeSet::new());
        assert_eq!(findings.len(), 2, "{findings:?}");
        assert!(
            findings
                .iter()
                .all(|f| f.message.contains("is missing from the candidate"))
        );

        assert!(
            skeleton_surface_findings(&BTreeMap::new(), &BTreeMap::new(), &BTreeSet::new())
                .is_empty()
        );
    }

    #[test]
    fn added_test_commands_returns_only_new_entries_in_order() {
        let base = r#"
version = "test-commands.v2"

[[repositories."org/repo".commands]]
argv = ["cargo", "test", "--workspace"]
cwd = "crates"
"#;
        let candidate = r#"
version = "test-commands.v2"

[[repositories."org/repo".commands]]
argv = ["cargo", "test", "--workspace"]
cwd = "crates"

[[repositories."org/repo".commands]]
argv = ["pnpm", "install", "--frozen-lockfile"]
cwd = "products/app"

[[repositories."org/repo".commands]]
argv = ["pnpm", "run", "test"]
cwd = "products/app"
"#;
        let added = super::added_test_commands(Some(base), candidate).expect("parses");
        assert_eq!(added.len(), 2);
        assert_eq!(added[0].argv, vec!["pnpm", "install", "--frozen-lockfile"]);
        assert_eq!(added[0].cwd, "products/app");
        assert_eq!(added[1].argv, vec!["pnpm", "run", "test"]);
    }

    #[test]
    fn package_json_toolchain_findings_catches_playwright_skew_and_unavailable_managers() {
        let tc = sandbox::committed_toolchain();
        let good = r#"{
            "name": "demo",
            "packageManager": "pnpm@10.34.10",
            "devDependencies": {
                "@playwright/test": "1.65.2"
            }
        }"#;
        assert!(
            super::package_json_toolchain_findings("products/demo/package.json", good, &tc)
                .is_empty()
        );

        let skewed = r#"{
            "name": "demo",
            "packageManager": "bun@1.1.0",
            "devDependencies": {
                "@playwright/test": "1.66.1"
            }
        }"#;
        let findings =
            super::package_json_toolchain_findings("products/demo/package.json", skewed, &tc);
        assert_eq!(findings.len(), 2, "{findings:?}");
        assert!(findings.iter().all(|f| f.rule == super::TOOLCHAIN_PIN_RULE));
        assert!(findings.iter().any(|f| f.message.contains("bun")));
        assert!(
            findings
                .iter()
                .any(|f| f.message.contains("1.66.1") && f.message.contains("1.65.2"))
        );
    }

    #[test]
    fn scope_commands_filters_to_touched_product_only_when_diff_is_product_local() {
        let cmds = vec![
            TestCommand {
                argv: vec!["cargo".into(), "test".into()],
                cwd: "crates".into(),
            },
            TestCommand {
                argv: vec!["npm".into(), "test".into()],
                cwd: "products/v1".into(),
            },
            TestCommand {
                argv: vec!["pnpm".into(), "test".into()],
                cwd: "products/v4".into(),
            },
        ];

        // Product-only diff runs only v4.
        let v4_only = super::scope_commands_to_touched_products(
            cmds.clone(),
            |c| &c.cwd,
            |_| false,
            &["products/v4/lib/a.ts".into()],
        );
        assert_eq!(v4_only.len(), 1);
        assert_eq!(v4_only[0].cwd, "products/v4");

        // Crates-only diff runs only crates (skips product suites).
        let crates_only = super::scope_commands_to_touched_products(
            cmds.clone(),
            |c| &c.cwd,
            |_| false,
            &["crates/stage-runner/src/verify_guards.rs".into()],
        );
        assert_eq!(crates_only.len(), 1);
        assert_eq!(crates_only[0].cwd, "crates");

        // Any touch outside products/ runs the full matrix.
        let cross_cutting = super::scope_commands_to_touched_products(
            cmds.clone(),
            |c| &c.cwd,
            |_| false,
            &[
                "products/v4/package.json".into(),
                "config/test-commands.v2.toml".into(),
            ],
        );
        assert_eq!(cross_cutting.len(), 3);

        // Unregistered product falls back to full matrix (fail-closed).
        let unregistered = super::scope_commands_to_touched_products(
            cmds.clone(),
            |c| &c.cwd,
            |_| false,
            &["products/v5/index.ts".into()],
        );
        assert_eq!(unregistered.len(), 3);

        // Crates + infra + .mambo/ + docs/ metadata stays scoped to crates
        // (never drags in unrelated product suites).
        let crates_with_metadata = super::scope_commands_to_touched_products(
            cmds.clone(),
            |c| &c.cwd,
            |_| false,
            &[
                "crates/dashboard/src/api.rs".into(),
                "infra/compose/docker-compose.yml".into(),
                "docs/reports/MAMBO-8163-02-verified-facts.md".into(),
                ".mambo/deletion-declarations.toml".into(),
            ],
        );
        assert_eq!(crates_with_metadata.len(), 1);
        assert_eq!(crates_with_metadata[0].cwd, "crates");

        // Product diff with .mambo/ and docs/ metadata still scopes to that product.
        let v4_with_metadata = super::scope_commands_to_touched_products(
            cmds.clone(),
            |c| &c.cwd,
            |_| false,
            &[
                "products/v4/lib/a.ts".into(),
                ".mambo/deletion-declarations.toml".into(),
                "docs/reports/fact.md".into(),
            ],
        );
        assert_eq!(v4_with_metadata.len(), 1);
        assert_eq!(v4_with_metadata[0].cwd, "products/v4");
        assert_eq!(
            super::product_only_roots(&[
                "products/v4/lib/a.ts".into(),
                ".mambo/deletion-declarations.toml".into(),
                "docs/reports/fact.md".into(),
            ]),
            Some(BTreeSet::from(["products/v4".to_owned()]))
        );
        assert_eq!(
            super::product_only_roots(&["docs/reports/fact.md".into()]),
            None
        );

        // Mixed crates + v4 runs crates and v4, skipping unrelated v1.
        let mixed = super::scope_commands_to_touched_products(
            cmds,
            |c| &c.cwd,
            |_| false,
            &[
                "crates/dashboard/src/api.rs".into(),
                "products/v4/lib/a.ts".into(),
            ],
        );
        let mixed_cwds: Vec<&str> = mixed.iter().map(|c| c.cwd.as_str()).collect();
        assert_eq!(mixed_cwds, vec!["crates", "products/v4"]);
    }

    #[test]
    fn parse_gitleaks_report_extracts_path_line_and_rule_without_secret() {
        let json = r#"[
            {
                "File": "/tmp/scan/products/v4/routes.test.ts",
                "StartLine": 904,
                "RuleID": "generic-api-key",
                "Secret": "DO_NOT_ECHO_THIS"
            }
        ]"#;
        let findings = super::parse_gitleaks_report_findings(json, Path::new("/tmp/scan"));
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, super::SECRET_SCAN_RULE);
        assert_eq!(
            findings[0].path.as_deref(),
            Some("products/v4/routes.test.ts")
        );
        assert_eq!(findings[0].line, Some(904));
        assert!(findings[0].message.contains("generic-api-key"));
        assert!(!findings[0].message.contains("DO_NOT_ECHO_THIS"));
    }

    #[test]
    fn placeholder_entry_point_guard_allows_scaffold_and_flags_unwired_ui() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("products/demo/app/page.tsx");
        std::fs::create_dir_all(page.parent().unwrap()).unwrap();
        std::fs::write(
            &page,
            "export default function Home() { return <p>Placeholder entry point</p>; }",
        )
        .unwrap();

        // Scaffold ticket: no components/ directory yet -> allowed.
        let mut touched = BTreeSet::new();
        touched.insert("products/demo/app/page.tsx");
        assert!(super::placeholder_entry_point_findings(dir.path(), &touched).is_empty());

        // UI ticket adds components/ but leaves placeholder page.tsx -> flagged.
        std::fs::create_dir_all(dir.path().join("products/demo/components/setup")).unwrap();
        let mut ui_touched = BTreeSet::new();
        ui_touched.insert("products/demo/components/setup/SetupView.tsx");
        let findings = super::placeholder_entry_point_findings(dir.path(), &ui_touched);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, super::PLACEHOLDER_ENTRY_POINT_RULE);
        assert_eq!(
            findings[0].path.as_deref(),
            Some("products/demo/app/page.tsx")
        );

        // Wiring app/page.tsx clears the finding.
        std::fs::write(
            &page,
            "import { SetupView } from '../components/setup/SetupView'; export default function Home() { return <SetupView />; }",
        )
        .unwrap();
        assert!(super::placeholder_entry_point_findings(dir.path(), &ui_touched).is_empty());
    }

    #[test]
    fn product_verify_commands_from_test_registry_scopes_unregistered_products() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("config/test-commands.v2.toml");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(
            &cfg,
            r#"
version = "test-commands.v2"

[[repositories."mario-guerra/mambo".commands]]
argv = ["cargo", "test", "--workspace"]
cwd = "crates"

[[repositories."mario-guerra/mambo".commands]]
argv = ["pnpm", "install", "--frozen-lockfile", "--ignore-workspace"]
cwd = "products/video-call-evaluation-v5"

[[repositories."mario-guerra/mambo".commands]]
argv = ["pnpm", "run", "test"]
cwd = "products/video-call-evaluation-v5"
"#,
        )
        .unwrap();

        let v5_cmds = super::product_verify_commands_from_test_registry(
            dir.path(),
            &["products/video-call-evaluation-v5/app/page.tsx".into()],
        )
        .expect("v5 commands resolved from test registry");
        assert_eq!(v5_cmds.len(), 2);
        assert!(
            v5_cmds
                .iter()
                .all(|c| c.cwd == "products/video-call-evaluation-v5")
        );

        // Cross-cutting diff returns None so caller keeps full verify profile.
        assert!(
            super::product_verify_commands_from_test_registry(
                dir.path(),
                &[
                    "products/video-call-evaluation-v5/app/page.tsx".into(),
                    "crates/orchestration/src/engine.rs".into(),
                ],
            )
            .is_none()
        );

        // Unregistered v6 returns None (fail-closed).
        assert!(
            super::product_verify_commands_from_test_registry(
                dir.path(),
                &["products/video-call-evaluation-v6/app/page.tsx".into()],
            )
            .is_none()
        );
    }
}
