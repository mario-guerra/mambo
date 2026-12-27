# Contract verification and parked-branch findings — MAMBO-4752-15-B

Access date: 2026-12-27. Pinned base:
`4c25abd5516a6ae42e80901e4300ffcfe19eb3f7` (`git rev-parse HEAD`; working
tree clean apart from the stage-plumbing directory before any edit in this
take). Every `file:line` citation below was read directly from the pinned-base
tree before the deliverable modules were written. Only
`products/video-call-evaluation-v4/` and shared repository configuration were
inspected.

**Outcome: delivered, with one parked branch.**
`products/video-call-evaluation-v4/app/api/sessions/[id]/report/route.ts`,
`products/video-call-evaluation-v4/app/api/sessions/[id]/evidence/[evidenceId]/route.ts`,
and `products/video-call-evaluation-v4/lib/retention/expiry.test.ts` are
delivered. The never-available report branch is **parked** per the ticket's
`never-available-report-escalation` bar intent because the approved C0
taxonomy carries no truthful error code for a report that never existed for a
live session (§2). No misleading `REPORT_EXPIRED` or session code is emitted
for that branch.

## 1. Absent consumed seams from member A (C14 core surface)

The ticket's `Consumes` block names four seams from member A
(`retention-ttl-constants`, `expiry-sweep`, `expiry-tombstones`,
`retrieval-helpers-readonly`) and `file-operational-journal`, all expected to
live in `products/video-call-evaluation-v4/lib/retention/expiry.ts`. At the
pinned base:

- `products/video-call-evaluation-v4/lib/retention/` **did not exist**
  (`git ls-tree -r --name-only HEAD products/video-call-evaluation-v4/lib`
  showed no `retention` path).
- `products/video-call-evaluation-v4/docs/reports/contract-verification.md:14-18`
  records that MAMBO-4752-15-A **PARKED** because the consumed
  `server-bootstrap-seam` is absent, and that
  `products/video-call-evaluation-v4/lib/retention/expiry.ts` and
  `products/video-call-evaluation-v4/lib/retention/expiry.test.ts` were **not
  created** by member A.
- `products/video-call-evaluation-v4/docs/reports/contract-verification.md:1-12`
  names the parking reason. No approved startup seam exists at the pinned
  base.

Because this ticket's deliverable and bar intentions require the retention
domain functions to exist (for example `post-sweep-non-revival`,
`journal-never-replayed`, and `expiry-test-matrix` "exercising exported domain
functions"), this take supplies the consumed C14 core itself in
`products/video-call-evaluation-v4/lib/retention/expiry.ts`:

| Seam | Delivered export(s) | File:line |
|---|---|---|
| retention-ttl-constants | `REPORT_RETENTION_TTL_MS`, `EVIDENCE_RETENTION_TTL_MS`, `OPERATIONAL_RETENTION_TTL_MS`, `RETENTION_TTL_MS`, `effectiveExpiryMs`, `effectiveExpiry` | `lib/retention/expiry.ts:41`, `:44`, `:47`, `:52`, `:123`, `:151` |
| expiry-sweep | `RetentionStore.sweep`, `runExpirySweep`, `ensureExpiryScheduler` (module-load idempotent arming; no approved startup seam exists, so no invented bootstrap seam is added) | `lib/retention/expiry.ts:945`, `:1032`, `:1060` |
| expiry-tombstones | `ExpiryTombstoneRegistry` (bounded per-session and per-registry) | `lib/retention/expiry.ts:189` |
| retrieval-helpers-readonly | `RetentionStore.getReport`, `RetentionStore.getEvidence`, `projectReport`, `projectEvidenceRecord` | `lib/retention/expiry.ts:888`, `:908`, `:358`, `:432` |
| file-operational-journal | `OperationalJournal` over injected filesystem adapter + path | `lib/retention/expiry.ts:578` |

Route support (auth gate, limiter, error mapping, handler seams) is in
`products/video-call-evaluation-v4/lib/retention/retrieval-route.ts`; both
deliverable route files are thin `GET` wrappers exporting only `runtime` and
`GET`.

## 2. Parked branch — never-available report taxonomy finding

Bar intent `never-available-report-escalation`: "a never-available report
branch consults only the approved C0 taxonomy; if an operator-approved truthful
code exists it is used and tested, otherwise the branch is parked by committing
contract-verification findings and no misleading `REPORT_EXPIRED` or session
code is emitted."

### 2.1 Approved C0 taxonomy consulted

`products/video-call-evaluation-v4/lib/contracts/index.ts:248-277` declares the
closed `ErrorCode` union. Every code considered for "session exists and is live,
but no report was ever stored for it":

| Candidate C0 code | Line | Why it is not truthful for a never-available report |
|---|---|---|
| `REPORT_EXPIRED` | `:270` | The report never existed, so nothing expired. Emitting it is explicitly misleading. |
| `SESSION_NOT_FOUND` | `:257` | The session exists. |
| `SESSION_EXPIRED` / `SESSION_LOST` | `:258`, `:259` | The session is live and present. |
| `EVIDENCE_INVALID` | `:269` | Evidence-specific; no evidence was requested. |
| `RATE_LIMITED` | `:276` | The limiter admitted the request. |
| `MALFORMED_INPUT` | `:277` | The path, query, and cookie were well formed. |
| `RECOVERY_AUTH_INVALID` | `:260` | The recovery cookie verified. |
| `RECOVERY_RATE_LIMITED` | `:261` | Not used by retrieval (`RATE_LIMITED` is the retrieval code). |
| `CAPABILITY_*`, `READINESS_BLOCKED`, `SETTLEMENT_PENDING`, `USAGE_*`, `EVALUATION_*`, `RELAY_*`, `ILLEGAL_TRANSITION` | `:249-275` | None describes report availability. |

**Finding:** the approved C0 taxonomy (`lib/contracts/index.ts:248-277`)
contains **no** operator-approved truthful code for a report that was never
available for an existing, live session.

### 2.2 Parked branch decision

- The branch is parked as a contract-verification finding (this document).
- `lib/retention/retrieval-route.ts:76` declares the route-local
  `REPORT_UNAVAILABLE` code, mapped to `404` at `:88`.
- `lib/retention/retrieval-route.ts:390` emits `404 REPORT_UNAVAILABLE` only
  when the session is live and the retention store has neither a live report
  nor an expiry tombstone for it. `REPORT_EXPIRED` is emitted only when a
  report existed and expired (`:387-388`); session codes are emitted only from
  the C4 session lookup.
- The branch is tested at `lib/retention/expiry.test.ts:834-847`: it asserts
  `404 { error: { code: "REPORT_UNAVAILABLE" } }` and explicitly asserts the
  code is neither `REPORT_EXPIRED` nor a `SESSION_*` code.
- Follow-up required from the operator: approve a truthful C0 error code for
  a never-available report (or ratify the route-local `REPORT_UNAVAILABLE`
  code). No C0 file is edited by this ticket (C0 is frozen).

## 3. Route error taxonomy mapping delivered

`lib/retention/retrieval-route.ts:65-88` maps the approved taxonomy exactly as
the ticket requires:

| Situation | Envelope | HTTP | Source |
|---|---|---|---|
| malformed path segment / query / missing params | `{ error: { code: "MALFORMED_INPUT" } }` | 400 | `retrieval-route.ts:68`, `:255`, `:290-307` |
| invalid / missing / cross-session / duplicate recovery cookie | `{ error: { code: "RECOVERY_AUTH_INVALID" } }` | 401 | `retrieval-route.ts:69`, `:319-325` |
| retrieval limiter exceeded (30/min/session) | `{ error: { code: "RATE_LIMITED" } }` | 429 | `retrieval-route.ts:50`, `:70`, `:314-317` |
| unknown session | `{ error: { code: "SESSION_NOT_FOUND" } }` | 404 | `retrieval-route.ts:335-336` |
| process loss / `lost` phase | `{ error: { code: "SESSION_LOST" } }` | 410 | `retrieval-route.ts:337-338`, `:348-350` |
| elapsed / `expired` session | `{ error: { code: "SESSION_EXPIRED" } }` | 410 | `retrieval-route.ts:339-340`, `:351-353` |
| report expired (live record past `expiresAt` or tombstone) | `{ error: { code: "REPORT_EXPIRED" } }` | 410 | `retrieval-route.ts:386-388` |
| report never available for a live session | `{ error: { code: "REPORT_UNAVAILABLE" } }` | 404 | `retrieval-route.ts:389-390` (parked, §2) |
| evidence expired (live record past `expiresAt` or tombstone) | `{ error: { code: "EVIDENCE_INVALID", reason: "expired" } }` | 410 | `retrieval-route.ts:134-140`, `:425-427` |
| evidence cross-session or unknown (indistinguishable) | `{ error: { code: "EVIDENCE_INVALID", reason: "unavailable" } }` | 404 | `retrieval-route.ts:134-140`, `:428-434` |
| internal failure (mirrors existing route-local 500 posture) | `{ error: { code: "RETRIEVAL_FAILED" } }` | 500 | `retrieval-route.ts:77`, `:89` |

Every response sets `Cache-Control: no-store`
(`retrieval-route.ts:56`, `:122-124`). Response bodies are strict allowlisted
projections: the report body is the contract `Report` allowlist
(`expiry.ts:358-425`), and the evidence body is
`{ schema_version, evidence: <allowlisted redacted EvidenceRecord>, validity: { valid, evaluatedAt, expiresAt } }`
(`retrieval-route.ts:437-445`). No cookie, capability, raw media, or unknown
field is serialised.

## 4. `.lockedfiles` status

`.lockedfiles:5-18` protects: `contracts/schemas/*`, `contracts/tests/*`,
`docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`, `.gitignore`,
`AGENTS.md`. Every path created or modified by this take is under
`products/video-call-evaluation-v4/` and matches none of those globs:

- `app/api/sessions/[id]/report/route.ts` — not matched
- `app/api/sessions/[id]/evidence/[evidenceId]/route.ts` — not matched
- `lib/retention/expiry.ts` — not matched
- `lib/retention/retrieval-route.ts` — not matched
- `lib/retention/expiry.test.ts` — not matched
- `lib/session/runtime.ts` — not matched (added the retrieval route clock seam
  keys to the shared clock resolver)
- `docs/reports/mambo-4752-15-b-contract-verification.md` — not matched

No locked file was created, modified, or deleted.

## 5. Test discovery and executed verification

`vitest.config.ts:24-30` collects `tests/**`, `lib/**`, `app/**`, and
`components/**` test files, so `lib/retention/expiry.test.ts` is discovered by
the registered `pnpm run test` command with no harness change.

Commands executed from `products/video-call-evaluation-v4` against the tree
committed by this take:

| Step | Command | Result |
|---|---|---|
| deterministic install | `pnpm install --frozen-lockfile --ignore-workspace` | exit 0 — no dependency added |
| build | `pnpm run build` | exit 0 — Next.js 16.5.3 production build compiled successfully; routes `/api/sessions/[id]/report` and `/api/sessions/[id]/evidence/[evidenceId]` emitted |
| test | `pnpm run test` | exit 0 — `Test Files  22 passed (22)`, `Tests  1386 passed (1386)` |
| lint | `pnpm run lint` | exit 0 — `eslint . --max-warnings=0 && tsc --noEmit` produced no warnings or errors |
| focused | `pnpm exec vitest run lib/retention/expiry.test.ts` | exit 0 — `Test Files  1 passed (1)`, `Tests  33 passed (33)` |

No harness, CI, or verification registry was edited; no test was deleted,
renamed, skipped, ignored, or weakened; no lint-suppression attribute was
added.
