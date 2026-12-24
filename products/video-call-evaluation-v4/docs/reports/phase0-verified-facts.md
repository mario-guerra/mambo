# Phase 0 verified facts — MAMBO-4752-01-SCAFFOLD

Access date: 2026-12-24. All line citations are to the repository tree this
ticket is committed against (pinned base `08e1a64`), read directly before
editing. Beyond the product root and the single permitted registry file,
only two exact-list test expectations were extended to match the public
surfaces this ticket changes or that were already stale at the pinned base;
§6 records both and why repository checks require them.

## 1. `config/test-commands.v2.toml` — live schema and reader behavior

### 1.1 On-disk registry convention

- `config/test-commands.v2.toml:1-18` states the contract: the file is the
  sole source for the execution test stage; the exact-match key is the
  target repository; each value is an ORDERED list of `{argv, cwd}`
  commands; lookup has no fallbacks or convention probing; malformed,
  absent, or duplicate entries fail closed before dispatch; commands are
  direct argv vectors (never shell strings); `cwd` is workspace-relative.
- `config/test-commands.v2.toml:25` declares `version = "test-commands.v2"`.
- Existing product commands are declared as repeated
  `[[repositories."mario-guerra/mambo".commands]]` tables (for example
  `config/test-commands.v2.toml:87-101` for
  `products/video-call-evaluation-v3`), with `argv` and workspace-relative
  `cwd`. Additive registration must follow that exact table shape rather
  than writing a shell string or a nested array.

### 1.2 Reader schema (orchestration)

- `crates/orchestration/src/execution/test_commands.rs:60-66`: `Registry`
  deserializes exactly `version: String` and `repositories:
  toml::value::Table`, with `#[serde(deny_unknown_fields)]`
  (`:61`); unknown top-level fields are rejected.
- `crates/orchestration/src/execution/test_commands.rs:68-79`: each
  repository entry is `Entry { commands: Vec<Command> }` and each command
  is `Command { argv: Vec<String>, cwd: String }`; both structs are
  `deny_unknown_fields` (`:69`, `:75`), so a command may carry only `argv`
  and `cwd` in this TOML layer.
- `crates/orchestration/src/execution/test_commands.rs:85-123`:
  `resolve_test_command` (a) parses UTF-8 TOML fail-closed (`:89-92`),
  (b) requires `version == "test-commands.v2"` or returns
  `UnsupportedVersion` (`:93-95`), (c) performs an exact repository-key
  lookup and returns `MissingRepository` with no fallback (`:98-101`),
  (d) rejects a malformed `Entry` shape (`:102-105`), (e) serializes the
  ordered commands to `{"commands":[{"argv":...,"cwd":...},...]}` (which
  preserves declaration order) (`:106-117`), and (f) re-validates those
  exact bytes through the stage runner's strict parser (`:118-121`).

### 1.3 Runner-side strict validation

- `crates/stage-runner/src/adapters.rs:582-634`: `parse_test_commands`
  rejects a non-object document (`:586-588`), any top-level key other than
  `commands` (`:589-596`), a missing/non-array/empty `commands` list
  (`:597-604`), and any per-command key other than `argv`, `cwd`, or
  `clause` (`:611-615`). Clause metadata is all-or-none (`:623-632`).
- `crates/stage-runner/src/adapters.rs:731-770`: `parse_command_entry`
  requires `argv` to be a non-empty array of non-empty strings
  (`:737-754`), `cwd` to be a string (`:755-759`), and
  `safe_relative_cwd(cwd)` to hold, i.e. a clean relative path beneath
  the workspace (`:760-765`). This matches the product-relative
  `cwd = "products/video-call-evaluation-v4"` used by the three new
  entries.

### 1.4 Verification-surface guard

- `crates/stage-runner/src/verify_guards.rs:221-235` classifies
  `config/test-commands.v2.toml` as a verification-surface path
  (`:227-229`).
- `crates/stage-runner/src/verify_guards.rs:260-288` fails the patch when
  a verification-surface path is touched without being declared in the
  ticket's `Deliverable paths:` block (`:274-287`). This ticket's input
  explicitly lists `config/test-commands.v2.toml` as a deliverable path,
  so registration is in-scope and allowed; no bypass was attempted or
  needed.

### 1.5 This ticket's additive registration (no blockers)

- `config/test-commands.v2.toml:103-121` now appends exactly three
  `products/video-call-evaluation-v4` command entries in order:
  `argv = ["pnpm", "run", "build"]` (`:111-113`),
  `argv = ["pnpm", "run", "test"]` (`:115-117`), and
  `argv = ["pnpm", "run", "lint"]` (`:119-121`), each with
  `cwd = "products/video-call-evaluation-v4"`.
- All existing registry content (`:1-101`) is preserved byte-for-byte; the
  append only adds the new comment block and three command tables.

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
- Status for this ticket: **no blocker**. None of the created/changed
  paths (`products/video-call-evaluation-v4/**` and
  `config/test-commands.v2.toml`) matches any glob at `.lockedfiles:5-18`.
  The root `.gitignore` (`:17`, locked) was not modified; the product has
  its own `products/video-call-evaluation-v4/.gitignore`.

## 3. Root pnpm/workspace conventions — live constraints

- The repository has no root `package.json`, `pnpm-workspace.yaml`,
  `pnpm-lock.yaml`, `package-lock.json`, or root `.npmrc`; verified with
  `git ls-files` (zero matching tracked paths) and a root directory
  listing. The only Node workspace manifest in the repository layout is
  the Rust workspace under `crates/` (`README.md:264`).
- `CONTRIBUTING.md:47-52` states: "Each product is self-contained with
  its own README, setup, and test commands." `CONTRIBUTING.md:65-66`
  requires a product's own test/lint/build commands to be green. A
  product therefore owns its own manifest, lockfile, and scripts rather
  than relying on a root workspace.
- `.gitignore:14-15` ignores `node_modules/` at any depth, so the
  product's installed dependencies are never committed.
- `docs/architecture/adr/ADR-0013-verification-profiles.md:86` pins the
  TypeScript/Node reproducibility requirement to a pinned runtime plus
  `pnpm-lock.yaml`/`package-lock.json`, with `eslint --max-warnings 0`,
  `tsc --noEmit`, and `vitest run` as the lint/test shape.
- Consequence for this ticket: `products/video-call-evaluation-v4/`
  contains its own `package.json` with `packageManager: "pnpm@10.34.10"`
  (`package.json:5`) and exact-pinned dependency versions
  (`package.json:17-39`), its own `pnpm-lock.yaml`
  (`pnpm-lock.yaml:1` records `lockfileVersion: '9.0'`), and its own
  `build`/`test`/`lint` scripts (`package.json:9-16`). Deterministic
  installation is `pnpm --dir products/video-call-evaluation-v4 install
  --frozen-lockfile`; `test` is `vitest run` and never invokes Playwright
  or downloads a browser.

## 4. Dependency-policy check

- `docs/epics/MAMBO-E-03-rehearsal-v4.md:182-184` permits runtime/build
  categories Next.js, React, TypeScript, Tailwind, and Vitest with
  necessary type/build packages, and development categories Playwright
  with its managed browser, deterministic clock/scheduler utilities, and
  a JSON Schema validator; no other dependency may be added without
  escalation.
- Every dependency in `products/video-call-evaluation-v4/package.json`
  falls inside those categories (Next.js/React runtime; TypeScript,
  Tailwind + PostCSS/Autoprefixer, ESLint with the Next config, Vitest +
  Vite/React plugin, jsdom, Testing Library and type packages; Playwright
  as a dev dependency). No credential, provider transport, or
  protocol-specific package was added.

## 5. Blockers

None. The live registry schema accepts additive `{argv, cwd}` command
tables, `.lockedfiles` does not match any delivered path, and the absence
of a root Node workspace leaves the product free to own its pnpm lockfile
and scripts.

## 6. Repository-check reconciliation (fix pass)

The repository's verify profile runs `cargo fmt --check`,
`cargo clippy --workspace --all-targets -- -D warnings`, and
`cargo test --workspace` from `crates/`
(`config/verification-profiles.v1.toml:18-28`). Two exact-list test
expectations in the workspace had to move with the surfaces this ticket
changes; neither check was weakened or removed.

- **Registry consumer (caused by this ticket's registration).**
  `crates/orchestration/src/execution/test_commands.rs:246-305` pins the
  exact ordered command list the shipped `config/test-commands.v2.toml`
  resolves to for `mario-guerra/mambo`. Adding the three v4 entries grew
  that list from 12 to 15 commands, so the test's expected array
  (`:262-293`) gained the three v4 entries in declaration order
  (`pnpm run build`, `pnpm run test`, `pnpm run lint` under
  `products/video-call-evaluation-v4`). This is the same consumer update
  prior registry changes made in `1e51c09` (v3 registration) and
  `9e5df24` (lint-entry withdrawal).
- **CLI command inventory (pre-existing at the pinned base).**
  `crates/mambo-cli/src/lib.rs:6042-6073` asserts the exact public root
  command list. At pinned base `08e1a64` it already failed: `07a09ec`
  added the `Watch` subcommand (`crates/mambo-cli/src/lib.rs:435`) without
  adding `"watch"` to the expected array. The expected list now ends with
  `"watch"` (`:6071`) in clap declaration order. The assertion remains an
  exact-equality inventory check, so any future added or removed verb
  still fails it.
