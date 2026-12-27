# MAMBO-E-04 — Rehearsal v5 Product Epic

**Status: PROPOSED / NOT AUTHORIZED FOR DISPATCH**

## Clean-room declaration

This epic is the sole product authority for Rehearsal v5. Planning receives only this epic. For implementation, review, and validation, the assigned generated feature ticket and this epic are the only permitted product-information inputs. Every generated feature ticket MUST repeat this clean-room and forbidden-context rule. Every planning, architecture, implementation, review, and validation agent MUST NOT inspect any other product implementation, product ticket, product report, product branch, or product evidence. Agents may inspect shared repository tooling and configuration contracts only as needed to integrate the product, including test-command format, package or workspace conventions, and build infrastructure. Those shared contracts cannot add, remove, reinterpret, or change product behavior.

## Purpose

Rehearsal v5 is an AI interview-rehearsal web application. A participant selects a topic, optionally selects an interview preset, reviews capture and retention disclosures, verifies service readiness, and explicitly activates a required microphone plus optional camera and screen context. An audio interviewer conducts a bounded rehearsal and may use currently authorized visual context for relevant follow-up questions. The participant sees truthful source, time, spend, warning, connection, and lifecycle state; can end safely; receives recovery paths after ambiguous outcomes; and can retry a failed evaluation within a finite limit. The final report links each substantive claim to session evidence and states its fairness limits and rehearsal-only purpose.

The product favors privacy, bounded cost, server authority, deterministic behavior, polished accessible UI, and truthful failure over degraded or implied success.

## Scope and deliverables

This is a greenfield product rooted at:

- `products/video-call-evaluation-v5/`

The only factory-side change permitted is command registration at:

- `config/test-commands.v2.toml`

All application code, tests, participant content, provider fact records, runbooks, validation probes, schemas, examples, and product documentation MUST live under `products/video-call-evaluation-v5/`. No file outside that root and the single registration file may be created, changed, or deleted. Existing product directories are read-only and MUST NOT be inspected or edited. No run may start without separate explicit operator authorization. Feature tickets may be authored only by the planning pipeline after that authorization, and the pipeline decides coherent feature sessions.

The first runnable feature MUST provide passing `build`, `test`, and `lint` scripts and register these commands, plus deterministic dependency installation (`pnpm install --frozen-lockfile --ignore-workspace`), in `config/test-commands.v2.toml`. Every runnable feature after that point is gated by the registered commands.

## Product decisions

### Participant and session bounds

- Supported rehearsal durations are 5, 10, or 15 minutes; the default is 10 minutes.
- A participant selects a spend cap in whole dollars from **$1 through $5**; the default is **$3**. Every participant-facing view renders spend and limits in dollars. Session admission reserves exactly the selected dollar amount.
- The server computes and enforces time and spend. Browser clocks and client-supplied usage are never authoritative. Internally, accounting converts dollar limits and charges to integer cents so comparison and rounding are exact; this representation is never participant-facing.
- Warning state begins when either elapsed time reaches 80% of selected duration or trusted accrued plus attributable in-flight spend reaches 80% of the selected cap. Reservation by itself never causes a warning.
- Cutoff occurs when selected duration or trusted spend cap is reached. Cutoff immediately revokes relay authority, stops active capture, enters safe end, and exposes settlement state.
- Every provider charge and every modality ledger entry is represented in integer US cents and rounded upward independently. Summing fractional entries before rounding is forbidden.

### Provider readiness

No media permission request, browser capture API call, or live track may exist until the server returns an explicit supported, fresh, bound, non-revoked readiness decision with `capturePermitted === true`.

The decision validates signature, organization, project, model, transport contract, privacy posture, issue time, expiry, and revocation against server time. It rejects an issue time more than 5 minutes in the future, an attestation age greater than 24 hours, expiry during the requested operating window, binding mismatch, unsupported capability, unverifiable configuration, or malformed input. Remaining freshness MUST cover the selected duration plus a 5-minute settlement grace. Readiness is rechecked during the session; invalidation revokes capture and relay before any further input.

Unsupported or unverifiable provider capabilities are disabled. There is no permissive fallback.

### Media and privacy

The setup view discloses, before controls can capture, the microphone, optional camera, optional screen, provider destination, purpose, transient processing, application retention windows, and separately identified provider data-control posture. Each source has an independent selection and state. Microphone is required for an interview; camera and screen are independently optional.

Only a genuine enabled participant action may initiate capture. Programmatic or synthetic activation is rejected. Camera and screen context uses bounded sampling only while the source is active, selected, fresh, authorized, and session-bound. Raw audio, video, screen content, sampled frames, and relay buffers are transient and MUST NOT persist in browser storage, server storage, reports, evidence records, or structured logs.

Each asynchronous acquisition captures the current authorization generation before invoking the browser API. After resolution, one atomic revalidation confirms the generation is current and that readiness, authenticated session authority, source selection, and lifecycle phase still allow capture. If any check fails, every returned track is stopped immediately. A stale track is never active, never rendered as active, never sampled, and never relay-eligible.

Tracks stop on explicit stop, source end, readiness invalidation, session authorization loss, cutoff, end, relay failure requiring safe end, and navigation cleanup. Authenticated authoritative snapshots reconcile within 15 seconds. Reconciliation stops invalid tracks before any additional relay input.

### Session authority and recovery

The production authority for active session state is a server-owned in-memory session repository. No browser state, provider connection, external database, or operational log may override it. Process loss ends affected sessions safely and yields a truthful non-recoverable-session message; the product MUST NOT fabricate continuity.

Session creation requires fresh readiness, issues visible bounds, creates the exact reservation, and establishes a session-bound recovery authority using a Secure, HttpOnly, SameSite cookie. Every accepted state-changing lifecycle action atomically consumes its submitted single-use capability, stores only its hash, applies the mutation, and issues a successor. Reuse, cross-session use, expiry, revocation, and malformed capabilities are rejected.

Recovery is read-only, non-consuming, rate-limited, session-bound, and authenticated by its own recovery cookie. It returns the authoritative phase and current capability-chain head after a lost response or ambiguous acknowledgement. It never authenticates with a consumed producer capability and never repeats a mutation.

### Provider transport, usage, and settlement

Provider transport is server-owned. The browser receives no provider API key, provider session secret, signing secret, or reusable provider authority. Production can select only the production adapter; deterministic tests use an explicit non-production adapter. Merge tests mock provider transport while exercising production request construction.

Relay accepts audio and visual envelopes only for the active authenticated session and current authorization generation. Visual sampling is bounded and omits disabled, ended, unavailable, expired, stale, unauthorized, or unsent sources. Buffers are cleared after send or discard.

Usage is accepted only from server-observed, supported provider events. It is normalized into modality-specific, tariff-dated ledger entries and rounded upward per charge to integer cents. Missing, malformed, unsupported, or unattributable usage leaves the reservation unsettled and blocks evaluation. End or cutoff transitions through ending and settlement; reservation release or trusted settlement MUST complete before evaluation authorization.

### Evaluation, evidence, and report

Evaluation requires a settled or explicitly released session and a valid current successor capability. Evaluation failure is truthful and supports a finite maximum of two participant-requested retries. Retry does not extend session, evidence, capability, or report expiry.

Evidence is session-scoped and may be:

- an approved redacted statement summary tied to a session event;
- a lifecycle or interview event with server time and source state;
- a transiently derived visual observation tied to proof that an authorized frame was transmitted.

Source-specific validity is mandatory. Visual evidence requires current source authorization, actual transmission, availability, and session ownership. Statement and event evidence use their own validity rules. Cross-session, malformed, unavailable, unsupported, or expired evidence is rejected.

Every substantive report item contains at least one valid same-session evidence identifier and is classified as an observation, coaching item, or next action. The report contains strengths, opportunities, next actions, limitations, evidence links, a fairness boundary, and a rehearsal-only disclaimer. It MUST NOT score or infer protected traits, identity, appearance, accent, disability, health, age, sex, race, ethnicity, religion, socioeconomic background, or camera/screen absence. Missing optional context is stated as a limitation, never a negative signal.

Authorized report retrieval is session-bound and cannot extend capability or retention expiry. Reports and evidence expire no later than 24 hours after creation. Redacted operational, usage, reservation, settlement, and audit records expire no later than 90 days. Expiry jobs are deterministic and retry safely.

### Visual design and participant UI

The participant interface MUST be a cohesive, high-contrast modern light-studio web application styled with Tailwind CSS (zero new UI library dependencies):

- **Tailwind scanning invariant:** `tailwind.config.ts` MUST include `"./app/**/*.{ts,tsx}"`, `"./components/**/*.{ts,tsx}"`, and `"./src/**/*.{ts,tsx}"` in `content` (verified by a unit test), and `app/layout.tsx` MUST import `./globals.css` with clean base body styling (`bg-slate-50 text-slate-900 antialiased`).
- **Palette & surfaces:** Light canvas (`bg-slate-50`), elevated white cards (`bg-white rounded-xl border border-slate-200 shadow-sm p-6`), calm neutral disclosure callouts (`bg-slate-50 border border-slate-200 rounded-xl p-5`), deep slate headings (`text-slate-900`), readable body text (`text-slate-700`), muted secondary text (`text-slate-500`).
- **Typography & numerals:** Clear visual hierarchy with `tabular-nums` on elapsed time, duration, and dollar spend readouts.
- **Interactive controls:** Text inputs with visible border, padding, rounded corners, and `focus-visible:ring-2 focus-visible:ring-indigo-500`; duration (`5`, `10`, `15 minutes`) and spend cap (`$1`–`$5`) radios styled as clean selectable pill/card labels keeping native `<input type="radio">` semantics; indigo primary CTA (`bg-indigo-600 text-white hover:bg-indigo-700 disabled:bg-slate-200 disabled:text-slate-500`); bordered secondary controls (`Recheck readiness`, `Enable microphone/camera/screen`); high-visibility rose end-session button.
- **Semantic states & deduplication:** Distinct rose alert cards for blocked/revoked/expired/denied/unavailable/failed states and amber alert cards for warning/cutoff/connection-lost states. Responsive capture-source cards (`grid gap-4 sm:grid-cols-3`) with per-source status badges. During setup, a `provider_blocked` notice MUST render **exactly once** (never duplicated between the shell and `SetupView`).
- **Real entry point:** `app/page.tsx` MUST render the complete wired participant application (setup → active interview → truthful state surfaces → report) backed by the real API routes; placeholder text is forbidden at program completion.

### Truthful failures and observability

Permission denial, unavailable devices, provider block, revocation, expiry, connection loss, cutoff, unsettled usage, recovery rejection, evaluation failure, and expired report each render a distinct truthful state with only valid next actions. The UI never labels unavailable context as active and never implies that evaluation or live validation succeeded when it did not.

Structured logs are allowlist-only. Permitted fields are event name, opaque session correlation ID, server timestamp, phase, readiness state, source-state enum, limit state, reservation state, settlement state, outcome enum, tariff identifier, latency bucket, retry count, and redacted failure class. Prohibited fields include raw media, frame bytes, unredacted transcript text, participant topic text, report text, evidence summary text, provider credentials, signing material, session secrets, capability values or hashes, recovery values, cookies, attestation bodies or signatures, and direct participant identifiers.

Metrics cover readiness blocks, capture-before-readiness rejections, active sessions, cutoffs, stale-acquisition disposal, stuck reservations, settlement latency, recovery outcomes, relay termination, evaluation retries, invalid evidence, redaction rejection, and retention expiry.

## Participant journeys

### Setup and activation

1. The participant selects topic, optional preset, duration, a spend cap displayed in dollars, camera choice, and screen choice.
2. The product displays capture, destination, provider-posture, and retention disclosures.
3. The server verifies provider readiness for the selected duration plus settlement grace.
4. Only a supported and fresh decision enables source controls.
5. Genuine participant actions activate the required microphone and each selected optional source independently.
6. The product renders each source as not requested, requesting, active, denied, ended, unavailable, or blocked.
7. A session starts only after required microphone activation and fresh server authorization.

### Active interview and safe end

1. The participant hears an audio interviewer and responds by microphone.
2. Authorized optional context may inform follow-up questions; unsent or unavailable context is never represented as seen.
3. The UI shows authoritative elapsed time, duration bound, trusted spend and spend cap in dollars, source state, warning state, connection state, and end action.
4. At 80% time or trusted spend, warning is visible and announced accessibly.
5. Participant end, cutoff, authorization loss, or terminal connection failure stops relay and capture before settlement.
6. The UI displays ending, settling, settled, released, or blocked state without predicting success.

### Recovery, evaluation, and report

1. After an ambiguous acknowledgement, the client uses non-consuming recovery to obtain authoritative phase and chain head; it does not resend the consumed mutation.
2. Evaluation remains unavailable until trusted settlement or explicit release.
3. Evaluation failure explains the state and permits at most two retries while authority and retention remain valid.
4. A completed report presents strengths, opportunities, next actions, limitations, fairness boundary, rehearsal-only status, and navigable evidence links.
5. Expired reports and evidence are unavailable and cannot be revived by retrieval or retry.

## Product architecture, contract-first diamond DAG, and capability ownership

To enable safe parallel execution across up to three concurrent lanes without seam drift, planning MUST structure the DAG as a **contract-first diamond**:

1. **Foundation (serial, before fan-out):**
   - Scaffold + build/test/lint registration (`config/test-commands.v2.toml`, `tailwind.config.ts` covering `./components/**/*.{ts,tsx}`).
   - **Shared compiled contracts (`lib/contracts/index.ts` and golden fixtures `lib/contracts/fixtures.ts`):** owns EVERY cross-lane type, closed enum (`SourceState`, `ConnectionState`, `Phase`, `ReadinessReason`, `ErrorCode`, warning enums), API request/response envelope, exported seam interface, and canonical golden fixture payload. No parallel lane may start until this foundation merges to `main`.
2. **Three disjoint parallel capability lanes (fan-out against frozen `lib/contracts/`):**
   - **Lane A — Provider verification capability (`lib/provider-facts/**`, `lib/readiness/**`, `app/api/readiness/**`):** owns fact records, attestation and deployed-configuration verification, server-time freshness, revocation, support decisions, and canonical capture-permission polarity.
   - **Lane B — Media, session, and relay capability (`lib/capture/**`, `lib/capability/**`, `lib/spend/**`, `lib/session/**`, `lib/relay/**`, `app/api/sessions/**`):** consumes frozen readiness contracts without reinterpretation and owns browser-source generations, authenticated in-memory session state, bounded lifecycle, atomic capabilities, recovery, server provider transport, trusted usage, and settlement.
   - **Lane C — Evaluation, retention, observability, UI views, and validation capability (`lib/evidence/**`, `lib/evaluation/**`, `lib/retention/**`, `lib/observability/**`, `components/setup/**`, `components/interview/**`, `components/states/**`, `scripts/probes/**`):** consumes frozen session/evidence/limit/state contracts verbatim and owns evidence validity, evaluation, report presentation, expiry, redaction, metrics, styled presentational views, probes, runbook, checklist, and pending live-evidence artifacts.
   - Parallel lane tickets MUST have strictly disjoint `Deliverable paths:`, MUST import all shared types and golden fixtures from `lib/contracts/` verbatim, MUST NOT redeclare seam types locally, and MUST NOT modify `lib/contracts/**` during parallel fan-out.
3. **Vertical integration (fan-in, depends on all three lanes):**
   - Wires `app/page.tsx` and `components/RehearsalApp.tsx` to `SetupView`, `InterviewView`, `StateView`, and all live API routes (eliminating any placeholder entry point and asserting single `provider_blocked` rendering), plus real-browser Playwright activation tests against `/`.

Any seam change that gives a consumer authority to reinterpret producer state requires escalation.

## Critical product statements

- **P0-01 — Readiness first:** supported and fresh provider verification completes before any media permission or acquisition.
- **P0-02 — Genuine activation:** capture starts only from genuine participant action and independent source consent.
- **P0-03 — Generation safety:** stale asynchronous acquisitions are stopped and never exposed or relayed.
- **P0-04 — Bounded authority:** server time, duration, spend, cutoff, and the in-memory repository govern the session.
- **P0-05 — Atomic lifecycle:** each accepted mutation consumes one capability and issues one successor; recovery is non-consuming.
- **P0-06 — Server transport:** reusable provider authority never reaches browser code, storage, or logs.
- **P0-07 — Trusted settlement:** only server-observed supported usage can settle spend, and settlement or release precedes evaluation.
- **P0-08 — Safe completion:** every end condition stops capture and relay before settlement and exposes truthful state.
- **P0-09 — Grounded fairness:** every substantive report item links valid same-session evidence and excludes prohibited dimensions.
- **P0-10 — Data minimization:** raw media never persists; evidence, reports, and operational records expire on schedule.
- **P0-11 — Deterministic merge:** runnable code, deterministic tests, real-browser activation coverage, and mocked production transport pass without live credentials or participant hardware.
- **P0-12 — Truthful live status:** merge delivers validation tooling and pending artifacts, never a claim of live execution.
- **P0-13 — Wired styled product:** `app/page.tsx` renders the fully wired, Tailwind-styled participant UI (with `./components/**/*.{ts,tsx}` scanned and zero duplicate state notices).

## Invariants

- **INV-01:** capture permission is true only when every provider support, binding, signature, privacy, revocation, age, future-skew, expiry, and remaining-freshness predicate passes.
- **INV-02:** disclosure and rendered source state equal the current authorization generation and actual capture state.
- **INV-03:** a stale, unavailable, ended, blocked, or unauthorized source is never active, sampled, rendered as active, or relay-eligible.
- **INV-04:** provider and capture authority cease on end, cutoff, revocation, expiry, session loss, or terminal authorization loss.
- **INV-05:** accepted lifecycle mutations are atomic, single-use, hash-backed, and successor-producing.
- **INV-06:** acknowledgement recovery is read-only and independent of consumed mutation authority.
- **INV-07:** evaluation authorization requires trusted settlement or explicit release and a valid current successor.
- **INV-08:** when processing succeeds and authority remains valid, the nominal accepted-end path reaches settlement or release, evaluation authorization, and a completed report through the required transitions.
- **INV-09:** every accepted report claim uses valid available same-session evidence, and raw media has no persistence path.
- **INV-10:** protected dimensions, identity proxies, and optional visual-source absence never affect evaluation.
- **INV-11:** warning derives from 80% elapsed duration or trusted accrued plus attributable in-flight spend, never reservation alone; charges round upward individually to integer cents.
- **INV-12:** live-validation success exists only when a later committed outcome record says so; merge artifacts remain pending and credential-free.

## Dependency policy

Permitted runtime and build categories are Next.js, React, TypeScript, Tailwind, and Vitest with necessary type and build packages. Permitted development categories are Playwright with its managed browser, deterministic clock or scheduler utilities, and a JSON Schema validator. A WebSocket or provider-protocol package is permitted only when current verified provider transport requires it. No other dependency may be added without escalation and explicit operator approval.

## Provider fact-verification duty

Implementation MUST record current primary-source provider facts, source links, and access dates under `products/video-call-evaluation-v5/docs/`. The record covers supported model and transport, authentication boundary, usage event semantics, modality tariffs, attestation or deployed-configuration facts, revocation, privacy posture, retention controls, and unsupported claims. Unsupported or unverifiable capabilities remain disabled. Conflicts escalate rather than weaken capture, privacy, lifecycle, settlement, or fairness requirements.

No live credentials, signing keys, configured provider project, operator hardware, or operator participation is required for merge.

## Deterministic verification

Tests MUST exercise production routes, components, and domain behavior rather than a disconnected behavioral substitute. External provider transport and browser or device boundaries may be mocked where required for deterministic, credential-free execution. Formal specifications and model checking are not required.

- **Provider readiness:** Test supported readiness and rejection for each invalid signature, binding, privacy posture, support decision, issue time, age, expiry, revocation, requested duration, and settlement-grace condition.
- **Media:** Test disclosure, genuine and synthetic activation, asynchronous acquisition resolution and rejection, selection changes, readiness and session-authority changes, lifecycle changes, source end, sampling, relay, stop, and cleanup.
- **Session lifecycle:** Test creation, accepted mutation, duplicate rejection, end, cutoff, usage receipt, malformed usage, settlement, eligible release, recovery, evaluation authorization, evaluation, failure, retry, completion, revocation, expiry, and process loss.
- **Evidence and evaluation:** Test valid statement, event, and transmitted-visual evidence, and reject malformed, unavailable, cross-session, expired, unsupported, ungrounded, and protected-scoring inputs.
- **UI & wiring:** Test `tailwind.config.ts` content globs include `./components/**/*.{ts,tsx}`, test single `provider_blocked` notice during setup, and test real-browser genuine vs synthetic activation on `/`.

## Post-merge live-validation boundary

Commit under `products/video-call-evaluation-v5/`:

- credential-free dry-run probes using mocked provider and browser boundaries;
- non-dry-run probes that fail before network or capture when any required configuration is absent;
- an operator runbook and checklist;
- a strict JSON Schema for live outcomes;
- a clearly pending template and a conforming pending example;
- positive and negative schema validation commands.

Actual live outcomes are produced later, committed under the product root, and never claimed at merge.

## Acceptance criteria and traceability

Every generated feature ticket MUST cite applicable requirement IDs from this epic, own concrete tests for them, state exact deliverable paths, list dependencies, list permitted dependency categories, and map its criteria back to these acceptance criteria. Every generated feature ticket MUST repeat that its assigned ticket and this epic are its only permitted product-information inputs; implementation and review agents MUST NOT inspect any other product implementation, product ticket, product report, product branch, or product evidence. Planning MUST produce a complete requirement-to-ticket matrix before dispatch is requested.

- **AC-01 [P0-01, INV-01]:** No browser permission or media API invocation occurs unless canonical readiness is supported, fresh, bound, non-revoked, and sufficient for selected duration plus 5-minute settlement grace; 5-minute future skew and 24-hour maximum age are enforced by server time.
- **AC-02 [P0-02, INV-02]:** Disclosure precedes enabled capture controls; microphone, camera, and screen are independent; genuine activation succeeds and synthetic activation is rejected in a real browser.
- **AC-03 [P0-03, INV-03]:** Atomic post-resolution generation checks stop stale tracks, which never become active, visible, sampled, or relay-eligible.
- **AC-04 [P0-04, INV-04]:** The in-memory repository is active-session authority; selected duration and dollar-denominated spend cap are server-enforced; all terminal authority changes stop capture and relay.
- **AC-05 [P0-05, INV-05]:** Each accepted lifecycle mutation atomically consumes one hashed capability and returns one successor; duplicate, malformed, expired, revoked, and cross-session use fail closed.
- **AC-06 [P0-05, INV-06]:** Session-bound cookie recovery is read-only and non-consuming, returns current authoritative phase and chain head, and handles lost acknowledgements without mutation replay.
- **AC-07 [P0-06, INV-04]:** Provider transport and reusable authority remain server-only; production adapter construction is exercised with mocked transport and cannot silently select the test adapter.
- **AC-08 [P0-07, INV-07]:** Only server-observed supported usage settles a session; missing or malformed usage blocks evaluation; settlement or release and a current successor are required.
- **AC-09 [P0-08, INV-08]:** Deterministic tests exercise the production accepted-end route through settling, trusted settlement or eligible release, evaluation authorization, and a completed report when processing succeeds and authority remains valid.
- **AC-10 [P0-09, INV-09]:** Every substantive report item has valid same-session evidence links and an allowed item kind; cross-session, unavailable, malformed, unsupported, and expired evidence is rejected.
- **AC-11 [P0-09, INV-10]:** Evaluation rejects protected dimensions, identity proxies, appearance and accent judgments, socioeconomic signals, and absence of optional visual context.
- **AC-12 [P0-10, INV-09]:** Raw audio, video, screen content, sampled frames, and relay buffers have no persistence schema or structured-log path.
- **AC-13 [P0-10, INV-12]:** Reports and evidence expire within 24 hours; redacted operational records expire within 90 days; retrieval and retry do not extend expiry.
- **AC-14 [P0-04, INV-11]:** Warning begins at 80% elapsed duration or trusted accrued plus attributable in-flight spend, never reservation alone; each charge rounds upward to integer cents before summation.
- **AC-15 [P0-11, INV-01]:** The first runnable feature supplies and registers passing build, test, and lint commands at `config/test-commands.v2.toml`; product tests exercise applicable production behavior.
- **AC-16 [P0-11, INV-02]:** Deterministic browser tests cover genuine and synthetic activation plus each asynchronous invalidation class with delayed resolution.
- **AC-17 [P0-11, INV-05]:** Deterministic concurrency tests cover competing mutations, capability reuse, concurrent recovery, recovery expiry, and safe process-loss behavior.
- **AC-18 [P0-11, INV-07]:** Tests cover stuck reservation, trusted settlement, explicit release, evaluation authorization, two-retry maximum, and blocked excess retry.
- **AC-19 [P0-11, INV-08]:** Deterministic tests exercise provider, media, session lifecycle, and evidence/evaluation behaviors and failure inputs including nominal completion and bounded retry.
- **AC-20 [P0-12, INV-12]:** Dry-run probes pass without credentials or hardware; non-dry-run probes reject missing configuration; pending schema, template, example, runbook, and checklist are committed without live-success claims.
- **AC-21 [P0-08, INV-04]:** Setup, active interview, warning, cutoff, safe end, settlement, recovery, evaluation failure, report, and expiry views render authoritative truthful states and valid next actions.
- **AC-22 [P0-06, INV-03]:** Browser bundles, APIs, persistence, and structured logs expose no provider secret, reusable provider authority, raw media, capability, recovery value, cookie, or attestation signature.
- **AC-23 [P0-07, INV-11]:** Tariff-dated modality ledger entries accept only supported server usage, round each charge upward, include attributable in-flight spend, and drive warning and cutoff.
- **AC-24 [P0-09, INV-08]:** The report contains strengths, opportunities, next actions, limitations, fairness boundary, rehearsal-only disclaimer, and navigable evidence links after nominal completion.
- **AC-25 [P0-10, INV-10]:** Allowlist logging, prohibited-field guards, required metrics, retention classification, and deterministic expiry are tested across lifecycle, relay, and evaluation.
- **AC-26 [P0-03, INV-02]:** Authenticated snapshot reconciliation occurs within 15 seconds and stops invalid tracks before further relay input.
- **AC-27 [P0-01, INV-01]:** Dated primary-source provider facts support enabled behavior; unsupported or unverifiable behavior is disabled and conflicts escalate.
- **AC-28 [P0-12, INV-12]:** Live outcomes can be recorded later using the committed schema and cannot be represented as completed by merge-time artifacts.
- **AC-29 [P0-04, INV-11]:** Supported durations are exactly 5, 10, and 15 minutes; participant-facing spend caps are exactly $1, $2, $3, $4, and $5; defaults are 10 minutes and $3; every participant-facing amount is rendered in dollars; admission reserves exactly the selected dollar amount.
- **AC-30 [P0-08, INV-06]:** Ambiguous acknowledgement recovery never submits a consumed producer capability and never invents client lifecycle state.
- **AC-31 [P0-09, INV-09]:** Evidence tests accept valid statement, event, and transmitted-visual coaching and reject every declared invalid class.
- **AC-32 [P0-10, INV-12]:** Validation documentation distinguishes deterministic merge evidence, pending live work, and later live outcomes without conflation.
- **AC-33 [P0-11, INV-03]:** Registered merge checks exercise actual routes, components, domain behavior, production adapter construction, and participant failure polarity rather than file-presence assertions.
- **AC-34 [P0-07, INV-08]:** Lifecycle tests verify evaluation authorization and report completion reject invalid prerequisites and never label completion without the required transitions.
- **AC-35 [P0-13, INV-02]:** `tailwind.config.ts` scans `./components/**/*.{ts,tsx}`, `app/page.tsx` wires the complete styled participant UI with zero placeholder text, and `provider_blocked` renders exactly once during setup.

The exact epic output path is `docs/epics/MAMBO-E-04-rehearsal-v5.md`. This file and generated feature tickets are the only product-information inputs. The forbidden-context rule in the opening declaration is an acceptance condition for planning, implementation, review, and validation.

## Budget and authorization

- The non-negotiable total Rehearsal v5 cost bound is **$25 USD overall**, covering attributable planning, retries, feature sessions, review, and verification.
- Each feature session starts with a sub-envelope of at most **$10 USD** and never more than the remaining overall balance. All sub-envelopes and concurrent reservations draw from that same balance.
- After planning, present the feature plan and remaining budget to the operator. Explicit operator ratification of both is required before feature dispatch; this epic does not authorize an automatic grant.
- This epic grants no ticket-dispatch authority and no permission to start a run.

## Out of scope

Anything outside `products/video-call-evaluation-v5/` and the narrow command registration is out of scope. Also excluded are edits to existing product directories; external session databases; external telemetry vendors; report export or sharing; recording or retaining raw media; background capture; biometric or emotion inference; hiring decisions; production deployment; issuing credentials or attestations; configuring a provider project; executing live probes at merge; committing completed live outcomes at merge; and weakening privacy, lifecycle, fairness, cost, or evidence behavior to fit provider limitations.

## Rollback, park, and escalation

Fail closed and preserve work when any of these occurs: provider facts cannot verify required capability; a provider conflict would weaken the contract; settlement is ambiguous; a lifecycle capability chain is contradictory; nominal completion is unreachable; a stale media generation could escape; retention or redaction cannot be enforced; a dependency is outside policy; a required path is outside scope; a shared contract demands product behavior; a required behavior or failure case lacks test evidence; a merge check needs live credentials or hardware; the overall $25 bound cannot be enforced or would be exceeded; or the ratified program ceiling would be exceeded.

Do not make tests pass by deleting or weakening tests, removing required behavior, broadening acceptance, substituting synthetic success, estimating unsupported usage, persisting prohibited data, or changing truth labels. Escalation must state the exact conflict, affected IDs, evidence, safe parked state, and decision required. Rollback disables the affected capability and leaves unsupported behavior unavailable; it never creates a permissive fallback.

## Clean-room declaration

This epic is the sole product authority for Rehearsal v5. Planning receives only this epic. For implementation, review, and validation, the assigned generated feature ticket and this epic are the only permitted product-information inputs. Every generated feature ticket MUST repeat this clean-room and forbidden-context rule. Downstream agents MUST NOT inspect any other product implementation, product ticket, product report, product branch, or product evidence. Shared repository tooling and configuration contracts may be inspected only for integration, and they cannot add, remove, reinterpret, or change product behavior.
