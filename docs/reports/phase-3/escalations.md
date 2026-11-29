# Phase 3 — Escalations and gap ledger

Append-only. Each entry: what happened, evidence, disposition.

---

## E3-01 — Intake request state is in-memory only (2026-11-29, OPEN)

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

Disposition: OPEN — candidate W1 ticket (durable intake table in the
factory database). Not a blocker for W0.

---

## E3-02 — SALSA-3-04 planning run escalated at critique gate (2026-11-29, RULED)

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

---

## E3-03 — SALSA-3-08 planning run escalated with the identical defect (2026-11-29, RULED)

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
