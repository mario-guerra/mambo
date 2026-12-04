# SALSA-3-43 exit note — user-boundary acceptance gate

**Ticket:** SALSA-3-43 — User-boundary acceptance gate: test-command
registry v2 (ordered multi-command) + browser smoke-test harness in the
sandbox image. Completed on branch `work/salsa-3-43`. Surfaces touched:
`config/` (v1 registry deleted, v2 shipped), `crates/stage-runner/**`,
`crates/orchestration/**`, fixture migrations in `crates/salsa-cli`,
`crates/consistency`, `contracts/stages/test.v0.json` (artifact refs —
not a locked path), `infra/plane-a/Dockerfile.sandbox`, this report.

## What landed

- **Registry v2 (Part A).** `config/test-commands.v1.toml` is deleted
  and replaced by `config/test-commands.v2.toml`
  (`version = "test-commands.v2"`): per-repository **ordered lists** of
  commands, each an argv vector plus a workspace-relative cwd. The
  shipped salsa entry carries exactly the five offline commands from
  ticket §2.4, in order: `cargo test --workspace` (crates), then
  `npm ci` / `npm test` / `npm run lint` / `npm run build` in
  `products/video-call-evaluation`. **No `test:e2e` line** — gated per
  §4 on MAMBO-10-05; the operator adds it with that merge.
- **Loader (AC1).** `orchestration::execution::test_commands` parses v2
  only; a v1 file refuses with `UnsupportedVersion("test-commands.v1")`
  — no fallback, no reinterpretation. Fail-closed on malformed TOML,
  duplicate keys, empty command lists, empty/invalid argv, unknown
  fields, and unsafe cwd. The resolved artifact serializes as
  `{"commands":[{"argv":[...],"cwd":"..."},...]}` and is re-validated
  through the runner's own parser before persistence.
- **Runner (AC2).** `stage_runner::adapters::parse_test_commands`
  strictly validates the v2 artifact (exactly `commands`, non-empty,
  each element exactly `argv`+`cwd`). The test stage executes commands
  **in order**; the first non-zero exit stops the sequence, and the
  `test-report.v2` artifact records the failing command's identity
  (index, argv, cwd, exit code) plus bounded stdout/stderr tails per
  command. Pass requires every command to succeed. Integration tests
  cover a three-command fixture failing at the second command (third
  never starts) and an all-pass fixture.
- **Evidence (AC3).** Dispatch CAS-persists the resolved artifact under
  the `test-command.v2` name; the stage report artifact is
  `test-report.v2` (bumped alongside, same versioning discipline). All
  existing single-command evidence fixtures migrated to the v2 shapes
  without weakening any assertion.
- **Browser harness (Part B / AC5).** `infra/plane-a/Dockerfile.sandbox`
  installs Playwright 1.65.2 pinned by exact version and SHA-256 of
  both npm tarballs (playwright + playwright-core), installs headless
  Chromium at fixed `PLAYWRIGHT_BROWSERS_PATH=/usr/local/playwright-browsers`
  (image-level ENV, world-readable for the non-root stage user), and
  runs an in-image **offline launch probe** (same idiom as the Claude
  runtime probe): launch headless Chromium with the harness-contract
  fake-media flags, open a page, `goto about:blank`, evaluate script,
  close. A broken browser install fails the image build, not every
  runtime e2e stage. `playwright install-deps chromium` is an apt
  concession recorded to the same standard as the PostgreSQL block.
  Image build/pinning is the operator step (`infra/plane-a/build.sh` +
  `config/plane-a.toml`), after merge.

## Operator follow-ups

1. Rebuild and pin the sandbox image (build.sh → plane-a.toml digest).
2. With the MAMBO-10-05 merge: append the `npm run test:e2e` entry to
   the salsa list in `config/test-commands.v2.toml` and keep the
   product's `playwright` devDependency pinned to **1.65.2** (the image
   installs only that browser revision; a skew fails closed offline).
