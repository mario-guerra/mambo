# Verified facts — MAMBO-4752-16-F1 (strict live-outcome schema and pending artifacts)

Access date: 2026-12-27. Pinned base:
`bc42f0a066c61f197c783676ee56e7c1b47af0e4` (`git rev-parse HEAD`; working
tree clean apart from the stage-plumbing directory before any edit in this
take). Every `file:line` citation below was read directly from the pinned-base
tree before the three JSON artifacts were created. Files inspected were
restricted to `products/video-call-evaluation-v4/` and shared repository
tooling/configuration (`config/test-commands.v2.toml`, `contracts/tests/`,
`.github/workflows/contracts.yml`, `.lockedfiles`). No sibling product
implementation source (`products/video-call-evaluation`, `-v2`, `-v3`) was
read: a workspace-wide, filename-only search for an existing live-outcome
schema, pending template, or probe/validation script
(`find . -name '*.schema.json'`, `-iname '*live*'`, `-iname '*pending*'`)
listed paths under those trees but read no file there, and the only matching
schema files in the workspace were the frozen contract schemas under
`contracts/schemas/`.

**Outcome: delivered.**
`products/video-call-evaluation-v4/docs/live-outcome.schema.json`,
`products/video-call-evaluation-v4/docs/live-outcome.pending.template.json`,
`products/video-call-evaluation-v4/docs/live-outcome.pending.example.json`
and this report are committed. Both pending artifacts validate against the
schema and carry `status: "pending"` with `result: "not_run"`. No live
execution is claimed, recorded, or implied anywhere in this take; §12 lists
the Phase-0 obligations that remain unmet.

## 1. Deliverable target-path state at the pinned base

This slice's deliverable paths and their pinned-base state
(`git ls-tree -r --name-only HEAD products/video-call-evaluation-v4/docs`
listed only `docs/provider-facts/provider-facts.md` and eight files under
`docs/reports/`: `MAMBO-4752-05-verified-facts.md`,
`MAMBO-4752-10-BROWSERSUITE-verified-facts.md`,
`MAMBO-4752-10-verified-facts.md`, `MAMBO-4752-12-verified-facts.md`,
`contract-verification.md`, `mambo-4752-14-verified-facts.md`,
`mambo-4752-15-b-contract-verification.md`, `preflight-verified-facts.md`):

| Deliverable path | Pinned-base state |
|---|---|
| `docs/live-outcome.schema.json` | absent — created in this take |
| `docs/live-outcome.pending.template.json` | absent — created in this take |
| `docs/live-outcome.pending.example.json` | absent — created in this take |
| `docs/reports/MAMBO-4752-16-verified-facts.md` | absent — created in this take |

All four paths are new; no pre-existing deliverable content was edited,
replaced, or deleted.

The parent ticket (`docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/MAMBO-4752-16.md:14-23`)
also names six sibling deliverables that are **not** in this slice's
deliverable paths and are absent at the pinned base: `scripts/probes/dry-run.ts`,
`scripts/probes/non-dry-run.ts`, `docs/runbook.md`, `docs/checklist.md`,
`docs/VALIDATION.md`, and `scripts/probes/probes.test.ts` (the product root
has no `scripts/` directory at all: `ls products/video-call-evaluation-v4`
lists `app`, `components`, `docs`, `lib`, `tests` plus configuration files).
They are recorded as unmet Phase-0 obligations in §12, not delivered here.

## 2. Package manager and deterministic install command

- `products/video-call-evaluation-v4/package.json:5` — `"packageManager": "pnpm@10.34.10"`;
  `:6-8` — `"engines": { "node": ">=20.9.0" }`.
- `products/video-call-evaluation-v4/pnpm-lock.yaml:1` — `lockfileVersion: '9.0'`;
  the lockfile is committed (171,386 bytes) and pins every transitive
  resolution, so the install is deterministic.
- Registered deterministic install command: `config/test-commands.v2.toml:114-116`
  — `argv = ["pnpm", "install", "--frozen-lockfile", "--ignore-workspace"]`,
  `cwd = "products/video-call-evaluation-v4"`. The registry comment at
  `config/test-commands.v2.toml:103-112` repeats the command and records that
  `--ignore-workspace` keeps the install from walking out of the product root.
- The product's own browser-test script uses the same install form at
  `products/video-call-evaluation-v4/package.json:15`
  (`"test:browser": "pnpm install --frozen-lockfile --ignore-workspace && playwright test"`).

## 3. TypeScript, test, build, and lint execution path

- `products/video-call-evaluation-v4/package.json:12` — `build`: `next build`;
  `:13` — `test`: `vitest run`; `:14` — `lint`: `eslint . --max-warnings=0 && tsc --noEmit`;
  `:15` — `test:browser`: Playwright.
- All three non-browser commands are registered for this product at
  `config/test-commands.v2.toml:118-120` (build), `:122-124` (test), and
  `:126-128` (lint). The registry comment at `:110-112` records that `test`
  runs the committed Vitest suite only and never invokes Playwright or
  downloads a browser.
- `products/video-call-evaluation-v4/vitest.config.ts:12-13` — `environment: "node"`;
  `:24-29` — collected suites are `tests/**`, `lib/**`, `app/**`, and
  `components/**` matching `*.test.{ts,tsx}`; `:30` — `exclude: ["tests/browser/**"]`.
- `products/video-call-evaluation-v4/tsconfig.json:5` — `strict: true`;
  `:12-14` — path alias `@/*` → `./*`; `:21-22` — `include` is
  `next-env.d.ts`, `**/*.ts`, `**/*.tsx`, `.next/types/**/*.ts`,
  `.next/dev/types/**/*.ts`; `exclude: ["node_modules"]`.
- Consequence for this ticket's artifacts: JSON files under `docs/` are
  neither type-checked (`tsconfig.json:21` collects only `.ts`/`.tsx` and
  generated Next types) nor collected by Vitest (`vitest.config.ts:24-29`).
  Schema conformance of the committed JSON artifacts is therefore proved by an
  explicit validator run (§11.2), not by a registered suite. This take adds no
  test file: the slice's deliverable paths are the four artifacts in §1, and
  the parent ticket assigns the committed probe suite and validation commands
  to `scripts/probes/probes.test.ts` and `docs/VALIDATION.md`
  (`MAMBO-4752-16.md:22-23`).

## 4. Existing JSON Schema validator dependency

- The product manifest declares **no** JSON Schema validator:
  `products/video-call-evaluation-v4/package.json:17-21` (`dependencies`:
  `next`, `react`, `react-dom`) and `:22-40` (`devDependencies`: Playwright,
  Testing Library, types, ESLint, PostCSS/Tailwind, TypeScript, Vite, Vitest).
  No `ajv`, `ajv-formats`, or other draft-2020-12 validator is declared.
- `ajv@6.15.0` appears in the lockfile only as an ESLint toolchain
  dependency: resolution at `pnpm-lock.yaml:935`, its own dependencies at
  `:3296-3299`, the `'@eslint/eslintrc@3.3.7'` edge at `:2741` (block starts
  `:2739`) and the `eslint@9.39.5(jiti@1.21.7)` edge at `:3878` (block starts
  `:3864`). It is absent from the product's `importers` dependency block, it
  is ajv 6 (draft-07 only), and pnpm's strict `node_modules` layout does not
  expose transitive packages to product code. It is not a usable validator.
- The only committed draft-2020-12 validator in the workspace is the frozen
  contract suite: `contracts/tests/package.json:9-12` pins `ajv` `8.20.0` and
  `ajv-formats` `3.0.1`; `contracts/tests/schema-invariants.test.mjs:8-16`
  imports `Ajv2020` from `ajv/dist/2020.js` and compiles with
  `{ strict: true, strictRequired: false, allErrors: true }` plus
  `addFormats`; `contracts/tests/package.json:6-8` and
  `.github/workflows/contracts.yml:22-28` run it with `npm ci` + `npm test`.
- `contracts/tests/node_modules/` did not exist at the pinned base (only
  `package-lock.json` is committed), and the contracts workflow triggers only
  on `contracts/**` and `.github/workflows/contracts.yml`
  (`.github/workflows/contracts.yml:3-11`).
- Epic dependency policy permits a JSON Schema validator as a development
  category (`docs/epics/MAMBO-E-03-rehearsal-v4.md:184`) and the parent ticket
  records the same permission (`MAMBO-4752-16.md:39-40`). This slice adds no
  dependency at all: it edits no manifest and no lockfile.

## 5. Provider and browser boundary seams (mock points for later probes)

Provider boundary (C8) — `products/video-call-evaluation-v4/lib/provider/transport.ts`
unless stated:

| Seam | File:line |
|---|---|
| Adapter mode union `"production" \| "test"` | `lib/provider/transport.ts:181-184` |
| Injected server environment type (never the ambient `process.env`) | `lib/provider/transport.ts:193-196` |
| Credential env var name `OPENAI_API_KEY` | `lib/provider/transport.ts:86-87` |
| Injectable socket request/factory (`ProviderSocketRequest`, `ProviderSocketFactory`) | `lib/provider/transport.ts:239-251` |
| Production vs test adapter selection types | `lib/provider/transport.ts:263-278` |
| Server-only guard `assertServerRuntime` | `lib/provider/transport.ts:299-303` |
| `assertProductionSelection` requires an injected env object | `lib/provider/transport.ts:342-350` |
| Production credential read at `start()`; missing/blank value throws `PROVIDER_CREDENTIAL_UNAVAILABLE` | `lib/provider/transport.ts:1018-1028` |
| Literal-mode dispatch; no env flag, `NODE_ENV`, or credential-presence heuristic selects the test adapter | `lib/provider/transport.ts:1262-1290` |
| Route-level construction: test adapter only through the guarded non-production test seam, else production with `env: seams?.env ?? process.env` | `app/api/sessions/[id]/relay/envelope/route.ts:715-750` (`:722`, `:731-746`) |

Browser boundary (C9):

| Seam | File:line |
|---|---|
| Single production boundary over `navigator.mediaDevices`, `window` `pagehide`, and monotonic `nowMs` | `components/capture/CaptureAdapter.ts:18-23` |
| Structural track/stream substitutes `MediaTrackLike` / `MediaStreamLike` | `components/capture/CaptureAdapter.ts:49-62` |
| `MediaCaptureAdapter` interface consumed by the state machine | `components/capture/CaptureAdapter.ts:110-119` |
| Injected `BrowserMediaDevices`, `pagehide` target, and adapter options | `components/capture/CaptureAdapter.ts:137-160` |
| `BrowserCaptureAdapter` class and its `mediaDevicesOverride` seam | `components/capture/CaptureAdapter.ts:235`, `:244`, `:250-256` |
| `SourceManagerOptions` requires an injected `adapter: MediaCaptureAdapter` | `lib/capture/sourceManager.ts:222-227` |
| `createSourceManager(options)` factory | `lib/capture/sourceManager.ts:368` |
| Real-browser suite (outside the registered `test` command) | `playwright.config.ts:27` (`testDir`), `:53` (`webServer`), `tests/playwright/activation.spec.ts`, `tests/playwright/harness/index.html` |

## 6. Configuration validator

Two committed fail-closed gates exist; the product has no separate runtime
configuration module.

- **Provider-fact / deployment-configuration registry validator (C1):**
  `lib/provider-facts/index.ts:714-716` — `validateProviderFactsRegistry(record)`
  returning a violation list, consumed by readiness through
  `lib/readiness/evaluateReadiness.ts:386-398` (`readVerifiedProviderFacts`);
  a registry that fails validation makes the deployment configuration
  unverifiable and yields `capturePermitted === false`
  (`lib/readiness/evaluateReadiness.ts:14-16`; evaluator entry `:643`).
- **Production provider configuration gate (C8):**
  `lib/provider/transport.ts:342-350` (`assertProductionSelection` rejects a
  missing env object) and `lib/provider/transport.ts:1018-1028`
  (`readCredential` throws `PROVIDER_CREDENTIAL_UNAVAILABLE` on a missing or
  blank `OPENAI_API_KEY`), behind the server-only guard at `:299-303`.
- **Fail-closed readiness route seam (C3):** the route hands C2 an unattested
  input with no trusted keys so the verifier returns its own blocked decision
  instead of a fabricated one — `app/api/readiness/check/route.ts:302-328`
  (`UNATTESTED_VERIFICATION_INPUT` at `:314`), consumed at `:478`.
- **Ambient environment reads** in the product are limited to the provider env
  injection (`app/api/sessions/[id]/relay/envelope/route.ts:746`) and
  route-local test-seam guards that disable themselves in production:
  `app/api/sessions/route.ts:150`,
  `app/api/sessions/[id]/lifecycle/route.ts:161`,
  `app/api/sessions/[id]/relay/envelope/route.ts:284`,
  `lib/session/runtime.ts:121`, `lib/session/read-only-route.ts:183`,
  `lib/retention/retrieval-route.ts:161` (each a
  `process.env.NODE_ENV === "production"` guard).

## 7. Registered command handling

- `config/test-commands.v2.toml:1-18` documents the registry contract:
  exact-match key = target repository; value = an ordered list of
  `{argv, cwd}` commands; direct argv vectors, never shell strings; the stage
  runner executes them strictly in order and the first non-zero exit fails the
  stage; absent, duplicate, or malformed entries fail closed before dispatch;
  no model ever selects or edits a command.
- `config/test-commands.v2.toml:25` — `version = "test-commands.v2"`.
- The product's entry block: comment `:103-112`; commands at `:114-116`
  (install), `:118-120` (build), `:122-124` (test), `:126-128` (lint).
- `config/test-commands.v2.toml` matches no `.lockedfiles:5-18` glob, but it is
  shared repository configuration outside this slice's deliverable paths and
  is not edited here. The product exposes no command registry of its own
  beyond `package.json:9-16`.

## 8. Prerequisite MAMBO-4752-15 artifacts

`docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/MAMBO-4752-15.md:14-18`
names four deliverable paths; the prerequisite take delivered them plus
companion modules and verification reports:

| Artifact | File:line / state |
|---|---|
| Retention TTLs, expiry sweep, tombstones, retrieval helpers, operational journal | `lib/retention/expiry.ts` — `runExpirySweep` `:1032`, `ensureExpiryScheduler` `:1061`, module-load arming `:1097`, `ExpiryTombstoneRegistry` `:189`, `OperationalJournal` `:578`, `RetentionStore.getReport` / `getEvidence` `:888` / `:908` |
| Report retrieval route | `app/api/sessions/[id]/report/route.ts:23-25` (`runtime = "nodejs"`, `GET`) |
| Evidence retrieval route | `app/api/sessions/[id]/evidence/[evidenceId]/route.ts:19-21` |
| Expiry suite | `lib/retention/expiry.test.ts` (collected by `vitest.config.ts:27`) |
| Route-local retention projection | `lib/retention/retrieval-route.ts` |
| Member A contract verification (PARKED: `server-bootstrap-seam` absent) | `docs/reports/contract-verification.md:11-17` |
| Member B contract verification (delivered, one parked branch) | `docs/reports/mambo-4752-15-b-contract-verification.md:11-19`; consumed-seam table `:49-57`; parked branch `:61-107`; route taxonomy `:108-133`; `.lockedfiles` status `:135-154`; executed verification `:156-175` |

Items inherited from MAMBO-4752-15 and still unmet at this base:

- No approved startup seam arms the expiry scheduler. Arming is a module-load
  side effect (`lib/retention/expiry.ts:1095-1097`), and
  `docs/reports/contract-verification.md:11-17` records the parking of the
  scheduler-bootstrap work. No caller of `ensureExpiryScheduler` exists
  outside `lib/retention/expiry.ts` (only the definition at `:1061`, the
  self-call at `:1097`, and `lib/retention/expiry.test.ts:27`, `:635-636`).
- The never-available report branch is parked on a taxonomy gap:
  `docs/reports/mambo-4752-15-b-contract-verification.md:15-19` and `:61-107`.

Both are prerequisites of the live-validation work this slice prepares for;
neither is affected by, nor claimed as resolved by, this take.

## 9. `.lockedfiles` protection

`.lockedfiles:5-18` protects exactly: `contracts/schemas/*` (`:5`),
`contracts/tests/*` (`:6`), `docs/policies/*` (`:7`),
`docs/architecture/adr/*` (`:8`),
`docs/architecture/reference-architecture.md` (`:9`), `docs/critiques/*`
(`:10`), `docs/tickets/phase-1/*` (`:11`), `.agent/workflows/*` (`:12`),
`.github/workflows/*` (`:13`), `infra/plane-b/*` (`:14`),
`infra/plane-b/sudoers.d/*` (`:15`), `.lockedfiles` (`:16`), `.gitignore`
(`:17`), `AGENTS.md` (`:18`).

Every path this take creates matches none of those globs — all four live
under `products/video-call-evaluation-v4/docs/`, which no glob covers:

- `products/video-call-evaluation-v4/docs/live-outcome.schema.json` — not matched
- `products/video-call-evaluation-v4/docs/live-outcome.pending.template.json` — not matched
- `products/video-call-evaluation-v4/docs/live-outcome.pending.example.json` — not matched
- `products/video-call-evaluation-v4/docs/reports/MAMBO-4752-16-verified-facts.md` — not matched

No locked file was created, modified, or deleted. `contracts/schemas/*` and
`contracts/tests/*` — the frozen contract schemas and the ajv suite — were
read only; the schema's digest convention cites them (§11.1) without editing
or extending them.

## 10. Existing validation-tooling path to reuse

- **No product-level validation tooling exists at the pinned base.** The
  product root has no `scripts/` directory, no `docs/VALIDATION.md`, no schema
  validator dependency (§4), and no registered probe or schema-validation
  command in `config/test-commands.v2.toml:114-128`. The repository-root
  `scripts/` directory holds only operator shell scripts
  (`auto-advance.sh`, `brand-scrub.sh`, `control-plane-up.sh`,
  `engine-host.sh`, `mcp-operator-launch.sh`, `setup-scanners.sh`); none
  validates JSON Schema or product documents.
- **The one reusable validator path is `contracts/tests/`:**
  `contracts/tests/package.json:6-12` (ajv `8.20.0` + `ajv-formats` `3.0.1`,
  `npm test`), `contracts/tests/schema-invariants.test.mjs:8-26` (Ajv2020
  compiled in strict mode, then positive/negative instances per invariant),
  and the CI job at `.github/workflows/contracts.yml:22-28`. It is reusable
  as a *pattern* and as the repository's pinned validator version, not as a
  scanner of product documents: `schemasDir` is `../schemas`
  (`schema-invariants.test.mjs:14`), the suites load only the frozen contract
  schemas (`:19-21`), the path is locked (`.lockedfiles:5-6`), and it can run
  only after `npm ci` inside `contracts/tests/`.
- Because the product declares no validator and this slice's deliverable
  paths contain no manifest, the committed artifacts were validated with the
  same pinned validator version the repository already fixes
  (`ajv@8.20.0`, `ajv/dist/2020.js`), installed in a scratch directory
  outside the repository; §11.2 records the executed results. A committed
  positive and negative validation command, its documentation, and its test
  are the parent ticket's remaining deliverables (`MAMBO-4752-16.md:22-23`).

## 11. What this slice commits and how it was verified

### 11.1 Strict live-outcome schema (`docs/live-outcome.schema.json`)

JSON Schema draft 2020-12, matching the frozen contract schemas' draft and
house style (`contracts/schemas/program-evidence.v0.schema.json:2-3` for
`$schema`/`$id`, its `allOf` + `if`/`then` shape, and "property must be absent"
expressed as `properties: { "<name>": false }` as in
`contracts/schemas/evidence-envelope.v2.schema.json:196-203`).

- `"type": "object"`, `"additionalProperties": false`, required
  `["schema_version", "status", "result"]`.
- `schema_version`: `const "live-outcome.v1"`, following the product's
  schema-tag convention (`lib/contracts/index.ts:10-15`: `readiness.v1`,
  `session.v1`, `relay.v1`, `usage.v1`, `evidence.v1`, `report.v1`).
- `status`: `enum ["pending", "executed"]`; `result`: `enum ["not_run", "passed", "failed"]`.
- `executed_at`: `$ref "#/$defs/utcInstant"`, a strict ISO-8601 UTC instant
  pattern mirroring the product's instant grammars
  (`lib/session/lifecycle.ts:160-161`, `lib/readiness/evaluateReadiness.ts:160-161`):
  `^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(\.[0-9]{1,3})?Z$`.
  No `format` keyword is used, so the schema compiles under a plain ajv 8
  install with no `ajv-formats` plugin.
- `evidence`: non-empty array (`minItems: 1`) of `#/$defs/evidenceReference`,
  each object `additionalProperties: false` with required `recorded_at`
  (`utcInstant`), `path` (product-root-relative committed artifact path,
  `^[A-Za-z0-9][A-Za-z0-9._-]*(/[A-Za-z0-9][A-Za-z0-9._-]*)*$`, rejecting
  absolute paths, `..` segments, backslashes, trailing slashes and
  leading-dot segments), and `sha256` (`^sha256:[0-9a-f]{64}$`, the digest
  convention fixed by the frozen schemas such as
  `contracts/schemas/evidence-envelope.v2.schema.json:56-57`).
- Conditional 1 (`allOf[0]`): `if` `status` `const "pending"` → `then`
  `result` `const "not_run"` plus `executed_at: false` and `evidence: false`.
  A pending record therefore cannot carry a pass/fail result, an execution
  timestamp, or any evidence reference.
- Conditional 2 (`allOf[1]`): `if` `status` `const "executed"` → `then`
  `required ["executed_at", "evidence"]` with `result` `enum ["passed", "failed"]`,
  so an executed record must carry its timestamp and evidence and cannot
  report `not_run`.

Why the pending template and example carry the same three fields: with
`additionalProperties: false` and conditional 1 in force, the only conformant
pending instance contains exactly `schema_version`, `status`, and `result`
with `status: "pending"` and `result: "not_run"`. The template is the skeleton
an operator copies; the example is the positive validation instance. The two
files are byte-identical for that reason (`cmp` exit 0), and neither can be
read as a completed live outcome.

### 11.2 Executed verification

Commands executed against the tree committed by this take:

| Step | Command (cwd) | Result |
|---|---|---|
| deterministic install | `pnpm install --frozen-lockfile --ignore-workspace` (`products/video-call-evaluation-v4`) | exit 0 — no dependency added, lockfile unchanged |
| build | `pnpm run build` (same cwd) | exit 0 — Next.js 16.5.3 production build compiled; 10 routes emitted |
| test | `pnpm run test` (same cwd) | exit 0 — `Test Files  22 passed (22)`, `Tests  1386 passed (1386)` |
| lint | `pnpm run lint` (same cwd) | exit 0 — `eslint . --max-warnings=0 && tsc --noEmit` produced no warnings or errors |
| schema compile | ajv 8.20.0 (`Ajv2020`, `ajv/dist/2020.js`), scratch dir outside the repository | exit 0 — compiles under `{strict: true, strictRequired: false, allErrors: true}` (the `contracts/tests/schema-invariants.test.mjs:15` settings), under bare ajv defaults with no `ajv-formats`, and under `strictRequired: true` |
| schema matrix | same ajv 8.20.0 harness, 33 instances | exit 0 — 5 accepted and 28 rejected, all as expected |

The 33-instance matrix (harness kept outside the repository, not committed):

- accepted (5): the committed pending template file; the committed pending
  example file; a minimal pending record; an executed `passed` record with
  `executed_at` and one evidence reference; an executed `failed` record with a
  millisecond timestamp and two evidence references.
- rejected (28): pending with `result: "passed"`; pending with
  `result: "failed"`; pending with `executed_at`; pending with
  `executed_at: null`; pending with `evidence`; pending with `evidence: []`;
  executed with `result: "not_run"`; executed missing `executed_at`; executed
  missing `evidence`; executed with `evidence: []`; missing `status`; missing
  `result`; missing `schema_version`; wrong `schema_version` const; unknown
  `status`; unknown `result`; extra top-level property; extra evidence-object
  property; evidence reference missing `recorded_at`; `executed_at` with a
  numeric offset; numeric `executed_at`; evidence `path` with a `..` segment;
  evidence `path` absolute; digest without the `sha256:` prefix; digest with
  uppercase hex; `recorded_at` of the wrong shape; a non-object instance;
  `null`.

No harness, CI, registry, or frozen file was edited; no test was deleted,
renamed, skipped, ignored, or weakened; no lint-suppression attribute was
added.

## 12. Unmet Phase-0 obligations (no live execution is claimed)

Every obligation below is **unmet at this base**; none is claimed as met
anywhere in this report or in the committed artifacts. Citations give the
obligation's source and the live-tree evidence of its unmet state.

| Obligation | Source citation | Live-tree state |
|---|---|---|
| Dry-run probes using mocked provider/browser boundaries | `docs/epics/MAMBO-E-03-rehearsal-v4.md:207`; `MAMBO-4752-16.md:15` | `products/video-call-evaluation-v4/scripts/probes/dry-run.ts` absent — no `scripts/` directory in the product root |
| Non-dry-run probes failing closed without configuration | `docs/epics/MAMBO-E-03-rehearsal-v4.md:208`; `MAMBO-4752-16.md:16` | `scripts/probes/non-dry-run.ts` absent |
| Operator runbook | `docs/epics/MAMBO-E-03-rehearsal-v4.md:209`; `MAMBO-4752-16.md:17` | `docs/runbook.md` absent (`docs/` holds only `provider-facts/` and `reports/`) |
| Operator checklist (readiness through document truthfulness) | `docs/epics/MAMBO-E-03-rehearsal-v4.md:214`; `MAMBO-4752-16.md:18` | `docs/checklist.md` absent |
| Positive and negative schema validation commands, documented | `docs/epics/MAMBO-E-03-rehearsal-v4.md:212`; `MAMBO-4752-16.md:22` | `docs/VALIDATION.md` absent; no validation script in the product; `config/test-commands.v2.toml:114-128` registers only install/build/test/lint |
| Committed schema-conformance test | `MAMBO-4752-16.md:23` (`scripts/probes/probes.test.ts`) | absent; `vitest.config.ts:24-29` would discover `tests/**` or `lib/**` suites if one were committed |
| Product-declared JSON Schema validator | `docs/epics/MAMBO-E-03-rehearsal-v4.md:184`; `MAMBO-4752-16.md:39-40` | none declared (`package.json:17-40`); only transitive `ajv@6.15.0` via ESLint (`pnpm-lock.yaml:935`, `:2741`, `:3878`) |
| Expiry scheduler armed from an approved startup seam | `docs/reports/contract-verification.md:11-17`; `lib/retention/expiry.ts:1095-1097` | module-load self-arming only; no startup seam, no external caller |
| Never-available report error taxonomy | `docs/reports/mambo-4752-15-b-contract-verification.md:15-19`, `:61-107` | parked; the never-available branch is not emitted |
| Provider facts grounded from primary sources (transport, authentication, attestation, retention controls, tariffs) | `docs/epics/MAMBO-E-03-rehearsal-v4.md:186-188`; `docs/provider-facts/provider-facts.md:17-21` | every claim recorded `unverifiable` and every capability disabled; 25 `esc_*` escalation entries in `lib/provider-facts/index.ts:278-498` |
| Live credentials, signing keys, configured provider project, operator hardware | `docs/epics/MAMBO-E-03-rehearsal-v4.md:190` | none present, none required, none used; no live probe was executed in this take |
| Committed executed live outcome record | `docs/epics/MAMBO-E-03-rehearsal-v4.md:216`, `:165` (INV-12) | none; the only live-outcome documents committed are the two pending artifacts in §11.1 |

This take performed no live provider probe, no browser capture, no provider
call, and no operator action; the only network use was fetching the pinned
package set for `pnpm install` and for the scratch validator.
`docs/live-outcome.schema.json` is the only place a recorded live outcome can
be represented, and both committed instances of it are `status: "pending"`
with `result: "not_run"`.
