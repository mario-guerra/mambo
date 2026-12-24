# MAMBO-E-03 Rehearsal v4 — Architecture Specification

- **Document type:** Architecture specification / decomposition input (plan-only stage; no code emitted)
- **Product authority:** `docs/epics/MAMBO-E-03-rehearsal-v4.md` (epic-brief) — binding. The ratified PRD narrative explains intent only.
- **Status:** PROPOSED — architecture only. The epic remains **PROPOSED / NOT AUTHORIZED FOR DISPATCH**. This spec grants no dispatch authority and no run-start authority.
- **Clean-room binding:** implementation, review and validation receive only `(assigned feature ticket, this epic)`. No other product implementation, ticket, report, branch, or evidence may be inspected. Shared repository tooling/configuration may be inspected for integration only and cannot change product behavior.

---

## Executive Summary

**Purpose.** Define the component decomposition, typed contracts, data flows, risks and build order for Rehearsal v4 — a bounded AI interview-rehearsal web application that favors privacy, bounded cost, server authority, deterministic behavior and truthful failure over degraded or implied success.

**Scope — In.**
- Greenfield product rooted at `products/video-call-evaluation-v4/`.
- Single factory-side change: command registration in `config/test-commands.v2.toml`.
- Three capability boundaries preserved with one-way authority:
  1. **Provider verification** (fact records, attestation/deployed-configuration verification, server-time freshness, revocation, support decisions, canonical `capturePermitted` polarity).
  2. **Media, session, relay** (disclosure, browser source generations, authenticated in-memory session state, bounded lifecycle, atomic capabilities, recovery, server provider transport, trusted usage, settlement, participant interview state, evidence handoff metadata).
  3. **Evaluation, retention, observability, validation** (evidence validity, evaluation, report presentation, expiry, redaction, metrics, probes, runbook, checklist, pending live-evidence artifacts).

**Scope — Out.** Everything outside the product root and the single registration line; edits to existing product directories; external session databases; external telemetry vendors; report export/sharing; recording or retaining raw media; background capture; biometric/emotion inference; hiring decisions; production deployment; issuing credentials/attestations; configuring a provider project; executing live probes or committing completed live outcomes at merge; weakening privacy, lifecycle, fairness, cost, or evidence behavior.

**Ownership.** Product authority: pinned epic. Architecture: this spec. Delivery budget authority: operator (see Risks — prior-spend reconciliation is an operator gate before dispatch).

**Status.** Decomposition-ready. Every generated feature ticket must cite epic AC IDs, own concrete tests, state exact deliverable paths, list dependencies and permitted dependency categories, and repeat the clean-room rule.

---

## Requirements

### Functional (traceable to epic ACs)

| ID | Requirement | AC refs |
|---|---|---|
| F-01 | No browser permission request, capture API call, or live track exists unless a server-issued readiness decision is `supported`, fresh, bound, non-revoked, and covers selected duration + 5-minute settlement grace; 5-minute future skew and 24-hour max age enforced against server time. | AC-01, AC-27 |
| F-02 | Disclosure precedes enabled capture controls; microphone required, camera/screen independently optional; capture begins only from a genuine enabled participant action; synthetic activation rejected in a real browser. | AC-02 |
| F-03 | Each acquisition captures the current authorization generation; after resolution one atomic revalidation stops all returned tracks if generation, readiness, session authority, selection, or phase changed. Stale tracks never active/rendered/sampled/relay-eligible. Snapshots reconcile within 15 s and stop invalid tracks before further relay input. | AC-03, AC-26 |
| F-04 | In-memory server repository is the sole active-session authority; durations exactly 5/10/15 min (default 10); spend caps exactly $1–$5 (default $3); every participant-facing amount rendered in dollars; admission reserves exactly the selected dollars; all terminal authority changes stop capture and relay. | AC-04, AC-29 |
| F-05 | Every accepted lifecycle mutation atomically consumes a single-use hashed capability, stores only its hash, applies the mutation, issues one successor; reuse/cross-session/expiry/revocation/malformed fail closed. | AC-05, AC-17 |
| F-06 | Recovery is read-only, non-consuming, rate-limited, session-bound, authenticated by a `Secure; HttpOnly; SameSite` recovery cookie; returns authoritative phase and current capability-chain head; handles lost acknowledgements without mutation replay. | AC-06, AC-30 |
| F-07 | Provider transport is server-owned; browser receives no reusable provider authority; production can select only the production adapter; deterministic tests use an explicit non-production adapter and exercise production request construction against mocked transport. | AC-07, AC-22 |
| F-08 | Only server-observed supported provider usage settles spend; tariff-dated modality ledger entries accept only supported usage; each charge rounds upward to integer cents independently; missing/malformed/unsupported/unattributable usage leaves reservation unsettled and blocks evaluation; settlement or explicit release plus a current successor precede evaluation. Unsettled usage is terminal: phase `unsettled`, settlement state `blocked_unsettled`, no in-product resolution or evaluation; participant may only leave and start a new rehearsal; operator escalation is out-of-band. | AC-08, AC-23 |
| F-09 | Nominal accepted-end path reaches settlement or release → evaluation authorization → completed report when processing succeeds and authority remains valid; tests reject invalid prerequisites and never label completion without required transitions. | AC-09, AC-34 |
| F-10 | Every substantive report item links ≥1 valid same-session evidence ID and has an allowed kind (observation, coaching item, next action); report contains strengths, opportunities, next actions, limitations, evidence links, fairness boundary, rehearsal-only disclaimer. | AC-10, AC-24, AC-31 |
| F-11 | Evaluation rejects protected dimensions, identity proxies, appearance/accent judgments, socioeconomic signals, and absence of optional visual context. | AC-11 |
| F-12 | Raw audio, video, screen content, sampled frames, and relay buffers have no persistence schema, storage path, or structured-log path. | AC-12 |
| F-13 | Reports and evidence expire ≤24 h after creation; redacted operational/usage/reservation/settlement/audit records expire ≤90 days; retrieval and retry do not extend expiry; expiry jobs deterministic and retry-safe. | AC-13 |
| F-14 | Warning begins at 80 % elapsed duration or 80 % of trusted accrued + attributable in-flight spend, never reservation alone; cutoff at selected duration or trusted spend cap; cutoff revokes relay authority, stops capture, enters safe end, exposes settlement state. | AC-14 |
| F-15 | First runnable feature supplies passing `build`, `test`, `lint` plus deterministic dependency installation and registers them at `config/test-commands.v2.toml`; subsequent runnable features gated by registered commands; checks exercise real routes/components/domain/production-adapter construction/failure polarity. | AC-15, AC-19, AC-33 |
| F-16 | Post-merge validation boundary: dry-run probes (mocked boundaries), non-dry-run probes failing before network/capture when config is absent, runbook, checklist, strict JSON Schema for live outcomes, pending template + conforming pending example, positive/negative schema validation commands; no live-success claim at merge. | AC-20, AC-28, AC-32 |
| F-17 | Distinct truthful states with only valid next actions for permission denial, unavailable devices, provider block, revocation, expiry, connection loss, cutoff, unsettled usage, recovery rejection, evaluation failure, expired report; accessible state announcements through setup, active, warning, cutoff, safe end, recovery, retry, report, expiry. | AC-21 |
| F-18 | Dated primary-source provider facts (source links, access dates) recorded under product `docs/`; unsupported/unverifiable capability disabled; conflicts escalate. | AC-27 |
| F-19 | Structured logs allowlist-only with prohibited-field guards; required metrics collected and tested across lifecycle, relay, evaluation. | AC-25 |
| F-20 | Evaluation supports at most two participant-requested retries; excess retry blocked; retry does not extend any expiry. | AC-18 |
| F-21 | Deterministic browser tests cover genuine and synthetic activation plus each asynchronous invalidation class with delayed resolution. | AC-16 |

### Non-Functional (measurable, testable)

| ID | Target |
|---|---|
| N-01 | Snapshot reconciliation cadence ≤15 s; a client with a snapshot older than 15 s must stop relay input and invalid tracks before the next envelope. |
| N-02 | Zero media API invocations before `capturePermitted === true` — asserted by call-spy tests over the capture adapter (tolerance: 0). |
| N-03 | Readiness verification is in-process and deterministic: p95 ≤100 ms against local fact records (no network). |
| N-04 | Bounded request shapes: audio envelope ≤64 KiB and ≤1 s; visual envelope ≤256 KiB and ≥10 s sampling interval, ≤6/min/session; JSON bodies ≤32 KiB. |
| N-05 | Rate limits (per client/session, server-enforced, testable): readiness check 30/min/IP; session create 6/min/IP; lifecycle mutation 30/min/session; recovery 10/min/session; snapshot 12/min/session; report/evidence retrieval 30/min/session; relay envelopes 100/s/session (excess rejected, counted). Client-IP limits use a server-owned key resolver: socket peer by default; configured trusted-proxy hops only behind known proxies; untrusted `X-Forwarded-For` ignored; an absent deterministic key fails closed to socket peer; tests inject the resolver for stable keys. |
| N-06 | Client bundle contains zero provider secrets, reusable provider authority, capability values, recovery values, cookies, or attestation signatures — asserted by bundle scan test (0 hits). |
| N-07 | Expiry is deterministic under an injected clock: report/evidence ≤24 h, operational records ≤90 d; sweep interval ≤60 s in tests; retrieval and retry never extend `expiresAt`. |
| N-08 | Real-browser Playwright activation suite runs headless in CI without credentials or physical hardware using Playwright's managed browser with fake media devices/streams, ≤120 s wall time. |
| N-09 | Prohibited-field logging guard rejects every enumerated prohibited field with 0 leaks across route, relay and evaluation test matrices. |
| N-10 | Settlement latency (ending→settlement decision) p95 ≤30 s in tests with deterministic clock; stuck reservation flagged after 60 s with zero trusted usage beyond deadline. |

---

## Visual Overviews

### C4 Context

```
┌────────────────────────────┐          ┌───────────────────────────────────────┐
│ Participant (web browser)  │          │  Rehearsal v4 System                  │
│ mic (required), optional   │──HTTPS──▶│  (Next.js app, single long-lived      │
│ camera/screen, assistive   │◀─ JSON ──│   Node process, in-memory authority)  │
│ technology, real user      │  + relay │                                       │
│ gestures                   │ envelopes│                                       │
└────────────────────────────┘          └───────┬───────────────────┬───────────┘
                                                │ (server-owned     │ none at merge;
                                                │  transport, TLS)  │ operator action
                                                ▼                   ▼ (post-merge)
                                    ┌───────────────────┐   ┌───────────────────┐
                                    │ Interview provider│   │ Operator runbook  │
                                    │ (external; facts  │   │ + live-validation │
                                    │  verified by C1)  │   │ tooling (C15)     │
                                    └───────────────────┘   └───────────────────┘
```

### Component Diagram (arrow labels: `S`=sync, `A`=async/projected)

```
 Capability A — Provider verification          Capability B — Media, session, relay
 ┌───────────────────────────────────┐         ┌────────────────────────────────────────────┐
 │ ┌───────────────┐  ┌────────────┐ │         │ ┌────────────────┐  ┌────────────────────┐ │
 │ │ C1 Facts &    │─S▶│ C2 Readi-  │ │         │ │ C4 Session repo│◀S│ C5 Capability chain│ │
 │ │ Tariff reg.   │  │ ness verif.│ │         │ │ & lifecycle    │  │ & recovery auth    │ │
 │ └───────────────┘  └─────┬──────┘ │         │ └───┬─────────┬──┘  └─────────┬──────────┘ │
 │                          │ S      │         │     │ S       │ S             │ S          │
 │                    ┌─────▼──────┐ │         │ ┌───▼────────┐│ ┌─────────────▼─────────┐ │
 │                    │ C3 Readi-  │◀┼─────────┼─┤ C7 Lifecyc.│◀┤ C8 Relay acceptance & │ │
 │                    │ ness API   │ │ readiness│ │ API surface│ │ server provider       │ │
 │                    └────────────┘ │ decision │ └───┬────────┘ │ transport             │ │
 └───────────────────────────────────┘         │     │ S        └──────┬─────────────────┘ │
                                               │ ┌───▼────────┐        │ A usage events    │
                                               │ │ C6 Spend & │◀───────┘ (server-observed)  │
                                               │ │ time auth. │                               │
                                               │ └───┬────────┘                               │
                                               │     │ S limits/settlement                    │
                                               │ ┌───▼────────────┐   ┌───────────────────┐  │
                                               │ │ C10 Setup &    │◀─S│ C9 Browser capture│  │
                                               │ │ interview UI   │  │ & source-gener.   │  │
                                               │ └────────────────┘  └─────────┬─────────┘  │
                                               └───────────────────────────────┼────────────┘
                                                                               │ envelopes
 Capability C — Evaluation, retention, observability, validation               ▼ (to C8)
 ┌──────────────────────────────────────────────────────────────────────────────────────────┐
 │ ┌──────────────────┐  ┌──────────────────┐  ┌──────────────────┐  ┌────────────────────┐ │
 │ │ C11 Observability│◀S│ C12 Evidence     │─S▶│ C13 Evaluation & │─S▶│ C14 Report, retrie- │ │
 │ │ (allowlist log,  │  │ store & validity │  │ report builder   │  │ val, retention,     │ │
 │ │  guards, metrics)│  └────────▲─────────┘  └──────────────────┘  │ expiry              │ │
 │ └──────────────────┘           │ evidence handoff metadata        └─────────┬───────────┘ │
 │ ┌──────────────────────────────────────────────────────────────────────────▼───────────┐ │
 │ │ C15 Validation & live-evidence tooling (dry-run probes, non-dry-run fail-closed,   │ │
 │ │ JSON Schema, pending template/example, runbook, checklist)                         │ │
 │ └─────────────────────────────────────────────────────────────────────────────────────┘ │
 └──────────────────────────────────────────────────────────────────────────────────────────┘
```

### Sequence 1 — Setup & activation with delayed acquisition (failure path)

```
Participant   C10 UI      C3 Readiness   C9 Capture     C7 Lifecycle    C4/C5 Repo+Chain
   │            │              │             │               │                │
   │ select     │─S check(10m)▶│──S verify──▶│               │                │
   │ topic/cap  │              │  (blocked ⇒ controls disabled, reason shown)   │
   │            │◀─decision────│ capturePermitted=true        │                │
   │            │  disclosure rendered before controls         │                │
   │ click "Enable microphone" (isTrusted && enabled)         │                │
   │            │──gen=1────────────────────▶│               │                │
   │            │              │             │ getUserMedia()│                │
   │ (slow prompt: 6 s)         │             │  …pending…    │                │
   │ change camera toggle / readiness revoked / session auth changes            │
   │            │  gen := 2 (any authority change)            │                │
   │            │              │             │ resolve(stream)                │
   │            │              │             │─atomic revalidate(gen==1 &&   │
   │            │              │             │  readiness ok && auth ok &&    │
   │            │              │             │  selected && phase ok)         │
   │            │              │             │  FAIL ⇒ stop() all tracks,     │
   │            │              │             │  discard; never active/visible │
   │            │◀─source=blocked(stale)─────│               │                │
   │            │  valid next action shown   │               │                │
```

### Sequence 2 — Accepted end → settlement → evaluation → report (success + blocked path)

```
C10 UI      C7 Lifecycle API   C4/C5 Repo+Chain   C6 Spend/Time   C8 Relay/Transport   C12/C13 Evidence/Eval
  │               │                    │                 │                │                  │
  │ click End     │                    │                 │                │                  │
  │─S mutate(cap, │                    │                 │                │                  │
  │  action=end)─▶│─S consume+mutate──▶│  phase=ending   │                │                  │
  │               │  store hash, issue  │─S revoke relay/auth gen────────▶│  stop relay      │
  │               │  successor          │                 │                │  flush usage     │
  │◀─successor────│                    │                 │◀─usage events──│                  │
  │               │                    │  phase=settling │                │                  │
  │               │                    │◀─ledger entries─│  (round up per charge to cents)  │
  │               │                    │  settlement: settled | released | blocked_unsettled
  │ request eval  │                    │                 │                │                  │
  │─S mutate(cap, │                    │                 │                │                  │
  │  eval)───────▶│─S consume+mutate──▶│  requires settled|released + current successor      │
  │               │                    │  else ⇒ 409 EVALUATION_PREREQ_UNSETTLED /          │
  │               │                    │          EVALUATION_SUCCESSION_REQUIRED              │
  │               │                    │  phase=evaluating ──S evidence validity──▶│ validate │
  │               │                    │                 │                │  build report (retry≤2)
  │               │                    │  phase=report_ready | evaluation_failed             │
  │◀─report view──│                    │                 │                │                  │
  │  evidence links navigable; expiry ≤24h; retry does not extend expiry                     │
```

### Sequence 3 — Ambiguous acknowledgement → non-consuming recovery

```
C10 UI                     C7 Lifecycle API                  C4/C5 Repo+Chain
  │   submit mutate(cap, end)         │                              │
  │───────────────S──────────────────▶│──consume hash, mutate───────▶│
  │        (response lost)            │  issue successor (head)       │
  │                                   │                               │
  │  DO NOT resend mutation           │                               │
  │  POST recovery (cookie only)      │                               │
  │───────────────S──────────────────▶│──read-only lookup────────────▶│
  │◀──{phase, headCapability}─────────│  rate-limited, non-consuming  │
  │                                   │                               │
  │  failure paths:                   │                               │
  │  • cookie invalid/expired  ⇒ 401 RECOVERY_AUTH_INVALID            │
  │  • limit exceeded          ⇒ 429 RECOVERY_RATE_LIMITED            │
  │  • process loss            ⇒ 404/410 SESSION_LOST (no continuity) │
  │  • resubmitted consumed cap⇒ 409 CAPABILITY_CONSUMED (fail closed)│
```

---

## Component Boundaries

**Boundary rule (binding):** each capability owns the authority it produces; consumers may not reinterpret producer state. Readiness polarity belongs to C2/C3; relay/session authority to C4–C8; report meaning/evidence validity to C12–C14. Any seam change that gives a consumer reinterpretation authority requires escalation.

| ID | Component | Responsibility (owns) | Key typed interfaces | Depends on | State strategy |
|---|---|---|---|---|---|
| **C0** | Product scaffold, command registry & shared contract package | Next.js/React/TS/Tailwind/Vitest/Playwright scaffold under product root; `build`/`test`/`lint` scripts + deterministic install; registration at `config/test-commands.v2.toml`; shared domain enums, error codes, envelope types, allowlisted log-event type, typed metric-name/unit/label vocabulary, and typed no-op log seam restricted to allowlist fields | `verify + test-commands.v2.toml`, `package.json` scripts, `lib/contracts/*` | none | build/test config only |
| **C1** | Provider facts & tariff registry | Dated primary-source fact records (model, transport, auth boundary, usage-event semantics, modality tariffs, attestation/deployed-config facts, revocation, privacy posture, retention controls, unsupported claims); typed accessors; tariff-dated modality rates | `ProviderFactRecord`, `TariffEntry {tariffId, modality, unit, tariffDecimal, effectiveFrom, sourceRef}`, `getTariff(modality, at)` | C0 | committed immutable docs + typed constants; no runtime authority over media |
| **C2** | Readiness verifier | Pure predicate evaluation producing the canonical `ReadinessDecision`; owns `capturePermitted` polarity (INV-01). Validates signature, org/project/model/transport binding, privacy posture, support decision, issue time (≤5 min future), age (≤24 h), expiry covering window, remaining freshness ≥ duration + 5 min grace, revocation, malformed input | `evaluateReadiness(input, now, window): ReadinessDecision` | C0, C1 | stateless pure function; revocation set injected |
| **C3** | Readiness API surface | `POST /api/readiness/check`; rate-limited; returns redacted decision only (no attestation body/signature); re-evaluation entry for session-time recheck | `ReadinessDecision` JSON envelope | C2 | stateless |
| **C4** | Session repository & lifecycle machine | In-memory authority for active sessions; phase enum + legal transitions; bounds; reservation; authorization generation counter; relay authorization flag; expiry timestamps; process-epoch identity | `SessionRecord`, `Phase`, `applyMutation(sessionId, mutation)`, `getSnapshot(sessionId)` | C1 (types), C3 (decision shape) | process-local `Map<sessionId, SessionRecord>`; process loss ⇒ `SESSION_LOST` |
| **C5** | Capability chain & recovery authority | Issue opaque high-entropy capabilities; store only hashes of consumed capabilities; hold exactly one head capability in memory for verification + recovery; atomic consume→mutate→successor; single-use, session-bound, expiring, revocable; recovery cookie (`Secure; HttpOnly; SameSite=Strict; Path=/api/sessions/{id}`), read-only, non-consuming, rate-limited | `consume(sessionId, capability): Result<Successor>`, `recover(cookie): RecoveryView`, `rotateForServerTransition(sessionId)` | C4 | consumed-hash set + single head per session, memory only; never logged/persisted |
| **C6** | Spend & time authority | Integer-cent accounting; exact reservation of selected dollars; tariff-dated modality ledger entries; per-charge upward rounding; trusted accrued + attributable in-flight spend; warning at 80 % time or 80 % trusted spend (never reservation); cutoff at duration or trusted spend cap; settlement/release decision; stuck-reservation detection | `reserveCents()`, `applyUsageEvent(event)`, `deriveLimits(now): LimitState`, `settle(): SettlementState` | C1, C4, C5 | ledger entries + counters in session record (memory); redacted operational records handed to C14's durable 90-day journal |
| **C7** | Lifecycle API surface | `POST /api/sessions` (create: fresh readiness, exact reservation, recovery cookie, first capability); `POST /api/sessions/{id}/lifecycle` (consume capability, generic error taxonomy); `POST /api/sessions/{id}/recovery`; `GET /api/sessions/{id}/snapshot` (read-only, no head capability); `GET /api/sessions/{id}/report`, `GET /api/sessions/{id}/evidence/{evidenceId}` delegated to C14 | API envelopes below | C3, C4, C5, C6 | stateless route handlers over process-local repositories |
| **C8** | Relay acceptance & server provider transport | Per-envelope acceptance predicate (active session, matching authorization generation, valid readiness, eligible source, size bounds); bounded visual sampling; buffer clear after send/discard; production transport adapter construction and termination; explicit non-production test adapter; usage event intake from server-observed provider events into C6 | `acceptEnvelope(sessionId, gen, envelope): Result`, `ProviderTransport {start, send, stop, onUsageEvent}` | C2, C3, C4, C6, C1 | ephemeral per-session transport handles; no raw media retained |
| **C9** | Browser capture & source-generation layer | Disclosure gating; genuine activation (`isTrusted` on enabled control); per-source states `not_requested/requesting/active/denied/ended/unavailable/blocked`; generation capture + atomic post-resolution revalidation + stale-track stop; bounded sampling for camera/screen; cleanup on navigation; snapshot reconciliation application (≤15 s staleness ⇒ stop) | `requestSource(kind)`, `SourceState`, `reconcile(snapshot)`, `CaptureAdapter` seam | C2/C3 decision shape, C7 snapshot contract, C8 envelope contract | client-side state machine; no persistent browser storage |
| **C10** | Participant setup & interview UI | Setup view (topic, optional preset, duration 5/10/15 default 10, cap $1–$5 default $3, independent camera/screen choice), disclosure before controls, readiness-block explanation; active view (authoritative elapsed time, trusted spend and cap in dollars, source/connection/warning states, end action); accessible warning announcement; ending/settling/settled/released/blocked surfaces; recovery and blocked next actions | `SourceState`, `LimitState`, `ConnectionState`, `LifecycleSurfaceState` | C9, C7, C6, C3 | view state derived from server snapshots + local capture reality; never invents lifecycle state |
| **C11** | Observability | Allowlist structured logger with prohibited-field guard (rejects raw media, frame bytes, unredacted transcript, topic text, report/evidence text, credentials, signing material, session secrets, capability values or hashes, recovery values, cookies, attestation bodies/signatures, direct identifiers); metrics registry over the C0 metric vocabulary (required metric set) | `log(event: AllowlistedLogEvent)`, `metric(name: MetricName, unit: MetricUnit, labels: AllowlistedMetricLabels)` | C0 seam; wired into C2–C14 | in-process counters/histograms; no external telemetry vendor |
| **C12** | Evidence store & validity | Session-scoped evidence records (`statement_summary`, `event`, `visual_observation`); source-specific validity predicates (visual requires current source authorization, actual transmission, availability, session ownership); same-session linkage; 24-hour expiry stamp; invalid-class rejection | `EvidenceRecord`, `validateEvidence(record, session, now)` | C4, C8 handoff metadata, C6 | session-scoped memory store with expiry timestamps; redacted content only |
| **C13** | Evaluation engine & report builder | Evaluation authorization check (settled/released + current successor); ≤2 retries; deterministic report validation (≥1 valid same-session evidence ID per item; allowed kinds; strengths/opportunities/next actions/limitations/fairness boundary/rehearsal-only disclaimer); protected-dimension and optional-absence rejection | `requestEvaluation(sessionId, capability)`, `Report`, `ReportItem`, `validateReport(report, evidence)` | C5, C6, C12, C8 (server transport for generation), C11 | evaluation state + report record in session store; report expiry ≤24 h |
| **C14** | Report retrieval, retention & expiry | Session-bound report/evidence retrieval (no expiry extension); 24-hour report/evidence expiry and 90-day redacted operational-record expiry over a deployment-local append-only allowlist-schema journal that survives process loss; deterministic, retry-safe expiry jobs; expired unavailability | `retrieveReport(sessionId, cookie, now)`, `runExpirySweep(now)` | C12, C13, C4, C11 | 24-hour report/evidence in session memory; 90-day redacted operational records in deployment-local append-only journal (same host, no external DB); expiry timestamps; injected clock; journal compaction idempotent |
| **C15** | Validation & live-evidence tooling | Credential-free dry-run probes (mocked provider/browser boundaries); non-dry-run probes fail before network/capture when config absent; operator runbook + checklist (readiness, attestation renewal/revocation, privacy config, transport, mic, camera, screen, sampling, warning, cutoff, recovery, failure surfaces, settlement, evaluation, retention, doc truthfulness); strict JSON Schema for live outcomes; pending template + conforming pending example; positive/negative validation commands | CLI scripts, `live-outcome.schema.json`, pending template/example, `VALIDATION.md` | C8 adapter seam, C3–C14 surfaces | committed pending artifacts; no live outcomes at merge |

---

## Contracts

All boundaries are typed, versioned (`schema_version`), and error-explicit. No `TBD` fields; unspecified product behavior is escalated, never invented.

### Readiness contract (C2/C3 → consumers)

```ts
type ReadinessRequest = { schema_version: "readiness.v1"; durationMinutes: 5|10|15 };
type ReadinessState = "supported" | "blocked";
type ReadinessReason =
  | "READINESS_SUPPORTED" | "SIG_INVALID" | "BINDING_MISMATCH"
  | "PRIVACY_POSTURE_UNSUPPORTED" | "CAPABILITY_UNSUPPORTED"
  | "ISSUE_TIME_FUTURE_SKEW" | "AGE_EXCEEDS_24H"
  | "EXPIRY_INSUFFICIENT" | "WINDOW_EXCEEDS_REMAINING_FRESHNESS"
  | "REVOKED" | "CONFIG_UNVERIFIABLE" | "MALFORMED_INPUT";
type ReadinessDecision = {
  schema_version: "readiness.v1";
  decisionId: string;                 // opaque; no attestation body/signature
  state: ReadinessState;
  capturePermitted: boolean;          // true iff state === "supported" and all predicates pass
  reasonCodes: ReadinessReason[];
  evaluatedAt: string;                // server time
  validUntil: string;                 // server time
  window: { durationMinutes: 5|10|15; settlementGraceMinutes: 5 };
  binding: { org: string; project: string; model: string; transportContract: string };
  providerPosture: { summary: string }; // redacted posture summary
  policyVersion: string;
};
```

**Consumption rule:** consumers treat `capturePermitted` as opaque truth. No component may AND/OR or recompute predicates (INV-01). `capturePermitted === true` is necessary and sufficient to enable capture controls, subject only to independent source selection and lifecycle phase.

### Session & lifecycle API contracts (C7)

| Route | Method | Auth | Capability | Notes |
|---|---|---|---|---|
| `/api/readiness/check` | POST | none, rate-limited | n/a | Returns `ReadinessDecision` only. |
| `/api/sessions` | POST | none, rate-limited | issues first capability | Requires fresh readiness for selected duration + 5-min grace; reserves exactly `capDollars × 100` cents; sets recovery cookie; returns bounds, first capability, recovery view basis. |
| `/api/sessions/{id}/lifecycle` | POST | body capability (session-bound) | **consumed** | One mutation per call; atomic consume → mutate → successor. |
| `/api/sessions/{id}/recovery` | POST | recovery cookie only | never | Read-only, non-consuming, rate-limited; returns `{phase, headCapability, chainEpoch, bounds, limits, settlementState, readinessState, retryCount, expiresAt, allowedNextActions}`. |
| `/api/sessions/{id}/snapshot` | GET | recovery cookie only | none | Read-only reconciliation view; **omits** `headCapability`. |
| `/api/sessions/{id}/relay/envelope` | POST | recovery cookie + session id | none (generation instead) | Audio/visual envelope acceptance predicate. |
| `/api/sessions/{id}/report` | GET | recovery cookie only | none | Session-bound; never extends expiry. |
| `/api/sessions/{id}/evidence/{evidenceId}` | GET | recovery cookie only | none | Returns redacted evidence and validity facts only. |

```ts
type CreateSessionRequest = {
  schema_version: "session.v1";
  durationMinutes: 5|10|15;              // default 10
  spendCapDollars: 1|2|3|4|5;            // default 3
  presetId?: string;                     // optional interview preset
  topic: string;                         // never logged (prohibited field)
  sourceSelection: { camera: boolean; screen: boolean }; // mic required
};
type CreateSessionResponse = {
  schema_version: "session.v1";
  sessionId: string;                     // opaque correlation id
  phase: "admitted";
  bounds: { durationMinutes: 5|10|15; spendCapDollars: 1|2|3|4|5 };
  capability: string;                    // head capability; body only
  capabilityExpiresAt: string;
  readiness: ReadinessDecision;
  limits: LimitView;
};

type LifecycleAction = "start" | "end" | "request_evaluation" | "retry_evaluation";
type LifecycleMutationRequest = {
  schema_version: "session.v1";
  capability: string;                    // single-use; body only; never in URL/logs
  action: LifecycleAction;
  sourceReport?: { microphone: SourceState; camera?: SourceState; screen?: SourceState };
};
type LifecycleMutationResponse = {
  schema_version: "session.v1";
  phase: Phase;
  successor: string | null;              // present on accepted mutation only
  limits: LimitView;
  settlementState: SettlementState;
  allowedNextActions: LifecycleAction[];
};

type Phase =
  | "admitted" | "active" | "ending" | "settling"
  | "settled" | "released" | "unsettled"
  | "evaluating" | "evaluation_failed" | "report_ready"
  | "expired" | "lost";
// participant-rendered "blocked" is a derived surface state carrying a reason code,
// never a silently inferred phase (INV-02, INV-04).

type SettlementState =
  | "none" | "pending" | "settled" | "released" | "blocked_unsettled";

type LimitView = {
  elapsedSeconds: number;                // server clock
  durationSeconds: number;
  trustedSpendDollars: string;           // dollar-rendered, e.g. "$1.42"
  spendCapDollars: string;               // e.g. "$3"
  inFlightAttributableDollars: string;   // server-derived estimate, warning-only
  warning: "none" | "time" | "spend" | "both";
  cutoffReached: boolean;
};
```

**State transition table (C4, authoritative):**

| From | Trigger | To | Authority effects |
|---|---|---|---|
| — | create (fresh readiness) | `admitted` | reserve exact dollars; issue capability; set recovery cookie |
| `admitted` | `start` (capability; fresh readiness; mic-active reported) | `active` | bump authorization generation; relay authorized |
| `admitted`, `active` | `end` (capability) | `ending` | revoke relay + capture authority; stop triggers |
| `active` | cutoff (server: duration or trusted spend cap) | `ending` | revoke relay authority; stop capture; rotate head for post-settlement continuation |
| `active` | readiness invalidated / session-authority loss / terminal relay failure (server) | `ending` | revoke relay + capture authority; rotate head |
| `ending` | provider stop confirmed; usage intake open | `settling` | — |
| `settling` | terminal trusted usage accounted | `settled` | block expiry of settlement; enable evaluation path |
| `settling` | zero supported usage by settlement deadline (30 s) | `released` | release reservation |
| `settling` | partial/malformed/unattributable usage | `unsettled` (terminal escalation phase; `settlementState = blocked_unsettled`) | never auto-settles; no in-product resolution; reservation remains flagged; no evaluation; head revoked; `allowedNextActions = []`; operator escalation out-of-band; only leave/start new session |
| `unsettled` | operational expiry sweep or process loss | `expired` / `lost` | no evaluation or settlement transition; expires as terminal |
| `settled`, `released` | `request_evaluation` (current successor) | `evaluating` | — |
| `evaluating` | success + report validation | `report_ready` | report expires ≤24 h from creation |
| `evaluating` | failure | `evaluation_failed` | `retryCount++`; no report |
| `evaluation_failed` | `retry_evaluation` (retryCount < 2) | `evaluating` | does not extend any expiry |
| `evaluation_failed` | `retry_evaluation` (retryCount === 2) | rejected `EVALUATION_RETRY_EXHAUSTED`; no transition | no further retry; only expiry/process loss |
| any | 24 h report/evidence expiry, or 90 d operational expiry sweep | `expired` (class-specific) | unavailable, non-revivable |
| any | process loss | `lost` (`SESSION_LOST`) | no continuity fabricated |

In `unsettled`, recovery returns `phase = "unsettled"`, `headCapability = null`, and empty `allowedNextActions`; the participant-facing valid next actions are limited to leaving the session and starting a new rehearsal (new readiness + new reservation). Late usage after terminal `unsettled` is not accepted and no mutation reopens settlement.

### Capability & recovery contract (C5)

- Opaque 256-bit-class random token; transmitted only in JSON body (never URL, never cookie, never log).
- Server stores `sha256(capability)` for consumed capabilities only; reuse ⇒ `409 CAPABILITY_CONSUMED`.
- Server holds exactly one head capability per session in memory to verify the next submission and serve recovery; the head is never logged, persisted, or returned by `/snapshot`.
- Consume → mutate → successor is one atomic critical section per session (single-threaded `await`-free section; concurrency tests per AC-17).
- Recovery cookie value: opaque token; server stores hash; `Secure; HttpOnly; SameSite=Strict; Path=/api/sessions/{id}`; `Max-Age` bounded by session lifetime; never logged.
- Recovery never accepts a capability input; submitting one is a malformed request, not a fallback path.
- On terminal `unsettled`, `expired`, or `lost`, the head is revoked and recovery returns `headCapability: null`; no successor is issued.

### Relay envelope & acceptance contract (C8)

```ts
type RelayEnvelope = {
  schema_version: "relay.v1";
  authorizationGeneration: number;       // must equal session.gen
  kind: "audio" | "visual";
  source: "microphone" | "camera" | "screen";
  sequence: number;
  capturedAtServerMonotonicHint?: never; // client clocks never authoritative
  payload: Uint8Array;                   // transient; cleared after send/discard
};
```

**Acceptance predicate (all must hold, else reject with typed error):**
1. session exists, phase `active`, not expired;
2. `authorizationGeneration === session.gen`;
3. current readiness recheck valid and bound to session window;
4. source eligible: `microphone` requires mic `active`; `visual` requires camera/screen `active`, selected, sampled within bounded cadence (≥10 s, ≤6/min), and a transmission-proof hook for C12;
5. size bounds (N-04);
6. buffer cleared after send or discard.

Rejections: `RELAY_GENERATION_STALE`, `RELAY_SESSION_INACTIVE`, `RELAY_READINESS_INVALID`, `RELAY_SOURCE_INELIGIBLE`, `RELAY_ENVELOPE_INVALID` (counted under relay termination metrics).

### Usage, ledger & settlement contract (C6/C8)

```ts
type ProviderUsageEvent = {                  // server-observed only; never client-supplied
  schema_version: "usage.v1";
  providerEventId: string;
  sessionId: string;
  modality: "audio_in" | "audio_out" | "visual_in";
  quantity: number;                          // provider units
  tariffId: string;                          // tariff-dated (C1)
  observedAt: string;                        // server time
};
type LedgerEntry = {
  entryId: string; sessionId: string; modality: string; tariffId: string;
  tariffDate: string; quantity: number;
  chargeCents: number;                       // ceil(quantity × tariff) — rounded up per charge
  sourceEventId: string; createdAt: string;
};
```

Rules: charges rounded upward individually to integer cents before summation; summing fractional entries first is forbidden; unsupported/malformed/unattributable events ⇒ `settlementState` stays pending/blocked; attributable in-flight spend is a server-derived conservative estimate (open provider-observed usage windows × tariff) used **only** for the 80 % warning, never for ledger or settlement; cutoff uses trusted spend only. Partial/malformed/unattributable usage at settlement decision enters terminal `unsettled`; late usage is not accepted and no mutation reopens settlement.

### Evidence & report contract (C12/C13/C14)

```ts
type EvidenceKind = "statement_summary" | "event" | "visual_observation";
type EvidenceRecord = {
  schema_version: "evidence.v1";
  evidenceId: string; sessionId: string; kind: EvidenceKind;
  sourceEventRef: string;
  sourceAuthorizationRef?: string;           // required for visual
  transmissionProofRef?: string;             // required for visual (authorized frame transmitted)
  redactedSummary: string;                   // redacted content only
  createdAt: string; expiresAt: string;      // ≤ createdAt + 24h
};
type ReportItem = {
  itemId: string;
  kind: "observation" | "coaching_item" | "next_action";
  text: string;
  evidenceIds: string[];                     // ≥1 valid same-session evidence id
};
type Report = {
  schema_version: "report.v1";
  reportId: string; sessionId: string;
  createdAt: string; expiresAt: string;      // ≤ createdAt + 24h
  strengths: ReportItem[]; opportunities: ReportItem[]; nextActions: ReportItem[];
  limitations: string[];                     // e.g., "camera/screen not used — limitation, not a negative signal"
  fairnessBoundary: string; rehearsalDisclaimer: string;
  retryCount: number;                        // ≤2
};
```

### Error taxonomy (stable codes, non-entangled with product labels)

`READINESS_BLOCKED`, `CAPABILITY_MALFORMED`, `CAPABILITY_CONSUMED`, `CAPABILITY_EXPIRED`, `CAPABILITY_REVOKED`, `CAPABILITY_CROSS_SESSION`, `CAPABILITY_SUPERSEDED`, `ILLEGAL_TRANSITION`, `SESSION_NOT_FOUND`, `SESSION_EXPIRED`, `SESSION_LOST`, `RECOVERY_AUTH_INVALID`, `RECOVERY_RATE_LIMITED`, `SETTLEMENT_PENDING`, `USAGE_UNSUPPORTED`, `USAGE_MALFORMED`, `USAGE_UNATTRIBUTABLE`, `EVALUATION_PREREQ_UNSETTLED`, `EVALUATION_SUCCESSION_REQUIRED`, `EVALUATION_RETRY_EXHAUSTED`, `EVIDENCE_INVALID {reason: cross_session|malformed|unavailable|unsupported|expired|untransmitted_visual|unauthorized_source}`, `REPORT_EXPIRED`, `RELAY_*`, `RATE_LIMITED`, `MALFORMED_INPUT`.

### Versioning, auth, rate limits

- Envelope `schema_version` per contract (`readiness.v1`, `session.v1`, `relay.v1`, `usage.v1`, `evidence.v1`, `report.v1`); additive-only changes; breaking change = new version + consumer matrix.
- Authority model: single-participant session-bound authority. Readiness check unauthenticated + rate-limited. Lifecycle mutations require the single-use capability in body. Read-only routes require the recovery cookie. No accounts, no RBAC roles, no out-of-band approvals.
- Rate limits per N-05, enforced server-side with deterministic test coverage, including the server-owned client-key resolver and injected test resolver specified there.

---

## Data Model

All active-session state is in process memory (C4). No external database. No raw media entity exists in any schema (AC-12). Redacted 90-day operational records are appended to a deployment-local journal (C14); they are not active-session authority.

| Entity | Cardinality | Key fields | Lifecycle |
|---|---|---|---|
| `ProviderFactRecord` | 0..n versions | facts, source links, access dates, unsupported claims | committed docs; read-only at runtime |
| `TariffEntry` | 0..n per modality/date | tariffId, modality, unit, tariffDecimal, effectiveFrom, sourceRef | immutable; tariff-dated |
| `ReadinessDecision` | 1 per check; 1 ref per session | state, capturePermitted, reasonCodes, validUntil, window, binding, posture | ephemeral; in-memory; re-evaluated on recheck |
| `SessionRecord` | 1 per session | sessionId, phase, bounds, reservationCents, gen, relayAuthorized, settlementState, retryCount, chainEpoch, expiresAt | created at admission; destroyed at expiry/loss; process loss ⇒ `lost` |
| `LedgerEntry` | 0..n per session | modality, tariffId, tariffDate, quantity, chargeCents (ceil) | append-only while settling; retained via C14 90-day redacted journal projection |
| `UsageEvent` | 0..n per session | providerEventId, modality, quantity, tariffId, observedAt | consumed into ledger; not retained raw beyond normalization |
| `EvidenceRecord` | 0..n per session | kind, sourceEventRef, authorization/transmission proofs, redactedSummary, expiresAt ≤+24 h | session-scoped; hard-expired, non-revivable |
| `Report` | 0..1 per session | items, strengths/opportunities/nextActions, limitations, fairnessBoundary, disclaimer, expiresAt ≤+24 h | created once per successful evaluation; replaced only by retry result within retry bound; expires |
| `OperationalRecord` | 0..n per session | redacted lifecycle/usage/reservation/settlement/audit facts | 90-day retention class; stored in deployment-local append-only redacted journal that survives process loss; expired by deterministic sweep; never used to revive a session |
| `ExpiryJobCursor` | 1 per sweep class | lastRunAt, pendingIds | deterministic clock; durable cursor for journal sweep; retry-safe idempotent sweep |

**Relationships.** Session 1—n LedgerEntry, 1—n EvidenceRecord, 1—0..1 Report, 1—n OperationalRecord, 1—1 CapabilityChainHead (memory only). Evidence 1—n ReportItem.evidenceIds (validated same-session, same-retention). LedgerEntry n—1 TariffEntry.

**Lifecycle (CRUD/Archive).** Create at admission with exact reservation; append during session; archive to retention classes on terminal transition; hard expiry by class (24 h vs 90 d); no soft-delete, no revival path; retrieval and retry never mutate `expiresAt`. 90-day redacted operational records are appended to the deployment-local journal; process loss may end active sessions but does not erase the journal.

---

## Security

**Threat model (abbreviated, STRIDE-oriented):**

| Threat | Vector | Control |
|---|---|---|
| Synthetic/programmatic capture | scripted click/dispatchEvent enabling mic | activation requires `isTrusted === true` on an enabled control; capture adapter call-spy test; real-browser genuine-vs-synthetic Playwright suite (AC-02, EB-03) |
| Capture before readiness | UI/code calling `getUserMedia` early | C9 imports only the C2 decision shape; zero-call assertion (N-02); `capturePermitted` polarity single-owner |
| Stale track escape | delayed permission resolution after authority change | generation token captured before API call; atomic post-resolution revalidation; stop-all on any predicate failure; never rendered/sampled/relay-eligible (AC-03, EB-02) |
| Capability replay / theft | duplicate submit, cross-session use, log/URL leakage | single-use consume, hash-only storage, session binding, expiry, body-only transport, prohibited-field log guard; fail-closed errors (AC-05) |
| Session hijack via cookie | XSS / CSRF | `Secure; HttpOnly; SameSite=Strict`, path-scoped to `/api/sessions/{id}`, CSP, no participant text via `innerHTML`; recovery read-only |
| Provider secret exfiltration | client bundle or logs | server-only transport module; no `NEXT_PUBLIC_*` secrets; bundle scan test (N-06, AC-22); logger guard |
| Raw media persistence | accidental schema/log/storage field | no media field in any schema, including the operational journal; transient buffers cleared after send/discard; persistence and logging tests (AC-12, EB-09) |
| Cross-session evidence reuse | evidence ID from another session | same-session linkage validation in C12; rejection codes (AC-10) |
| Unfair inference | model output scoring protected traits | report validator rejects prohibited dimensions, identity proxies, appearance/accent judgments, socioeconomic signals, optional-absence as negative; deterministic tests (AC-11) |
| DoS / cost abuse | oversized envelopes, spam creates | body/envelope caps (N-04), rate limits (N-05), exact per-session reservation |
| Live-probe misuse at merge | probes touching network | non-dry-run probes fail closed before network/capture without valid config; explicit operator action only |

**RBAC/ABAC.** No roles. ABAC predicates: session-bound capability (mutations), session-path recovery cookie (reads), readiness binding (org/project/model/transport) enforced inside C2. Operator authority exists only out-of-band (dispatch authorization, live validation) and is never represented in product APIs.

**Encryption.** Transit: TLS at deployment boundary (termination assumed; all routes HTTPS-only). At rest: no raw media and no external DB, so at-rest scope is in-process memory plus committed redacted records (facts, docs); live runtime credentials (post-merge only) come from environment and are never committed. **Secret management:** none required for merge; capability head and recovery token are process-local ephemeral values, never serialized, logged, or placed in URLs.

**Input validation.** Strict schema validation on every route; reject unknown fields; size caps; server-time only (no client clocks or usage); provenance checks for usage events (server-observed only).

---

## Resilience

- **Fail closed everywhere.** Unsupported/unverifiable provider capability ⇒ `blocked`; no permissive fallback (INV-01, Rollback rule).
- **Provider transport retries:** bounded retry (max 2) with exponential backoff (250 ms base, ×2) + full jitter, per-operation timeout 5 s, total operation budget 15 s. Retry exhaustion ⇒ terminal relay failure ⇒ server-initiated safe end (`ending`), never silent continuation.
- **Circuit breaker (provider transport):** opens after 5 consecutive failures or 50 % failure rate over 20 events (≥10 events); open ⇒ relay disabled, session enters safe end; half-open probe after 30 s only for new sessions.
- **Readiness recheck timeouts:** in-process (≤100 ms); any inability to verify ⇒ invalidated ⇒ revoke capture and relay before further input.
- **Settlement timeout:** 30 s after provider stop confirmation. Zero supported usage ⇒ eligible `released`. Partial/malformed/unattributable usage ⇒ terminal phase `unsettled` with settlement state `blocked_unsettled`, never estimated, blocks evaluation, revokes head, accepts no late usage and offers no in-product resolution; stuck-reservation metric after 60 s; operator escalation path per epic. Participant-facing valid actions are leave or start a new rehearsal; no continuation.
- **Expiry jobs:** deterministic, idempotent, retry-safe (re-scan by `expiresAt ≤ now`) over in-memory 24-hour reports/evidence and the deployment-local append-only 90-day redacted operational journal; failure to run is observable (retention expiry count) and never silently extends retention.
- **Process loss:** in-memory authority dies; recovery returns `SESSION_LOST`; no continuity fabricated; no stuck remote relay authority (provider transport handles are process-scoped). The deployment-local redacted operational journal survives restart for its 90-day expiry sweep; it is never replayed into active-session authority.
- **Concurrency:** per-session critical sections for capability consume; competing mutations lose deterministically (`CAPABILITY_CONSUMED` or `ILLEGAL_TRANSITION`); concurrent recovery is read-only and side-effect free.

---

## Observability

**Structured logging (allowlist-only, C11).** Permitted fields exactly: `event_name`, `session_correlation_id` (opaque), `server_timestamp`, `phase`, `readiness_state`, `source_state` (enum), `limit_state`, `reservation_state`, `settlement_state`, `outcome` (enum), `tariff_id`, `latency_bucket`, `retry_count`, `redacted_failure_class`. Guard rejects any event carrying prohibited fields (raw media, frame bytes, unredacted transcript, topic text, report text, evidence summary text, provider credentials, signing material, session secrets, capability values/hashes, recovery values, cookies, attestation bodies/signatures, direct identifiers). A redaction rejection increments a metric and drops the event.

**Metrics (units and alert thresholds):**

| Metric | Type/unit | Threshold / alert condition |
|---|---|---|
| `readiness_blocks_total{reason}` | counter | any sustained rate >0 with reason `REVOKED`/`CONFIG_UNVERIFIABLE` = investigate |
| `capture_before_readiness_rejections_total` | counter | >0 in any test run or production window = defect |
| `active_sessions_gauge` | gauge (count) | informational; capacity planning |
| `cutoffs_total{trigger=time|spend}` | counter | spend cutoff rate spike = cost anomaly |
| `stale_acquisition_disposals_total{cause}` | counter | informational; nonzero expected under slow prompts |
| `stuck_reservations_total` | counter | >0 pending >60 s = alert + operator runbook |
| `settlement_latency_seconds` | histogram (s) | p95 >30 s = alert |
| `recovery_outcomes_total{outcome}` | counter | `AUTH_INVALID` spike = investigate |
| `relay_terminations_total{cause}` | counter | `generation_stale` sustained = client/authority defect |
| `evaluation_retries_total{result}` | counter | retry exhaustion rate >20 % = provider/model issue |
| `invalid_evidence_total{reason}` | counter | any `cross_session`/`protected_dimension` = defect |
| `redaction_rejections_total` | counter | >0 = block report publication event, investigate |
| `retention_expiries_total{class}` | counter | zero over a sweep interval when due = job failure |

**Tracing.** Local correlation only: opaque session correlation ID + per-request opaque ID; no external telemetry vendor (out of scope). Latency captured as buckets, never raw payloads.

**Alerting.** No external vendor; alert conditions are encoded in the runbook (C15) with thresholds above and a diagnostic surface for operator-driven live validation. Merge-time checks assert metrics and guard behavior deterministically.

---

## Data Flows

Every chain traced producer → transformer → consumer with type-compatibility and non-drop assertions.

1. **Provider authority flow.** C1 facts + deployed config + revocation set → C2 `evaluateReadiness(input, now, window)` → `ReadinessDecision` (typed) → consumers: C3 response (redacted copy), C7 session create (gate + ref stored), C4 snapshots (recheck), C8 relay acceptance (recheck), C9 capture enablement. *No hop recomputes predicates; `capturePermitted` is passed verbatim.*
2. **Capture flow.** Participant genuine action → C10 enabled control → C9 `requestSource(kind)` (captures `gen`) → `CaptureAdapter` → resolve → C9 atomic revalidation over (gen, readiness, session authority, selection, phase) → either `active` track state + C10 render + envelope eligibility, or stop-all + `blocked(stale)`. *No raw media crosses into storage at any hop; envelopes are transient.*
3. **Relay → usage → settle flow.** C9 envelopes → C8 acceptance predicate (session/gen/readiness/source/size) → provider transport (server-owned) → server-observed `ProviderUsageEvent` → C6 normalization into `LedgerEntry` (per-charge ceil to cents) → C6 `LimitView` (warning at 80 % time or trusted accrued+in-flight; cutoff at duration or trusted cap) → C4 transition to `ending`/`settling` → settlement (`settled` | `released` | `blocked_unsettled` → terminal `unsettled`). *Missing/malformed/unsupported/unattributable usage is never dropped silently: it pins settlement to pending/blocked and, at terminal settlement, moves the session to `unsettled` (no evaluation, no in-product resolution).*
4. **Lifecycle & recovery flow.** C10/C9 action → C7 route → C5 consume (hash check) → C4 mutate → C5 successor → response; lost response ⇒ C7 recovery (cookie) → C5 read-only head lookup → phase + head. *Recovery path never enters consume/mutate.*
5. **Evidence → evaluation → report flow.** C8 relay acceptance metadata (transmission proof for visual) + session events (server time, source state) + approved redacted statement summaries → C12 validity-filtered `EvidenceRecord` (expires ≤24 h) → C13 evaluation (requires `settled|released` + current successor; ≤2 retries) → deterministic report validation (every item ≥1 valid same-session evidence ID; allowed kinds; fairness boundary; disclaimer) → C14 retrieval (session-bound, no expiry extension) → hard expiry. *Missing optional visual context is carried as a limitation string, never converted into negative evidence.*
6. **Observability flow.** All C2–C14 events → C11 allowlist logger (guard rejects prohibited fields) → permitted structured events + metric increments; latency bucketed. *No raw media, secret, capability, cookie, or attestation data enters this flow.*

---

## Risks

| # | Risk | Likelihood | Impact | Mitigation / escalation trigger |
|---|---|---|---|---|
| R-01 | **Provider identity is not named in the epic.** C1 must select a provider whose model, transport, attestation/deployed-configuration, usage-event semantics, tariffs, revocation and privacy posture satisfy the epic — from primary sources, clean-room. | High | High | Front-load C1 (build order #2). If no provider satisfies requirements (or sources cannot verify required capability), park per epic Rollback section and escalate with exact conflict, affected IDs, and safe parked state. Do not weaken requirements. |
| R-02 | **In-memory authority vs hosting model.** Next.js on serverless/edge would not preserve a process-local repository or capability head. | Medium | High | Explicit deployment constraint: single long-lived Node process with a persistent deployment-local volume for the 90-day redacted operational journal; active-session authority and capability head remain process-local. Process loss is a defined safe outcome (`SESSION_LOST`); journal survives restart but never revives a session. Ticket tests run against a real server process; no shared external state/database. |
| R-03 | **Recovery head-capability semantics.** Epic wording "returns the authoritative phase and current capability-chain head" could be read as returning an opaque chain identifier rather than a usable capability. A lost successor response otherwise stalls the session. | Medium | Medium | Contract decision recorded here: recovery returns the usable head capability over the cookie-authenticated, rate-limited, read-only channel, while never consuming or reissuing on read. Flag to review; if review reads the epic differently, escalate seam change before C5. Terminal states return `headCapability: null`. |
| R-04 | **Server-initiated transitions (cutoff/invalidation) vs successor issuance.** INV-08 requires the nominal path to remain reachable after cutoff; chain must not dead-end. | Medium | High | C5 `rotateForServerTransition` issues a fresh head at server transitions; client fetches it via recovery (read-only). Dedicated tests: cutoff→settlement→evaluation reachability. |
| R-05 | **Attributable in-flight spend definition.** Provider usage events lag; warning could fire late. | Medium | Medium | In-flight attribution is a conservative server-derived estimate from open provider-observed usage windows × tariff; warning-only; never ledger/settlement; cutoff uses trusted spend only. Tests assert reservation-only never warns. |
| R-06 | **Fastest path to a passing "runnable" feature may tempt weakening checks** (deleting tests, synthetic success, estimating usage). | Low | Critical | Epic prohibition restated; lint-level check-command registration; review checklist flags test/behavior weakening. |
| R-07 | **Real-browser genuine vs synthetic activation is environment-sensitive** (Playwright input trust). | Medium | Medium | Explicit contract: activation requires `isTrusted` + enabled control; capture adapter seam + call-spy; Playwright suite with real user-gesture path and page-context synthetic rejection. |
| R-08 | **Logging guard retrofitting.** Early routes could emit non-allowlisted logs before C11 lands. | Medium | Medium | C0 ships the typed log seam restricted to allowlisted keys (compile-time) as a no-op; C11 implements enforcement + counters and wires tests across earlier routes. |
| R-09 | **Budget reconciliation gate.** Prior v4 spend cannot be reconciled from inputs; conservative deduction from $140 required; each session ≤$75; operator must ratify plan and remaining budget. | High | High | Explicit escalation gate before dispatch (see Open Questions). Architecture is budget-neutral; estimates below are planning inputs only. |
| R-10 | **Rate/boundary limits (N-04/N-05) are engineering choices not fixed by the epic.** | Medium | Low | Values are explicit, tested, and adjustable without contract change; document in feature tickets. |
| R-11 | **Evaluation generation path.** Evaluation requires server transport (model) but merge tests must run credential-free. | Medium | Medium | C8 production adapter exercised with mocked transport; C13 tested with deterministic stubbed generation for retry/failure/validation semantics; live outcomes pending only (C15). |
| R-12 | **Dependency policy pressure** (WebSocket/provider-protocol package only if verified transport requires). | Medium | Medium | C1 records whether verified transport requires WS; if so, that is the only permitted addition; otherwise HTTP envelope transport with streaming-friendly framing. Any other dependency = escalate. |

---

## Build Order Rationale

**Explicit build order (component IDs equal build order):**

`C0 → C1 → C2 → C3 → C4 → C5 → C6 → C7 → C8 → C9 → C10 → C11 → C12 → C13 → C14 → C15`

| # | Component | Depends on (direct) | Why it must come here |
|---|---|---|---|
| 1 | C0 Scaffold, registry, shared contracts | — | Nothing is runnable or registrable without it; AC-15 requires first runnable feature to supply and register `build`/`test`/`lint` plus deterministic install. Shared contract types (enums, error codes, envelope shapes) must exist before any component can type-check against another. Playwright and mocked-transport checks register in the first feature where their entrypoint exists (C8/C9 or later). |
| 2 | C1 Provider facts & tariff registry | C0 | Readiness verification and usage accounting both consume dated facts/tariffs; authoring them first front-loads **R-01** (provider selection/verification risk) before any session/relay investment. Fact records are the only permitted basis for enabling provider behavior (AC-27). |
| 3 | C2 Readiness verifier | C0, C1 | Produces the canonical `capturePermitted` polarity that every later component consumes verbatim. Pure, deterministic, exhaustively testable (EB-01, AC-01) without session, media, or transport. |
| 4 | C3 Readiness API surface | C2 | First runnable product route; lets setup gating be exercised end-to-end and defines the redacted decision envelope before session creation binds to it. |
| 5 | C4 Session repo & lifecycle machine | C1 (types), C3 shape | Active-session authority (in-memory) is the substrate for capability chain, accounting, relay, and evaluation eligibility; phase enum and transitions must be committed before mutations exist. |
| 6 | C5 Capability chain & recovery authority | C4 | Atomic consume/successor and read-only recovery are the only legal path to mutate C4 state; recovery semantics (R-03/R-04) must be settled here before routes expose mutations. |
| 7 | C6 Spend & time authority | C1 (tariffs), C4, C5 (server rotation on cutoff) | Reservation is created at admission and warning/cutoff/settlement are lifecycle drivers; it must exist before the lifecycle API can expose correct bounds, and its cutoff transition needs C5 rotation. Tariff-dated ceil-per-charge accounting is the invariant source for AC-14/AC-23. |
| 8 | C7 Lifecycle API surface | C3, C4, C5, C6 | Routes are thin envelopes over committed domain authority; exposing them only after C4–C6 means no mutable surface exists before state, capability, and accounting rules are tested. |
| 9 | C8 Relay acceptance & provider transport | C2/C3, C4, C6, C1 | The acceptance predicate (generation, readiness, source eligibility) constrains what the browser layer may emit; committing the server-side contract first lets the browser implement against a tested boundary. Mocked production-transport tests register here (P0-11). |
| 10 | C9 Browser capture & source-generation layer | C2/C3, C7, C8 | Needs the readiness decision shape, the snapshot/lifecycle contracts, and the envelope contract to implement generation-bound acquisition, stale disposal, and reconciliation (≤15 s). Real-browser activation suite registers here. |
| 11 | C10 Participant setup & interview UI | C9, C7, C6, C3 | Views can only render truthful compounding state (readiness, source states, dollars, warning, lifecycle) once the state producers exist; disclosure ordering and accessible warnings need the capture layer's real states. |
| 12 | C11 Observability | C0 seam; wires C2–C10 | Allowlist guard and metric names must be enforced against routes that already exist so tests cover lifecycle/relay/evaluation comprehensively (AC-25) rather than retrofitting unverified events. The compile-time log seam from C0 prevents untyped logging in the meantime (R-08). |
| 13 | C12 Evidence store & validity | C4, C8 metadata, C6 | Evidence validity depends on relay transmission proofs and source authorization produced by C8 and session state from C4; building it after relay means visual evidence rules are testable against real acceptance metadata. |
| 14 | C13 Evaluation engine & report builder | C5, C6, C8, C12 | Evaluation prerequisites (settlement/release + current successor), evidence validity, and server transport all exist; retry semantics (≤2) and report validation can be tested against committed contracts, including nominal completion (INV-08). |
| 15 | C14 Report retrieval, retention & expiry | C12, C13, C4, C11 | Retrieval and expiry are only meaningful over committed reports/evidence; deterministic clock-based expiry tests (24 h / 90 d), including deployment-local redacted journal survival across restart, close the data-minimization story (AC-13). |
| 16 | C15 Validation & live-evidence tooling | Runnable routes + adapter seams (C3–C14) | Dry-run probes, non-dry-run fail-closed probes, JSON Schema, pending template/example, runbook, and checklist must exercise the finished surfaces; it is the final merge artifact proving truthful live status without live execution (P0-12, AC-20/28/32). |

**Dependency edges (for decomposition).** Linear edges `C(i) → C(i+1)` above, plus the explicit direct edges in the table. There are no back-edges: authority flows strictly A → B → C. `C11` depends on the C0 seam and on the *event surfaces* of C2–C10; `C15` depends on all runnable surfaces and the C8 adapter seam.

**Why not reorder.**
- Putting session/relay before readiness would force consumers to reinterpret or stub `capturePermitted`, violating INV-01 and the one-way authority rule.
- Putting browser capture before relay acceptance would let the client define envelope semantics, inverting server authority (P0-03/P0-06).
- Putting evaluation before evidence/relay would require inventing source or lifecycle state, violating capability-C ownership ("without inventing source or lifecycle state").
- Putting validation tooling earlier would produce pending artifacts before the behavior they validate exists, inviting file-presence assertions (forbidden by AC-33).

**Milestones / suggested feature-session grouping (estimates are planning inputs for operator ratification, not commitments; session ceiling ≤$75, program bound $140).**

| Session | Components | Est. USD range | Confidence |
|---|---|---|---|
| S1 Foundation | C0 | $8–$14 | High |
| S2 Provider verification | C1, C2, C3 | $15–$24 | Medium (R-01 dominates) |
| S3 Session & accounting core | C4, C5, C6, C7 | $22–$32 | Medium |
| S4 Relay & transport | C8 | $10–$16 | Medium |
| S5 Capture & participant views | C9, C10 | $18–$28 | Medium |
| S6 Evidence, evaluation, evaluation surface | C11, C12, C13, C14 | $20–$30 | Medium |
| S7 Validation tooling | C15 | $8–$14 | High |

Arithmetic before prior-spend deduction: low-end sum $101; midpoint sum $129.50; high-end sum $158. The high-end exceeds the $140 bound by $18, and any prior v4 spend reduces the remaining balance further. Therefore R-09 remains an escalation gate; dispatch proceeds only with operator-ratified remaining balance and per-session sub-envelopes that stop before the bound is exceeded. The architecture does not assume midpoint pricing.

---

## Cross-Boundary Impact Analysis

- **External downstream consumers:** none exist. This is greenfield; no iOS, web, worker, or message-bus consumer depends on these contracts today.
- **Internal seams that are treated as cross-boundary contracts** (any change requires consumer tests updated and review):
  - `ReadinessDecision` (C2/C3) → C7, C8, C9, C10 (polarity and binding fields).
  - `session.v1` envelopes (C7) → C9, C10, C12, C13, C14.
  - `relay.v1` envelope + acceptance predicate (C8) → C9, C12 (transmission proofs).
  - `usage.v1`/ledger (C6/C8) → C4 transitions, C10 limits view, C13 gating.
  - `evidence.v1`/`report.v1` (C12/C13) → C14 retrieval/expiry, C15 schema tooling.
  - Allowlisted log event type (C0 seam → C11 enforcement) → every component.
  - Typed metric-name/unit/label vocabulary (C0 seam → C11 metrics registry) → every component.
- **Factory-side change surface:** exactly one non-product line in `config/test-commands.v2.toml`. No other factory contract is touched; shared tooling may be read for integration only.

---

## Open Questions & Escalation Gates

1. **Budget reconciliation gate (must close before dispatch request):** prior v4 spend is not provided in inputs; conservative deduction from $140 is required, and the operator must ratify both the feature plan and remaining budget. If reconciliation or enforcement is impossible, stop and escalate.
2. **Provider selection (R-01):** resolved inside C1 by primary-source verification, not by guessing here. If no provider satisfies the epic's privacy, attestation, usage-event, revocation and transport requirements, park and escalate.
3. **Recovery response payload (R-03):** recorded contract decision (usable head capability on the cookie-only read-only channel); confirm at review or escalate.
4. **Transport binding:** HTTP envelope relay unless C1's verified facts show the provider transport requires a WebSocket/provider-protocol package — the only permitted dependency addition under policy, subject to escalation if outside that single category.
5. **Terminal unsettled settlement (recorded contract decision):** missing/malformed/unsupported/unattributable usage ends in terminal phase `unsettled` / settlement `blocked_unsettled`; no in-product resolution, late usage, or evaluation; operator escalation is out-of-band; participant may leave or start a new rehearsal. If review reads the epic as requiring an in-product resolution, escalate before C4/C6 rather than inventing authority.
6. **Deployment-local operational journal:** 90-day redacted operational records are stored in a deployment-local append-only journal, not an external session database. If the deployment cannot provide a persistent local volume, stop and escalate; do not weaken retention or introduce an external DB.
7. **Nothing in this spec authorizes a run, ticket dispatch, or weakening of any epic requirement.** Any failure to enforce a requirement or lack of test evidence is a park-and-escalate condition per the epic.

```verdict
REPORT
```