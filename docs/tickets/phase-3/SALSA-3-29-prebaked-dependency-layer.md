# SALSA-3-29 — Pre-baked dependency layer in the sandbox image

**Sprint:** 3 (backlog) · **Priority:** P1 · **Effort:** S · **Status:** MERGED (`7c0b595`)
— do not dispatch before SALSA-3-27 and SALSA-3-28 are MERGED.

**Depends on:** SALSA-2-09 (sandbox image), SALSA-3-24 (closure of the
current dogfood cycle).

**Spec basis:** gap ledger row #45; operator ruling 2026-12-01 ("no need
to rebuild the infrastructure layer for each ticket, that is
inefficient"); ADR-0003/ADR-0005 (pinned sandbox inputs); gaps #40/#41
(the disk-exhaustion and toolchain-skew incidents this layer must not
reintroduce).

## 1. Why — every execution rebuilds the world

Each execution starts from an empty build directory. The stage agent
compiles all third-party dependencies from source before compiling the
one changed crate — up to three times (`cargo fmt --check` is free, but
`cargo clippy --workspace --all-targets` and `cargo test --workspace`
each pay the full graph) — and the deterministic test stage pays it
again. Observed live: 10–15 min of each 20–40 min execution is
dependency compilation, at 12–18 GB of transient host disk per stage
(the ammunition of both 2026-12-01 Docker crashes, gap #40).

Dependencies are fixed by `crates/Cargo.lock`. They change orders of
magnitude less often than tickets ship. Recompiling them per execution
buys no hermeticity: the correct unit of freshness is the lockfile
revision, not the execution.

## 2. Required change

Extend `infra/plane-a/Dockerfile.sandbox` (and its build driver
`infra/plane-a/build.sh`) so the image carries a pre-compiled,
immutable dependency layer:

- `build.sh` stages `crates/Cargo.lock` and the workspace manifest
  skeleton (root `crates/Cargo.toml` plus each member's `Cargo.toml`
  with stub `lib.rs`/`main.rs` sources) into the build context, exactly
  as it already stages `crates/rust-toolchain.toml`.
- A Dockerfile stage compiles the dependency graph against that
  skeleton (dev profile, honoring the image's existing
  `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0`,
  `CARGO_BUILD_JOBS=4`) into a fixed in-image target directory, and the
  image sets `CARGO_TARGET_DIR` to it for every exec path — login-shell
  AND shell-free `docker exec` (the gap #41 lesson: image-level `ENV`,
  not profile.d).
- Workspace-member stub artifacts are removed from the baked target dir
  after the dep build (standard cargo-chef hygiene), so candidate
  crates always compile fresh.
- Runtime containers write builds into their copy-on-write view of that
  layer. Nothing mutable is shared between runs: the shared object is
  an immutable image layer, per-container writes die with the
  container.
- Lockfile skew degrades gracefully, never silently poisons: if the
  repo's `Cargo.lock` no longer matches the baked layer, cargo
  recompiles the changed dependencies into the COW layer (slow run,
  correct verdict). `build.sh` prints the staged lockfile's SHA-256 at
  build time so the operator can audit which revision an image digest
  carries.

## 3. Acceptance criteria

1. [ ] `infra/plane-a/build.sh` produces an image in which a fresh
   container running `cargo test --workspace` against a clean checkout
   of current `main` performs **zero third-party dependency
   compilations** (verify via `cargo build --timings` or by observing
   only workspace-member compilation units in the build log).
2. [ ] End-to-end `cargo test --workspace` wall time in a fresh container
   drops from the current 10–15 min cold build to ≤ 5 min on the same
   hardware; record before/after figures in the exit note.
3. [ ] Per-stage transient host-disk footprint drops correspondingly;
   record the measured delta.
4. [ ] The existing pinning discipline is intact: the image is still
   pulled back by manifest digest, `config/plane-a.toml` is updated
   through the existing flow, no floating tags, no unpinned fetches.
5. [ ] The gap #41 build-time probe still passes (shell-free exec path
   sees the pinned toolchain AND the baked `CARGO_TARGET_DIR`).
6. [ ] A stale-lockfile container (baked layer one revision behind the
   checkout) still produces a correct `cargo test --workspace` run.

## 4. Out of scope

- Any **mutable** shared cache: bind-mounted `target/` directories,
  long-lived sccache volumes or services, cross-run cache writes of
  any kind. Rejected in gap #45 as a contamination channel into
  evidence-chained verdicts.
- Changes to the DoD commands, stage contracts, or stage-runner code.
- CI (GitHub Actions) build caching — separate concern, separate
  ticket if ever needed.

## 5. Permitted new dependencies

- `cargo-chef`, **build-time only inside the image build**, pinned by
  exact version and checksum like every other image input — and only
  if the manual skeleton approach in §2 proves more fragile. No
  runtime or workspace dependency additions.

## 6. Done means

`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
warnings`, `cargo test --workspace` green from `crates/` (unchanged by
this ticket); `infra/plane-a/smoke.sh` passes against the new image;
acceptance criteria 1–6 evidenced in the exit note.
