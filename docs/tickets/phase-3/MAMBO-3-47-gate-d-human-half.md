# MAMBO-3-47 — Program layer: Gate D human half — ratification and program authority

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** M ·
**Status:** MERGED (`c66ee02`) — second of the Gate D split (parent SALSA-3-36
was CUT after the code-stage builder escalated it Substantive as an
XL single-commit member, evidence seq 445).

**Depends on:** MAMBO-3-46 (machine half — parks the program at
`awaiting-ratification` with a validated manifest digest, which this
ticket's approval binds to).

**Spec basis:** ADR-0012 §Decision item 5 (human half and autonomy
bound); SALSA-3-36 §0 intake clarifications (operator/mario-guerra,
2026-12-08), which carry over verbatim; the existing reserve/consume
approvals machinery (`crates/approvals`); the static identity model
(`config/identity.v1.toml` via `crates/identity`); ADR-0011 (merge
autonomy, unchanged).

---

## 1. Why — one human judgment for a whole program

Per-ticket human approval does not scale past toy programs, and
machine-only ratification of generated work violates the risk-tier
posture while the decomposition stages are unproven. ADR-0012 places
one concentrated human judgment here: the operator ratifies the
entire ticket DAG once, after the machine half (MAMBO-3-46) has
already proven it structurally sound. That single approval is also
the authority grant that lets dispatch (SALSA-3-37) proceed without
per-ticket plan approvals for low-tier work.

## 2. Required change

1. **`mambo approve dag <program-id> --approver <principal>`** over
   the pinned validated manifest digest: reserve/consume,
   digest-bound exactly like plan approvals. The supplied
   `--approver` must be a declared principal holding a role granted
   the `approve` action, exactly as `approve prd` and `approve plan`
   enforce today; an undeclared principal fails closed with the
   existing identity-denial path (`principal_not_declared`). No new
   authorization mechanism.
2. **`mambo program show <program-id>`** renders the DAG for review
   from the manifest: tickets, edges, tiers, allocations, P0
   traceability.
3. **Rejection semantics.** A first human rejection (with a note
   file) re-enters decomposition exactly once with the note in stage
   input; a successfully revised DAG returns for a fresh digest-bound
   Gate D approval (new reserve/consume, through the MAMBO-3-46
   machine half again); if the rejection-triggered rerun fails to
   converge or fails the machine half, escalate immediately; a
   second human rejection escalates.
4. **Program-authority record.** Consuming the DAG approval narrates
   a `program-authority` evidence record enumerating the member
   tickets and their tiers. Per ADR-0012's autonomy bound, this
   authority auto-grants future per-ticket PLAN approvals for T0/T1
   members only; T2+ members still require fresh human plan approval
   at dispatch time. Merge autonomy is untouched (ADR-0011 governs).

## 3. Acceptance criteria

1. [ ] The SALSA-3-35 fixture program, parked by the MAMBO-3-46
   machine half, is ratified via `mambo approve dag`; the approval is
   digest-bound and consumed (reserve/consume states observable in
   the approvals store) (integration test; no live database
   dependency per SALSA-3-36 §0.2).
2. [ ] `program-authority` record: consuming the DAG approval writes
   the record enumerating members and tiers; a T0 member's later plan
   approval resolves from it without operator action, while a T2
   member's does not (workflow tests).
3. [ ] Rejection path: rejection with a note re-enters decomposition
   exactly once with the note present in stage input, then escalates
   on second rejection (test).
4. [ ] An undeclared `--approver` principal is refused via
   `principal_not_declared`; a declared principal lacking the
   `approve` grant is refused fail-closed (tests).
5. [ ] `mambo program show` renders tickets, edges, tiers,
   allocations, and P0 traceability from the fixture manifest (test).
6. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- Ticket publication (MAMBO-3-48) — ratification here records
  authority; files appear in the next ticket.
- Dispatch of ratified tickets (SALSA-3-37); rollup (SALSA-3-38).
- Any relaxation of merge policy or risk tiers; any T2+ approval
  automation.
- Delta-ratification of revised DAGs mid-program.

## 5. Permitted new dependencies

None. Approvals, identity, evidence, and digest machinery all exist.
