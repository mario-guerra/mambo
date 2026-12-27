import { describe, expect, expectTypeOf, it, vi } from "vitest";

import {
  LIMIT_STATES,
  LOG_OUTCOMES,
  METRIC_NAMES,
  PHASES,
  READINESS_REASONS,
  RESERVATION_STATES,
  SETTLEMENT_STATES,
  SOURCE_STATES,
} from "../contracts";
import type {
  AllowedLogEvent,
  Clock,
  Logger,
  Metrics,
} from "../contracts";
import {
  AUDIO_RELAY_ENVELOPE_FIXTURE,
  COMPLETED_REPORT_FIXTURE,
  READINESS_BLOCKED_FIXTURE,
  READINESS_SUPPORTED_FIXTURE,
  RELAY_ENVELOPE_FIXTURES,
  SESSION_COMMAND_RESPONSE_FIXTURE,
  SESSION_CREATION_RESPONSE_FIXTURE,
  SNAPSHOT_RESPONSE_FIXTURE,
  STATEMENT_SUMMARY_EVIDENCE_FIXTURE,
  VISUAL_OBSERVATION_EVIDENCE_FIXTURE,
  VISUAL_RELAY_ENVELOPE_FIXTURE,
} from "../contracts/fixtures";
import {
  ALLOWLISTED_LOG_FIELDS,
  AllowlistLogger,
  InMemoryLogSink,
  InMemoryMetrics,
  ObservabilityError,
  REDACTED_EVENT_NAME,
  REDACTED_FAILURE_CLASS,
  REDACTED_SESSION_CORRELATION_ID,
  createAllowlistLogger,
  createInMemoryMetrics,
  isObservabilityError,
} from "./index";
import type { AllowedLogField, MetricSample, LogSink } from "./index";

const FIXED_SERVER_NOW = "2026-01-01T00:00:00.000Z";
const FIXED_CLOCK: Clock = { nowServer: () => new Date(FIXED_SERVER_NOW) };
const SESSION_CORRELATION_ID = SESSION_CREATION_RESPONSE_FIXTURE.sessionId;

const BASE_EVENT: AllowedLogEvent = {
  event: "lifecycle.session_created",
  sessionCorrelationId: SESSION_CORRELATION_ID,
  serverTimestamp: FIXED_SERVER_NOW,
};

const FULL_EVENT: AllowedLogEvent = {
  event: "lifecycle.session_created",
  sessionCorrelationId: SESSION_CORRELATION_ID,
  serverTimestamp: FIXED_SERVER_NOW,
  phase: "active",
  readinessReason: "supported",
  sourceState: "active",
  limitState: "warning",
  reservationState: "reserved",
  settlementState: "not_started",
  outcome: "success",
  tariffId: "tariff-fixture-1",
  latencyBucket: "lt_5s",
  retryCount: 1,
  failureClass: "none",
};

function createHarness(clock: Clock = FIXED_CLOCK) {
  const sink = new InMemoryLogSink();
  const metrics = createInMemoryMetrics();
  const logger = createAllowlistLogger({ sink, metrics, clock });
  return { sink, metrics, logger, clock };
}

/**
 * One deterministic emission from each prohibited payload class named by the
 * ticket. Each sentinel is a distinct low-entropy string so a test can prove
 * the value never reaches the sink.
 */
const PROHIBITED_FIELDS: readonly (readonly [string, string])[] = [
  ["rawMedia", "sentinel-raw-media"],
  ["frameBytes", "sentinel-frame-bytes"],
  ["unredactedTranscript", "sentinel-unredacted-transcript"],
  ["topic", "sentinel-participant-topic"],
  ["reportText", "sentinel-report-text"],
  ["evidenceSummary", "sentinel-evidence-summary"],
  ["providerCredentials", "sentinel-provider-credentials"],
  ["signingMaterial", "sentinel-signing-material"],
  ["sessionSecret", "sentinel-session-secret"],
  ["capability", "sentinel-capability-value"],
  ["capabilityHash", "sentinel-capability-hash"],
  ["recoveryValue", "sentinel-recovery-value"],
  ["cookie", "sentinel-cookie"],
  ["attestationBody", "sentinel-attestation-body"],
  ["attestationSignature", "sentinel-attestation-signature"],
  [
    "directParticipantIdentifier",
    "participant-sentinel@example.test",
  ],
];

const INVALID_FIELD_CASES: readonly (readonly [string, unknown])[] = [
  ["event", ""],
  ["event", "   "],
  ["event", { text: "sentinel-nested-event" }],
  ["sessionCorrelationId", ""],
  ["sessionCorrelationId", 42],
  ["serverTimestamp", "not-a-timestamp"],
  ["serverTimestamp", "2026-02-30T00:00:00.000Z"],
  ["serverTimestamp", "2026-01-01T00:00:00+00:00"],
  ["phase", "admitted"],
  ["phase", null],
  ["phase", ["active"]],
  ["readinessReason", "blocked"],
  ["sourceState", "ok"],
  ["limitState", "exceeded"],
  ["reservationState", "unknown"],
  ["settlementState", "none"],
  ["outcome", "ok"],
  ["outcome", { kind: "success" }],
  ["tariffId", ""],
  ["tariffId", 7],
  ["latencyBucket", "   "],
  ["retryCount", 3],
  ["retryCount", -1],
  ["retryCount", 1.5],
  ["retryCount", "1"],
  ["failureClass", ""],
];

describe("allowlist logger compile-time contract", () => {
  it("exposes the exact contract Logger seam and closed key types", () => {
    expectTypeOf<Logger["log"]>()
      .parameter(0)
      .toEqualTypeOf<AllowedLogEvent>();
    expectTypeOf<InstanceType<typeof AllowlistLogger>>().toExtend<Logger>();
    expectTypeOf<AllowedLogField>().toEqualTypeOf<keyof AllowedLogEvent>();
    expectTypeOf(createAllowlistLogger).returns.toExtend<Logger>();
  });

  it("rejects unlisted log-event keys through TypeScript excess-property checks", () => {
    const { logger, sink, metrics } = createHarness();

    // @ts-expect-error -- raw media is prohibited
    logger.log({ ...BASE_EVENT, rawMedia: "sentinel-raw-media" });
    // @ts-expect-error -- frame bytes are prohibited
    logger.log({ ...BASE_EVENT, frameBytes: "sentinel-frame-bytes" });
    logger.log({
      ...BASE_EVENT,
      // @ts-expect-error -- unredacted transcript is prohibited
      unredactedTranscript: "sentinel-unredacted-transcript",
    });
    // @ts-expect-error -- participant topic text is prohibited
    logger.log({ ...BASE_EVENT, topic: "sentinel-participant-topic" });
    // @ts-expect-error -- report text is prohibited
    logger.log({ ...BASE_EVENT, reportText: "sentinel-report-text" });
    logger.log({
      ...BASE_EVENT,
      // @ts-expect-error -- evidence summary text is prohibited
      evidenceSummary: "sentinel-evidence-summary",
    });
    logger.log({
      ...BASE_EVENT,
      // @ts-expect-error -- provider credentials are prohibited
      providerCredentials: "sentinel-provider-credentials",
    });
    logger.log({
      ...BASE_EVENT,
      // @ts-expect-error -- signing material is prohibited
      signingMaterial: "sentinel-signing-material",
    });
    // @ts-expect-error -- session secrets are prohibited
    logger.log({ ...BASE_EVENT, sessionSecret: "sentinel-session-secret" });
    // @ts-expect-error -- capability values are prohibited
    logger.log({ ...BASE_EVENT, capability: "sentinel-capability-value" });
    logger.log({
      ...BASE_EVENT,
      // @ts-expect-error -- capability hashes are prohibited
      capabilityHash: "sentinel-capability-hash",
    });
    // @ts-expect-error -- recovery values are prohibited
    logger.log({ ...BASE_EVENT, recoveryValue: "sentinel-recovery-value" });
    // @ts-expect-error -- cookies are prohibited
    logger.log({ ...BASE_EVENT, cookie: "sentinel-cookie" });
    logger.log({
      ...BASE_EVENT,
      // @ts-expect-error -- attestation bodies are prohibited
      attestationBody: "sentinel-attestation-body",
    });
    logger.log({
      ...BASE_EVENT,
      // @ts-expect-error -- attestation signatures are prohibited
      attestationSignature: "sentinel-attestation-signature",
    });
    logger.log({
      ...BASE_EVENT,
      // @ts-expect-error -- direct participant identifiers are prohibited
      directParticipantIdentifier: "participant-sentinel@example.test",
    });

    expect(sink.size).toBe(PROHIBITED_FIELDS.length);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(
      PROHIBITED_FIELDS.length,
    );
  });
});

describe("allowlist logger runtime acceptance", () => {
  it("emits a complete allowlisted event unchanged and does not increment rejections", () => {
    const { logger, sink, metrics } = createHarness();
    const frozen = Object.freeze({ ...FULL_EVENT });
    const expected = { ...FULL_EVENT };

    logger.log(frozen);

    expect(sink.size).toBe(1);
    expect(sink.snapshot()).toEqual([expected]);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(0);
    expect(metrics.snapshot().samples).toEqual([]);
    expect(Object.keys(sink.snapshot()[0]!)).toEqual(
      ALLOWLISTED_LOG_FIELDS.filter((field) =>
        Object.prototype.hasOwnProperty.call(expected, field),
      ),
    );
  });

  it("accepts a minimal event and omits explicitly undefined optional fields", () => {
    const { logger, sink, metrics } = createHarness();

    logger.log(BASE_EVENT);
    logger.log({ ...BASE_EVENT, phase: undefined });

    const records = sink.snapshot();
    expect(records).toHaveLength(2);
    expect(records[0]).toEqual(BASE_EVENT);
    expect(records[1]).toEqual(BASE_EVENT);
    expect(Object.prototype.hasOwnProperty.call(records[1]!, "phase")).toBe(
      false,
    );
    expect(metrics.snapshot().totals.redaction_rejections).toBe(0);
  });

  it("accepts every value of each contract enum and every retry count", () => {
    const cases: readonly AllowedLogEvent[] = [
      ...PHASES.map((phase) => ({ ...BASE_EVENT, phase })),
      ...READINESS_REASONS.map((readinessReason) => ({
        ...BASE_EVENT,
        readinessReason,
      })),
      ...SOURCE_STATES.map((sourceState) => ({ ...BASE_EVENT, sourceState })),
      ...LIMIT_STATES.map((limitState) => ({ ...BASE_EVENT, limitState })),
      ...RESERVATION_STATES.map((reservationState) => ({
        ...BASE_EVENT,
        reservationState,
      })),
      ...SETTLEMENT_STATES.map((settlementState) => ({
        ...BASE_EVENT,
        settlementState,
      })),
      ...LOG_OUTCOMES.map((outcome) => ({ ...BASE_EVENT, outcome })),
      { ...BASE_EVENT, retryCount: 0 },
      { ...BASE_EVENT, retryCount: 1 },
      { ...BASE_EVENT, retryCount: 2 },
      { ...BASE_EVENT, serverTimestamp: "2026-01-01T00:00:00Z" },
    ];
    const { logger, sink, metrics } = createHarness();

    for (const event of cases) {
      logger.log(event);
    }

    expect(sink.snapshot()).toEqual(cases);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(0);
  });

  it("accepts a null-prototype event object with only allowlisted fields", () => {
    const { logger, sink, metrics } = createHarness();
    const event = Object.assign(Object.create(null), BASE_EVENT) as unknown as AllowedLogEvent;

    logger.log(event);

    expect(sink.snapshot()).toEqual([BASE_EVENT]);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(0);
  });

  it("does not mutate its input event", () => {
    const { logger } = createHarness();
    const event = { ...FULL_EVENT };
    const before = JSON.stringify(event);

    logger.log(event);

    expect(JSON.stringify(event)).toBe(before);
  });
});

describe("allowlist logger runtime prohibition", () => {
  it.each(PROHIBITED_FIELDS)(
    "drops prohibited %s without echoing its value",
    (field, sentinel) => {
      const { logger, sink, metrics } = createHarness();
      const event = {
        ...BASE_EVENT,
        [field]: sentinel,
      } as unknown as AllowedLogEvent;

      logger.log(event);

      const records = sink.snapshot();
      expect(records).toHaveLength(1);
      expect(records[0]).toEqual({
        event: REDACTED_EVENT_NAME,
        sessionCorrelationId: REDACTED_SESSION_CORRELATION_ID,
        serverTimestamp: FIXED_SERVER_NOW,
        failureClass: REDACTED_FAILURE_CLASS,
      });
      expect(JSON.stringify(records)).not.toContain(sentinel);
      expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
    },
  );

  it("drops a nested payload without echoing any nested value", () => {
    const { logger, sink, metrics } = createHarness();
    const sentinel = "sentinel-nested-payload-value";
    const event = {
      ...BASE_EVENT,
      payload: { data: sentinel, nested: { deep: sentinel } },
    } as unknown as AllowedLogEvent;

    logger.log(event);

    expect(JSON.stringify(sink.snapshot())).not.toContain(sentinel);
    expect(sink.snapshot()).toHaveLength(1);
    expect(sink.snapshot()[0]?.failureClass).toBe(REDACTED_FAILURE_CLASS);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
  });

  it.each(RELAY_ENVELOPE_FIXTURES)(
    "drops a relay envelope fixture without echoing its media bytes",
    (envelope) => {
      const { logger, sink, metrics } = createHarness();

      logger.log(envelope as unknown as AllowedLogEvent);

      expect(JSON.stringify(sink.snapshot())).not.toContain(
        envelope.payload.data,
      );
      expect(sink.snapshot()).toHaveLength(1);
      expect(sink.snapshot()[0]?.failureClass).toBe(REDACTED_FAILURE_CLASS);
      expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
    },
  );

  it.each(INVALID_FIELD_CASES)(
    "drops an event with invalid %s value and increments redaction_rejections",
    (field, value) => {
      const { logger, sink, metrics } = createHarness();
      const event = {
        ...BASE_EVENT,
        [field]: value,
      } as unknown as AllowedLogEvent;

      logger.log(event);

      expect(sink.snapshot()).toHaveLength(1);
      expect(sink.snapshot()[0]?.failureClass).toBe(REDACTED_FAILURE_CLASS);
      expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
      const serialized = JSON.stringify(sink.snapshot());
      if (typeof value === "string" && value.includes("sentinel")) {
        expect(serialized).not.toContain(value);
      }
    },
  );

  it("drops an event missing a required field", () => {
    const { logger, sink, metrics } = createHarness();
    const missingTimestamp = {
      event: BASE_EVENT.event,
      sessionCorrelationId: BASE_EVENT.sessionCorrelationId,
    } as unknown as AllowedLogEvent;

    logger.log(missingTimestamp);

    expect(sink.snapshot()).toHaveLength(1);
    expect(sink.snapshot()[0]?.failureClass).toBe(REDACTED_FAILURE_CLASS);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
  });

  it.each([null, undefined, "event", 42, ["event"]])(
    "drops a non-object payload (%s) without throwing",
    (payload) => {
      const { logger, sink, metrics } = createHarness();

      logger.log(payload as unknown as AllowedLogEvent);

      expect(sink.snapshot()).toHaveLength(1);
      expect(sink.snapshot()[0]?.failureClass).toBe(REDACTED_FAILURE_CLASS);
      expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
    },
  );

  it("drops a symbol-keyed event without echoing its value", () => {
    const { logger, sink, metrics } = createHarness();
    const sentinel = "sentinel-symbol-value";
    const event = {
      ...BASE_EVENT,
      [Symbol("rawMedia")]: sentinel,
    } as unknown as AllowedLogEvent;

    logger.log(event);

    expect(JSON.stringify(sink.snapshot())).not.toContain(sentinel);
    expect(sink.snapshot()).toHaveLength(1);
    expect(sink.snapshot()[0]?.failureClass).toBe(REDACTED_FAILURE_CLASS);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
  });

  it("rejects an accessor property without invoking its getter", () => {
    const { logger, sink, metrics } = createHarness();
    let getterCalls = 0;
    const event: Record<string, unknown> = { ...BASE_EVENT };
    Object.defineProperty(event, "phase", {
      enumerable: true,
      get() {
        getterCalls += 1;
        return "sentinel-getter-value";
      },
    });

    logger.log(event as unknown as AllowedLogEvent);

    expect(getterCalls).toBe(0);
    expect(JSON.stringify(sink.snapshot())).not.toContain(
      "sentinel-getter-value",
    );
    expect(sink.snapshot()).toHaveLength(1);
    expect(sink.snapshot()[0]?.failureClass).toBe(REDACTED_FAILURE_CLASS);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
  });

  it("treats a throwing proxy like any other rejected event", () => {
    const { logger, sink, metrics } = createHarness();
    const proxy = new Proxy(BASE_EVENT, {
      ownKeys() {
        throw new Error("hostile proxy");
      },
    });

    expect(() => logger.log(proxy)).not.toThrow();
    expect(sink.snapshot()).toHaveLength(1);
    expect(sink.snapshot()[0]?.failureClass).toBe(REDACTED_FAILURE_CLASS);
    expect(metrics.snapshot().totals.redaction_rejections).toBe(1);
  });

  it("increments redaction_rejections once for each dropped event", () => {
    const { logger, metrics } = createHarness();

    logger.log({ ...BASE_EVENT, topic: "sentinel-one" } as unknown as AllowedLogEvent);
    logger.log(BASE_EVENT);
    logger.log({ ...BASE_EVENT, cookie: "sentinel-two" } as unknown as AllowedLogEvent);
    logger.log({ ...BASE_EVENT, reportText: "sentinel-three" } as unknown as AllowedLogEvent);

    expect(metrics.snapshot().totals.redaction_rejections).toBe(3);
  });
});

describe("allowlist logger construction", () => {
  it("implements the contract Logger seam with the injected clock", () => {
    const clock: Clock = {
      nowServer: () => new Date("2026-01-01T00:00:42.000Z"),
    };
    const { logger, sink } = createHarness(clock);

    expectTypeOf(logger).toExtend<Logger>();
    logger.log({ ...BASE_EVENT, topic: "sentinel" } as unknown as AllowedLogEvent);

    expect(sink.snapshot()[0]?.serverTimestamp).toBe(
      "2026-01-01T00:00:42.000Z",
    );
  });

  it("rejects options missing a sink, metrics, or clock dependency", () => {
    const sink = new InMemoryLogSink();
    const metrics = createInMemoryMetrics();

    expect(
      () =>
        new AllowlistLogger({
          sink: {} as LogSink,
          metrics,
          clock: FIXED_CLOCK,
        }),
    ).toThrow(TypeError);
    expect(
      () =>
        new AllowlistLogger({
          sink,
          metrics: {} as Metrics,
          clock: FIXED_CLOCK,
        }),
    ).toThrow(TypeError);
    expect(
      () =>
        new AllowlistLogger({
          sink,
          metrics,
          clock: {} as Clock,
        }),
    ).toThrow(TypeError);
    expect(
      () => new AllowlistLogger(null as unknown as ConstructorParameters<typeof AllowlistLogger>[0]),
    ).toThrow(TypeError);
  });

  it("throws when the injected clock returns an invalid Date for a rejection", () => {
    const { logger } = createHarness({
      nowServer: () => new Date("not-a-date"),
    });

    expect(() =>
      logger.log({ ...BASE_EVENT, topic: "sentinel" } as unknown as AllowedLogEvent),
    ).toThrow(TypeError);
  });
});

describe("in-memory log sink", () => {
  it("returns isolated copies in emission order", () => {
    const sink = new InMemoryLogSink();
    sink.write(BASE_EVENT);
    sink.write({ ...BASE_EVENT, event: "lifecycle.session_ended" });

    const first = sink.snapshot();
    expect(first).toHaveLength(2);
    expect(first.map((record) => record.event)).toEqual([
      "lifecycle.session_created",
      "lifecycle.session_ended",
    ]);

    const mutable = first as AllowedLogEvent[];
    mutable[0]!.event = "mutated";
    mutable.push({ ...BASE_EVENT, event: "injected" });

    expect(sink.snapshot()[0]?.event).toBe("lifecycle.session_created");
    expect(sink.snapshot()).toHaveLength(2);

    sink.clear();
    expect(sink.size).toBe(0);
    expect(sink.snapshot()).toEqual([]);
  });
});

describe("closed metric set", () => {
  it("records every epic-listed metric name into the deterministic sink", () => {
    const metrics = new InMemoryMetrics();
    expectTypeOf(metrics).toExtend<Metrics>();
    expectTypeOf(createInMemoryMetrics()).toExtend<Metrics>();

    for (const name of METRIC_NAMES) {
      metrics.record(name, 1);
    }

    const snapshot = metrics.snapshot();
    expect(metrics.size).toBe(METRIC_NAMES.length);
    expect(Object.keys(snapshot.totals)).toEqual([...METRIC_NAMES]);
    for (const name of METRIC_NAMES) {
      expect(snapshot.totals[name]).toBe(1);
    }
    expect(snapshot.samples).toEqual(
      METRIC_NAMES.map((name) => ({ name, value: 1 })),
    );
  });

  it("accumulates repeated recordings in emission order and keeps zero defaults", () => {
    const metrics = createInMemoryMetrics();

    metrics.record("settlement_latency", 1);
    metrics.record("cutoffs", 2);
    metrics.record("settlement_latency", 1.5);

    const snapshot = metrics.snapshot();
    expect(snapshot.totals.settlement_latency).toBe(2.5);
    expect(snapshot.totals.cutoffs).toBe(2);
    expect(snapshot.totals.readiness_blocks).toBe(0);
    expect(snapshot.samples).toEqual([
      { name: "settlement_latency", value: 1 },
      { name: "cutoffs", value: 2 },
      { name: "settlement_latency", value: 1.5 },
    ]);
    expect(Object.keys(snapshot.totals)).toHaveLength(METRIC_NAMES.length);
  });

  it("returns deep copies that cannot mutate sink state", () => {
    const metrics = createInMemoryMetrics();
    metrics.record("cutoffs", 1);

    const snapshot = metrics.snapshot();
    (snapshot.totals as Record<string, number>).cutoffs = 99;
    (snapshot.samples as MetricSample[]).push({ name: "cutoffs", value: 5 });

    const fresh = metrics.snapshot();
    expect(fresh.totals.cutoffs).toBe(1);
    expect(fresh.samples).toEqual([{ name: "cutoffs", value: 1 }]);

    metrics.clear();
    expect(metrics.size).toBe(0);
    expect(metrics.snapshot().totals.cutoffs).toBe(0);
  });

  it.each(["not_a_metric", "", "readiness_blocks_total", 7, null, undefined])(
    "fails closed for unknown metric name %s without mutating state",
    (name) => {
      const metrics = createInMemoryMetrics();

      let caught: unknown;
      try {
        metrics.record(name as never, 1);
      } catch (error) {
        caught = error;
      }

      expect(caught).toBeInstanceOf(ObservabilityError);
      expect(isObservabilityError(caught)).toBe(true);
      if (isObservabilityError(caught)) {
        expect(caught.reason).toBe("unknown_metric");
      }
      expect(metrics.size).toBe(0);
      expect(metrics.snapshot().samples).toEqual([]);
      expect(metrics.snapshot().totals).toEqual(
        Object.fromEntries(METRIC_NAMES.map((metric) => [metric, 0])),
      );
    },
  );

  it.each([NaN, Infinity, -Infinity, -1, "1", null, undefined])(
    "fails closed for invalid metric value %s without mutating state",
    (value) => {
      const metrics = createInMemoryMetrics();

      let caught: unknown;
      try {
        metrics.record("cutoffs", value as never);
      } catch (error) {
        caught = error;
      }

      expect(caught).toBeInstanceOf(ObservabilityError);
      expect(isObservabilityError(caught)).toBe(true);
      if (isObservabilityError(caught)) {
        expect(caught.reason).toBe("invalid_metric_value");
      }
      expect(metrics.size).toBe(0);
      expect(metrics.snapshot().totals.cutoffs).toBe(0);
    },
  );
});

function emitFixtureScenario(harness: ReturnType<typeof createHarness>): void {
  const { logger, metrics } = harness;

  // Readiness and capture-before-readiness lifecycle events.
  logger.log({
    event: "readiness.checked",
    sessionCorrelationId: SESSION_CORRELATION_ID,
    serverTimestamp: READINESS_SUPPORTED_FIXTURE.checkedAtServer,
    readinessReason: READINESS_SUPPORTED_FIXTURE.reason,
    outcome: "success",
  });
  logger.log({
    event: "readiness.checked",
    sessionCorrelationId: SESSION_CORRELATION_ID,
    serverTimestamp: READINESS_BLOCKED_FIXTURE.checkedAtServer,
    readinessReason: READINESS_BLOCKED_FIXTURE.reason,
    outcome: "blocked",
  });
  metrics.record("readiness_blocks", 1);
  logger.log({
    event: "capture.rejected_before_readiness",
    sessionCorrelationId: SESSION_CORRELATION_ID,
    serverTimestamp: FIXED_SERVER_NOW,
    outcome: "rejected",
    failureClass: "capture_before_readiness",
  });
  metrics.record("capture_before_readiness_rejections", 1);

  // Session lifecycle events from the canonical session fixtures.
  logger.log({
    event: "lifecycle.session_created",
    sessionCorrelationId: SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
    serverTimestamp: FIXED_SERVER_NOW,
    phase: SESSION_COMMAND_RESPONSE_FIXTURE.phase,
    reservationState: SESSION_COMMAND_RESPONSE_FIXTURE.state.reservationState,
    settlementState: SNAPSHOT_RESPONSE_FIXTURE.settlementState,
    limitState: SNAPSHOT_RESPONSE_FIXTURE.limitState,
    outcome: "success",
  });
  metrics.record("active_sessions", 1);
  logger.log({
    event: "lifecycle.cutoff",
    sessionCorrelationId: SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
    serverTimestamp: FIXED_SERVER_NOW,
    phase: "ending",
    limitState: "cutoff",
    outcome: "failure",
    failureClass: "cutoff",
  });
  metrics.record("cutoffs", 1);
  logger.log({
    event: "capture.stale_acquisition_disposed",
    sessionCorrelationId: SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
    serverTimestamp: FIXED_SERVER_NOW,
    sourceState: "ended",
    outcome: "rejected",
    failureClass: "stale_acquisition",
  });
  metrics.record("stale_acquisition_disposals", 1);
  metrics.record("stuck_reservations", 1);

  // Settlement latency buckets and recovery outcomes.
  for (const latencyBucket of ["lt_1s", "lt_5s", "gte_5s"]) {
    logger.log({
      event: "settlement.settled",
      sessionCorrelationId: SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
      serverTimestamp: FIXED_SERVER_NOW,
      settlementState: "settled",
      tariffId: "tariff-fixture-1",
      latencyBucket,
      outcome: "success",
    });
    metrics.record("settlement_latency", 1);
  }
  logger.log({
    event: "recovery.completed",
    sessionCorrelationId: SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
    serverTimestamp: FIXED_SERVER_NOW,
    phase: "active",
    outcome: "success",
  });
  metrics.record("recovery_outcomes", 1);

  // Relay events derived from the canonical relay fixtures; the raw relay
  // envelope itself must never be accepted as a log event.
  logger.log({
    event: "relay.terminated",
    sessionCorrelationId: SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
    serverTimestamp: FIXED_SERVER_NOW,
    sourceState: "ended",
    outcome: "failure",
    failureClass: "terminal_connection_loss",
  });
  metrics.record("relay_terminations", 1);
  logger.log({
    event: `relay.accepted.${AUDIO_RELAY_ENVELOPE_FIXTURE.sourceKind}`,
    sessionCorrelationId: SESSION_CREATION_RESPONSE_FIXTURE.sessionId,
    serverTimestamp: FIXED_SERVER_NOW,
    sourceState: "active",
    outcome: "success",
  });
  logger.log(VISUAL_RELAY_ENVELOPE_FIXTURE as unknown as AllowedLogEvent);

  // Evaluation and evidence events from the canonical evaluation fixtures.
  logger.log({
    event: "evidence.recorded",
    sessionCorrelationId: STATEMENT_SUMMARY_EVIDENCE_FIXTURE.sessionId,
    serverTimestamp: STATEMENT_SUMMARY_EVIDENCE_FIXTURE.recordedAtServer,
    sourceState: VISUAL_OBSERVATION_EVIDENCE_FIXTURE.sourceState,
    outcome: "success",
  });
  logger.log({
    event: "evaluation.retry_requested",
    sessionCorrelationId: COMPLETED_REPORT_FIXTURE.sessionId,
    serverTimestamp: COMPLETED_REPORT_FIXTURE.createdAtServer,
    phase: "evaluating",
    retryCount: 1,
    outcome: "failure",
    failureClass: "evaluation_unavailable",
  });
  metrics.record("evaluation_retries", 1);
  logger.log({
    event: "evidence.rejected",
    sessionCorrelationId: COMPLETED_REPORT_FIXTURE.sessionId,
    serverTimestamp: COMPLETED_REPORT_FIXTURE.createdAtServer,
    outcome: "rejected",
    failureClass: "malformed_evidence",
  });
  metrics.record("invalid_evidence", 1);
  logger.log({
    event: "evaluation.completed",
    sessionCorrelationId: COMPLETED_REPORT_FIXTURE.sessionId,
    serverTimestamp: COMPLETED_REPORT_FIXTURE.createdAtServer,
    phase: "report_ready",
    outcome: "success",
  });
  logger.log({
    event: "retention.swept",
    sessionCorrelationId: COMPLETED_REPORT_FIXTURE.sessionId,
    serverTimestamp: COMPLETED_REPORT_FIXTURE.expiresAtServer,
    outcome: "success",
  });
  metrics.record("retention_expiries", 1);

  // A prohibited event increments redaction_rejections through the logger.
  logger.log({
    ...BASE_EVENT,
    topic: "sentinel-fixture-topic",
  } as unknown as AllowedLogEvent);
}

describe("deterministic observability sink across fixed fixtures", () => {
  it("records all thirteen epic metrics across lifecycle, relay, and evaluation fixtures", () => {
    const harness = createHarness();
    emitFixtureScenario(harness);

    const snapshot = harness.metrics.snapshot();
    expect(Object.keys(snapshot.totals)).toEqual([...METRIC_NAMES]);
    for (const name of METRIC_NAMES) {
      expect(snapshot.totals[name]).toBeGreaterThan(0);
    }
    // The visual relay envelope fixture and the prohibited topic event are
    // both dropped and counted.
    expect(snapshot.totals.redaction_rejections).toBe(2);
    expect(snapshot.totals.settlement_latency).toBe(3);

    const logs = harness.sink.snapshot();
    expect(logs.every((record) =>
      Object.keys(record).every((key) =>
        ALLOWLISTED_LOG_FIELDS.includes(key as AllowedLogField),
      ),
    )).toBe(true);
    expect(JSON.stringify(logs)).not.toContain("sentinel-fixture-topic");
    expect(JSON.stringify(logs)).not.toContain(
      VISUAL_RELAY_ENVELOPE_FIXTURE.payload.data,
    );
  });

  it("produces identical log and metric snapshots across repeated runs", () => {
    const first = createHarness();
    const second = createHarness();

    emitFixtureScenario(first);
    emitFixtureScenario(second);

    expect(first.sink.snapshot()).toEqual(second.sink.snapshot());
    expect(first.metrics.snapshot()).toEqual(second.metrics.snapshot());
    expect(first.metrics.snapshot().totals).toEqual(second.metrics.snapshot().totals);
  });

  it("derives the redacted record timestamp from the injected clock, not the ambient clock", () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("1999-01-01T00:00:00.000Z"));
      const harness = createHarness();

      harness.logger.log({
        ...BASE_EVENT,
        topic: "sentinel-ambient-clock",
      } as unknown as AllowedLogEvent);

      expect(harness.sink.snapshot()[0]).toEqual({
        event: REDACTED_EVENT_NAME,
        sessionCorrelationId: REDACTED_SESSION_CORRELATION_ID,
        serverTimestamp: FIXED_SERVER_NOW,
        failureClass: REDACTED_FAILURE_CLASS,
      });
      expect(harness.metrics.snapshot().totals.redaction_rejections).toBe(1);
    } finally {
      vi.useRealTimers();
    }
  });
});
