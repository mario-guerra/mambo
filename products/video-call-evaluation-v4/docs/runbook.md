# Live-validation runbook — video-call-evaluation-v4 (C15)

**Merge status: PENDING (`status: "pending"`, `result: "not_run"`).** No live
validation has been executed for this merge tree. This runbook specifies the
procedure for a later operator-run live validation; it does not record, assert,
or imply live success. The only evidence of a live-validation outcome is a
later committed `live-outcome.v1` record conforming to
`docs/live-outcome.schema.json`. The current merge-tree pending artifacts are
`docs/live-outcome.pending.template.json` (template) and
`docs/live-outcome.pending.example.json` (conforming pending example).

## 1. Scope and references

This runbook is the operator procedure for a live validation of
`video-call-evaluation-v4`. A live validation is an explicitly authorized,
provider-billed, real-credential and real-hardware run. It is deliberately
**not** part of the merge. At merge, only deterministic, credential-free
evidence and pending artifacts exist.

Read together with:

- `docs/VALIDATION.md` — separates deterministic merge evidence, pending live
  work, and later committed live outcomes so the three are never conflated;
- `docs/checklist.md` — the per-topic pass/fail record the operator fills in
  during the authorized run;
- `docs/live-outcome.schema.json` — the sole record format for a later live
  outcome (schema tag `live-outcome.v1`);
- `docs/live-outcome.pending.template.json` and
  `docs/live-outcome.pending.example.json` — the current merge state, both
  `status: "pending"` and `result: "not_run"`;
- `docs/provider-facts/provider-facts.md` — recorded provider facts, source
  links, access date, disabled capabilities, and escalation conditions;
- `scripts/probes/dry-run.ts` and `scripts/probes/non-dry-run.ts` — the
  committed probe and schema-validation commands;
- `package.json` — the exact command names used below.

## 2. Prerequisites

Confirm every prerequisite before a live run. If any prerequisite is missing or
failing, stop: record the gap as a defect (section 9) and do not start the live
run.

| Prerequisite | Requirement |
| --- | --- |
| Working tree | A clean checkout of the approved revision, with all commands run from the product root `products/video-call-evaluation-v4/`. Record the revision SHA in the run evidence. |
| Toolchain | Node.js `>= 20.9.0` and pnpm `10.34.10`, as declared in `package.json`. Install deterministically with `pnpm install --frozen-lockfile --ignore-workspace`. |
| Deterministic checks | `pnpm run test`, `pnpm run lint`, `pnpm run build`, `pnpm run probe:dry-run`, `pnpm run probe:schema:positive`, and `pnpm run probe:schema:negative` pass on the approved revision. A clean guard check (`pnpm run probe:non-dry-run` with no configuration) must fail closed before network or capture. |
| Provider facts | Re-verify the current primary-source provider facts and access date in `docs/provider-facts/provider-facts.md`, and confirm the selected provider, model, transport contract, authentication boundary, usage semantics, tariffs, attestation facts, revocation, privacy posture, retention controls, and supported capabilities. At merge the recorded claims are `unverifiable` and the corresponding capabilities are disabled; a live run must not proceed until the operator has re-verified the record and is using a supported decision. |
| Provider configuration | The provider-fact/deployment-configuration registry validates through the product's existing configuration validator (`validateProviderFactsRegistry` in `lib/provider-facts/index.ts`). The production provider adapter is server-only and is selected explicitly as production. |
| Provider credential | `OPENAI_API_KEY` is exported only into the operator's own process environment for the authorized run. Never write it to a file, browser storage, a log, a command transcript, an evidence artifact, or a commit. |
| Readiness | A readiness decision for the selected duration is `supported`, fresh, bound to the authorized provider project/model/transport, non-revoked, and covers the selected duration plus the 5-minute settlement grace. |
| Browser and devices | A supported browser with a working microphone (required for the live interview) and, when selected, a camera and/or screen with operating-system permission. Camera and screen remain optional; the run must still verify the product does not request or require them when they are not selected. |
| Operator authorization | Explicit authorization for this live run, recorded as described in section 3. |

## 3. Explicit operator authorization

This runbook is a procedure, not an authorization. Live execution requires
explicit operator authorization before any credential is exported, any
production adapter is constructed, or any provider-billed connection is opened.

The authorization record must state:

- the operator granting authorization and the date/time of the authorization;
- the exact revision SHA and product root being validated;
- the provider project, model, and transport contract;
- the selected session duration (5, 10, or 15 minutes) and spend cap ($1–$5);
- the timebox and the topics from `docs/checklist.md` authorized for this run;
- the operator who will observe and record the evidence.

The non-dry-run guard carries the operator-intent signal in its own dedicated
environment variable:

```text
MAMBO_LIVE_PROBE_OPERATOR_INTENT=confirm-live-probe
```

The exact value `confirm-live-probe` is required. There is no fallback value
and no ambient-environment heuristic. Set this variable only for the authorized
run and unset it during cleanup (section 7). Never commit the variable or its
value to the repository.

## 4. Probe and schema validation commands

Run all commands from `products/video-call-evaluation-v4/`. The deterministic
commands and the guarded live probe are:

| Command | Semantics | Configuration and exit behaviour |
| --- | --- | --- |
| `pnpm run probe:dry-run` | Credential-free dry-run probe. Drives the shared probe orchestration over mocked boundaries: a `test`-mode provider transport with an injected in-memory socket factory and a `BrowserCaptureAdapter` with injected fake media devices, page-hide target, and deterministic clock. It does not read credentials, touch hardware or the network, write files, or use the ambient clock. It prints a fixed-shape, non-secret JSON summary using the placeholder session id `test-placeholder`. | No configuration or credential required. Exits `0` on success and prints `"probe":"dry_run"`, `"providerMode":"test"`, capture states for microphone, camera, and screen, and stop confirmation. |
| `pnpm run probe:non-dry-run` | Fail-closed guarded live probe. Before importing or constructing any provider or browser-capture adapter, it requires (1) the exact operator-intent value `confirm-live-probe` in `MAMBO_LIVE_PROBE_OPERATOR_INTENT`, (2) a valid provider configuration through `validateProviderFactsRegistry`, and (3) a non-blank `OPENAI_API_KEY`. Any missing or invalid prerequisite emits a typed `NON_DRY_RUN_GUARD_FAILED` result with only a closed error code and violation codes/paths; it never prints credential values or an environment dump and records zero network and zero capture calls. | Fails closed with a non-zero exit when any prerequisite is absent. Closed guard codes: `OPERATOR_INTENT_REQUIRED`, `PROVIDER_CONFIGURATION_INVALID`, `PROVIDER_CREDENTIAL_UNAVAILABLE`. This is the live path; run it only after the authorization in section 3. |
| `pnpm run probe:schema:positive` | Applies the committed strict schema `docs/live-outcome.schema.json` to the committed conforming pending example `docs/live-outcome.pending.example.json`. | Exits `0` only when the document conforms; exits non-zero with validation errors otherwise. |
| `pnpm run probe:schema:negative` | Applies the same validator to a deliberately invalid document (a pending record claiming `result: "passed"`). | Exits `0` only when the document is rejected; exits non-zero if an invalid document is accepted. |

The dry-run and schema-validation commands are deterministic merge evidence and
must never be described as live validation. The non-dry-run command is the only
command that can reach live provider or capture boundaries, and only after the
guard passes.

## 5. Safe execution order

Execute in this order. Stop at the first unexpected result and follow section 9
(the defect-recording procedure). Never run two live sessions at once.

1. **Preflight.** Confirm a clean working tree, the approved revision SHA, and
   the deterministic install: `pnpm install --frozen-lockfile --ignore-workspace`.
   Confirm the deterministic checks listed in section 2 pass.
2. **Re-verify provider facts.** Confirm the provider facts and access date are
   current, supported capabilities are enabled, and any unsupported or
   unverifiable capability is disabled. Do not weaken a capability check to
   make a live run proceed.
3. **Run the deterministic dry-run probe.** Run `pnpm run probe:dry-run`.
   Confirm exit `0` and that the summary reports the placeholder session id,
   `providerMode: "test"`, mocked capture, and completed provider and capture
   stops. No credential may be present in the environment for this check.
4. **Run the schema validation commands.** Run
   `pnpm run probe:schema:positive` and `pnpm run probe:schema:negative`.
   Both must exit `0`. Confirm the positive command validates the pending
   example and the negative command rejects the deliberately invalid pending
   record.
5. **Confirm the fail-closed guard.** With no operator intent and no provider
   credential exported, run `pnpm run probe:non-dry-run`. Confirm a non-zero
   exit with `NON_DRY_RUN_GUARD_FAILED` and `OPERATOR_INTENT_REQUIRED`, and
   confirm no provider or browser capture activity occurs.
6. **Prepare the authorized live run.** Record the authorization (section 3),
   select the shortest authorized duration and spend cap (prefer 5 minutes and
   $1 for a first live run), re-check cost controls (section 6), and set the
   environment only in the operator's process. Start from the product root.
7. **Execute the live run.** Run `pnpm run probe:non-dry-run` and, as the
   approved product surface allows, exercise the live participant flow. Work
   through the sixteen topics in section 10 in the order shown there, recording
   the pass/fail observation for each topic in `docs/checklist.md`. Respect the
   warning and cutoff states immediately; do not extend a session.
8. **Capture evidence.** Record the outcome and evidence references as
   described in section 8. A pending record must remain pending; a live outcome
   is recorded only as a later committed `executed` record conforming to
   `docs/live-outcome.schema.json`.
9. **Clean up.** Complete section 7 before leaving the run.
10. **Post-run review.** Confirm that no credential or raw media was written,
    that `git status --short` contains only intended changes, that no
    live-success claim appears without an `executed` record, and that any
    defect is recorded.

## 6. Cost controls

The live validation is provider-billed and must be bounded:

- **Duration.** The selectable durations are exactly 5, 10, or 15 minutes
  (default 10). Use the shortest duration the authorized check requires; a
  first run should use 5 minutes unless the operator explicitly authorizes
  otherwise.
- **Spend cap.** The selectable caps are exactly $1–$5 in whole dollars
  (default $3). Set the cap explicitly for the run; never let a provider
  configuration choose an unbounded or client-supplied limit.
- **Billing source.** Cost accounting uses only server-observed, supported
  provider usage. The admission reservation is not trusted usage and must not
  trigger a warning by itself. Each charge rounds upward to integer cents.
- **Warning threshold.** Warning begins at 80 % of elapsed duration or 80 % of
  trusted accrued plus attributable in-flight spend, whichever applies. Treat
  the warning as a stop-and-record signal; do not ignore it.
- **Cutoff.** Cutoff occurs at the selected duration or the trusted spend cap.
  On cutoff the product revokes relay authority, stops capture, enters the safe
  end surface, and exposes settlement state. Leave the session immediately and
  do not attempt to continue.
- **Settlement.** Only settlement or an eligible release enables evaluation.
  Missing, malformed, unsupported, or unattributable usage leaves the session
  `blocked_unsettled` with no in-product resolution; record the condition and
  escalate out of band. Do not run a second session to hide or resolve it.
- **No unbounded retries.** At most two evaluation retries are permitted and
  retries never extend expiry. No concurrent live sessions, no background
  capture, and no unattended runs.
- **Budget check.** Before the run, record the authorized maximum duration and
  cap. After the run, record the observed usage and settlement state in the
  evidence.

## 7. Cleanup

Perform cleanup even when the live run fails or is interrupted:

1. End the session through the product's lifecycle end action, using a
   capability, and confirm the session reaches its authoritative ending,
   settling, and then settled, released, or blocked-unsettled state.
2. Stop all capture tracks (microphone, camera, screen) and close the relay
   transport. Confirm the browser has no active capture or relay connection.
3. Stop the provider transport and close the browser session. Do not leave a
   provider connection open.
4. Unset `MAMBO_LIVE_PROBE_OPERATOR_INTENT` and `OPENAI_API_KEY` from the
   operator's environment. Never write either value to shell history, files, or
   evidence.
5. Remove temporary local evidence or scratch files that are not intended to be
   committed. Confirm no raw media, transcript, capability value, cookie,
   recovery value, attestation material, or credential is present.
6. Inspect `git status --short` and the diff. The working tree must contain only
   intended, reviewable changes. Never modify `.lockedfiles` paths.
7. Record the cleanup observations (time, session terminal phase, settlement
   state, and confirmation that no capture or credential remains) in the run
   evidence.

## 8. Evidence capture

Record evidence for every live topic in a form that can be committed under the
product root and referenced by a later `live-outcome.v1` record.

- **What to capture.** For each topic: the observation, the explicit PASS or
  FAIL result, the exact error code or state if any, the timestamp, the
  revision, the operator, and the evidence artifact reference.
- **Evidence reference shape.** A later executed `live-outcome.v1` record uses
  `evidence` as a non-empty array of objects with exactly:
  - `recorded_at` — strict ISO-8601 UTC instant ending in `Z` (no numeric
    offset, at most millisecond precision);
  - `path` — product-root-relative path of a committed evidence artifact (no
    absolute paths, `..` segments, backslashes, trailing slashes, or
    leading-dot segments);
  - `sha256` — `sha256:` followed by 64 lowercase hexadecimal characters for
    the referenced artifact.
- **What never to capture.** Raw audio, video, screen content, sampled frame
  bytes, unredacted transcript or topic text, report or evidence text verbatim,
  credentials, signing material, session secrets, capability values or hashes,
  recovery values, cookies, attestation bodies or signatures, and direct
  participant identifiers.
- **Outcome records.** The pending template
  (`docs/live-outcome.pending.template.json`) and pending example
  (`docs/live-outcome.pending.example.json`) are merge-state artifacts. A
  later live outcome is a separate committed record with
  `schema_version: "live-outcome.v1"`, `status: "executed"`, `result: "passed"`
  or `"failed"`, `executed_at`, and a non-empty `evidence` array. A pending
  record can never carry `passed`, `failed`, `executed_at`, or `evidence`.
- **Validation.** Validate any candidate record through the committed strict
  schema using the same validator exercised by `pnpm run probe:schema:positive`
  and `pnpm run probe:schema:negative`. Do not edit the schema, pending
  artifacts, or validation commands to make an invalid record pass.
- **Commit boundary.** Evidence and any later live outcome record are committed
  under the product root only after the operator run. No live-success claim is
  made in merge artifacts.

## 9. Defect recording

Any failed observation, failed probe, missing prerequisite, unexpected error
surface, budget anomaly, or cleanup gap is a defect. Record it; do not hide it.

Record at least:

- the topic or step and the checklist item;
- expected behavior and what was actually observed;
- the exact error code, state, or provider response summary (never a
  credential or raw media);
- timestamp, revision SHA, operator, and evidence reference;
- whether the defect blocks the run, and whether cleanup completed;
- any follow-up owner action.

Rules:

1. Record an observed failure as **FAIL**; never omit or relabel it as PASS.
2. Stop the live run when a defect compromises safety, privacy, capture, cost,
   or session authority, then execute cleanup.
3. A later outcome that failed is recorded as `result: "failed"` in an
   `executed` record; never record `passed` without an actual successful run
   and supporting evidence.
4. Do not weaken a check, delete or bypass a test, edit a harness, change a
   schema, or alter a locked file to remove a defect.
5. If the defect is a provider-fact or configuration gap, treat the affected
   capability as disabled until the facts are re-verified and the change is
   reviewed.

## 10. Live-validation topics (all sixteen)

This section is the operator procedure for the sixteen required topics. The
same sixteen topics, with explicit PASS/FAIL observation fields, are in
`docs/checklist.md`. None of them has been executed in the merge tree.

### 10.1 Readiness

- **Procedure:** Exercise `POST /api/readiness/check` (and the readiness gate on
  session creation) with the selected 5, 10, or 15 minute duration. Inspect the
  decision's state, `capturePermitted` polarity, reason codes, evaluation and
  validity instants, operating window (duration plus the fixed 5-minute
  settlement grace), binding, and redacted provider posture.
- **Pass:** `capturePermitted` is `true` only when the decision is supported,
  fresh, correctly bound, non-revoked, and valid for the full operating window;
  unsupported, malformed, stale, expired, revoked, or mismatched inputs yield
  `capturePermitted: false` with a concrete reason code.
- **Fail:** capture is permitted for an invalid, expired, revoked, mismatched,
  or unsupported decision; the decision omits the window or reason; or no
  browser media API is prevented on a blocked decision.

### 10.2 Attestation renewal and revocation

- **Procedure:** Present a valid signed attestation, an expiry that leaves less
  than the duration plus 5-minute grace, an issue time more than 5 minutes in
  the future, an attestation older than 24 hours, a renewed attestation, and a
  revoked attestation. Confirm revocation is effective for both a new readiness
  check and an in-progress session.
- **Pass:** a current attestation with sufficient remaining freshness permits
  readiness; the five invalid conditions above are rejected; renewal is
  accepted when the new attestation is valid; revocation invalidates readiness
  and stops capture and relay before further input.
- **Fail:** a stale, future-dated, expired, insufficient, malformed, or revoked
  attestation is accepted; revocation leaves capture or relay running; or an
  attestation body or signature is exposed.

### 10.3 Provider privacy configuration

- **Procedure:** Verify the recorded provider privacy posture and configuration
  used for the run: provider, model, server-owned authentication boundary,
  privacy/retention controls, and supported capabilities. Inspect browser
  network/storage behaviour and the browser bundle for forbidden material.
- **Pass:** provider configuration matches the re-verified fact record; no
  provider key, reusable provider authority, attestation signature, cookie, or
  capability value is in the browser bundle, browser storage, logs, or
  rendered output; no raw audio, video, screen content, or sampled frame is
  persisted or logged; prohibited-field logging guards hold.
- **Fail:** configuration differs from the fact record; a secret or raw media
  is exposed; an unsupported capability is enabled; or the provider posture is
  absent or misleading.

### 10.4 Realtime transport

- **Procedure:** Start a live session and observe the server-owned transport
  leg and the browser relay leg. Confirm the browser cannot obtain provider
  authority, that the production adapter is selected when production is
  requested, and that relay envelopes pass the acceptance predicate.
- **Pass:** the provider transport is server-owned and opened with the
  production adapter after the explicit production selection; the browser
  sends only `relay.v1` envelopes and receives no provider secret or reusable
  authority; envelopes are accepted only for an active session with matching
  authorization generation, valid readiness, and eligible source; buffers are
  cleared after send or discard.
- **Fail:** the browser receives provider authority or secrets; the test adapter
  is selected in production by an environment heuristic; or an invalid
  generation, inactive session, invalid readiness, or ineligible source is
  accepted.

### 10.5 Microphone

- **Procedure:** Confirm the disclosure precedes enabled capture controls, then
  grant microphone permission and activate capture through a genuine enabled
  participant action. Confirm the microphone is required for the live
  interview and that permission denial or an unavailable device has a truthful
  surface and valid next action.
- **Pass:** disclosure is shown before any microphone control; capture starts
  only from a genuine, trusted, enabled control; audio capture is active in the
  authoritative state; a stale generation or invalidation stops the microphone
  track; permission denial and unavailable-device paths explain the state and
  do not fake activity.
- **Fail:** a permission or media API call occurs before disclosure or a valid
  readiness decision; synthetic activation starts capture; a stale microphone
  track remains active, rendered, sampled, or relay-eligible; or denial is
  misrepresented as success.

### 10.6 Camera

- **Procedure:** Verify the camera is independently optional. Run with the
  camera unselected (confirm no camera request) and then selected (confirm
  permission and genuine activation). Exercise denial and unavailable-camera
  paths.
- **Pass:** an unselected camera produces zero camera permission or capture
  calls; when selected it follows the disclosure and genuine-activation rules;
  camera tracks stop on end, cutoff, invalidation, and cleanup; denial and
  unavailability are truthful.
- **Fail:** the camera is requested or required when unselected; the microphone
  cannot operate without it; or a stale camera track remains active.

### 10.7 Screen

- **Procedure:** Verify the screen is independently optional. Run without
  screen selection (confirm no screen request) and then with a selected screen
  through a genuine activation. Exercise denial, unavailable-display, and
  screen-end paths.
- **Pass:** an unselected screen produces zero screen capture calls; a selected
  screen follows disclosure and genuine-activation rules; screen tracks stop on
  end, source end, cutoff, invalidation, and cleanup; denial and unavailability
  are truthful.
- **Fail:** screen capture is requested when unselected or without genuine
  activation; the screen is required for microphone/camera operation; or a
  stale screen track remains active or sampleable.

### 10.8 Visual sampling

- **Procedure:** During an active camera and/or screen session, observe the
  visual-envelope cadence and size. Run a control case with neither camera nor
  screen selected.
- **Pass:** visual samples are bounded to an interval of at least 10 seconds and
  at most 6 per minute per session; visual envelopes stay within the 256 KiB
  limit; visual sampling occurs only for active, selected, eligible camera or
  screen sources; visual evidence is recorded only after actual transmission;
  no sample is taken when neither optional visual source is active.
- **Fail:** sampling is faster than the bound, exceeds the size limit, samples
  an inactive or unselected source, or claims visual evidence without
  transmission.

### 10.9 Warning

- **Procedure:** Observe the warning state as elapsed time reaches 80 % of the
  selected duration and, in a separate authorized run if needed, as trusted
  accrued plus attributable in-flight spend reaches 80 % of the selected spend
  cap. Confirm the participant-visible warning and accessible announcement.
- **Pass:** warning begins at 80 % of elapsed duration or 80 % of trusted
  accrued plus attributable in-flight spend, never from the admission
  reservation alone; the warning is announced accessibly and the authoritative
  limit view shows the warning and elapsed/trusted values in dollars.
- **Fail:** warning is absent, late, triggered by reservation alone, or only
  visual with no accessible announcement; displayed amounts are not in dollars
  or disagree with authoritative state.

### 10.10 Cutoff

- **Procedure:** Let a session reach its selected duration or trusted spend
  cap (use the shortest authorized duration/cap). Observe the cutoff,
  post-cutoff controls, capture stops, and settlement surface.
- **Pass:** cutoff occurs at the selected duration or trusted spend cap; relay
  authority is revoked, capture stops, capture and relay cannot resume, the
  safe-end state is truthful, and the settlement state is exposed.
- **Fail:** cutoff is late, absent, or based only on reservation; capture or
  relay continues after cutoff; or the end surface invents a settlement or
  completion state.

### 10.11 Recovery

- **Procedure:** Trigger a lost acknowledgement or reload/recovery path and
  use the session-bound recovery cookie. Attempt recovery with a missing,
  malformed, cross-session, expired, or replayed cookie and with a capability
  supplied in the body. Confirm recovery does not replay a mutation.
- **Pass:** recovery is read-only and non-consuming, rate-limited, accepts only
  the session recovery cookie, returns the authoritative phase and current
  capability-chain head, and issues no mutation or successor for a rejected
  cookie; after a terminal state recovery returns no usable head and no valid
  next action except the documented ones.
- **Fail:** recovery consumes a capability, replays a mutation, accepts a
  capability in the body, works across sessions, leaks the capability head,
  or fabricates continuity after loss.

### 10.12 Failure surfaces

- **Procedure:** Exercise the distinct truthful failure states the product
  exposes: permission denial, unavailable devices, provider block, revocation,
  expiry, connection loss, cutoff, unsettled usage, recovery rejection,
  evaluation failure, and expired report.
- **Pass:** each state has its own truthful surface, an accessible
  announcement, and only valid next actions; the participant never sees a
  success state or a fabricated phase; retry actions are bounded and expiry is
  never extended.
- **Fail:** states are conflated, unexplained, silent, inaccessible, or offer
  actions that cannot succeed; a terminal state is shown as completed.

### 10.13 Settlement

- **Procedure:** End an active session and observe settlement through its
  known outcome: settled, released, or blocked-unsettled. Compare trusted
  server-observed usage with the reservation and cap; test a malformed or
  missing usage path where feasible and safe.
- **Pass:** only server-observed supported usage settles spend; charges are
  rounded upward to integer cents; missing, malformed, unsupported, or
  unattributable usage leaves the session unsettled and blocks evaluation;
  settlement or an explicit release plus a current successor is required before
  evaluation; an unsettled session has no in-product resolution and no
  fabricated success.
- **Fail:** the reservation is treated as trusted usage; client-supplied usage
  is accepted; settlement is fabricated; or evaluation is authorized before
  settlement/release.

### 10.14 Evaluation

- **Procedure:** With a settled or released session and current successor,
  request evaluation and inspect the report and evidence links. Exercise the
  evaluation retry path up to its maximum, and exercise a malformed or
  unsupported evidence input where feasible.
- **Pass:** evaluation runs only after settlement or release and a current
  successor; substantive report items link to at least one valid same-session
  evidence ID and use an allowed item kind; the report contains strengths,
  opportunities, next actions, limitations, evidence links, a fairness
  boundary, and the rehearsal-only disclaimer; protected dimensions, identity
  proxies, appearance/accent judgments, socioeconomic signals, and absence of
  optional visual context are rejected; at most two retries are allowed and an
  excess retry is rejected without extending expiry.
- **Fail:** evaluation precedes settlement; a report item has no valid
  same-session evidence or uses a prohibited dimension; a failed evaluation is
  presented as a completed report; or more than two retries are accepted.

### 10.15 Retention

- **Procedure:** Inspect the expiry metadata created for report, evidence, and
  redacted operational records. Exercise retrieval and retry, then observe the
  expiry behaviour with the deterministic clock or a controlled test setting.
- **Pass:** report and evidence expire within 24 hours of creation; redacted
  operational, usage, reservation, settlement, and audit records expire within
  90 days; retrieval and retry never extend expiry; expired items are
  unavailable and not revivable; expiry sweeps are deterministic and
  retry-safe; no raw media, transcript, or sampled frame has a persistence path.
- **Fail:** an expiry window is longer than the bound; retrieval or retry
  extends expiry; expired content remains retrievable; or raw media is
  persisted or logged.

### 10.16 Document truthfulness (product-document truthfulness)

- **Procedure:** After the run, compare `docs/runbook.md`, `docs/checklist.md`,
  `docs/VALIDATION.md`, the pending artifacts, and the recorded outcome against
  what was actually observed. Check the repository tree for any live-success
  claim without a matching committed `executed` record.
- **Pass:** the pending merge state remains exactly pending
  (`status: "pending"`, `result: "not_run"`) until a later live outcome is
  actually recorded; any success claim exists only in a later committed
  `live-outcome.v1` record with `status: "executed"`, a `passed` or `failed`
  result, `executed_at`, and valid evidence references; documentation matches
  observed behaviour and command names; no merge artifact claims live success.
- **Fail:** a document, template, example, or merge artifact implies live
  success; a `pending` record carries a pass/fail result, timestamp, or
  evidence; a `passed` outcome has no evidence; or documentation describes
  behavior that was not observed or that contradicts the product.
