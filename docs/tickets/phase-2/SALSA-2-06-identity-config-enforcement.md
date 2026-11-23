# SALSA-2-06: Identity config + enforcement + checker grants

**Sprint:** 2 · **Priority:** P1 · **Effort:** S–M · **Status:** MERGED — plan approved on-chain (req 01a20597, seq 50, digest sha256:cc1983ea…); built, reviewed, and merged to main (commit 4b0203d, merge e7c1078)
**Dispatch mode:** factory planning run (not direct).

## 1. Overview

Defect 6 (ratified resolution): the factory has no identity model —
nothing says who may approve, revoke, or dispatch, and nothing stops an
agent principal from approving its own output. The ratified resolution
is a minimal, versioned, **static** identity model sized to n=1: one
reviewable config file declaring principals, roles, and role→action
grants; enforcement at the few verbs that must refuse; the consistency
checker verifying that recorded actors were entitled to act. Real authn
(OIDC, per-principal credentials) is a deliberate n=1 cut recorded in
the enterprise gap ledger — at n=1 we verify *role*, not cryptographic
identity.

## 2. Technical

### Verified facts (sources read 2026-11-20)

- The frozen v1 envelope schema (`contracts/schemas/
  evidence-envelope.v1.schema.json`) already binds to this ticket by
  name: `$defs.principal` says "Membership against
  `config/identity.v1.toml` is enforced by SALSA-2-06, not this
  schema."
- **Frozen principal syntax:** `^[a-z0-9][a-z0-9-]*(/[a-z0-9][a-z0-9-]*)?$`
  — the canonical form is `kind/name` with a slash (e.g.
  `operator/mario-guerra`, `agent/architect`), byte-equality
  comparison, no aliasing. (The defect-resolution doc's older
  `operator:mario-guerra` colon spelling is superseded by the frozen
  schema; the config and all code use slash form. Do not touch the
  schema.)
- v1 `actor` = `{performer, accountable}`; **all identity rules bind on
  `accountable`, never on `performer`** (frozen schema text). v1
  `approvals[].approver` and `pull_request.author` are principals.
- SALSA-2-05 (normative, merge-pending) delivers the approval verbs:
  `reserve` (grant), `revoke`, `consume` in `crates/approvals` +
  `salsa approve plan` / revocation CLI. These are the enforcement
  points this ticket wires.
- `salsa check consistency <request-id>` is the cross-store checker
  (extended by 2-05 N6 and 2-08 N3).
- Config convention: versioned TOML under `config/` (`routing.v2.toml`,
  `plane-a.toml` pending 2-09); workspace-locked `toml` crate parses
  them.

### Normative requirements

**N1 — `config/identity.v1.toml`.** Explicit `version = 1`. Declares:
- **principals**: at minimum `operator/mario-guerra`,
  `service/orchestration`, `agent/architect`, `agent/critique`,
  `agent/builder`, each with a `kind` consistent with its prefix and a
  short description. Every principal string must match the frozen v1
  pattern (validated at load).
- **roles** and **role→action grants** over a closed action vocabulary:
  at minimum `approve`, `revoke`, `resolve-escalation`, `dispatch`,
  `append-evidence`, `open-pr`. Operator role holds
  approve/revoke/resolve-escalation; service role holds
  dispatch/append-evidence; agent roles hold append-evidence only.
  Unknown action or role names fail closed at load.
- No secrets, no credentials, no model identifiers.

**N2 — Identity crate/module with fail-closed loading.** A small
library surface (plan's choice: new `crates/identity` or a module in an
existing owned crate) exposing `is_granted(principal, action) -> bool`
backed by the validated config. Unknown principal → not granted.
Duplicate principal declarations, malformed principal strings, or
unknown kinds are load errors. No default-allow path exists.

**N3 — Enforcement at the mutating verbs.** The 2-05 approval surfaces
refuse ungranted principals *before* any state transition or evidence
append:
- `reserve`/approve and `revoke` and escalation-resolution accept only
  principals granted `approve`/`revoke`/`resolve-escalation`;
- **producers never approve their own output** (sibling of the frozen
  "evaluators never grade their own work" invariant): an approver
  principal that appears as the `accountable` actor of the gated
  plan-producing stage in the request's evidence is refused, grants
  notwithstanding;
- refusals are structured errors naming principal, action, and rule;
  nothing is written on refusal.
Enforcement lives at the library/CLI boundary so every caller path
(CLI now, 2-12 dispatch later) passes through it.

**N4 — Checker verifies recorded actors.** `salsa check consistency`
gains an identity section: for the request's envelopes, every
`approvals[].approver`, every approval-row `approver`/
`state_changed_by`, and every v1 `accountable` actor must be a declared
principal, and recorded approvals/revocations must have been within
grants; the producer-approver conflict is re-checked from evidence.
Violations are reported failures (stable `--json` extension). v0
envelopes predate the identity model: the checker reports their actors
informationally, never as failures.

**N4a — Grant-action reconstruction (binding answers from the
2026-11-22 planning escalation, evidence seq 47).** The checker must not
assume every recorded approval exercised the `approve` action. It
reconstructs the exercised action from evidence chronology: an approval
granted while the request's latest terminal outcome was an escalation
(i.e. via `salsa approve plan --resolve-escalation`, SALSA-2-14)
exercised `resolve-escalation`; an ordinary plan approval exercised
`approve`; a revocation exercised `revoke`. Grant verification is
against the reconstructed action. Additionally:
- An envelope that cannot be decoded remains a **generic pre-report
  error** (the checker's existing fail-closed behavior); it is never
  reported as an identity finding.
- The builder's exit report under `docs/reports/phase-2/` is a
  mandatory deliverable of this ticket, not optional collateral; plans
  must carry it as an explicit work item.

**N5 — Gap-ledger entry.** One row in
`docs/enterprise-gap-ledger.md`: n=1 verifies role membership from a
static file with no authentication; enterprise path is real authn
(OIDC/workload identity, short-lived credentials, per-principal keys)
with the same grant semantics. No ADR/policy/schema changes.

**N6 — Scope discipline.** No cryptography, no sessions, no tokens, no
GitHub App identity (2-13 owns that), no changes to frozen schemas or
`contracts/tests/*`. If an enforcement point cannot be wired without
touching a locked file, escalate.

### Out of scope

Authn of any kind; per-principal OS users; identity for Plane A
containers (2-09/2-10 own sandbox identity via labels); PR identity
(2-13); retroactive rewriting of v0 evidence.

## 3. Acceptance criteria

1. `config/identity.v1.toml` exists, validates fail-closed (N1/N2
   reject cases unit-tested), all principals match the frozen v1
   pattern.
2. Approve/revoke/resolve-escalation refuse ungranted principals and
   the producer-self-approval case, before any write (tested, including
   the refusal-writes-nothing property).
3. `salsa check consistency` identity section catches: undeclared
   principal, out-of-grant approval, producer-approved-own-output
   (manufactured fixtures, tested); v0 actors informational only;
   grant actions reconstructed per N4a (resolve-escalation grants
   verified against the `resolve-escalation` action, tested);
   undecodable evidence stays a generic pre-report error (tested).
4. Gap-ledger row added; exit report committed under
   `docs/reports/phase-2/` (N4a); no locked file touched; no
   model-name literal outside `config/`.
5. DoD green from `crates/` (`fmt`, `clippy -D warnings`,
   `test --workspace`); `contracts/tests` `npm test` unchanged and
   green; zero new external dependencies.

## 4. Dependencies

SALSA-2-05 merged (approval verbs are the enforcement surface).
Composes with 2-08 (both extend the checker; later ticket rebases).

## 5. Permitted new dependencies

None.

## 6. Validation

Planning run: `plan-ticket.sh run docs/tickets/phase-2/SALSA-2-06-identity-config-enforcement.md`
(default budget). Builder DoD per acceptance criterion 5; exit report to
`docs/reports/phase-2/` with a live walkthrough: ungranted approve
refused → granted approve succeeds → checker green, then a manufactured
out-of-grant fixture caught.
