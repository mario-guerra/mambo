# Verified facts — MAMBO-4752-05-01 (C4 session repository & lifecycle machine)

Access date: 2026-12-25. Pinned base: `2e365e8` (working tree checked
before any edit in this take). Every `file:line` citation below was read
directly from this repository tree.

## 1. Deliverable scope and target-file state

Deliverable paths from the ticket:

- `products/video-call-evaluation-v4/docs/reports/MAMBO-4752-05-verified-facts.md`
  (this report).
- `products/video-call-evaluation-v4/lib/session/repository.ts` — **absent at
  the pinned base** (`ls products/video-call-evaluation-v4/lib` listed only
  `contracts`, `provider-facts`, `readiness`; `git ls-files
  products/video-call-evaluation-v4/lib/session` printed nothing). Created in
  this take.
- `products/video-call-evaluation-v4/lib/session/lifecycle.ts` — **absent at
  the pinned base**. Created in this take.

Colocated tests were added through the existing Vitest collection seam (no
harness edit): `lib/session/lifecycle.test.ts` and
`lib/session/repository.test.ts` (`products/video-call-evaluation-v4/vitest.config.ts:19`
already includes `lib/**/*.test.{ts,tsx}`). No HTTP route was added or
modified; the only existing product paths touched are new files under
`lib/session/` and this report.

Target files declare no new dependency and import only:

- `../contracts` for the shared types (`products/video-call-evaluation-v4/lib/contracts/index.ts:58-60`,
  `:77-81`, `:103-122`, `:248-277`).
- `./lifecycle` from `repository.ts`, and `node:crypto` (`randomUUID`) for the
  default opaque session-id generator.

## 2. Canonical contract literals (read before editing)

- `products/video-call-evaluation-v4/lib/contracts/index.ts:103-115`:
  `Phase` is the closed union `admitted | active | ending | settling |
  settled | released | unsettled | evaluating | evaluation_failed |
  report_ready | expired | lost`.
- `products/video-call-evaluation-v4/lib/contracts/index.ts:117-122`:
  `SettlementState` is `none | pending | settled | released |
  blocked_unsettled`.
- `products/video-call-evaluation-v4/lib/contracts/index.ts:77-81`:
  participant `LifecycleAction` is `start | end | request_evaluation |
  retry_evaluation`.
- `products/video-call-evaluation-v4/lib/contracts/index.ts:248-277`:
  `ErrorCode` includes `ILLEGAL_TRANSITION` (`:256`),
  `SESSION_NOT_FOUND` (`:257`), `SESSION_EXPIRED` (`:258`),
  `SESSION_LOST` (`:259`), `EVALUATION_RETRY_EXHAUSTED` (`:268`), and
  `MALFORMED_INPUT` (`:277`).
- `products/video-call-evaluation-v4/lib/contracts/index.ts:57-60` and
  `:66-70`: session bounds are `durationMinutes: 5 | 10 | 15` and
  `spendCapDollars: 1 | 2 | 3 | 4 | 5`.
- `products/video-call-evaluation-v4/lib/contracts/index.ts:143-168`:
  `RecoveryView`/`SessionSnapshot` carry the expiry field `expiresAt`
  (`:153`, `:166`) and `retryCount` (`:152`, `:165`).

## 3. Binding clarification — absent; resolution recorded

No committed operator binding clarification exists in this product tree or
repository docs at the pinned base: a workspace search for the clarification
terms (`grep -ril "binding clarification\|stopReason\|capabilityHead"` excluding
`node_modules`/`.git`) found only the architecture spec, the ticket input, and
unrelated earlier-product files; no operator clarification artifact was
committed for MAMBO-4752-05. Under the ticket's `Consumes` rule, the
architecture specification transition table governs and each resolution is
recorded here:

- **Transition matrix edges.** Implemented from
  `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:338-358`:
  admission (`:342`), `start` (`:343`), `end` (`:344`), `cutoff`/readiness/
  authority/relay-failure endings (`:345-346`), provider stop confirmation
  (`:347`), `settled`/`released`/`unsettled` settlement outcomes (`:348-350`),
  terminal `expired`/`lost` (`:351`, `:357-358`), evaluation entry (`:352`),
  evaluation completion/failure (`:353-354`), retry ceiling (`:355-356`).
  Each action gained a deterministic literal: `cutoff`,
  `readiness_invalidated`, `session_authority_loss`, `terminal_relay_failure`,
  `provider_stop_confirmed`, `settle`, `release`, `unsettle`,
  `evaluation_succeeded`, `evaluation_failed`, `expire`, and `process_loss`.
  The session `LifecycleAction` union is a superset of the shared contract's
  participant actions so C7 can pass contract actions unchanged.
- **`stopReason` literals / derivation.** Derived from the revoking action:
  `end`, `cutoff`, `readiness_invalidated`, `session_authority_loss`,
  `terminal_relay_failure`, `unsettle`, `expire`, `process_loss`. The first
  reason and `stoppedAt` are preserved across later revoking transitions,
  matching the ticket's authority-revocation bar intent and spec `:344-346`,
  `:350-351`, `:357-358`.
- **Expiry field names.** `expiresAt` (ISO-8601 UTC), matching the shared
  `RecoveryView`/`SessionSnapshot` contracts (`lib/contracts/index.ts:153`,
  `:166`) and spec Data Model line `:469`. Admission defaults it to
  `createdAt + 24 h` (the report/evidence retention ceiling,
  spec `:357`); `CreateSessionInput.expiresAt` and
  `RepositoryOptions.sessionTtlMs` override it deterministically. A record
  whose `expiresAt` has elapsed returns `SESSION_EXPIRED` on direct read or
  non-explicit transition; explicit `expire` remains the deterministic sweep
  transition.
- **Capability-head placeholders.** The spec models the capability chain as a
  separate memory-only relation (`spec.md:366`, `:370`, `:477`), while C5 owns
  token generation, hashing, adoption, and rotation. Because no clarification
  committed placeholder fields, `SessionRecord` carries no capability head,
  token, or persistence field; C5/C7 compose recovery views over the C4 record.
  This also satisfies the ticket's no-raw-media/transcript/frame/media-URL/
  persistence constraint.

Additional deterministic defaults: initial `processEpoch = 0` (incremented by
`simulateProcessLoss`), `maxEvaluationRetries = 2` (spec `:355-356`),
`authorizationGeneration = 1` at admission and incremented by one only on
`admitted -> active` `start` (spec `:343`), `settlementState = none` at
admission, `pending` on `ending -> settling` (`:347`), and the target
settlement state on the three `settling` outcomes (`:348-350`).

## 4. `.lockedfiles` protection status

- `.lockedfiles:5-18` lists the complete protected glob set: `contracts/schemas/*`
  (`:5`), `contracts/tests/*` (`:6`), `docs/policies/*` (`:7`),
  `docs/architecture/adr/*` (`:8`), `docs/architecture/reference-architecture.md`
  (`:9`), `docs/critiques/*` (`:10`), `docs/tickets/phase-1/*` (`:11`),
  `.agent/workflows/*` (`:12`), `.github/workflows/*` (`:13`),
  `infra/plane-b/*` (`:14`), `infra/plane-b/sudoers.d/*` (`:15`),
  `.lockedfiles` (`:16`), `.gitignore` (`:17`), and `AGENTS.md` (`:18`).
- **Status: no blocker.** None of the created or changed paths under
  `products/video-call-evaluation-v4/` matches any `.lockedfiles` glob. No
  locked file was created, modified, or deleted.

## 5. Imports and type wiring

- `lib/session/lifecycle.ts` imports `ErrorCode`, `Phase`, `SettlementState`
  (and the contract `LifecycleAction` alias) from
  `products/video-call-evaluation-v4/lib/contracts/index.ts` via `../contracts`
  (contracts locations above).
- `lib/session/repository.ts` imports `ErrorCode` from `../contracts`, the pure
  machine from `./lifecycle`, and `randomUUID` from `node:crypto` (no new
  dependency; Node engine is `>=20.9.0` at `package.json:6-8`).
- Exported SessionTypes from both module entry points: `SessionRecord`,
  `SessionBounds`, `SessionResult`, `CreateSessionInput`, `RepositoryOptions`,
  `LifecycleAction`, `StopReason`, `TransitionOutcome` (plus
  `TransitionRule`, `TransitionContext`, the authoritative
  `LIFECYCLE_TRANSITION_TABLE`, `applyTransition`, `canRetryEvaluation`, and
  `isTerminalPhase`).
- `SessionRepository` exports the process-local `createSession`,
  `getSession`, `transition`, `simulateProcessLoss`, and
  `currentProcessEpoch` API over an in-memory `Map<string, SessionRecord>`.

## 6. Repository test configuration and executed checks

- Registered product commands (`config/test-commands.v2.toml:114-128`):
  `pnpm install --frozen-lockfile --ignore-workspace` (`:114-116`),
  `pnpm run build` (`:118-120`), `pnpm run test` (`:122-124`), and
  `pnpm run lint` (`:126-128`), all with
  `cwd = "products/video-call-evaluation-v4"`.
- Product scripts (`products/video-call-evaluation-v4/package.json:11-14`):
  `build = next build`, `test = vitest run`,
  `lint = eslint . --max-warnings=0 && tsc --noEmit`.
- TypeScript (`products/video-call-evaluation-v4/tsconfig.json:5`
  `strict: true`, `:21` includes `**/*.ts`/`**/*.tsx`) covers the new modules
  and tests; Vitest (`vitest.config.ts:12-20`) collects `lib/**/*.test.ts`.
- Executed in this take from `products/video-call-evaluation-v4/`:
  - `pnpm install --frozen-lockfile --ignore-workspace` — succeeded.
  - `pnpm run test` — `Test Files  7 passed (7)`, `Tests  215 passed (215)`,
    including 38 tests in the two new `lib/session/*.test.ts` suites.
  - `pnpm run lint` — `eslint . --max-warnings=0 && tsc --noEmit` passed with
    no warnings or errors.
  - `pnpm run build` — Next.js production build, TypeScript check, and
    static generation succeeded.

## 7. Verification record (acceptance-criteria notes)

- Admission (`createSession`) sets the ticket's exact initial fields and
  reserves `spendCapDollars * 100` cents; tested across caps 1–5.
- Legal/illegal edges, terminal-phase rejection (`expired`/`lost` ->
  `ILLEGAL_TRANSITION`), `unsettled` exceptions (`expire`/`process_loss`),
  authority-revoking effects and first-reason preservation, generation
  increment on `start`, `evaluation_failed` retry increment,
  `retry_evaluation` ceiling with `EVALUATION_RETRY_EXHAUSTED`, process-loss
  epoch/stale `SESSION_LOST`, unknown `SESSION_NOT_FOUND`, and direct expiry
  `SESSION_EXPIRED` are all exercised through `applyTransition`,
  `canRetryEvaluation`, and the public `SessionRepository` methods.
- `SessionRecord` shape is asserted to contain exactly the allowed fields and
  none of the prohibited media/transcript/frame/media-URL/persistence fields.
- No HTTP route was introduced; only `lib/session/{lifecycle,repository}.ts`,
  their colocated tests, and this report are new.

## 8. MAMBO-4752-05-02 — Deterministic lifecycle verification suite

Access date: 2026-12-25. Pinned base for this take: `cfa9219`
(`git rev-parse HEAD`; working tree checked before any edit). Sections 1–7
above record the earlier MAMBO-4752-05-01 implementation take; this section
records the verification take against that tree.

### 8.1 Delivered and verified files

- `products/video-call-evaluation-v4/lib/session/lifecycle.test.ts` —
  extended with the deterministic table-driven `LifecycleTestSuite` (the
  pre-existing tests are preserved unchanged; new coverage starts at `:797`).
- `products/video-call-evaluation-v4/lib/session/lifecycle.ts` — audited
  against every bar intent; no production change was required. The
  authoritative table (`:275`), `applyTransition` (`:385`), retry predicate
  (`:367`), and terminal guard (`:224`) already satisfy the suite.
- `products/video-call-evaluation-v4/lib/session/repository.ts` — audited
  through the public seam; no production change was required. `createSession`
  (`:157`), `getSession` (`:237`), `transition` (`:263`),
  `simulateProcessLoss` (`:146`), and `currentProcessEpoch` (`:137`) already
  satisfy the suite.
- `products/video-call-evaluation-v4/docs/reports/MAMBO-4752-05-verified-facts.md`
  (this report).

### 8.2 Suite traceability (bar intents -> tests)

All new tests live in `lib/session/lifecycle.test.ts` under
`describe("deterministic lifecycle verification suite")` (`:797`). They use
only the in-memory `SessionRepository` with an injected mutable clock
(`createLifecycleHarness`, `:97`) and its process-loss method
(`simulateProcessLoss`) — no network, credentials, provider transport,
browser hardware, or external seam is touched.

| Bar intent | Test evidence |
| --- | --- |
| Every canonical `Phase` and every legal transition edge | Explicit 36-edge oracle table (`:195-259`) matches `LIFECYCLE_TRANSITION_TABLE` exactly (`:838`); pure effects loop (`:849`); repository loop walks each phase path and applies every legal edge through `transition` (`:1011`). |
| Admission defaults and exact reservation | `:977` sweeps durations 5/10/15 and caps 1–5: phase `admitted`, generation 1, relay/capture flags false, settlement `none`, retries 0, stop fields null, epoch 0, `expiresAt` +24 h, `reservationCents === spendCapDollars * 100`. |
| Generation increment only on `start` | Pure legal-edge assertions (`:849`) and dedicated delta check over all 36 edges (`:884`); repository loop checks `authorizationGeneration` delta per edge (`:1011`). |
| Authority revocation | Every legal edge asserts `authorityRevoked`, `relayAuthorized`, `captureStopped`, and `relayStopped` (`:849`, `:1011`); terminal and unsettled cases also assert revocation. |
| First-stop-reason preservation | Existing pure test plus table over five first stop reasons (`:1320`) through `provider_stop_confirmed -> settle -> expire`, asserting `stopReason` and `stoppedAt` remain the first values; repository legal loop also preserves pre-existing stop reason (`:1011`). |
| Settlement-state transitions | Legal-edge loops assert `pending`, `settled`, `released`, `blocked_unsettled`, and preservation for every edge (`:849`, `:1011`). |
| Retry-count behavior and exhaustion | Legal-edge loops assert only `evaluating -> evaluation_failed` increments `retryCount` (`:849`, `:1011`); exhaustion returns `EVALUATION_RETRY_EXHAUSTED` with unchanged phase at `:957` and `:1364`. |
| `expired`/`lost` reject all transitions with `ILLEGAL_TRANSITION` | Pure exhaustive matrix (`:898`) and repository-only terminal loop over all 16 actions (`:1231`); existing terminal test retained. |
| `unsettled` rejects everything except `expire`/`process_loss` | Pure exhaustive matrix (`:898`) and repository loop (`:1264`) applying every action; `expire -> expired` and `process_loss -> lost` remain accepted. |
| Illegal transitions leave records unchanged; `release` only from `settling` | Pure matrix asserts returned record identity (`:898`); repository matrix asserts typed `ILLEGAL_TRANSITION` and unchanged stored record plus unchanged returned record (`:1070`); `release` sweep over all 12 phases (`:924`). |
| Process loss / stale epoch -> `SESSION_LOST` | Harness increments epoch 0 -> 1 -> 2, then stale `getSession` and `transition` both return `SESSION_LOST` with the old active record unchanged (`:1180`). |
| Unknown ids -> `SESSION_NOT_FOUND`; direct expiry -> `SESSION_EXPIRED` | `:1121` checks both methods for unknown ids, then advances the injected clock to `expiresAt` and checks `getSession`/`transition` return `SESSION_EXPIRED` while explicit `expire` remains legal. |
| `retry_evaluation` outside `evaluation_failed` -> `ILLEGAL_TRANSITION` | Pure sweep over all 12 phases except `evaluation_failed` (`:942`), plus exhaustive repository illegal matrix (`:1070`). |
| No raw media keys on `SessionRecord` | Exact allowed-key assertion and forbidden-key regex (`raw|media|transcript|frame|payload|audio|video|blob|bytes|url`) at `:977`, every repository legal edge (`:1011`), and the dedicated admission-to-report path (`:1406`). |
| Registered test command passes | Executed below. |

### 8.3 Executed checks (from `products/video-call-evaluation-v4`)

- `pnpm install --frozen-lockfile --ignore-workspace` — succeeded from the
  committed lockfile; no dependency added.
- `pnpm run test` — `Test Files  7 passed (7)`, `Tests  302 passed (302)`.
  The focused deliverable run `pnpm exec vitest run
  lib/session/lifecycle.test.ts` reports `Test Files  1 passed (1)`,
  `Tests  107 passed (107)`.
- `pnpm run lint` — `eslint . --max-warnings=0 && tsc --noEmit` passed with no
  warnings or errors.
- `pnpm run build` — Next.js 16.5.3 production build, TypeScript check, and
  static generation succeeded.

### 8.4 Scope, dependencies, and locked files

- No new dependency, harness edit, test deletion/rename/skip, or
  lint-suppression attribute was introduced. Only `lifecycle.test.ts`, this
  report, and `.mambo/deletion-declarations.toml` changed; `lifecycle.ts` and
  `repository.ts` were verified unchanged.
- `.lockedfiles` check: the changed paths
  (`products/video-call-evaluation-v4/lib/session/lifecycle.test.ts`,
  `products/video-call-evaluation-v4/docs/reports/MAMBO-4752-05-verified-facts.md`,
  and `.mambo/deletion-declarations.toml`)
  match none of the globs at `.lockedfiles:5-18`; no locked file was created,
  modified, or deleted.
- Tests are deterministic and offline: every instant is injected through
  `SessionRepository({ now })`; no ambient clock, network, provider, browser,
  or live credential is used.

### 8.5 Publication declarations remediation

The publication pre-check refused the candidate because
`.mambo/deletion-declarations.toml` still carried the predecessor ticket's
`base` identity (`2e365e8…`) instead of this publication's pinned base
`cfa92193d1cfc569b649c2bf0bf3b54566355a82`. The file was re-authored for
`MAMBO-4752-05-02` with `base` set to the pinned base and an empty
`declarations` array: the diff from the pinned base touches only
`products/video-call-evaluation-v4/**`, which contains no guard-policed path
(no deletion, no `contracts/tests/**`, no `crates/**/tests/**`, no Rust test
function removed), so the guard-policed findings set is empty and an exact
empty declaration matches it.
- Re-ran from `products/video-call-evaluation-v4` after the correction:
  `pnpm run test` — `Test Files  7 passed (7)`, `Tests  302 passed (302)`;
  `pnpm run lint` — passed; `pnpm run build` — passed.

