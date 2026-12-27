# C1 contract preflight verified facts — MAMBO-57569-04-C1PREFLIGHTEVIDENCE

Access date: 2026-12-27. Pinned base:
`2b8d399dadc1a4247fa9b1e215197cd493cc71fd`. Every citation below was read
from the pinned-base tree with a line-numbered listing before the
`lib/evidence/**` implementation was written. The preflight used only the
assigned ticket, the MAMBO-E-04 epic/specification it cites, and shared
repository tooling/configuration contracts; no other product implementation,
ticket, report, branch, or evidence was inspected.

This report records the contract symbols, seam signatures, test-runner facts,
dependency facts, and `.lockedfiles` protections that bound this member, plus
the seam-gap assessment and the post-implementation validation run.

## 1. Contract symbols consumed verbatim (`lib/contracts/index.ts`)

| Symbol | Citation | What it fixes for this member |
| --- | --- | --- |
| Import/redeclare rule | `lib/contracts/index.ts:9-17` | Cross-lane consumers import contract symbols verbatim; lanes must not redeclare seam types or modify `lib/contracts/**` during fan-out |
| `SOURCE_KINDS` / `SourceKind` | `lib/contracts/index.ts:24-25` | Closed source-kind tuple: `microphone`, `camera`, `screen` |
| `SOURCE_STATES` / `SourceState` | `lib/contracts/index.ts:27-36` | Closed source-state tuple; only `active` is an available source state |
| `PHASES` / `Phase` | `lib/contracts/index.ts:46-60` | Closed session phase tuple, including `active` and `expired` |
| `EVIDENCE_KINDS` / `EvidenceKind` | `lib/contracts/index.ts:119-125` | Closed evidence-kind tuple: `statement_summary`, `lifecycle_event`, `interview_event`, `transmitted_visual_observation` |
| `ERROR_CODES` / `ErrorCode` | `lib/contracts/index.ts:144-161` | Closed API error-code tuple; rejected evidence reports a member of this set |
| `EVIDENCE_TTL_HOURS` | `lib/contracts/index.ts:193-194` | Evidence TTL is 24 hours after recording (`EVIDENCE_TTL_HOURS = 24`) |
| `SessionId`, `EvidenceId`, `IsoTimestamp`, `AuthorizationGeneration`, `SourceSelections` | `lib/contracts/index.ts:401,408,411,413,416` | Leaf types reused verbatim by the evidence seam, records, and proof reader |
| `SessionState` | `lib/contracts/index.ts:425-440` | Authoritative session state projection read through the injected session reader for phase, source selection, and authorization-generation checks |
| `EvidenceRecordBase` | `lib/contracts/index.ts:506-514` | Base record fields: `evidenceId`, `sessionId`, `recordedAtServer`, `expiresAtServer` (no later than 24h after recording), optional `sourceKind`/`sourceState` |
| `EvidenceRecord` | `lib/contracts/index.ts:517-535` | Closed record union for the four evidence kinds; visual records carry `observation`, `sourceKind`, `transmissionProofId` |
| `EvidenceDraft` | `lib/contracts/index.ts:538-548` | Input union validated by `validateAndAppend`; visual drafts require `sourceKind`, `sourceState`, `transmissionProofId` |
| `EvidenceAppendRequest` | `lib/contracts/index.ts:550-554` | Append request shape: `{ sessionId, draft, serverNow }` |
| `EvidenceStore` seam | `lib/contracts/index.ts:829-832` | `validateAndAppend(request: EvidenceAppendRequest): Promise<EvidenceRecord>`; comment assigns C1 source-specific validity, same-session ownership, expiry, and transmission proof |

## 2. Seam signatures and specification basis

- **Seam signature consumed:** `EvidenceStore.validateAndAppend(request:
  EvidenceAppendRequest): Promise<EvidenceRecord>`
  (`lib/contracts/index.ts:830-832`), where the request is
  `{ sessionId, draft, serverNow }` (`lib/contracts/index.ts:550-554`), the
  draft is the four-member union (`lib/contracts/index.ts:538-548`), and the
  result is the four-member record union (`lib/contracts/index.ts:517-535`).
- **Specification assignment:** `docs/tickets/01a2b8f8-e483-73de-8b1b-ec28a3167381/spec.md:135`
  assigns C1 the seam for "source-specific validity, same-session ownership,
  expiry, and transmission proof for visual evidence". The evidence data model
  is at `spec.md:146` (record fields, TTL <= 24h, no raw media); the product
  epic requires session-scoped statement/event/visual evidence, current source
  authorization, actual transmission, availability, session ownership, and
  rejection of cross-session/malformed/unavailable/unsupported/expired evidence
  at `docs/epics/MAMBO-E-04-rehearsal-v5.md:78-88`. The evidence test categories
  ("malformed, unavailable, cross-session, expired, unsupported, ungrounded")
  are at `docs/epics/MAMBO-E-04-rehearsal-v5.md:203`; AC-10, AC-13, and AC-31
  are at `docs/epics/MAMBO-E-04-rehearsal-v5.md:232,235,253`.
- **Golden fixtures consumed:** `lib/contracts/fixtures.ts` is data-only and
  bound to contract types with `satisfies` (`lib/contracts/fixtures.ts:9-22`).
  The four evidence fixtures are `STATEMENT_SUMMARY_EVIDENCE_FIXTURE`
  (`:195-202`), `LIFECYCLE_EVENT_EVIDENCE_FIXTURE` (`:205-214`),
  `INTERVIEW_EVENT_EVIDENCE_FIXTURE` (`:217-226`), and
  `VISUAL_OBSERVATION_EVIDENCE_FIXTURE` (`:229-239`), collected as
  `EVIDENCE_FIXTURES` (`:241-246`). Session/selection fixtures used to build
  the session projection are `SOURCE_SELECTIONS_FIXTURE` (`:85-89`),
  `SESSION_CREATION_RESPONSE_FIXTURE` (`:102-110`), and
  `SNAPSHOT_RESPONSE_FIXTURE` (`:141-155`). `tests/evidence.test.ts` derives
  acceptance drafts and stored-record rejection cases from these fixtures.

## 3. Seam-gap assessment

No missing or contradictory contract seam was found; evidence implementation
is not parked and no escalation is required.

| Required behavior | Contract representation | Implementation seam |
| --- | --- | --- |
| Validate all four evidence classes | `EVIDENCE_KINDS` (`index.ts:119-125`), `EvidenceDraft` (`:538-548`), `EvidenceRecord` (`:517-535`) | `parseDraft` in `lib/evidence/store.ts` validates the closed kind and per-kind payload |
| Server timestamp and 24h expiry | `EvidenceAppendRequest.serverNow` (`:550-554`), `EvidenceRecordBase.recordedAtServer/expiresAtServer` (`:506-514`), `EVIDENCE_TTL_HOURS` (`:193-194`) | `validateAndAppend` stamps `recordedAtServer` from `serverNow` and `expiresAtServer` at +24h; `validateRecord` rejects records at/after expiry |
| Same-session ownership | `EvidenceAppendRequest.sessionId` (`:550-554`), `EvidenceRecordBase.sessionId` (`:506-514`), visual `transmissionProofId` proof ownership | Injected `EvidenceSessionReader` (`lib/evidence/store.ts`) must return a session projection for `request.sessionId`; unknown sessions are `ungrounded`, and a transmission proof bound to another session is `cross_session` |
| Source state availability and current authorization | `SourceState` (`:27-36`), `SessionState.sourceSelections` (`:425-440`), `SessionState.phase` (`:425-440`), `SessionState.authorizationGeneration` (`:425-440`) | Non-`active` source states reject as `unavailable_source`; unselected sources and non-`active` visual phases reject as `unauthorized_source` |
| Visual transmission proof | `EvidenceDraft` and `EvidenceRecord` visual `transmissionProofId` (`:530-548`) | C1-owned `TransmissionProof` + `InMemoryTransmissionProofRegistry` (`lib/evidence/transmission-proof.ts`), injected as a read-only `EvidenceProofReader`; proof must be transmitted, same-session, matching source kind, current authorization generation for appends, and within 24h |
| Typed failures | `ErrorCode` (`:144-161`) | `EvidenceValidationError` (`lib/evidence/errors.ts`) carries a closed `reason` discriminant and a contract `ErrorCode`; all mappings use only members of `ERROR_CODES` |

The contract seam supplies the complete request/record shapes and the closed
enums. The two facts the store must read rather than trust from the caller —
the owned session projection and the relay transmission proof — are supplied
through constructor-injected read-only readers inside C1-owned
`lib/evidence/**`, so no contract type is amended, no seam type is redeclared,
and C1 imports no A1/B1 implementation. If a later lane requires changing
`lib/contracts/**` to reinterpret producer state, the epic's fail-closed rule
(`docs/epics/MAMBO-E-04-rehearsal-v5.md:274-276`) requires parking and
escalating with the exact conflict and affected IDs.

## 4. Test-runner facts

- `products/video-call-evaluation-v5/package.json:9-15` defines the scripts:
  `build` = `next build` (`:11`), `test` = `vitest run` (`:13`), `lint` =
  `eslint . --max-warnings=0 && tsc --noEmit` (`:14`). `packageManager` is
  `pnpm@10.34.10` (`:5`).
- `products/video-call-evaluation-v5/vitest.config.ts:12-15` runs tests in
  `environment: "node"` (`:13`) and includes only `tests/**/*.test.{ts,tsx}`
  (`:14`). The deterministic evidence suite therefore lives at
  `products/video-call-evaluation-v5/tests/evidence.test.ts`, matching the
  existing `tests/contracts.test.ts` and `tests/fixtures.test.ts` convention;
  a test file under `lib/evidence/` would not be discovered.
- `config/test-commands.v2.toml:139-153` registers the ordered v5 commands for
  `cwd = "products/video-call-evaluation-v5"`: frozen install
  (`pnpm install --frozen-lockfile --ignore-workspace`, `:139-141`), build
  (`pnpm run build`, `:143-145`), test (`pnpm run test`, `:147-149`), and lint
  (`pnpm run lint`, `:151-153`). The v5 block rationale is at `:130-137`.
- Observed toolchain in the sandbox: `node v26.14.0`, `pnpm 10.34.10`
  (matching `package.json:5`). `.gitignore:1-15` excludes `node_modules/`,
  `.next/`, coverage, generated Next types, and tsbuildinfo from the commit.

## 5. Dependency facts

- `products/video-call-evaluation-v5/package.json:16-20` pins the runtime
  dependencies exactly (`next 16.5.3`, `react 19.3.1`, `react-dom 19.3.1`);
  `package.json:21-34` pins the dev dependencies exactly, including
  `typescript 5.9.3` (`:31`), `vite 8.4.6` (`:32`), and `vitest 5.1.2`
  (`:33`). No dependency range is used.
- `products/video-call-evaluation-v5/pnpm-lock.yaml:1-3` is a
  `lockfileVersion: '9.0'` lockfile with a single importer (`.`); the
  registered install is frozen (`config/test-commands.v2.toml:139-141`).
- **No new dependency was added by this member.** The evidence implementation
  uses only TypeScript and the contract types; the epic dependency policy is
  at `docs/epics/MAMBO-E-04-rehearsal-v5.md:186-188` and the permitted
  categories were not widened.
- Test data uses only short, low-entropy synthetic fixture placeholders from
  `lib/contracts/fixtures.ts`; no raw media, credential, capability, cookie,
  or high-entropy value is introduced.

## 6. `.lockedfiles` protections

- `.lockedfiles:1-3` states that matching paths must never be modified without
  explicit human (T3) approval; `.lockedfiles:5-18` is the complete glob list:
  `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
  `docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
  `docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
  `.github/workflows/*`, `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`,
  `.lockedfiles`, `.gitignore`, and `AGENTS.md`.
- Paths created/changed by this member:
  `products/video-call-evaluation-v5/lib/evidence/**`,
  `products/video-call-evaluation-v5/tests/evidence.test.ts`, and
  `products/video-call-evaluation-v5/docs/validation/c1-verified-facts.md`.
  No path matches a `.lockedfiles` glob (the product-local `.gitignore` is not
  the root `.gitignore`, and no locked prefix is touched). Matched paths were
  read only for integration facts; `lib/contracts/**` was imported verbatim
  and not modified.

## 7. Implementation and validation evidence

Implemented files (all under `products/video-call-evaluation-v5/`):

- `lib/evidence/errors.ts` — closed `EVIDENCE_VALIDATION_REASONS`,
  `EvidenceValidationError` with `reason` + contract `ErrorCode`, and
  `isEvidenceValidationError`.
- `lib/evidence/transmission-proof.ts` — `TransmissionProof`,
  `TransmissionProofReader`, and `InMemoryTransmissionProofRegistry`.
- `lib/evidence/store.ts` — `InMemoryEvidenceStore` /
  `createInMemoryEvidenceStore`: `validateAndAppend` (contract seam),
  `validateRecord` (stored-record revalidation including 24h expiry), and
  `list` (session-scoped append inspection). `validateAndAppend` cannot create
  expired evidence because the contract draft carries no creation timestamp —
  the append stamps `recordedAtServer` from `serverNow` — so expiry is
  enforced on stored records through `validateRecord` (at/after
  `recordedAtServer + 24h`) and on append through the session `expired` phase
  and the 24-hour transmission-proof window.
- `lib/evidence/index.ts` — public exports.
- `tests/evidence.test.ts` — deterministic acceptance/rejection suite derived
  from the golden fixtures.

Validation run from `products/video-call-evaluation-v5` in the registered
order (`config/test-commands.v2.toml:139-153`):

- `pnpm install --frozen-lockfile --ignore-workspace` — exit 0, resolved 404
  packages from the shared store with 0 downloads.
- `pnpm run build` — exit 0 (`✓ Compiled successfully`, TypeScript finished,
  3/3 static pages generated).
- `pnpm run test` — exit 0, 4 test files passed, 152 tests passed (the new
  `tests/evidence.test.ts` contributes 84 tests; the pre-existing
  contracts/fixtures/foundation suites remain green).
- `pnpm run lint` — exit 0 (`eslint . --max-warnings=0 && tsc --noEmit`).
- Mutation checks before commit: removing the `unavailable_source` active
  check failed 8 tests, removing the current-authorization-generation proof
  check failed 1 test, and removing the stored-record expiry check failed 2
  tests; the tree was restored to green afterwards.
