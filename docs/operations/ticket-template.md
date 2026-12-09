# The canonical ticket template

This document is the contract for MAMBO ticket files (SALSA-3-10). It
codifies the existing phase-3 ticket practice; it does not invent a
new format. Section 2 is **binding**: every MUST/MUST NOT sentence
there is mechanically enforced by `mambo ticket lint`, and the lint
enforces **no rule that is not listed there**. Section 3 is guidance
and is **not** mechanically checked.

The key words MUST, MUST NOT, and SHOULD are used as in RFC 2119.

**How to read the rule tags.** Each binding sentence in Section 2
starts with a bold bracketed tag such as **[TKT001]**. That tag is the
rule's id, the same way `E0308` names a Rust compiler error. When the
lint rejects a ticket, every diagnostic names the rule that fired
(`my-ticket.md:1:1: TKT001: …`), and searching this document for that
id takes you straight to the sentence that governs it. The tags label
the rules in this document only: **do not copy them into your
ticket**. A conforming ticket contains none of them, as the worked
example `docs/tickets/phase-3/SALSA-3-23-backup-dr.md` shows.

## 1. Canonical skeleton

```markdown
# MAMBO-3-NN — <title>

**Sprint:** 3 / W1 · **Priority:** P0 · **Effort:** M · **Status:**
PROPOSED

**Depends on:** <tickets that must merge first, or "none">. Touches
<crates/docs this ticket modifies>.

**Spec basis:** <the authority this ticket executes: SCOPE section,
escalation id, ADR, audit row>.

## 1. Why

<The problem in plain language and why it matters.>

## 2. Required change

1. <Numbered, binding statements of what must be built.>

## 3. Acceptance criteria

- [ ] <Checkbox criteria; all must hold for the ticket to be done.>

## 4. Out of scope

- <Explicitly forbidden work, even if trivially easy.>

## 5. Permitted new dependencies

None. <Or the exhaustive list; anything unlisted is forbidden.>

## 6. Live seams

<Every boundary the offline tests stub, each paired with the scripted
live check that covers it — or `None.` plus a one-sentence
justification.>
```

## 2. Binding rules (mechanically enforced)

### Title and metadata

- **[TKT001]** Line 1 MUST be the title heading
  `# MAMBO-<N>-<NN> — <title>`: literal `# MAMBO-`, the numeric
  phase and ticket numbers joined by `-`, a spaced em dash (` — `),
  and a non-empty title. A trailing marker such as `*(direct)*` is
  part of the title and is allowed. The historical `SALSA-` prefix is
  accepted for pre-rebrand tickets, which are immutable recorded history
  (see `docs/naming-history.md`); new tickets always use `MAMBO-`.
- **[TKT002]** The prelude (everything before the first `##` heading)
  MUST contain each metadata key `**Sprint:**`, `**Priority:**`,
  `**Effort:**`, and `**Status:**` exactly once, in that order, before
  `**Depends on:**`. The block may wrap across lines.
- **[TKT003]** The `**Status:**` value MUST start with one of the
  closed vocabulary words `PROPOSED`, `PLANNED`, `PARKED`, `BLOCKED`,
  `BUILDING`, `MERGED`, or `CUT` (upper-case). A parenthetical may
  follow, e.g. `MERGED (58bee7c)`.
- **[TKT004]** The prelude MUST contain `**Depends on:**` exactly
  once, and its value MUST start on the same line (use `none` when
  there are no dependencies).
- **[TKT005]** The prelude MUST contain `**Spec basis:**` exactly
  once, after `**Depends on:**`, and its value MUST start on the same
  line.

### Sections

- **[TKT006]** Each required section — `Why`, `Required change`,
  `Acceptance criteria`, `Out of scope`, `Permitted new dependencies`
  — MUST appear exactly once as a level-2 (`##`) heading. Headings
  may carry a `N.` number and a suffix after the name (e.g.
  `## 1. Why — a live defect, not a hypothetical`); `###` subsections
  are free-form.
- **[TKT007]** The required sections MUST appear in the order listed
  in TKT006. Additional sections (e.g. `Verified facts`,
  `Post-merge validation`, `Grant required`) may appear anywhere
  between or after them.
- **[TKT008]** The Acceptance criteria section MUST contain at least
  one checkbox-style criterion: a list item (`-`, `*`, `+`, `N.`, or
  `N)`) carrying `[ ]` or `[x]`.
- **[TKT009]** The Out of scope section MUST NOT be empty.

### Amendments and citations

- **[TKT010]** A ticket MUST NOT contain more than one amendment
  block. An amendment block opens with `(amended <date> …`. If a
  second amendment would be needed, the ticket is rewritten clean
  instead, so planning always consumes one coherent document.
- **[TKT011]** Verified claims are cited in backticks as `file:line`
  (`crates/intake/src/lib.rs:62-80`) or as an anchored doc reference
  (`SCOPE.md §W1`). Any backticked span that attempts a file:line
  citation — i.e. has a file extension immediately before a colon
  followed by a digit — MUST have exactly the form `path:line` or
  `path:line-line`. Spans that are not file:line citations (hosts,
  ports, image tags, digests) are not constrained.

### Live seams

- **[TKT012]** A ticket whose numeric phase in the TKT001 title is 7
  or greater MUST contain a `Live seams` section exactly once as a
  level-2 (`##`) heading, after the `Permitted new dependencies`
  section (headings follow the TKT006 conventions: an optional `N.`
  number and a suffix are allowed). The section MUST NOT be empty: it
  MUST enumerate every boundary the ticket's offline tests stub
  (external APIs, realtime channels, auth/keys, production-build
  behavior), each paired with the scripted live check that covers it —
  or state `None.` followed by a one-sentence justification when the
  ticket genuinely has no stubbed external seam (most factory-internal
  tickets); a bare `None.` with nothing after it is a violation.
  *Applicability is deterministic and parsed from the title alone:*
  tickets with phase 6 or lower predate this rule and are immutable
  recorded history, so the rule does not apply to them; phase 7 is the
  first phase authored after the rule landed. The lint checks the
  section's presence, uniqueness, position, non-emptiness, and the
  `None.` justification; whether each listed check genuinely covers
  its seam is reviewed by humans, not the lint.

### Quantitative-limit provenance

- **[TKT013]** In a ticket whose numeric phase in the TKT001 title is
  7 or greater, every *enforced quantitative limit* — a number the
  implementation will refuse, cap, or stop on (budgets, ceilings,
  cutoffs, timeouts, rate caps) — MUST carry an inline provenance tag
  in the same sentence as the limit: `(operator-stated: <source>)` or
  `(derived: <one-line derivation>)`. Mechanical detection is
  deliberately narrow (precision over recall) and flags exactly two
  shapes: a **currency amount** — `$` immediately followed by a
  digit, or a standalone number followed by the standalone word
  `USD` — and a **keyword-adjacent number** — a standalone number in
  the same sentence as one of the keywords `cap`, `ceiling`,
  `cutoff`, `limit`, `budget`, `timeout`, `max` (case-insensitive
  whole words). Sentences are delimited within a single line by `.`,
  `!`, or `?` followed by whitespace or end of line; a number is
  standalone only when not immediately adjacent to a letter, a digit,
  `-`, `_`, `/`, or `:`; fenced code blocks, inline backtick spans,
  and ratification lines are never scanned — so version numbers,
  ports, line numbers, dates, counts of tests, and rule/ticket ids do
  not trip the rule. A ticket containing a `derived:` tag MUST carry
  a ratification line recording the operator's approval before its
  Status may leave PROPOSED: a line of the exact form
  `**Ratified:** <operator>, <date> — <the approved limit>` (the lint
  checks that a `**Ratified:**` line with a non-empty value is
  present whenever a `derived:` tag exists and the Status word is not
  PROPOSED; whether the named operator genuinely approved is reviewed
  by humans, not the lint). Derived limits MUST land as
  operator-overridable configuration with a documented default, never
  hard constants (the `SPEND_CUTOFF_USD` env-override pattern is the
  precedent); the lint restates this sentence in the rule's remedy,
  and compliance is reviewed by humans, not the lint.
  *Applicability is deterministic and parsed from the title alone*,
  under the same cutoff as TKT012: tickets with phase 6 or lower
  predate this rule and are immutable recorded history.

### Cited seams (opt-in, resolved at the pinned base commit)

- **[SEAM001]** A ticket MAY carry a `Cited seams:` section (a line
  whose trimmed text is exactly `Cited seams:`, followed by `-` list
  items, optionally backticked) enumerating the code seams the ticket
  relies on, one `path` or `path:symbol` per item (MAMBO-3-57). When
  the section is present, `mambo ticket lint` resolves every entry at
  the base commit (`--base`, default `HEAD`) via `git show
  <base>:<path>` — never the working tree: the file MUST exist at that
  commit, and a cited `:symbol` MUST have a plain-text definition
  match in that file (a `fn`/`struct`/`enum`/`trait`/`const` keyword
  followed by the symbol name — existence and name-match only, no
  type-level analysis). Tickets without the section pass unchanged;
  legacy tickets are never retrofitted mechanically. The worked
  example is the MAMBO-3-46 §0.11 backfill.

### Test-integrity declarations

Six optional declaration blocks (MAMBO-3-50, MAMBO-3-51, MAMBO-3-55,
MAMBO-3-66, MAMBO-3-58) carry the planning-time human decisions the
deterministic verify stage and plan review (Gate D) enforce. A block
opens with a line whose trimmed text is exactly the marker shown
below and consists of the `- ` list items immediately following it; the
first non-list line ends the block. Fenced code blocks never open or
feed a block, so prose citing a marker in backticks is inert. All blocks
are optional — the rules below constrain their shape only when a marker
is present.

- **[TKT014]** An `Authorized test removals:` block, when present,
  MUST list at least one entry, and every entry MUST be a list item
  carrying one fully qualified test path (`::`-separated identifier
  segments, e.g. `- machine::tests::old_test_name`) and nothing else.
  The block is the single human escape hatch the verify stage's
  test-inventory guard honors: a candidate that removes, renames, or
  newly ignores a test not named here fails verify even when the
  suite is green. The guard consumes exactly the entries this rule
  accepts; a malformed entry is an intake finding, never a silent
  authorization.
- **[TKT015]** A `Deliverable paths:` block, when present, MUST list
  at least one entry; every entry MUST be a normalized repo-relative
  path list item (no leading `/`, no `.`/`..` segments, no
  whitespace), and every listed path MUST map to exactly one
  registered verification profile — tier-1 (`crates/` → Rust,
  `site/` → TypeScript) or artifact (by file shape: Markdown, SQL,
  Terraform, Bicep, YAML, shell, Dockerfile, TOML, JSON) — per
  ADR-0013 item 7. An unmapped path is a fail-closed intake finding:
  no profile, no admission. Declared deliverable paths are also the
  only authorization the verify stage's suppression guard accepts for
  a patch that touches the verification surface (the profile and
  test-command registries, toolchain pins, and lint tables).
- **[TKT016]** A `Mutation policy:` block, when present, MUST name at
  least one mutation scope. Each scope entry is a repo-relative `.rs`
  source path, optionally narrowed to one named function
  (`- crates/demo/src/lib.rs::controller`), and MUST lie inside the
  ticket's declared `Deliverable paths:`. The block MAY additionally
  carry at most one wall-time bound entry shaped
  `- wall-time bound: <N>s — <provenance>` (a positive integer number
  of seconds and the measurement it came from). The verify stage runs
  the registry-pinned cargo-mutants over each declared scope after all
  other verify planes pass: any surviving mutant in scope fails
  verify, and a scope run exceeding its bound fails verify with a
  `mutation-budget-exceeded` finding. No block means the mutation
  plane is skipped — adoption is ratcheted ticket by ticket.
- **[TKT017]** A `Harness spec:` block, when present, MUST list at
  least one entry; every entry MUST be a normalized repo-relative path
  list item naming one test file that the ticket ships as an
  executable `harness-spec.v1` artifact, every listed path MUST map to
  a registered verification profile, and every listed path MUST lie
  inside the ticket's declared `Deliverable paths:`. The block is the
  spec-first contract: the architect writes these failing test files
  during PLANNING, the code stage materializes them verbatim into the
  builder's workspace before the first token, and the verify stage
  pins each one by content hash. A candidate that modifies, moves, or
  deletes a listed file — or that `#[ignore]`s or `cfg`-excludes a
  test it declares — fails verify under the `harness-spec` rule even
  when the suite is green. The ticket's declaration and the shipped
  artifact must name exactly the same files; a mismatch in either
  direction fails verify. No block means the stage behaves exactly as
  it did before spec-first planning — adoption is ratcheted ticket by
  ticket.
- **[TKT018]** An `Invariants:` block, when present, MUST stamp at
  least one invariant; every entry MUST be a list item carrying one
  invariant id of the form `INV-<N>` — a positive integer written
  without leading zeros (`- INV-1`), the id and nothing else on the
  line. The stamp names an invariant the owning program's
  requirements document declares under its `Named invariants:`
  section (MAMBO-3-62) and this ticket's scope upholds. Resolution is
  exact: plan review (Gate D) refuses a decomposition that stamps an
  id the requirements document does not declare, and refuses one that
  leaves a declared invariant stamped on no ticket. A malformed entry
  is an intake finding and never counts as coverage. No block means
  the ticket behaves exactly as it did before invariant stamping —
  adoption follows the requirements document, program by program.
- **[TKT019]** An `Authorized skeleton changes:` block, when present,
  MUST list at least one entry, and every entry MUST name one shipped
  skeleton item as `<repo-relative .rs path>::<item name>` — a
  normalized path ending in `.rs`, `::`, and a single identifier
  (e.g. `- crates/demo/src/widget.rs::render`) — and nothing else.
  The block is the single human escape hatch the verify stage's
  skeleton-surface guard honors. A `skeleton.v1` planning artifact
  ships a COMPILING skeleton — module layout, type definitions,
  signatures with `todo!()` bodies, stubbed trait impls — which the
  code stage materializes verbatim into the ticket's deliverable paths
  before the builder's first token. The verify stage then re-extracts
  the skeleton's public surface (`pub` item names and their normalized
  signature lines, by a deterministic text pass) from the candidate: a
  `pub` item that is missing, renamed, visibility-narrowed, or
  re-signed fails verify under the `skeleton-surface` rule unless this
  block names it. Bodies and private items are always the builder's
  business, and new public items never fail. No block, and no shipped
  skeleton, means the stage behaves exactly as it did before
  skeleton-first planning — adoption is opt-in per ticket.

### Guard-corpus validation

- **[TKT020]** A declared list of guard source paths lives in
  configuration (v1: `crates/gh/src/admission.rs`; adding a path is a
  one-line change). When a ticket's `Required change` section names
  one of these paths as a substring, the ticket MUST also carry, in
  its `Acceptance criteria` section, a corpus-validation criterion: a
  required unit test, named in the ticket, that enumerates the
  tracked corpus (e.g. `git ls-files`) for the file class the guard
  polices and asserts zero refusals/false positives on the current
  repository. Detection is lexical and fail-closed: the guard path
  match is a plain substring scan of the `Required change` section,
  and the criterion match requires both the case-insensitive whole
  word `corpus` and at least one non-empty backtick-quoted span
  somewhere in the `Acceptance criteria` section. A guard-path ticket
  missing either is refused, citing gap ledger row #46 — the lesson
  of SALSA-3-27, where a deterministic publish guard proved it
  accretes false-positive classes unless validated against the live
  corpus it polices, and AI review alone did not catch it. A ticket
  that only discusses a guard path outside its `Required change`
  section is unaffected.

## 3. Guidance (not mechanically checked)

- Number the `##` sections sequentially from 1.
- `**Priority:**` SHOULD be one of P0/P1/P2 and `**Effort:**` one of
  S/M/L.
- A `Verified facts` section SHOULD precede `Required change` whenever
  the ticket asserts the current state of the code; every claim in it
  is verified at source (run the cited tool, read the
  cited file) before the ticket lands.
- Acceptance criteria SHOULD all be checkbox items, numbered
  (`1. [ ] …`) when other documents cross-reference them ("AC2").
  Checked boxes record criteria verified at merge time.
- `Out of scope` lists work that is forbidden even if trivially easy;
  `Permitted new dependencies` is exhaustive — anything unlisted is
  forbidden.
- The exit report for a ticket with a non-`None.` Live seams section
  cites each listed live check's result before claiming the ticket
  landed. The defect family behind this expectation is enterprise gap
  #98: MAMBO-10-01 landed with 200+ offline tests green and then died
  eight times in its first eight live sessions, every failure at a
  seam the offline suite stubbed by design — stub fidelity is bounded
  by the same model knowledge that wrote the code, so the stub and the
  bug share an author.

### Product-ticket pre-flight (learned from the MAMBO-10-02 and 10-01 cycles)

Every item below that is skipped tends to cost one full escalation
cycle. The case record and the rules' derivations live in
`docs/reports/program-10/ticket-authoring-learnings.md`. When a prior
implementation of the product exists, mine it for the authoritative
values (enforced cutoffs, caps, event names) instead of re-deriving
them.

- **External facts**: pin every API event name, payload shape, and
  billing/usage semantic the implementation touches, dated and
  verified against the reference. The planner must never need an
  external fact the ticket does not state.
- **Wire contracts**: every transport path an AC depends on (e.g.
  microphone audio over the call) is pinned as a dated, live-verified
  fact with its observable correlation events, and stated as
  unconditional — otherwise the plan grows a conditional "verify,
  then stop and report" branch that treats an AC failure as
  completion.
- **AC reachability**: walk each acceptance criterion against the
  pinned facts; any AC needing an exception to a pinned rule gets an
  explicit scoped authorization.
- **Failure polarity**: for every cap, budget, or validation, state
  what happens on unknown input or a failed computation. Mechanisms
  protecting money or safety fail closed, in writing.
- **Recovery completeness**: every retry/pause/reconnect control gets
  its full state machine — what re-arms it, what clears its guards.
- **Limit interactions**: whenever two pinned limits can interact
  (a credential TTL inside a session duration cap), rule the behavior
  at the boundary: which limit wins, what state the user lands in,
  what re-arms the flow.
- **Concurrency authority**: every "exactly once"/"idempotent"/
  "replay-safe" claim names its authorized serialization mechanism
  and scope.
- **Acceptance authority**: every AC names its verifier (offline test
  suite, deterministic check, or operator acceptance after delivery);
  inherently live criteria split mechanics (offline) from live
  validation (operator), and live-call artifacts are never committed.
  State the deliverable boundary in one sentence: what the committed
  deliverable is (application, offline tests, live-validation
  checklist) and that live execution is post-commit operator
  acceptance, never merge-gating.
- **Design language**: product tickets carry a binding style section
  or design-system reference.
- **Models and budget**: exact models, override variables, pricing
  snapshot with date, and the cost math the ACs depend on. A cost
  maximum additionally pins the enforced numeric cutoff, the headroom
  and the caps that bound in-flight overrun within it, which priced
  dimensions count (including retries), and the behavior at cutoff.
- **Brownfield baseline**: when the product directory already exists,
  say so, name the authoritative baseline (pinned commit, and the
  product tree digest when precision matters), and assign where
  current-state claims are verified — planning stages do not see the
  product tree, so claims about existing source either ride the
  ticket as dated verified facts or are delegated to the implementing
  member as a mandatory verify-at-checkout first step, with
  divergence a blocking defect.
- **Right-sizing**: a ticket whose implementation plausibly exceeds
  one stage contract's budget envelope (e.g. a whole-product build in
  one member) is split into a program of member tickets before
  submission; mid-take budget deaths cost the full build price.
- **Clarification answers are ticket text**: answers to escalated
  clarifications are held to every rule above — each fact mined from
  the ticket, the landed implementation, or dated references, never
  derived fresh. An invented constraint in an answer contradicts the
  ticket and dies at the happy-gate.

## 4. Checking a ticket

```bash
mambo ticket lint docs/tickets/phase-3/MAMBO-3-NN-<name>.md [more...]
```

The command is deterministic and fully offline (no database, no
network, no model). It exits `0` with no output when every file
conforms; otherwise it exits nonzero and emits one actionable
diagnostic per violation to stderr, as
`path:line:column: rule-id: message (fix: remedy)`. Unreadable and
non-UTF-8 files are reported the same way and do not stop later files
from being checked. The same checks are callable in-process from
workspace crates via `contracts::ticket_lint::lint_ticket` (the seam
intake enforcement, SALSA-3-11, consumes).
