# SALSA-3-31 runtime authorization — pinned Claude Code artifact

**Author:** operator/mario-guerra · **Date:** 2026-12-02 · **Status:**
GRANTED — this is the written operator authorization requested by plan
member SALSA-3-31-T0 (plan digest `sha256:fb59af9e…`, escalation
request `01a237be-777a-7342-a310-4149195f40cf`).

## 1. Approved runtime artifact

- **Release/version:** Claude Code **2.1.331** (stable channel) — one
  exact release; no other version is authorized.
- **Immutable provenance:** per-platform binaries and GPG-signed
  `manifest.json` from
  `https://downloads.claude.ai/claude-code-releases/2.1.331/`
  (build commit `3c6b6136f768e339d752df27c19f2d6b513e2bd6`,
  build date 2026-11-23T17:19:52Z).
- **Digests (SHA-256, from the signed manifest, operator-verified
  2026-12-02 against the downloaded bytes):**
  - `darwin-arm64`:
    `4874591dc39bff1188921b82cbeb8a44e3a33b0f92c888b3d43639b9344101f7`
  - `linux-arm64`:
    `3e5afea76cf6ed53f42076d8b175c4ee3d9ab34cd9b90452da115d21ad0d5d31`
- **Supported platform/architecture for THIS ticket's capture:**
  `darwin-arm64` (operator host). The `linux-arm64` artifact is
  recorded for SALSA-3-32's packaging work and is NOT used by 3-31.
- **Installation provenance:** operator-downloaded and
  checksum-verified at host path
  `~/.salsa-runtimes/claude-code-2.1.331/` (`claude-darwin-arm64`,
  `claude-linux-arm64`, `manifest.json`). Outside the repository; no
  runtime binary may be committed to the repository.

## 2. Permitted headless invocation (exact)

```
claude -p --bare --dangerously-skip-permissions \
  --output-format stream-json --verbose \
  --no-session-persistence --max-turns <N>
```

- cwd set by the spawning process; no `--cwd` flag.
- Configuration exclusively via environment variables:
  `ANTHROPIC_BASE_URL` (capture listener / facade address),
  `ANTHROPIC_AUTH_TOKEN` (bearer credential),
  `ANTHROPIC_CUSTOM_HEADERS` (identity headers).
- Prohibited: unpinned or auto-updated releases; any unspecified local
  binary; production credentials; credentials in argv; credentials in
  any configuration file. Capture uses inert placeholder tokens only.
- If `--bare` is found not to transport `ANTHROPIC_AUTH_TOKEN`, the
  ticket's recorded fallback (non-bare with
  `--setting-sources`/`CLAUDE_CONFIG_DIR` isolation) is authorized,
  with the reason recorded in the discovery report.

## 3. Execution-environment constraint (binding on the plan)

The plane-a stage sandbox mounts the workspace ONLY and its egress
allowlist does not include `downloads.claude.ai` — both by design.
Therefore the pinned runtime **cannot be executed inside stage
containers** under this ticket. Authorized mechanism for 3-31:

- Runtime execution happens **only on the operator host** at the
  recorded path, under the exact invocation above, against a local
  capture listener bound to loopback.
- Builder members design/commit the capture listener tooling and the
  exact capture procedure; the operator executes that procedure
  verbatim and the resulting raw capture fixtures are committed to the
  repository, where read-only members consume them.
- Making the runtime available INSIDE sandboxes (image packaging,
  distribution, adapter, harness selection) is SALSA-3-32's scope
  exclusively and is not authorized here.

## 4. Ownership resolution

- **SALSA-3-31** holds **read-only use** of the pinned artifact for
  local wire capture and opt-in conformance verification only.
- **SALSA-3-32** retains ownership of sandboxing, packaging, runtime
  distribution, stage-runner adapter work, and harness selection. This
  authorization assigns none of that work to 3-31.
- No source-code contract changes are authorized by this decision.

## 5. Acceptance-criteria mapping (member SALSA-3-31-T0)

- Exact release identified: §1 (2.1.331). ✔
- Immutable provenance + digest: §1. ✔
- Platform/architecture: §1 (darwin-arm64 for capture). ✔
- Exact permitted headless invocation: §2. ✔
- 3-31 vs 3-32 ownership resolved: §4. ✔
- Environment-only credential/header configuration: §2. ✔
- No runtime binary committed to the repository: §1/§3. ✔
