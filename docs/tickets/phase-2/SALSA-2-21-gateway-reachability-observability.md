# SALSA-2-21 — Plane-A gateway reachability and agent-lifecycle observability

**Sprint:** 2 (emergent) · **Priority:** P0 · **Effort:** M · **Status:** MERGED (4950a8a; DoD 424/0, live Plane-A probe green)

**Depends on:** SALSA-2-20 (merged). Touches `infra/plane-a/`,
`crates/sandbox`, `crates/stage-runner`, `crates/orchestration`,
`config/plane-a.toml`.

**Spec basis:** E2-20 ruling (operator, T3, 2026-11-25, option (a) plus
observability — see `docs/reports/phase-2/escalations.md`); ADR-0005
port matrix (plane-A stage containers reach the model gateway **via the
egress proxy**); ADR-0007 (observability); SALSA-2-09 egress policy
invariants (default-deny, per-stage render, fail-closed verification);
SALSA-2-10 facade invariants (loopback-only bind, bearer token,
identity headers).

## 1. Why (emergent defect, blocks the Phase-2 exit dogfood)

The resumed SALSA-2-15 dogfood execution (evidence seq 69) escalated at
the code stage: the agent exited 143 after repeated
`ERROR: Reconnecting... waiting for network`. Verified live from inside
the running sandbox, two coupled gaps mean the agent can never reach
the model gateway:

1. **The facade lease advertises its bind address.**
   `FacadeRegistration.base_url` is `http://{local_addr}/v1` where
   `local_addr` is the host-loopback bind. Inside the stage container —
   on an isolated internal Docker network — `127.0.0.1:<port>` is the
   container's own loopback: connection refused.
2. **The egress policy denies the facade's port.** The rendered squid
   policy hardcodes `salsa_safe_ports` = {80, 443} and denies all other
   ports before the destination allow, while the facade binds an
   ephemeral host port. `config/plane-a.toml` already allowlists
   `host.docker.internal` for code/review/fix — the hostname rule
   exists; the port rule and the URL rewrite never did.

Separately, the operator probe surfaced that the execution path is
blind: production wiring discards runner lifecycle events
(`DiscardEvents` in `crates/orchestration/src/execution/wiring.rs`),
drops gateway invocation spans (`NoopSpanSink`), never initializes the
OTLP exporter the planning path already uses
(`Telemetry::init_otlp`, `crates/evidence/src/telemetry.rs`), and
leaves `FacadeEvent`s undrained in the facade's memory buffer. The
ruling requires the entire agent lifecycle to be traceable.

## 2. Verified facts (operator probes, 2026-11-25 — build against these)

- From inside the live sandbox: `curl http://127.0.0.1:<facade-port>`
  → connection refused (expected; wrong address for that namespace).
- The live rendered proxy policy for the failed stage (captured):
  `http_access deny !salsa_safe_ports` precedes
  `http_access allow salsa_allowed_dst`; safe ports are 80 and 443
  only.
- On this host (Docker Desktop, macOS), containers reach host-loopback
  listeners via `host.docker.internal`: the Restate container calls
  `http://host.docker.internal:9081` into a planning-endpoint bound to
  `127.0.0.1:9081` — proven in every live run to date. The egress
  proxy container (dual-homed: internal + egress networks) can
  therefore reach the facade the same way.
- The facade lease is registered **before** sandbox launch
  (`crates/stage-runner/src/execution.rs`: `register` →
  `FacadeRegistered` → `sandbox.launch_until`), so the facade port is
  known at policy-render time. No lifecycle reorder is needed.
- The sandbox crate owns the proxy environment
  (`HTTP_PROXY`/`HTTPS_PROXY`/… are reserved keys), so agent HTTP
  traffic already routes via the proxy; only hostname + port rules and
  the advertised URL are missing.

## 3. Required change

### Part A — gateway reachability (E2-20 option (a))

1. **Config** (`config/plane-a.toml`): a new `[gateway]` section with
   `sandbox_host = "host.docker.internal"` — the hostname at which
   stage containers (via the proxy) reach host-loopback factory
   services on this topology. Parsed and validated by the sandbox
   crate's config loader alongside the existing sections; empty or
   missing value fails closed for stages that hold a facade lease.
2. **Policy template** (`infra/plane-a/squid-policy.conf.tmpl`): one
   new double-brace token (e.g. `{{gateway_access_lines}}`) rendered
   as either (stage holds a facade lease) a tightest-scope allow —
   exactly one destination host (the configured `sandbox_host`) and
   exactly one port (the facade's bound port), plain HTTP only
   (`CONNECT` to that port stays denied), placed **before**
   `http_access deny !salsa_safe_ports` — or (no lease) a comment
   line, leaving the rendered policy semantically identical to
   today's. The template keeps encoding no concrete hostnames, ports,
   or defaults itself.
3. **Render + verification** (`crates/sandbox/src/policy.rs`):
   `render_policy` gains an optional gateway endpoint
   (host + port); `verify_rendered_policy` fails closed when the
   rendered gateway rules disagree with the requested endpoint, when
   they appear although none was requested, or when they are missing
   although one was requested.
4. **Launch API** (`crates/sandbox/src/lifecycle.rs`): launch carries
   the optional gateway endpoint through to policy render. No other
   lifecycle semantics change.
5. **Stage runner** (`crates/stage-runner/src/execution.rs` +
   orchestration wiring): for stages that hold a facade lease, the
   sandbox launch receives the gateway endpoint
   (`sandbox_host`, facade port), and the agent-facing base URL
   becomes `http://{sandbox_host}:{facade_port}/v1`. The facade itself
   keeps refusing non-loopback binds; only the *advertised* URL
   changes, at the runner boundary — never inside `crates/model-gateway`.

### Part B — agent-lifecycle observability

6. **OTLP in the execution path**: the execution wiring initializes
   `Telemetry::init_otlp` under the same `SALSA_OTLP_ENDPOINT`
   environment contract the planning path uses (absent endpoint =
   telemetry off, never a launch failure).
7. **Lifecycle events become spans/events**: replace `DiscardEvents`
   with a sink that records every `ExecutionEvent`
   (workspace/sandbox/facade/workload/export lifecycle) onto an
   execution stage span carrying the existing correlation attributes
   (`factory.request_id`, `factory.stage_id`, `factory.stage_name`
   from `crates/evidence/src/telemetry.rs` — reuse the constants, do
   not restate strings).
8. **Gateway invocation spans**: replace `NoopSpanSink` with a sink
   recording each `InvocationSpan` as a GenAI model-call span using
   the existing telemetry helpers/attributes (provider, model, input/
   output/cached token counts; event for budget stop / transport
   retry). No prompt or response content, ever (telemetry crate rule).
9. **Facade events drained**: at facade revocation the runner drains
   `FacadeHandle` events (`WireProfileSelected`, `TokenizerCounted`,
   `TransportRetry`, …) and records them onto the stage span, plus the
   revocation report (`requests_served`, budget stop) as span
   attributes/events.

## 4. Acceptance criteria

1. **Live Plane-A conformance (the defect class this ticket exists
   for):** the pinned sandbox image's agent, launched through the real
   sandbox lifecycle (internal network + rendered proxy policy), with
   the facade bound on host loopback and a stub upstream, completes at
   least one full request/response turn through the proxy and exits
   without a network error. An `#[ignore]`d live test mirroring
   `crates/model-gateway/tests/live_codex_conformance.rs` but through
   the sandbox crate's launch path; exact invocation and output pasted
   in the exit note.
2. **Policy render:** unit tests prove (i) with a gateway endpoint the
   rendered policy allows plain HTTP to exactly that host:port and
   still denies CONNECT to it, other ports, and non-allowlisted hosts;
   (ii) without one the render is byte-identical to today's for the
   same inputs; (iii) verification fails closed on
   mismatch/unexpected/missing gateway rules; (iv) `squid -k parse`
   accepts a rendered sample (existing live-test pattern).
3. **Lease URL:** a unit test proves the agent-facing base URL uses the
   configured `sandbox_host` and the facade's bound port for leased
   stages, and that the facade still refuses non-loopback binds.
4. **Observability:** tests prove the execution event sink records
   every `ExecutionEvent` variant with the correlation attributes, and
   the gateway span sink records an `InvocationSpan` with the GenAI
   usage attributes. A live dogfood run after merge must show the
   stage's spans in the collector (verified by the operator at exit —
   not an automated AC).
5. **No security regressions:** deterministic (test-stage) sandboxes
   render without any gateway rule; the facade bind stays
   loopback-only; `HTTP_PROXY` environment stays crate-owned.
6. DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`.

## 5. Out of scope

Re-pinning or rebuilding the sandbox image; TLS on the facade (tracked
ADR-0005 gap, unchanged); squid-log shipping to OTLP (logs stay on the
stage-scoped disk); changing budget policy or facade gate semantics;
any `contracts/*` or evidence-envelope change; Plane-B.

## 6. Permitted new dependencies

None. `opentelemetry`/`tracing` already ship via `crates/evidence`;
wiring may add intra-workspace dependency edges only (call out in the
exit note).
