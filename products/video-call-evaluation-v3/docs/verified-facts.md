# Verified facts — Rehearsal v3 fail-closed product foundation

**Ticket:** MAMBO-69249-01-01 (member ticket `MAMBO-69249-01`, epic
`MAMBO-E-02-rehearsal-v3`, program `01a272c9-1aaa-7d78-a58d-8a4c3962b161`).

**Implementation access date:** 2026-12-14 (this is the date all repository
inspection, dependency installation, and command execution recorded below
was performed, from the repository checkout at this commit's parent).

This document is searched-and-recorded fact only. It implements nothing
beyond what is cited and records absence precisely where authority or
capability is absent, per `docs/epics/MAMBO-E-02-rehearsal-v3.md`'s
"Architect guidance" ruling 8 and the ticket's "Repository-fact gate."

## 1. Repository-fact gate (ticket "Technical" steps 1–6)

### 1.1 `config/test-commands.v2.toml` registration schema

Read in full. Exact-match-key registry: key = target repository substring
before the final `@`, value = an ordered list of `{argv, cwd}` TOML
array-of-tables entries. Header comment (lines 1–23) states the schema is
the sole source of truth for the execution test stage, resolved by exact
key lookup, with no fallback. The version marker is:

- `version = "test-commands.v2"` — `config/test-commands.v2.toml:25`.

Each command is one `[[repositories."mario-guerra/mambo".commands]]` table
with string-array `argv` and string `cwd` keys, e.g.
`config/test-commands.v2.toml:27-29` (the first `cargo test --workspace`
entry).

### 1.2 Product-local conventions for an independent Next.js product

Inspected the two existing sibling products as the committed convention
baseline:

- `products/video-call-evaluation/` — Next.js 15 (App Router), React 19,
  TypeScript (`tsc --noEmit` as the `lint` script), Tailwind CSS v3 (CSS
  custom properties in `app/globals.css`, referenced only from
  `tailwind.config.ts`, no raw hex values elsewhere), Vitest with a
  `node`-default test environment and a per-file
  `// @vitest-environment jsdom` opt-in for page-render tests
  (`products/video-call-evaluation/vitest.config.ts`,
  `products/video-call-evaluation/tests/homePageRender.test.tsx:1`).
- `products/video-call-evaluation-v2/` — same `package.json` script names
  (`dev`, `build`, `start`, `test`, `lint`) and `tsconfig.json` shape.
- `CONTRIBUTING.md:47-52` — "Each product is self-contained with its own
  README, setup, and test commands… uses a current Node.js LTS."
- `CONTRIBUTING.md:65-66` — "For product changes, the product's own
  test/lint/build commands (for example `npm test`, `npm run lint`,
  `npm run build`) must be green."

This product (`products/video-call-evaluation-v3/`) follows the same
`package.json` script names, `tsconfig.json` shape, Tailwind CSS-custom-
property convention, and Vitest `node`-default/`jsdom`-opt-in test
environment split as both siblings.

### 1.3 `.lockedfiles`

Read in full (`.lockedfiles:1-15`). Matching globs:
`contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
`docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
`docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
`.github/workflows/*`, `infra/plane-b/*`,
`infra/plane-b/sudoers.d/*`, `.lockedfiles`, `.gitignore`, `AGENTS.md`.
None of these globs match any path under `products/video-call-evaluation-v3/`
or `config/test-commands.v2.toml`; no locked path was created, modified,
or deleted by this change.

### 1.4 Whether the v3 command registration already existed

`config/test-commands.v2.toml:75-101` already contains a complete v3
registration, committed by a prior take/operator action
(`git log` shows commit `1e51c09c`, "test-commands: register
video-call-evaluation-v3 (operator-assist)", dated 2026-12-14, predating
this member's work): a block comment (lines 75–85) documenting the
operator's deliberate pre-merge exception, followed by four entries in
the same syntax as the `video-call-evaluation` and `video-call-evaluation-v2`
blocks above it:

- `["npm", "ci"]` at `products/video-call-evaluation-v3` —
  `config/test-commands.v2.toml:87-89`.
- `["npm", "test"]` at `products/video-call-evaluation-v3` —
  `config/test-commands.v2.toml:91-93`.
- `["npm", "run", "lint"]` at `products/video-call-evaluation-v3` —
  `config/test-commands.v2.toml:95-97`.
- `["npm", "run", "build"]` at `products/video-call-evaluation-v3` —
  `config/test-commands.v2.toml:99-101`.

**Finding: the registration was already present and already complete**
(all four required commands, correct `argv`/`cwd` shape, same syntax as
the two sibling products). Per the ticket's step 5 ("Add or complete the
v3 registration only when it is absent or incomplete"), **no change was
made to `config/test-commands.v2.toml` in this commit.** The commit
boundary check in the ticket's "Required command verification" section
(the `git diff-tree` / `awk` filter) is satisfied by this commit touching
only paths under `products/video-call-evaluation-v3/`.

## 2. Toolchain versions and dependency audit

Recorded by direct command execution in
`products/video-call-evaluation-v3/` on 2026-12-14:

- Node version: `v26.14.0` (`node --version`).
- npm version: `11.21.3` (`npm --version`).
- Configured npm registry: `https://registry.npmjs.org/`
  (`npm config get registry`).
- `npm ci` (clean install from the committed `package-lock.json`,
  `lockfileVersion: 3`): completed successfully, 206 packages added, 207
  audited.
- `npm audit --audit-level=high` (**audit execution date: 2026-12-14**,
  against the committed lockfile as installed by `npm ci` above):
  **"found 0 vulnerabilities"** (exit code 0). This is the merge-time
  dependency gate the ticket requires, not a prediction of future
  advisory-database state; the lockfile pins `next@16.5.1`,
  `vitest@^5.1.2` (resolved `5.1.2`), and `@types/node@^22.15.0` precisely
  because the advisory database at implementation time flagged
  `next@15.1.6` (critical: CVE-2025-66478 and others) and
  `vitest@2.x`/`3.x`'s transitive `tinypool`/`vite`/`postcss` chain
  (critical/high) as vulnerable; those versions were deliberately not
  used here for that reason.
- `npm test`, `npm run lint`, `npm run build` all executed successfully
  against the installed tree (see §4).

## 3. Provider-documentation citations

**None applicable.** This member implements no provider integration: the
readiness domain's single factory is a stateless, fail-closed baseline
that never contacts any provider, so there is no provider API, SDK, or
attestation-format documentation to cite. A repository-wide search for
committed OpenAI Realtime or other provider-attestation documentation
specific to this ticket's `VerificationReason`/attestation contract found
none beyond the architecture specification itself
(`docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md`, "Readiness
domain" section, which defines the `ReadinessStatus`/`VerificationReason`
shape this module implements verbatim). No provider capability is
invented or assumed beyond that architecture-specified type shape.

## 4. Command verification results

Executed from `products/video-call-evaluation-v3/` on 2026-12-14, in the
order the ticket specifies:

| Command | Result |
|---|---|
| `npm ci` | Success — 206 packages installed from the committed lockfile. |
| `npm audit --audit-level=high` | Success — 0 vulnerabilities (no high or critical advisories). |
| `npm test` (`vitest run`) | Success — 3 test files, 18 tests, all passing. |
| `npm run lint` (`tsc --noEmit`) | Success — no type errors. |
| `npm run build` (`next build`) | Success — static `/` and `/_not-found`, dynamic `ƒ /api/readiness`. |

A production `next start` smoke check (ephemeral, not committed as a
build artifact) confirmed `GET /api/readiness` returns HTTP 200,
`content-type: application/json`, and body
`{"schemaVersion":"rehearsal-v3.v1","data":{"state":"blocked","supported":false,"fresh":false,"capturePermitted":false,"reasons":["missing_attestation"],"checkedAt":"<ISO-8601>"}}`,
and that the rendered `/` page's HTML contains the literal string
`missing_attestation`.

## 5. Capability classification

**Supported (implemented and tested in this commit):**

- Local, typed readiness domain (`src/readiness/types.ts`,
  `src/readiness/readiness.ts`, `src/readiness/clock.ts`): the
  `VerificationReason`/`ReadinessStatus`/`ApiResponse<T>` types, the
  `blockedReadiness` fail-closed factory, and the `readinessEnvelope`
  schema-versioned wrapper.
- `GET /api/readiness` (`app/api/readiness/route.ts`): a thin adapter that
  returns the envelope factory's output as JSON with no additional logic.
- The participant-facing root page (`app/page.tsx`,
  `app/components/ReadinessNotice.tsx`): renders the same canonical
  blocked decision and the `missing_attestation` reason in readable text.
- Product command scripts (`dev`, `build`, `start`, `test`, `lint`) and
  their factory registration (already present; see §1.4).

**Unsupported / unverified (explicitly out of scope for this member, and
disabled):**

- Provider attestation issuance, validation, signature checking, freshness
  computation, revocation, or binding checks. No code path in this commit
  can ever produce `supported: true`, `fresh: true`, or
  `capturePermitted: true`, or any `VerificationReason` other than
  `"missing_attestation"` — those enum members and the `state: "ready"`
  branch of `ReadinessStatus` are declared only as the architecture's
  shared contract shape for future members to populate.
  `blockedReadiness`'s doc comment states this explicitly
  (`src/readiness/readiness.ts`).
- Browser media capture (`getUserMedia`, `getDisplayMedia`), provider
  SDKs, provider credentials, realtime relay/session creation,
  persistence, or browser storage. None of these APIs, packages, or
  mechanisms appear anywhere in this product's source tree (verified by
  `grep -rn "getUserMedia\|getDisplayMedia\|localStorage\|sessionStorage\|indexedDB" app src` returning no matches, and by `package.json`
  declaring no provider SDK dependency).

## 6. Explicit disabled/no-live-call statements

**All unverified live-provider capabilities remain disabled in this
implementation.** No file in `products/video-call-evaluation-v3/`
constructs, reads, or forwards a provider credential; no file calls a
provider HTTP/WebSocket endpoint; no file reads `process.env` for any
provider key. The only runtime behavior is: compute the current instant
via `src/readiness/clock.ts`, build the fixed `blockedReadiness()` value,
and serialize it — either as the JSON API response
(`app/api/readiness/route.ts`) or as rendered page text
(`app/page.tsx` → `app/components/ReadinessNotice.tsx`).

**This product makes no live provider, browser-media, credential, or
external-service call.** `npm run build` (§4) produces a fully static `/`
route and a dynamic-but-pure `/api/readiness` route with no outbound
network dependency; `npm test` (§4) exercises the real route handler and
the real rendered page directly, offline, with no network, browser-media,
or provider mock required because none of those seams exist yet to mock.
