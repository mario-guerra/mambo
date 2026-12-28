# MAMBO-57569-05-INTEGRATION verified facts — wired participant application and report route

Access date: 2026-12-28. Pinned base:
`8f82cf7bd320962ead5266e97090515aa20b3bf6`. Every citation below was read
from the pinned-base tree with a line-numbered listing
(`git show 8f82cf7:<path> | nl -ba`) before any integration code was written.
The preflight used only the assigned ticket, the existing product contract and
route/view seams named by it, and shared repository tooling/configuration; no
other product implementation, ticket, report, branch, or evidence was used to
choose behavior.

This report discharges the ticket's verification obligation: it records the
exact baseline evidence for modified and referenced files, route envelopes,
report-status semantics, view contracts, client/server boundaries, and frozen
contract checks before implementation proceeds. The implementation and
validation section appended after the preflight records the executed checks.

## 1. Deliverable paths and protected-path status

Ticket deliverable paths:

- `products/video-call-evaluation-v5/docs/reports/MAMBO-57569-05-verified-facts.md`
- `products/video-call-evaluation-v5/app/api/sessions/[id]/report/route.ts`
- `products/video-call-evaluation-v5/components/RehearsalApp.tsx`
- `products/video-call-evaluation-v5/app/page.tsx`

Protected globs at the pinned base are exactly `.lockedfiles:5-18`:
`contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
`docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
`docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
`.github/workflows/*`, `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`,
`.lockedfiles`, `.gitignore`, and `AGENTS.md` (`.lockedfiles:1-18`). None of
the deliverable paths or support/test paths matches any protected glob; all
work is under `products/video-call-evaluation-v5/`. `lib/contracts/**` is
imported verbatim and never edited (ticket constraint; architecture lane
assignment at `docs/tickets/01a2b8f8-e483-73de-8b1b-ec28a3167381/spec.md:60-61`).

## 2. Baseline evidence for modified and planned files

### 2.1 `app/page.tsx` (modified)

- Pinned base exists as a client entry point with fail-closed local form state
  only: `"use client"` at `app/page.tsx:18`, `useState` imports/state at
  `app/page.tsx:20,63-74`.
- Fail-closed readiness constant (`capturePermitted: false`,
  `reason: "unverifiable_configuration"`, epoch window) at
  `app/page.tsx:36-47`.
- Initial source selections (microphone required, camera/screen unselected) at
  `app/page.tsx:49-54`; initial `not_requested` states at
  `app/page.tsx:56-61`.
- Base page renders only `SetupView` and issues no fetch, storage, or capture
  calls by design; its own header comment records that vertical integration
  owns the wiring at `app/page.tsx:4-15`.
- While rendering the entry point, the base page must remain request-free
  under static rendering: `tests/presentation.test.tsx:1158-1169` and
  `tests/foundation-config.test.ts:170-179` assert
  `renderToStaticMarkup(createElement(HomePage))` calls no `fetch`. The wired
  application preserves this by issuing initial readiness only from a client
  effect after mount.

### 2.2 `components/RehearsalApp.tsx` (new)

Absent at the pinned base. `components/` at the pinned base contains only the
C1 presentational directories `setup/`, `interview/`, `states/`, `report/`.
The presentational boundary test scans every file under `components/` for
fetch, `/api/`, React state/effect hooks, browser globals, and the
`provider_blocked` literal exactly once only in `SetupView`
(`tests/presentation.test.tsx:1030-1078`). Integration orchestration therefore
lives outside `components/` (new `lib/integration/**` modules consumed by the
thin `RehearsalApp` view mapper), preserving every presentational assertion
without editing or weakening that suite. `RehearsalApp` itself contains no
route literal, no fetch call, and no `provider_blocked` literal.

### 2.3 `app/api/sessions/[id]/report/route.ts` (new)

Absent at the pinned base. The pinned base ships exactly six route handlers:
`app/api/readiness/route.ts` and five session routes, asserted as an exact
registry at `tests/foundation-config.test.ts:181-194`. This ticket explicitly
adds the report route; the registry assertion is updated to include the
ticket-authorized route while continuing to reject any unlisted route handler.

### 2.4 Referenced route and helper files (read-only)

- `app/api/sessions/_lib/global-runtime.ts:78-95` resolves the process-scoped
  runtime singleton and fails closed when ports are unbound.
- `app/api/sessions/_lib/runtime.ts:56-103` defines the five required server
  ports and the `SessionRuntime` surface; `createSessionRuntime` at
  `app/api/sessions/_lib/runtime.ts:191-278` composes repository, cookie
  authority, session authority with injected `evaluator`/`evidenceReader`
  (`runtime.ts:227-241`), relay gateway, and the server-runtime guard.
- `app/api/sessions/_lib/handler.ts:78-89` maps authentication failures to
  closed envelopes and clears both cookies with `Max-Age=0` on process loss.
- `app/api/sessions/_lib/auth.ts:94-131` authenticates session-scoped routes
  with the hash-only session cookie, returns `session_not_found`,
  `session_expired`, or `process_loss`, binds the URL session id
  (`auth.ts:127-129`), and never consumes a capability.
- `app/api/sessions/[id]/snapshot/route.ts:6-26` is the Next.js route shape
  reused by the report route: `runtime = "nodejs"`, injected handler bound to
  `getGlobalSessionRuntime`, `await context.params`, string id guard, and
  `internalErrorResponse()` catch-all.

## 3. Route envelopes and HTTP status semantics

- Frozen success/failure envelopes: `ApiSuccess<T>` at
  `lib/contracts/index.ts:233`, `ApiFailure` (closed `code`, `retryable`,
  non-empty `nextActions`, safe `message`) at `lib/contracts/index.ts:235-247`,
  union `ApiResponse<T>` at `lib/contracts/index.ts:249`.
- Closed `ErrorCode` tuple includes `report_not_ready` and `report_expired` at
  `lib/contracts/index.ts:144-161` (lines `157-158`).
- Closed status mapping is exhaustive over `ErrorCode`: `report_not_ready`
  maps to `409` and `report_expired` maps to `410` at
  `app/api/sessions/_lib/envelope.ts:29-45` (`:42-43`); every response carries
  `Cache-Control: no-store` (`envelope.ts:99-106`).
- `successResponse` wraps `{ ok: true, data }` at
  `app/api/sessions/_lib/envelope.ts:117-127`; `failureResponse` validates the
  closed failure shape and maps status at `envelope.ts:134-143`; non-closed
  failures collapse to safe 500 `internal_error` at `envelope.ts:108-115,156-159`.
- Session-scoped route contracts consumed by the shell:
  - `POST /api/readiness` returns the raw `ReadinessDecision` (no envelope) with
    no-store: at `app/api/readiness/route.ts:14-20` and handler contract at
    `app/api/readiness/_lib/handler.ts:1-158`; decision shape at
    `lib/contracts/index.ts:257-263`.
  - `POST /api/sessions` returns a `SessionCreationResponse` envelope
    (`lib/contracts/index.ts:276-284`; request shape `:266-273`) and emits
    cookies via `app/api/sessions/route.ts:13-21` / `handler.ts:119-162`.
  - `POST /api/sessions/{id}/commands` returns `SessionCommandResponse`
    (`lib/contracts/index.ts:333-342`) with successor capability and
    post-mutation generation; route `app/api/sessions/[id]/commands/route.ts:10-24`.
  - `GET /api/sessions/{id}/recovery` returns `RecoveryResponse`
    (`lib/contracts/index.ts:345-348`); route
    `app/api/sessions/[id]/recovery/route.ts:10-24`.
  - `GET /api/sessions/{id}/snapshot` returns `SnapshotResponse`
    (`lib/contracts/index.ts:351-365`); route
    `app/api/sessions/[id]/snapshot/route.ts:10-26`.
  - `POST /api/sessions/{id}/relay` accepts `RelayEnvelope`
    (`lib/contracts/index.ts:379-386`) and returns `RelayAcceptedResponse`
    (`lib/contracts/index.ts:388-391`); route
    `app/api/sessions/[id]/relay/route.ts:10-24`.
  - `GET /api/sessions/{id}/report` returns `ReportResponse = ReportRecord`
    (`lib/contracts/index.ts:393-394`, record shape `:565-576`).

## 4. Report-status semantics at the pinned base

- Contract route semantics: "Returns report only while unexpired and
  authorized. Retrieval never extends capability, evidence, report, or
  retention expiry. Authorized but incomplete returns `report_not_ready`;
  expired report returns `report_expired` with only valid next actions"
  (`docs/tickets/01a2b8f8-e483-73de-8b1b-ec28a3167381/spec.md:123`).
- Session authority runs the injected evaluator only in phase
  `evaluation_authorized`; success sets `record.phase = "report_ready"` and
  `record.reportId` (`lib/session/authority.ts:769-835`, specifically
  `:819-820`). Evaluator failure truthfully moves to `evaluation_failed` with
  `reportId: null` and a closed `internal_error` failure carrying
  `retry_evaluation` (`authority.ts:779-795`). No report success is fabricated.
- Session records carry `reportId: ReportId | null` and phase; report content
  is not stored in the session record (`lib/contracts/index.ts:443-461`).
- Retention expiry for reports is authoritative in Lane C:
  `isReportExpired` at `lib/retention/expiry.ts:121-136` (deadline is the
  earlier of `expiresAtServer` and `createdAtServer + 24h`). Evaluation also
  fixes report creation/expiry timestamps and exposes a frozen report store
  (`lib/evaluation/report.ts:233-235,257-275`;
  `lib/evaluation/report-store.ts:14-29,44-76`).
- Session authentication resolves the session cookie in the repository and
  fails closed: `lib/session/repository.ts:210-219,255-279`;
  `app/api/sessions/_lib/auth.ts:98-131`. Expired sessions return
  `session_expired`; missing/foreign cookies return `session_not_found`;
  another process epoch returns `process_loss` and clears cookies
  (`auth.ts:81-92,114-129`).
- The report route therefore authenticates the session cookie, derives
  authority state from the existing runtime, invokes
  `authority.runAuthorizedEvaluation` only for `evaluation_authorized`, reads
  the report recorded by the runtime evaluator seam, evaluates expiry with the
  Lane C retention function, and emits only the frozen envelopes above.
  Runtime composition records a report returned by the injected evaluator only
  when `report.sessionId` matches the evaluated session; no domain logic is
  duplicated in the route. Completion statuses are `200` success,
  `409` `report_not_ready`, and `410` `report_expired`; auth and unexpected
  failures reuse the existing closed mappings.

## 5. View contracts and rendering ownership

- `SetupViewProps` at `components/setup/SetupView.tsx:46-64` accepts topic,
  preset, duration, spend cap, source selections/states, `ReadinessDecision`,
  optional next actions, and callbacks (`onRecheckReadiness`, `onStart`,
  `onNextAction`, etc.). SetupView alone renders the blocked-provider notice:
  `state="provider_blocked"` at `components/setup/SetupView.tsx:175-184`
  inside the non-permitted readiness branch `:164-185`; permitted readiness
  uses `data-readiness="permitted"` (`:164-173`). Capture controls and Start
  are gated by `capturePermitted` (`components/setup/SetupView.tsx:148,341-345`).
- `InterviewViewProps` at `components/interview/InterviewView.tsx:32-44`
  accepts authoritative `phase`, bounds, elapsed/trusted/in-flight cents,
  warning/limit/connection states, per-source states, and
  `endSessionDisabled`/`onEndSession`; the authoritative phase is rendered at
  `components/interview/InterviewView.tsx:163-168` and end control at
  `:170-177`.
- `StateViewProps` at `components/states/StateViews.tsx:109-115` accepts a
  closed `StateSurface`, optional title/message/next actions, and
  `onNextAction`; rose/amber surfaces are defined at `StateViews.tsx:13-107`.
- `ReportViewProps` at `components/report/ReportView.tsx:23-26` accepts a
  `ReportRecord` and evidence records; the view renders report sections and
  evidence anchors from those props only (`ReportView.tsx:115-234`).
- The presentational boundary is enforced at
  `tests/presentation.test.tsx:1030-1078` (no wiring/hooks/API literals under
  `components/`, `provider_blocked` literal exactly once in `SetupView`).

## 6. Client/server boundaries

- `app/page.tsx` and the C1 views are `"use client"`
  (`app/page.tsx:18`, `components/setup/SetupView.tsx:13`,
  `components/interview/InterviewView.tsx:11`), while route handlers and the
  session runtime are server-only: `assertServerRuntime` rejects browser
  globals at `app/api/sessions/_lib/runtime.ts:120-132`, and all route modules
  export `runtime = "nodejs"` (e.g., `app/api/sessions/[id]/snapshot/route.ts:10`,
  `app/api/readiness/route.ts:14`).
- Client orchestration talks only to the documented `/api/**` contracts over
  `fetch`, validates response envelopes/decision shapes at the boundary, and
  never imports server runtime modules. The report route is server-only and
  reuses `_lib/auth`, `_lib/envelope`, `_lib/global-runtime`, and the existing
  session runtime.
- Capabilities are browser-memory-only contract values
  (`lib/contracts/index.ts:401-407`); the shell never writes browser storage
  (forbidden at `tests/presentation.test.tsx:1037-1040`).

## 7. Frozen-contract and toolchain checks

- No edits to `lib/contracts/**`, lane-owned domain libraries
  (`lib/capability/**`, `lib/session/**`, `lib/spend/**`, `lib/relay/**`,
  `lib/capture/**`, `lib/evidence/**`, `lib/evaluation/**`, `lib/retention/**`,
  `lib/observability/**`, `lib/readiness/**`, `lib/provider-facts/**`), or
  `config/test-commands.v2.toml`.
- Registered v5 commands are unchanged (`config/test-commands.v2.toml:139-153`):
  `pnpm install --frozen-lockfile --ignore-workspace`, `pnpm run build`,
  `pnpm run test`, `pnpm run lint`.
- Scripts are `test = vitest run` and `lint = eslint . --max-warnings=0 && tsc --noEmit`
  in `products/video-call-evaluation-v5/package.json:9-15`; Vitest discovers
  `tests/**/*.test.{ts,tsx}`, `lib/**/*.test.ts`, and
  `app/**/*.test.{ts,tsx}` (`vitest.config.ts:12-18`).
- No dependency is added by this ticket; the stage ticket names no permitted
  new dependency. All implementation uses existing pinned packages
  (`package.json:16-34`) and repository modules.
- Frozen-contract conflicts found during preflight: none. The only existing
  verification registry touched is the exact route-handler expectation at
  `tests/foundation-config.test.ts:181-194`, which must name the newly
  ticket-authorized report route; the assertion remains exact and still
  rejects any unlisted route.

## 8. Planned traceability map

| Requirement | Implementation | Planned tests |
| --- | --- | --- |
| Verified facts before implementation | this report, sections 1-8 | read from pinned-base tree |
| `/` renders complete wired participant app through `RehearsalApp`, no placeholder text/success labels | `app/page.tsx`, `components/RehearsalApp.tsx` | `tests/rehearsal-app.test.tsx` |
| Shell maps setup/interview/state/report and preserves pending/error/expired; delayed responses never become optimistic success | `lib/integration/rehearsal-controller.ts`, `lib/integration/rehearsal-transport.ts`, hook | `tests/rehearsal-controller.test.ts`, `tests/rehearsal-transport.test.ts`, `tests/rehearsal-app.test.tsx` |
| `provider_blocked` rendered exactly once during setup only by `SetupView` | `RehearsalApp` passes readiness to `SetupView`; no shell literal | `tests/rehearsal-app.test.tsx`, unchanged `tests/presentation.test.tsx` |
| Thin `GET /api/sessions/[id]/report` adapter with completed/`report_not_ready`/`report_expired` envelopes and verified statuses | `app/api/sessions/[id]/report/route.ts`, `app/api/sessions/_lib/report.ts`, runtime report recording | `app/api/sessions/report.test.ts` |
| No edits to `lib/contracts/**`, lane domain libraries, or `config/test-commands.v2.toml` | no edits | `git diff --name-only` verification |

## 9. Implementation and executed validation (appended after implementation)

Implemented files under `products/video-call-evaluation-v5/`:

- `app/page.tsx` — renders `RehearsalApp`; no placeholder text, no direct route
  access, no duplicate blocked-provider notice.
- `components/RehearsalApp.tsx` — view mapper over the orchestration binding;
  imports `SetupView`, `InterviewView`, `StateView`, and `ReportView`, renders
  no `provider_blocked` literal, and keeps route/state logic outside the
  presentational component tree.
- `lib/integration/rehearsal-transport.ts` — typed `fetch` mapping for
  `POST /api/readiness`, `POST /api/sessions`,
  `POST /api/sessions/{id}/commands`, `GET /api/sessions/{id}/recovery`,
  `GET /api/sessions/{id}/snapshot`, `POST /api/sessions/{id}/relay`, and
  `GET /api/sessions/{id}/report`, with closed-envelope/response validation
  and URL-encoded session paths.
- `lib/integration/rehearsal-controller.ts` — guarded orchestration state
  machine for setup, active interview, truthful state surfaces, recovery, and
  report; pending/error/expired states are explicit and request tokens plus a
  session epoch discard delayed or stale responses.
- `lib/integration/use-rehearsal-app.ts` — React binding (`useSyncExternalStore`,
  mount-time readiness start, 15-second snapshot reconciliation interval).
- `app/api/sessions/_lib/report.ts` and
  `app/api/sessions/[id]/report/route.ts` — thin report handler and Next.js
  route over existing auth/envelope/runtime seams; `app/api/sessions/_lib/runtime.ts`
  records evaluator reports per session and exposes the read-only
  `SessionReportReader` without changing evaluator identity or expiry;
  `app/api/sessions/_lib/index.ts` exports the report handler factory.
- `tests/foundation-config.test.ts` — exact route registry updated to include
  the ticket-authorized report route; no other route is accepted.
- New deterministic suites: `app/api/sessions/report.test.ts`,
  `tests/rehearsal-transport.test.ts`, `tests/rehearsal-controller.test.ts`,
  `tests/rehearsal-app.test.tsx`, `tests/rehearsal-app-views.test.tsx`.

Executed validation from `products/video-call-evaluation-v5` in the
registered order (`config/test-commands.v2.toml:139-153`):

- `pnpm install --frozen-lockfile --ignore-workspace` — exit 0, 408 packages
  reused from the shared store, 0 downloads.
- `pnpm run test` — exit 0, 41 test files passed, 805 tests passed.
- `pnpm run lint` — exit 0 (`eslint . --max-warnings=0 && tsc --noEmit`).
- `pnpm run build` — exit 0; Next.js 16.5.3 compiled, TypeScript finished,
  5/5 static pages generated, and `/api/sessions/[id]/report` listed as a
  dynamic route.

Changed-path audit (`git status --short` / `git diff --name-only`): no path
matches `.lockedfiles:5-18`; `lib/contracts/**`, every existing lane domain
library under `lib/`, and `config/test-commands.v2.toml` are unmodified.
No frozen-contract or lane-contract conflict was encountered, so no
escalation branch was triggered.
