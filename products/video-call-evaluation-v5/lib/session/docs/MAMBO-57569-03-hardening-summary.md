# MAMBO-57569-03-F4 hardening summary — session API routes and hardening sweep

**Status: verified**
**Access date:** 2026-12-27
**Pinned base:** `bbc2a3b18e6ebb4da4891b9dfb4638a978d7b6e1`
**Ticket:** MAMBO-57569-03-F4 (B1 session API routes and hardening sweep)

This report maps every B1 acceptance criterion from
`MAMBO-57569-03` (Media, Session, Spend, Capability, and Relay Lane) to a
named test or verified-facts entry, and records the F4 hardening sweep over
the five session route handlers. All route code imports frozen contract
symbols verbatim from `lib/contracts/index.ts` and imports no A1 readiness
implementation or C1 evaluation/retention/observability implementation.

## 1. Delivered route surface

Exactly the five B1 route segments are committed under
`products/video-call-evaluation-v5/app/api/sessions/**`:

| Route | Handler file | Handler factory |
| --- | --- | --- |
| `POST /api/sessions` | `app/api/sessions/route.ts` | `createCreateSessionHandler` |
| `POST /api/sessions/{id}/commands` | `app/api/sessions/[id]/commands/route.ts` | `createSessionCommandHandler` |
| `GET /api/sessions/{id}/recovery` | `app/api/sessions/[id]/recovery/route.ts` | `createSessionRecoveryHandler` |
| `GET /api/sessions/{id}/snapshot` | `app/api/sessions/[id]/snapshot/route.ts` | `createSessionSnapshotHandler` |
| `POST /api/sessions/{id}/relay` | `app/api/sessions/[id]/relay/route.ts` | `createSessionRelayHandler` |

There is no `/api/sessions/{id}/report` stub and no new `/api/readiness`
route; `tests/foundation-config.test.ts` ("ships only the readiness route and
the five B1 session routes") asserts the exact six-file route surface
(including the pre-existing A1 readiness route) and still rejects any other
route handler.

Supporting composition under `app/api/sessions/_lib/**`:

- `envelope.ts` — `ResponseEnvelopeHelper`: one exhaustive mapping from the
  closed `ErrorCode` set to HTTP status plus `Cache-Control: no-store` on
  every success and failure envelope.
- `body.ts` — bounded JSON body reader (`MAX_CONTROL_BODY_BYTES = 2 MiB`,
  `MAX_RELAY_BODY_BYTES = 4 MiB`) that cancels and rejects oversized bodies
  before parsing or mutation.
- `auth.ts` — session/recovery cookie authentication, session binding,
  expiry detection, and process-loss detection.
- `runtime.ts` — `RuntimeDI`: server-only composition of `ReadinessVerifier`,
  `Evaluator`, `ProviderAdapter`, `Logger`, and `Metrics`, failing closed with
  `RuntimeDependencyError` when any port is missing or malformed.
- `global-runtime.ts` — `GlobalRepositorySingleton`: process-scoped runtime
  and in-memory repository anchored on `globalThis` under `Symbol.for` keys,
  guarded by the server-runtime check.

## 2. Response envelope mapping

`app/api/sessions/_lib/envelope.ts` maps every closed `ErrorCode` as
follows; `app/api/sessions/_lib/envelope.test.ts` ("maps %s to status %i with
the frozen failure envelope and no-store") exercises every code through
`failureResponse`:

| `ErrorCode` | HTTP status |
| --- | --- |
| `malformed_request` | 400 |
| `readiness_blocked` | 403 |
| `session_exists` | 409 |
| `invalid_capability` | 403 |
| `evaluation_not_authorized` | 409 |
| `retry_limit_reached` | 429 |
| `recovery_rate_limited` | 429 |
| `snapshot_rate_limited` | 429 |
| `session_not_found` | 404 |
| `session_expired` | 410 |
| `process_loss` | 410 |
| `relay_rejected` | 403 |
| `report_not_ready` | 409 |
| `report_expired` | 410 |
| `internal_error` | 500 |

A non-closed failure envelope is replaced by a safe 500 `internal_error`
(`envelope.test.ts`, "replaces a non-closed failure with a safe 500
internal_error envelope"); typed `SessionAuthorityError` and
`RelayGatewayError` failures pass through their closed envelope
(`envelope.test.ts`, "passes a typed SessionAuthorityError failure through
its closed status", "maps a RelayGatewayError to 403 relay_rejected").

## 3. B1 acceptance criterion traceability

| # | B1 acceptance criterion | Named test or verified-facts entry |
| --- | --- | --- |
| 1 | In-memory repository is sole active-session authority; server time, duration, spend, cutoff, and lifecycle govern; process loss is truthful and non-recoverable | `tests/session-repository.test.ts` — "yields process_loss for a cookie from a different process epoch and fabricates no continuity"; `tests/session-authority-lifecycle.test.ts` — "cuts off at the selected duration on lazy server-time evaluation and revokes relay authority", "cuts off when attributable in-flight spend reaches the cap", "reservation alone never warns or cuts off"; `app/api/sessions/route.test.ts` — "clears stale cookies with Max-Age=0 and returns process_loss on every authenticated route", "exposes server-time warning and cutoff through snapshot reconciliation" |
| 2 | Capture starts only from genuine enabled participant action; synthetic activation rejected; per-source independence; stale async acquisition stops all tracks | `lib/capture/capture-controller.test.ts` — "rejects synthetic activation before any browser media API call", "rejects disabled activation before any browser media API call", "activates camera and screen independently and keeps microphone independent", "stops every returned track when %s during acquisition", "disposes a track resolved after stop and never activates it" |
| 3 | Each accepted lifecycle mutation atomically consumes one hashed single-use capability and returns one successor; malformed/duplicate/expired/revoked/cross-session/stale fail closed | `tests/session-authority-lifecycle.test.ts` — "select_sources consumes one capability, issues one successor, and increments the generation", "produces exactly one winner and one invalid_capability for competing mutations", "fails closed with invalid_capability for malformed, cross-session, revoked, and duplicate capabilities", "rejects a duplicate submission after the successor was issued"; `tests/session-repository.test.ts` — "stores hash-only capability records and rejects duplicates or malformed records", "fails closed with invalid_capability and no mutation for every rejected class"; `app/api/sessions/route.test.ts` — "applies select_sources atomically and returns exactly one successor capability", "fails closed with invalid_capability for malformed, duplicate, and cross-session capabilities with no mutation" |
| 4 | Recovery is read-only, non-consuming, session-bound, rate-limited at 10/min/session, returns phase and chain head; never authenticates with a consumed capability | `tests/session-authority-reads.test.ts` — "returns the authoritative phase and chain head without consuming authority", "reflects a rotated chain head after an accepted mutation without replaying it", "authenticates only by the recovery cookie and never crosses sessions", "reports process loss truthfully for a cookie minted by another process epoch", "returns session_expired after the absolute 24-hour expiry", "never extends the absolute expiry"; `tests/session-rate-buckets.test.ts` — "rejects excess recovery with recovery_rate_limited and no chain mutation"; `app/api/sessions/route.test.ts` — "returns the authoritative phase and chain head without consuming authority", "authenticates only with the recovery cookie and never crosses sessions", "rate-limits recovery at 10 requests per minute with recovery_rate_limited" |
| 5 | Snapshot reconciliation payload is read-only and rate-limited at 12/min/session; invalid tracks stop before further relay input | `tests/session-authority-reads.test.ts` — "returns the authoritative reconciliation payload without consuming capabilities", "triggers lazy server-time limit evaluation for warning and cutoff", "never consumes the chain head or extends expiry across repeated snapshots", "reports session_expired after the absolute expiry and drops the projection"; `tests/session-rate-buckets.test.ts` — "rejects excess snapshot with snapshot_rate_limited and no state change"; `app/api/sessions/route.test.ts` — "returns the authoritative SnapshotResponse without consuming the capability chain", "rate-limits snapshot at 12 requests per minute with snapshot_rate_limited", "returns 404 for missing or foreign cookies and 410 session_expired after the absolute expiry"; `lib/capture/capture-controller.test.ts` — "rejects %s before invoking the browser media API" |
| 6 | Spend ledger uses integer cents; charge and modality entry round upward independently; warning at 80% elapsed or 80% cap from trusted accrued plus in-flight, never reservation alone; cutoff stops capture and relay before settlement | `tests/spend-ledger.test.ts` — "ceils per provider charge without binary floating-point drift", "applies the ceiling per entry before summation, never to the sum", "normalizes one supported event into an independent in-flight modality entry"; `tests/spend-limits.test.ts` — "warns at exactly 80% of the selected duration", "warns using trusted accrued plus attributable in-flight cents", "has no reservation input, so a reserved cap alone never warns", "cuts off at exactly the spend cap"; `app/api/sessions/end-to-end.test.ts` — "traces create -> capture projection -> relay -> usage warning -> cutoff -> settlement -> evaluation authorization with zero network" |
| 7 | Only server-observed supported usage settles spend; missing/malformed/unsupported/unattributable usage blocks evaluation; settlement or eligible release plus current successor required for evaluation authorization | `tests/session-authority-settlement.test.ts` — "settles a reservation only when final supported provider accounting is present", "blocks settlement and keeps the reservation unsettled when no usage was observed", "blocks settlement for unsupported tariff usage and never silently releases it", "blocks settlement for malformed and unattributable usage", "releases a settling session with zero relay envelopes and zero provider usage", "refuses release once any relay envelope was accepted"; `tests/session-authority-evaluation.test.ts` — "refuses evaluation on an active session without consuming the capability", "refuses evaluation when settlement is blocked_unsettled", "authorizes evaluation on a settled session and issues exactly one successor", "authorizes evaluation on an explicitly released session"; `app/api/sessions/route.test.ts` — "returns 409 evaluation_not_authorized before settlement without consuming authority"; `app/api/sessions/end-to-end.test.ts` — "authorizes evaluation on an explicitly released session through the commands route", "blocks evaluation when no supported provider usage settled the reservation" |
| 8 | Relay accepts only active authenticated session, current generation, selected/fresh/authorized source, valid lifecycle phase; rejects with `relay_rejected` and zero provider transmission; buffers clear after send/discard | `lib/relay/relay-gateway.test.ts` — "accepts an authorized microphone envelope, activates the session, and clears buffers", "rejects unauthenticated sessions", "rejects malformed session identifiers, generations, and envelopes", "rejects missing sessions and non-relay lifecycle phases", "rejects stale, mismatched, unselected, and stale-source-generation envelopes", "rejects every non-active source freshness state"; `lib/relay/terminal-failure.test.ts` — "opens the gate, revokes authority, stops capture via authoritative state, and safe-ends before settlement"; `app/api/sessions/route.test.ts` — "accepts authorized audio and visual envelopes through the provider adapter", "rejects stale, unselected, malformed, and non-active envelopes with relay_rejected and zero provider transmission" |
| 9 | Provider transport and reusable provider authority remain server-only; production adapter construction is explicit; mocked transport tests exercise production request construction; no provider secret, reusable authority, raw media, capability, recovery value, cookie, or attestation signature reaches browser code, storage, or logs | `lib/relay/provider-adapter.test.ts` — "fails closed in a browser runtime (server-only guard)", "returns a fresh adapter bound to the requested profile with no shared fallback or test adapter", "builds a normalized ProviderOpenRequest for the mocked transport", "relays a normalized envelope exactly once and clears its transient buffer", "does not leak provider configuration into transport requests"; `lib/relay/provider-transport.test.ts` — "fails closed when the transport is constructed in a browser runtime", "fails closed when the provider credential is absent from the server environment"; `lib/relay/boundaries.test.ts` — "imports no Node built-ins, server modules, or storage APIs", "uses no browser storage, console logging, or filesystem persistence"; `lib/relay/relay-gateway.test.ts` — "never leaks envelope payload, capability, cookie, or hashes into logs on terminal failure"; `app/api/sessions/redaction.test.ts` — "never emits capabilities, recovery values, cookies, hashes, payload bytes, or provider failures into logs, storage, or safe errors" |
| 10 | Session cookie flags and `Path=/api/sessions` enforced; session responses use `Cache-Control: no-store`; admission reserves exactly selected dollar amount | `tests/session-cookies.test.ts` — "sets Secure, HttpOnly, SameSite=Strict, and Path=/api/sessions on every cookie"; `tests/session-authority-create.test.ts` — "applies defaults, reserves the exact cap, and stores hash-only server records", "reserves exactly each whole-dollar spend cap in integer cents"; `app/api/sessions/route.test.ts` — "creates a session with an ApiSuccess envelope, exact reservation, and hardened hash-only cookies"; `app/api/sessions/_lib/envelope.test.ts` — "maps %s to status %i with the frozen failure envelope and no-store", "wraps data in the frozen success envelope with no-store and set-cookie headers" |
| 11 | Supported durations are exactly 5, 10, 15 minutes and spend caps exactly $1 through $5 with defaults 10 minutes and $3; participant-facing values render in dollars | `tests/session-authority-create.test.ts` — "accepts exactly the supported durations", "reserves exactly each whole-dollar spend cap in integer cents", "applies defaults, reserves the exact cap, and stores hash-only server records"; `tests/contracts.test.ts` — closed enum and canonical value assertions for `SUPPORTED_DURATION_MINUTES`, `SUPPORTED_SPEND_CAP_DOLLARS`, `DEFAULT_DURATION_MINUTES`, `DEFAULT_SPEND_CAP_DOLLARS`; `tests/presentation.test.tsx` — consumer dollar rendering assertions |
| 12 | Tests cover concurrency, duplicate capability use, concurrent recovery, recovery expiry, safe process loss, stale acquisition disposal, spend rounding, warning/cutoff, settlement/release, relay rejection, evaluation-authorization prerequisites | Concurrency and duplicate use: `tests/session-authority-lifecycle.test.ts` — "produces exactly one winner and one invalid_capability for competing mutations", "rejects a duplicate submission after the successor was issued"; concurrent recovery and recovery expiry: `tests/session-authority-reads.test.ts` — "authenticates only by the recovery cookie and never crosses sessions", "returns session_expired after the absolute 24-hour expiry"; process loss: `tests/session-repository.test.ts` — "yields process_loss for a cookie from a different process epoch and fabricates no continuity" and `app/api/sessions/route.test.ts` — "clears stale cookies with Max-Age=0 and returns process_loss on every authenticated route"; stale acquisition: `lib/capture/capture-controller.test.ts` — "stops every returned track when %s during acquisition"; spend rounding: `tests/spend-ledger.test.ts` — "applies the ceiling per entry before summation, never to the sum"; warning/cutoff: `tests/spend-limits.test.ts`; settlement/release: `tests/session-authority-settlement.test.ts`; relay rejection: `lib/relay/relay-gateway.test.ts` — "rejects stale, mismatched, unselected, and stale-source-generation envelopes"; evaluation prerequisites: `tests/session-authority-evaluation.test.ts` — "refuses evaluation on an active session without consuming the capability", `app/api/sessions/route.test.ts` — "returns 409 evaluation_not_authorized before settlement without consuming authority" |
| 13 | Shared types imported verbatim from `lib/contracts/`; no local seam redeclaration and no `lib/contracts/**` modification | Verified facts entry: `lib/session/docs/MAMBO-57569-03-verified-facts.md` §2 "Exact `lib/contracts` exports consumed" and §8 "F0 presence and scope boundary"; F4 route imports are direct from `lib/contracts/index.ts` and the commit changes no `lib/contracts/**` path |
| 14 | Clean-room rule repeated and followed | Verified facts entry: `lib/session/docs/MAMBO-57569-03-verified-facts.md` §1 "Prerequisite verdict" and §8 "F0 presence and scope boundary" record the B1-owned inputs and scope boundary; F4 consumes only the assigned ticket, frozen contracts, and B1/F2/F3 seams |

## 4. F4 hardening sweep evidence

| Hardening intent | Evidence |
| --- | --- |
| All five routes emit frozen envelopes with closed `ErrorCode`/`NextAction` and `Cache-Control: no-store`; cookies are `Secure; HttpOnly; SameSite=Strict; Path=/api/sessions` with hash-only server storage | `app/api/sessions/_lib/envelope.test.ts` (all 15 codes + success); `app/api/sessions/route.test.ts` ("creates a session with an ApiSuccess envelope, exact reservation, and hardened hash-only cookies", plus per-route failure tests); `tests/foundation-config.test.ts` ("ships only the readiness route and the five B1 session routes") |
| Blocked readiness creates no session/reservation and returns `readiness_blocked`; live session returns `session_exists` without a second session | `app/api/sessions/route.test.ts` — "returns readiness_blocked with no session, no reservation, and no cookies when readiness is blocked", "returns session_exists for an existing live session without creating a second session" |
| Process-loss stale cookies clear with `Max-Age=0` and return `process_loss`; no route fabricates continuity | `app/api/sessions/route.test.ts` — "clears stale cookies with Max-Age=0 and returns process_loss on every authenticated route" (create, commands, recovery, snapshot, relay; fresh create only after clearing) |
| Control bodies bounded at 2 MiB and relay envelopes at 4 MiB; oversized bodies fail closed without mutation | `app/api/sessions/route.test.ts` — "bounds control bodies at 2 MiB and accepts a body exactly at the bound", "rejects control bodies over 2 MiB without consuming the capability", "bounds relay bodies at 4 MiB while accepting relay envelopes above the 2 MiB control bound" |
| End-to-end trace through route handlers with deterministic readiness, evaluator, clock, and provider-transport stubs and zero network | `app/api/sessions/end-to-end.test.ts` — "traces create -> capture projection -> relay -> usage warning -> cutoff -> settlement -> evaluation authorization with zero network", "authorizes evaluation on an explicitly released session through the commands route", "blocks evaluation when no supported provider usage settled the reservation" |
| RuntimeDI binds the five ports and fails closed when unbound; GlobalRepositorySingleton is server-guarded and shared across route bundles; tests inject isolated runtimes | `app/api/sessions/_lib/runtime.test.ts` — "binds all five required ports into one composed authority and relay gateway", "fails closed when the %s port is unbound", "fails closed when a bound port is present but malformed", "constructs isolated repositories for independently injected runtimes", "shares one process-scoped runtime and repository across route bundles", "fails closed when the global runtime dependencies are unbound", "rejects global runtime access and composition in a browser runtime" |
| Redaction and log capture: no capability, recovery value, cookie, hash, payload bytes, or provider secret in logs, storage, or safe error messages | `app/api/sessions/redaction.test.ts` — "never emits capabilities, recovery values, cookies, hashes, payload bytes, or provider failures into logs, storage, or safe errors" |
| Secret-hygiene scan: no high-entropy hex/base64 literals adjacent to `secret`, `capacity`, `token`, `apiKey`, or `credential`; entropy/format test tokens generated at runtime | Executed scan over `app/api/sessions/**/*.{ts,tsx}` plus this summary: 0 findings (string literals on lines naming those keywords are low-entropy sentinel markers; capability, cookie, and hash values are generated at runtime by the F1 kernel/authority and asserted in `tests/session-cookies.test.ts` and `app/api/sessions/redaction.test.ts`) |
| Scope: no modification to `lib/contracts/**`, A1 paths, C1 paths, or F0 config | The commit changes only `app/api/sessions/**`, this summary, and two pre-existing test files needed to keep the registered `pnpm run test` command green: `tests/foundation-config.test.ts` (route-surface assertion updated from the readiness-only list to the exact six-route list; equality preserved, not weakened) and `tests/validation.test.ts` (per-test timeout budgets added to the four subprocess CLI tests whose probes cold-boot Vite's SSR loader; every assertion is unchanged — see §6) |

## 5. Executed validation

Run from `products/video-call-evaluation-v5` after the registered frozen
install:

```text
$ pnpm install --frozen-lockfile --ignore-workspace   # exit 0
$ pnpm run test                                       # exit 0
 Test Files  36 passed (36)
      Tests  771 passed (771)
$ pnpm run lint                                       # exit 0
$ pnpm run build                                      # exit 0
✓ Compiled successfully
✓ Generating static pages (5/5)
```

The build route table lists exactly `/`, `/_not-found`, `/api/readiness`,
`/api/sessions`, and the four `/api/sessions/[id]/...` handlers (commands,
recovery, relay, snapshot); no `/api/sessions/{id}/report` route exists.

## 6. Validation-test timeout remediation

The registered `pnpm run test` command surfaced two timeout failures in
`tests/validation.test.ts` (`dry-run probe > exits 0 offline ... via its CLI`
and `live-outcome schema > asserts schema validation exit codes through the
CLI`). Root cause: each `runProbeScript` call spawns a fresh Node process
that boots Vite's SSR module loader (`scripts/probes/run-ts-module.mjs`,
~1s `createServer` + ~1.9s `ssrLoadModule` here), and the schema test spawns
eight such processes sequentially, so the tests exceed Vitest's 5s default
timeout regardless of product logic. Remediation: the four subprocess CLI
tests now pass an explicit timeout (`CLI_TEST_TIMEOUT_MS = 60_000` for
single-spawn tests, `MULTI_CLI_TEST_TIMEOUT_MS = 120_000` for the
multi-fixture schema test). No assertion, fixture, or probe behavior was
changed; the production behavior under test is exercised exactly as before.
This is a test-infrastructure correction forced by the environment's cold
Vite boot cost, not a relaxation of any check.
