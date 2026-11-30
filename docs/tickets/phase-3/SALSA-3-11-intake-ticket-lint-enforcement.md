# SALSA-3-11 — Fail-closed ticket lint at plan intake

**Sprint:** 3 / W1 · **Priority:** P0 · **Effort:** S · **Status:**
PLANNED (discovery merged bf3bd1e; implementation re-plan pending)

**Depends on:** SALSA-3-10 (lint library). Touches `crates/intake`,
`crates/salsa-cli`.

**Spec basis:** Phase-3 SCOPE §W1 — "intake rejects a `plan` request
whose ticket fails the lint, with actionable errors — the same
fail-closed posture the request envelope already has."

## 1. Why

A lint nobody is forced to run protects nobody. The request envelope
is already validated fail-closed at intake; the ticket — the document
the whole pipeline executes against — is not. Enforcement at intake is
what makes the template a *contract* rather than advice, and it is the
seam every future front door (W2 GitHub-issue intake) inherits for
free: adapters normalize into a plan request, and the plan request
refuses malformed tickets uniformly.

## 2. Required change

1. `plan` admission calls the SALSA-3-10 lint library on the submitted
   ticket content **before** any model invocation, spend, or pipeline
   dispatch. A failing ticket is refused with the lint's actionable
   errors verbatim in the refusal diagnostic, and the refusal is
   visible through the same channel as existing envelope-validation
   refusals.
2. Refusal is fail-closed and side-effect-bounded: no architect stage
   runs, no spend is reserved, nothing is dispatched. Whether a
   refused intake leaves a durable intake record follows whatever
   SALSA-3-12 establishes if it has merged first; otherwise match the
   current envelope-refusal behavior exactly.
3. `salsa plan` surfaces the refusal with nonzero exit and the full
   error list, so an operator can fix the ticket and resubmit without
   consulting logs.

## 3. Acceptance criteria

- [ ] A ticket failing any SALSA-3-10 rule is refused at intake before
      any model invocation or spend reservation (provable by ledger
      and evidence inspection in tests).
- [ ] The refusal carries every lint violation, not just the first,
      with the same file/location/rule/remedy content as the CLI lint.
- [ ] A conforming ticket's intake behavior is byte-identical to
      today's (no new accepted-path side effects).
- [ ] Envelope validation and ticket lint refusals are distinguishable
      in diagnostics.
- [ ] Integration test covers: refused malformed ticket (no spend, no
      dispatch), accepted well-formed ticket, and refusal output
      parity with `salsa ticket lint`.

## 4. Out of scope

- Any lint rule change (rules belong to SALSA-3-10's template).
- W2 GitHub-issue adapter.
- Durable intake persistence (SALSA-3-12).
- Retroactive validation of already-admitted requests.

## 5. Permitted new dependencies

None.
