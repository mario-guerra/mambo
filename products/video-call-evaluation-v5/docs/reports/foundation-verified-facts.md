# Foundation verified facts — MAMBO-57569-01-F1

Access date: 2026-12-27. Pinned base:
`fd32a99cb2a1f77e4cbf6d454bfac522afa3056e`. Every citation below was read
from the pinned-base tree (or from the tree this same commit produces, for
the registry edits named in §3.6-§3.7) with a line-numbered listing; no
product information outside `MAMBO-57569-01-F1` and the MAMBO-E-04 epic was
used to choose any value in this scaffold.

This report discharges the ticket's verification obligation for two live
external integration facts — the repository package/workspace conventions
and the `config/test-commands.v2.toml` schema — and records the protected-path
status of every deliverable path.

## 1. Repository package/workspace conventions

### 1.1 The repository root is not a JavaScript workspace

- Absent at the pinned base: root `package.json`, `pnpm-workspace.yaml`,
  `.npmrc`, `.nvmrc`, `.node-version`, `yarn.lock`, `package-lock.json`. Each
  path was probed directly:

```text
$ for f in package.json pnpm-workspace.yaml .npmrc .nvmrc .node-version yarn.lock package-lock.json; do
    if [ -e "$f" ]; then echo "PRESENT $f"; else echo "ABSENT  $f"; fi
  done
ABSENT  package.json
ABSENT  pnpm-workspace.yaml
ABSENT  .npmrc
ABSENT  .nvmrc
ABSENT  .node-version
ABSENT  yarn.lock
ABSENT  package-lock.json
```

- Root directory listing confirms there is no workspace manifest of any
  package manager at the root (`.agent`, `.dockerignore`, `.git`, `.github`,
  `.gitignore`, `.gitleaks.toml`, `.gitmodules`, `.lockedfiles`, `AGENTS.md`,
  `CONTRIBUTING.md`, `LICENSE`, `README.md`, `architecture-artifacts`,
  `assets`, `config`, `contracts`, `crates`, `deny.toml`, `docs`, `examples`,
  `infra`, `products`, `scripts`, `site`).
- Consequence: a product root owns its own manifest and lockfile, and nothing
  above it declares a pnpm workspace. The registered install therefore runs
  with `--ignore-workspace` so pnpm never walks up out of the product root
  looking for a workspace manifest and never creates workspace artifacts
  above the product root.

### 1.2 The only npm-managed JavaScript subtree in the repository

- `contracts/tests/package.json:1-13` is the repository's only committed
  npm-managed package (`"name": "fab-contract-tests"`, `"type": "module"`,
  exact-pinned `ajv`/`ajv-formats` devDependencies, `package-lock.json`
  committed, `npm ci` install).
- Two CI jobs run JavaScript, both against `contracts/tests`:
  `.github/workflows/rust-ci.yml:81-94` (`actions/setup-node@v4` with
  `node-version: "22"` at `:86-88`, `working-directory: contracts/tests` at
  `:90`, `npm ci` at `:91`, `npm test` at `:94`) and
  `.github/workflows/contracts.yml:15-28` (same shape, `:19-28`).
- Neither job covers `products/**`; no CI job in the repository builds or
  tests a product root. Product roots are gated only by their registered
  `config/test-commands.v2.toml` commands (§3).
- The CI `node-version: "22"` is a CI runner pin, not a product constraint;
  the stage sandbox that runs the registered product commands carries the
  pinned toolchain of §1.3.

### 1.3 Toolchain pins that bound a product root

- `config/plane-a.toml:121-127` is the authoritative toolchain manifest:
  `rustc = "1.100.0"` (`:122`), `node = "26.14.0"` (`:123`),
  `pnpm = "10.34.10"` (`:124`), `playwright = "1.65.2"` (`:125`);
  `available_commands` (`:126`) lists `node`, `npm`, `npx`, `pnpm`, `pnpx`
  and `playwright`; `unavailable_tools` (`:127`) lists `bun`, `yarn`,
  `corepack`, `docker`, `python`, `uv`, `poetry`.
- `infra/plane-a/Dockerfile.sandbox:173-204` installs Node `v26.14.0`
  (`ARG NODE_VERSION=26.14.0` at `:184`, per-architecture SHA-256 at
  `:185-186`, release check at `:202`) and symlinks `node`, `npm`, `npx`,
  `corepack` into `/usr/local/bin` (`:199-200`); `:179` records that npm
  `11.21.3` ships inside that release.
- `infra/plane-a/Dockerfile.sandbox:353-374` installs pnpm `10.34.10`
  (`ARG PNPM_VERSION=10.34.10` at `:358`, checksum at `:359`, verified at
  `:373`) and explicitly notes that the pin matches the product
  `packageManager` field while Node 26 no longer ships corepack.
- `infra/plane-a/Dockerfile.sandbox:360-364` keeps the pnpm store outside the
  worktree (`ENV npm_config_store_dir=/var/cache/pnpm-store`);
  `crates/sandbox/src/lifecycle.rs:698-700` mounts that store into stage
  containers (`-v mambo-pnpm-store:/var/cache/pnpm-store`).
- `crates/sandbox/src/config.rs:49-60` is the planning prompt block derived
  from the same manifest. Two clauses bind this product root:
  - `:55-57`: a JS/TS product registered in `config/test-commands.v2.toml`
    MUST include its deterministic install step (`["npm", "ci"]` or
    `["pnpm", "install", "--frozen-lockfile"]`) BEFORE `build`/`test`/`lint`,
    because clean test checkouts do not commit `node_modules`;
  - `:58-60`: secret-scanner hygiene — test fixtures must use short,
    low-entropy synthetic placeholders and never high-entropy
    hex/base64 or key-like literals.
- Observed in this sandbox: `node -v` → `v26.14.0`, `pnpm -v` → `10.34.10`,
  `npm -v` → `11.21.3`, and `pnpm store path` → `/var/cache/pnpm-store/v10`.
  The product's `package.json` pins `"packageManager": "pnpm@10.34.10"`, which
  is byte-equal to `config/plane-a.toml:124`, so pnpm never downloads a
  package-manager build of its own.

### 1.4 The product root is greenfield at the pinned base

```text
$ git ls-tree fd32a99 --name-only products/
products/video-call-evaluation
products/video-call-evaluation-v2
products/video-call-evaluation-v3
products/video-call-evaluation-v4
```

`products/video-call-evaluation-v5/` does not exist at the pinned base; its
directory listing after this commit is the set declared in §8.

## 2. Absent expected files

The following paths are conventionally expected in a Next.js product root but
do not exist at the pinned base and are **not** created by this ticket, so they
are recorded here explicitly rather than silently skipped:

| Expected path | Status | Note |
| --- | --- | --- |
| root `package.json` | absent | repository root is not a JS workspace (§1.1) |
| root `pnpm-workspace.yaml` | absent | no pnpm workspace; hence `--ignore-workspace` |
| root `.npmrc` / `.nvmrc` / `.node-version` | absent | toolchain pins live in `config/plane-a.toml:121-127` |
| `products/video-call-evaluation-v5/playwright.config.ts` | not in this ticket's deliverable set | the scaffold's `test` script runs Vitest only; no browser is downloaded |
| `products/video-call-evaluation-v5/lib/contracts/index.ts`, `lib/contracts/fixtures.ts` | not in this ticket's deliverable set | contract-kernel work belongs to the sibling contract-kernel feature ticket |
| `products/video-call-evaluation-v5/app/api/**` | absent by design | the placeholder page ships no API route handler; a test asserts no `route.*` file exists under `app/` |
| `products/video-call-evaluation-v5/components/**`, `src/**` | absent at this point | the Tailwind content contract names both roots; a test writes and removes a short-lived probe file under each to prove the globs scan them |

## 3. `config/test-commands.v2.toml` — live schema, readers, and guards

### 3.1 On-disk registry contract

- `config/test-commands.v2.toml:1-18` states the contract: the file is the
  SOLE source of truth for the execution test stage; exact-match key = target
  repository; value = an ORDERED list of `{argv, cwd}`; resolution is a
  deterministic exact-key lookup with no fallbacks, precedence chains, or
  convention probing; absent, duplicate, or malformed entries fail closed
  before dispatch; commands are direct argv vectors, never shell strings;
  `cwd` is a workspace-relative directory; the stage runner executes the list
  strictly in order and the first non-zero exit fails the stage.
- `config/test-commands.v2.toml:25` declares `version = "test-commands.v2"`.
- `config/test-commands.v2.toml:27-29` is the first registered entry
  (`["cargo", "test", "--workspace"]`, `cwd = "crates"`) and fixes the table
  shape used for every additive registration: a repeated
  `[[repositories."mario-guerra/mambo".commands]]` table carrying only `argv`
  and `cwd`.
- `config/test-commands.v2.toml:103-128` is the v4 product block: four
  commands, install first (`:114-116`), then build (`:118-120`), test
  (`:122-124`), lint (`:126-128`).
- `config/test-commands.v2.toml:39-46` records a temporarily withdrawn lint
  entry for the v1 product; nothing in this ticket re-adds or touches it.

### 3.2 Reader schema (orchestration)

- `crates/orchestration/src/execution/test_commands.rs:21` pins
  `TEST_COMMANDS_VERSION = "test-commands.v2"`.
- `crates/orchestration/src/execution/test_commands.rs:60-66`: `Registry`
  deserializes exactly `version: String` and `repositories:
  toml::value::Table` under `#[serde(deny_unknown_fields)]` (`:61`), so an
  unknown top-level key is rejected.
- `crates/orchestration/src/execution/test_commands.rs:68-79`: `Entry`
  (`:70-72`) carries `commands: Vec<Command>`, and `Command` (`:76-79`)
  carries exactly `argv: Vec<String>` and `cwd: String`; both are
  `deny_unknown_fields` (`:69`, `:75`). A command table may therefore carry
  only `argv` and `cwd` in this TOML layer.
- `crates/orchestration/src/execution/test_commands.rs:85-123`:
  `resolve_test_command` parses UTF-8 TOML fail-closed (`:89-92`), requires
  `version == "test-commands.v2"` (`:93-95`), performs an exact repository-key
  lookup with no fallback (`:98-101`), rejects a malformed `Entry` shape
  (`:102-105`), serializes the ordered commands to
  `{"commands":[{"argv":...,"cwd":...},...]}` preserving declaration order
  (`:106-117`), and re-validates the exact bytes through the stage runner's
  strict parser (`:120-121`).

### 3.3 Runner-side strict validation

- `crates/stage-runner/src/adapters.rs:644-791`: `parse_test_commands`
  rejects a non-object document, any top-level key other than `commands`
  (explicitly refusing the superseded single-command `test-command.v1`
  shape), a missing/non-array/empty `commands` list, and any per-command key
  other than `argv`, `cwd`, or `clause`; clause metadata is all-or-none.
- `crates/stage-runner/src/adapters.rs:795-832`: `parse_command_entry`
  requires `argv` to be a non-empty array of non-empty strings (`:799-816`),
  `cwd` to be a string (`:817-821`), and `safe_relative_cwd(cwd)` to hold
  (`:822-827`).
- `crates/stage-runner/src/adapters.rs:609-619`: `safe_relative_cwd` accepts
  `"."` or a clean relative path whose components are all normal — no `..`,
  no absolute path, no backslash. `products/video-call-evaluation-v5`
  satisfies it, exactly as the existing product entries do.

### 3.4 Verification-surface guard

- `crates/stage-runner/src/verify_guards.rs:242-251`:
  `is_verification_surface` classifies
  `config/test-commands.v2.toml` as a verification-surface path (`:243-244`).
- `crates/stage-runner/src/verify_guards.rs:283-318`: `surface_findings` fails
  a patch that touches a verification-surface path unless the ticket's
  `Deliverable paths:` block names it (`:294-301`). This ticket's deliverable
  list names `config/test-commands.v2.toml`, so the registration is in scope.
- `config/verification-profiles.v1.toml` is the *other* verification-surface
  path (`:243`). It is **not** named by this ticket's deliverable paths and is
  therefore not touched; `scope_commands_to_touched_products`
  (`crates/stage-runner/src/verify_guards.rs:978-1029`) falls back to the full
  registered command list for a product root with no product-scoped verify
  entries, so leaving that file untouched cannot skip any check
  (`verify_guards.rs:2006-2014` asserts exactly this fail-closed fallback).

### 3.5 Candidate-command self-execution

- `crates/stage-runner/src/execution.rs:2711-2790`: when a candidate diff
  touches `config/test-commands.v2.toml` (`:2715`), the verify stage extracts
  every newly added command (`verify_guards::added_test_commands`,
  `crates/stage-runner/src/verify_guards.rs:865`) and executes it inside the
  live Plane A sandbox before verify can pass
  (`CANDIDATE_TEST_COMMANDS_RULE`, `verify_guards.rs:54`). All four newly
  added v5 commands were executed successfully (§6), so this guard holds.

### 3.6 Consumer pin that the registration moves

- `crates/orchestration/src/execution/test_commands.rs:256-332` (this
  commit) is the only consumer outside the registry itself that pins the
  shipped registry's resolved command list: it reads
  `config/test-commands.v2.toml` (`:257-261`), resolves it for
  `mario-guerra/mambo` (`:262`), and compares the ordered `argv`/`cwd` list
  against a fixed expected array, asserting the exact length (`:317`) and
  each entry (`:318-327`).
- At the pinned base that array held 16 entries (pinned-base line 265). Adding
  four v5 entries makes it 20 (`:265` in this commit), which is a mechanical,
  non-weakening update of the same exact-equality assertion — the pattern every
  previous registration used. The array was extended in place with the four v5
  entries; the assertion is still exact equality over the full ordered list and
  still forbids `test:e2e` (`:328-331`).
- `crates/orchestration/src/execution/test_commands.rs` is not a
  verification-surface path (`verify_guards.rs:242-251`), so this consumer
  update does not require a deliverable-path declaration; it is recorded here
  because it is the one file outside the product root and the registry that
  this ticket's registration necessarily moves.

### 3.7 Registry edits made

- `config/test-commands.v2.toml:130-137`: comment naming the v5 block,
  program `01a2b8f8-e483-73de-8b1b-ec28a3167381`, the ticket, the frozen
  install, `--ignore-workspace`, and that `test` needs no browser.
- `config/test-commands.v2.toml:139-153`: four commands for
  `cwd = "products/video-call-evaluation-v5"` in execution order:
  1. `:139-141` — `["pnpm", "install", "--frozen-lockfile", "--ignore-workspace"]`
  2. `:143-145` — `["pnpm", "run", "build"]`
  3. `:147-149` — `["pnpm", "run", "test"]`
  4. `:151-153` — `["pnpm", "run", "lint"]`
- The install command precedes build/test/lint, matching §1.3's
  `crates/sandbox/src/config.rs:55-57` requirement.

## 4. Protected-path status

- `.lockedfiles:1-3` states that matching paths must never be modified
  without explicit human (T3) approval, enforced as risk tier T3.
- `.lockedfiles:5-18` is the complete protected glob set:
  `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
  `docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
  `docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
  `.github/workflows/*`, `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`,
  `.lockedfiles`, `.gitignore`, `AGENTS.md`.
- Matching is a whole-path glob (`crates/intake/src/lib.rs:989-1017`,
  applied at `:859-862`): a pattern without `*` must equal the entire changed
  path. No locked glob matches any deliverable path of this ticket
  (`products/video-call-evaluation-v5/**` and
  `config/test-commands.v2.toml`), and the product-root
  `products/video-call-evaluation-v5/.gitignore` is a different path from the
  locked root `.gitignore`.
- Verdict: **no deliverable path and no path touched by this commit is
  protected**. No locked path was created, modified, or deleted.

## 5. Dependency and lockfile decisions

- Permitted dependency set for this ticket: Next.js, React, TypeScript,
  Tailwind CSS, PostCSS, Vitest, ESLint and necessary type/build packages.
  Added: `next 16.5.3`, `react 19.3.1`, `react-dom 19.3.1`;
  dev: `@types/node 24.10.1`, `@types/react 19.3.4`,
  `@types/react-dom 19.3.0`, `@vitejs/plugin-react 6.4.0`,
  `autoprefixer 10.4.21`, `eslint 9.39.5`, `eslint-config-next 16.5.3`,
  `postcss 8.5.23`, `tailwindcss 3.4.19`, `typescript 5.9.3`, `vite 8.4.6`,
  `vitest 5.1.2`. Every version is an exact pin (no ranges). The first,
  lockfile-generating install fetched 8 tarballs from the registry
  (`Progress: resolved 494, reused 399, downloaded 8, added 404`); every
  later `pnpm install --frozen-lockfile --ignore-workspace` from a deleted
  `node_modules` resolved entirely from the shared store with zero downloads
  (`Progress: resolved 404, reused 404, downloaded 0, added 404`).
- No Playwright, no testing-library, no jsdom: the scaffold ships no browser
  suite and no DOM-rendering suite. `app/page.tsx` and `app/layout.tsx` are
  exercised with `react-dom/server`'s `renderToStaticMarkup` in the `node`
  environment, so no extra dependency is required to test them.
- `products/video-call-evaluation-v5/pnpm-lock.yaml` is a `lockfileVersion:
  '9.0'` lockfile with a single importer (`.`), generated by pnpm 10.34.10
  and then re-verified from a deleted `node_modules` with
  `--frozen-lockfile`.
- Secret-scanner hygiene (§1.3, `crates/sandbox/src/config.rs:58-60`): the
  committed test uses only short, low-entropy synthetic literals.

## 6. Clean-dependency-state command outcomes

Run from `products/video-call-evaluation-v5` after
`rm -rf node_modules .next next-env.d.ts tsconfig.tsbuildinfo cache`, in the
same order the registry declares:

```text
$ pnpm install --frozen-lockfile --ignore-workspace
Progress: resolved 404, reused 404, downloaded 0, added 397
Progress: resolved 404, reused 404, downloaded 0, added 403
Progress: resolved 404, reused 404, downloaded 0, added 404
Progress: resolved 404, reused 404, downloaded 0, added 404, done

dependencies:
+ next 16.5.3
+ react 19.3.1
+ react-dom 19.3.1

devDependencies:
+ @types/node 24.10.1
+ @types/react 19.3.4
+ @types/react-dom 19.3.0
+ @vitejs/plugin-react 6.4.0
+ autoprefixer 10.4.21
+ eslint 9.39.5
+ eslint-config-next 16.5.3
+ postcss 8.5.23
+ tailwindcss 3.4.19
+ typescript 5.9.3
+ vite 8.4.6
+ vitest 5.1.2

Done in 28s using pnpm v10.34.10

$ pnpm run build
  Creating an optimized production build ...
✓ Compiled successfully in 3.8s
  Running TypeScript ...
  Finished TypeScript in 2.9s ...
  Collecting page data using 4 workers ...
  Generating static pages using 4 workers (0/3) ...
✓ Generating static pages using 4 workers (3/3) in 90ms
  Finalizing page optimization ...

Route (app)
┌ ○ /
└ ○ /_not-found

○  (Static)  prerendered as static content

$ pnpm run test
 Test Files  1 passed (1)
      Tests  9 passed (9)

$ pnpm run lint
> video-call-evaluation-v5@0.1.0 lint /workspace/products/video-call-evaluation-v5
> eslint . --max-warnings=0 && tsc --noEmit
```

All four commands exit 0 from a clean checkout. `lint` was additionally
verified from a state with `.next/`, `next-env.d.ts` and the tsbuildinfo file
deleted, to confirm `tsc --noEmit` does not depend on a preceding `next
build`.

## 7. Conflict assessment

The v2 schema expresses every element the ticket requires; there is **no**
schema conflict and no parallel format was invented:

| Required element | Expressed by | Citation |
| --- | --- | --- |
| product-root working directory | `cwd = "products/video-call-evaluation-v5"` | `config/test-commands.v2.toml:141`; validated by `safe_relative_cwd` (`crates/stage-runner/src/adapters.rs:609-619`) |
| exact arguments | `argv = ["pnpm", "install", "--frozen-lockfile", "--ignore-workspace"]` | `config/test-commands.v2.toml:140`; `parse_command_entry` (`adapters.rs:795-832`) |
| frozen install ordered ahead of build/test/lint | ordered list, install at `:139-141` before build `:143-145`, test `:147-149`, lint `:151-153` | `config/test-commands.v2.toml:1-18`; `resolve_test_command` preserves declaration order (`crates/orchestration/src/execution/test_commands.rs:106-117`) |
| clean-checkout execution | `--frozen-lockfile` + committed `pnpm-lock.yaml`; no `node_modules` committed | §6 executed outcomes; `products/video-call-evaluation-v5/.gitignore:1-2` |

Downstream dispatch is **not** halted.

## 8. Files created and modified by this ticket

Created under `products/video-call-evaluation-v5/`:

- `package.json`, `pnpm-lock.yaml`, `tsconfig.json`, `next.config.ts`,
  `tailwind.config.ts`, `postcss.config.mjs`, `vitest.config.ts`,
  `eslint.config.mjs`, `.gitignore`
- `app/layout.tsx`, `app/globals.css`, `app/page.tsx`
- `tests/foundation-config.test.ts`
- `docs/reports/foundation-verified-facts.md` (this report)

Modified:

- `config/test-commands.v2.toml` (§3.7)
- `crates/orchestration/src/execution/test_commands.rs` (§3.6 — the shipped
  registry's exact-list consumer test, extended from 16 to 20 entries; no
  assertion weakened)

No other path was created, modified, or deleted.
