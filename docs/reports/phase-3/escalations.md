# Phase 3 — Escalations and gap ledger

Append-only. Each entry: what happened, evidence, disposition.

---

## E3-01 — Intake request state is in-memory only (2026-11-29, FIXED)

Discovered during SALSA-3-03 phase-0 discovery
(`docs/reports/phase-3/SALSA-3-03-discovery.md`): intake state,
including `IntakeRecord.invocation_id`, lives in a
`Mutex<HashMap>` (`crates/intake/src/lib.rs:62-80`) and does not
survive an intake restart. Ticket SALSA-3-03's original "verified
fact" claiming persistence at admission was an architect recon error,
corrected in the ticket on 2026-11-29.

Impact: operator tooling must not rely on intake for request/invocation
correlation (SALSA-3-03 now queries Restate `sys_invocation` directly);
`salsa status`-style listings after a restart would be empty.

Disposition: FIXED — SALSA-3-12 (merged 2026-11-29) removed the
`Mutex<HashMap>` entirely: admissions are recorded in append-only
`intake_records`/`intake_dispatches` tables (migration
`intake/0001_intake_records.sql`, applied via `salsa migrate`)
strictly before Restate dispatch, with idempotent duplicate semantics
and crash-window re-dispatch recovery from the stored pins.

---

## E3-02 — SALSA-3-04 planning run escalated at critique gate (2026-11-29, CLOSED)

Planning run `01a22903-6e6f-7677-996d-af1d65445574` for SALSA-3-04
escalated after 4 critique iterations (~$0.85): the architect stage
repeatedly asserted plans with mandatory source verification deferred
to a "future addendum" instead of restructuring into a discovery-first
decomposition (as the SALSA-3-03 run did successfully).

Diagnosis: planning-skill defect — the architect skill lacks an
explicit instruction to emit a discovery-first plan when verification
obligations cannot be met from the context snapshot.

Architect recommendation: park SALSA-3-04; author a W1 planning-skill
ticket encoding the discovery-first pattern; re-run SALSA-3-04 as the
regression test of the improved skill.

Disposition: RULED 2026-11-29 by operator/mario-guerra — W1
planning-skill ticket ratified (teach the architect stage to emit
discovery-first decompositions when it cannot verify sources from the
context snapshot; see SCOPE.md Amendment A3). SALSA-3-04 is PARKED
and will be re-run as the first regression test of the improved
skill.

Regression outcome: CLOSED 2026-11-29. After SALSA-3-09 merged and
the planning endpoint restarted, regression re-plan
`01a22944-e8e5-71b1-9e66-f9617a0c1779` (against main `8baecb6`)
converged on the first pass (architect → critique go → happy-gate go,
no revise cycles). The emitted plan is a discovery-gated
decomposition: sub-ticket 01 is read-only discovery producing a
verified-facts report with `path:line` citations; implementation
sub-tickets 02–04 are explicitly DEFERRED UNTIL discovery acceptance.
SALSA-3-04 is unparked for dispatch of its discovery sub-ticket.

---

## E3-03 — SALSA-3-08 planning run escalated with the identical defect (2026-11-29, CLOSED)

Planning run `01a22919-3873-762c-b33f-23764599145d` for SALSA-3-08
escalated at the critique gate after 4 iterations — the identical
failure mode to E3-02: the architect stage deferred the mandatory
source-grounded verification to a "future addendum" instead of
restructuring into a discovery-first decomposition. The critique
record itself states "discovery may proceed, but ticket
implementation may not."

Two independent occurrences (3-04, 3-08) against one successful
counter-example (the SALSA-3-03 run, which emitted a discovery-first
plan) confirm a systematic planning-skill defect rather than a
ticket-specific failure.

Impact: SALSA-3-08 is the golden-path publication target and
serializes ahead of SALSA-3-06 (publish dry-run), so this ruling
pauses the tail of the W0 publish chain until the W1 skill fix lands
and the regression re-runs converge.

Disposition: RULED 2026-11-29 by operator/mario-guerra — same ruling
as E3-02: SALSA-3-08 PARKED; W1 planning-skill ticket ratified;
re-run as a regression test of the improved skill.

Regression outcome: CLOSED 2026-11-29. Regression re-plan
`01a22944-e930-77bb-a6ea-03c15e4465fb` (against main `8baecb6`)
converged after one critique hold → revise → go cycle plus one
happy-gate hold → revise → go cycle — exercising exactly the revise.md
escape hatch SALSA-3-09 added (restructuring into discovery-first is
the minimal compliant edit). The emitted plan authorizes a single
read-only discovery ticket with mandatory `file:line` citations and
defers all implementation until plan-gate acceptance of the discovery
report. SALSA-3-08 is unparked; the publish-chain tail (3-08 → 3-06)
is unblocked pending discovery execution.

---

## E3-04 — Flaky test: doctored-head SHA collision (2026-11-29, FIXED)

During the architect's independent DoD re-run of SALSA-3-03,
`gitops::tests::materialize_rejects_doctored_head_before_checkout_lands`
(`crates/stage-runner/src/gitops.rs`) failed once: the test "doctors"
the exported head commit by replacing its final hex character with
`'0'`, so whenever the randomly generated commit SHA already ends in
`'0'` (p = 1/16 per run) the doctoring is a no-op and
`materialize_patch` legitimately succeeds, panicking the
`unwrap_err()`. Pre-existing latent defect (introduced with the test,
Phase 2); unrelated to SALSA-3-03, which does not touch gitops.

Disposition: FIXED 2026-11-29 by the architect (deterministic
character substitution that always differs from the original); see the
"fix flaky doctored-head test" commit on main.

---

## E3-05 — CI clippy red on main: Rust toolchain was floating, not pinned (2026-11-29, FIXED)

The first operator push of the merged W0 work went red in CI: two
clippy lints in `crates/salsa-cli/src/kill.rs` (`unused_imports` on a
test-module `Read as _`, and `useless_borrows_in_formatting`, a lint
new in the latest stable clippy). Every local DoD run — builder's and
architect's — was green on the same tree.

Root cause: `crates/rust-toolchain.toml` declared `channel = "stable"`,
a floating channel, so CI resolved a newer toolchain than any local
run; and the architect's host runs a Homebrew-installed Rust without
rustup, so the toolchain file is not honored locally at all. The
"pinned tool identity" principle ratified in SALSA-3-02 (sha256-pinned
gitleaks/cargo-deny) was never applied to the Rust toolchain itself.
SALSA-3-01's CI did its job: it caught the skew and blocked nothing
silently.

Disposition: FIXED 2026-11-29 by the architect (fix-forward on main,
same lane as E3-04): both lints fixed; `rust-toolchain.toml` pinned to
an exact version (`channel = "1.100.0"`). Residual risk: hosts without
rustup still ignore the pin; local DoD on such hosts remains advisory,
with CI as the authority. Operator option recorded: install rustup
locally for exact parity. The red run itself serves as organic AC2
red-run evidence for SALSA-3-01 (CI fails on warnings).

Operator ruling (2026-11-29, post-fix): the fix-forward-by-architect
lane used here and in E3-04 is CLOSED. The factory must be
self-healing; the architect is scaffolding, not a runtime component,
and no future decision or plan may assume its involvement. From now
on, defects in the factory's own codebase are remediated by the
factory itself (ticket -> plan -> build -> publish), with the operator
as the only human touchpoint. The autonomous CI-red -> remediation
intake loop is recorded as enterprise gap ledger #32; until it is
built, remediation tickets are operator-submitted and factory-built.

Ruling extension (2026-11-29, ratified): the principle generalizes
beyond defect repair. The end-state system is self-sufficient and
escalates to the operator only when something truly requires a human
ruling; every remaining architect function (review, merge, dispatch,
status bookkeeping, rebases) is scaffolding to be inventoried and
retired into either a factory verb or an escalation-only operator
action. The explicit scaffolding inventory is owed at W4 scoping.

---

## E3-06 — Builder live tests left schema residue on the dev stack (2026-11-29, OPEN)

The SALSA-3-04 builder's pool-backed ledger tests ran against the live
dev-stack database and created `model_gateway_daily_spend` directly
(DDL outside `salsa migrate`), truncating rows but leaving the table.
The post-merge `salsa migrate` then failed with "relation already
exists" — the migration ledger (`factory_schema_migrations`) had no
record, so the schema was half-applied. Resolved by dropping the
residue table and re-applying through `salsa migrate` (ledger row now
present).

Defect class: live DB-backed tests mutate the operator's real stack
schema. Remediation candidate (factory-built, per the self-healing
ruling): DB-backed test suites must provision an isolated scratch
database/schema and tear it down; the dev stack's `factory` database
is production state, not a fixture. Ticket candidate for W1.

---

## E3-07 — Migration-role ownership skew on gh/0001 tables (2026-11-29, FIXED)

Applying `gh/0002` via `salsa migrate` as `factory_migrate` failed with
"must be owner of table publication_records". Root cause: the gh/0001
and orchestration/0001 table sets were applied with superuser
credentials at the time, leaving six tables owned by `postgres` instead
of `factory_migrate`; `ALTER TABLE` migrations run as the migrate role
therefore fail on exactly those tables. Fixed by reassigning ownership
of the six tables (`publication_records`, `credential_dispositions`,
`credential_mints`, `credential_revocation_outcomes`,
`execution_claims`, `execution_operations`) to `factory_migrate`;
`gh/0002` then applied and recorded cleanly.

Remediation candidate (factory-built): `salsa migrate` should assert
that every table it manages is owned by the migrate role and refuse
with an actionable message otherwise, so ownership skew is caught at
apply time rather than mid-ALTER. Ticket candidate alongside E3-06's
test-isolation convention (W1).

---

## Operator ruling — policy-gated autonomous merge (2026-11-29)

Amends the self-sufficiency ruling's merge stance and supersedes the
"SALSA never merges" framing (ADR-0010 and the local-target CLI
output): requiring a human review of every change would make SALSA
another harness, not an autonomous factory. Instead, **the operator
defines the criteria the system must meet for SALSA to merge a change
itself** — what evidence must exist and what bar must be met — and the
bar scales with the change's blast radius and reversibility. A small,
easily reversible change clears a low bar; a change touching
production surfaces (APIs, schemas, credentials, contracts) clears a
high one or escalates to the operator. The operator remains the
author of the policy and the audience of its audit trail, not the
reviewer of every diff.

Consequences:
- Gap ledger #33 opened: risk-tiered merge policy engine (classifier +
  per-tier evidence requirements + policy-gated merge verb), the
  centerpiece of the W4 scaffolding retirement.
- ADR-0010's "merge through the operator's normal Git workflow"
  stance requires an operator-ratified amendment (locked path — T3).
  Amendment draft owed with the W4 scoping package.
- The `salsa publish` local-target output line "SALSA never merges"
  becomes stale once the merge verb exists; updating it belongs to the
  merge-policy ticket, not to a hand edit now.
