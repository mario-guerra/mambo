# Verified facts — MAMBO-4752-14-VALIDATIONCORE (evidence grounding, fairness guard, dependency ledger)

Access date: 2026-12-27. Pinned base:
`f522def8edd13d385a55e7ebd60201d507b361d1` (`git rev-parse HEAD`; working
tree clean apart from the stage-plumbing directory before any edit in this
take). Every `file:line` citation below was read directly from the pinned-base
tree before `lib/evaluation/reportBuilder.ts` or `lib/evaluation/evaluation.test.ts`
were created. This ledger is committed alongside the implementation and was
written before any dependent import in the deliverable module.

## O1 — Deliverable target-path existence or absence

Ticket `Deliverable paths:` block and pinned-base state:

- `products/video-call-evaluation-v4/lib/evaluation/reportBuilder.ts` —
  **absent at the pinned base**: `git ls-tree -r --name-only HEAD
  products/video-call-evaluation-v4/lib/evaluation` printed nothing and the
  existing `lib/` directories were `capability`, `capture`, `contracts`,
  `evidence`, `observability`, `provider`, `provider-facts`, `readiness`,
  `relay`, `session`, and `spend`. Created in this take.
- `products/video-call-evaluation-v4/lib/evaluation/evaluation.test.ts` —
  **absent at the pinned base** (the `lib/evaluation` directory did not
  exist; `git ls-tree` over it printed nothing). Created in this take.
- `products/video-call-evaluation-v4/docs/reports/mambo-4752-14-verified-facts.md`
  (this report) — **absent at the pinned base**:
  `git ls-tree -r --name-only HEAD products/video-call-evaluation-v4/docs/reports`
  listed only `MAMBO-4752-05-verified-facts.md`,
  `MAMBO-4752-10-BROWSERSUITE-verified-facts.md`,
  `MAMBO-4752-10-verified-facts.md`, `MAMBO-4752-12-verified-facts.md`, and
  `preflight-verified-facts.md`. Created in this take.

Because all three deliverable paths are new, no pre-existing deliverable
content was edited, replaced, or deleted.

## O2 — Import ledger (module specifier → exported symbol → file:line)

Citations read from the pinned base:

| Module specifier | Exported symbol | File:line | Usage |
|---|---|---|---|
| `../contracts` | `ReportSchemaVersion` | `products/video-call-evaluation-v4/lib/contracts/index.ts:15` | `REPORT_SCHEMA_VERSION` literal `"report.v1"` |
| `../contracts` | `EvidenceRecord` | `products/video-call-evaluation-v4/lib/contracts/index.ts:211-222` | authoritative evidence record shape returned by `validateEvidenceRecord`; type re-exported |
| `../contracts` | `ReportItemKind` | `products/video-call-evaluation-v4/lib/contracts/index.ts:224` | allowed report item kind union; type re-exported |
| `../contracts` | `ReportItem` | `products/video-call-evaluation-v4/lib/contracts/index.ts:226-231` | report item shape (`itemId`, `kind`, `text`, `evidenceIds`); type re-exported |
| `../contracts` | `Report` | `products/video-call-evaluation-v4/lib/contracts/index.ts:233-246` | report shape (`strengths`, `opportunities`, `nextActions`, `limitations`, `fairnessBoundary`, `rehearsalDisclaimer`, `retryCount`); type re-exported |
| `../contracts` | `ErrorCode` | `products/video-call-evaluation-v4/lib/contracts/index.ts:248-277` | shared taxonomy; `EVIDENCE_INVALID` at `:269` and `MALFORMED_INPUT` at `:277` reused verbatim |
| `../session/lifecycle` | `parseSessionInstantMs` | `products/video-call-evaluation-v4/lib/session/lifecycle.ts:175-202` | strict ISO-instant parsing of injected clock/report timestamps |
| `../evidence/validity` | `EvidenceInvalidReason` | `products/video-call-evaluation-v4/lib/evidence/validity.ts:66-79` | upstream rejection vocabulary narrowed to the seven spec validity classes |
| `../evidence/validity` | `EvidenceSessionFixture` | `products/video-call-evaluation-v4/lib/evidence/validity.ts:145-151` | same-session fixture consumed by `validateEvidenceRecord` and report grounding; type re-exported |
| `../evidence/validity` | `validateEvidence` | `products/video-call-evaluation-v4/lib/evidence/validity.ts:439-556` | existing reusable validity predicate reused verbatim |

Supporting evidence-record/validity facts:

- Authoritative evidence record fields: `lib/contracts/index.ts:211-222`
  (`schema_version`, `evidenceId`, `sessionId`, `kind`, `sourceEventRef`,
  optional `sourceAuthorizationRef` / `transmissionProofRef`,
  `redactedSummary`, `createdAt`, `expiresAt`). The same allowlist is
  enforced by `lib/evidence/validity.ts:169-180`
  (`ALLOWED_RECORD_FIELDS`).
- Valid evidence kinds: `lib/contracts/index.ts:206-209` and
  `lib/evidence/validity.ts:186-190` (`statement_summary`, `event`,
  `visual_observation`).
- Evidence result/error envelope: `lib/evidence/validity.ts:82-90`
  (`{ code: "EVIDENCE_INVALID", reason }`, `{ ok, value } | { ok, error }`).
- Seven spec evidence validity classes:
  `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:450` lists
  `EVIDENCE_INVALID {reason: cross_session|malformed|unavailable|unsupported|expired|untransmitted_visual|unauthorized_source}`.
  `lib/evidence/validity.ts:66-79` is the superset union including the C12
  fairness prefilter reasons and `prohibited_payload_field`.
- Existing validity fixture shapes:
  `lib/evidence/validity.ts:92-151` (`StatementFixture`, `EventFixture`,
  `SourceAuthorizationFixture`, `TransmissionProofFixture`,
  `EvidenceSessionFixture`).
- Report errors absent from the shared taxonomy: a grep of
  `lib/contracts/index.ts` for `REPORT_ITEM_UNGROUNDED`,
  `REPORT_ITEM_INVALID_KIND`, and `REPORT_PROHIBITED_CONTENT` returned no
  matches. Per the ticket's `shared-error-taxonomy` consume rule
  ("shared product error codes reused verbatim when exported, else local
  codes declared here"), these three codes are declared locally in
  `lib/evaluation/reportBuilder.ts`; `EVIDENCE_INVALID` and
  `MALFORMED_INPUT` are reused verbatim from `ErrorCode`.

## O3 — Absent declared dependency surface determination

- `evidence-record-shape`: **present** (`lib/contracts/index.ts:206-222`).
- `evidence-validity-predicate`: **present and exported**
  (`lib/evidence/validity.ts:439-556`), so it is reused rather than
  reimplemented locally.
- `shared-error-taxonomy`: **present** (`lib/contracts/index.ts:248-277`);
  the three report-specific codes are absent from the shared union but the
  ticket explicitly authorizes local declaration for absent codes, so no
  shared symbol is fabricated or approximated.
- `clock-and-id-factory`: **no shared export exists**; the repository
  convention is caller-injected dependencies, verified at
  `lib/evidence/store.ts:46-49` (`EvidenceStoreOptions.now` /
  `newEvidenceId`), `lib/capability/recovery.ts:90-92` (`Clock`), and
  `lib/provider/transport.ts:183-186` (`ProviderServerClock`). The report
  builder accepts injected `now` and `newId` functions and reads no ambient
  clock or randomness.
- `test-command-registration`: **present** (`config/test-commands.v2.toml:116-128`,
  `products/video-call-evaluation-v4/package.json:9-16`,
  `products/video-call-evaluation-v4/vitest.config.ts:24-29`).

**DEFECT: needs-clarification entries: none.** No declared dependency
surface is absent without an explicit ticket fallback; all consumed exports
above were found at the cited lines before the deliverable module imported
them.

## O4 — `.lockedfiles` intersection status of every deliverable path

- `.lockedfiles:5-18` lists the complete protected glob set:
  `contracts/schemas/*` (`:5`), `contracts/tests/*` (`:6`),
  `docs/policies/*` (`:7`), `docs/architecture/adr/*` (`:8`),
  `docs/architecture/reference-architecture.md` (`:9`),
  `docs/critiques/*` (`:10`), `docs/tickets/phase-1/*` (`:11`),
  `.agent/workflows/*` (`:12`), `.github/workflows/*` (`:13`),
  `infra/plane-b/*` (`:14`), `infra/plane-b/sudoers.d/*` (`:15`),
  `.lockedfiles` (`:16`), `.gitignore` (`:17`), and `AGENTS.md` (`:18`).
- Per-deliverable status:
  - `products/video-call-evaluation-v4/lib/evaluation/reportBuilder.ts` —
    **not matched** by any glob.
  - `products/video-call-evaluation-v4/lib/evaluation/evaluation.test.ts` —
    **not matched** by any glob.
  - `products/video-call-evaluation-v4/docs/reports/mambo-4752-14-verified-facts.md`
    — **not matched** by any glob (the protected `docs/critiques/*` and
    `docs/tickets/phase-1/*` globs are repository-root paths, not the
    product `docs/reports/` directory).
- No locked file was created, modified, or deleted in this take.

## O5 — Test-command registration and test-file enumeration state

- `products/video-call-evaluation-v4/package.json:5` pins
  `"packageManager": "pnpm@10.34.10"`; `:9-16` defines `dev` (`:10`),
  `build = next build` (`:11`), `start` (`:12`), `test = vitest run` (`:13`),
  `lint = eslint . --max-warnings=0 && tsc --noEmit` (`:14`), and
  `test:browser` (`:15`).
- Registered repository commands (`config/test-commands.v2.toml:114-128`):
  install `pnpm install --frozen-lockfile --ignore-workspace` (`:114-116`),
  build `pnpm run build` (`:118-120`), test `pnpm run test` (`:122-124`),
  lint `pnpm run lint` (`:126-128`), all with
  `cwd = "products/video-call-evaluation-v4"`. The registry comment at
  `:110-112` states `test` runs the committed Vitest suite only and never
  invokes Playwright or downloads a browser.
- Vitest collection: `products/video-call-evaluation-v4/vitest.config.ts:24-29`
  includes `tests/**/*.test.{ts,tsx}` (`:25`),
  `lib/**/*.test.{ts,tsx}` (`:26`),
  `app/**/*.test.{ts,tsx}` (`:27`), and
  `components/**/*.test.{ts,tsx}` (`:28`), excluding only
  `tests/browser/**` (`:30`).
- Explicit test-file enumeration check: `lib/evaluation/evaluation.test.ts`
  matches the committed include glob `lib/**/*.test.{ts,tsx}`
  (`vitest.config.ts:26`). `pnpm exec vitest list lib/evaluation/evaluation.test.ts`
  exited 0 and explicitly printed that file's 49 tests, and the focused
  execution record in §7 proves the runner executes it without any harness
  edit.

## O6 — Delivered module contract (implementation target)

- `validateEvidenceRecord(record, session, nowIso)` reuses
  `validateEvidence` and returns either `{ ok: true, value }` with the
  frozen validated `EvidenceRecord` or `{ ok: false, error: { code:
  "EVIDENCE_INVALID", reason } }` where `reason` is one of the seven
  spec-class `EvidenceInvalidReason` literals and carries the exact upstream
  reason for those seven. Upstream C12-only classes
  (`prohibited_payload_field` and the five fairness prefilter reasons) fold
  into `malformed` because the builder's public evidence taxonomy is the
  seven-class spec union.
- `detectProhibitedContent(text)` scans normalized text (NFKC, lower-case,
  curly-apostrophe folding, collapsed whitespace) over a versioned rule
  table (`FAIRNESS_RULESET_VERSION = "fairness-ruleset.v1"`) and returns
  `ProhibitedHit[]` in rule-table order. Classes are the five prohibited
  classes: `protected_dimension`, `identity_proxy`, `appearance_accent`,
  `socioeconomic_signal`, `optional_absence_negative`.
- Fixed exported strings, verbatim from the product contract sample at
  `products/video-call-evaluation-v4/tests/contracts.test.ts:215-218`:
  `FAIRNESS_BOUNDARY_TEXT = "Assessment is limited to observable rehearsal content."`,
  `REHEARSAL_DISCLAIMER_TEXT = "This rehearsal report is for practice only."`,
  and `NEUTRAL_ABSENCE_LIMITATION_TEXT = "Camera/screen not used — limitation, not a negative signal."`.
- `validateReportItem` / `validateReport` reject invalid kinds with
  `REPORT_ITEM_INVALID_KIND`, empty or unresolvable/invalid same-session
  evidence IDs with `REPORT_ITEM_UNGROUNDED`, and prohibited item or
  limitation text with `REPORT_PROHIBITED_CONTENT` carrying the matched
  class. `buildReport` constructs a report with injected clock/id factory,
  strengths, opportunities, next actions, limitations, the fixed fairness
  boundary, the fixed rehearsal disclaimer, and evidence links, then
  validates it.

## 7 — Executed verification record

Executed from `products/video-call-evaluation-v4` after creating the module,
its colocated suite, and this report:

- `pnpm install --frozen-lockfile --ignore-workspace` — succeeded from the
  committed lockfile; no dependency added.
- `pnpm exec vitest list lib/evaluation/evaluation.test.ts` — exit 0; printed
  the enumerated tests of `lib/evaluation/evaluation.test.ts`.
- `pnpm exec vitest run lib/evaluation/evaluation.test.ts` —
  `Test Files  1 passed (1)`, `Tests  49 passed (49)`, duration 196 ms.
- `pnpm run test` — `Test Files  21 passed (21)`, `Tests  1207 passed (1207)`,
  duration 2.36 s.
- `pnpm run lint` — `eslint . --max-warnings=0 && tsc --noEmit` passed with
  no warnings or errors.
- `pnpm run build` — Next.js 16.5.3 production build compiled successfully,
  TypeScript check finished, and five static pages were generated.

Acceptance/bar-intent notes for this member:

- Evidence grounding: `validateReport` rejects empty `evidenceIds` and any
  unresolved or invalid same-session evidence ID with
  `REPORT_ITEM_UNGROUNDED` (`reportBuilder.ts:490-508`;
  `evaluation.test.ts:452-522`).
- Kind allowlist: every kind outside `observation`, `coaching_item`,
  `next_action` is rejected with `REPORT_ITEM_INVALID_KIND`
  (`reportBuilder.ts:479-482`; `evaluation.test.ts:431-450`).
- Evidence validity: `validateEvidenceRecord` delegates to the existing
  `validateEvidence` predicate and returns `EVIDENCE_INVALID` with the exact
  reason for all seven spec classes (`reportBuilder.ts:425-439`;
  `evaluation.test.ts:292-339`).
- Fairness guard: `detectProhibitedContent` scans normalized text over the
  versioned rule table for all five prohibited classes and has zero false
  positives on the fixed boundary text, rehearsal disclaimer, and neutral
  absence limitation (`reportBuilder.ts:373-403`;
  `evaluation.test.ts:341-406`); item and limitation text rejections carry
  the matched class (`reportBuilder.ts:487-488`; `evaluation.test.ts:524-580`).
- Verified-facts ledger: this document records the import ledger, evidence
  record shape, `.lockedfiles` status (no intersection), test registration,
  and absent-surface determination before any dependent import was written.
- Execution sandbox: `evaluation.test.ts:822-943` asserts zero network calls,
  zero environment/credential reads, zero device access via spy counters, and
  elapsed time under 20,000 ms using injected clocks; `evaluation.test.ts:945-984`
  statically verifies the module imports only the three verified product
  modules and uses no forbidden API.

## 8 — Final verification record (MAMBO-4752-14-NOMINALROUTE)

Appended by MAMBO-4752-14-NOMINALROUTE after adding the nominal accepted-end
route test matrix to `products/video-call-evaluation-v4/lib/evaluation/evaluation.test.ts`.
Every claim and pass status below is recorded in this committed document only;
no claim is transmitted out of band. Access date: 2026-12-27. All executed
commands ran from `products/video-call-evaluation-v4` against the tree
committed by this take.

### 8.1 Route-matrix import ledger (module specifier -> symbol -> file:line)

Production modules are consumed unmodified except for the offline generator
seam injected through `EvaluationDependencies.generate`; no domain module was
edited by this take.

| Module specifier | Exported symbol | Definition file:line | Test usage |
|---|---|---|---|
| `../session/repository` | `SessionRepository` | `lib/session/repository.ts:69` | `evaluation.test.ts:74`, `:3681`, `:3769` |
| `../session/repository` | `createSession`, `getSession`, `transition` | `lib/session/repository.ts:157`, `:237`, `:263` | `evaluation.test.ts:3687`, `:3743`, `:3777` |
| `../capability/chain` | `CapabilityChain` | `lib/capability/chain.ts:236` | `evaluation.test.ts:65`, `:3682` |
| `../capability/chain` | `issueInitial`, `consume`, `revokeSession`, `readHeadForRecovery` | `lib/capability/chain.ts:283`, `:357`, `:393`, `:406` | `evaluation.test.ts:3698`, `:3777`, `:3651`, `:4229` |
| `../session/lifecycle` | `parseSessionInstantMs` | `lib/session/lifecycle.ts:175` | `evaluation.test.ts:84`, `:3674` |
| `../session/lifecycle` | `LIFECYCLE_TRANSITION_TABLE`, `applyTransition`, `canRetryEvaluation` | `lib/session/lifecycle.ts:275`, `:385`, `:367` | consumed transitively via `SessionRepository.transition` at `evaluation.test.ts:3777` |
| `../spend/authority` | `SpendAuthority` | `lib/spend/authority.ts:337` | `evaluation.test.ts:75-78`, `:3703` |
| `../spend/authority` | `beginSettlement`, `settle`, `releaseExplicitly`, `detectStuckReservation`, `deriveLimits`, `isEvaluationAuthorized` | `lib/spend/authority.ts:571`, `:606`, `:638`, `:684`, `:519`, `:693` | `evaluation.test.ts:3905-3968`, `:4117-4208` |
| `../spend/authority` | `STUCK_RESERVATION_THRESHOLD_MS` | `lib/spend/authority.ts:182` | `evaluation.test.ts:77`, `:4130` |
| `./engine` | `requestEvaluation` | `lib/evaluation/engine.ts:839` | `evaluation.test.ts:90-96`, `:3798` |
| `./reportBuilder` | `validateReport`, `validateEvidenceRecord`, `FAIRNESS_BOUNDARY_TEXT`, `REHEARSAL_DISCLAIMER_TEXT` | `lib/evaluation/reportBuilder.ts:1073`, `:542`, `:101`, `:108` | `evaluation.test.ts:33-45`, `:3969-4009` |

### 8.2 Nominal accepted-end route matrix

The SC6 matrix lives at `evaluation.test.ts:4050-4562`:

- Trusted-settlement and explicit-release accepted-end branches through the
  production session repository, capability chain, lifecycle machine, spend
  authority, `requestEvaluation`, and report builder to `report_ready`, with
  `validateReport` and `validateEvidenceRecord` passing on the composed report
  (`evaluation.test.ts:4050-4116`).
- Stuck-reservation blocking at the 60,000 ms boundary and unsettled blocking
  reject with `EVALUATION_PREREQ_UNSETTLED` before successor verification or
  any generation call (`evaluation.test.ts:4117-4208`).
- Stale, revoked/missing-head, and unissued successors reject with
  `EVALUATION_SUCCESSION_REQUIRED` before any generation call
  (`evaluation.test.ts:4209-4249`).
- Retry maximum: the first retry at authoritative `retryCount` 1 succeeds and
  reaches `report_ready` (`evaluation.test.ts:4250-4304`); the excess retry at
  authoritative `retryCount` 2 is rejected with `EVALUATION_RETRY_EXHAUSTED`
  before any generation call and through the lifecycle table
  (`evaluation.test.ts:4305-4379`).
- Generator failure and malformed generator output both map to
  `evaluation_failed`/`EVALUATION_GENERATION_FAILED` with no report-durable
  artifact (persisted attempt carries no `reportId` or report) and no
  `report_ready` phase emitted without the required lifecycle transitions
  (`evaluation.test.ts:4360-4430`).
- Failure, exhausted-retry, and accepted-retry route traces leave the session
  `expiresAt` and every evidence record/input `expiresAt` byte-identical
  (`evaluation.test.ts:4431-4551`).
- Injected deterministic clocks, capability factory, and report-id factory
  produce byte-identical accepted-end trace and report JSON across repeated
  fresh runs (`evaluation.test.ts:4552-4562`); `vi.useFakeTimers()` replaces
  the three engine timeout tests' timers (`evaluation.test.ts:2686-2755`) and
  `setTimeout`/sleep is absent from the suite.

### 8.3 Registered toolchain runs and pass status

Commands registered for `products/video-call-evaluation-v4` in
`config/test-commands.v2.toml:114-128` were executed in order with
`cwd = "products/video-call-evaluation-v4"`; every command exited 0:

| Step | Command | Result |
|---|---|---|
| deterministic install | `pnpm install --frozen-lockfile --ignore-workspace` | exit 0 — "Lockfile is up to date, resolution step is skipped / Already up to date"; no dependency added |
| build | `pnpm run build` | exit 0 — Next.js 16.5.3 production build compiled successfully, TypeScript check finished, five static pages generated |
| test | `pnpm run test` | exit 0 — `Test Files  21 passed (21)`, `Tests  1353 passed (1353)` |
| lint | `pnpm run lint` | exit 0 — `eslint . --max-warnings=0 && tsc --noEmit` passed with no warnings or errors |

Focused deterministic repeated-run evidence:

- `pnpm exec vitest run lib/evaluation/evaluation.test.ts` run twice: both
  exit 0 with `Test Files  1 passed (1)` and `Tests  195 passed (195)`, using
  the committed Vitest configuration without any harness edit.
- `pnpm exec vitest list lib/evaluation/evaluation.test.ts` run twice produced
  byte-identical enumerations (`sha256
  704408a33e8c30e81502a954d2759721eb99bfe0e306628cc761c235087bf2e9` for both
  runs; 108 listed describe/test entries covering the instantiated 195 tests).
- No real timer or sleep remains in the suite: the three engine timeout cases
  use `vi.useFakeTimers()`/`vi.advanceTimersByTimeAsync` and all route-matrix
  instants come from the injected `clockMs` clock with injected capability and
  id factories.

### 8.4 Scope, locked files, and dependency statement

- Modified paths only: `lib/evaluation/evaluation.test.ts` and this appended
  section of `docs/reports/mambo-4752-14-verified-facts.md`.
- No locked path was created, modified, or deleted (`.lockedfiles:5-18`; the
  product `docs/reports/` and `lib/evaluation/` paths match none of the globs).
- No dependency was added or installed beyond the committed
  `pnpm-lock.yaml`; no harness, CI, or verification registry was edited; no
  test was deleted, renamed, skipped, ignored, or weakened and no
  lint-suppression attribute was added.
