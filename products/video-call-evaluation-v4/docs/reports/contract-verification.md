# Contract verification — MAMBO-4752-15-A

Access date: 2026-12-27. Pinned base:
`f69ac12437ce8cdc9f207b05515cf41f9284f2c8` (`git rev-parse HEAD`; working
tree clean apart from the stage-plumbing directory before any edit in this
take). Every `file:line` citation below was read directly from the pinned-base
tree in this take. Only `products/video-call-evaluation-v4/` files and shared
repository tooling/configuration were inspected; no sibling product source
(`products/video-call-evaluation`, `-v2`, `-v3`) was read.

**Outcome: PARKED.** The consumed `server-bootstrap-seam` is absent at the
pinned base. Per the ticket's seam contract — "approved startup seam used to
arm `ensureExpiryScheduler()`; if absent, A parks after committing the
contract-verification record" — this take commits this record only.
`products/video-call-evaluation-v4/lib/retention/expiry.ts` and
`products/video-call-evaluation-v4/lib/retention/expiry.test.ts` are not
created, and no substitute startup seam is invented.

## 1. C0 shared contract package

### 1.1 Module identity and observed specifiers

- No standalone C0 package manifest exists in the workspace at the pinned
  base: the only `package.json` files are the product manifests and
  `contracts/tests/package.json`. The C0 shared contract surface consumed by
  this product is the TypeScript module
  `products/video-call-evaluation-v4/lib/contracts/index.ts`.
- Module specifiers observed in consumers:
  - `../contracts` from `lib/**` modules and colocated `lib/**` suites;
  - `../../../lib/contracts`, `../../../../lib/contracts`,
    `../../../../../lib/contracts`, and `../../../../../../lib/contracts` from
    `app/api/**` route handlers and route tests;
  - `../../lib/contracts` from `components/**`;
  - `../lib/contracts` from `tests/**`;
  - the TypeScript path alias `@/lib/contracts` is configured by
    `tsconfig.json:12-14` (`"@/*": ["./*"]`); no existing consumer uses it.

### 1.2 Exported symbols observed

All symbols are exported from `lib/contracts/index.ts`:

| Exported symbol | Kind | Line |
|---|---|---|
| `ReadinessSchemaVersion`, `SessionSchemaVersion`, `RelaySchemaVersion`, `UsageSchemaVersion`, `EvidenceSchemaVersion`, `ReportSchemaVersion` | literal schema-version types (`readiness.v1`, `session.v1`, `relay.v1`, `usage.v1`, `evidence.v1`, `report.v1`) | `:10-15` |
| `ReadinessRequest`, `ReadinessState`, `ReadinessReason`, `ReadinessDecision` | readiness envelope types and closed reason vocabulary | `:17`, `:22`, `:24`, `:38` |
| `CreateSessionRequest`, `CreateSessionResponse` | session create envelope types | `:57`, `:66` |
| `LifecycleAction`, `LifecycleMutationRequest`, `LifecycleMutationResponse` | lifecycle mutation envelope types | `:77`, `:83`, `:94` |
| `Phase`, `SettlementState`, `LimitView`, `SourceState` | domain enums and limit view | `:103`, `:117`, `:124`, `:134` |
| `RecoveryView`, `SessionSnapshot` | read-only recovery/snapshot envelopes | `:143`, `:157` |
| `RelayKind`, `RelaySource`, `RelayEnvelope` | relay enums and envelope | `:170`, `:172`, `:174` |
| `ProviderUsageEvent`, `LedgerEntry` | usage/ledger envelope types | `:184`, `:194` |
| `EvidenceKind`, `EvidenceRecord` | evidence kind enum and record shape | `:206`, `:211` |
| `ReportItemKind`, `ReportItem`, `Report` | report kind enum, item, and report shapes | `:224`, `:226`, `:233` |
| `ErrorCode` | shared closed error taxonomy | `:248-277` |
| `MetricName` | shared closed metric-name vocabulary (includes `retention_expiries_total`) | `:279-292` |
| `MetricUnit` | `count \| seconds` | `:294` |
| `AllowlistedMetricLabels` | allowlisted metric label keys including `class` | `:296-303` |
| `AllowlistedLogField`, `AllowlistedLogEvent` | allowlisted structured-log fields and event shape | `:305-319`, `:321-336` |
| `noopLog` | C0 no-op observability seam function | `:342` |

Relevant shared values for the retention core were observed verbatim:

- `ErrorCode` includes `SESSION_EXPIRED` (`:258`), `EVIDENCE_INVALID`
  (`:269`), `REPORT_EXPIRED` (`:270`), `RATE_LIMITED` (`:276`), and
  `MALFORMED_INPUT` (`:277`).
- `MetricName` includes `retention_expiries_total` (`:292`) and
  `AllowlistedMetricLabels` includes `class?: string` (`:302`).
- The shared vocabulary defines no retention-class union (`report | evidence |
  operational`); the ticket's `retention-ttl-constants` provides seam declares
  it locally.

**Status: present and usable as an opaque public typed surface.** No shared
symbol needed by the ticket's retention core is missing from C0.

## 2. Dependency public entry points

Observed public module specifiers and exported symbols in
`products/video-call-evaluation-v4/` at the pinned base (MAMBO-4752-14 and
prior product modules). All are typed TypeScript module exports; no sibling
product source was consulted.

### 2.1 Session reads

| Module specifier | Exported symbol | File:line |
|---|---|---|
| `lib/session/repository` | `SessionRepository` (`getSession` at `:237`, `createSession` at `:157`, `transition` at `:263`, `currentProcessEpoch` at `:137`, `simulateProcessLoss` at `:146`) | `lib/session/repository.ts:69` |
| `lib/session/repository` | `SessionRecord`, `SessionResult`, `CreateSessionInput`, `RepositoryOptions` (types) | `lib/session/lifecycle.ts:75`, `:93`, `:97`, `:103` |
| `lib/session/lifecycle` | `parseSessionInstantMs`, `readSessionBounds`, `isTerminalPhase`, `LIFECYCLE_TRANSITION_TABLE`, `applyTransition`, `canRetryEvaluation`, `DEFAULT_SESSION_TTL_MS = 24h` | `lib/session/lifecycle.ts:175`, `:205`, `:224`, `:275`, `:385`, `:367`, `:38` |
| `lib/session/read-only-route` | `loadReadOnlySessionView`, `authorizeReadOnlyRequest`, `readRecoveryCookieValue`, `readReadOnlySessionId`, `ReadOnlySessionView`, `ReadOnlySessionLoadResult` | `lib/session/read-only-route.ts:503`, `:304`, `:152`, `:127`, `:470`, `:479` |

### 2.2 Report reads

| Module specifier | Exported symbol | File:line |
|---|---|---|
| `lib/evaluation/reportBuilder` | `Report`, `ReportItem`, `ReportItemKind`, `validateReport`, `validateReportItem`, `validateEvidenceRecord`, `buildReport`, `REPORT_MAX_AGE_MS = 24h` | `lib/evaluation/reportBuilder.ts:73`, `:68`, `:51`/`lib/contracts/index.ts:224`, `:1073`, `:996`, `:542`, `:1266`, `:86` |
| `lib/evaluation/engine` | `requestEvaluation`, `EvaluationResponse`, `EvaluationDependencies`, `EvaluationError` | `lib/evaluation/engine.ts:839`, `:242`, `:222`, `:137` |

Observation: no report store or report-by-id read helper exists in the pinned
tree; report persistence/retrieval is not part of MAMBO-4752-14's public
surface. The ticket's `retrieval-helpers-readonly` provides seam names the
read-only report/evidence retrieval helpers that the retention core would own.

### 2.3 Evidence reads

| Module specifier | Exported symbol | File:line |
|---|---|---|
| `lib/evidence/store` | `EvidenceStore` (`add` at `:141`, `get` at `:191`), `EvidenceCandidate`, `EvidenceStoreOptions` | `lib/evidence/store.ts:122`, `:57`, `:46` |
| `lib/evidence/validity` | `validateEvidence`, `EvidenceRecord`, `EvidenceKind`, `EvidenceSessionFixture`, `EvidenceError`, `EvidenceResult`, `EvidenceInvalidReason`, `EVIDENCE_MAX_LIFETIME_MS = 24h` | `lib/evidence/validity.ts:439`, `:51`, `:51`, `:145`, `:82`, `:88`, `:66`, `:57` |

### 2.4 Recovery-cookie verification and capability head

| Module specifier | Exported symbol | File:line |
|---|---|---|
| `lib/capability/recovery` | `RecoveryAuthority` (`verifyRecoveryCookie` at `:380`, `recover` at `:392`, `issueCookie` at `:290`), `RECOVERY_COOKIE_NAME`, `RECOVERY_COOKIE_TOKEN_LENGTH`, `RecoveryAuthorityOptions` | `lib/capability/recovery.ts:232`, `:49`, `:52`, `:175` |
| `lib/capability/chain` | `CapabilityChain` (`readHeadForRecovery` at `:406`, `issueInitial` at `:283`, `consume` at `:357`, `supersedeHead` at `:380`, `revokeSession` at `:393`) | `lib/capability/chain.ts:236` |

### 2.5 Rate limiter

| Module specifier | Exported symbol | File:line |
|---|---|---|
| `lib/capability/recovery` | `RateLimiter` (injected `admit(sessionId)`) | `lib/capability/recovery.ts:114` |
| `lib/session/read-only-route` | `createFixedWindowRateLimiter`, `FixedWindowRateLimiter`, `FixedWindowRateLimiterOptions` | `lib/session/read-only-route.ts:259`, `:235`, `:243` |

### 2.6 Clock

| Module specifier | Exported symbol | File:line |
|---|---|---|
| `lib/session/runtime` | `runtimeNowMs`, `runtimeNowIso` (the shared injected server clock) | `lib/session/runtime.ts:143`, `:153` |
| `lib/capability/recovery` | `Clock` (`{ now(): string }`) | `lib/capability/recovery.ts:91` |
| `lib/session/lifecycle` / `lib/evidence/store` | injected `now: () => string` options (`RepositoryOptions.now`, `EvidenceStoreOptions.now`) | `lib/session/lifecycle.ts:103-105`, `lib/evidence/store.ts:46-47` |

### 2.7 Metrics and logger

| Module specifier | Exported symbol | File:line |
|---|---|---|
| `lib/observability/metrics` | `createMetricsRegistry`, `MetricsRegistry` (`increment` at `:177`), `CounterMetricName`, `MetricLabelsByName`, `MetricsSnapshot` | `lib/observability/metrics.ts:527`, `:176`, `:65`, `:100`, `:167` |
| `lib/observability/logger` | `createLogger`, `createInMemoryLogSink`, `createObservability`, `LogSink`, `Logger` | `lib/observability/logger.ts:353`, `:452`, `:517`, `:176`, `:194` |

`retention_expiries_total{class}` is already registered in the shared metric
definitions with label `class` (`lib/observability/metrics.ts:344-348`) and
consumed through `MetricsRegistry.increment`.

### 2.8 Error envelopes

| Module specifier | Exported symbol | File:line |
|---|---|---|
| `lib/contracts` | `ErrorCode` | `lib/contracts/index.ts:248-277` |
| `lib/session/read-only-route` | `readOnlyErrorResponse`, `ReadOnlyRouteErrorCode` | `lib/session/read-only-route.ts:109`, `:72` |
| `lib/evidence/validity` | `EvidenceError`, `EvidenceResult` | `lib/evidence/validity.ts:82`, `:88` |
| `lib/evaluation/reportBuilder` | `ReportValidationError`, `ReportValidationResult`, `ReportErrorCode` | `lib/evaluation/reportBuilder.ts:298`, `:340`, `:289` |

## 3. Absent approved contract that causes parking

### 3.1 `server-bootstrap-seam` — ABSENT

The ticket consumes an approved startup seam at which `ensureExpiryScheduler()`
would be armed once per server process. No such approved seam exists in the
pinned-base product tree:

- The complete product root at the pinned base contains no
  `instrumentation.ts` / `instrumentation.js` (the Next.js server startup
  hook) and no bootstrap/startup module:
  `git ls-tree -r --name-only HEAD products/video-call-evaluation-v4` lists only
  `.gitignore`, `app/`, `components/`, `docs/`, `eslint.config.mjs`, `lib/`,
  `next.config.ts`, `package.json`, `playwright.config.ts`, `pnpm-lock.yaml`,
  `postcss.config.mjs`, `tailwind.config.ts`, `tests/`, `tsconfig.json`, and
  `vitest.config.ts`.
- The complete `app/` tree is `app/layout.tsx`, `app/page.tsx`,
  `app/globals.css`, and the six route modules under `app/api/`
  (`readiness/check`, `sessions`, `sessions/[id]/lifecycle`,
  `sessions/[id]/recovery`, `sessions/[id]/relay/envelope`,
  `sessions/[id]/snapshot`) plus two colocated route suites.
  `app/layout.tsx:1-16` contains only metadata and `RootLayout`;
  `app/page.tsx:1-8` is a static placeholder; neither runs server startup work.
- `next.config.ts:1-7` sets only `reactStrictMode: true`.
- `package.json:9-16` defines only `dev`, `build`, `start`, `test`, `lint`, and
  `test:browser`; no bootstrap/startup script exists.
- `lib/session/runtime.ts:143-188` is a lazily evaluated module-scope
  singleton composition imported by route handlers (it exports `runtimeNowMs`,
  `runtimeNowIso`, `sessionRepository`, `capabilityChain`, and
  `recoveryAuthority`, plus test-seam keys). It has no `register`, `start`, or
  `init` function and is not a process-startup seam.
- A repository search of v4 source and docs for `instrumentation`,
  `bootstrap`, `startup`, `initialize`, and `register(` found no approved
  startup seam and no documentation designating one.

Consequence: `ensureExpiryScheduler()` has no approved invocation point at
server startup. Inventing one (for example adding a new `instrumentation.ts`
or mutating an existing route/runtime module) would be an unapproved seam
change outside the ticket's contract. Per the ticket, this take commits this
record and parks.

### 3.2 Other dependency-surface observations (not parking causes)

- `filesystem-adapter`: no pre-existing filesystem adapter module exists under
  `products/video-call-evaluation-v4/lib/` (the only `node:fs` imports are in
  tests that read source text for hygiene assertions). The ticket's
  `file-operational-journal` provides seam declares the journal
  "over injected filesystem adapter + path", so the injected adapter port is
  part of the retention core's own provided surface, not an absent approved
  dependency contract.
- `clock`, `metrics-sink`, and the C0 metric/log/error vocabularies are
  present as recorded in §1 and §2.
- `dependency-public-entrypoints` (MAMBO-4752-14 and prior product modules) are
  present as recorded in §2, with the noted absence of a pre-existing report
  store/read helper (a `retrieval-helpers-readonly` provides seam of this
  ticket).

## 4. `.lockedfiles` status

`.lockedfiles:5-18` lists the complete protected glob set:

| Line | Glob |
|---|---|
| `.lockedfiles:5` | `contracts/schemas/*` |
| `.lockedfiles:6` | `contracts/tests/*` |
| `.lockedfiles:7` | `docs/policies/*` |
| `.lockedfiles:8` | `docs/architecture/adr/*` |
| `.lockedfiles:9` | `docs/architecture/reference-architecture.md` |
| `.lockedfiles:10` | `docs/critiques/*` |
| `.lockedfiles:11` | `docs/tickets/phase-1/*` |
| `.lockedfiles:12` | `.agent/workflows/*` |
| `.lockedfiles:13` | `.github/workflows/*` |
| `.lockedfiles:14` | `infra/plane-b/*` |
| `.lockedfiles:15` | `infra/plane-b/sudoers.d/*` |
| `.lockedfiles:16` | `.lockedfiles` |
| `.lockedfiles:17` | `.gitignore` |
| `.lockedfiles:18` | `AGENTS.md` |

Per-deliverable status:

- `products/video-call-evaluation-v4/docs/reports/contract-verification.md` —
  **not matched** by any glob; created by this take.
- `products/video-call-evaluation-v4/lib/retention/expiry.ts` — **not matched**
  by any glob; not created by this take (parked). The `lib/retention/`
  directory is absent at the pinned base (`git ls-tree` over
  `products/video-call-evaluation-v4/lib` shows no `retention` path).
- `products/video-call-evaluation-v4/lib/retention/expiry.test.ts` — **not
  matched** by any glob; not created by this take (parked).

The protected globs are repository-root paths; the product-local
`docs/reports/` and `lib/retention/` paths match none of them. No locked file
was created, modified, or deleted in this take.

## 5. Test discovery and registered commands

### 5.1 Registered commands

`config/test-commands.v2.toml:114-128` registers four ordered commands for
`cwd = "products/video-call-evaluation-v4"`:

1. install — `pnpm install --frozen-lockfile --ignore-workspace`
   (`:114-116`);
2. build — `pnpm run build` (`:118-120`);
3. test — `pnpm run test` (`:122-124`);
4. lint — `pnpm run lint` (`:126-128`).

`products/video-call-evaluation-v4/package.json:9-16` maps `build` to
`next build` (`:11`), `test` to `vitest run` (`:13`), and `lint` to
`eslint . --max-warnings=0 && tsc --noEmit` (`:14`); `packageManager` pins
`pnpm@10.34.10` (`:5`) and `engines.node` requires `>=20.9.0` (`:6-8`).

### 5.2 Test discovery

`products/video-call-evaluation-v4/vitest.config.ts:24-30` collects
`tests/**/*.test.{ts,tsx}` (`:25`), `lib/**/*.test.{ts,tsx}` (`:26`),
`app/**/*.test.{ts,tsx}` (`:27`), and `components/**/*.test.{ts,tsx}` (`:28`),
excluding only `tests/browser/**` (`:30`). A ticket-listed colocated suite at
`lib/retention/expiry.test.ts` therefore matches the `lib/**` include glob and
would be discovered by the registered `pnpm run test` command with no harness
or configuration change. At the pinned base, `pnpm exec vitest list` enumerated
836 test entries across 21 test files.

### 5.3 Executed verification record

Executed from `products/video-call-evaluation-v4` against the pinned-base tree
(the only change in this take is this Markdown record, which no check reads):

| Step | Command | Result |
|---|---|---|
| deterministic install | `pnpm install --frozen-lockfile --ignore-workspace` | exit 0 — lockfile up to date; no dependency added |
| build | `pnpm run build` | exit 0 — Next.js 16.5.3 production build compiled successfully, TypeScript check finished, 5 static pages generated |
| test | `pnpm run test` | exit 0 — `Test Files  21 passed (21)`, `Tests  1353 passed (1353)` |
| lint | `pnpm run lint` | exit 0 — `eslint . --max-warnings=0 && tsc --noEmit` produced no warnings or errors |

No harness configuration, CI, or verification registry was edited; no test was
deleted, renamed, skipped, ignored, or weakened; no dependency was added.

## 6. Parking statement

- Status: **PARKED (no implementation commit beyond this record).**
- Blocking absence: approved `server-bootstrap-seam` for arming
  `ensureExpiryScheduler()` at server startup (§3.1).
- Delivered in this take: this contract-verification record only.
- Not delivered in this take (blocked by the absent seam): retention TTL
  constants, `effectiveExpiry`, `FileOperationalJournal`, the expiry sweeps,
  the process-wide scheduler and its startup arming, read-only retrieval
  helpers, and expiry tombstones in
  `products/video-call-evaluation-v4/lib/retention/expiry.ts`, plus their
  colocated suite `products/video-call-evaluation-v4/lib/retention/expiry.test.ts`.
- Required to unblock: an approved startup seam (a documented, ratified server
  startup entry point in the v4 product) that may invoke
  `ensureExpiryScheduler()`, or an explicit operator-ratified seam decision.
