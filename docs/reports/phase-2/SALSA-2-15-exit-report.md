# SALSA-2-15 exit report — the factory built one of its own tickets

**Ticket:** SALSA-2-15 (Phase 2 exit dogfood) · **Target:**
SALSA-2-15-T1 (`salsa version` verb) · **Date:** 2026-11-27 ·
**Status: COMPLETE — all acceptance criteria met.**

## 1. Outcome

The factory executed SALSA-2-15-T1 end-to-end: a live planning run
ratified at the critique gate, an operator-approved plan, a sandboxed
coding agent (performer `gpt-5.6-terra`) producing a patch, adversarial
review (performer `gpt-5.6-sol`), a deterministic in-sandbox
`cargo test --workspace` PASS, and a draft PR opened by the factory's
GitHub App identity (`salsa-bot`) with the evidence envelope rendered as
exactly one PR comment. The full chain verifies clean.

| Fact | Value |
|---|---|
| Planning request | `01a21324-265c-778d-8c98-c616aef593e9` |
| Approved plan digest | `sha256:b964e2cbbe98b5478ec47e0b98404b5bb46ada3cb2aaa65a8908c52a87d44ac9` |
| Accepted execution request | `01a21e49-819c-7b26-baaa-d6a2cadb9a1a` |
| Result tree | `sha256:d4327f827ea29a793a967b6c0bb3c84c02cb1c7a88fcfc1e50ba2c979e3e6126` |
| Evidence seq range (dogfood) | 61 – 115 (head hash `4b6f6809819b1aa39e1e9b981da2b41fef6dcb02b110957dd6881d252e9ffc00`) |
| Draft PR | <https://github.com/mario-guerra/salsa/pull/1> (branch `salsa/01a21e49-819c-7b26-baaa-d6a2cadb9a1a`, head `e3b0192803f1f3269dc9ac2df1bb0988fad710e8`) |
| Envelope PR comment | id `7228165518` (exactly one) |
| Credential mint | `01a21ed6-13e5-70e5-b78d-112154657f3b`, `contents: write` + `pull_requests: write`, revoked 2026-11-27 21:08:03 UTC, no revocation exception |
| Accepted-run spend | $0.92 model cost, 6.1 % of ticket budget, one iteration |
| Total execution spend (all 18 attempts) | $10.72 |

## 2. Acceptance criteria

- **AC1 — met.** Live planning on SALSA-2-15-T1 reached critique-gate
  GO; the operator approved on-chain
  (`salsa approve plan … --approver operator/mario-guerra`), with one
  fresh approval minted per dispatch (each consumption is in the chain).
- **AC2 — met.** The accepted run (seq 115) executed code → review →
  test with the test stage PASS in a fresh sandbox and a claimed
  `result-tree.v1` digest. **Honest disclosure per §3.3:** the accepted
  run's review returned GO on the first pass with no fix cycle. Genuine
  review/fix cycles are evidenced in the chain on earlier attempts of
  the same plan (seq 99, 102, 105, 109: code → review → test-fail →
  fix → review → test), so the fix machinery is exercised and
  evidenced, but not inside the accepted run itself.
- **AC3 — met.** `salsa publish` opened draft PR #1 authored by
  `salsa-bot` on `salsa/<request-id>`; the `publication_records` row
  binds PR number/URL/comment id/branch/head SHA/result-tree digest;
  the mint row shows a clean revocation (§1 table).
- **AC4 — met.** Verbatim outputs, fresh shell, documented env only
  (`FACTORY_WRITER_DATABASE_URL`, `SALSA_ARTIFACT_DATABASE_URL`):

  ```text
  $ salsa verify-chain
  Evidence chain is clean: 115 records checked; head seq 115 hash 4b6f6809819b1aa39e1e9b981da2b41fef6dcb02b110957dd6881d252e9ffc00

  $ salsa evidence 01a21e49-819c-7b26-baaa-d6a2cadb9a1a --verify
  evidence chain verification: clean (115 records, head seq 115)
  { "schema_version": "evidence-envelope.v2", … }

  $ salsa check consistency 01a21e49-819c-7b26-baaa-d6a2cadb9a1a
  Execution consistency is clean for 01a21e49-819c-7b26-baaa-d6a2cadb9a1a: result-tree claim, terminal evidence, and CAS artifact agree
  ```
- **AC5 — met.** This report.

## 3. Phase 2 exit checklist (SCOPE.md §Exit criterion)

- [x] Live planning run — seq 61–64, ratified plan digest above.
- [x] Ratified plan approved on-chain by the operator.
- [x] Sandboxed coding agent produced a patch (plane-a container,
  pinned image digest, egress-allowlisted proxy).
- [x] Adversarial review — GO verdicts by the reviewer model;
  review-driven fix cycles evidenced on earlier attempts (see AC2).
- [x] Tests green — deterministic `cargo test --workspace` PASS
  in-sandbox.
- [x] Draft PR opened by the GitHub App identity with the evidence
  envelope as a PR comment.
- [x] `salsa verify-chain` green over the full chain.
- [x] `salsa evidence <id> --verify` passes.

## 4. Run narrative (18 execution attempts, seq 61 → 115)

Every escalation was a real environment or glue defect that the
pipeline surfaced and refused to paper over; none required changing
frozen contracts or schemas. In order:

1. **Interactive-skill hang** (seq 66–87, several attempts): stage
   skills written for IDE use awaited interactive confirmation inside a
   headless sandbox. Fix: headless stage-skill variants.
2. **Agent self-sandboxing** (same window): the codex runtime tried to
   sandbox itself inside the already-isolated container. Fix: bypass
   flag in the stage adapter.
3. **Missing `codex-code-mode-host`** in the sandbox image — the agent
   runtime's tool-host binary was absent. Fix: install at image build
   (`8b42f1b`).
4. **Unrealistic stage budgets and missing DoD toolchain** (seq 87):
   a near-success died at a 50-turn cap; rustfmt/clippy were missing
   in-image; upstream 429s needed retries. Fix batch: `4950898`.
5. **Host disk full** (two Docker Desktop crashes mid-run): the host
   volume hit 100 %, wedging Docker's backend. Recovered ~47 GiB
   (cargo target, stale workspaces, builder cache). Operational
   finding, no code change.
6. **Restate abort timeout** (seq 105, `in-doubt-operation`): stage
   handlers block the invocation stream for the full stage wall budget,
   exceeding Restate's default 1 m inactivity / 10 m abort timeouts;
   the retry replay correctly tripped the in-doubt guard rather than
   double-dispatching. Fix: raise service timeouts to 75 m at every
   deployment registration (`dede159`).
7. **rustup `channel = "stable"` network sync** (seq 99): the base
   image names its toolchain by version, so shell-free exec paths
   triggered a rustup channel sync that the egress proxy denied. Fix:
   symlink the installed toolchain as `stable-<triple>` (`83a9305`).
8. **Linker OOM** (seq 102, 109): unconstrained `cargo test
   --workspace` ran one job per CPU; overlapping multi-GB test-binary
   links exhausted the Docker VM (`ld terminated with signal 9`, plus an
   OOM-killed rustc surfacing as a spurious E0463). Fixes: VM memory
   8 → 16 GiB (operator setting) and `ENV CARGO_BUILD_JOBS=4` in the
   sandbox image (`3b66363`).
9. **Unbounded deadline termination — real product bug** (seq 109):
   with memory fixed, the suite genuinely failed:
   `sandbox::runner` kills only the direct child at the deadline, and
   dash fork-execs its `-c` command in-container, so an orphaned
   grandchild held the pipe write-ends while the supervisor blocked on
   the drain threads (30 s instead of bounded). The dogfood's fresh
   Linux sandbox exposed a defect macOS development never hit. Fix:
   drop the drain handles on the timeout path (`d9e186d`).
10. **Non-canonical result-tree modes** (publish admission refusal):
    `git archive` derives tar modes as `0666/0777 & ~tar.umask` with a
    default umask of **002**, emitting 664/775; publish admission
    correctly refused. Because CAS artifacts are immutable, the fix
    (`6079ff1`, pin `tar.umask=022` in `export_archive` + regression
    test) required one more converged run — which is the governance
    working as designed.

Accepted runs: seq 112 ($1.05, pre-fix archive) and seq 115 ($0.92,
published). Stage timings in the accepted run: code ≈ 7.5 m, review
≈ 1 m, test ≈ 3 m.

## 5. Glue-fix commits (ticket §7 scope: "minimal glue defects
discovered live")

`b20b016`, `21bb0e3`, `10f2549`, `801d99d`, `00b3c5c`, `ada1bf9`,
`8b42f1b`, `4950898`, `dede159`, `83a9305`, `3b66363`, `d9e186d`,
`6079ff1`. Each passed the full DoD (fmt, clippy `-D warnings`,
workspace tests) before commit. The run also consumed and burned
several approvals on escalated attempts; every consumption is
chain-recorded.

## 6. Observability gaps (carried forward)

- Stage-agent transcripts are dumped to the endpoint log at stage
  completion only; no live or persistent transcript artifact.
- Egress-proxy (squid) access logs die with the per-run proxy
  container; during the run they were preserved only by an operator-side
  snapshot loop.
- Facade TLS remains a tracked gap (ADR-0005).

## 7. Disposition

Per ticket §3, the dogfood PR **stays a draft and is not merged**;
landing the `salsa version` patch is a separate operator decision.
Historical pre-2-14 pending escalations await operator bulk
disposition.
