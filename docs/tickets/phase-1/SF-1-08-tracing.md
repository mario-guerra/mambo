# SF-1-08: OTel tracing spine + span-id conformance  ⛔ gates P1 exit (span tests)

**Sprint:** 2 · **Priority:** P0 · **Effort:** M · **Status:** DEFERRED UNTIL SF-1-04, SF-1-05

## 1. Overview

One trace per request: spans for workflow run, stage, agent subprocess, and
model call, correlated to evidence by ids — with the conformance test
asserting every evidence stage record has a matching span id. Spans carry
references, never payloads.

## 2. Technical

Spec: ADR-0007 Consequences (one span per workflow run / stage / agent
subprocess / GitHub mutation / model call; GenAI semantic conventions for
model-call spans; payload rule: references — artifact ids, content hashes —
never prompt/response bodies); ref-arch §9.

- `crates/` shared tracing setup (small `telemetry` module in an existing
  crate — do not create a new crate): `tracing` + OTel OTLP exporter to
  the SF-1-04 collector; propagate `request_id` and `stage_id` as span
  attributes with documented, stable attribute names (constants exported
  for every crate to reuse — single definition).
- Model-call spans (emitted by the gateway, SF-1-10/11, which consume
  this module): GenAI semconv attribute names for provider/model/token
  counts; this ticket defines the helpers, the gateway tickets call them.
- **Payload rule enforced mechanically:** the span-emission helpers accept
  typed reference structs (ids + hashes) only — no `&str` body parameters
  to misuse.
- **Span-id conformance test** (named in ADR-0007, gates P1 exit): the
  stage runner (SF-1-14) writes evidence stage records, spans, and
  attribution rows from the same code path; this ticket lands the test
  harness that, given a completed request, joins evidence stage records ↔
  exported spans (via an in-memory/OTLP-file exporter in tests) and
  asserts every stage record has a span with matching `stage_id` and the
  span's `request_id` matches the envelope. The full three-way
  evidence↔span↔attribution test completes in SF-1-18 once attribution
  rows exist end-to-end.

## 3. Validation

- Unit: helper emits spans with the documented attribute names (snapshot
  test on exported span data). Integration: a fake two-stage run produces
  one workflow span + two stage spans visible in the test exporter, all
  carrying `request_id`.

## 4. Acceptance criteria

- [ ] Attribute names defined once, exported as constants, documented.
- [ ] Payload rule: helper API cannot carry prompt/response bodies.
- [ ] Span-id test harness runs against a synthetic request fixture.
- [ ] Traces visible in the SF-1-04 UI for the smoke run.

## 5. Dependencies

- Blocked by: SF-1-04, SF-1-05. Blocks: SF-1-18, SF-1-19. Concurrent
  with: SF-1-10 (gateway adopts the helpers as it lands).

## 6. Cross-boundary impact

Every service crate adopts this module; attribute-name changes after
adoption touch all of them — names are frozen at this ticket's merge.

## 7. Permitted new dependencies

`tracing`, `tracing-subscriber`, `tracing-opentelemetry`, `opentelemetry`,
`opentelemetry-otlp`, `opentelemetry_sdk`.

## 8. Out of scope

Dashboards; metrics/alerting pipelines (cache-hit-rate metric arrives with
the gateway tickets as a span/log attribute, not a metrics stack); log
shipping; sampling policies (100% at n=1).
