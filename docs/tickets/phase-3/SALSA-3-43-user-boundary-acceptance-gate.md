# SALSA-3-43 — User-boundary acceptance gate: multi-command test registry and browser smoke harness

**Sprint:** 3 / W3 · **Priority:** P0 · **Effort:** M · **Status:** PLANNED

**Depends on:** SALSA-2-11 (test-command registry), SALSA-3-32
(dual-runtime sandbox image pipeline). Touches
`crates/orchestration/src/execution/test_commands.rs`,
`crates/stage-runner/**`, `config/test-commands.v1.toml` (replaced by
v2), `infra/plane-a/Dockerfile.sandbox`, plus `docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md` (deterministic test stage); defect escape
2026-12-04: the accepted, published MAMBO-10-02 tree (publication
d319d597, merge `fbe67b7`) shipped with a non-functional landing screen
(consent checkbox cannot be checked, Start Session can never enable;
root cause: a `useSyncExternalStore` snapshot covering only
`controller.phase`). See gap #84.

## 1. Why

Two gate failures let a frozen UI ship from an accepted run:

1. **The deterministic test gate never ran the product's tests.** The
   registry maps one command per repository; for `mario-guerra/salsa`
   that is `cargo test --workspace` in `crates/`. The product's
   `npm test` / `npm run lint` / `npm run build` were executed only by
   the builder inside the code stage and self-reported — the
   deterministic gate validated the factory workspace, not the product
   the ticket changed.
2. **No gate exercises the software the way a user does.** The
   product's 114 offline tests all pass while the UI is frozen,
   because nothing renders the page in a browser and clicks it. The
   established remedy (Continuous Delivery's acceptance stage) is a
   user-boundary smoke gate: boot the built artifact, drive a real
   headless browser through the happy path.

## 2. Required change

### Part A — test-commands registry v2: ordered multi-command

1. `config/test-commands.v2.toml`: per repository key, an ordered LIST
   of `{argv, cwd}` commands replacing the single entry. Same
   fail-closed posture: exact-key lookup, no fallbacks, malformed or
   absent entries refuse before dispatch; argv vectors only, never
   shell strings; no model ever selects or edits a command.
2. Loader (`test_commands.rs`) parses v2 only (v1 files refuse with a
   version error); the resolved set serializes as `test-command.v2`
   (`{"commands":[{"argv":[...],"cwd":"..."},...]}`), is validated by
   the runner's strict parser, and is CAS-persisted at dispatch,
   preserving the existing evidence posture.
3. Stage runner executes the commands strictly in order inside the
   sandbox; the first non-zero exit fails the stage with that
   command's identity and output in the failure detail; all commands
   must pass for a `pass` verdict. Per-command stdout/stderr tails are
   captured in the stage report artifact.
4. Shipped registry for `mario-guerra/salsa` becomes, in order:
   - `cargo test --workspace` in `crates`
   - `npm ci` in `products/video-call-evaluation`
   - `npm test` in `products/video-call-evaluation`
   - `npm run lint` in `products/video-call-evaluation`
   - `npm run build` in `products/video-call-evaluation`
   - `npm run test:e2e` in `products/video-call-evaluation` (Part B;
     include only once the product declares the script — see
     sequencing note in §4). Note: the product E2E ticket is now
     MAMBO-10-05 (MAMBO-10-04 was taken by the realtime mint defect).

### Part B — browser smoke harness in the sandbox image

5. `Dockerfile.sandbox` additionally installs Playwright with its
   pinned headless Chromium (exact versions pinned in the Dockerfile;
   browsers preinstalled at a fixed `PLAYWRIGHT_BROWSERS_PATH` so the
   gate runs with NO network access). Image remains built and pinned
   exclusively through `infra/plane-a/build.sh` + `config/plane-a.toml`
   (operator step, as in SALSA-3-32).
6. The harness contract for products: a product exposes
   `npm run test:e2e` which starts its own built server, drives
   headless Chromium with fake media
   (`--use-fake-device-for-media-stream`,
   `--use-fake-ui-for-media-stream`), runs its user-boundary specs
   offline (provider endpoints faked at the network edge inside the
   product's test config), and exits non-zero on any failure. The
   factory knows nothing product-specific: it just runs the registry
   commands.
7. Ticket-template guidance: product tickets MUST enumerate the
   user-boundary happy path as E2E acceptance criteria (the
   MAMBO-10-02 T-matrix style, but at the browser boundary).

## 3. Acceptance criteria

- [ ] AC1: v2 registry loader — ordered multi-command parse, v1
  refusal, fail-closed malformed/absent/duplicate cases, strict
  runner-side validation; unit tests for each refusal class.
- [ ] AC2: runner executes commands in order, stops at first failure,
  reports the failing command's identity and output; pass requires all;
  integration test with a two-command fixture (second fails) and a
  all-pass fixture.
- [ ] AC3: dispatch CAS-persists `test-command.v2` and the evidence
  chain carries it; existing single-command evidence fixtures migrate
  or are regenerated without weakening any assertion.
- [ ] AC4: shipped `config/test-commands.v2.toml` carries the ordered
  salsa list above (with the `test:e2e` entry gated per §4), and the
  live registry resolution test proves it parses and validates.
- [ ] AC5: Dockerfile.sandbox installs pinned Playwright + Chromium at
  a fixed browsers path; an in-image probe (same idiom as the Claude
  runtime probe) proves the browser launches headless offline.
- [ ] AC6: Full DoD green from `crates/`: `cargo fmt --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`.

## 4. Sequencing note

The `npm run test:e2e` registry entry lands only after a product ticket
(MAMBO-10-05) ships the product's E2E suite; shipping the entry first
would fail every run closed on a missing script. This ticket delivers
the machinery and the five offline entries; the operator adds the
`test:e2e` line with the MAMBO-10-05 merge.

## 5. Out of scope

- The product's own E2E specs (MAMBO-10-05, product work).
- The MAMBO-10-03 render-binding defect fix (separate product ticket).
- Any change to review/fix stages, routing, budgets, or policies.
- Parallel command execution, per-command timeouts beyond the existing
  stage timeout, or conditional/skippable commands.

## 6. Permitted new dependencies

In the sandbox image only: `playwright` (pinned) and its Chromium
payload. No new Rust crate dependencies.

## 7. Validation

From `crates/`: the full DoD plus the gated suites. Operator rebuilds
and re-pins the sandbox image via `infra/plane-a/build.sh`, then the
next pipeline run's test stage demonstrates multi-command execution in
production evidence.
