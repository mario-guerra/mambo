# Rehearsal v3 — Execution v2 calibration plan

**Program:** MAMBO-69249
**Status:** CALIBRATION ONLY — PROPOSED; not authorized for dispatch

This re-plan replaces the obsolete nine-ticket v1 decomposition with three coherent Execution-v2 feature sessions. This workload is a smoke test and cost calibration for Execution v2. It is **not validation evidence**: its tickets, bars, and operators benefit from v1 hindsight. All Execution-v2 validation claims must be scored on a fresh workload planned without that hindsight.

The program is not authorized for dispatch until the operator reviews and ratifies these tickets, their bar intents, seam ownership, dependency order, operating assumptions, and the proposed $420 program envelope. Review does not execute or approve live provider validation.

## Session map

| Feature session | Ratified scope carried forward | Old tickets |
|---|---|---|
| `MAMBO-CAL-01` | Runnable foundation, current-fact verification, and fail-closed provider readiness | 01, 02 |
| `MAMBO-CAL-02` | Privacy disclosure and guarded media, session authority, reservations/capabilities/recovery, realtime relay/usage, and authoritative setup/interview/failure/recovery experience | 03, 04, 05, and 07 except old AC6/report presentation |
| `MAMBO-CAL-03` | Evidence-grounded evaluation/report presentation, retention, redacted observability, and operational validation tooling/docs | 06, 08, 09, plus old 07 AC6/report presentation |

This corrected boundary avoids making CAL-01 consume session authority that does not exist until CAL-02. Old 03's authenticated invalidation/status source is old 04's session service, so browser media, session authority, relay, and participant interview UI now belong to one coherent CAL-02 session. CAL-02 owns both sides of asynchronous acquisition invalidation, including authorization-generation revalidation, rather than guessing a future bidirectional seam.

The report-presentation boundary remains adjusted because the architecture build order places Evidence and Evaluation before report UI, and its cross-boundary analysis requires report rendering to consume the evidence-record/report contract. Keeping old 07 AC6 in CAL-02 would create a reverse dependency on CAL-03. Moving only report presentation to CAL-03 preserves the authoritative interview/recovery experience in CAL-02 without a dependency cycle.

## Dependency order and seams

1. `MAMBO-CAL-01` provides `verified-readiness-boundary`.
2. `MAMBO-CAL-02` depends on 01, consumes that seam, and provides `settled-session-evidence-boundary`.
3. `MAMBO-CAL-03` depends on 01 and 02, consumes readiness facts through `verified-readiness-boundary`, and consumes all media/source metadata through `settled-session-evidence-boundary`.

Those names match byte-for-byte in the feature tickets. Producers own the declared data and authorization behavior; consumers may not reinterpret or replace it. CAL-01 does not provide media or session status. CAL-01 owns the program's only factory-side change, `config/test-commands.v2.toml`. Every other deliverable is under `products/video-call-evaluation-v3/` or `docs/reports/rehearsal-v3/`.

## Budget and grant policy

- Initial session sub-envelope: **$75 per feature**.
- Non-negotiable hard cost bound: **$140 per merged feature**.
- Proposed program envelope: **$420 total = 3 × $140**. This envelope is pending operator ratification and is not dispatch authority.
- Standing auto-grant may raise a session only while both the session's $140 per-feature hard bound and the remaining $420 program envelope are respected.
- At either ceiling, the session checkpoints and parks with work preserved; the operator chooses a separately ratified resolution. Neither ceiling is silently raised.
- Calibration measurements may inform the later validation threshold, which must be fixed before validation dispatch as `min($140, 1.25 × calibrated mean cost per merged feature)`.

## Operating boundary

Merge acceptance is deterministic and credential-free. Current provider facts must be verified and cited during CAL-01; unsupported or unverifiable behavior remains disabled and conflicts escalate rather than weaken the contract. Live provider/project validation, operator-held credentials, signing, hardware use, and completed evidence are post-merge operator work only. No ticket claims live provider validation as a merge prerequisite or as already completed.

`COVERAGE.md` is the mechanical ownership ledger for all 63 old acceptance criteria and all 12 invariants.