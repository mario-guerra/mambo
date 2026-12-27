# Architecture Specification: MAMBO-E-04 — Rehearsal v5
**Status:** PROPOSED / NOT AUTHORIZED FOR DISPATCH  
**Scope authority:** `MAMBO-E-04 — Rehearsal v5 Product Epic`  
**Product root:** `products/video-call-evaluation-v5/`  
**Factory-side change:** `config/test-commands.v2.toml` only

**Pre-flight and authority note.** This is a greenfield product; the supplied repository contains no implementation under `products/video-call-evaluation-v5/`. All product contracts below are therefore new and are owned by the contract kernel. The only unverified external integration facts are the current repository package/workspace conventions and the current `config/test-commands.v2.toml` schema; these are not guessed here. The Foundation component must verify them in the live repository, commit `docs/reports/foundation-verified-facts.md` with `file:line` citations, and implement registration in the same committed deliverable. If the v2 format cannot express the required build/test/lint/install commands, Foundation parks and escalates rather than inventing a parallel format. Provider primary-source facts are a product obligation discharged by Lane A before any capability is enabled; unsupported or unverifiable capabilities remain disabled.

No conflict with the epic’s frozen product contracts was identified. The epic’s `$25 USD` overall product bound and `$10 USD` maximum feature-session sub-envelope remain binding.

## Component Boundaries

### System context

```
┌──────────────┐        HTTPS / browser APIs        ┌────────────────────────────────┐
│ Participant  │───────────────────────────────────▶│ Rehearsal v5                   │
│ (browser)    │◀───────────────────────────────────│ Next.js app + server authority │
└──────────────┘                                    └───────────────┬────────────────┘
                                                                    │ server-owned transport
                                                                    ▼
                                                        ┌────────────────────────┐
                                                        │ Provider / external    │
                                                        │ transport + usage      │
                                                        └────────────────────────┘
```

The browser never receives provider API keys, provider session secrets, signing material, reusable provider authority, or attestation bodies/signatures. Raw audio, video, screen content, sampled frames, and relay buffers are transient and have no persistence path.

### Contract-first diamond component map

```
                 ┌──────────────────────────────────────────────┐
                 │ F0 — Foundation and Contract Kernel          │
                 │ scaffold, scripts, config registration,      │
                 │ Tailwind, lib/contracts, golden fixtures     │
                 └───────────────────┬──────────────────────────┘
                                     │ serial gate; must merge first
          ┌──────────────────────────┼──────────────────────────┐
          ▼                          ▼                          ▼
┌────────────────────┐    ┌────────────────────┐    ┌────────────────────────────┐
│ A1 — Provider      │    │ B1 — Media,        │    │ C1 — Evaluation,           │
│ readiness          │    │ session, spend,    │    │ retention, observability,  │
│ verification       │    │ capability, relay  │    │ UI views, validation       │
└─────────┬──────────┘    └─────────┬──────────┘    └─────────────┬──────────────┘
          └──────────────────────────┼─────────────────────────────┘
                                     ▼
                       ┌──────────────────────────────┐
                       │ I0 — Vertical integration    │
                       │ app/page.tsx, RehearsalApp,  │
                       │ real API wiring, Playwright  │
                       └──────────────────────────────┘
```

### Component boundaries and ownership

| Component | Owned paths | Responsibility | Explicit exclusions | Depends on |
|---|---|---|---|---|
| **F0 — Foundation and Contract Kernel** | `products/video-call-evaluation-v5/` scaffold, `package.json`, lockfile, `tsconfig.json`, Next/Tailwind/PostCSS/Vitest/ESLint config, `app/layout.tsx`, `app/globals.css`, `lib/contracts/**`, `config/test-commands.v2.toml`, initial buildable `app/page.tsx` | Establish the first runnable feature: passing `build`, `test`, `lint`; deterministic `pnpm install --frozen-lockfile --ignore-workspace`; register commands; `tailwind.config.ts` `content` globs `./app/**/*.{ts,tsx}`, `./components/**/*.{ts,tsx}`, and `./src/**/*.{ts,tsx}` with the required unit test; own every cross-lane type, closed enum, API envelope, seam interface, and golden fixture; verify external tooling facts and commit the verification report | No product behavior; no provider/media/session/evaluation logic; no parallel-lane edits to `lib/contracts/**` | None |
| **A1 — Provider Verification Lane** | `lib/provider-facts/**`, `lib/readiness/**`, `app/api/readiness/**`, `docs/provider-facts/**` | Dated primary-source provider facts; attestation/deployed-configuration verification; signature, organization, project, model, transport, privacy posture, issue-time, age, expiry, revocation, binding, support, and remaining-freshness checks; canonical `capturePermitted` polarity | No media permission request or capture API; no permissive fallback; no browser secrets | F0 |
| **B1 — Media, Session, Spend, Capability, Relay Lane** | `lib/capture/**`, `lib/capability/**`, `lib/spend/**`, `lib/session/**`, `lib/relay/**`, `app/api/sessions/**` | Browser-source generations and genuine activation; authenticated in-memory session repository; atomic single-use capabilities and recovery cookie; server time/duration/spend/cutoff; tariff-dated integer-cent ledger and settlement; server-owned provider transport and bounded relay; authoritative snapshot reconciliation within 15 seconds | No reinterpretation of readiness contracts; no provider authority in browser; no raw media persistence; no client-authoritative clocks or usage; no external session database | F0 |
| **C1 — Evaluation, Retention, Observability, UI, Validation Lane** | `lib/evidence/**`, `lib/evaluation/**`, `lib/retention/**`, `lib/observability/**`, `components/setup/**`, `components/interview/**`, `components/states/**`, `components/report/**`, `scripts/probes/**`, validation docs/schemas/templates/examples under product root | Evidence validity by source kind; evaluation and report generation; protected-dimension/fairness guard; deterministic retention and expiry; allowlist-only logs and required metrics; styled presentational setup/interview/state/report views; dry-run/non-dry-run probes, runbook, checklist, pending live-outcome schema/template/example | No final API wiring; no `app/page.tsx`; no placeholder success labels; no live-success claims at merge; no raw media or transcript persistence | F0 |
| **I0 — Vertical Integration** | `app/page.tsx`, `components/RehearsalApp.tsx`, `tests/e2e/**` | Wire the real participant application to `SetupView`, `InterviewView`, `StateView`, report view, and all live API routes; assert exactly one `provider_blocked` notice during setup; eliminate placeholder entry point; run real-browser genuine vs synthetic activation tests against `/` | No provider/media/evaluation business logic; no edits to lane-owned contracts or domain libraries | A1, B1, C1 |

**State strategy.** Authoritative active-session state lives only in the server-owned in-memory session repository in B1. Browser state is a rendered projection plus transient capture state; it never overrides the server. Process loss destroys sessions and yields a truthful non-recoverable-session result. Evidence/report/operational records are process-local with immutable creation timestamps and deterministic TTLs; no external database is introduced. Provider transport and credentials remain server-only.

**Scope guard.** Existing product directories are read-only and must not be inspected or edited. The only permitted factory-side change is `config/test-commands.v2.toml`. All other files live under `products/video-call-evaluation-v5/`.

## Contracts

### Contract kernel rules

`lib/contracts/index.ts` is the single compiled source of truth for every cross-lane type, closed enum, API request/response envelope, exported seam interface, and canonical golden fixture in `lib/contracts/fixtures.ts`. Parallel lanes import these symbols verbatim. They must not redeclare seam types locally and must not modify `lib/contracts/**` during fan-out. Any seam change that gives a consumer authority to reinterpret producer state requires escalation.

### Closed enums and canonical values

- `SourceKind = "microphone" | "camera" | "screen"`
- `SourceState = "not_requested" | "requesting" | "active" | "denied" | "ended" | "unavailable" | "blocked"`
- `ConnectionState = "connected" | "reconnecting" | "lost" | "closed"`
- `Phase = "created" | "active" | "ending" | "settling" | "settled" | "released" | "evaluation_authorized" | "evaluating" | "evaluation_failed" | "report_ready" | "expired" | "blocked"`
- `SettlementState = "not_started" | "settling" | "settled" | "released" | "blocked_unsettled"`
- `ReservationState = "none" | "reserved" | "partially_settled" | "settled" | "released"`
- `LimitState = "none" | "warning" | "cutoff"`
- `WarningReason = "none" | "time_80" | "spend_80" | "both"`
- `ReadinessReason` includes every rejection predicate: `supported`, `missing_signature`, `invalid_signature`, `organization_mismatch`, `project_mismatch`, `model_unsupported`, `transport_unsupported`, `privacy_posture_unverified`, `issue_time_in_future`, `attestation_too_old`, `expires_during_operating_window`, `insufficient_remaining_freshness`, `binding_mismatch`, `revoked`, `malformed_input`, `unsupported_capability`, `unverifiable_configuration`.
- `ReportItemKind = "observation" | "coaching" | "next_action"`
- `EvidenceKind = "statement_summary" | "lifecycle_event" | "interview_event" | "transmitted_visual_observation"`
- `NextAction` is closed to: `review_disclosure`, `recheck_readiness`, `recover_session`, `enable_microphone`, `select_optional_source`, `end_session`, `retry_evaluation`, `view_report`, `return_to_setup`, `none`.
- `RuntimeProfile = "production" | "deterministic_test"`.
- `ErrorCode = "malformed_request" | "readiness_blocked" | "session_exists" | "invalid_capability" | "evaluation_not_authorized" | "retry_limit_reached" | "recovery_rate_limited" | "snapshot_rate_limited" | "session_not_found" | "session_expired" | "process_loss" | "relay_rejected" | "report_not_ready" | "report_expired" | "internal_error"`

Durations are exactly `5 | 10 | 15` minutes, default `10`. Spend caps are exactly `$1 | $2 | $3 | $4 | $5`, default `$3`. Internal accounting is integer cents; participant-facing views render dollars. Reservation equals selected cap in cents. Each provider charge and each modality ledger entry rounds upward independently before summation. Warning begins at `80%` elapsed duration or `80%` of cap using trusted accrued plus attributable in-flight spend; reservation alone never triggers warning.

### API contracts

All responses use one typed envelope:

```ts
type ApiSuccess<T> = { ok: true; data: T };
type ApiFailure = {
  ok: false;
  error: {
    code: ErrorCode;
    retryable: boolean;
    nextActions: NextAction[];
    message: string; // safe, non-sensitive, never contains raw media, transcript, topic, report text, secrets, capabilities, cookies
  };
};
```

Every `ApiFailure.error.code` MUST be a member of the closed `ErrorCode` set; endpoint rows name specialized codes, while malformed or unsupported input uses `malformed_request`, capability rejection uses `invalid_capability`, relay rejection uses `relay_rejected`, and unexpected server failure uses `internal_error`.

Session-scoped responses use `Cache-Control: no-store`. Session-authentication and recovery cookies are Secure, HttpOnly, SameSite=Strict, and use `Path=/api/sessions`, which covers `/api/sessions` and all descendant session routes including recovery, snapshot, relay, and report; the server stores only each cookie’s hash and bounds each to one session. The server-owned provider transport is the sole authority for `ConnectionState`; snapshot `connectionStateHint` is the authoritative server value at snapshot time, relay diagnostics may repeat the same server-evaluated value but cannot override a newer snapshot, and a server-reported terminal `lost` from either surface triggers immediate capture and relay stop. Lifecycle mutations additionally require the current single-use capability in the request body. Capabilities are 256-bit random opaque values, returned only to the authenticated browser memory, stored only as hashes server-side, never logged, never placed in browser storage, and never reused.

| Endpoint | Method | Auth | Request | Response / behavioral contract |
|---|---|---|---|---|
| `/api/readiness` | `POST` | None; bounded input; no media side effects | `{ durationMinutes: 5|10|15 }` | `ReadinessDecision { capturePermitted: boolean; reason: ReadinessReason; checkedAtServer: string; validUntilServer: string; operatingWindowSeconds: number }`. `capturePermitted === true` iff every predicate passes and remaining freshness covers duration plus 300 seconds. Future skew > 300 seconds, age > 24 hours, expiry during window, revocation, binding mismatch, unsupported/unverifiable capability, or malformed input yields `false`. No caching. |
| `/api/sessions` | `POST` | No existing session; re-verifies fresh readiness server-side | `{ topic, preset?, durationMinutes, spendCapDollars, cameraSelected, screenSelected }` | Creates in-memory session, exact reservation, visible bounds, recovery cookie, and initial capability. Returns `{ sessionId, bounds, phase: "created"|"active", spendCapDollars, sourceSelections, capability, authorizationGeneration: 0 }`. Topic/preset are transient session context; never logged. Blocked readiness returns `readiness_blocked` with `nextActions` and creates no session. An existing session returns `session_exists` without creating a second session. |
| `/api/sessions/{id}/commands` | `POST` | Session cookie + current capability | `{ capability, action: "end_session"|"select_sources"|"request_evaluation"|"retry_evaluation", payload }` | Atomically validates capability hash/session/expiry/revocation/unused status, applies one mutation, consumes capability, stores no plaintext capability, issues exactly one successor, persists phase transition, returns `{ successorCapability, phase, state, authorizationGeneration }`, where `authorizationGeneration` is the post-mutation authoritative value (`select_sources` returns the incremented generation; every other accepted command returns the unchanged current generation), so the client resumes relay directly from the response without polling or an extra snapshot round-trip. Duplicate, malformed, expired, revoked, cross-session, or stale capability fails closed with `invalid_capability`, no mutation, and no successor. `request_evaluation` requires settled/released state and current successor and otherwise returns `evaluation_not_authorized`; evaluation failure may transition to `evaluation_failed` with successor and truthfully explain failure. `retry_evaluation` is permitted at most twice while authority and retention remain valid and otherwise returns `retry_limit_reached`. `select_sources` updates authorized source selections and increments authorization generation. |
| `/api/sessions/{id}/recovery` | `GET` | Recovery cookie only; read-only; rate-limited | None | Returns authoritative `{ phase, capabilityChainHead }`. Never consumes a capability, never repeats a mutation, never authenticates with a consumed producer capability. Rate limit: token bucket `10 requests/minute/session`; excess returns `recovery_rate_limited` with no state change. Missing/expired/revoked session returns `session_not_found` or `session_expired`; process loss returns `process_loss` / non-recoverable-session message. |
| `/api/sessions/{id}/snapshot` | `GET` | Session cookie; read-only; rate-limited | None | Authoritative reconciliation payload: `{ phase, connectionStateHint, bounds, elapsedSecondsServer, trustedAccruedCents, attributableInFlightCents, spendCapCents, warningReason, limitState, sourceSelections, authorizationGeneration, capabilityChainHead, settlementState }`. Client reconciles within 15 seconds; invalid tracks stop before further relay input. Capability head is read-only and non-consuming. Rate limit: token bucket `12 requests/minute/session`; excess returns `snapshot_rate_limited` with no state change; supports 15-second polling. |
| `/api/sessions/{id}/relay` | `POST` | Session cookie + current `authorizationGeneration` | Transient `RelayEnvelope { kind: "audio"|"visual", sourceKind, authorizationGeneration, sequence, payload }` | Accepts only active authenticated session, current `authorizationGeneration` sourced from session creation, the most recent accepted command response, or the latest snapshot, selected/fresh/authorized source, and valid lifecycle phase. Visual sampling is bounded; disabled, ended, unavailable, expired, stale, unauthorized, or unsent sources are omitted. Buffers clear after send/discard. Rejected envelopes return `relay_rejected` with no provider transmission. No capability consumption per envelope. Diagnostic responses may include `connectionState`. Provider transport remains server-owned. |
| `/api/sessions/{id}/report` | `GET` | Session cookie; session-bound | None | Returns report only while unexpired and authorized. Retrieval never extends capability, evidence, report, or retention expiry. Authorized but incomplete returns `report_not_ready`; expired report returns `report_expired` with only valid next actions. |

**Provider usage and settlement contract.** There is no browser-usage ingestion endpoint and no client-supplied usage authority. Server-observed provider usage events enter an internal `UsageSink`. Each accepted event is normalized into a tariff-dated, modality-specific ledger entry with integer cents rounded upward independently. Missing, malformed, unsupported, or unattributable usage leaves reservation unsettled and blocks evaluation authorization. Cutoff or end transitions through `ending` and `settling`; trusted settlement or eligible explicit release must complete before evaluation authorization.

### Exported seam interfaces

- `ReadinessVerifier.verify({ durationMinutes, serverNow, bindingContext? }): ReadinessDecision` — A1 implements; B1 and I0 consume without reinterpretation.
- `SessionAuthority.create(...)`, `.command(...)`, `.recover(...)`, `.snapshot(...)`, `.systemTransition(...)`, `.authorizeEvaluation(...)` — B1 implements atomically. Client-originated mutations require submitted capability; server-authoritative transitions (cutoff, revocation, usage, expiry) rotate the chain head/invalidate stale authority through the same atomic repository transaction.
- `CaptureController.begin(source, activation, authorizationGeneration, selectionRevision)` — B1 client library; requires genuine enabled user activation, current readiness `capturePermitted === true`, current session authority, and lifecycle permission. Captures generation before browser API call; after resolution performs one atomic revalidation and stops all returned tracks on any mismatch.
- `ProviderAdapter` — server-only. Exposes readiness verification, transport open/relay/close, and usage observation. `createProviderAdapter(profile, transport)` requires an explicit `RuntimeProfile`; production cannot silently select the deterministic test adapter. Tests may inject a mocked `ProviderTransport` while still exercising production request construction.
- `RelayGateway.accept(sessionId, authorizationGeneration, envelope)` — B1; enforces session/generation/source/phase checks and clears buffers.
- `UsageSink.accept(ProviderUsageEvent)` — B1; accepts only server-observed supported events.
- `EvidenceStore.validateAndAppend(...)` — C1; source-specific validity, same-session ownership, expiry, and transmission proof for visual evidence.
- `Evaluator.evaluate(settledOrReleasedSession, evidence)` and `FairnessGuard.validate(report)` — C1; rejects protected dimensions, identity proxies, appearance/accent judgments, socioeconomic signals, and absence of optional visual context. Missing optional context is a stated limitation, never a negative signal.
- `RetentionScheduler.sweep(serverNow)` — C1; deterministic, idempotent, retry-safe expiry.
- `Logger.log(AllowedLogEvent)` and `Metrics.record(...)` — C1; compile-time and runtime allowlist only.
- `Clock.nowServer()` — injected deterministic clock for tests; browser clocks are never authoritative.

### Data model

- **SessionRecord (1):** opaque `sessionId`, recovery-cookie hash, capability-chain head hash and issuance metadata, phase, bounds (`durationMinutes`, cap cents, reservation cents), source selections, authorization generation, warning/limit state, ledger references, settlement state, retry count (`0..2`), optional report reference, creation/expiry timestamps. In-memory only.
- **Capability (1 per accepted mutation successor):** opaque value in browser memory only; server stores hash, session binding, use status, expiry, revocation status. One chain per session.
- **LedgerEntry (0..n per session):** tariff-dated modality, provider event identifier, amount in integer cents rounded upward independently, state (`in_flight` only when attributable from server-observed provider event, `accrued`, `settled`, `rejected`), server timestamp. No raw media or transcript.
- **EvidenceRecord (0..n per session):** evidence ID, kind, session ID, server time, source state where applicable, redacted statement/event/observation payload, transmission proof ID for visual observations. TTL ≤ 24 hours. No raw audio, video, screen bytes, frames, or relay buffers.
- **ReportRecord (0..1 per session):** strengths, opportunities, next actions, limitations, fairness boundary, rehearsal-only disclaimer, and report items. Each substantive item has `kind ∈ {observation, coaching, next_action}` and at least one valid same-session evidence ID. TTL ≤ 24 hours. Retrieval never extends TTL.
- **OperationalRecord (0..n):** redacted operational/usage/reservation/settlement/audit record. TTL ≤ 90 days. No prohibited log fields.
- **ProviderFactRecord:** dated primary-source facts, source links, access dates, supported/unsupported claims, and enabled/disabled capability decisions under `docs/provider-facts/**`. Unsupported or unverifiable capability remains disabled.

## Data Flows

### Readiness and activation sequence

```
Participant UI        API/Readiness(A1)         Session/Authority(B1)        Browser Capture(B1)
     │                       │                            │                           │
     │ POST /api/readiness   │                            │                           │
     ├──────────────────────▶│ verify all predicates      │                           │
     │                       │ using server time          │                           │
     │◀──────────────────────┤ capturePermitted + reason  │                           │
     │                       │                            │                           │
     ├─ if false: render exactly one provider_blocked; disable controls; STOP (no getUserMedia/getDisplayMedia)
     │                       │                            │                           │
     ├─ if true: POST /api/sessions ─────────────────────▶│ recheck fresh readiness   │
     │◀──────────────────────┤                            │ create reservation/cookie │
     │                       │                            │ initial capability        │
     │                       │                            │                           │
     │ genuine enabled click/keyboard event ─────────────────────────────────────────▶│ capture generation +
     │                       │                            │                           │ invoke browser API
     │                       │                            │◀── atomic revalidation ───┤
     │                       │                            │ readiness/session/phase/   │
     │                       │                            │ selection/generation       │
     │                       │                            │                           │
     │                       │                            │ if stale/invalid: stop all tracks; never active/sampled/relay
     │                       │                            │ if valid: source active   │
```

**Rules enforced in this flow.** Disclosure precedes enabled capture controls. Microphone, camera, and screen are independent; microphone is required for interview, camera/screen are optional. No permission request, capture API call, or live track exists until `capturePermitted === true` for the selected duration plus 5-minute settlement grace. Programmatic or synthetic activation is rejected. Each asynchronous acquisition captures the authorization generation before invoking the browser API and stops every returned track on any post-resolution mismatch.

### Active interview, spend, safe end, settlement

```
UI/Capture ── relay envelopes (audio/visual) ──▶ RelayGateway(B1)
                                                   │ validate session + generation + source
                                                   ▼
                                         ProviderAdapter (server-only)
                                                   │
                                                   │ server-observed supported usage events
                                                   ▼
                                         UsageSink/Ledger(B1)
                                                   │ integer cents per entry, round up
                                                   ▼
                         Limit evaluation: 80% time or trusted accrued + attributable in-flight spend
                                                   │
             ┌─────────────────────────────────────┼─────────────────────────────────────┐
             ▼                                     ▼                                     ▼
        Warning state                         Cutoff/end                        Connection/auth loss
        (amber, accessible)               stop capture+relay first           stop capture+relay first
                                                   │
                                                   ▼
                                      ending → settling → settled/released
                                                   │
                                                   ▼
                                      evaluation authorization requires
                                      settled/released + current successor
```

**Rules enforced in this flow.** Server time, duration, trusted spend, cutoff, and the in-memory repository govern. Warning never derives from reservation alone. Cutoff immediately revokes relay authority, stops active capture, enters safe end, and exposes settlement state. The UI displays ending, settling, settled, released, or blocked state without predicting success. Missing, malformed, unsupported, or unattributable usage leaves reservation unsettled and blocks evaluation. Relay accepts only active authenticated session and current authorization generation; visual sampling omits disabled, ended, unavailable, expired, stale, unauthorized, or unsent sources; buffers clear after send or discard.

### Ambiguous acknowledgement and recovery

```
UI                         Session/Authority(B1)
 │ POST command with capability
 ├──────────────────────────────▶ atomic consume + mutate + issue successor
 │        (response lost)
 │ GET /api/sessions/{id}/recovery (cookie only)
 ├──────────────────────────────▶ read-only, non-consuming, rate-limited
 │◀────────────────────────────── authoritative phase + current capability-chain head
 │ do not resend consumed mutation; do not invent lifecycle state
```

### Evaluation, report, expiry

```
UI ── command: request_evaluation / retry_evaluation (capability) ──▶ Session/Authority(B1)
                                                             │ requires settled/released +
                                                             │ current successor
                                                             ▼
                                                    Evaluator + EvidenceStore(C1)
                                                             │ validate same-session evidence,
                                                             │ reject invalid/protected inputs
                                                             ▼
                                                    FairnessGuard + ReportRecord
                                                             │
UI ◀── GET /api/sessions/{id}/report (cookie) ───────────────┤ report or truthful failure
                                                             │
RetentionScheduler sweeps evidence ≤24h, reports ≤24h, ops ≤90d; retrieval/retry never extends expiry
```

Evaluation failure is truthful and permits at most two participant-requested retries while authority and retention remain valid. Expired reports/evidence are unavailable and cannot be revived by retrieval or retry. Process loss yields a truthful non-recoverable-session message, never fabricated continuity.

## Risks

| Risk | Impact | Mitigation / escalation rule | Affected IDs |
|---|---|---|---|
| Provider transport, attestation, tariff, or privacy facts cannot be verified | Capture or relay could become unsafe or overclaim provider capability | Lane A commits dated primary-source facts; unsupported/unverifiable capability stays disabled; no permissive fallback; conflict escalates with parked capability | P0-01, P0-06, P0-07, AC-07, AC-27, INV-01 |
| `config/test-commands.v2.toml` format or workspace conventions are incompatible with required commands | First runnable feature cannot register deterministic build/test/lint/install commands | F0 verifies live repository facts and commits `docs/reports/foundation-verified-facts.md`; if format cannot express commands, park and escalate rather than inventing a parallel contract | P0-11, AC-15 |
| Capability race, duplicate submission, or lost acknowledgement | Mutation replay, split authority, or false recovery | Atomic repository transaction; hash-only single-use capability; one successor per accepted mutation; read-only non-consuming recovery; concurrency and process-loss tests | P0-05, P0-08, AC-05, AC-06, AC-17, AC-30, INV-05, INV-06 |
| Stale asynchronous capture resolves after readiness, selection, authority, or phase changed | Unauthorized capture, display, sampling, or relay | Capture generation before browser API; atomic post-resolution revalidation; stop all returned tracks on mismatch; 15-second snapshot reconciliation; delayed-resolution tests | P0-02, P0-03, AC-03, AC-16, AC-26, INV-02, INV-03 |
| Spend rounding or warning basis is wrong | Premature/missed warning, wrong cutoff, or overstated spend | Integer cents; ceil each charge/ledger entry independently before summation; warning uses 80% elapsed or trusted accrued + attributable in-flight spend, never reservation alone; deterministic tariff fixtures | P0-04, P0-07, AC-14, AC-23, AC-29, INV-11 |
| In-memory process loss is mistaken for continuity | Fabricated session, stale authority, or false settlement | Process loss ends session safely; recovery returns truthful non-recoverable result; tests cover safe process-loss behavior | P0-04, P0-08, AC-04, AC-17, AC-30 |
| Raw media, transcripts, capabilities, secrets, or cookies leak into logs/storage | Privacy, security, and fairness breach | No raw-media persistence schema; allowlist-only `AllowedLogEvent`; prohibited-field guard; capability/cookie hash-only server storage; no-store responses; tests across lifecycle, relay, evaluation | P0-06, P0-10, AC-12, AC-22, AC-25, INV-09 |
| Evidence or evaluation admits protected/unsupported signals | Unfair report or ungrounded claim | Typed source-specific evidence; visual evidence requires transmission proof and cannot encode appearance attributes; same-session validation; `FairnessGuard`; optional-context absence stated as limitation; invalid-input tests | P0-09, AC-10, AC-11, AC-24, AC-31, INV-10 |
| Tailwind scanning or duplicated `provider_blocked` notice | Styled states missing or setup notice duplicated | `tailwind.config.ts` contains required globs with unit test; SetupView is the sole renderer of `provider_blocked`; integration asserts exactly one occurrence | P0-13, AC-35 |
| Merge artifacts imply live validation succeeded | Operator makes decision on false evidence | Merge commits only dry-run/non-dry-run probes, pending schema/template/example, runbook/checklist; live success exists only in later committed outcome record | P0-12, AC-20, AC-28, AC-32, INV-12 |
| Total product cost exceeds `$25` or a feature session exceeds remaining balance | Unauthorized spend or incomplete delivery | Each feature session sub-envelope ≤ `$10` and ≤ remaining balance; no automatic dispatch; park/escalate if bound cannot be enforced | Budget and authorization |
| Clean-room boundary violated | Product behavior contaminated by forbidden context | Every feature ticket repeats clean-room rule; only assigned ticket and epic are product inputs; shared tooling only for integration | Clean-room declaration |

## Build Order Rationale

The build order is a **contract-first diamond** and must be preserved as dependency edges by decomposition:

1. **F0 — Foundation and Contract Kernel.**  
   **Dependencies:** none.  
   **Why first:** Every parallel lane consumes shared enums, envelopes, seam interfaces, and golden fixtures. Starting lanes before the contract kernel merges would force local type declarations and seam drift. F0 is also the first runnable feature and therefore must supply and register passing `build`, `test`, and `lint`, deterministic frozen-lockfile installation, Tailwind scanning configuration, and base layout before any later feature can be gated. F0 must commit external tooling verification before registration. No parallel lane starts until F0 merges to `main`.

2. **A1 — Provider Verification Lane.**  
   **Dependencies:** F0 only.  
   **Why here:** Provider readiness is the first product gate and must be immutable at the contract boundary. A1 can be built against the frozen readiness contract and golden fixtures without needing B1 or C1 implementations.

3. **B1 — Media, Session, Spend, Capability, Relay Lane.**  
   **Dependencies:** F0 only.  
   **Why parallel with A1:** B1 consumes the frozen readiness contract rather than reinterpreting A1 internals; it owns authoritative in-memory session state, capture generations, capabilities, recovery, spend, settlement, and server transport. It must not import or modify A1’s implementation during fan-out. Integration later binds the actual readiness verifier.

4. **C1 — Evaluation, Retention, Observability, UI, Validation Lane.**  
   **Dependencies:** F0 only.  
   **Why parallel with A1 and B1:** C1 consumes frozen session/evidence/state contracts verbatim and owns evidence validity, evaluation, fairness guard, retention, allowlist observability, styled presentational views, and pending live-validation artifacts. Presentational components accept typed props/callbacks; they do not wire final routes or duplicate state notices.

5. **I0 — Vertical Integration.**  
   **Dependencies:** A1, B1, and C1 all merged.  
   **Why last:** Integration is the only place allowed to wire `app/page.tsx` and `components/RehearsalApp.tsx` to all live API routes and lane implementations, eliminate the foundation bootstrap page, enforce single `provider_blocked` rendering, and run real-browser genuine vs synthetic activation tests against `/`. It must not add business behavior or relax any seam.

**Derived dependency edges for decomposition:** `F0 → A1`, `F0 → B1`, `F0 → C1`, `A1 → I0`, `B1 → I0`, `C1 → I0`. No edge may be added from A1 to B1, B1 to C1, or C1 to A1 during fan-out; doing so would break the contract-first diamond and require escalation.

**Budget sequencing consequence.** This order yields five feature sessions: F0, A1, B1, C1, and I0. Each must be provisioned a sub-envelope of at most `$10 USD` and never more than the remaining overall balance. The epic grants no dispatch authority; the feature plan and remaining budget must be presented to the operator for explicit ratification before dispatch.

```verdict
REPORT
```