# MAMBO-57569-03-F1 verified facts — capability kernel, session repository, and verified foundation

**Status: verified**
**Access date:** 2026-12-27
**Pinned base:** `3db9c114ec3bf4544717e7a1d0251677979b8d84`
**Ticket:** MAMBO-57569-03-F1 (B1 capability kernel, session repository, cookies, session-create, and verified foundation)

This report records the live repository facts F1 depends on, each with a
`file:line` citation read from the pinned-base tree (or from the tree this
same commit produces for F1-owned files). Every prerequisite named by the
ticket is present and matches its cited shape, so this report is marked
`verified`; the fail-closed `blocked-prerequisite` branch is not triggered and
F1 invents no contract, config, or F0 file.

## 1. Prerequisite verdict

| Prerequisite | Status | Evidence |
| --- | --- | --- |
| F0 scaffold and contract kernel present | present | `products/video-call-evaluation-v5/lib/contracts/index.ts:1-18` declares the contract kernel; `products/video-call-evaluation-v5/lib/contracts/fixtures.ts:1-22` declares the canonical fixtures |
| F0 tooling config present | present | `products/video-call-evaluation-v5/package.json:5-34`, `products/video-call-evaluation-v5/pnpm-lock.yaml:1`, `products/video-call-evaluation-v5/tsconfig.json:1-23`, `products/video-call-evaluation-v5/vitest.config.ts:1-16`, `products/video-call-evaluation-v5/eslint.config.mjs:1-17` |
| F0 app scaffold present | present | `products/video-call-evaluation-v5/app/layout.tsx:1-16`, `products/video-call-evaluation-v5/app/page.tsx:1-11`, `products/video-call-evaluation-v5/next.config.ts:1-7` |
| F0 verification report present | present | `products/video-call-evaluation-v5/docs/reports/foundation-verified-facts.md:1-17` (sections 1-9, `:19`, `:403`) |
| Registered product commands present | present | `config/test-commands.v2.toml:139-153` |
| `.lockedfiles` present and readable | present | `.lockedfiles:1-18` |
| Contracts/config materially match this plan's cited shapes | verified | Sections 2-6 below |

If any row above had been absent or materially different, F1 would have
committed only a `blocked-prerequisite` report with the conflicting citations
and written no contract, config, F0, or implementation file. That branch was
not taken.

## 2. Exact `lib/contracts` exports consumed

All shared symbols below are imported verbatim from
`products/video-call-evaluation-v5/lib/contracts/index.ts`; F1 redeclares no
seam type locally and does not modify `lib/contracts/**`.

### Closed enums and their types

| Export | Location |
| --- | --- |
| `SOURCE_KINDS` / `SourceKind` | `products/video-call-evaluation-v5/lib/contracts/index.ts:24-25` |
| `SOURCE_STATES` / `SourceState` | `products/video-call-evaluation-v5/lib/contracts/index.ts:27-36` |
| `CONNECTION_STATES` / `ConnectionState` | `products/video-call-evaluation-v5/lib/contracts/index.ts:38-44` |
| `PHASES` / `Phase` | `products/video-call-evaluation-v5/lib/contracts/index.ts:46-60` |
| `SETTLEMENT_STATES` / `SettlementState` | `products/video-call-evaluation-v5/lib/contracts/index.ts:62-69` |
| `RESERVATION_STATES` / `ReservationState` | `products/video-call-evaluation-v5/lib/contracts/index.ts:71-78` |
| `LIMIT_STATES` / `LimitState` | `products/video-call-evaluation-v5/lib/contracts/index.ts:80-81` |
| `WARNING_REASONS` / `WarningReason` | `products/video-call-evaluation-v5/lib/contracts/index.ts:83-89` |
| `READINESS_REASONS` / `ReadinessReason` | `products/video-call-evaluation-v5/lib/contracts/index.ts:91-110` |
| `NEXT_ACTIONS` / `NextAction` | `products/video-call-evaluation-v5/lib/contracts/index.ts:127-139` |
| `ERROR_CODES` / `ErrorCode` | `products/video-call-evaluation-v5/lib/contracts/index.ts:144-161` |

### Canonical values

| Export | Value | Location |
| --- | --- | --- |
| `SUPPORTED_DURATION_MINUTES` | `[5, 10, 15]` | `products/video-call-evaluation-v5/lib/contracts/index.ts:167-168` |
| `DEFAULT_DURATION_MINUTES` | `10` | `products/video-call-evaluation-v5/lib/contracts/index.ts:169` |
| `SUPPORTED_SPEND_CAP_DOLLARS` | `[1, 2, 3, 4, 5]` | `products/video-call-evaluation-v5/lib/contracts/index.ts:171-172` |
| `DEFAULT_SPEND_CAP_DOLLARS` | `3` | `products/video-call-evaluation-v5/lib/contracts/index.ts:173` |
| `CENTS_PER_DOLLAR` | `100` | `products/video-call-evaluation-v5/lib/contracts/index.ts:176` |
| `WARNING_BASIS_PERCENT` | `80` | `products/video-call-evaluation-v5/lib/contracts/index.ts:179` |
| `SETTLEMENT_GRACE_SECONDS` | `300` | `products/video-call-evaluation-v5/lib/contracts/index.ts:182` |
| `READINESS_FUTURE_SKEW_LIMIT_SECONDS` | `300` | `products/video-call-evaluation-v5/lib/contracts/index.ts:185` |
| `RECOVERY_RATE_LIMIT` | `10 requests / 60 s` | `products/video-call-evaluation-v5/lib/contracts/index.ts:209-212` |
| `SNAPSHOT_RATE_LIMIT` | `12 requests / 60 s` | `products/video-call-evaluation-v5/lib/contracts/index.ts:215-218` |
| `SNAPSHOT_RECONCILIATION_INTERVAL_SECONDS` | `15` | `products/video-call-evaluation-v5/lib/contracts/index.ts:221` |
| `CAPABILITY_ENTROPY_BITS` | `256` | `products/video-call-evaluation-v5/lib/contracts/index.ts:224` |
| `NO_STORE_CACHE_CONTROL` | `"no-store"` | `products/video-call-evaluation-v5/lib/contracts/index.ts:227` |

### API envelopes and data-model types

| Export | Location |
| --- | --- |
| `ApiSuccess<T>` | `products/video-call-evaluation-v5/lib/contracts/index.ts:233` |
| `ApiFailure` | `products/video-call-evaluation-v5/lib/contracts/index.ts:235-247` |
| `ApiResponse<T>` | `products/video-call-evaluation-v5/lib/contracts/index.ts:249` |
| `ReadinessDecision` | `products/video-call-evaluation-v5/lib/contracts/index.ts:257-263` |
| `SessionCreationRequest` | `products/video-call-evaluation-v5/lib/contracts/index.ts:266-273` |
| `SessionCreationResponse` | `products/video-call-evaluation-v5/lib/contracts/index.ts:276-284` |
| `SessionCommandRequest` | `products/video-call-evaluation-v5/lib/contracts/index.ts:326-330` |
| `SessionCommandResponse` | `products/video-call-evaluation-v5/lib/contracts/index.ts:333-342` |
| `RecoveryResponse` | `products/video-call-evaluation-v5/lib/contracts/index.ts:345-348` |
| `SnapshotResponse` | `products/video-call-evaluation-v5/lib/contracts/index.ts:351-365` |
| `SessionId` | `products/video-call-evaluation-v5/lib/contracts/index.ts:401` |
| `CapabilityValue` | `products/video-call-evaluation-v5/lib/contracts/index.ts:403` |
| `CapabilityHash` | `products/video-call-evaluation-v5/lib/contracts/index.ts:405` |
| `RecoveryCookieHash` | `products/video-call-evaluation-v5/lib/contracts/index.ts:407` |
| `IsoTimestamp` | `products/video-call-evaluation-v5/lib/contracts/index.ts:411` |
| `IntegerCents` | `products/video-call-evaluation-v5/lib/contracts/index.ts:412` |
| `AuthorizationGeneration` | `products/video-call-evaluation-v5/lib/contracts/index.ts:413` |
| `SourceSelections` | `products/video-call-evaluation-v5/lib/contracts/index.ts:416` |
| `SessionBounds` | `products/video-call-evaluation-v5/lib/contracts/index.ts:419-423` |
| `SessionState` | `products/video-call-evaluation-v5/lib/contracts/index.ts:426-440` |
| `SessionRecord` | `products/video-call-evaluation-v5/lib/contracts/index.ts:443-461` |
| `CapabilityRecord` | `products/video-call-evaluation-v5/lib/contracts/index.ts:464-471` |

### Seam interfaces and clock

| Export | Location |
| --- | --- |
| `Clock` (`nowServer(): Date`) | `products/video-call-evaluation-v5/lib/contracts/index.ts:693-695` |
| `ReadinessVerifyInput` | `products/video-call-evaluation-v5/lib/contracts/index.ts:705-709` |
| `ReadinessVerifier` | `products/video-call-evaluation-v5/lib/contracts/index.ts:712-714` |
| `SessionAuthority` | `products/video-call-evaluation-v5/lib/contracts/index.ts:724-737` |

## 3. Fixture paths

- Canonical fixtures module: `products/video-call-evaluation-v5/lib/contracts/fixtures.ts`
  - `READINESS_SUPPORTED_FIXTURE` / `READINESS_BLOCKED_FIXTURE`: `:50`, `:60`
  - `SESSION_BOUNDS_FIXTURE` / `SOURCE_SELECTIONS_FIXTURE`: `:78`, `:85`
  - `SESSION_CREATION_REQUEST_FIXTURE` / `SESSION_CREATION_RESPONSE_FIXTURE`: `:92`, `:102`
  - `SESSION_COMMAND_RESPONSE_FIXTURE`: `:113`
  - `RECOVERY_RESPONSE_FIXTURE` / `SNAPSHOT_RESPONSE_FIXTURE`: `:135`, `:141`
  - `API_FAILURE_AUTHORIZATION_FIXTURE` / `API_FAILURE_CAP_READINESS_FIXTURE` / `API_FAILURE_EXPIRY_FIXTURE`: `:288`, `:299`, `:310`
- Fixture binding test: `products/video-call-evaluation-v5/tests/fixtures.test.ts:145-193`
- Contract kernel test: `products/video-call-evaluation-v5/tests/contracts.test.ts:1-466`

F1 does not modify `lib/contracts/fixtures.ts` or `lib/contracts/index.ts`.

## 4. Build, test, and lint commands

Registered commands for `mario-guerra/mambo` from
`config/test-commands.v2.toml:139-153`, all with
`cwd = "products/video-call-evaluation-v5"`:

1. `pnpm install --frozen-lockfile --ignore-workspace` — `config/test-commands.v2.toml:139-141`
2. `pnpm run build` — `config/test-commands.v2.toml:143-145`
3. `pnpm run test` — `config/test-commands.v2.toml:147-149`
4. `pnpm run lint` — `config/test-commands.v2.toml:151-153`

Script implementations and pins:

- `build` → `next build`: `products/video-call-evaluation-v5/package.json:11`
- `test` → `vitest run`: `products/video-call-evaluation-v5/package.json:13`
- `lint` → `eslint . --max-warnings=0 && tsc --noEmit`: `products/video-call-evaluation-v5/package.json:14`
- `packageManager` → `pnpm@10.34.10`: `products/video-call-evaluation-v5/package.json:5`
- `next` → `16.5.3`: `products/video-call-evaluation-v5/package.json:17`
- `vitest` → `5.1.2`: `products/video-call-evaluation-v5/package.json:33`

## 5. Test discovery globs

- Vitest environment is `node` and the discovery glob is
  `tests/**/*.test.{ts,tsx}`: `products/video-call-evaluation-v5/vitest.config.ts:12-15`
- `@` resolves to the product root in both Vitest and TypeScript:
  `products/video-call-evaluation-v5/vitest.config.ts:7-11`,
  `products/video-call-evaluation-v5/tsconfig.json:12-14`
- TypeScript includes `**/*.ts` and `**/*.tsx` under the product root:
  `products/video-call-evaluation-v5/tsconfig.json:21`

F1's tests are therefore placed under `products/video-call-evaluation-v5/tests/`
(`tests/capability.test.ts`, `tests/session-cookies.test.ts`,
`tests/session-repository.test.ts`, `tests/session-authority-create.test.ts`)
and are discovered by the registered `pnpm run test` command.

## 6. Next route conventions

- Next.js App Router root files are `app/layout.tsx` and `app/page.tsx`:
  `products/video-call-evaluation-v5/app/layout.tsx:10-16`,
  `products/video-call-evaluation-v5/app/page.tsx:1-11`.
- Next config is minimal and uses the App Router-compatible defaults:
  `products/video-call-evaluation-v5/next.config.ts:1-7`; Next version is
  `16.5.3` at `products/video-call-evaluation-v5/package.json:17`.
- Route handlers in this App Router tree are `route.{ts,tsx,js,jsx,mjs,cjs}`
  files under `app/**`; the foundation test recursively scans for them at
  `products/video-call-evaluation-v5/tests/foundation-config.test.ts:227-238`
  and asserts none exist at the F0 base
  (`products/video-call-evaluation-v5/tests/foundation-config.test.ts:179-180`).
- F1 adds no route handler: its deliverables are domain modules under
  `lib/capability/**` and `lib/session/**` plus this report, so the existing
  no-route-handler assertion continues to hold.

## 7. `.lockedfiles` status

- Policy statement and risk tier: `.lockedfiles:1-3`.
- Complete protected glob set: `.lockedfiles:5-18`:
  `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
  `docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
  `docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
  `.github/workflows/*`, `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`,
  `.lockedfiles`, `.gitignore`, `AGENTS.md`.
- Whole-path glob matching and the protected-path audit method are recorded in
  the F0 report at
  `products/video-call-evaluation-v5/docs/reports/foundation-verified-facts.md:259-277`.
- No F1 deliverable path matches any protected glob: every F1 path is under
  `products/video-call-evaluation-v5/lib/` or
  `products/video-call-evaluation-v5/tests/` (and this report under
  `products/video-call-evaluation-v5/lib/session/docs/`). The product-root
  `.gitignore` is `products/video-call-evaluation-v5/.gitignore:1`, not the
  locked root `.gitignore` (`.lockedfiles:17`), and F1 does not modify it.
- Verdict: no locked path was created, modified, or deleted by F1.

## 8. F0 presence and scope boundary

Present at the pinned base and consumed read-only by F1:

- Contract kernel: `products/video-call-evaluation-v5/lib/contracts/index.ts:1`
- Canonical fixtures: `products/video-call-evaluation-v5/lib/contracts/fixtures.ts:1`
- Product manifest and lockfile: `products/video-call-evaluation-v5/package.json:1`,
  `products/video-call-evaluation-v5/pnpm-lock.yaml:1`
- Tooling config: `products/video-call-evaluation-v5/tsconfig.json:1`,
  `products/video-call-evaluation-v5/vitest.config.ts:1`,
  `products/video-call-evaluation-v5/eslint.config.mjs:1`,
  `products/video-call-evaluation-v5/next.config.ts:1`,
  `products/video-call-evaluation-v5/tailwind.config.ts:1`,
  `products/video-call-evaluation-v5/postcss.config.mjs:1`
- App scaffold: `products/video-call-evaluation-v5/app/layout.tsx:1`,
  `products/video-call-evaluation-v5/app/globals.css:1`,
  `products/video-call-evaluation-v5/app/page.tsx:1`
- F0 report: `products/video-call-evaluation-v5/docs/reports/foundation-verified-facts.md:1`
- F0 tests: `products/video-call-evaluation-v5/tests/contracts.test.ts:1`,
  `products/video-call-evaluation-v5/tests/fixtures.test.ts:1`,
  `products/video-call-evaluation-v5/tests/foundation-config.test.ts:1`

F1-owned deliverables:

- `products/video-call-evaluation-v5/lib/capability/kernel.ts:1-281`
  (`CapabilityKernel` at `:80`; `generateValue` `:82`, `hash` `:107`,
  `verify` `:121`, `issue` `:140`, `issueSuccessor` `:162`,
  `verifySubmission` `:191`)
- `products/video-call-evaluation-v5/lib/capability/index.ts:1-15`
- `products/video-call-evaluation-v5/lib/session/cookies.ts:1-235`
  (`CookieAuthority` at `:103`)
- `products/video-call-evaluation-v5/lib/session/repository.ts:1-402`
  (`SessionRepository` at `:81`; `consumeCapability` `:334`-`:393`)
- `products/video-call-evaluation-v5/lib/session/authority.create.ts:1-452`
  (`SessionCreate` at `:208`; `create` `:264`-`:396`)
- `products/video-call-evaluation-v5/lib/session/docs/MAMBO-57569-03-verified-facts.md:1`

F1 modifies no `lib/contracts/**` path, no A1 or C1 path, no F0 config, and no
file outside the B1 capability/session deliverables plus their tests.

## 9. Executed validation

Run from `products/video-call-evaluation-v5` after the registered frozen
install:

```text
$ pnpm install --frozen-lockfile --ignore-workspace   # exit 0
$ pnpm run test                                       # exit 0
 Test Files  7 passed (7)
      Tests  126 passed (126)
$ pnpm run lint                                       # exit 0
$ pnpm run build                                      # exit 0
✓ Compiled successfully
```

The 7 test files are the three F0 suites (`tests/contracts.test.ts`,
`tests/fixtures.test.ts`, `tests/foundation-config.test.ts`) plus F1's four
suites (`tests/capability.test.ts`, `tests/session-cookies.test.ts`,
`tests/session-repository.test.ts`, `tests/session-authority-create.test.ts`).
