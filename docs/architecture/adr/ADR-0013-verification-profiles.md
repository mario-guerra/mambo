# ADR-0013: Verification profiles — deterministic verifiability as the support boundary

**Status:** Draft (file created 2026-12-08 under explicit operator T3
authorization, given in the harness-first design session of the same
date; acceptance follows the critique discipline in
`docs/architecture/adr/README.md`) · **Owner:** Mario Guerra
**Corpus traceability:** operator rulings 2026-12-08 (harness-first
session: "a language must be deterministically testable to be
supported"; "we won't refuse to generate artifacts — they just aren't
tier-1"); the recurring review-finding catalog across MAMBO-3-46
rounds and the MAMBO-10-0x era (test theatre, mutation-vulnerable
tests, invalid fixtures, incomplete transcripts — ~70 % of all
blocking findings are mechanically checkable); the SOLO protocol
'test' workflow (all suites green AND clean before proceeding; agents
may fix, never delete or weaken); the deterministic test-command
registry precedent (`config/test-commands.v2.toml`, SALSA-3-43);
SALSA-3-36 escalation seq 445 (ticket-sizing lesson, not reversed
here).

## Context

The factory's review stages consistently spend their attention — and
their bounded hold loops — on defects a machine could have refused
before review ever opened: formatting and lint debt, test theatre,
tests that survive deletion of the production code they claim to
cover, invalid fixtures, abbreviated report transcripts. Review is
the factory's most expensive judgment instrument, and today it is
used as a linter of first resort. The industry evidence (the
harness-first engineering position: verification harnesses, not code
review, are the scaling instrument for agent-written code) matches
the factory's own evidence chain.

A deterministic verify stage (MAMBO-3-49 … 3-51) fixes the loop
shape. But a verify stage is only as strong as the ecosystem's
tooling underneath it, which forces a question the factory has never
answered explicitly: **which languages does MAMBO support, and what
is the criterion?** Two facts sharpen it:

- **Greenfield.** The factory must be able to start repositories, not
  only extend them. For greenfield work there is no pre-existing
  harness to check for at intake — MAMBO itself must lay the harness
  down. "The repo must carry a harness" is therefore the wrong
  admission rule; "MAMBO must know how to scaffold and run the
  harness" is the right one.
- **Model competence.** Deliverable code quality depends on training
  corpus density. A language can have perfect tooling and still
  produce weak generated code if it is thin in the models' training
  data.

## Decision

1. **The unit of support is the verification profile, not the
   language, and admission is fail-closed.** MAMBO writes *program
   logic* only in ecosystems with a registered verification profile.
   A deliverable path that maps to no profile fails ticket intake,
   exactly as a stage with no model route fails routing: no profile,
   no admission. The registry is a routing table for verification —
   **it is not a generation whitelist** (see item 5).
2. **A profile has two halves.** (a) A **scaffold template**: the
   opinionated harness MAMBO lays down at commit zero of a greenfield
   repository — the first commit *is* the harness. (b) A **verify
   command set**: the frozen, ordered, machine-parseable commands the
   verify stage runs forever after, with their clean-pass criteria.
   Both halves are operator-authored configuration, versioned in the
   repo; no model selects, edits, or orders verify commands (the
   `test-commands.v2` discipline, generalized).
3. **Five capability criteria qualify an ecosystem** for a full
   (tier-1) profile. All five are required:
   1. *Hermetic, repeatable test execution* — one command, nonzero
      exit on failure, machine-readable results, no tolerated
      network/time/ordering flakiness.
   2. *Warnings-as-errors static analysis* — the "clean" half of
      green-and-clean.
   3. *Canonical format check* — mechanical, zero-judgment.
   4. *Reproducible dependency resolution* — lockfiles and pinned
      toolchains; without this "deterministic" is a lie, because the
      same commit can verify differently on different days.
   5. *Dense LLM training corpus* — the ecosystem must be old and
      public enough that current coding models produce excellent
      output in it.
4. **Tier-1 registered languages: Rust, TypeScript/Node, Python,
   Go.** The concrete toolchains:
   | Ecosystem | Format | Lint (warnings = errors) | Test | Reproducibility |
   |---|---|---|---|---|
   | Rust | `cargo fmt --check` | `cargo clippy --all-targets -- -D warnings` | `cargo test` | `Cargo.lock`, `rust-toolchain` |
   | TypeScript/Node | `prettier --check` | `eslint --max-warnings 0`, `tsc --noEmit` | `vitest run` | pinned runtime + `pnpm-lock.yaml`/`package-lock.json` |
   | Python | `ruff format --check` | `ruff check`, `mypy --strict` (or pyright strict) | `pytest` | `uv` lockfile, pinned interpreter |
   | Go | `gofmt -l` (empty output) | `go vet` + `staticcheck` | `go test ./...` | `go.mod`/`go.sum` (checksummed) |
   Python's determinism is opt-in in the wild; the profile *mandates*
   the lockfile and strict typing rather than suggesting them —
   greenfield scaffolding makes every MAMBO Python repo born strict.
   Four is deliberate: systems, web, data/ML, and infrastructure
   services are covered; all four are a decade or more old with dense
   corpora; and a four-row registry is small enough that every row is
   genuinely load-bearing.
5. **Artifact profiles: generated freely, verified to their strongest
   available deterministic check.** Markdown/docs, SQL, Terraform,
   Bicep, YAML/CI, shell, Dockerfiles, and similar are emitted
   whenever a ticket needs them. Each carries a reduced profile — its
   best deterministic checker (markdownlint + link check, sqlfluff,
   `terraform validate` + tflint, `bicep build`, actionlint,
   shellcheck, hadolint) — and those checks are just as fail-closed
   as tier-1 checks. The difference is honesty, not permission: a
   lint pass is not a test suite, so artifact paths are never held
   out as tier-1 "reviewed deliverable code", and the review rubric
   weighs them accordingly. The artifact profile is a floor, not a
   ceiling: artifacts embedded in a tier-1 repository inherit the
   surrounding harness wherever its tests exercise them (a SQL
   migration exercised by `cargo test` integration tests is verified
   far beyond sqlfluff).
6. **Refusal is narrow.** Intake refuses a ticket only when its
   *primary deliverable is program logic* in an ecosystem with no
   registered tier-1 profile (today: a C++ service, a Swift app).
   Support files in artifact ecosystems never fail intake — real
   tickets nearly always include them.
7. **Profiles compose per path within one ticket.** Ticket lint maps
   each declared deliverable path to exactly one profile (tier-1 or
   artifact); the verify stage dispatches per-profile command sets
   over the union. A mixed repository satisfies admission
   per-workspace (this repository: `crates/` under the Rust profile,
   the website under the TypeScript profile).
8. **Tier-2 ecosystems qualify but are not registered: JVM
   (Java/Kotlin) and C#/.NET.** Both pass the five criteria (with
   build-system pinning discipline for Gradle). They are registered
   by a superseding or amending ADR when real demand exists — the
   enterprise story needs the *registry shape* to be legible, not
   every enterprise language pre-registered. **New profiles are added
   by ADR, never by builder improvisation.** Explicitly not
   qualifying today: C/C++ (dependency and compiler reproducibility
   fails without heavy containerization), Swift (toolchain locked to
   Xcode/macOS), pre-1.0 or thin-corpus languages (Zig, Elixir,
   Haskell — criterion 4 or 5).

## Consequences

- The factory gains a one-sentence support policy: **MAMBO generates
  whatever the work requires; it writes program logic only in
  ecosystems where it can prove the code works.** That is the
  harness-first thesis stated as admission policy, and it is
  collateral-grade.
- The verify stage (MAMBO-3-49) becomes language-agnostic by
  construction: it dispatches on profiles, so adding Go support later
  touches configuration and one ADR, not the orchestration code.
- Greenfield work becomes first-class: a greenfield ticket declares
  its profile, and the scaffold template — not an empty directory —
  is the starting state the first code stage builds on.
- A real cost: genuinely useful work in unregistered ecosystems is
  refused until an ADR registers a profile. That is accepted
  deliberately; the alternative is generating code the factory
  cannot deterministically stand behind, which contradicts the
  evidence-based promotion model everything else is built on.
- The registry becomes part of the verification surface and must be
  tamper-guarded like the rest of it (suppression guard,
  MAMBO-3-50).

## Alternatives considered

- **A language whitelist.** Rejected: the real-world unit is the
  repository and its toolchain, not the language name. A whitelist
  admits an untestable Python repo and refuses a perfectly harnessed
  one; a profile check gets both right, and the scaffold half covers
  greenfield where no repo exists yet.
- **No opinion (best-effort generation in any language).** Rejected:
  a language without a deterministic harness breaks every downstream
  gate — verify, mutation, DoD, evidence-gated merge. The factory's
  trust model is evidence-based promotion; unverifiable code has no
  evidence to promote on.
- **Containerize everything to admit C/C++ now.** Rejected for now:
  hermetic C++ builds are achievable but the engineering cost is far
  past any current demand; the ADR mechanism leaves the door open.
- **Treat artifact ecosystems as refused.** Rejected: it would
  cripple generation — essentially every real ticket carries CI
  YAML, docs, SQL, or infrastructure files. Reduced deterministic
  checks plus honest review weighting is the correct posture.
