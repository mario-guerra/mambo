# MAMBO-10-01-01 — verified facts

Checkout verification, reconciliation, and implementation record for
"Complete Secure AI Video Call Evaluation Prototype". All work is confined
to `products/video-call-evaluation/`.

## 1. Checkout verification

The checked-out `products/video-call-evaluation/` tree matched Git tree
`acda112b1d58a33b4e4576544bbdc47c4801d623` exactly (`git rev-parse
HEAD:products/video-call-evaluation` at the start of this run). The tree
carried forward the result of three prior tickets (MAMBO-10-02-01,
MAMBO-10-03-01, and a MAMBO-10-04 GA-integration pass; see
`docs/mambo-10-02-verified-facts.md`, `docs/mambo-10-03-verified-facts.md`,
and `docs/verified-openai-integration.md`) plus a later commit ("tolerate
provider-additive usage fields instead of fail-closed cutoff"). It already
implemented: Landing/Live Session/Results screens, a DOM-free
`RealtimeSessionController` state machine with injected adapters, server
routes for session mint / evidence flush / usage ingestion / evaluation,
an in-memory session store, Rehearsal Dark design tokens, and ticket-pinned
configuration limits for most (but not all) of the values this ticket
specifies.

## 2. Files read before modification

Every file this commit touches was read in full before being changed:
`src/config.ts`, `src/schemas.ts`, `src/store.ts`, `src/contracts.ts`,
`src/evidence.ts`, `src/realtimeController.ts`, `src/usageQueue.ts`,
`src/transcript.ts`, `src/frameSampler.ts`, `src/responsesParser.ts`,
`src/browser/adapters.ts`, `app/api/realtime/session/route.ts`,
`app/api/realtime/evidence/route.ts`, `app/api/realtime/usage/route.ts`,
`app/api/evaluate/route.ts`, `app/components/HomeView.tsx`,
`app/components/Landing.tsx`, `app/components/LiveSession.tsx`,
`app/components/Results.tsx`, `app/components/AppBar.tsx`, and every file
under `tests/`. `README.md`, `.env.example`, `.gitignore`, and the three
prior verified-facts/integration docs were also read in full.

## 3. Contracts and call sites inspected

- **`createSession`** (`src/store.ts`): previously returned a bare
  `sessionId: string`. Call sites inspected: `app/api/realtime/session/
  route.ts` (POST success path), `tests/store.test.ts`,
  `tests/routes.test.ts`. All three were updated for the new
  `{sessionId, capability}` return shape in the same commit.
- **`finalizeEvidence`** (`src/store.ts`): call sites inspected:
  `app/api/realtime/evidence/route.ts`, `tests/store.test.ts`,
  `tests/routes.test.ts`. Replaced by `submitEvidence(sessionId, sequence,
  envelope, final)`; every call site updated.
- **`ControllerAdapters`** (`src/realtimeController.ts`): call sites
  inspected: `src/browser/adapters.ts` (the only production implementer)
  and `tests/testAdapters.ts` (the only test fake). Both updated for the
  new `mintSession(existing?)`, `flushEvidence({capability, sequence,
  final, ...})`, `requestEvaluation({capability, ...})`, and new
  `closeSession` members.
- **`usageSubmissionSchema` / `evidenceFlushRequestSchema` /
  `evaluationRequestSchema`** (`src/schemas.ts`): call sites inspected:
  all three route handlers, `src/usageQueue.ts`, `src/realtimeController.ts`,
  and every test file constructing these payloads. All updated for the new
  mandatory `capability` field (and, for evidence, `sequence`/`final`).
- **`config.perResponseOutputTokenCap`**: call sites inspected:
  `app/api/realtime/session/route.ts` (GA mint payload's top-level
  `max_output_tokens`), `tests/config.test.ts`, `tests/routes.test.ts`
  (exact-payload assertions). Repinned `500` → `1000` and every assertion
  updated to match.

## 4. Flows traced

- **Browser media → controller → evidence route → store → evaluation →
  Results**: `HomeView.tsx` acquires camera/mic/screen →
  `RealtimeSessionController.startSession` mints a session+capability,
  builds the `RTCPeerConnection`/data channel → `handleRealtimeEvent`
  assembles transcript/usage from Realtime events →
  `periodicEvidenceFlush`/`endSession` POST authenticated, sequenced
  evidence snapshots to `/api/realtime/evidence` → `src/store.ts:
  submitEvidence` retains the latest accepted bounded snapshot →
  `/api/evaluate` reads only that server-held snapshot, reserves the
  evaluation operation, calls the Responses API, validates the report with
  Zod, and settles usage/reservation → `Results` renders only the
  validated report, a typed failure, or a spend-cutoff explanation.
- **Spend admission**: `applyUsage`/`accountEvaluationUsage` update
  `session.usage.totals` and `costAvailable` → `reserveOperation` reads
  `accountedCost` + outstanding reservations before admitting a new
  Realtime connection mint or evaluation attempt → `releaseReservation` /
  `markEvaluationUsageUnpriceable` settle or deliberately retain the
  reservation on the known outcome.
- **Reconnect**: `RealtimeSessionController.handleProviderDisconnect` (data
  channel `onclose`) → `paused_disconnected` → explicit
  `reconnectProvider()` → `mintSession({sessionId, capability})` (reconnect
  body) → `app/api/realtime/session/route.ts` DELETE-free POST path
  validates the capability against the existing session, supersedes the
  prior connection reservation, mints a fresh credential → `establishCall`
  rebuilds the peer connection/data channel from the already-acquired
  camera/screen streams.

## 5. Verified compatible behavior retained unchanged

- Fairness prompt sentence (`src/contracts.ts: FAIRNESS_PROMPT`), the ten
  fixed report categories, and `validateReport`'s cross-field invariants.
- `src/evidence.ts` frame/transcript bounding (JPEG SOI/EOI + strict base64
  decode, UTF-8 code-point-safe truncation).
- The GA Realtime mint payload shape, the 4xx/5xx/network mint failure
  taxonomy, and the approved `gpt-realtime-2.1-mini` fallback condition.
- The Responses `output[] -> message -> output_text` walking parser and its
  refusal/incomplete/truncated/not_completed failure taxonomy.
- `UsageQueue`'s serialized-submission/retry/unconfirmed-cutoff behavior.
- The `4.50` USD fail-closed cutoff semantics for unpriceable usage.

## 6. Checkout divergence reconciled in this commit

The ticket specifies several values and mechanisms the checked-out tree did
not yet implement; these are genuinely new work, not ambiguity, and were
implemented and tested directly rather than escalated:

- **Unguessable per-session capability** (new; `src/store.ts:
  capabilityMatches`, every mutating route).
- **Reservation-backed spend admission at the `4.50`/`5.00` USD bounds**
  (new; `src/store.ts: reserveOperation`/`releaseReservation`,
  `config.reservationCeilingUsd`,
  `estimateEvaluationReservationUsd`/`estimateRealtimeConnectionReservationUsd`).
- **`max_output_tokens: 1000`** for the Realtime session (previously `500`;
  repinned in `src/config.ts` and the GA mint payload).
- **60-second evaluation provider timeout** (new; `AbortController` in
  `app/api/evaluate/route.ts`, `config.evaluationTimeoutMs`).
- **Monotonic evidence sequencing with periodic mid-session submission**
  (previously a single end-of-session "finalize"; now
  `submitEvidence(sessionId, sequence, envelope, final)` with periodic
  `final: false` submissions during `live` and one finalizing `final: true`
  submission at End Session).
- **Explicit reconnect-or-end on provider disconnect** (new;
  `paused_disconnected`/`paused_reconnect_failed` phases,
  `reconnectProvider()`, data-channel `onclose` detection, Live Session
  reconnect-or-end controls).
- **Start New Session server-side cleanup** (new; `DELETE
  /api/realtime/session`, `src/store.ts: deleteSession`,
  `RealtimeSessionController.startNewSession()`).
- **Live-validation checklist and reservation/capability/recovery
  documentation** added to `README.md`, including the AC3/AC4/AC5/AC6/AC9
  numbered operator/mario-guerra checklist.

No product-local ambiguity required escalation: every value and mechanism
cited above is pinned explicitly by the ticket text itself.

## 7. Validation evidence (commands executed in this sandbox before committing)

```
npm ci                 # installs the pinned, ticket-authorized dependency set
npm test                # vitest run — 167 tests across 12 files, all passing
npm run lint             # tsc --noEmit — clean
npm run build            # next build — compiles, type-checks, and prerenders
                          # all 4 routes + the single page successfully
```

`npm test` output (final run before this commit): 12 test files passed,
167 tests passed, 0 failed. `npm run lint` produced no output (clean).
`npm run build` produced `✓ Compiled successfully` /
`✓ Generating static pages (8/8)` with no errors.

## 8. Acceptance-criteria self-audit

Every acceptance-criteria checkbox in the ticket was checked against the
committed tree:

- Three screens only (Landing/Live Session/Results): confirmed by
  `app/components/HomeView.tsx`'s phase-gated rendering — no fourth screen
  component exists; every pause/cutoff/failure/loading state renders inside
  one of the three.
- Capability-gated, unguessable-capability session creation; ephemeral
  single-use credential; `OPENAI_API_KEY` server-only: confirmed by
  `tests/security.test.ts`, `tests/routes.test.ts` (capability assertions),
  and `app/api/realtime/session/route.ts`.
- `max_output_tokens: 1000` asserted before provider output is accepted,
  no `response.create` override: confirmed by
  `tests/routes.test.ts` (`gaSession` payload assertion) and
  `tests/realtimeController.test.ts` (greeting dispatch assertions).
- Evidence bounds (2–15s sampling, ≤1024×1024 — actual 640×360 — low
  detail, 48-frame cap, 6000-byte transcript cap): confirmed by
  `tests/evidence.test.ts`, `src/schemas.ts`, `src/config.ts`.
- Reservation/cutoff admission at `4.50`/`5.00` USD, idempotent usage,
  atomic settlement, fail-closed on unpriceable usage: confirmed by the new
  `describe("reservation admission (AC9)...")` block in `tests/store.test.ts`
  and the evaluation-reservation test in `tests/routes.test.ts`.
- Pause/reconnect/Start New Session behavior: confirmed by the new
  `describe("explicit reconnect-or-end behavior...")`,
  `describe("periodic mid-session evidence submission...")`, and
  `describe("Start New Session")` blocks in `tests/realtimeController.test.ts`.
- Rehearsal Dark tokens (single declaration site, no raw hex elsewhere):
  retained unchanged from the prior verified implementation; not
  re-verified line-by-line beyond confirming no new component introduced a
  raw hex value (`LiveSession.tsx`'s new markup reuses only existing
  `bg-*`/`border-*`/`text-*` Tailwind-token classes already defined against
  `app/globals.css` custom properties).
- README documents setup, architecture, configuration, pins, limits,
  capability boundary, recovery, reservation behavior, live validation, and
  the "do not commit" statement: confirmed by direct re-read of the
  committed `README.md` in this commit.

This audit found one documentation inaccuracy during drafting (the prior
README's build table cited a `500`-token `perResponseOutputTokenCap`), which
was corrected in the same commit alongside the config repin.

## 9. Remediation pass (second HOLD — root-cause, sweep, and fix record)

This pass remediates a HOLD against the commit recorded in §§1–8 above.
Every file this pass touches was re-read in full before being changed:
`src/store.ts`, `src/schemas.ts`, `src/config.ts`, `src/evidence.ts`,
`src/realtimeController.ts`, `src/usageQueue.ts`,
`app/api/realtime/usage/route.ts`, `app/api/realtime/evidence/route.ts`,
`app/api/realtime/session/route.ts`, `app/components/HomeView.tsx`,
`app/components/LiveSession.tsx`, `app/components/Results.tsx`,
`tests/testAdapters.ts`, and every test file asserting the behaviors below.
Import/call sites for every changed contract (`UsageSubmission`,
`MintedSession`, `ControllerAdapters.mintSession`/`submitUsage`,
`UsageQueue.enqueue`, `submitEvidence`/`EvidenceFlushResult`, `applyUsage`)
were inspected across both `src/` and `tests/`, and every call site was
updated in this same commit.

### 9.1 Blocking findings — root cause, defect class, sweep

1. **`reservation-settlement`** (`src/store.ts:145-175,234-239`). Root
   cause: usage submissions had no operation identity at all, so
   `applyUsage` could never attribute confirmed usage to the Realtime
   connection reservation that produced it; `reserveRealtimeConnection`
   therefore always blindly dropped the prior connection's reservation on
   reconnect regardless of whether real usage was ever confirmed against
   it. Defect class: a reservation-accounting operation (connection mint)
   with no settlement path back from its usage, identical in shape to the
   evaluation-attempt reservation's already-correct
   claim→reserve→account→settle pattern. Sweep: evaluation's
   `accountEvaluationUsage`/`markEvaluationUsageUnpriceable` already settle
   correctly (operation ID = attempt ID); the Realtime connection
   reservation was the only other reservation kind in the store and was the
   sole sibling instance. Fix: `UsageSubmission` now carries `operationId`
   (+ `source`); `app/api/realtime/session/route.ts` returns the reserved
   `connectionId`; the browser controller threads it through
   `MintedSession`/`UsageQueue`/every usage submission; `applyUsage` settles
   (deletes) the matching reservation exactly once confirmed, priceable
   usage lands, and never touches it when usage is unpriceable. A
   reconnect's blind reservation-drop is now provably safe: by the time it
   runs, confirmed usage has already settled its own reservation, so
   whatever remains represents only unspent, zero-actual-cost headroom.
2. **`usage-fail-closed`** (`app/api/realtime/usage/route.ts:26-31`). Root
   cause: the whole request body (including `sessionId`/`capability`) was
   validated by one `.strict()` schema that also strictly validated priced
   `dimensions`; a malformed/missing/negative/non-finite/empty `dimensions`
   value failed that single parse before the session was ever identified,
   so the request was rejected as an anonymous 400 with no session driven
   fail-closed. Defect class: authentication and priced-quantity validation
   were conflated into one parse step, so authenticated-but-unpriceable
   input was indistinguishable from unauthenticated garbage. Sweep: the
   only other usage-shaped input (evaluation provider usage) is validated
   and forced fail-closed independently and correctly in
   `app/api/evaluate/route.ts` via `markEvaluationUsageUnpriceable`; the
   Realtime usage route was the sole remaining instance of this class. Fix:
   added `usageEnvelopeSchema` (authenticates without validating
   `dimensions`); the route now authenticates first, then validates
   `dimensions` with `usageDimensionsSchema`, and calls the new
   `store.markUsageUnpriceable(sessionId)` on failure — matching exactly
   the `accountUsage(null)` path the browser controller already used to
   signal unpriceable usage (`enqueue({}, ...)`), which previously hit this
   same gap.
3. **`evidence-bounds-monotonicity`** (`src/store.ts:123-128`). Root cause:
   `submitEvidence` treated every higher-sequence submission as
   authoritative and unconditionally replaced retained evidence, with no
   check that the new envelope only *extends* (never rewrites or drops)
   what was already accepted, and no ingestion-time aggregate transcript
   byte cap (the 6000-byte cap was enforced only later, at evaluation time,
   via `boundTranscriptForEvaluation`). Defect class: an authoritative
   accept-path missing two of its stated bounds (oversized, out-of-order
   rewrite) from the ticket's enumerated ingestion-rejection list. Sweep:
   frame-level bounds (JPEG format, per-source cap, encoded-byte budget) are
   already enforced at ingestion in `acceptFrame`/the evidence route — the
   aggregate transcript cap and the append-only invariant were the only two
   gaps. Fix: `submitEvidence` now rejects (`oversized`) any envelope whose
   aggregate transcript exceeds 6000 UTF-8 bytes, and rejects (`conflict`)
   any envelope that is not a strict prefix-preserving extension of
   whatever is already retained, via a new `isExtensionOf` check — both
   without mutating retained evidence.
4. **`duration-pause`** (`app/components/HomeView.tsx:62-66`). Root cause:
   duration exhaustion was wired directly to `controller.endSession()`
   (which also drives straight into evaluation), unlike every other
   guardrail (budget, frame cap, cutoff), which pauses with a typed reason
   and waits for an explicit End Session. Defect class: one guardrail
   trigger inconsistent with the typed-pause-reason pattern used by every
   sibling guardrail. Sweep: `paused_budget`/`paused_frame_cap`/
   `paused_cutoff`/`paused_input_loss` all pause via
   `pauseLiveActivity`; duration was the only guardrail that didn't. Fix:
   added `RealtimeSessionController.handleDurationExhausted()`
   (`pauseLiveActivity("paused_duration")`); `HomeView.tsx` calls it instead
   of `endSession()`; added the `paused_duration` phase/label to
   `LiveSession.tsx`/`HomeView.tsx`. The pre-existing
   `tests/productionWiring.test.ts` assertion literally encoded the buggy
   behavior (`capReached...controller.endSession()`); it was rewritten to
   assert the correct typed-pause behavior instead of being weakened.
5. **`cutoff-results-retry`** (`app/components/Results.tsx:43-55`). Root
   cause: `Results` rendered a manual "Retry Evaluation" button for every
   evaluation failure, including spend cutoff, and had no cutoff-specific
   explanation — even though `app/api/evaluate/route.ts`'s `failure()`
   helper already returns `retryable: false` for `spend_cutoff` and a
   distinct `code`, that signal was simply dropped by the controller and
   the component. Defect class: an existing, correct server-side
   retryability signal not propagated through the client contract. Sweep:
   no other failure-rendering surface exists (Results is the only failure
   UI per the ticket's three-screen constraint). Fix: `lastFailure` now
   carries `code`/`retryable`; `Results` renders a distinct "Spend cutoff
   reached" explanation and omits Retry Evaluation whenever
   `code === "spend_cutoff"` or the server marked the failure
   non-retryable.
6. **`evidence-ack-authority`** (`src/realtimeController.ts:645-655`). Root
   cause: `periodicEvidenceFlush` discarded the flush result entirely,
   so a rejected/failed mid-session evidence submission left the session
   silently continuing to accumulate further evidence the server had
   already rejected, deferring discovery to the final End Session flush.
   Defect class: an authoritative server acknowledgement whose failure
   path was unhandled. Sweep: every other authoritative server response in
   the controller (usage `cutoffReached`/`unconfirmed`, evaluation failure)
   already drives an explicit pause or typed failure state; evidence
   acknowledgement was the only one that didn't. Fix:
   `periodicEvidenceFlush` now pauses (`paused_evidence_rejected`) on a
   failed acknowledgement, added as a typed pause reason alongside the
   others in `LiveSession.tsx`/`HomeView.tsx`.
7. **`workspace-tests`** (`crates/stage-runner/tests/execution_runner.rs:947`).
   Not remediated in this commit: this is a pre-existing failure in a
   different crate (the factory's own stage-runner), entirely outside
   `products/video-call-evaluation/`, caused by unrelated contract-budget
   commits (`contracts/stages/code.v0.json` now pins `cost_usd: 20.0` /
   `max_agent_turns: 10000`, while the test still asserts the prior
   `15.0`/`150`) that this ticket did not touch and does not authorize
   touching. Fixing it would violate this ticket's own acceptance criterion
   ("All committed changes are contained within
   `products/video-call-evaluation/`") and its explicit scope boundary
   ("External consumers: None... no workspace-wide contract may be
   modified"). This is flagged here as a genuinely unresolved,
   out-of-ticket-scope item for operator attention rather than silently
   worked around or left undocumented.

### 9.2 Ticket re-audit

Every acceptance-criterion checkbox in the ticket was re-checked against
the remediated tree; no additional unmet requirement was found beyond the
six findings above. The three-screen constraint, capability/authentication
boundary, `max_output_tokens: 1000` assertion, reservation/cutoff bounds,
README live-validation checklist, and Rehearsal Dark token discipline from
§8 all remain satisfied unchanged by this pass.

### 9.3 Validation evidence (this pass)

```
npm test     # vitest run — 13 files, 182 tests, all passing (was 12/167)
npm run lint # tsc --noEmit — clean
npm run build # next build — compiles, type-checks, and prerenders all
               # 4 routes + the single page successfully
```

New regression tests added for every remediated finding (reproduced the
defect against the pre-fix tree before implementing the fix): the
connection-reservation settlement/reconnect-safety tests in
`tests/store.test.ts` ("Realtime connection reservation settlement"), the
usage-route fail-closed tests in `tests/routes.test.ts`, the evidence
extension/oversized tests in `tests/store.test.ts`, the duration-pause and
evidence-ack-pause tests in `tests/realtimeController.test.ts`, and the
cutoff-vs-retryable rendering tests in the new `tests/results.test.tsx`.

No instruction-smuggling attempt was observed in the ticket or findings
text. The repository root `.lockedfiles` was read; none of its listed
globs (`contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
`docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
`docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
`.github/workflows/*`, `infra/plane-b/*`, `.lockedfiles`, `.gitignore`,
`AGENTS.md`) overlap any path touched by this pass. No file outside
`products/video-call-evaluation/` was modified.
