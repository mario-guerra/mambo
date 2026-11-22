# SALSA-2-14: Escalation disposition as a first-class artifact

**Sprint:** 2 · **Priority:** P1 · **Effort:** S–M · **Status:** READY — plan converged (request 01a1faf0-d8a7-750e-aa8b-bd5abfd91bf3, seq 43); evidence-envelope.v2 T3-AUTHORIZED per E2-16 (new contracts/schemas/evidence-envelope.v2.schema.json + contracts/tests v2 conformance additions are the ONLY locked-path changes permitted, scoped to plan §4.3)
**Dispatch mode:** factory planning run (not direct).

## 1. Overview

Seed 3 (ratified): "the system owes the approver a judgeable decision,"
and its inverse obligation — the approver owes the system an
**accountable, plain-language disposition** when resolving an
escalation; unjudgeable residual risk defaults to rejection. In Phase 1
this was practice: dispositions lived as prose in
`docs/reports/*/escalations.md`, outside the evidence chain. The
evidence chain records *that* an escalation was accepted
(`--resolve-escalation`, a bare boolean) but not *why* or *on what
reasoning* — the accountability trail dead-ends exactly where the human
judgment happened.

This ticket promotes the disposition to a first-class factory artifact:
a plain-language disposition document stored in the CAS, bound by
digest to the escalation it resolves, carried in an appended evidence
record, and required — not optional — before an escalated request can
be approved.

## 2. Technical

### Verified facts (sources read 2026-11-20)

- Frozen `evidence-envelope.v0` outcome vocabulary already suffices:
  `status` enum includes `rejected`; `acceptance_basis` enum includes
  `human-verdict`; `escalation` carries `{gate, iterations, defects}`.
  No schema change is needed or permitted. v1 (SALSA-2-01) carries the
  same outcome shape.
- `salsa approve plan <request-id> --approver <p> --resolve-escalation`
  exists; the flag is a bare boolean recording no rationale. SALSA-2-05
  reworks `approve plan` into the digest-bound reserve path and
  explicitly preserves the `--resolve-escalation` surface and
  escalated-outcome preconditions — this ticket layers on top of the
  merged 2-05 behavior.
- `crates/artifact-store` CAS (merged, SALSA-2-03): `put(bytes,
  media_type, provenance)`; `Provenance` is `Factory |
  ImportedPostHoc`, serialized as text — extending the enum is a crate
  change, not a schema change.
- Escalated evidence records exist in the live chain (gate exhaustion,
  and 2-05 revocations once merged); `salsa evidence <request-id>`
  reads records; `salsa check consistency <request-id>` is the
  cross-store checker (2-05 N6 extends it to approvals).

### Normative requirements

**N1 — Disposition document in CAS.** A disposition is a non-empty
plain-language document (markdown) authored by the resolving human. It
is stored in the CAS with media type `text/markdown` and a new
provenance variant `OperatorAuthored` (serialized `operator-authored`).
The document is the accountability record; the CLI must reject an
empty or whitespace-only file.

**N2 — `salsa escalation` verb family.**
- `salsa escalation list`: report requests whose **latest** evidence
  record has `outcome.status = escalated` and no subsequent disposition
  record — these are pending human attention. Output per entry: request
  id, gate, iterations, defects, evidence seq. Stable `--json` form.
- `salsa escalation resolve <request-id> --decision <accept|reject>
  --approver <principal> --disposition-file <path>`: all arguments
  required, no defaults — rejection-by-default is the *human* protocol
  for unjudgeable risk and must not be automated into the tool.
  Mechanics: verify the request's latest record is escalated (else fail
  closed); store the document (N1); append an evidence record whose
  outcome is `accepted` (with `acceptance_basis` including
  `human-verdict`) or `rejected`, referencing the disposition artifact
  digest AND identifying the resolved escalation (gate + the escalated
  record's position) using only existing envelope vocabulary; print the
  digest and new evidence seq.

**N3 — Approval requires disposition.** After this ticket,
`salsa approve plan … --resolve-escalation` on an escalated request
fails closed unless a disposition record with decision `accept` exists
for that escalation (appended via N2). The error message names the
missing step (`salsa escalation resolve …`). Ordering is therefore:
escalate → resolve (disposition artifact + evidence) → approve
(digest-bound reserve, 2-05). A `rejected` disposition leaves the
request unapprovable by this path; a subsequent revision/new run is the
recovery route.

**N4 — Consistency check extension.** `salsa check consistency
<request-id>` verifies: every disposition evidence record's referenced
artifact digest resolves in the CAS, and every escalation-resolving
approval is preceded by its `accept` disposition record. Absence or
digest mismatch is a reported failure.

**N5 — Evidence-as-commit ordering.** CAS write first, then evidence
append (the evidence record is the commit point, consistent with 2-05
N5). A CAS write without its evidence record is detectable garbage, not
a disposition.

**N6 — No schema or policy changes.** `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*` untouched. The disposition
rides entirely on existing envelope vocabulary (verified above); if
that proves impossible during implementation, escalate — do not bend
the envelope.

### Out of scope

- Approval state machine internals (2-05) beyond the N3 precondition.
- Execution-stage escalations wiring (2-11 consumes the same verbs).
- Retroactive import of Phase 1/2 prose dispositions from
  `docs/reports/*/escalations.md` (they remain historical practice;
  the ledger files stay authoritative for pre-2-14 events).
- Any notification/paging mechanism.

## 3. Acceptance criteria

1. `salsa escalation list` reports exactly the pending escalations
   (latest-record-escalated, no disposition), with stable `--json`.
2. `salsa escalation resolve` stores the document in CAS with
   `operator-authored` provenance, appends a schema-valid evidence
   record binding decision + digest + resolved escalation, and fails
   closed on: non-escalated latest record, empty document, missing
   arguments.
3. `approve plan --resolve-escalation` fails closed without a prior
   `accept` disposition and succeeds with one (tested both ways).
4. Consistency check catches a missing CAS artifact and a
   disposition-less resolving approval (tested).
5. DoD green from `crates/` (`fmt`, `clippy -D warnings`,
   `test --workspace`); `npm test` in `contracts/tests` unchanged;
   no locked file touched; no model-name literal outside `config/`;
   zero new external dependencies.

## 4. Dependencies

SALSA-2-01 (v1 envelope append path), SALSA-2-05 (approve-plan rework
this layers onto). Dispatch only after both merge.

## 5. Permitted new dependencies

None.

## 6. Validation

Planning run: `plan-ticket.sh run docs/tickets/phase-2/SALSA-2-14-escalation-disposition.md`
(default $5 budget). Builder DoD per acceptance criterion 5; exit
report to `docs/reports/phase-2/` includes a live walkthrough:
escalate (fixture) → list → resolve → approve.
