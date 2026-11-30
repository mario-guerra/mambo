# SALSA-3-10 — Exit note: normative ticket template and `salsa ticket lint`

Status: complete. Single commit on `build/salsa-3-10`.

## 1. What was built

- `crates/contracts/src/ticket_lint.rs` — the lint core. Pure-std,
  table-driven rule engine exposed as `contracts::ticket_lint`. Public
  surface: `Violation { line, column, rule, message, remedy }` and
  `lint_ticket(&str) -> Vec<Violation>`. No I/O, no DB, no network, no
  clock: deterministic by construction. 31 unit tests.
- `crates/salsa-cli/src/ticket.rs` + wiring in `main.rs` — the
  `salsa ticket lint <PATH>...` command. Reads each file, calls the
  library, renders `path:line:col: RULE: message (fix: remedy)` to
  stderr; silent exit 0 when everything is clean. Read failures and
  invalid UTF-8 are reported per-path and later paths still processed.
  Zero paths is a clap usage error (exit 2). 2 unit tests + 8
  integration tests (`crates/salsa-cli/tests/ticket_lint_cli.rs`),
  including a corpus-clean test and a byte-identical determinism test.
- `docs/operations/ticket-template.md` — the normative template. §2
  states each MUST rule tagged with its rule id ([TKT001]–[TKT011]),
  mirroring the `RULES` table exactly; §3 is unenforced guidance; §4 is
  usage.
- Gate documents `SALSA-3-10-discovery.md` and `SALSA-3-10-design.md`
  in `docs/reports/phase-3/` (sub-tickets 01 and 02 per the
  SALSA-3-08 decision-ledger precedent).

## 2. Key design decisions

- **Library seam: `contracts::ticket_lint`.** Both `salsa-cli`
  (`crates/salsa-cli/Cargo.toml:21`) and `intake`
  (`crates/intake/Cargo.toml:14`) already depend on the `contracts`
  path crate, so the future intake consumer (SALSA-3-11) can call
  `lint_ticket` in-process with **zero Cargo.toml/Cargo.lock changes**.
  No new workspace member, no new external dependency.
- **The template codifies existing phase-3 practice**, derived from
  reading all 15 phase-3 tickets (none CUT): em-dash title form,
  Sprint/Priority/Effort/Status metadata, `**Depends on:**` /
  `**Spec basis:**`, five required numbered `##` sections with extras
  permitted, checkbox acceptance criteria, non-empty Out of scope,
  at most one amendment block, `path:line` citation form.
- **Dependent-rule silence** avoids cascading noise: TKT003 (status
  vocabulary) is silent when TKT002 already reports Status
  missing/duplicated; TKT008/TKT009 are silent unless their section
  matches exactly once (TKT006 owns missing/duplicate sections).
- **Determinism:** violations sorted by `(line, column, rule)`; files
  processed in argument order; fenced code blocks excluded from all
  scans.

## 3. Rule table summary

| Rule | Checks | Remedy direction |
|---|---|---|
| TKT001 | Line 1 is `# SALSA-N-NN — <title>` (em dash) | fix the title line |
| TKT002 | Sprint/Priority/Effort/Status each exactly once, in order, before Depends-on | add/reorder metadata |
| TKT003 | Status value in closed vocabulary (PROPOSED, PLANNED, PARKED, BLOCKED, BUILDING, MERGED, CUT) | use a known status |
| TKT004 | `**Depends on:**` exactly once with a same-line value | add the line |
| TKT005 | `**Spec basis:**` exactly once, after Depends-on, same-line value | add/move the line |
| TKT006 | The five required `##` sections (Why, What, Acceptance criteria, Out of scope, Validation) each exactly once | add the missing section |
| TKT007 | Required sections appear in canonical relative order (extras allowed between) | reorder sections |
| TKT008 | Acceptance criteria contains ≥1 checkbox item (`- [ ]` / `N. [x]` …) | make criteria checkable |
| TKT009 | Out of scope is non-empty | state exclusions |
| TKT010 | At most one `(amended ` block | consolidate amendments |
| TKT011 | Backticked `file.ext:N` citations use `path:N` or `path:N-N` | fix citation form |

## 4. Corpus conformance

Running the lint over the pre-change corpus produced exactly 9
violations — all TKT008 (plain numbered acceptance-criteria lists with
no checkboxes) on SALSA-3-01 through SALSA-3-09. The W1 tickets
(3-10..3-15) already used `- [ ]` checkboxes.

Conformance edits: 44 acceptance-criteria lines across 9 files
converted from `N. <text>` to `N. [x] <text>` / `N. [ ] <text>`.
Checked-state mapping, taken from each ticket's own status narrative:

- SALSA-3-01 AC2/AC3 → `[ ]` (green/red run URLs still pending per the
  ticket's status line); all other 3-01 ACs `[x]`.
- SALSA-3-02 AC1 → `[ ]` (red/green run URLs pending); others `[x]`.
- SALSA-3-03..3-09: all ACs `[x]` (these tickets are MERGED with their
  criteria met; 3-08's deferred live-dogfood items and 3-09's pending
  items live outside the acceptance-criteria section).

The diff is purely structural (44 insertions, 44 deletions; no wording
changes).

Evidence (post-conformance), run from the worktree root:

```text
$ ./crates/target/debug/salsa ticket lint docs/tickets/phase-3/SALSA-3-*.md
(no output)
exit code: 0
files linted: 15
```

The glob `SALSA-3-*.md` is used deliberately: `README.md` and
`SCOPE.md` in that directory are not tickets and are out of the
template's domain.

## 5. Definition of done

All from `crates/` with the pinned toolchain (1.100.0 via
`rust-toolchain.toml`):

- `cargo fmt --check` — clean, exit 0.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean,
  exit 0.
- `cargo test --workspace` — all green, exit 0. Includes the 31 new
  `contracts::ticket_lint` unit tests, 2 `salsa-cli` ticket unit tests,
  and 8 integration tests (`8 passed; 0 failed` in
  `ticket_lint_cli.rs`, among them `phase3_corpus_lints_clean` and
  `repeated_runs_are_byte_identical`).

## 6. Honest limitations

- TKT011's citation candidate heuristic is deliberately narrow: only
  backtick spans matching `*.ext:digit` with an all-lowercase-ASCII
  extension are candidates, so IPs (`127.0.0.1:9070`), digests
  (`sha256:…`), and image tags (`restatedev/restate:1.8.1`) are never
  false positives — but unusual citation misuse outside that shape is
  not caught.
- Section-heading matching is case-sensitive and exact on the section
  name (optional `N. ` prefix, optional ` — suffix` allowed); a typo'd
  heading reads as a missing section (one TKT006 violation), which is
  the intended fail-direction but can read as indirect.
- Metadata values must be on the same line as their key; the template
  documents this, but it is stricter than Markdown requires.
- The template codifies the **phase-3** ticket form specifically.
  `docs/operations/submitting-work.md` describes an older phase-2
  shape; it was intentionally not changed (out of scope).
- The checked-state mapping in §4 is my reading of each ticket's status
  narrative; if an architect judges differently, flipping `[x]`/`[ ]`
  on an item does not affect lint cleanliness (both forms satisfy
  TKT008).
