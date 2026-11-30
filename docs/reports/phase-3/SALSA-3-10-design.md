# SALSA-3-10 implementation-ready design (sub-ticket 02)

Converts the discovery report (`SALSA-3-10-discovery.md`) into the sole
implementation authorization. Every decision below is closed; no
implementation choice is left open.

## 1. Exact file list

Add:
- `crates/contracts/src/ticket_lint.rs` — lint core (module of the
  `contracts` crate per discovery §3).
- `crates/salsa-cli/src/ticket.rs` — CLI command module (convention:
  discovery §1, `main.rs:3-7`).
- `crates/salsa-cli/tests/ticket_lint_cli.rs` — real-binary CLI tests.
- `docs/operations/ticket-template.md` — normative template.
- `docs/reports/phase-3/SALSA-3-10-exit-note.md` — exit note.

Modify:
- `crates/contracts/src/lib.rs` — one line: `pub mod ticket_lint;`.
- `crates/salsa-cli/src/main.rs` — `mod ticket;`, `Command::Ticket`
  variant + `TicketCommand` enum + dispatch arm (integration point
  `main.rs:77` / `main.rs:317`, discovery §1).
- `docs/tickets/phase-3/SALSA-3-{01..09}-*.md` — TKT008 conformance
  only, exactly as enumerated in discovery §7.

No manifest (`Cargo.toml`/`Cargo.lock`) change; no `crates/intake`
change; no third-party dependency; no locked path (discovery §8).

## 2. Library facade (`contracts::ticket_lint`)

```rust
/// One rule violation. All fields the CLI and intake (SALSA-3-11)
/// need to render an actionable diagnostic.
pub struct Violation {
    pub rule: &'static str,   // stable rule id, e.g. "TKT008"
    pub line: usize,          // 1-based; 1 for whole-file findings
    pub column: usize,        // 1-based; 1 unless a span is known
    pub message: String,      // what is wrong, specific to the finding
    pub remedy: &'static str, // what to change, template terminology
}

/// Table entry: one normative, mechanically checked template rule.
pub struct Rule {
    pub id: &'static str,
    pub requirement: &'static str, // the template's MUST sentence
    pub remedy: &'static str,
    check: fn(&TicketSource) -> Vec<Finding>, // private; Finding =
                                              // (line, column, message);
                                              // lint_ticket attaches
                                              // the rule id and remedy
}

/// The rule table (authority: SALSA-3-10 §2.1; discovery §6).
pub static RULES: &[Rule];

/// Lint one ticket's text. Pure, synchronous, deterministic:
/// no IO, no network, no DB, no env reads, no subprocess, no model.
/// Returned violations are sorted by (line, column, rule id).
pub fn lint_ticket(content: &str) -> Vec<Violation>;
```

- Input boundary: **text in, diagnostics out**. Path reading, UTF-8
  decoding, and read-failure reporting are the caller's job (CLI now,
  intake in SALSA-3-11 — which receives ticket *content*, discovery
  §3/§4). `lint_ticket` cannot fail: malformed input yields violations,
  never errors or panics.
- Ownership: `Violation` is plain owned data (`String` message), so
  intake can move it into refusal payloads without lifetimes.
- `TicketSource` is a private extraction struct (line table, fenced-
  code-block mask, prelude extent, `##` heading list with line numbers,
  section content ranges). Extraction never fails; each rule's `check`
  inspects it independently, so one structural failure (e.g. missing
  section) cannot stop evaluation of unrelated rules.
- Dependent-rule policy: a rule whose subject is absent stays silent
  when another rule already reports the absence (TKT008/TKT009 skip
  when TKT006 reports the section missing; TKT003 skips when TKT002
  reports `**Status:**` missing). No cascading noise.
- Markdown handling: lines inside ``` fences are excluded from heading,
  metadata, checkbox, amendment, and citation scanning.

## 3. Rule catalog (table-driven, closed)

Stable ids, detection, location, remedy. "Prelude" = lines before the
first level-2 heading. Authority for every rule: SALSA-3-10 §2.1;
syntax selected by the phase-3 corpus (discovery §5).

| Id | Detection (violation when…) | Location | Remedy (summary) |
|---|---|---|---|
| TKT001 | line 1 does not match `# SALSA-<digits>-<digits> — <non-empty title>` (literal ` — ` em dash) | 1:1 | retitle line 1 to `# SALSA-N-NN — <title>` |
| TKT002 | any of `**Sprint:**`, `**Priority:**`, `**Effort:**`, `**Status:**` missing from the prelude, duplicated, or out of that order / after `**Depends on:**` | missing ⇒ 1:1; duplicate/misorder ⇒ offending line | add/merge/reorder the metadata keys |
| TKT003 | first word after `**Status:**` (skipping whitespace, incl. a wrap) is not one of PROPOSED, PLANNED, PARKED, BLOCKED, BUILDING, MERGED, CUT (exact upper-case; parenthetical may follow) | the `**Status:**` line | use a closed-vocabulary status word |
| TKT004 | `**Depends on:**` missing from the prelude, duplicated, or with an empty same-line value | missing ⇒ 1:1; else offending line | add `**Depends on:** <deps or "none">` |
| TKT005 | `**Spec basis:**` missing, duplicated, before `**Depends on:**`, or with an empty same-line value | missing ⇒ 1:1; else offending line | add `**Spec basis:** <authority>` after Depends on |
| TKT006 | a required section (Why, Required change, Acceptance criteria, Out of scope, Permitted new dependencies) has no matching `##` heading, or matches more than one | missing ⇒ 1:1; duplicate ⇒ duplicate's line | add the `## N. <name>` heading / remove the duplicate |
| TKT007 | the required sections present do not appear in template order (extras allowed between them) | first out-of-order heading's line | reorder sections to the template order |
| TKT008 | the Acceptance criteria section contains no checkbox item: list marker (`-`, `*`, `+`, or `N.`/`N)`) followed by `[ ]`, `[x]`, or `[X]` | AC heading line | make at least one criterion a checkbox item |
| TKT009 | the Out of scope section has no non-blank content line before the next `##` heading / EOF | OOS heading line | state what is out of scope (never leave it empty) |
| TKT010 | more than one amendment block: occurrences of `(amended ` outside code fences | each extra occurrence's line:col | collapse to one amendment or rewrite the ticket clean |
| TKT011 | a backtick span that is a file:line citation candidate (contains `.`+lowercase-letters extension immediately before a `:` followed by a digit) does not match `path.ext:N` or `path.ext:N-N` exactly | span's line:col | cite as `path:line` or `path:line-line` |

Section-heading matching (TKT006/7/8/9): a `##` heading matches a
required name when, after stripping `## `, optional `N. ` numbering,
the text equals the name or continues with a non-alphanumeric character
(covers `## 1. Why — a live defect, not a hypothetical`, 3-05:15).
Matching is case-sensitive; the template fixes exact casing. `###`
headings never match (3-02/3-05 `### Part A/B`).

TKT011 candidate test is deliberately narrow (discovery §5): it
validates the *form* of spans that attempt `file:line`, and provably
excludes corpus non-citations (`127.0.0.1:9070`, `restatedev/
restate:1.8.1`, `sha256:…` — no `.`+alpha extension before the colon).
Anchored doc references (`§W1`) are free-form and not candidates.

Every rule gets: one accept fixture and ≥1 reject fixture as unit
tests in `ticket_lint.rs`, built around a single known-good minimal
ticket literal mutated per case.

## 4. Determinism

- Per file, `lint_ticket` sorts by `(line, column, rule id)` with
  `sort_by` on a `Vec` before returning; all internal collections are
  `Vec`s in rule-table order — no `HashMap`/`HashSet` touches output.
- Across files, the CLI preserves argument order and concatenates
  per-file output.
- No environment, locale, time, or path-dependent behavior exists in
  the core; the CLI prints paths exactly as supplied.

## 5. CLI definition

```rust
// main.rs
/// Ticket-contract operations.
Ticket { #[command(subcommand)] command: TicketCommand },

#[derive(Debug, Subcommand)]
enum TicketCommand {
    /// Validate ticket files against the normative template.
    Lint {
        /// One or more ticket markdown files.
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<String>,
    },
}
// dispatch: Some(Command::Ticket { command: TicketCommand::Lint { paths } })
//     => ticket::lint_command(&paths),
```

`ticket::lint_command(paths: &[String]) -> ExitCode`:

1. For each path in supplied order: `fs::read` → on error emit
   `eprintln!("{path}: cannot read ticket: {error}")`, record failure,
   continue. `String::from_utf8` → on error emit
   `eprintln!("{path}: ticket is not valid UTF-8")`, record failure,
   continue.
2. `contracts::ticket_lint::lint_ticket(&text)`; render each violation
   to stderr: `"{path}:{line}:{column}: {rule}: {message} (fix:
   {remedy})"`.
3. Return `ExitCode::SUCCESS` iff zero diagnostics were emitted, else
   `ExitCode::FAILURE`. Valid input ⇒ **no output on either stream**
   (silent success). Zero paths ⇒ clap usage error (exit 2, existing
   convention). Streams/exit per discovery §2.

Rendering is factored as `fn render(path: &str, v: &Violation) ->
String` so unit tests cover formatting without IO.

## 6. Test plan (names final)

`crates/contracts/src/ticket_lint.rs` `#[cfg(test)]`:
- `conforming_ticket_yields_no_violations` (accept-all baseline)
- per-rule accept/reject: `tkt001_*`, `tkt002_*` (missing, duplicate,
  misordered), `tkt003_*` (bad word, wrapped MERGED accept),
  `tkt004_*`, `tkt005_*`, `tkt006_*` (missing, duplicate, heading
  suffix accept, extra sections accept), `tkt007_*`, `tkt008_*`
  (ordered-checkbox accept, no-checkbox reject, missing-section
  silence), `tkt009_*`, `tkt010_*` (zero/one accept, two reject),
  `tkt011_*` (valid forms, malformed tail reject, non-citation spans
  accept, fence exclusion)
- `malformed_structure_still_evaluates_independent_rules`
  (multi-violation accumulation, no fail-at-first)
- `violations_sorted_by_line_column_then_rule_id` (same-location
  ordering)
- `empty_input_reports_whole_file_rules` (robustness)

`crates/salsa-cli/src/ticket.rs` `#[cfg(test)]`:
- `render_includes_path_location_rule_and_remedy`
- `direct_library_call_needs_no_process` (calls
  `contracts::ticket_lint::lint_ticket` in-process — the SALSA-3-11
  consumer proof)

`crates/salsa-cli/tests/ticket_lint_cli.rs` (runs the real binary via
`env!("CARGO_BIN_EXE_salsa")`, fixtures under
`env!("CARGO_TARGET_TMPDIR")`):
- `valid_ticket_exits_zero_with_no_output`
- `invalid_ticket_exits_nonzero_reporting_every_violation`
- `unreadable_path_is_reported_and_later_paths_still_processed`
- `invalid_utf8_is_reported_and_later_paths_still_processed`
- `diagnostics_follow_supplied_argument_order`
- `repeated_runs_are_byte_identical` (determinism)
- `zero_paths_is_a_usage_error`
- `phase3_corpus_lints_clean` (lints every
  `docs/tickets/phase-3/SALSA-3-*.md` from `CARGO_MANIFEST_DIR`,
  keeping the corpus contract enforced by `cargo test`)

## 7. Template document (`docs/operations/ticket-template.md`)

Structure: (1) the canonical skeleton; (2) a normative rules section
where every mechanically enforced requirement is a MUST/MUST NOT
sentence tagged with its rule id (`[TKT001]`…`[TKT011]`) — exactly the
`requirement` strings in the rule table, so template and lint cannot
drift; (3) non-enforced guidance (SHOULD) clearly separated — e.g.
sequential section numbering, `Verified facts` section usage, P0–P2
priority and S/M/L effort vocabularies; (4) how to run
`salsa ticket lint`. No MUST outside (2) is tagged as mechanically
checked; every lint rule appears in (2) — satisfying AC1's "no
unlisted rules, no unenforced MUSTs tagged as checked".

## 8. Corpus remediation

Exactly the TKT008 edits of discovery §7: in each W0 ticket's
Acceptance criteria section, each top-level ordered item `N. ` becomes
`N. [x] ` (or `N. [ ] ` for the status-line-named pending items
3-01 AC2/AC3, 3-02 AC1). Continuation lines, numbering, wording, and
every other byte of the tickets are unchanged. No CUT tickets exist;
nothing else is edited.

## 9. DoD and evidence

From `crates/` with the pinned 1.100.0 toolchain: `cargo fmt --check`,
`cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace`. Corpus evidence: `cargo run -p salsa-cli --
ticket lint docs/tickets/phase-3/SALSA-3-*.md` exits 0 with no output
(recorded in the exit note; `README.md`/`SCOPE.md` are not tickets and
are excluded by the `SALSA-3-*` glob). One commit:
`SALSA-3-10: Normative ticket template and `salsa ticket lint``.
