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
