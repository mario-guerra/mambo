# Live-validation checklist — video-call-evaluation-v4 (C15)

**Merge status: PENDING (`status: "pending"`, `result: "not_run"`).** No live
validation has been executed for this merge tree. No topic in this checklist is
marked PASS or FAIL at merge: the observation and result fields are deliberately
unfilled. A live-success claim exists only in a later committed
`live-outcome.v1` record conforming to `docs/live-outcome.schema.json`. The
merge-tree pending artifacts are `docs/live-outcome.pending.template.json` and
`docs/live-outcome.pending.example.json`.

This checklist is the operator's per-topic pass/fail record for an authorized
live run. Read `docs/runbook.md` (procedure, authorization, cleanup, evidence,
defect recording) and `docs/VALIDATION.md` (deterministic merge evidence versus
pending live work versus later committed live outcomes) before starting.

## 1. Rules for recording an observation

1. Run only after explicit operator authorization is recorded in the runbook
   procedure. Never run a live probe or open a provider-billed session at
   merge.
2. For every topic, record exactly one result: **PASS** or **FAIL**, with the
   observation that supports it. Do not leave a topic unmarked after a run.
3. Do not mark PASS unless every pass criterion for that topic was observed.
   Any failed criterion, unexpected state, or missing prerequisite is FAIL.
4. Do not edit a check, schema, test, harness, or locked file to make a topic
   pass. Record the defect and follow `docs/runbook.md` section 9.
5. Evidence must be committed under the product root and referenced in a later
   `executed` record by `recorded_at`, `path`, and `sha256`. Never record raw
   audio, video, screen content, sampled frames, unredacted transcript or topic
   text, credentials, capability values or hashes, recovery values, cookies,
   attestation material, or direct participant identifiers.
6. The pending template stops being pending only by committing a separate
   `status: "executed"` record; never edit the pending template or example into
   a pass.

## 2. Probe and schema-validation command semantics

These command names are the committed commands. The deterministic commands are
merge evidence; they do not constitute live validation.

| Command | Merge-time semantics | Live-time semantics |
| --- | --- | --- |
| `pnpm run probe:dry-run` | Credential-free dry-run probe over mocked provider and browser boundaries (`test` transport with in-memory socket factory; injected media devices, page-hide target, and deterministic clock). Requires no credential or hardware; prints a non-secret fixed-shape summary and exits `0`. | Not a live run. Use only to re-confirm the mocked path before the authorized live run. |
| `pnpm run probe:non-dry-run` | Fail-closed guarded live probe. With configuration absent it exits non-zero with the typed guard code (`OPERATOR_INTENT_REQUIRED`, `PROVIDER_CONFIGURATION_INVALID`, or `PROVIDER_CREDENTIAL_UNAVAILABLE`) before any provider or capture boundary is reached, with zero network and capture calls and no secret in output. | The authorized live path. It requires `MAMBO_LIVE_PROBE_OPERATOR_INTENT=confirm-live-probe`, a provider configuration accepted by `validateProviderFactsRegistry`, and a non-blank `OPENAI_API_KEY`. Run only under the operator authorization in `docs/runbook.md` section 3. |
| `pnpm run probe:schema:positive` | Validates `docs/live-outcome.pending.example.json` with the committed strict schema `docs/live-outcome.schema.json`; exits `0` only when it conforms. | Re-run the merge-time positive check; to validate a candidate live-outcome record, invoke the same validator through its `--validate-schema <path>` CLI mode (`node node_modules/.cache/mambo-probes/scripts/probes/dry-run.js --validate-schema <path>` after `pnpm run probes:compile`). Do not edit the schema or example to suit a record. |
| `pnpm run probe:schema:negative` | Validates a deliberately invalid pending record claiming success; exits `0` only when the validator rejects it. | Re-run to confirm the validator still rejects an invalid record. |

Deterministic merge evidence at this tree also includes the registered
`pnpm run build`, `pnpm run test`, and `pnpm run lint` commands. Passing any of
these is not live validation and must not be recorded as a PASS for any topic
below.

## 3. Required live-validation topics (sixteen)

All sixteen topics are required. The checklist is pending for every one of
them at merge; no observation or result has been recorded.

### 1. Readiness

- **What to observe:** Exercise `POST /api/readiness/check` and the readiness
  gate on session creation for the selected 5, 10, or 15 minute duration.
  Inspect `state`, `capturePermitted`, reason codes, evaluated/valid instants,
  the operating window (duration plus the fixed 5-minute settlement grace),
  binding, and provider posture.
- **Pass:** capture is permitted only for a supported decision that is fresh,
  correctly bound, non-revoked, and valid for the full operating window;
  invalid, stale, expired, revoked, mismatched, or malformed inputs produce
  `capturePermitted: false` and a concrete reason.
- **Fail:** capture is permitted for an invalid decision; a blocked decision
  does not prevent browser media API calls; or the window/reason is missing.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 2. Attestation renewal and revocation

- **What to observe:** A valid signed attestation; an expiry that leaves less
  than the duration plus 5-minute settlement grace; an issue time more than 5
  minutes in the future; an attestation older than 24 hours; a renewed
  attestation; and a revoked attestation. Confirm both a new readiness check
  and an in-progress session react correctly.
- **Pass:** a valid, sufficiently fresh, correctly bound attestation permits
  readiness; the five invalid conditions are rejected; renewal is accepted;
  revocation invalidates readiness and stops capture and relay before further
  input; no attestation body or signature is exposed.
- **Fail:** any stale, future-dated, expired, insufficient, malformed, or
  revoked attestation is accepted; revocation leaves capture or relay running;
  or attestation material is exposed.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 3. Provider privacy configuration

- **What to observe:** The re-verified provider fact record and privacy
  posture (provider, model, server-owned authentication boundary, privacy and
  retention controls, supported capabilities); browser network/storage; the
  browser bundle; and structured logs.
- **Pass:** configuration matches the verified fact record; no provider key,
  reusable provider authority, attestation signature, cookie, or capability
  value appears in the browser bundle, storage, logs, or rendered output; no
  raw media or prohibited field is persisted or logged; unsupported
  capabilities stay disabled.
- **Fail:** configuration differs from the fact record; a secret or raw media
  is exposed; an unsupported capability is enabled; or privacy posture is
  absent or misleading.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 4. Realtime transport

- **What to observe:** The server-owned provider transport leg and the browser
  relay leg during an active session, including the production adapter
  selection and relay envelope acceptance predicate.
- **Pass:** the provider transport is server-owned and uses the production
  adapter only when production is explicitly selected; the browser sends
  `relay.v1` envelopes and receives no provider secret or reusable authority;
  envelopes are accepted only for an active session with a matching
  authorization generation, valid readiness, and eligible source; buffers are
  cleared after send or discard.
- **Fail:** the browser receives provider authority or secrets; an environment
  heuristic selects the test adapter in production; or an inactive session,
  stale generation, invalid readiness, or ineligible source is accepted.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 5. Microphone

- **What to observe:** The disclosure before capture controls; genuine enabled
  activation; permission grant, denial, and unavailable-device paths; active
  capture; and stop on end, cutoff, invalidation, and cleanup.
- **Pass:** disclosure precedes any microphone control; capture starts only
  from a genuine, trusted, enabled participant action; the microphone is
  required for the active interview; an invalidation or stale generation stops
  the track; denial and unavailability are truthful with valid next actions.
- **Fail:** a media API call occurs before disclosure or a valid readiness
  decision; synthetic activation starts capture; a stale track remains active,
  rendered, sampled, or relay-eligible; or denial is shown as success.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 6. Camera

- **What to observe:** The camera as an independent optional source: run once
  unselected, once selected with a genuine action, and exercise denial and
  unavailable-device paths.
- **Pass:** an unselected camera causes zero camera permission or capture
  calls; a selected camera is disclosure-gated and genuinely activated; camera
  tracks stop on end, cutoff, invalidation, and cleanup; denial and
  unavailability are truthful.
- **Fail:** the camera is requested or required when unselected; the microphone
  depends on it; or a stale camera track remains active.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 7. Screen

- **What to observe:** The screen as an independent optional source: run once
  unselected, once selected with a genuine action, and exercise denial,
  unavailable-display, and screen-end paths.
- **Pass:** an unselected screen causes zero screen capture calls; a selected
  screen is disclosure-gated and genuinely activated; screen tracks stop on
  end, source end, cutoff, invalidation, and cleanup; denial and unavailability
  are truthful.
- **Fail:** screen capture is requested when unselected or without genuine
  activation; the screen is required for microphone/camera; or a stale screen
  track remains active or sampleable.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 8. Visual sampling

- **What to observe:** Visual-envelope cadence and size while camera and/or
  screen is active, and the control case where neither visual source is
  selected.
- **Pass:** visual samples are spaced at least 10 seconds apart and never
  exceed 6 per minute per session; visual envelopes stay within 256 KiB;
  sampling occurs only for active, selected, eligible camera or screen sources;
  visual evidence exists only after actual transmission; no visual sample is
  taken without an active optional visual source.
- **Fail:** sampling is faster than the bound, exceeds the size limit, samples
  an inactive or unselected source, or claims visual evidence without
  transmission.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 9. Warning

- **What to observe:** The warning state and accessible announcement as
  elapsed time reaches 80 % of selected duration and, in a separate authorized
  run if needed, as trusted accrued plus attributable in-flight spend reaches
  80 % of the selected spend cap.
- **Pass:** warning begins at 80 % elapsed time or 80 % trusted accrued plus
  attributable in-flight spend, never from reservation alone; the state is
  announced accessibly; the limit view shows warning, elapsed and trusted
  amounts in dollars consistently with authoritative state.
- **Fail:** warning is missing, late, reservation-triggered only, visual-only,
  or displayed amounts disagree with authoritative state.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 10. Cutoff

- **What to observe:** The cutoff at selected duration or trusted spend cap
  (use the shortest authorized bound), post-cutoff controls, capture and relay
  stops, safe-end state, and exposed settlement state.
- **Pass:** cutoff occurs at the selected duration or trusted spend cap; relay
  authority is revoked; capture stops and cannot resume; the safe-end state is
  truthful; settlement state is exposed.
- **Fail:** cutoff is late, absent, or reservation-only; capture or relay
  continues; or the end surface invents a settlement or completion state.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 11. Recovery

- **What to observe:** A lost acknowledgement or reload/recovery path using
  the session-bound recovery cookie; and recovery attempts with missing,
  malformed, cross-session, expired, or replayed cookies and with a capability
  supplied in the body.
- **Pass:** recovery is read-only and non-consuming, rate-limited, bound to
  the session cookie, returns the authoritative phase and current
  capability-chain head, replays no mutation, and returns no usable head on a
  terminal state.
- **Fail:** recovery consumes a capability, replays a mutation, accepts a
  capability in the body, works across sessions, leaks the capability head, or
  fabricates continuity after loss.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 12. Failure surfaces

- **What to observe:** Distinct truthful surfaces, accessible announcements,
  and valid next actions for permission denial, unavailable devices, provider
  block, revocation, expiry, connection loss, cutoff, unsettled usage,
  recovery rejection, evaluation failure, and expired report.
- **Pass:** each state is distinct, truthful, accessible, and offers only
  valid next actions; no state is shown as completed when it is not; retry is
  bounded and expiry is never extended.
- **Fail:** states are conflated, silent, inaccessible, unexplained, or offer
  actions that cannot succeed; a terminal state is presented as completed.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 13. Settlement

- **What to observe:** Session end through the settlement outcome (settled,
  released, or blocked-unsettled), trusted server-observed usage versus the
  reservation and cap, and a missing/malformed usage path where safe.
- **Pass:** only server-observed supported usage settles spend; each charge
  rounds upward to integer cents; missing, malformed, unsupported, or
  unattributable usage leaves the session unsettled and blocks evaluation;
  settlement or explicit release plus a current successor precedes evaluation;
  unsettled has no in-product resolution and no fabricated success.
- **Fail:** reservation is treated as trusted usage; client-supplied usage is
  accepted; settlement is fabricated; or evaluation is authorized before
  settlement or release.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 14. Evaluation

- **What to observe:** Evaluation after a settled or released session with a
  current successor; report contents and evidence links; retry up to the
  maximum; and a malformed or unsupported evidence input where feasible.
- **Pass:** evaluation requires settlement or release and a current successor;
  each substantive report item links to at least one valid same-session
  evidence ID and has an allowed kind; the report includes strengths,
  opportunities, next actions, limitations, evidence links, a fairness
  boundary, and the rehearsal-only disclaimer; protected dimensions, identity
  proxies, appearance/accent judgments, socioeconomic signals, and absence of
  optional visual context are rejected; at most two retries are allowed and an
  excess retry is rejected without extending expiry.
- **Fail:** evaluation precedes settlement; a report item lacks valid
  same-session evidence or uses a protected dimension; failure is presented as
  a completed report; or more than two retries are accepted.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 15. Retention

- **What to observe:** Expiry metadata for report, evidence, and redacted
  operational records; retrieval and retry behaviour; and expiry under the
  deterministic clock or a controlled test setting.
- **Pass:** report and evidence expire within 24 hours; redacted operational,
  usage, reservation, settlement, and audit records expire within 90 days;
  retrieval and retry never extend expiry; expired items are unavailable and
  non-revivable; expiry sweeps are deterministic and retry-safe; raw media,
  transcript, and sampled frames have no persistence path.
- **Fail:** an expiry window exceeds the bound; retrieval or retry extends
  expiry; expired content remains retrievable; or raw media is persisted or
  logged.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

### 16. Document truthfulness (product-document truthfulness)

- **What to observe:** After the run, compare `docs/runbook.md`,
  `docs/checklist.md`, `docs/VALIDATION.md`, the pending artifacts, and the
  recorded outcome with the observed behavior; check the tree for any
  live-success claim without a matching committed executed record.
- **Pass:** pending merge state remains pending (`status: "pending"`,
  `result: "not_run"`); any live-success claim exists only in a later committed
  `live-outcome.v1` record with `status: "executed"`, a `passed` or `failed`
  result, `executed_at`, and valid evidence references; documentation matches
  observed behaviour and the committed command names; no merge artifact claims
  live success.
- **Fail:** a document or merge artifact implies live success; a pending record
  has a pass/fail result, timestamp, or evidence; a passed outcome has no
  evidence; or documentation describes unobserved or contradicted behaviour.
- **Pass/Fail observation (operator to record):** ☐ PASS ☐ FAIL
- **Observation details:** (not recorded — pending)
- **Evidence reference:** (not recorded — pending)

## 4. Summary of live-validation status at merge

| # | Required topic | Merge status | Result |
| --- | --- | --- | --- |
| 1 | Readiness | pending | not_run |
| 2 | Attestation renewal and revocation | pending | not_run |
| 3 | Provider privacy configuration | pending | not_run |
| 4 | Realtime transport | pending | not_run |
| 5 | Microphone | pending | not_run |
| 6 | Camera | pending | not_run |
| 7 | Screen | pending | not_run |
| 8 | Visual sampling | pending | not_run |
| 9 | Warning | pending | not_run |
| 10 | Cutoff | pending | not_run |
| 11 | Recovery | pending | not_run |
| 12 | Failure surfaces | pending | not_run |
| 13 | Settlement | pending | not_run |
| 14 | Evaluation | pending | not_run |
| 15 | Retention | pending | not_run |
| 16 | Document truthfulness | pending | not_run |
