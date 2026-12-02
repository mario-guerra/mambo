# SALSA-3-39 exit note — test-stage resume, live-proven

**Ticket:** SALSA-3-39 — Test-stage resume for HumanVerdict accepts of
pre-test escalations (gap #51, SALSA-3-27 take-17 residue, half 1).
Completed 2026-12-02 on branch `work/salsa-3-39`.

## What landed

- `orchestration::execution::resume` — the resume protocol: resumable-gate
  predicate (`code`/`review`/`fix` only), the `resume-basis: HumanVerdict
  <disposition digest>` narration measure, durable `ResumeFacts` recovery,
  and `run_test_resume`, which re-dispatches the recorded candidate patch
  to the deterministic test stage under the normal engine and mints the
  `request:result-tree:v1` claim through the same `completion_claims` rule
  the normal path uses. 12/12 unit tests.
- `ExecutionResumeWorkflow` (wiring + planning endpoint registration):
  keyed by execution request id; recovers every dispatch input from
  durable sources (evidence chain, completed operation rows, committed
  test-command registry) — replays converge on identical bytes.
- `salsa escalation resolve --decision accept` of a pre-test execute
  escalation now fail-closed checks resume eligibility (ingress
  configured, a completed patch operation exists) **before** the CAS
  write, appends the disposition, and submits the resume; a crash between
  append and submission is recoverable by re-running with the
  byte-identical disposition document.
- Fail path: a failing resumed test escalates fresh at the `test` gate
  (not resumable — no loop); no claim is minted; publish keeps refusing.
- Publish admission unchanged: the claim became earnable, not optional.
- Integration: `salsa-cli/tests/resume_flow.rs` (3 scratch-DB tests:
  accept → resume → claim → `verify-chain` → `publish --dry-run`; fail
  path; non-resumable regressions).

## AC5 — live validation (take-17 scenario shape), 2026-12-02

Target: `mario-guerra/salsa@6263e7958aeb19f11c7e5c7e72d5b911a8bb32c2`
(local checkout root); fixture patch = one README annotation, carried as
a git bundle (commit `6445d107`); test command from the committed
registry: `cargo test --workspace` in `crates`. Disposition document
digest `sha256:055d0b4a7bb69b8ce1acf499845941660772e12c062224bf9b78a14c2f5963a7`.
All sequence numbers below are live `factory` evidence-chain records.

### Fail path first (environment surfaced it, the gate held)

Request `01a23865-f0c7-7257-bbe5-0127aff088a0`:

- seq 191 — seeded execute terminal, **escalated at `review`** (fixture
  defect), stages code → review(hold), completed patch operation rows.
- seq 192 — `salsa escalation resolve … --decision accept`
  (author `operator/mario-guerra`), resolves seq 191.
- seq 193 — resume narration carrying
  `resume-basis: HumanVerdict sha256:055d0b4a…` — ordered between the
  disposition and the test records.
- seq 194 — resumed test **FAIL** → fresh escalation at the **`test`**
  gate (`stage-failure (Tooling): patch materialization failed: invalid
  git bundle…` — the first seeding carried a raw diff where the patch
  artifact contract requires a bundle). No claim minted; no loop.
- `salsa publish 01a23865-…` → **refused**: `publication admission
  refused: request … has no request:result-tree:v1 claim; nothing to
  publish`. The live fail path is exactly AC2's shape.

### Accept → resume → pass → publish (no out-of-band step)

Request `01a23867-e8a9-7068-b5bd-06d8df899a30`:

- seq 195 — seeded execute terminal, escalated at `review`
  (20:17:43Z), correct bundle-shaped patch artifact.
- seq 196 — accepted disposition (20:17:49Z), resolves seq 195
  (`resolves_record_hash 04962d45…`); the resolve verb submitted the
  resume to live Restate ingress `http://127.0.0.1:8080`
  (invocation `inv_1bD2XpktHHMx1Li4z9UYIxcB25CC8OisLH`, completed).
- seq 197 — resume-basis narration (between disposition and test).
- seq 198 — resumed terminal, **accepted** (20:21:37Z):
  the REAL deterministic test stage ran 20:17:49 → 20:21:37 in the
  plane-A sandbox (pinned image, registry-derived command), verdict
  `pass`, `acceptance_basis = [acceptance-tests, human-verdict]`,
  measures carry the resume-basis line and
  `result-tree.v1=sha256:d2f54035ebf779d36be9817e214713a6e7d1b79723c87add7d90cd9e7d26daed`.
- Claims table: `request:result-tree:v1` minted by stage `test`
  attempt 1 with exactly that digest.
- `salsa runs show 01a23867-…` renders the resumed test stage like any
  other stage (deterministic, pass-fail, real timestamps, both
  artifacts).
- `salsa verify-chain` — **clean**: 198 records, head seq 198 hash
  `74c2ffe3cec2543dad2cd7b2a996a6e8466d5fbb151914e61709812a2de1687c`.
- `salsa publish 01a23867-…` (local target, seeded bare repository with
  `main` at the base commit; pinned gitleaks 8.30.1 / cargo-deny 0.18.9
  scanners resolved): **published** branch
  `salsa/01a23867-e8a9-7068-b5bd-06d8df899a30` at
  `2a2cc69786fb8e42eb02cc799ce59390549319d1` through the standard
  admission path. `git diff main...salsa/01a23867-…` shows exactly the
  fixture's two README lines. `publication_records` binds the request id
  and the result-tree digest; merge authority stays with the operator.

The published tree traces end to end: escalation (195) → accept
disposition (196) → resume narration (197) → resumed test pass +
result-tree claim (198) → publication record. Gap #51's out-of-band
cherry-pick is retired: the operator's verdict replaced the review gate
only, and the test gate adjudicated the rest.

## Acceptance criteria

1. ✅ accept → resume → claim → standard publish (workflow test +
   live, above).
2. ✅ resumed test FAIL → fresh `test`-gate escalation, no claim,
   publish refuses (workflow test + live, above).
3. ✅ post-test accept does not re-run the test; killed-request accept
   still fails closed (tests).
4. ✅ `salsa verify` clean over a resumed chain; resume-basis narration
   ordered between disposition and test records (test + live).
5. ✅ live validation — this note.
6. ✅ DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`; the three `resume_flow` scratch-database
   tests additionally pass under `-- --ignored` with
   `SALSA_TEST_*_DATABASE_URL` set.
