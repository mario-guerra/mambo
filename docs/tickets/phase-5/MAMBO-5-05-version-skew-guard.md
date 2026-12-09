# MAMBO-5-05 — Version-skew guard between the CLI and registered service endpoints

**Sprint:** 5 · **Priority:** P1 · **Effort:** M · **Status:**
MERGED (`2e571e4`) (dispatch gated: per the phase-5 README, nothing in this
phase dispatches while program 10 has a run in flight)

**Depends on:** nothing in-phase. Touches: `crates/orchestration`
(endpoint build identity, serve surface), `crates/salsa-cli` (submit
preflight, resume-outcome surfacing), `crates/alerter` (additive
dead-invocation check), `infra/compose/planning-endpoint-entrypoint.sh`
and `infra/compose/README.md` (restart procedure) — none of which is
under a `.lockedfiles` glob (`infra/plane-b/*` is locked;
`infra/compose/*` is not).

**Spec basis:** gap-ledger #76 (MAMBO-10-02 execution 01a23d79
fix-resume, 2026-12-03: invocation
inv_1lXAwDLjuOzu0XDrhfZCHzIuTTQO5EKQUC failed
`[400] unknown field granted_review_loops`; the rollup froze at
resolution-accepted for 45+ minutes with zero operator-visible
signal). Frozen contracts and schemas conform-to, never change: if
any part of this design requires editing `contracts/schemas/*` or
`docs/policies/*`, STOP and escalate per the standing invariants.

## 1. Why

The gap-#73 grant feature shipped in the repo and the CLI binary, but
the registered `ExecutionResumeWorkflow` endpoint was a host process
started before the feature landed. The CLI's resume submission
(`crates/salsa-cli/src/main.rs:2590-2606`) posts to
`…/ExecutionResumeWorkflow/<id>/resume/send` — a fire-and-forget
ingress send — so ingress accepted the submit, the CLI printed
success, and the invocation completed-as-failed in 30ms inside
Restate: `ExecutionResumeRequest` carries
`#[serde(deny_unknown_fields)]`
(`crates/orchestration/src/execution/resume.rs:119-121`), which
correctly refused the unknown `granted_review_loops` field on the
older serving build. Nothing read the failure back; the error was
visible only via Restate introspection. Three defects compound here:
the endpoint advertises no build identity
(`crates/orchestration/src/lib.rs:972-1009` binds the workflow and
stage services and nothing that reports a build;
`infra/compose/planning-endpoint-entrypoint.sh` registers the bare
deployment URI), the CLI cannot detect that it is
newer than the serving build, and a terminal invocation failure on a
factory workflow produces no evidence record and no alert. A
durable-execution platform makes failed invocations durable too —
durably invisible if nothing reads them back.

## 2. Required change

1. **Endpoint build identity.** The `planning-endpoint` binary embeds
   its build identifier (the git SHA it was built from, injected at
   compile time; the entrypoint already resolves `HEAD` for the
   checkout pin) and a wire-compat revision: one monotone integer in
   `crates/orchestration` that MUST be bumped in the same commit as
   any change to the shape of an ingress-submitted request type
   (e.g. `ExecutionResumeRequest`,
   `crates/orchestration/src/execution/resume.rs:121`, or
   `ExecutionRequest`,
   `crates/orchestration/src/execution/mod.rs:44`). Both values are
   served from the endpoint process via a new read-only handler bound
   alongside the existing services in `orchestration::serve`
   (`crates/orchestration/src/lib.rs:972`), so the serving build —
   container or host process — is interrogable, not inferred.
2. **CLI submit preflight (the skew guard).** The CLI embeds the same
   two identifiers at its own build time. Before any ingress
   submission whose request shape is versioned (submit, execute,
   escalation-resolve resume), the CLI reads the serving endpoint's
   build identity and refuses, fail-closed with a legible message
   naming both builds and the remedy (the restart procedure of
   item 4), when its own wire-compat revision is NEWER than the
   serving one. Equal revisions proceed regardless of SHA (routine
   doc/code commits do not block submission); an OLDER CLI also
   proceeds (request types keep additive `#[serde(default)]` fields,
   per the compatibility note at
   `crates/orchestration/src/execution/resume.rs:115-118`). An
   unreachable identity handler refuses with its own distinct message:
   the operator must know whether the guard could not run versus
   failed.
3. **Terminal invocation failures become visible.** Two halves,
   both required:
   - The resume submission path
     (`crates/salsa-cli/src/main.rs:2590`) stops reporting success on
     ingress acceptance alone: after the `/send` is accepted, the CLI
     polls the invocation's status via Restate introspection for a
     short bounded window and reports a terminal failure (such as the
     incident's 400) with the invocation id and error text; if the
     window elapses with the invocation still running, it prints the
     watch instruction exactly as today. The disposition append is
     unaffected — this changes narration, never the durable record.
   - The alerter (`crates/alerter`, checks under
     `crates/alerter/src/checks/`) gains one additive check: terminal
     failed invocations on factory workflow services raise an alert
     through the existing channel machinery, so a failure that slips
     past any CLI window still surfaces within one alerter cycle.
4. **One documented restart procedure.** A single procedure in
   `infra/compose/README.md` that rebuilds the binaries and bounces
   EVERY registered endpoint — the compose container and any host
   process serving a registered deployment — and verifies, via the
   item-1 identity handler, that the serving build matches the
   rebuilt SHA before declaring the restart complete. The gap-#76
   incident was a stale host process; a procedure that only restarts
   the container re-creates it.

**Blast radius:** MEDIUM — orchestration serve surface (additive
handler), CLI submission preflight and resume narration, one additive
alerter check, infra docs. No schema, policy, or stage-contract
change; no change to what any workflow computes. **Rollback:** revert
the commit; the preflight and handler disappear together, restoring
today's behavior exactly.

## 3. Acceptance criteria

1. [ ] The endpoint serves its build SHA and wire-compat revision via
   the new handler; a test exercises the handler and proves the
   values come from build-time injection, not runtime guessing.
2. [ ] A CLI whose wire-compat revision is newer than the serving one
   refuses the submission fail-closed, naming both revisions, both
   build SHAs, and the restart procedure; equal revisions submit; a
   CLI older than the server submits. All three paths are tested.
3. [ ] An unreachable identity handler produces a distinct refusal
   (guard-could-not-run), tested separately from the skew refusal.
4. [ ] A resume submission whose invocation terminally fails within
   the polling window reports the failure with the invocation id and
   error text instead of printing success; a test drives this with a
   stubbed introspection source. The disposition record is unchanged.
5. [ ] The alerter raises an alert for a terminal failed invocation
   on a factory workflow service, covered by a test over the new
   check with fixture data; existing checks are untouched.
6. [ ] `infra/compose/README.md` documents the single restart
   procedure, including host-process endpoints and the
   identity-handler verification step.
7. [ ] No file under `contracts/schemas/*`, `docs/policies/*`, or any
   other `.lockedfiles` glob is touched.
8. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Removing or weakening `deny_unknown_fields` on any request type —
  the incident proved it working as designed.
- Automatic endpoint restarts or deployment orchestration; the
  procedure is documented and operator-run.
- Restate version management, admin-API auth, or any change to
  `infra/plane-b/*` (locked).
- Retrofitting skew checks into dashboard, intake, backup, or any
  process that does not submit versioned request shapes to ingress.

## 5. Permitted new dependencies

No new third-party crates. Build-time SHA injection uses cargo's
existing build-script mechanism; CLI introspection polling uses the
`reqwest` client the CLI already uses for ingress submission (the
kill flow already drives the Restate admin API). If the alerter check
needs an HTTP client, it uses `reqwest` as an already-in-workspace
dependency added to `crates/alerter`'s manifest; nothing else.
