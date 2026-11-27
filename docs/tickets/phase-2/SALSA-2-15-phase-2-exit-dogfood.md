# SALSA-2-15: Phase 2 exit dogfood — the factory builds one of its own tickets

**Sprint:** 2 · **Priority:** P0 · **Effort:** M · **Status:** COMPLETE —
exit dogfood converged (request `01a21e49-819c-7b26-baaa-d6a2cadb9a1a`);
draft PR #1 published by salsa-bot; all verifications clean. See
`docs/reports/phase-2/SALSA-2-15-exit-report.md`.
**Dispatch mode:** operator-driven live run + architect-authored exit
report (not a factory planning run; this ticket *is* the factory's own
pipeline exercised end-to-end).

## 1. Overview

The Phase 2 exit criterion (SCOPE.md, restated in this backlog's README):
the factory must build one of its own tickets end-to-end — a live
planning run, a ratified plan, a sandboxed coding agent producing a
patch, adversarial review with at least one fix cycle, tests green, and
a draft PR opened by the factory's GitHub App identity with the evidence
envelope rendered as a PR comment — the full chain verifiable by
`salsa verify-chain` and the request traceable by
`salsa evidence <id> --verify`.

This ticket is predominantly an **operational run plus an evidence
report**, not a feature build. All machinery it exercises is merged:
intake/dispatch (2-12), planning + CAS + approvals + three-way binding
(2-01…2-08), sandbox + stage-runner + execution workflow (2-09…2-11),
identity (2-06), escalation disposition (2-14), publication (2-13).

## 2. Target ticket for the dogfood run

The factory builds **SALSA-2-15-T1** (authored alongside this ticket as
a standard execution-grammar member ticket): add a `salsa version` verb
that prints the crate version and build git SHA, with `--json` emitting
`{"version":…,"git_sha":…}`, plus unit tests. Rationale for this target:

- Genuinely useful (operators need to know which binary produced
  evidence) yet small enough that one execution run is plausible.
- Pure additive CLI surface: no frozen contract, no schema, no locked
  file is in its blast radius.
- Testable without a database, so the in-sandbox test stage is cheap.

The target ticket declares its own paths (`crates/salsa-cli/**`,
`crates/Cargo.lock`) and budget; it permits **no** new dependencies.

## 3. Procedure (the run itself)

1. `salsa plan <target-ticket-file>` — live planning run through the
   critique gate to GO.
2. Operator approves the plan on-chain (`salsa approve plan <id>
   --approver operator/mario-guerra --digest <plan-digest>`); any
   escalation is dispositioned per 2-14 before approval.
3. Execution dispatch: sandboxed code → adversarial review → fix →
   test workflow (2-11) to a claimed result tree. The run must include
   **at least one genuine review-driven fix cycle**; if the first
   review passes clean, the review stage's defect record must show why
   (a clean pass does not fail the exit, but the report must state it
   honestly rather than manufacturing a defect).
4. `salsa publish <request-id>` — draft PR on branch
   `salsa/<request-id>` authored by the App bot, evidence envelope as
   exactly one PR comment, `publication_records` row present, token
   revoked (clean `credential_audit` outcome).
5. Verification: `salsa verify-chain` green over the full chain;
   `salsa evidence <request-id> --verify` passes; `salsa check
   consistency <request-id>` clean including the `credentials` section.

The dogfood PR **stays a draft and is not merged** — the deliverable is
the evidence that the factory produced it, not the patch itself.
Whether to land the `salsa version` patch afterwards is a separate
operator decision outside this ticket.

## 4. Operator preconditions (BLOCKING — not architect work)

1. GitHub App registered and installed on `mario-guerra/salsa` with
   `contents: RW`, `pull_requests: RW`.
2. Private key stored outside every worktree, not world-readable;
   `SALSA_GITHUB_APP_PRIVATE_KEY_PATH` set.
3. `config/github-app.v1.toml` placeholders replaced with the real
   `app_client_id`, `installation_id`, `bot_name`, `bot_email`.
4. Live credential smoke run once:
   `SALSA_GITHUB_LIVE=1 cargo test -p gh --test live_smoke -- --ignored`
   (ADR-0004 conformance check 1, deferred from 2-13).

## 5. Acceptance criteria

- **AC1** Live planning run on SALSA-2-15-T1 reaches critique-gate GO
  and the plan is approved on-chain by the operator.
- **AC2** Execution completes code → review → fix → test with tests
  green in-sandbox and a claimed `request:result-tree:v1` digest; the
  review/fix cycle is evidenced in the chain (or its clean pass is
  honestly reported per §3.3).
- **AC3** `salsa publish` opens a draft PR authored by the App bot on
  `salsa/<request-id>` with the evidence envelope as exactly one PR
  comment; a `publication_records` row binds PR number/URL/comment
  id/branch/head SHA/digest; the mint row shows a clean revocation.
- **AC4** `salsa verify-chain`, `salsa evidence <request-id> --verify`,
  and `salsa check consistency <request-id>` (with `credentials`
  section) all pass, run from a fresh shell with only documented env.
- **AC5** Exit report `docs/reports/phase-2/SALSA-2-15-exit-report.md`:
  run narrative, request id, seq range, all digests, PR URL, verbatim
  verification output, spend, and the Phase 2 exit checklist from
  SCOPE.md marked item-by-item.

## 6. Permitted new dependencies

None.

## 7. Out of scope

- Merging the dogfood PR; any change to publication, planning, or
  execution machinery beyond minimal glue defects discovered live (each
  fix recorded in the exit report with the defect it corrects; anything
  larger escalates to its own ticket).
- Frozen contracts, locked files, schema or stage-name changes.

## 8. Validation

The run artifacts themselves (AC1–AC4) plus the standard DoD on any
code changed by glue fixes: `cargo fmt --check`, `cargo clippy
--workspace --all-targets -- -D warnings`, `cargo test --workspace`
from `crates/`, and the contracts npm suite unchanged.
