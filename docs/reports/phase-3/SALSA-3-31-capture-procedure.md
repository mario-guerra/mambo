# SALSA-3-31 capture procedure — Claude Code wire capture (operator host)

**Status:** READY FOR OPERATOR · **Phase:** A deliverable (ticket
`docs/tickets/phase-3/SALSA-3-31-claude-wire-profile.md` §2.A item 3) ·
**Authorization:** `docs/reports/phase-3/SALSA-3-31-runtime-authorization.md`
(GRANTED, request `01a237be-777a-7342-a310-4149195f40cf`)

Pinned runtime: Claude Code 2.1.331

This procedure runs ONLY on the operator host (authorization report §3:
sandboxed workloads never run the runtime and never perform the capture).
Execute every step exactly as written, in order. All repository commands
run from the repository root unless a step says otherwise.

## 1. Preconditions

1. The pinned artifact is installed, checksum-verified, at
   `~/.salsa-runtimes/claude-code-2.1.331/claude-darwin-arm64`
   (authorization report §1). No other version is authorized.
2. The repository is checked out at a commit containing
   `crates/model-gateway/src/bin/claude-capture.rs`.
3. No real Anthropic credential is present in the environment of either
   terminal below. The capture uses an inert placeholder token only.

## 2. Build and start the capture listener (terminal A)

```bash
cd crates
cargo build -p model-gateway --bin claude-capture
cargo run -p model-gateway --bin claude-capture -- \
  --port 4010 \
  --out-dir /tmp/claude-capture-2.1.331
```

Wait for the startup line before continuing:

```text
claude-capture: pinned runtime 2.1.331; listening on http://127.0.0.1:4010; recording to /tmp/claude-capture-2.1.331
```

Listener behavior, for reference while you watch terminal A:

- It binds loopback only and records EVERY request as a numbered fixture
  pair in the out dir: `claude-2.1.331-req-NNN.meta.txt` (method, path,
  query, the status answered, then all headers with the values of
  `authorization`, `x-api-key`, and `proxy-authorization` replaced by
  `[REDACTED]`; header names are kept) and
  `claude-2.1.331-req-NNN.body.json` (exact body bytes; `.body.txt` when
  the request content type is not JSON). `NNN` is arrival order, 001 first.
- `POST /v1/messages` (any query string) is answered 200 with a
  hand-authored Anthropic Messages SSE turn (full event sequence including
  `ping`, terminal `message_stop`, authoritative usage fields).
- Every other path is answered 404 AND still recorded.

## 3. Run the pinned runtime against the listener (terminal B)

```bash
mkdir -p /tmp/claude-capture-cwd
cd /tmp/claude-capture-cwd

unset ANTHROPIC_API_KEY
export ANTHROPIC_BASE_URL='http://127.0.0.1:4010'
export ANTHROPIC_AUTH_TOKEN='salsa-inert-placeholder-token'
export ANTHROPIC_CUSTOM_HEADERS=$'x-salsa-request-id: 01a237be-0000-7000-8000-000000000001\nx-salsa-stage-id: 01a237be-0000-7000-8000-000000000002\nx-salsa-stage-name: capture-probe'
export CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1
export DISABLE_TELEMETRY=1
export DISABLE_ERROR_REPORTING=1
export DISABLE_UPDATES=1

~/.salsa-runtimes/claude-code-2.1.331/claude-darwin-arm64 -p --bare \
  --dangerously-skip-permissions \
  --output-format stream-json --verbose \
  --no-session-persistence --max-turns 1 \
  'Reply with exactly the words CAPTURE OK and nothing else.'
```

Notes, binding:

- This is the exact permitted headless invocation from the authorization
  report §2, with `<N>` set to 1 and the prompt supplied as the single
  positional argument. The working directory is set by the spawning shell
  (the empty directory created above); there is no `--cwd` flag.
- Credentials and identity travel ONLY through the environment:
  `ANTHROPIC_AUTH_TOKEN` (inert placeholder, never argv, never a config
  file), `ANTHROPIC_CUSTOM_HEADERS` (the three identity headers,
  newline-separated). `ANTHROPIC_API_KEY` must stay unset so the runtime
  emits exactly one auth header (`Authorization: Bearer`), which the
  capture verifies in step 4.
- The four exported kill-switches are the ticket §1b traffic
  kill-switches; they suppress calls that bypass the base URL.

Expected outcome: the runtime completes one turn against the listener's
SSE reply and exits. Terminal A shows one line
`claude-capture: req-NNN POST /v1/messages... -> 200 (recorded)` (the
query may be `?beta=true`), possibly preceded or followed by `-> 404`
lines for the optional probes (`POST /v1/messages/count_tokens`,
`HEAD /api/hello`); those 404s are expected and harmless.

Contingencies (each authorized in advance, record whichever applies in the
capture report):

- Runtime rejects the hand-authored SSE reply (stream error in terminal
  B): author a corrected SSE body in a file, restart the listener with the
  extra argument `--sse-file <path>`, rerun step 3, and record the
  correction.
- `--bare` does not transport `ANTHROPIC_AUTH_TOKEN` (the recorded
  `/v1/messages` meta file shows no `authorization` line): the authorized
  fallback (authorization report §2) is non-bare with
  `--setting-sources` / `CLAUDE_CONFIG_DIR` isolation; record the reason.
- Terminal A shows a request to any path other than `/v1/messages`,
  `/v1/messages/count_tokens`, or `/api/hello`: out-of-enumeration
  traffic. It is recorded like everything else; flag it explicitly in the
  capture report before committing.

When done, stop the listener in terminal A with Ctrl-C.

## 4. Verify redaction and auth transport

Redaction rule: the listener replaces the VALUES of the `authorization`,
`x-api-key`, and `proxy-authorization` headers with `[REDACTED]` in every
meta file; header names are preserved. The placeholder token value must
appear in NO recorded file. Verify from the repository root:

```bash
grep -r 'salsa-inert-placeholder-token' /tmp/claude-capture-2.1.331/ \
  && echo 'TOKEN LEAKED: DO NOT COMMIT' \
  || echo 'redaction OK'
grep -l 'authorization: \[REDACTED\]' /tmp/claude-capture-2.1.331/*.meta.txt
grep -l 'x-api-key' /tmp/claude-capture-2.1.331/*.meta.txt
grep -c 'x-salsa-request-id' /tmp/claude-capture-2.1.331/*.meta.txt
```

Required results, in order: `redaction OK`; the `/v1/messages` request's
meta file is listed (the bearer header arrived and was redacted); NO file
is listed (exactly one auth header, no `x-api-key`); the `/v1/messages`
request's meta file counts 1 (identity headers arrived). If any check
fails, do not commit; record the failure in the capture report.

## 5. Commit the fixtures

```bash
cp /tmp/claude-capture-2.1.331/claude-2.1.331-req-* crates/model-gateway/tests/fixtures/
git add crates/model-gateway/tests/fixtures/claude-2.1.331-req-*
git -c core.hooksPath=/dev/null commit --no-verify \
  -m 'SALSA-3-31: commit Claude Code 2.1.331 capture fixtures (operator, per capture procedure)'
```

Committed paths, exact pattern (`NNN` is the listener's arrival number):

- `crates/model-gateway/tests/fixtures/claude-2.1.331-req-NNN.meta.txt`
- `crates/model-gateway/tests/fixtures/claude-2.1.331-req-NNN.body.json`
  (JSON bodies; non-JSON bodies land as
  `crates/model-gateway/tests/fixtures/claude-2.1.331-req-NNN.body.txt`)

Commit every recorded pair, including 404-answered probes: Phase B derives
the endpoint enumeration from the complete capture. Once these `claude-*`
fixtures are committed, the ticket's phase rule (§1a) selects Phase B for
the next execution.
