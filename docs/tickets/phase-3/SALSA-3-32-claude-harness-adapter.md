# SALSA-3-32 — Second harness: Claude Code adapter, image pin, per-stage selection

**Sprint:** 3 · **Priority:** P1 · **Effort:** L · **Status:** MERGED (`cea9fb9`) — **LAUNCH-BLOCKING** (operator ruling 2026-12-02: the factory does not
ship publicly without two consumed harnesses; this ticket carries the
dogfood proof). Dispatch immediately after SALSA-3-31 is MERGED; it
precedes all non-blocking backlog (SALSA-3-29, SALSA-3-30).

**Depends on:** SALSA-3-31 (frozen Claude wire profile).

**Spec basis:** ADR-0003 (headless CLI agents "selected per stage by
the model-routing policy"; stage adapters wrap every invocation);
ADR-0005 (isolated execution plane; the container is the sandbox);
ADR-0006 (model-routing policy); SALSA-2-09 (sandbox image pin
precedent) and SALSA-2-10 (adapter precedent); operator ruling
2026-12-02 (two consumed harnesses required before launch).

## 1. Why — prove the seam ADR-0003 promised

The stage runner can launch exactly one agent runtime: `codex exec`,
via `codex_exec_argv` in `crates/stage-runner/src/adapters.rs`, against
the Codex binary baked into the Plane A sandbox image. ADR-0003's
design — deterministic stage adapters around swappable headless
agents — is proven only when a second, differently-shaped harness runs
under the same governance envelope with zero changes to budgets,
evidence, verdict parsing, or publish guards. Claude Code is that
proof. SALSA-3-31 teaches the facade its wire shape; this ticket makes
the execution plane able to launch it and the routing policy able to
choose it per stage.

## 2. Required change

1. **Image pin.** Extend `infra/plane-a/Dockerfile.sandbox` with a
   checksum-pinned Claude Code release (version + per-arch SHA-256 as
   build args, download verified with `sha256sum -c`, non-root
   executable install — exactly the discipline the Codex pin uses).
   The pinned version MUST match SALSA-3-31's `CLAUDE_RUNTIME_PIN`.
   The Codex install is untouched; both runtimes coexist in one image.
2. **Adapter.** Add `claude_exec_argv` beside `codex_exec_argv`:
   shell-free `docker exec` argv invoking the pinned runtime headless
   (non-interactive print mode) with working directory
   `/workspace`, permission prompts bypassed (the stage container IS
   the sandbox, per the existing Codex rationale), base URL pointed at
   the facade, and the instructions as a single argv element behind an
   end-of-options separator. Credentials and identity travel ONLY
   through the explicit container environment, under the variable
   names frozen by SALSA-3-31; extend `facade_environment` (or add a
   harness-keyed variant) accordingly. The token never appears in
   argv, configuration, logs, or events.
3. **Per-stage harness selection.** Introduce an explicit harness
   field in the stage-routing configuration (ADR-0006 policy surface;
   follow the existing configuration precedent, e.g. the
   `config/test-commands.v1.toml` pattern of versioned declarative
   config): each probabilistic stage declares `harness = "codex" |
   "claude"`, defaulting to `codex` so every existing run is
   bit-compatible. The stage runner selects the adapter from this
   field; an unknown harness value is refused at config load, fail
   closed. The selected harness id is recorded in the stage's evidence
   record.
4. **Instruction and output-protocol parity.** `build_instructions`
   and the review output protocol (`review.md` +
   `review-findings.json`) are harness-independent and must be reused
   verbatim — the adapter changes how the agent is launched, never
   what it is asked or how verdicts are parsed.
5. **Dogfood proof.** After merge, a real ticket executes with at
   least its code stage routed to the Claude harness, producing a
   normal evidence chain (stage records carrying the Claude harness
   id and gateway-attributed spend). The exit report cites the run id.

## 3. Acceptance criteria

1. [ ] Sandbox image builds with both runtimes checksum-pinned;
   `claude --version` (or equivalent) proof in the image build, as the
   Codex pin does.
2. [ ] `claude_exec_argv` unit tests mirror the Codex ones: argv is
   shell-free, never carries the token, carries the end-of-options
   separator, and points at the facade base URL.
3. [ ] Harness selection: config declaring `harness = "claude"` for a
   stage routes that stage's launch through `claude_exec_argv`;
   omitted field defaults to `codex`; unknown value is refused at load
   with a named error. Covered by unit tests.
4. [ ] The stage evidence record carries the harness id for every
   probabilistic stage.
5. [ ] A full stage round-trip against the facade succeeds with the
   Claude harness in the live (opt-in) test tier; hermetic
   `cargo test --workspace` requires no network and no installed
   harness binaries.
6. [ ] Existing Codex-routed behavior is unchanged: all existing
   stage-runner and orchestration tests pass unmodified.
7. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
   warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Removing or altering the Codex runtime, profile, or adapter.
- Mixed-harness retry strategies (a stage retries on the harness it
  declared; cross-harness failover is a later policy decision).
- Planning-plane harness changes (plan/critique stages keep their
  current runtime).
- Website or documentation copy changes.
- A third harness.

## 5. Permitted new dependencies

None in Rust code. The checksum-pinned Claude Code binary in the
sandbox image is the only new runtime artifact.
