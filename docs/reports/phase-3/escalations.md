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

## E3-02 — SALSA-3-04 planning run escalated at critique gate (2026-11-29, PENDING RULING)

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

Disposition: PENDING operator ruling.
