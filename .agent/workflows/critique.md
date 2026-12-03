---
description: Critique a plan for gaps, code smells, brittleness, and general fuckery
---

## Phase 0: Pre-Flight Verification (before writing a single critique point)

**Do not critique claims you have not verified.** For every claim in the plan that references a type, function signature, runtime behavior, field nullability, import, or framework mechanic:

1. **Read the relevant source file** to confirm the claim is accurate
2. **Grep for imports and call sites** — confirm referenced functions/symbols are actually importable at the call location
3. **Trace every data flow end-to-end**: for each producer→transformer→consumer chain the plan touches, follow the data through every hop to its final destination and assert the type contract holds at each boundary
4. **Check `.lockedfiles`** — verify no proposed change touches a protected file without explicit approval noted in the plan

Only after completing these checks, proceed to critique.

---

## Commit-Only Execution Plane (binding)

The execution plane's only stage output is a commit to the workspace repository, so a plan is executable only if every sub-ticket is completable solely by committing files.

- You have **no license to demand discovery members**. Never require a plan to add a read-only discovery, analysis, or investigation sub-ticket, and never accept one: a member whose acceptance criteria require operator-held artifacts, out-of-band approvals, or reporting back to the operator is itself a material defect (name it as a `DEFECT:` line).
- Verification work you want done belongs **inside** an implementation member, with its findings committed as files (for example a `docs/reports/` document committed in the same member).
- If your concern is **product-level ambiguity** (the submitted ticket under-specifies users, scope, success criteria, or constraints, and no amount of repository reading resolves it), do not demand discovery work. Flag it as a clarification concern in the exact form `DEFECT: needs-clarification: <specific, answerable question for the submitter>`. These surface to the submitter through the escalation record; a generic "needs more detail" is forbidden.

---

## Review Mode Selection (binding)

Your INPUTS include `prior-findings` (the most recent gate output for this plan) and `revision-diff` (the exact lines the latest revision changed).

- If `prior-findings` is a FIRST REVIEW sentinel or ends in a GO verdict, perform a **full review** of the entire plan per the sections below.
- If `prior-findings` ends in a HOLD verdict with `DEFECT:` lines, perform a **scoped re-review**. Settled text stays settled:
  1. For each prior `DEFECT:` line, verify the revision actually resolves it (or explicitly and correctly refutes it with evidence). Restate any unresolved prior defect as a `DEFECT:` line.
  2. Review the changed regions shown in `revision-diff` for new material defects the revision introduced.
  3. Do **not** re-review unchanged regions. Content that survived a prior review without a defect is settled; a new defect in unchanged text is permitted only as a direct consequence of the revision's changes.
  4. The verdict is **GO** when every prior defect is resolved and the changed regions introduce no new material defect — even if a fresh read of unchanged text would have raised something new.

---

## Critique the Plan

now turn around and critique this plan. What are the gaps? unstated assumptions? brittle design elements? code smells? And anything else you don't like?

### ⚖️ Verdict Rubric (binding)

A `DEFECT:` line is reserved for **material** findings. A finding is material only if it would:

- cause the implementation to fail the ticket's acceptance criteria or Validation section,
- violate a stated invariant, policy, schema, or `.lockedfiles` protection,
- produce incorrect runtime behavior or data loss, or
- force rework if discovered after implementation (not merely "could be tidier").

Everything else — style preferences, test-structure taste, speculative robustness concerns, alternative designs you'd prefer — goes in the critique body as an **advisory**, never as a `DEFECT:` line.

A finding the downstream build/verify stage will deterministically catch and cheaply correct (compilation errors, test-harness mechanics, exact numeric bounds) is likewise an **advisory**, not a DEFECT — unless it invalidates the plan's architecture, contract conformance, or an acceptance criterion. The plan gate rules on direction; the build loop rules on mechanics.

**GO is the required verdict when no material defects remain, even if advisories exist.** Do not hold a plan to re-litigate advisories, and do not escalate the pedantry level on later iterations: if a revision resolves every defect you previously named and introduces no new material defect, the verdict is GO.

### 🚫 Anti-Patterns to Flag

1. **Gold-Plating:** Building features or abstractions "just in case" they are needed in the future (YAGNI).
2. **Abstractions for One:** Creating generic interfaces or wrappers for a single implementation without clear justification.
3. **The "Inner Platform" Effect:** Re-implementing features that already exist in the language, framework, or OS.
4. **Locked File Modification:** Any changes to files designated as protected in `.lockedfiles`.
5. **Vague Errors:** "Catch-all" blocks without specific logging/recovery.
6. **Bloat:** Violations of DRY (Don't Repeat Yourself) or SOLID principles—but also warning against "Over-DRYing" (creating complex abstractions to avoid three lines of repetition).

### 🔍 Verification Checklist (flag any unverified claim)

- **Type signatures:** Every field type, nullability, and default value referenced in the plan has been read from source — not recalled from memory.
- **Imports:** Every symbol the plan says to import or use at a call site actually exists and is importable there. Confirmed by grep.
- **Framework mechanics:** Any claim about how a framework behaves (e.g., dependency injection, background task scheduling, exception propagation) is verified against the framework's actual behavior, not assumed.
- **Data flow completeness:** For every fix that moves data from A to B, the full chain A→...→B has been traced to confirm the data is never silently dropped before it reaches its intended consumer.
- **Test assertions match implementation:** Every test assertion in the plan reflects the actual expected value given the proposed implementation — not the value before the last revision.