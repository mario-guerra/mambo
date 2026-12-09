# MAMBO-3-62 — PRD named invariants: requirements carry machine-checkable claims

**Sprint:** 3 · **Priority:** P1 · **Effort:** S ·
**Status:** MERGED (`aaa5f1e`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** none (MAMBO-3-63 depends on this ticket; the seam- and
deliverable-citation conventions of MAMBO-3-57 and MAMBO-3-50 are
precedents, not dependencies).

**Spec basis:** ADR-0012 §Decision items 2–3 (PM stage, Gate P);
operator direction (mario-guerra, 2026-12-08): spec-validation churn is
cut by making the invariant, not the document, the unit of validation —
named once in the requirements, mechanically re-checked at every layer
below.

---

## 1. Why — review churn lives where spec claims stop being checkable

Planning rounds 5/7/9/10/11 were humans arguing about whether prose was
self-consistent. The Datadog harness-engineering pattern dissolves that
argument class: a behavioral requirement is distilled into a **named
invariant** ("INV-1: a refund is never issued twice for the same
order"), and every layer below — design spec, tests, telemetry — checks
that invariant by name. Ambiguity then surfaces at the cheapest point:
a requirement that cannot be stated as an invariant is a requirement
defect found before architecture, decomposition, or code exist.

This ticket adds the convention and its deterministic validation at the
PRD layer. MAMBO-3-63 consumes the named invariants as formal design
properties; ticket stamping and implementation-layer checks are later
tickets in the series.

## 2. Required change

1. **Convention.** A PRD MAY carry a `Named invariants:` section: a
   line whose trimmed text is exactly `Named invariants:` followed by
   `- ` list items of the form
   `INV-<N>: <single-sentence behavioral claim> (from: <requirement
   ref>)`, where `<requirement ref>` cites a requirement heading or
   bullet that exists in the same PRD (same resolution spirit as the
   MAMBO-3-57 seam citations: existence and name-match, no semantics).
2. **Deterministic lint.** Wherever PRD validation lives in the house
   pattern (the PM-stage output check / Gate P reservation path), a
   fail-closed lint: unique sequential `INV-` ids, single-sentence
   claim non-empty, every `from:` reference resolving to text present
   in the PRD, no entry outside the list shape. Malformed section =
   findings that block Gate P reservation; absent section = explicit
   recorded skip (opt-in rollout, same posture as MAMBO-3-57).
3. **Gate P surface.** The human-readable Gate P review output (the
   surface the operator reads when ratifying a requirements document)
   renders the named invariants as a distinct block, so ratification
   visibly covers them. JSON/machine output gains the parsed list under
   a new key; existing keys are byte-identical.
4. **Template.** The PRD authoring guidance (wherever the PM stage's
   skill/template lives) documents the convention and the
   going-forward rule: behavioral P0 requirements SHOULD each yield at
   least one named invariant; the operator judges coverage at Gate P —
   the lint judges only shape and resolution.

## 3. Acceptance criteria

1. [ ] A fixture PRD with a well-formed `Named invariants:` section
   passes; each malformation (duplicate id, gapped sequence, empty
   claim, unresolvable `from:` ref, non-list entry) produces a finding
   naming the exact line (unit tests for all five).
2. [ ] A PRD without the section passes with the skip recorded
   explicitly in the validation output (test).
3. [ ] Gate P human output renders the invariant block for a fixture
   program; pre-existing machine-output keys are byte-identical
   (tested), with the parsed invariants under a new key.
4. [ ] The authoring template documents the convention with one worked
   example whose `from:` references resolve.
5. [ ] Full DoD green.

## 4. Out of scope

- Judging invariant *coverage* or *quality* — that is the operator's
  Gate P decision; the lint owns shape and reference resolution only.
- Formal checking of invariants (MAMBO-3-63).
- Stamping invariant ids onto decomposed tickets or verify-stage
  enforcement (later tickets in the series).
- Retrofitting historical PRDs or programs.
- Any edit to frozen schemas, ADRs, or `.lockedfiles` globs — if the
  PRD contract schema is frozen and blocks the new machine-output key,
  STOP and escalate the exact conflict instead of working around it.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green,
including the new lint and Gate P surface tests.

## 7. Commit

Exactly one commit: `MAMBO-3-62: named-invariant convention and lint
for PRDs at Gate P`. No trailers.
