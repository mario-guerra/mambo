# MAMBO-E-03 — Rehearsal v4 Product Epic

**Status: PROPOSED / NOT AUTHORIZED FOR DISPATCH**

## Clean-room declaration

This epic is the sole product authority for Rehearsal v4. Planning receives only this epic. For implementation, review, and validation, the assigned generated feature ticket and this epic are the only permitted product-information inputs. Every generated feature ticket MUST repeat this clean-room and forbidden-context rule. Every planning, architecture, implementation, review, and validation agent MUST NOT inspect any other product implementation, product ticket, product report, product branch, or product evidence. Agents may inspect shared repository tooling and configuration contracts only as needed to integrate the product, including test-command format, package or workspace conventions, and build infrastructure. Those shared contracts cannot add, remove, reinterpret, or change product behavior.

## Purpose

Rehearsal v4 is an AI interview-rehearsal web application. A participant selects a topic, optionally selects an interview preset, reviews capture and retention disclosures, verifies service readiness, and explicitly activates a required microphone plus optional camera and screen context. An audio interviewer conducts a bounded rehearsal and may use currently authorized visual context for relevant follow-up questions. The participant sees truthful source, time, spend, warning, connection, and lifecycle state; can end safely; receives recovery paths after ambiguous outcomes; and can retry a failed evaluation within a finite limit. The final report links each substantive claim to session evidence and states its fairness limits and rehearsal-only purpose.

The product favors privacy, bounded cost, server authority, deterministic behavior, and truthful failure over degraded or implied success.

## Scope and deliverables

This is a greenfield product rooted at:

- `products/video-call-evaluation-v4/`

The only factory-side change permitted is command registration at:

- `config/test-commands.v2.toml`

All application code, tests, formal specifications, participant content, provider fact records, runbooks, validation probes, schemas, examples, and product documentation MUST live under `products/video-call-evaluation-v4/`. No file outside that root and the single registration file may be created, changed, or deleted. Existing product directories are read-only and MUST NOT be inspected or edited. No run may start without separate explicit operator authorization. Feature tickets may be authored only by the planning pipeline after that authorization, and the pipeline decides coherent feature sessions.

The first runnable feature MUST provide passing `build`, `test`, and `lint` scripts and register these commands, plus deterministic dependency installation, in the repository command registry. Every runnable feature after that point is gated by the registered commands.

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

## Product architecture and capability ownership

The planner chooses the number and grouping of coherent feature sessions. It MUST preserve these capability boundaries and one-way authority:

1. **Provider verification capability** owns fact records, attestation and deployed-configuration verification, server-time freshness, revocation, support decisions, and canonical capture-permission polarity. It owns no browser media or session lifecycle authority.
2. **Media, session, and relay capability** consumes readiness without reinterpretation and owns disclosure, browser-source generations, authenticated in-memory session state, bounded lifecycle, atomic capabilities, recovery, server provider transport, trusted usage, settlement, participant interview state, and evidence handoff metadata. It does not validate report meaning.
3. **Evaluation, retention, observability, and validation capability** consumes settled session evidence without inventing source or lifecycle state and owns evidence validity, evaluation, report presentation, expiry, redaction, metrics, probes, runbook, checklist, and pending live-evidence artifacts.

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
- **P0-11 — Deterministic merge:** runnable code, formal checks, real-browser activation coverage, and mocked production transport pass without live credentials or participant hardware.
- **P0-12 — Truthful live status:** merge delivers validation tooling and pending artifacts, never a claim of live execution.

## Invariants

- **INV-01:** capture permission is true only when every provider support, binding, signature, privacy, revocation, age, future-skew, expiry, and remaining-freshness predicate passes.
- **INV-02:** disclosure and rendered source state equal the current authorization generation and actual capture state.
- **INV-03:** a stale, unavailable, ended, blocked, or unauthorized source is never active, sampled, rendered as active, or relay-eligible.
- **INV-04:** provider and capture authority cease on end, cutoff, revocation, expiry, session loss, or terminal authorization loss.
- **INV-05:** accepted lifecycle mutations are atomic, single-use, hash-backed, and successor-producing.
- **INV-06:** acknowledgement recovery is read-only and independent of consumed mutation authority.
- **INV-07:** evaluation authorization requires trusted settlement or explicit release and a valid current successor.
- **INV-08:** under declared fairness, the nominal accepted-end path reaches settlement or release, evaluation authorization, and a completed report; each path action executes in model coverage.
- **INV-09:** every accepted report claim uses valid available same-session evidence, and raw media has no persistence path.
- **INV-10:** protected dimensions, identity proxies, and optional visual-source absence never affect evaluation.
- **INV-11:** warning derives from 80% elapsed duration or trusted accrued plus attributable in-flight spend, never reservation alone; charges round upward individually to integer cents.
- **INV-12:** live-validation success exists only when a later committed outcome record says so; merge artifacts remain pending and credential-free.

## Evidence bar intents

- **EB-01:** A blocked, stale, revoked, future-issued, misbound, malformed, unsupported, or insufficiently fresh readiness input cannot cause a permission prompt.
- **EB-02:** Delayed media resolution after each authority change stops returned tracks before activation, rendering, sampling, or relay.
- **EB-03:** A real browser proves genuine enabled activation reaches the production capture adapter and synthetic activation does not.
- **EB-04:** Concurrent mutation, duplicate capability, cross-session capability, lost response, recovery expiry, and process-loss cases produce deterministic safe outcomes.
- **EB-05:** Time and spend warnings and cutoffs use server authority, trusted usage, per-charge upward rounding, and no reservation-only warning.
- **EB-06:** Production adapter construction and termination execute against mocked transport; browser bundles contain no reusable provider authority.
- **EB-07:** Missing or malformed usage remains unsettled and cannot authorize evaluation.
- **EB-08:** Valid and invalid evidence cases prove source-specific rules, same-session linkage, protected-dimension exclusion, and report claim links.
- **EB-09:** Persistence and logging tests prove no raw media path, enforce prohibited-field rejection, and verify 24-hour and 90-day expiry.
- **EB-10:** Dry-run probes and evidence validation pass without credentials or hardware; non-dry-run probes reject incomplete configuration.
- **EB-11:** Every formal action fires, every declared failure input is reachable, and nominal completion is machine-reachable under stated fairness.
- **EB-12:** Participant views remain accessible and truthful through setup, active interview, warning, cutoff, safe end, recovery, evaluation retry, report, and expiry.

## Dependency policy

Permitted runtime and build categories are Next.js, React, TypeScript, Tailwind, and Vitest with necessary type and build packages. Permitted development categories are Playwright with its managed browser, a formal-runner wrapper, deterministic clock or scheduler utilities, and a JSON Schema validator. A WebSocket or provider-protocol package is permitted only when current verified provider transport requires it. No other dependency may be added without escalation and explicit operator approval.

## Provider fact-verification duty

Implementation MUST record current primary-source provider facts, source links, and access dates under `products/video-call-evaluation-v4/docs/`. The record covers supported model and transport, authentication boundary, usage event semantics, modality tariffs, attestation or deployed-configuration facts, revocation, privacy posture, retention controls, and unsupported claims. Unsupported or unverifiable capabilities remain disabled. Conflicts escalate rather than weaken capture, privacy, lifecycle, settlement, or fairness requirements.

No live credentials, signing keys, configured provider project, operator hardware, or operator participation is required for merge.

## Deterministic and formal verification

Commit executable finite-state specifications, checker configurations, action-coverage gates, and deterministic runners for these models:

### Provider gate model

Finite states: `unverified`, `checking`, `permitted`, `blocked`, `revoked`, and `expired`. Inputs include valid and invalid signatures, bindings, privacy posture, support, issue time, age, expiry, revocation, requested duration, and settlement grace. Actions cover verify, reject by each reason, renew, revoke, expire, and request capture. The model proves INV-01 and makes each rejection reachable.

### Media model

Each source uses `notRequested`, `requesting`, `active`, `denied`, `ended`, `unavailable`, and `blocked`, plus finite authorization generations. Actions cover disclose, genuine request, synthetic rejection, async resolve, async reject, selection change, readiness change, session-authority change, lifecycle change, source end, sample, relay, stop, and cleanup. The model proves INV-02 through INV-04 and exercises stale-generation resolution.

### Session lifecycle model

Finite phases: `setup`, `active`, `ending`, `settling`, `settled`, `released`, `evaluationAuthorized`, `evaluating`, `evaluationFailed`, `reportComplete`, and `blocked`. Reservation, trusted spend, capability status, recovery status, and retry count are finite. Actions cover create, mutate, duplicate rejection, end, cutoff, usage receipt, malformed usage, settle, release, recover, authorize evaluation, evaluate, fail, retry, complete, revoke, expire, and process loss.

The retry counter is bounded at two. Stuck reservation and lost-acknowledgement inputs are reachable. The checker MUST prove nominal accepted end to settling to settled or released to evaluation authorization to completed report as temporal reachability under explicit fairness, and action coverage MUST execute every action on that route. In both `AuthorizeEvaluation` and `Complete`, any conditional assignment MUST use the exact structural form `(IF condition THEN valueA ELSE valueB)` before any following `/\` conjunct.

### Evidence and evaluation model

Finite evidence kinds, source-validity states, session-match states, settlement states, protected-dimension flags, report states, retention states, and retry states cover valid statement, event, and transmitted-visual evidence plus malformed, unavailable, cross-session, expired, unsupported, ungrounded, and protected-scoring inputs. Actions cover ingest, reject by each reason, authorize, evaluate, validate report, retrieve, expire, and retry. The model proves INV-07, INV-09, and INV-10.

All model state spaces include invalid and failure inputs. Properties must pass because actions reject those inputs, not because configurations omit them. The product test command invokes every model runner and action-coverage gate.

Deterministic tests include route, component, domain, API-envelope, server-time, rate-limit, concurrency, delayed-resolution, retention, redaction, schema, and failure-polarity behavior. Build, test, lint, formal checks, the real-browser genuine-versus-synthetic activation test, and mocked provider-transport tests are registered from the first runnable feature in which their entrypoint exists; build, test, and lint are registered from the first runnable feature without exception.

## Post-merge live-validation boundary

Commit under `products/video-call-evaluation-v4/`:

- credential-free dry-run probes using mocked provider and browser boundaries;
- non-dry-run probes that fail before network or capture when any required configuration is absent;
- an operator runbook and checklist;
- a strict JSON Schema for live outcomes;
- a clearly pending template and a conforming pending example;
- positive and negative schema validation commands.

The checklist covers readiness, attestation renewal and revocation, provider privacy configuration, realtime transport, microphone, camera, screen, visual sampling, warning, cutoff, recovery, failure surfaces, settlement, evaluation, retention, and product-document truthfulness. The runbook states prerequisites, safe execution, cost controls, cleanup, evidence capture, and defect recording.

Actual live outcomes are produced later, committed under the product root, and never claimed at merge. Non-dry-run execution requires explicit operator action and valid runtime configuration.

## Acceptance criteria and traceability

Every generated feature ticket MUST cite applicable requirement IDs from this epic, own concrete tests for them, state exact deliverable paths, list dependencies, list permitted dependency categories, and map its criteria back to these acceptance criteria. Every generated feature ticket MUST repeat that its assigned ticket and this epic are its only permitted product-information inputs; implementation and review agents MUST NOT inspect any other product implementation, product ticket, product report, product branch, or product evidence. It may permit shared repository tooling and configuration inspection only for integration, without allowing those contracts to change product behavior. Planning MUST produce a complete requirement-to-ticket matrix before dispatch is requested.

- **AC-01 [P0-01, INV-01]:** No browser permission or media API invocation occurs unless canonical readiness is supported, fresh, bound, non-revoked, and sufficient for selected duration plus 5-minute settlement grace; 5-minute future skew and 24-hour maximum age are enforced by server time.
- **AC-02 [P0-02, INV-02]:** Disclosure precedes enabled capture controls; microphone, camera, and screen are independent; genuine activation succeeds and synthetic activation is rejected in a real browser.
- **AC-03 [P0-03, INV-03]:** Atomic post-resolution generation checks stop stale tracks, which never become active, visible, sampled, or relay-eligible.
- **AC-04 [P0-04, INV-04]:** The in-memory repository is active-session authority; selected duration and dollar-denominated spend cap are server-enforced; all terminal authority changes stop capture and relay.
- **AC-05 [P0-05, INV-05]:** Each accepted lifecycle mutation atomically consumes one hashed capability and returns one successor; duplicate, malformed, expired, revoked, and cross-session use fail closed.
- **AC-06 [P0-05, INV-06]:** Session-bound cookie recovery is read-only and non-consuming, returns current authoritative phase and chain head, and handles lost acknowledgements without mutation replay.
- **AC-07 [P0-06, INV-04]:** Provider transport and reusable authority remain server-only; production adapter construction is exercised with mocked transport and cannot silently select the test adapter.
- **AC-08 [P0-07, INV-07]:** Only server-observed supported usage settles a session; missing or malformed usage blocks evaluation; settlement or release and a current successor are required.
- **AC-09 [P0-08, INV-08]:** Formal verification reaches a completed report through accepted end, settling, settlement or release, and evaluation authorization under stated fairness, with every route action covered.
- **AC-10 [P0-09, INV-09]:** Every substantive report item has valid same-session evidence links and an allowed item kind; cross-session, unavailable, malformed, unsupported, and expired evidence is rejected.
- **AC-11 [P0-09, INV-10]:** Evaluation rejects protected dimensions, identity proxies, appearance and accent judgments, socioeconomic signals, and absence of optional visual context.
- **AC-12 [P0-10, INV-09]:** Raw audio, video, screen content, sampled frames, and relay buffers have no persistence schema or structured-log path.
- **AC-13 [P0-10, INV-12]:** Reports and evidence expire within 24 hours; redacted operational records expire within 90 days; retrieval and retry do not extend expiry.
- **AC-14 [P0-04, INV-11]:** Warning begins at 80% elapsed duration or trusted accrued plus attributable in-flight spend, never reservation alone; each charge rounds upward to integer cents before summation.
- **AC-15 [P0-11, INV-01]:** The first runnable feature supplies and registers passing build, test, and lint commands at `config/test-commands.v2.toml`; product tests invoke applicable formal runners.
- **AC-16 [P0-11, INV-02]:** Deterministic browser tests cover genuine and synthetic activation plus each asynchronous invalidation class with delayed resolution.
- **AC-17 [P0-11, INV-05]:** Deterministic concurrency tests cover competing mutations, capability reuse, concurrent recovery, recovery expiry, and safe process-loss behavior.
- **AC-18 [P0-11, INV-07]:** Tests cover stuck reservation, trusted settlement, explicit release, evaluation authorization, two-retry maximum, and blocked excess retry.
- **AC-19 [P0-11, INV-08]:** Every formal model contains finite states, reachable invalid and failure inputs, complete action coverage, nominal completion reachability, and bounded retry where applicable.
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
- **AC-31 [P0-09, INV-09]:** Evidence models accept valid statement, event, and transmitted-visual coaching and reject every declared invalid class.
- **AC-32 [P0-10, INV-12]:** Validation documentation distinguishes deterministic merge evidence, pending live work, and later live outcomes without conflation.
- **AC-33 [P0-11, INV-03]:** Registered merge checks exercise actual routes, components, domain behavior, production adapter construction, and participant failure polarity rather than file-presence assertions.
- **AC-34 [P0-07, INV-08]:** The lifecycle specification uses the required parenthesized conditional structure and machine-checks the complete nominal route rather than labeling completion without transition.

The exact epic output path is `docs/epics/MAMBO-E-03-rehearsal-v4.md`. This file and generated feature tickets are the only product-information inputs. The forbidden-context rule in the opening declaration is an acceptance condition for planning, implementation, review, and validation.

## Budget and authorization

- Initial budget for each feature session: **$75 USD**.
- Non-negotiable hard cost bound for each merged feature: **$140 USD**.
- The program envelope is not authorized by this epic. After planning reveals the feature count, the operator must receive a proposal calculated exactly as `feature_count × $140` and explicitly ratify it before any dispatch.
- A standing automatic grant may never exceed either the $140 per-feature bound or the ratified program ceiling.
- This epic grants no ticket-dispatch authority and no permission to start a run.

## Out of scope

Anything outside `products/video-call-evaluation-v4/` and the narrow command registration is out of scope. Also excluded are edits to existing product directories; external session databases; external telemetry vendors; report export or sharing; recording or retaining raw media; background capture; biometric or emotion inference; hiring decisions; production deployment; issuing credentials or attestations; configuring a provider project; executing live probes at merge; committing completed live outcomes at merge; and weakening privacy, lifecycle, fairness, cost, or evidence behavior to fit provider limitations.

## Rollback, park, and escalation

Fail closed and preserve work when any of these occurs: provider facts cannot verify required capability; a provider conflict would weaken the contract; settlement is ambiguous; a lifecycle capability chain is contradictory; nominal completion is unreachable; a stale media generation could escape; retention or redaction cannot be enforced; a dependency is outside policy; a required path is outside scope; a shared contract demands product behavior; formal coverage omits an action; a merge check needs live credentials or hardware; the $140 feature bound is reached; or the ratified program ceiling would be exceeded.

Do not make tests pass by deleting or weakening tests, removing required behavior, broadening acceptance, substituting synthetic success, estimating unsupported usage, persisting prohibited data, or changing truth labels. Escalation must state the exact conflict, affected IDs, evidence, safe parked state, and decision required. Rollback disables the affected capability and leaves unsupported behavior unavailable; it never creates a permissive fallback.

## Clean-room declaration

This epic is the sole product authority for Rehearsal v4. Planning receives only this epic. For implementation, review, and validation, the assigned generated feature ticket and this epic are the only permitted product-information inputs. Every generated feature ticket MUST repeat this clean-room and forbidden-context rule. Downstream agents MUST NOT inspect any other product implementation, product ticket, product report, product branch, or product evidence. Shared repository tooling and configuration contracts may be inspected only for integration, and they cannot add, remove, reinterpret, or change product behavior.
