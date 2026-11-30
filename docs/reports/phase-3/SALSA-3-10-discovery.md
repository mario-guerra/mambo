# SALSA-3-10 discovery report (sub-ticket 01 — verified facts, read-only)

Read-only discovery for SALSA-3-10 (normative ticket template and
`salsa ticket lint`). Every claim below was verified against the working
tree at branch `build/salsa-3-10`. No repository file was modified while
producing this report.

## 1. CLI command hierarchy and integration point

- Binary: `crates/salsa-cli/Cargo.toml:8-10` declares `[[bin]] name =
  "salsa"`, `path = "src/main.rs"`.
- Parser: `crates/salsa-cli/src/main.rs:71-75` defines `struct Cli` with
  a single optional `#[command(subcommand)] command: Option<Command>`;
  `main.rs:77-78` defines `enum Command` (clap `Subcommand` derive).
- Dispatch: `main.rs:317` `fn main() -> ExitCode` matches on
  `Cli::parse().command` and forwards each arm to a
  `pub(crate) fn *_command(...) -> ExitCode` function, e.g.
  `main.rs:391` → `plan::plan_command(...)` and `main.rs:396` →
  `kill::kill_command(...)`.
- Nested-subcommand precedent: `Command::Approve`, `Command::Check`,
  `Command::Escalation`, `Command::Artifact`, `Command::Gh` each wrap a
  dedicated `#[derive(Subcommand)]` enum (`main.rs:104-128`,
  `main.rs:200-312`). **The exact integration point for
  `salsa ticket lint <path>...` is a new `Command::Ticket { command:
  TicketCommand }` arm on `enum Command` (main.rs:77) with a
  `TicketCommand::Lint { paths: Vec<String> }` subcommand, dispatched
  from `fn main()` (main.rs:317) to a new command module** — matching
  the `kill.rs` / `plan.rs` / `version.rs` module convention
  (`main.rs:3-7` declares `mod identity_check; mod kill; mod migrate;
  mod plan; mod version;`).

## 2. Error, output, exit-code, and test conventions

- Errors go to **stderr** via `eprintln!` and the command returns
  `ExitCode::FAILURE`; e.g. `main.rs:410-430` (`migrate_command`:
  `eprintln!("migration failed: {error}")` then `ExitCode::FAILURE`).
- Success data goes to **stdout** via `println!` (e.g.
  `artifact_put_command`, `main.rs:465`; `version.rs:36`).
- Exit codes are `ExitCode::SUCCESS` / `ExitCode::FAILURE`, with one
  domain-specific extra code `NOT_FOUND_EXIT_CODE: u8 = 2`
  (`main.rs:67`). Lint pass/fail needs only SUCCESS/FAILURE.
- Commands that need no runtime are plain sync fns
  (`version.rs:27-38`); async work builds its own
  `tokio::runtime::Runtime` inside the command fn (`main.rs:415-421`).
  Lint is pure sync — no runtime needed.
- Test conventions: command modules carry in-file `#[cfg(test)] mod
  tests` unit tests (`version.rs:40-41`, `kill.rs`, `plan.rs:313-314`,
  `migrate.rs:210-211`, `main.rs:3848-3849`). `crates/salsa-cli` has
  **no `tests/` integration directory today**; `crates/contracts` has
  one (`crates/contracts/tests/{conformance,conformance_v1,
  conformance_v2,stage_contracts}.rs` plus `fixtures/`). Cargo's
  standard `tests/` + `env!("CARGO_BIN_EXE_salsa")` mechanism is
  available without new dependencies for true CLI exit-code/stream
  tests, with `env!("CARGO_TARGET_TMPDIR")` for disposable fixture
  files inside `target/`.

## 3. Library seam (the central decision)

Candidate placements inspected:

| Candidate | Evidence | Verdict |
|---|---|---|
| `crates/salsa-cli` (binary) | `salsa-cli/Cargo.toml:8-10` — binary-only package, no lib target | **Rejected**: not importable by `intake`; would force process spawning in SALSA-3-11. |
| New workspace crate (e.g. `ticket-lint`) | `crates/Cargo.toml:1-19` members list | Viable but strictly heavier: edits workspace members, `Cargo.lock`, and later `intake/Cargo.toml`. Not needed. |
| `crates/contracts` | see below | **Selected.** |

Why `crates/contracts` is the seam:

- Both present and future consumers already depend on it:
  `salsa-cli/Cargo.toml:21` and `intake/Cargo.toml:14` both declare
  `contracts = { path = "../contracts" }`. **Zero manifest changes**
  are required now, and **zero** will be required by SALSA-3-11.
- It is conceptually correct: `contracts/src/lib.rs:1-5` describes the
  crate as "Typed views of SALSA's canonical JSON envelopes"; the
  ticket's spec basis is Phase-3 SCOPE §W1 "ticket specification as a
  contract". The ticket format is a contract; its validator belongs
  with the contract vocabulary.
- Dependency weight: `contracts/Cargo.toml:12-14` lists only `chrono`,
  `serde`, `uuid`. The lint needs **none** of them — pure `std` string
  processing. No new third-party dependency is introduced anywhere.
- Acyclicity, proven from manifests: `contracts` depends on no
  workspace crate (`contracts/Cargo.toml:11-14` — only crates.io
  deps). Adding `contracts::ticket_lint` adds **no edge** to the crate
  graph. Existing edges remain `salsa-cli → contracts` and
  `intake → contracts`; there is no `contracts → *workspace*` edge, so
  no cycle is possible, and neither `intake → salsa-cli` nor
  `salsa-cli → intake` is introduced.
- `crates/contracts` is **not** a locked path. `.lockedfiles` locks
  repo-root `contracts/schemas/*` and `contracts/tests/*` (the frozen
  JSON schemas and ajv suite), which are distinct from the
  `crates/contracts` Rust crate. No frozen schema is read or changed by
  this ticket.

**Confirmed: SALSA-3-10 adds no `intake` dependency.** `intake` already
reaches the seam through its existing `contracts` path dependency
(`intake/Cargo.toml:14`); there is no present compile-time or
conformance-test requirement to touch `crates/intake` at all.
SALSA-3-11's ticket (`docs/tickets/phase-3/SALSA-3-11-...md:25-27`)
calls the lint on "submitted ticket content", i.e. text — so the facade
takes ticket text, not paths, and path/IO handling stays in the CLI.

Grep-backed symbol evidence at intended call sites: `salsa-cli` already
imports `contracts::{...}` (`main.rs:33-39`) and `kill.rs:28` does
`use contracts::{...}` — the `use contracts::ticket_lint::...` import
path is immediately available in both consumers.

## 4. Data-flow traces

**CLI trace:** `salsa ticket lint a.md b.md` → clap parses
`Command::Ticket { TicketCommand::Lint { paths } }` (clap
`required = true` rejects zero paths with usage error, matching existing
arg conventions) → dispatch in `main()` → for each path **in argument
order**: `fs::read` (read failure ⇒ one stderr diagnostic, continue with
next path) → `String::from_utf8` (invalid UTF-8 ⇒ one stderr diagnostic,
continue) → `contracts::ticket_lint::lint_ticket(&text)` → `Vec<
Violation>` already deterministically sorted (line, column, rule id) →
render one line per violation to **stderr** as
`path:line:col: rule-id: message (fix: remedy)` → after all paths:
`ExitCode::SUCCESS` iff no diagnostics were emitted, with **no stdout
output on success**; otherwise `ExitCode::FAILURE`.

**Future intake trace (SALSA-3-11, no process spawn):** intake handler
holds ticket content as `String` → calls
`contracts::ticket_lint::lint_ticket(&content)` in-process (sync, no
IO, no DB, no network, no env reads) → receives the same structured
`Vec<Violation>` (rule id, line, column, message, remedy) → maps them
into its refusal diagnostic. No CLI involvement, no subprocess.

## 5. Corpus inventory (docs/tickets/phase-3/)

Files: `README.md`, `SCOPE.md` (not tickets), and 15 ticket files
`SALSA-3-01` … `SALSA-3-15`. **CUT classification: zero tickets are
CUT.** Status words observed: `MERGED` (3-01…3-09, each with a
parenthetical) and `PROPOSED` (3-10…3-15). All 15 are therefore non-CUT
corpus members that must lint clean.

Observed structure (verified per file):

- **Title** — line 1, `# SALSA-3-NN — <title>` (em dash); two carry a
  trailing `*(direct)*` marker (3-01:1, 3-07:1).
- **Metadata block** — `**Sprint:** … · **Priority:** … · **Effort:** …
  · **Status:** …`, frequently wrapped across lines (3-02:3-5,
  3-04:3-8, 3-09:3-5). Status value = vocabulary word optionally
  followed by a parenthetical, e.g. `MERGED (58bee7c)` (3-03:3).
- **`**Depends on:**`** — present in all 15, value starts on the marker
  line (e.g. 3-10:6, 3-01:5).
- **`**Spec basis:**`** — present in all 15 (e.g. 3-01:9, 3-10:9).
- **Numbered `##` sections** — `Why`, `Required change`, `Acceptance
  criteria`, `Out of scope`, `Permitted new dependencies` present in
  all 15 and always in that relative order. Extra sections occur and
  must stay legal: `Verified facts…` (3-01:25, 3-03:27, 3-08:27,
  3-09:32), `Post-merge validation…` (3-09:88) and `Grant required`
  (3-09:96). One heading carries a suffix: `## 1. Why — a live defect,
  not a hypothetical` (3-05:15). Subsections `### Part A/B` exist
  (3-02:33,42; 3-05:44,53) and must not be mistaken for sections.
- **Acceptance criteria form** — W1 tickets (3-10…3-15) use `- [ ]`
  checkboxes (e.g. 3-10:56). **W0 tickets (3-01…3-09) use plain
  numbered lists with zero checkbox items** (grep `^- \[ \]|^- \[x\]`
  = 0 matches in each).
- **Amendment block** — exactly one in the corpus: `(amended 2026-11-29
  after phase-0 discovery — see …)` (3-03:4-5). No ticket has more
  than one.
- **Citation syntax** — backticked `path:line` / `path:line-line`
  (e.g. `crates/intake/src/lib.rs:62-80` 3-03:32,
  `crates/gh/src/gitwork.rs:170` 3-05:29) and anchored doc references
  (`§W1` 3-10:9, `§5` 3-09:5). Backtick spans that are *not* file
  citations also exist and must not be flagged: `127.0.0.1:9070`
  (3-03:35), `restatedev/restate:1.8.1` (3-03:42), `sha256:…`
  (3-09:36,39).

`docs/operations/submitting-work.md` §2 documents the older phase-2
ticket form (Overview/Technical/Validation/…). SALSA-3-10's Required
change #1 names the **phase-3** section set explicitly; the phase-3
corpus (15/15 files) is uniform on that newer form, so the template
codifies it. phase-1/phase-2 corpora are out of scope by the ticket.

## 6. Proposed minimum rule table (authority: SALSA-3-10 §2.1)

| Rule id | Requirement (ticket authority) | Corpus status |
|---|---|---|
| TKT001 | line 1 is `# SALSA-<n>-<nn> — <title>` (title header) | 15/15 pass |
| TKT002 | metadata keys Sprint, Priority, Effort, Status each exactly once, in order, before Depends on (metadata line) | 15/15 pass |
| TKT003 | Status value starts with one of PROPOSED, PLANNED, PARKED, BLOCKED, BUILDING, MERGED, CUT (closed vocabulary) | 15/15 pass |
| TKT004 | exactly one `**Depends on:**`, non-empty value (required metadata) | 15/15 pass |
| TKT005 | exactly one `**Spec basis:**`, after Depends on, non-empty value | 15/15 pass |
| TKT006 | each required `##` section present exactly once (Why, Required change, Acceptance criteria, Out of scope, Permitted new dependencies) | 15/15 pass |
| TKT007 | required sections in template order (extras allowed between) | 15/15 pass |
| TKT008 | ≥1 checkbox-style acceptance criterion | **3-01…3-09 FAIL** (numbered items, no checkbox); 3-10…3-15 pass |
| TKT009 | Out of scope section non-empty | 15/15 pass |
| TKT010 | at most one amendment block (`(amended <date> …)`) | 15/15 pass |
| TKT011 | file:line citations well-formed: `` `path.ext:N` `` or `` `path.ext:N-N` `` | 15/15 pass (all 8 candidates valid; non-citation spans excluded by the extension-before-colon candidate test) |

Corpus conventions selected compatible *syntax* (em-dash title, wrapped
metadata, numbered sections, heading suffixes, ordered-list criteria)
but do **not** weaken ticket-mandated requirements: the ticket mandates
"at least one checkbox-style acceptance criterion", so TKT008 stands
and the nine W0 tickets need conformance edits (exact edits §7).

## 7. Exact non-CUT corpus violations against the proposed rules

Only TKT008 fires. Violating files and the acceptance-criteria section
each must convert (GFM supports checkboxes on ordered-list items, so
numbering — and cross-references like "AC2/AC3" — are preserved via
`N. [x] …` / `N. [ ] …`):

| File | AC section | Items | Checked-state source |
|---|---|---|---|
| SALSA-3-01-rust-ci.md | §4 (line 55) | 5 | status line 3: "AC2/AC3 run URLs pending" ⇒ 2,3 `[ ]`; 1,4,5 `[x]` |
| SALSA-3-02-secret-dependency-scanning.md | §3 (line 57) | 5 | status 3-5: "AC1 red/green CI run URLs pending" ⇒ 1 `[ ]`; 2-5 `[x]` |
| SALSA-3-03-kill-switch.md | §4 (line 94) | 5 | MERGED clean ⇒ all `[x]` |
| SALSA-3-04-daily-spend-ceiling.md | §3 (line 54) | 5 | MERGED; AC4's own text admits the pending-live-evidence note ⇒ all `[x]` |
| SALSA-3-05-deterministic-diff-guards.md | §3 (line 72) | 5 | MERGED clean ⇒ all `[x]` |
| SALSA-3-06-publish-dry-run.md | §3 (line 47) | 4 | MERGED clean ⇒ all `[x]` |
| SALSA-3-07-injection-defense-model.md | §3 (line 62) | 5 | MERGED clean ⇒ all `[x]` |
| SALSA-3-08-local-publication-target.md | §4 (line 79) | 6 | MERGED; deferred items are live-dogfood evidence outside the ACs (exit note §"Honest limitations") ⇒ all `[x]` |
| SALSA-3-09-discovery-first-planning.md | §4 (line 78) | 4 | MERGED; pending items live in §5 (post-merge, not ACs) ⇒ all `[x]` |

No other rule fires on any of the 15 files (verified by targeted greps
summarized in §5/§6; re-verified mechanically by the implemented linter
before commit).

## 8. Phase-3 report conventions and locked paths

- Exit-note convention: `docs/reports/phase-3/SALSA-3-NN-exit-note.md`
  (3-01…3-08) with sections for acceptance criteria, DoD outputs, and
  honest limitations (e.g. `SALSA-3-07-exit-note.md:1-30`). This
  ticket's exit note: `docs/reports/phase-3/SALSA-3-10-exit-note.md`.
- Escalations ledger: `docs/reports/phase-3/escalations.md`, sections
  `## E3-NN — <title> (<date>, <state>)` (latest: E3-07). No escalation
  is needed: a viable acyclic seam exists and no frozen contract or
  locked path must change.
- Locked paths re-confirmed from `.lockedfiles`: `contracts/schemas/*`,
  `contracts/tests/*`, `docs/policies/*`, ADRs, `docs/tickets/
  phase-1/*`, `.agent/workflows/*`, `.github/workflows/*` (CI wiring
  stays out of scope), `infra/plane-b/*`, `.lockedfiles`, `.gitignore`,
  `AGENTS.md`. None of the planned writes (`crates/contracts`,
  `crates/salsa-cli`, `docs/operations/ticket-template.md`,
  `docs/tickets/phase-3/*.md`, `docs/reports/phase-3/*`) match any
  locked glob. `docs/tickets/phase-3/*` is **not** locked (only
  phase-1 is).

## 9. Candidate modified files (with rationale)

| File | Change | Rationale |
|---|---|---|
| `crates/contracts/src/lib.rs` | add `pub mod ticket_lint;` | expose the seam (lib.rs currently has no modules; single-file crate) |
| `crates/contracts/src/ticket_lint.rs` | new | table-driven lint core + unit accept/reject tests |
| `crates/salsa-cli/src/main.rs` | add `mod ticket;`, `Command::Ticket` arm + dispatch | integration point (§1) |
| `crates/salsa-cli/src/ticket.rs` | new | `lint_command` following `kill.rs`/`version.rs` module convention |
| `crates/salsa-cli/tests/ticket_lint_cli.rs` | new | real-binary CLI tests via `CARGO_BIN_EXE_salsa` (exit codes, streams, determinism, unreadable path, invalid UTF-8, corpus) |
| `docs/operations/ticket-template.md` | new | normative template |
| `docs/tickets/phase-3/SALSA-3-01…09` | AC checkbox conformance (§7) | TKT008 |
| `docs/reports/phase-3/SALSA-3-10-{discovery,design,exit-note}.md` | new | gate + evidence artifacts |

No `Cargo.toml`, `Cargo.lock`, or `crates/intake` change anywhere.
