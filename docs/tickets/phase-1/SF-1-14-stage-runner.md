# SF-1-14: Stage runner — workspace, skills, subprocess, verdicts, repairs

**Sprint:** 4 · **Priority:** P0 · **Effort:** L · **Status:** DEFERRED UNTIL SF-1-03, SF-1-10, SF-1-11

## 1. Overview

The deterministic adapter that executes one stage under contract: prepare an
ephemeral workspace, mount the skill, invoke the model (direct gateway call
for P1 planning stages), parse the verdict, apply the failure taxonomy, and
emit the stage's evidence record + span + attribution from one code path.
This crate is where "probabilistic work inside deterministic rails" becomes
code — the rails are this ticket.

## 2. Technical

Spec: ADR-0003 (failure taxonomy — normative table; format-repair contract
defined by *inputs*: prior output + exact parse error + required format,
fresh invocation as baseline; `max_format_repairs` default 2), stage-contract
schema (verdict_spec, budgets, `tool_allowlist`, `skill_ref` with content
hash), evidence schema (stage record incl. `pre_invocation_failure`,
`format_repairs`, attempts), ADR-0008 §2/§4 (allowlist mounting;
minimum-context inputs).

- **Workspace:** ephemeral dir per stage attempt; inputs are exactly the
  named, content-addressed artifacts from the stage contract — nothing
  ambient. Artifact store: content-addressed files under a configured
  root (`sha256:` names), referenced by id in evidence `artifacts`.
- **Skill loading:** `skill_ref.path` under `.agent/`, verify
  `content_hash` before use (mismatch = `tooling-defect` security event:
  fail the stage, record exception, do not run).
- **Invocation:** P1 planning stages are direct gateway calls (prompt =
  skill persona + stage inputs via SF-1-10's four-segment builder). The
  generic subprocess adapter (spawn CLI agent, env-scoped credential,
  parse output) is built but exercised only by tests — real CLI-agent
  stages arrive in Phase 2. If a planning stage turns out to need a CLI
  agent, STOP and escalate (accounting class changes — ADR-0006).
- **Verdict parsing:** fenced verdict block per `verdict_spec.kind`;
  parse failures enter the **format-repair loop**: re-invoke with prior
  output + exact parse error + required format, up to
  `max_format_repairs`; count every repair in `format_repairs`;
  exhaustion ⇒ stage fails with taxonomy class Format.
- **Failure taxonomy (ADR-0003 table, implemented as an exhaustive
  enum):** Transport (bounded retry per `retry.class`), Format (repair
  loop), Substantive (verdict stands — a failing verdict is a result,
  not an error), Budget (typed stops from SF-1-11: admission refusal ⇒
  `pre_invocation_failure: budget-admission-refused` + failing verdict;
  clamp truncation ⇒ checkpoint + escalate, **never** the repair loop),
  Tooling (exception + fail). Mapping is data (match arms), covered by a
  table-driven test per taxonomy row.
- **Single-writer rule:** evidence stage record, stage span, and
  attribution rows are emitted from one function at stage end (ADR-0007:
  same code path), so SF-1-18's three-way join cannot be broken by a
  forgotten write site.

## 3. Validation

- Taxonomy table test (every row → expected behavior, using a scripted
  fake gateway); repair-loop test (malformed → repaired → counted);
  repair-exhaustion test; admission-refusal test producing a
  schema-valid stage record with `pre_invocation_failure` (validate with
  the contracts crate against the real schema); content-hash mismatch
  test; workspace-isolation test (stage cannot read outside its inputs —
  assert by constructing a poison file outside the workspace and
  checking the prompt assembly never includes it).

## 4. Acceptance criteria

- [ ] Every ADR-0003 taxonomy row has a test proving its handling.
- [ ] Repair invocations carry prior output + exact parse error (assert
      on the fake gateway's received prompts).
- [ ] Stage records validate against the evidence schema, including the
      refusal and repair-count cases.
- [ ] Record/span/attribution emitted from one code path (grep-proof:
      one call site).
- [ ] Skill hash verified before every run.

## 5. Dependencies

- Blocked by: SF-1-03, SF-1-10, SF-1-11 (+ SF-1-08 helpers). Blocks:
  SF-1-15, SF-1-17, SF-1-18.

## 6. Cross-boundary impact

Consumes stage contracts (SF-1-16) and produces the stage records SF-1-18
joins. The fake-gateway test interface is shared with SF-1-17's workflow
tests — put it in a `testing` feature of this crate.

## 7. Permitted new dependencies

`tempfile`, `tokio` (process), `sha2`/`hex` (already in workspace),
`regex` (verdict block parsing only).

## 8. Out of scope

Plane-B anything (janitor, PF, UID split — plane-B registration
prerequisites, not P1); GitHub mutations; CLI-agent vendor adapters
(subprocess shell is generic + test-only here); sandboxing beyond
workspace discipline (plane A containerization is the boundary in P1).
