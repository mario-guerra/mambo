# MAMBO-5-09 — Operator MCP write verbs: full pipeline operation under tiered governance

**Sprint:** 5 · **Priority:** P1 · **Effort:** L · **Status:** MERGED (`3ba949a`)

**Depends on:** MAMBO-5-08 (the read-only server this extends; same
crate, same transport). Reuses, never forks: the salsa-cli verb
implementations — submit, execute (including `--retry` eligibility),
escalation resolve, publish, kill. Touches `crates/mcp-operator/**`
and shared verb-logic extraction in `crates/salsa-cli/**` (moving
logic into library functions both binaries call; no behavior change).

**Spec basis:** operator directive (2026-12-04): end users will drive
MAMBO through agents, so the agent surface must support the full range
of CLI operations — submission through publication — not observation
only. Governing constraint: MAMBO's architecture already assumes
untrusted agents governed by policy, budgets, gates, and hash-chained
evidence; operator agents are governed the same way, not trusted more.

## 1. Why

MAMBO-5-08 makes the pipeline observable to any MCP agent. This ticket
makes it operable. The alternative — an agent holding raw database
credentials and shelling to the CLI — is strictly worse on every axis
this factory cares about: no verb-level authorization, no enforced
rationale, no server-side eligibility checks, and tribal-knowledge
failure modes (gaps #62, #85) rediscovered per session. Moving the
verbs behind MCP lets the server enforce what today only session lore
enforces, and lets the evidence chain attribute every operator action
to a named principal, human or agent.

## 2. Required change

### Part A — one brain: shared verb library

1. Extract the CLI's verb logic (submit, execute/dispatch, retry
   eligibility, escalation resolve, publish, kill) into library
   functions in the existing crates; `mambo` CLI and the MCP server
   both call them. No parallel implementations: a behavior difference
   between CLI and MCP for the same verb is a defect. CLI behavior is
   regression-guarded by the existing suites.

### Part B — tool surface (full CLI parity)

2. `submit_work(ticket_path, queue?)` — submits a ticket already
   committed in the checkout, exactly as `mambo submit`. The server
   validates the path exists in the checkout root and refuses
   uncommitted or out-of-tree paths. Returns the planning request id.
3. `dispatch_execution(planning_request_id, grants?)` — `mambo
   execute` for a converged plan, including review-loop grants.
4. `retry_execution(planning_request_id)` — the gap #62 re-arm. The
   server enforces eligibility ITSELF (literal Tooling taxonomy only)
   and refuses otherwise with the reason and the correct alternative
   path (resubmit for budget refusals per gap #85; accept-resume for
   pre-test gates with a completed patch per SALSA-3-39). The 5-08
   `rearm_eligibility` field and this check are the same function.
5. `resolve_escalation(request_id, decision, rationale_markdown,
   grants?)` — `mambo escalation resolve`. Rationale is MANDATORY and
   non-trivial (server refuses empty or placeholder bodies); it is
   CAS-persisted as the disposition artifact exactly like the
   file-based CLI path.
6. `publish_run(request_id, dry_run)` — `mambo publish`. `dry_run`
   defaults to TRUE; a real publish requires `dry_run=false` plus the
   confirm token (Part C).
7. `kill_run(request_id, rationale_markdown)` — the kill switch, with
   mandatory rationale, evidence-recorded.

### Part C — tiered authorization, in the server

8. **Principal is mandatory and typed.** The server starts only with
   `SALSA_OPERATOR_PRINCIPAL` set; principals use the existing
   `operator/<name>` form for humans and `operator-agent/<name>` for
   agents. Every write verb records the acting principal in the
   disposition/evidence it produces, unchanged from the CLI posture.
9. **Verb tiers from policy, fail-closed.** A new policy file
   `config/operator-verbs.v1.toml` maps each write verb to a minimum
   tier and declares per-principal-class ceilings: which verbs an
   `operator-agent/*` principal may exercise at all, and numeric
   caps (max review-loop grants per resolution, max accepted
   escalations per UTC day, whether `publish dry_run=false` is
   permitted). Absent or malformed policy refuses ALL write verbs;
   read verbs are unaffected. The shipped default: agents may
   submit, dispatch, retry (eligibility-checked), and resolve with
   bounded grants; real publish and kill require a human principal
   or the confirm token.
10. **Confirm token for irreversible verbs.** Verbs the policy marks
    `confirm` (default: non-dry-run publish, kill) require a
    single-use token the server prints to ITS OWN stderr (the human
    launching the server sees it; the agent cannot read it through
    MCP). This is the two-key pattern: the agent prepares the action,
    the human supplies the key. Token handling must never enter any
    tool output or error.
11. **Every write attempt is evidence.** Refused attempts (tier,
    eligibility, confirm, or policy refusals) are recorded with
    principal, verb, arguments digest, and refusal reason — the audit
    trail covers what agents TRIED, not only what succeeded.

**Blast radius:** MEDIUM — new write surface governed by new policy;
CLI refactor is extraction-only. **Rollback:** remove the policy file
(all write verbs refuse) or revert the crate; reads keep working.

## 3. Acceptance criteria

1. [ ] CLI and MCP produce identical evidence/dispositions for the
   same verb and inputs (fixture-tested per verb via the shared
   library); existing CLI suites stay green unmodified.
2. [ ] `retry_execution` refuses a budget-refusal fixture with the
   gap #85 reason and the resubmit guidance; accepts a literal
   Tooling fixture; both asserted.
3. [ ] `resolve_escalation` refuses empty/placeholder rationale;
   accepts a real one and CAS-persists it with the agent principal
   recorded in the disposition.
4. [ ] Tier enforcement: an `operator-agent/*` principal exercising a
   human-only verb is refused and the refusal is evidence-recorded
   with principal and reason; a human principal succeeds on the same
   fixture.
5. [ ] Confirm token: non-dry-run publish without the token refuses;
   with the token succeeds once and the token cannot be replayed;
   the token never appears in any tool response (asserted).
6. [ ] Absent/malformed `config/operator-verbs.v1.toml` refuses every
   write verb with a policy error while read verbs keep working.
7. [ ] Full DoD green from `crates/` plus the crate's Postgres
   integration suite under the `--ignored` gating convention.

## 4. Out of scope

- HTTP/SSE transport, remote multi-tenant auth (stdio only; the host
  process boundary plus the principal env remains the auth boundary).
- New pipeline verbs that the CLI does not have (no verb invented
  here).
- Platform administration: migrate, image builds, config/policy file
  edits, budget changes — these stay human, out of the MCP surface.
- Autonomy-driver behavior (MAMBO-5-03 owns dispatch-without-client).

## 5. Permitted new dependencies

None beyond MAMBO-5-08's pinned `rmcp`.

## 6. Validation

From `crates/`: the full DoD plus
`cargo test -p mcp-operator -- --ignored`. Manual smoke: an MCP agent
submits a real docs-only ticket, watches it through planning, and
resolves a synthetic escalation — with the entire arc visible in the
evidence chain under the agent principal.
