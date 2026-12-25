# Preflight verified facts — MAMBO-4752-01-SCAFFOLD

Access date: 2026-12-24. Pinned base:
`6da60efe93b9565c4ec92c3cfb425a3f5d2c6799`. Every line citation below was
read directly from the pinned-base tree **before any edit** in this take.
This report supersedes `docs/reports/phase0-verified-facts.md` (same
product root), which was observed at preflight to be stale against the
pinned base (see §4).

## 1. `config/test-commands.v2.toml` — live schema and reader behavior

### 1.1 On-disk registry convention

- `config/test-commands.v2.toml:1-18` states the contract: the file is the
  sole source of truth for the execution test stage; the exact-match key
  is the target repository; each value is an ORDERED list of `{argv, cwd}`
  commands; lookup has no fallbacks, precedence chains, or convention
  probing; absent, duplicate, or malformed entries fail closed before
  dispatch; commands are direct argv vectors, never shell strings; `cwd`
  is workspace-relative.
- `config/test-commands.v2.toml:25` declares `version = "test-commands.v2"`.
- Existing product commands are declared as repeated
  `[[repositories."mario-guerra/mambo".commands]]` tables carrying only
  `argv` and `cwd`, e.g. `config/test-commands.v2.toml:27-30` (workspace
  `cargo test --workspace` in `crates`). Additive registration uses that
  exact table shape.

### 1.2 Reader schema (orchestration)

- `crates/orchestration/src/execution/test_commands.rs:60-66`: `Registry`
  deserializes exactly `version: String` and `repositories:
  toml::value::Table` with `#[serde(deny_unknown_fields)]` (`:61`); unknown
  top-level fields are rejected.
- `crates/orchestration/src/execution/test_commands.rs:68-79`: each
  repository entry is `Entry { commands: Vec<Command> }` (`:68-72`) and
  each command is `Command { argv: Vec<String>, cwd: String }` (`:74-79`);
  both structs are `deny_unknown_fields` (`:69`, `:75`), so a command may
  carry only `argv` and `cwd` in this TOML layer.
- `crates/orchestration/src/execution/test_commands.rs:85-123`:
  `resolve_test_command` parses UTF-8 TOML fail-closed (`:89-92`), requires
  `version == "test-commands.v2"` (`:93-95`), performs an exact
  repository-key lookup with no fallback (`:98-101`), rejects a malformed
  `Entry` shape (`:102-105`), serializes the ordered commands to
  `{"commands":[{"argv":...,"cwd":...},...]}` preserving declaration order
  (`:106-117`), and re-validates those exact bytes through the stage
  runner's strict parser (`:118-121`).

### 1.3 Runner-side strict validation

- `crates/stage-runner/src/adapters.rs:582-634`: `parse_test_commands`
  rejects a non-object document (`:586-588`), any top-level key other than
  `commands` (`:589-596`), a missing/non-array/empty `commands` list
  (`:597-604`), and any per-command key other than `argv`, `cwd`, or
  `clause` (`:611-615`). Clause metadata is all-or-none (`:623-632`).
- `crates/stage-runner/src/adapters.rs:733-770`: `parse_command_entry`
  requires `argv` to be a non-empty array of non-empty strings
  (`:737-754`), `cwd` to be a string (`:755-759`), and
  `safe_relative_cwd(cwd)` to hold — a clean relative path beneath the
  workspace (`:760-765`; predicate at `:547-558`). This accepts the
  product-relative `cwd = "products/video-call-evaluation-v4"` used by the
  v4 entries.

### 1.4 Verification-surface guard

- `crates/stage-runner/src/verify_guards.rs:234-243` classifies
  `config/test-commands.v2.toml` as a verification-surface path (`:235`).
- `crates/stage-runner/src/verify_guards.rs:275-305` fails a patch that
  touches a verification-surface path unless the ticket's
  `Deliverable paths:` block names it (`:286-295`). This ticket's input
  explicitly lists `config/test-commands.v2.toml` as a deliverable path,
  so registration and the accompanying comment correction are in-scope.
- `crates/stage-runner/src/execution.rs:2640-2715` additionally executes
  every newly added registry command inside the live sandbox before verify
  can pass (`CANDIDATE_TEST_COMMANDS_RULE`, `verify_guards.rs:51-54`).

### 1.5 Pre-edit v4 registration and consumer drift

- `config/test-commands.v2.toml:111-125` already carries four
  `products/video-call-evaluation-v4` entries at the pinned base, in order:
  `argv = ["pnpm", "install", "--frozen-lockfile"]` (`:111-113`),
  `argv = ["pnpm", "run", "build"]` (`:115-117`), `argv = ["pnpm", "run",
  "test"]` (`:119-121`), and `argv = ["pnpm", "run", "lint"]` (`:123-125`),
  each with `cwd = "products/video-call-evaluation-v4"`. Install is already
  ordered before build, test, and lint.
- The comment above those entries (`config/test-commands.v2.toml:103-109`)
  says "three product commands", which no longer matches the four tables:
  commit `15fdf70` prepended the install entry after publication `64b0ea5`
  without updating the comment or the exact-list consumer test. This
  ticket corrects both.
- Consumer drift: `crates/orchestration/src/execution/test_commands.rs:262-293`
  pins the shipped registry's resolved command list to exactly 15 commands
  and asserts the exact length at `:294`. Because
  `config/test-commands.v2.toml:111-113` is the 16th command, that test
  fails at the pinned base before any edit:

```text
$ cd crates && cargo test -p orchestration shipped_registry_resolves
running 2 tests
test execution::verification_profiles::tests::shipped_registry_resolves_mambo_to_the_rust_profile ... ok
test execution::test_commands::tests::shipped_registry_resolves_mambo_to_the_ordered_offline_commands ... FAILED
thread 'execution::test_commands::tests::shipped_registry_resolves_mambo_to_the_ordered_offline_commands' panicked at orchestration/src/execution/test_commands.rs:294:9:
assertion `left == right` failed
  left: 16
 right: 15
test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 414 filtered out
```

- The producer of this drift is the ticket-required install registration, so
  the consumer's exact expected array is updated alongside the registration
  (16 entries, install first in the v4 block). This is the same consumer
  update prior registry changes made in `1e51c09` (v3 registration) and
  `9e5df24` (lint-entry withdrawal); the assertion stays an exact equality
  check and is not weakened.

## 2. `.lockedfiles` — live protection status

- `.lockedfiles:1-3` declares that matching paths must never be modified
  without explicit human (T3) approval, enforced as risk tier T3 in
  `docs/policies/risk-tiers.md`.
- `.lockedfiles:5-18` lists the complete protected glob set:
  `contracts/schemas/*` (`:5`), `contracts/tests/*` (`:6`),
  `docs/policies/*` (`:7`), `docs/architecture/adr/*` (`:8`),
  `docs/architecture/reference-architecture.md` (`:9`),
  `docs/critiques/*` (`:10`), `docs/tickets/phase-1/*` (`:11`),
  `.agent/workflows/*` (`:12`), `.github/workflows/*` (`:13`),
  `infra/plane-b/*` (`:14`), `infra/plane-b/sudoers.d/*` (`:15`),
  `.lockedfiles` (`:16`), `.gitignore` (`:17`), and `AGENTS.md` (`:18`).
- Status for this ticket: **no blocker**. None of the created or changed
  paths under `products/video-call-evaluation-v4/**` or
  `config/test-commands.v2.toml` matches any glob at `.lockedfiles:5-18`.
  The root `.gitignore` (`.lockedfiles:17`, locked) is not modified; the
  product carries its own `products/video-call-evaluation-v4/.gitignore`.

## 3. Root pnpm/workspace conventions — live constraints

- The repository has no root `package.json`, `pnpm-workspace.yaml`,
  `pnpm-lock.yaml`, `package-lock.json`, or root `.npmrc`:
  `git ls-files | grep -E '^(package.json|pnpm-workspace\.yaml|pnpm-lock\.yaml|package-lock\.json|\.npmrc)$'`
  prints zero paths, and a root directory listing shows none of those files.
- `CONTRIBUTING.md:47-52`: "Each product is self-contained with its own
  README, setup, and test commands." `CONTRIBUTING.md:65-66` requires a
  product's own test/lint/build commands to be green. A product therefore
  owns its own manifest, lockfile, and scripts rather than relying on a
  root Node workspace.
- `.gitignore:14-15` ignores `node_modules/` at any depth, so installed
  dependencies are never committed. `.gitignore:17` is locked.
- `config/plane-a.toml:121-127` pins the Plane A sandbox toolchain:
  `node = "26.14.0"` (`:123`), `pnpm = "10.34.10"` (`:124`), and
  `playwright = "1.65.2"` (`:125`). `infra/plane-a/Dockerfile.sandbox:251`
  sets `ARG PLAYWRIGHT_VERSION=1.65.2` and `:358` sets
  `ARG PNPM_VERSION=10.34.10`; `:360-364` explains and sets
  `ENV npm_config_store_dir=/tmp/pnpm-store` so installs never mutate the
  worktree outside the product root.
- `config/verification-profiles.v1.toml:18-28` defines the repository
  verification profile as `cargo fmt --check`, `cargo clippy --workspace
  --all-targets -- -D warnings`, and `cargo test --workspace`, all with
  `cwd = "crates"`.
- `crates/stage-runner/src/verify_guards.rs:872-879` (`package_json_toolchain_findings`)
  enforces those pins against a changed `package.json`: a `packageManager`
  naming an unavailable tool or a pnpm version other than the sandbox pin
  fails (`:893-925`), and `playwright` / `@playwright/test` in
  `dependencies` or `devDependencies` must normalize to the sandbox
  `playwright` revision (`:926-949`, `TOOLCHAIN_PIN_RULE` at `:55-58`).
- Consequence: `products/video-call-evaluation-v4/` owns its
  `package.json` (with `packageManager: "pnpm@10.34.10"` at
  `package.json:5` and exact-pinned dependencies at `package.json:17-39`),
  its `pnpm-lock.yaml` (`pnpm-lock.yaml:1` records `lockfileVersion: '9.0'`),
  and its `build`/`test`/`lint` scripts (`package.json:9-16`). Deterministic
  installation is `pnpm --dir products/video-call-evaluation-v4 install
  --frozen-lockfile --ignore-workspace`; the registered command runs
  `pnpm install` with `cwd = "products/video-call-evaluation-v4"`.

## 4. Product-root existence and pre-edit state

- `products/video-call-evaluation-v4/` exists at the pinned base; its
  tracked files were published in `64b0ea5`:
  `.gitignore`, `app/globals.css`, `app/layout.tsx`, `app/page.tsx`,
  `docs/reports/phase0-verified-facts.md`, `eslint.config.mjs`,
  `next.config.mjs`, `package.json`, `playwright.config.ts`,
  `pnpm-lock.yaml`, `postcss.config.mjs`, `tailwind.config.ts`,
  `tests/scaffold.test.tsx`, `tsconfig.json`, `vitest.config.ts`.
- Pre-edit gaps against this ticket's deliverables, all verified by direct
  reads before editing:
  - The ticket requires `next.config.ts`; the tree carries
    `next.config.mjs:1-6`.
  - The ticket requires `tests/scaffold.test.ts`; the tree carries
    `tests/scaffold.test.tsx:1-36`.
  - The ticket requires `docs/reports/preflight-verified-facts.md`; the
    tree carries the stale `docs/reports/phase0-verified-facts.md`, whose
    `:78-83` claims three v4 registry entries (four exist) and whose
    `:156-182` describes reconciliation against an older pinned base.
  - `package.json:23` pins `@playwright/test` at `1.66.1`, and no
    `playwright` package is declared, while `config/plane-a.toml:125` and
    `infra/plane-a/Dockerfile.sandbox:251` pin Playwright `1.65.2` for the
    baked offline browser; `pnpm-lock.yaml:21`, `:548`, `:2042-2047`,
    `:3001-3003`, `:4427-4447`, `:4564-4568` all resolve `1.66.1`.
- Dependency-policy check: `docs/epics/MAMBO-E-03-rehearsal-v4.md:182-184`
  permits runtime/build categories Next.js, React, TypeScript, Tailwind,
  and Vitest with necessary type/build packages, and development categories
  Playwright with its managed browser, deterministic clock/scheduler
  utilities, and a JSON Schema validator. Every declared dependency in
  `products/video-call-evaluation-v4/package.json:17-39` falls inside those
  categories; pinning both `@playwright/test` and `playwright` at `1.65.2`
  stays inside them.

## 5. Blockers

None. The live registry schema accepts additive `{argv, cwd}` command
tables, `.lockedfiles:5-18` does not match any delivered path, and the
absence of a root Node workspace leaves the product free to own its pnpm
lockfile and scripts. The take proceeds to build the scaffold deliverables
and reconcile the two preflight drifts recorded in §1.5 and §4.
