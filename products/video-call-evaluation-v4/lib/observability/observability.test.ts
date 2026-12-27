/**
 * MAMBO-4752-12-F1/F2 — typed metrics registry and allowlist logger
 * deterministic suite.
 *
 * PHASE-0 VERIFIED FACTS (read from the pinned-base tree 7462dd0 before this
 * suite was written; see
 * `products/video-call-evaluation-v4/docs/reports/MAMBO-4752-12-verified-facts.md`):
 *
 * - `products/video-call-evaluation-v4/lib/contracts/index.ts:279-292`
 *   declares the closed `MetricName` union (13 names), `:294` declares
 *   `MetricUnit = "count" | "seconds"`, and `:296-303` declares
 *   `AllowlistedMetricLabels`.
 * - `products/video-call-evaluation-v4/lib/contracts/index.ts:305-319`
 *   declares the closed `AllowlistedLogField` union (14 fields), and
 *   `:321-336` declares `AllowlistedLogEvent`; `:22`, `:103-115`, `:117-122`
 *   and `:134-141` declare the readiness, phase, settlement and source
 *   value-domain enums.
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:524-542`
 *   fixes the log allowlist, prohibited-field guard, redaction metric, and
 *   each metric's kind and label domain.
 * - `products/video-call-evaluation-v4/vitest.config.ts:24-29` already
 *   collects `lib/**\/*.test.{ts,tsx}` under the registered `pnpm run test`.
 * - `.lockedfiles:5-18` protects no path under `lib/observability/`.
 *
 * Every test is offline and deterministic: no network, filesystem
 * persistence, console output, ambient clock, credentials, hardware, or
 * external telemetry is used. Representative events use low-entropy
 * synthetic placeholders.
 */

import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, expectTypeOf, it, vi } from "vitest";

import type {
  AllowlistedLogEvent,
  AllowlistedLogField,
  AllowlistedMetricLabels,
  MetricName,
  MetricUnit,
  Phase,
  ReadinessState,
  SettlementState,
  SourceState,
} from "../contracts";
import {
  MetricsRegistryError,
  createMetricsRegistry,
  isMetricsRegistryError,
} from "./metrics";
import type {
  CounterMetricName,
  GaugeMetricName,
  HistogramMetricName,
  MetricLabelsByName,
  MetricsRegistry,
  MetricsRegistryErrorCode,
  MetricsSnapshot,
} from "./metrics";
import {
  ALLOWLISTED_LOG_FIELDS,
  createInMemoryLogSink,
  createLogger,
  createObservability,
} from "./logger";
import type {
  AllowlistedLogEventInput,
  AllowlistedLogRecord,
  CreateLoggerOptions,
  InMemoryLogSink,
  InMemoryLogSinkOptions,
  Logger,
  LoggerMetricIncrement,
  LogSink,
  Observability,
  ObservabilityOptions,
} from "./logger";

const HERE = dirname(fileURLToPath(import.meta.url));

afterEach(() => {
  vi.restoreAllMocks();
});

const REGISTERED_METRIC_NAMES = [
  "readiness_blocks_total",
  "capture_before_readiness_rejections_total",
  "active_sessions_gauge",
  "cutoffs_total",
  "stale_acquisition_disposals_total",
  "stuck_reservations_total",
  "settlement_latency_seconds",
  "recovery_outcomes_total",
  "relay_terminations_total",
  "evaluation_retries_total",
  "invalid_evidence_total",
  "redaction_rejections_total",
  "retention_expiries_total",
] as const satisfies readonly MetricName[];

const LABELED_COUNTER_NAMES = [
  "readiness_blocks_total",
  "cutoffs_total",
  "stale_acquisition_disposals_total",
  "recovery_outcomes_total",
  "relay_terminations_total",
  "evaluation_retries_total",
  "invalid_evidence_total",
  "retention_expiries_total",
] as const;

const NO_LABEL_COUNTER_NAMES = [
  "capture_before_readiness_rejections_total",
  "stuck_reservations_total",
  "redaction_rejections_total",
] as const;

type ExpectedLabelDomain = {
  readonly key: keyof AllowlistedMetricLabels;
  readonly allowedValues: readonly string[] | null;
};

type ExpectedMetricDefinition = {
  readonly name: MetricName;
  readonly kind: "counter" | "gauge" | "histogram";
  readonly unit: MetricUnit;
  readonly labels: readonly ExpectedLabelDomain[];
};

const EXPECTED_DEFINITIONS: readonly ExpectedMetricDefinition[] = [
  {
    name: "readiness_blocks_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "reason", allowedValues: null }],
  },
  {
    name: "capture_before_readiness_rejections_total",
    kind: "counter",
    unit: "count",
    labels: [],
  },
  {
    name: "active_sessions_gauge",
    kind: "gauge",
    unit: "count",
    labels: [],
  },
  {
    name: "cutoffs_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "trigger", allowedValues: ["time", "spend"] }],
  },
  {
    name: "stale_acquisition_disposals_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "cause", allowedValues: null }],
  },
  {
    name: "stuck_reservations_total",
    kind: "counter",
    unit: "count",
    labels: [],
  },
  {
    name: "settlement_latency_seconds",
    kind: "histogram",
    unit: "seconds",
    labels: [],
  },
  {
    name: "recovery_outcomes_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "outcome", allowedValues: null }],
  },
  {
    name: "relay_terminations_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "cause", allowedValues: null }],
  },
  {
    name: "evaluation_retries_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "result", allowedValues: null }],
  },
  {
    name: "invalid_evidence_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "reason", allowedValues: null }],
  },
  {
    name: "redaction_rejections_total",
    kind: "counter",
    unit: "count",
    labels: [],
  },
  {
    name: "retention_expiries_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "class", allowedValues: null }],
  },
];

function metricByName(
  snapshot: MetricsSnapshot,
  name: MetricName,
): MetricsSnapshot["metrics"][number] {
  const metric = snapshot.metrics.find((entry) => entry.name === name);
  if (metric === undefined) {
    throw new Error(`missing registered metric ${name}`);
  }
  return metric;
}

function definitionView(snapshot: MetricsSnapshot): ExpectedMetricDefinition[] {
  return snapshot.metrics.map((metric) => ({
    name: metric.name,
    kind: metric.kind,
    unit: metric.unit,
    labels: metric.labels.map((domain) => ({
      key: domain.key,
      allowedValues:
        domain.allowedValues === null ? null : [...domain.allowedValues],
    })),
  }));
}

function scalarSeries(
  snapshot: MetricsSnapshot,
  name: MetricName,
): Array<{ labels: AllowlistedMetricLabels; value: number }> {
  const metric = metricByName(snapshot, name);
  if (metric.kind === "histogram") {
    throw new Error(`metric ${name} is a histogram, not scalar`);
  }
  return metric.series.map((series) => ({
    labels: { ...series.labels },
    value: series.value,
  }));
}

function histogramSeries(
  snapshot: MetricsSnapshot,
  name: HistogramMetricName,
): Array<{
  labels: AllowlistedMetricLabels;
  count: number;
  sumSeconds: number;
  observations: number[];
}> {
  const metric = metricByName(snapshot, name);
  if (metric.kind !== "histogram") {
    throw new Error(`metric ${name} is not a histogram`);
  }
  return metric.series.map((series) => ({
    labels: { ...series.labels },
    count: series.count,
    sumSeconds: series.sumSeconds,
    observations: [...series.observations],
  }));
}

type UnsafeRegistry = {
  increment(name: unknown, labels?: unknown): void;
  setGauge(name: unknown, value: unknown, labels?: unknown): void;
  observeSeconds(name: unknown, seconds: unknown, labels?: unknown): void;
};

function unsafe(registry: MetricsRegistry): UnsafeRegistry {
  return registry as unknown as UnsafeRegistry;
}

function seededRegistry(): MetricsRegistry {
  const registry = createMetricsRegistry();
  registry.increment("readiness_blocks_total", { reason: "REVOKED" });
  registry.increment("stuck_reservations_total");
  registry.setGauge("active_sessions_gauge", 2);
  registry.observeSeconds("settlement_latency_seconds", 1.5);
  return registry;
}

function captureRegistryError(operation: () => void): MetricsRegistryError {
  try {
    operation();
  } catch (error) {
    expect(isMetricsRegistryError(error)).toBe(true);
    expect(error instanceof MetricsRegistryError).toBe(true);
    expect(error instanceof Error).toBe(true);
    const registryError = error as MetricsRegistryError;
    expect(registryError.name).toBe("MetricsRegistryError");
    expect(registryError.message.length).toBeGreaterThan(0);
    return registryError;
  }
  throw new Error("expected a MetricsRegistryError");
}

function expectRejectedWithoutMutation(
  registry: MetricsRegistry,
  operation: () => void,
  expectedCode: MetricsRegistryErrorCode,
): void {
  const before = registry.snapshot();
  const error = captureRegistryError(operation);
  expect(error.code).toBe(expectedCode);
  expect(registry.snapshot()).toEqual(before);
}

describe("metrics registry registration", () => {
  it("registers exactly the 13 required observability metrics from the shared vocabulary", () => {
    const snapshot = createMetricsRegistry().snapshot();

    expect(snapshot.metrics).toHaveLength(13);
    expect(snapshot.metrics.map((metric) => metric.name)).toEqual([
      ...REGISTERED_METRIC_NAMES,
    ]);
    expect(new Set(snapshot.metrics.map((metric) => metric.name)).size).toBe(13);
    expect(definitionView(snapshot)).toEqual(EXPECTED_DEFINITIONS);

    expect(
      snapshot.metrics.filter((metric) => metric.kind === "counter"),
    ).toHaveLength(11);
    expect(
      snapshot.metrics.filter((metric) => metric.kind === "gauge"),
    ).toHaveLength(1);
    expect(
      snapshot.metrics.filter((metric) => metric.kind === "histogram"),
    ).toHaveLength(1);

    for (const metric of snapshot.metrics) {
      expect(metric.series).toEqual([]);
    }
  });

  it("fixes the gauge and histogram names, kinds, and units from the vocabulary", () => {
    const snapshot = createMetricsRegistry().snapshot();

    expect(metricByName(snapshot, "active_sessions_gauge")).toMatchObject({
      kind: "gauge",
      unit: "count",
      labels: [],
    });
    expect(metricByName(snapshot, "settlement_latency_seconds")).toMatchObject({
      kind: "histogram",
      unit: "seconds",
      labels: [],
    });
    for (const name of REGISTERED_METRIC_NAMES) {
      if (
        name === "active_sessions_gauge" ||
        name === "settlement_latency_seconds"
      ) {
        continue;
      }
      expect(metricByName(snapshot, name)).toMatchObject({
        kind: "counter",
        unit: "count",
      });
    }
  });

  it("constrains the trigger label domain to time or spend and every label key to the shared allowlist", () => {
    const snapshot = createMetricsRegistry().snapshot();

    const cutoffs = metricByName(snapshot, "cutoffs_total");
    expect(cutoffs.labels).toEqual([
      { key: "trigger", allowedValues: ["time", "spend"] },
    ]);

    const allowlistedKeys = new Set<string>([
      "reason",
      "trigger",
      "cause",
      "outcome",
      "result",
      "class",
    ]);
    for (const metric of snapshot.metrics) {
      for (const domain of metric.labels) {
        expect(allowlistedKeys.has(domain.key)).toBe(true);
        expect(["reason", "trigger", "cause", "outcome", "result", "class"]).toContain(
          domain.key,
        );
      }
    }
  });

  it("exposes typed operation names and label domains", () => {
    expectTypeOf<GaugeMetricName>().toEqualTypeOf<"active_sessions_gauge">();
    expectTypeOf<HistogramMetricName>().toEqualTypeOf<"settlement_latency_seconds">();
    expectTypeOf<CounterMetricName>().not.toBeAny();
    expectTypeOf<MetricLabelsByName["cutoffs_total"]>().toEqualTypeOf<{
      readonly trigger: "time" | "spend";
    }>();
    expectTypeOf<MetricLabelsByName["readiness_blocks_total"]>().toEqualTypeOf<{
      readonly reason: string;
    }>();
    expectTypeOf<MetricsRegistry["snapshot"]>().returns.toEqualTypeOf<MetricsSnapshot>();
    expectTypeOf<MetricName>().toEqualTypeOf<
      (typeof REGISTERED_METRIC_NAMES)[number]
    >();
  });
});

describe("metrics registry operations", () => {
  it("increments every required counter and keeps label series independent", () => {
    const registry = createMetricsRegistry();

    registry.increment("readiness_blocks_total", { reason: "REVOKED" });
    registry.increment("readiness_blocks_total", { reason: "CONFIG_UNVERIFIABLE" });
    registry.increment("readiness_blocks_total", { reason: "REVOKED" });
    registry.increment("capture_before_readiness_rejections_total");
    registry.increment("cutoffs_total", { trigger: "time" });
    registry.increment("cutoffs_total", { trigger: "spend" });
    registry.increment("stale_acquisition_disposals_total", {
      cause: "generation_stale",
    });
    registry.increment("stuck_reservations_total");
    registry.increment("recovery_outcomes_total", { outcome: "AUTH_INVALID" });
    registry.increment("relay_terminations_total", {
      cause: "RELAY_GENERATION_STALE",
    });
    registry.increment("evaluation_retries_total", { result: "retry_exhausted" });
    registry.increment("invalid_evidence_total", { reason: "cross_session" });
    registry.increment("redaction_rejections_total");
    registry.increment("retention_expiries_total", { class: "report" });

    const snapshot = registry.snapshot();

    expect(scalarSeries(snapshot, "readiness_blocks_total")).toEqual([
      { labels: { reason: "CONFIG_UNVERIFIABLE" }, value: 1 },
      { labels: { reason: "REVOKED" }, value: 2 },
    ]);
    expect(
      scalarSeries(snapshot, "capture_before_readiness_rejections_total"),
    ).toEqual([{ labels: {}, value: 1 }]);
    expect(scalarSeries(snapshot, "cutoffs_total")).toEqual([
      { labels: { trigger: "spend" }, value: 1 },
      { labels: { trigger: "time" }, value: 1 },
    ]);
    expect(
      scalarSeries(snapshot, "stale_acquisition_disposals_total"),
    ).toEqual([{ labels: { cause: "generation_stale" }, value: 1 }]);
    expect(scalarSeries(snapshot, "stuck_reservations_total")).toEqual([
      { labels: {}, value: 1 },
    ]);
    expect(scalarSeries(snapshot, "recovery_outcomes_total")).toEqual([
      { labels: { outcome: "AUTH_INVALID" }, value: 1 },
    ]);
    expect(scalarSeries(snapshot, "relay_terminations_total")).toEqual([
      { labels: { cause: "RELAY_GENERATION_STALE" }, value: 1 },
    ]);
    expect(scalarSeries(snapshot, "evaluation_retries_total")).toEqual([
      { labels: { result: "retry_exhausted" }, value: 1 },
    ]);
    expect(scalarSeries(snapshot, "invalid_evidence_total")).toEqual([
      { labels: { reason: "cross_session" }, value: 1 },
    ]);
    expect(scalarSeries(snapshot, "redaction_rejections_total")).toEqual([
      { labels: {}, value: 1 },
    ]);
    expect(scalarSeries(snapshot, "retention_expiries_total")).toEqual([
      { labels: { class: "report" }, value: 1 },
    ]);
  });

  it("treats omitted and empty label objects as the same unlabeled series", () => {
    const registry = createMetricsRegistry();

    registry.increment("stuck_reservations_total");
    registry.increment("stuck_reservations_total", {});
    registry.increment("stuck_reservations_total");

    expect(scalarSeries(registry.snapshot(), "stuck_reservations_total")).toEqual([
      { labels: {}, value: 3 },
    ]);
  });

  it("sets, overwrites, and resets the active sessions gauge", () => {
    const registry = createMetricsRegistry();

    registry.setGauge("active_sessions_gauge", 4);
    expect(scalarSeries(registry.snapshot(), "active_sessions_gauge")).toEqual([
      { labels: {}, value: 4 },
    ]);

    registry.setGauge("active_sessions_gauge", 0, {});
    expect(scalarSeries(registry.snapshot(), "active_sessions_gauge")).toEqual([
      { labels: {}, value: 0 },
    ]);

    registry.setGauge("active_sessions_gauge", 7);
    expect(scalarSeries(registry.snapshot(), "active_sessions_gauge")).toEqual([
      { labels: {}, value: 7 },
    ]);
  });

  it("observes settlement latency seconds and aggregates count, sum, and observations", () => {
    const registry = createMetricsRegistry();

    registry.observeSeconds("settlement_latency_seconds", 0);
    registry.observeSeconds("settlement_latency_seconds", 0.25, {});
    registry.observeSeconds("settlement_latency_seconds", 1.5);

    expect(
      histogramSeries(registry.snapshot(), "settlement_latency_seconds"),
    ).toEqual([
      {
        labels: {},
        count: 3,
        sumSeconds: 1.75,
        observations: [0, 0.25, 1.5],
      },
    ]);
  });

  it("keeps separate registry instances fully isolated", () => {
    const first = seededRegistry();
    const second = createMetricsRegistry();

    const secondSnapshot = second.snapshot();
    expect(setSeriesValues(secondSnapshot)).toEqual([]);
    expect(secondSnapshot.metrics).toHaveLength(13);

    first.increment("readiness_blocks_total", { reason: "CONFIG_UNVERIFIABLE" });
    expect(second.snapshot()).toEqual(secondSnapshot);
  });
});

function setSeriesValues(snapshot: MetricsSnapshot): unknown[] {
  const values: unknown[] = [];
  for (const metric of snapshot.metrics) {
    for (const series of metric.series) {
      values.push(series);
    }
  }
  return values;
}

describe("metrics registry rejections", () => {
  it("rejects unknown metric names without mutating state", () => {
    const registry = seededRegistry();

    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("unknown_metric_name"),
      "UNKNOWN_METRIC",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).setGauge("unknown_metric_name", 1),
      "UNKNOWN_METRIC",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).observeSeconds("unknown_metric_name", 1),
      "UNKNOWN_METRIC",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment(42),
      "UNKNOWN_METRIC",
    );
  });

  it("rejects wrong-kind operations without mutating state", () => {
    const registry = seededRegistry();

    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("active_sessions_gauge"),
      "WRONG_METRIC_KIND",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("settlement_latency_seconds"),
      "WRONG_METRIC_KIND",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).setGauge("readiness_blocks_total", 1, {
          reason: "REVOKED",
        }),
      "WRONG_METRIC_KIND",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).setGauge("settlement_latency_seconds", 1),
      "WRONG_METRIC_KIND",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).observeSeconds("readiness_blocks_total", 1, {
          reason: "REVOKED",
        }),
      "WRONG_METRIC_KIND",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).observeSeconds("active_sessions_gauge", 1),
      "WRONG_METRIC_KIND",
    );
  });

  it("rejects missing labels on every labeled counter without mutating state", () => {
    const registry = seededRegistry();

    for (const name of LABELED_COUNTER_NAMES) {
      expectRejectedWithoutMutation(
        registry,
        () => unsafe(registry).increment(name),
        "MISSING_METRIC_LABEL",
      );
      expectRejectedWithoutMutation(
        registry,
        () => unsafe(registry).increment(name, {}),
        "MISSING_METRIC_LABEL",
      );
    }
  });

  it("rejects extra labels on labeled and unlabeled metrics without mutating state", () => {
    const registry = seededRegistry();

    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).increment("readiness_blocks_total", {
          reason: "REVOKED",
          cause: "unexpected",
        }),
      "EXTRA_METRIC_LABEL",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).increment("cutoffs_total", {
          trigger: "time",
          reason: "unexpected",
        }),
      "EXTRA_METRIC_LABEL",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).increment("stuck_reservations_total", {
          reason: "unexpected",
        }),
      "EXTRA_METRIC_LABEL",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).increment("readiness_blocks_total", {
          reason: "REVOKED",
          topic: "private topic",
        }),
      "EXTRA_METRIC_LABEL",
    );
    for (const name of NO_LABEL_COUNTER_NAMES) {
      expectRejectedWithoutMutation(
        registry,
        () => unsafe(registry).increment(name, { reason: "unexpected" }),
        "EXTRA_METRIC_LABEL",
      );
    }
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).setGauge("active_sessions_gauge", 1, {
          reason: "unexpected",
        }),
      "EXTRA_METRIC_LABEL",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).observeSeconds("settlement_latency_seconds", 1, {
          reason: "unexpected",
        }),
      "EXTRA_METRIC_LABEL",
    );

    const symbolLabels: Record<PropertyKey, unknown> = { reason: "REVOKED" };
    symbolLabels[Symbol("extra")] = "unexpected";
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("readiness_blocks_total", symbolLabels),
      "EXTRA_METRIC_LABEL",
    );
  });

  it("rejects invalid label values and malformed label containers without mutating state", () => {
    const registry = seededRegistry();

    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("cutoffs_total", { trigger: "both" }),
      "INVALID_METRIC_LABEL_VALUE",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("cutoffs_total", { trigger: "TIME" }),
      "INVALID_METRIC_LABEL_VALUE",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("readiness_blocks_total", { reason: "" }),
      "INVALID_METRIC_LABEL_VALUE",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("readiness_blocks_total", { reason: "   " }),
      "INVALID_METRIC_LABEL_VALUE",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("readiness_blocks_total", { reason: 7 }),
      "INVALID_METRIC_LABEL_VALUE",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("readiness_blocks_total", { reason: null }),
      "INVALID_METRIC_LABEL_VALUE",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).increment("retention_expiries_total", {
          class: "  ",
        }),
      "INVALID_METRIC_LABEL_VALUE",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).increment("recovery_outcomes_total", {
          outcome: ["AUTH_INVALID"],
        }),
      "INVALID_METRIC_LABEL_VALUE",
    );

    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("readiness_blocks_total", null),
      "INVALID_METRIC_LABELS",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("readiness_blocks_total", []),
      "INVALID_METRIC_LABELS",
    );
    expectRejectedWithoutMutation(
      registry,
      () => unsafe(registry).increment("readiness_blocks_total", "reason=REVOKED"),
      "INVALID_METRIC_LABELS",
    );
    expectRejectedWithoutMutation(
      registry,
      () =>
        unsafe(registry).increment(
          "readiness_blocks_total",
          new Date("2026-12-27T00:00:00.000Z"),
        ),
      "INVALID_METRIC_LABELS",
    );
  });

  it("rejects invalid gauge values without mutating state", () => {
    const registry = seededRegistry();
    const invalidGaugeValues: unknown[] = [
      -1,
      1.5,
      Number.NaN,
      Number.POSITIVE_INFINITY,
      Number.NEGATIVE_INFINITY,
      Number.MAX_SAFE_INTEGER + 1,
      "3",
      null,
      undefined,
      true,
    ];

    for (const value of invalidGaugeValues) {
      expectRejectedWithoutMutation(
        registry,
        () => unsafe(registry).setGauge("active_sessions_gauge", value),
        "INVALID_GAUGE_VALUE",
      );
    }
  });

  it("rejects invalid histogram values without mutating state", () => {
    const registry = seededRegistry();
    const invalidHistogramValues: unknown[] = [
      -0.01,
      -1,
      Number.NaN,
      Number.POSITIVE_INFINITY,
      Number.NEGATIVE_INFINITY,
      "1.5",
      null,
      undefined,
      false,
    ];

    for (const seconds of invalidHistogramValues) {
      expectRejectedWithoutMutation(
        registry,
        () =>
          unsafe(registry).observeSeconds(
            "settlement_latency_seconds",
            seconds,
          ),
        "INVALID_HISTOGRAM_VALUE",
      );
    }
  });

  it("identifies registry rejections through the typed error guard", () => {
    const registry = seededRegistry();

    const error = captureRegistryError(() =>
      unsafe(registry).increment("unknown_metric_name"),
    );

    expect(error).toBeInstanceOf(MetricsRegistryError);
    expect(error.code).toBe("UNKNOWN_METRIC");
    expect(isMetricsRegistryError(error)).toBe(true);
    expect(isMetricsRegistryError(new Error("plain error"))).toBe(false);
    expect(isMetricsRegistryError(null)).toBe(false);
    expect(isMetricsRegistryError("UNKNOWN_METRIC")).toBe(false);
  });
});

describe("metrics snapshot isolation and data boundary", () => {
  it("returns deep-copied snapshots isolated from live registry internals", () => {
    const registry = seededRegistry();
    const first = registry.snapshot();

    const mutableMetrics = first.metrics as unknown as Array<
      Record<string, unknown>
    >;
    const readiness = first.metrics.find(
      (metric) => metric.name === "readiness_blocks_total",
    );
    if (readiness === undefined || readiness.kind !== "counter") {
      throw new Error("readiness metric missing");
    }
    const mutableSeries = readiness.series as unknown as Array<
      Record<string, unknown>
    >;
    mutableSeries[0]!.value = 999;
    (mutableSeries[0]!.labels as Record<string, unknown>).reason = "MUTATED";
    mutableSeries.push({ labels: { reason: "INJECTED" }, value: 123 });
    (readiness.labels as unknown as Array<Record<string, unknown>>)[0]!.key =
      "class";

    const cutoffs = first.metrics.find(
      (metric) => metric.name === "cutoffs_total",
    );
    if (cutoffs === undefined) {
      throw new Error("cutoffs metric missing");
    }
    (
      cutoffs.labels as unknown as Array<Record<string, unknown>>
    )[0]!.allowedValues = ["mutated"];

    const histogram = first.metrics.find(
      (metric) => metric.name === "settlement_latency_seconds",
    );
    if (histogram === undefined || histogram.kind !== "histogram") {
      throw new Error("histogram metric missing");
    }
    (histogram.series as unknown as Array<Record<string, unknown>>)[0]!.count =
      42;
    const observations = (
      histogram.series as unknown as Array<{ observations: number[] }>
    )[0]!.observations;
    observations.push(99);
    mutableMetrics.push({ name: "injected" });
    (first.metrics as unknown as unknown[]).push({ name: "injected" });

    const second = registry.snapshot();
    expect(second.metrics).toHaveLength(13);
    expect(scalarSeries(second, "readiness_blocks_total")).toEqual([
      { labels: { reason: "REVOKED" }, value: 1 },
    ]);
    expect(second.metrics.find((metric) => metric.name === "cutoffs_total")?.labels)
      .toEqual([{ key: "trigger", allowedValues: ["time", "spend"] }]);
    expect(histogramSeries(second, "settlement_latency_seconds")).toEqual([
      {
        labels: {},
        count: 1,
        sumSeconds: 1.5,
        observations: [1.5],
      },
    ]);
    expect(scalarSeries(second, "active_sessions_gauge")).toEqual([
      { labels: {}, value: 2 },
    ]);

    registry.increment("readiness_blocks_total", { reason: "REVOKED" });
    registry.setGauge("active_sessions_gauge", 5);
    registry.observeSeconds("settlement_latency_seconds", 2.25);

    expect(scalarSeries(second, "readiness_blocks_total")).toEqual([
      { labels: { reason: "REVOKED" }, value: 1 },
    ]);
    expect(
      histogramSeries(second, "settlement_latency_seconds"),
    ).toEqual([
      {
        labels: {},
        count: 1,
        sumSeconds: 1.5,
        observations: [1.5],
      },
    ]);
    expect(scalarSeries(second, "active_sessions_gauge")).toEqual([
      { labels: {}, value: 2 },
    ]);

    const third = registry.snapshot();
    expect(scalarSeries(third, "readiness_blocks_total")).toEqual([
      { labels: { reason: "REVOKED" }, value: 2 },
    ]);
    expect(histogramSeries(third, "settlement_latency_seconds")).toEqual([
      {
        labels: {},
        count: 2,
        sumSeconds: 3.75,
        observations: [1.5, 2.25],
      },
    ]);
  });

  it("returns plain JSON data with no persistence or external telemetry references", () => {
    const registry = seededRegistry();
    registry.increment("cutoffs_total", { trigger: "spend" });
    const snapshot = registry.snapshot();

    expect(JSON.parse(JSON.stringify(snapshot))).toEqual(snapshot);

    const forbiddenKeyPattern =
      /persist|storage|file|path|url|uri|http|fetch|telemetry|socket|handle|stream|fs/i;
    const visit = (value: unknown, location: string): void => {
      if (
        value === null ||
        typeof value === "string" ||
        typeof value === "number" ||
        typeof value === "boolean"
      ) {
        return;
      }
      if (Array.isArray(value)) {
        value.forEach((item, index) => visit(item, `${location}[${index}]`));
        return;
      }
      if (typeof value === "object") {
        expect(Object.getPrototypeOf(value)).toBe(Object.prototype);
        for (const [key, child] of Object.entries(
          value as Record<string, unknown>,
        )) {
          expect(key).not.toMatch(forbiddenKeyPattern);
          visit(child, `${location}.${key}`);
        }
        return;
      }
      throw new Error(
        `snapshot contains non-data value at ${location}: ${typeof value}`,
      );
    };

    visit(snapshot, "snapshot");
  });

  it("performs no console output, filesystem, network, or telemetry calls during operations", () => {
    const consoleSpies = [
      vi.spyOn(console, "log"),
      vi.spyOn(console, "info"),
      vi.spyOn(console, "warn"),
      vi.spyOn(console, "error"),
      vi.spyOn(console, "debug"),
      vi.spyOn(console, "trace"),
    ];
    const stdoutSpy = vi.spyOn(process.stdout, "write");
    const stderrSpy = vi.spyOn(process.stderr, "write");
    const fetchSpy = vi.spyOn(globalThis, "fetch");

    const registry = createMetricsRegistry();
    registry.increment("readiness_blocks_total", { reason: "REVOKED" });
    registry.setGauge("active_sessions_gauge", 1);
    registry.observeSeconds("settlement_latency_seconds", 0.5);
    registry.snapshot();
    expect(() => unsafe(registry).increment("unknown_metric_name")).toThrow(
      MetricsRegistryError,
    );

    for (const spy of consoleSpies) expect(spy).not.toHaveBeenCalled();
    expect(stdoutSpy).not.toHaveBeenCalled();
    expect(stderrSpy).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("imports only the verified shared vocabulary and no I/O, storage, clock, or telemetry module", () => {
    const source = readFileSync(resolve(HERE, "metrics.ts"), "utf8");

    const importSpecifiers = [
      ...source.matchAll(/\bfrom\s+["']([^"']+)["']/g),
    ].map((match) => match[1]);
    expect(importSpecifiers).toEqual(["../contracts"]);
    expect(source.match(/^\s*import\b/gm)).toHaveLength(1);
    expect(source).toMatch(/^\s*import type\s*\{/m);
    expect(source).not.toMatch(/\brequire\s*\(/);
    expect(source).not.toMatch(/\bimport\s*\(/);

    const code = source
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/.*$/gm, "");

    const forbiddenSourcePatterns: readonly RegExp[] = [
      /\bnode:fs\b/,
      /\bfrom\s+["'](?:node:)?fs["']/,
      /\bwriteFile\b/,
      /\breadFile\b/,
      /\bappendFile\b/,
      /\bcreateWriteStream\b/,
      /\bnode:child_process\b/,
      /\bfetch\s*\(/,
      /\bXMLHttpRequest\b/,
      /\bWebSocket\b/,
      /\bhttp\s*\./,
      /\bhttps\s*\./,
      /\bnet\s*\./,
      /\bconsole\s*\./,
      /\bprocess\s*\./,
      /\bDate\s*\.\s*now\b/,
      /\bnew\s+Date\b/,
      /\bsetInterval\s*\(/,
      /\bsetTimeout\s*\(/,
      /\blocalStorage\b/,
      /\bsessionStorage\b/,
      /\bindexedDB\b/,
      /\btelemetry\b/i,
    ];
    for (const pattern of forbiddenSourcePatterns) {
      expect(code).not.toMatch(pattern);
    }
  });
});

/* -------------------------------------------------------------------------- */
/* MAMBO-4752-12-F2 — allowlist structured logger and redaction accounting    */
/* -------------------------------------------------------------------------- */

const FIXED_LOG_CLOCK = "2026-12-27T00:00:00.000Z";

const EXPECTED_ALLOWLISTED_LOG_FIELDS: readonly AllowlistedLogField[] = [
  "event_name",
  "session_correlation_id",
  "server_timestamp",
  "phase",
  "readiness_state",
  "source_state",
  "limit_state",
  "reservation_state",
  "settlement_state",
  "outcome",
  "tariff_id",
  "latency_bucket",
  "retry_count",
  "redacted_failure_class",
];

const PROHIBITED_LOG_FIELDS = [
  "raw_media",
  "frame_bytes",
  "unredacted_transcript",
  "topic",
  "report_text",
  "evidence_summary_text",
  "provider_credentials",
  "signing_material",
  "session_secret",
  "capability",
  "capability_hash",
  "recovery_value",
  "cookie",
  "attestation_body",
  "attestation_signature",
  "direct_identifier",
] as const;

const BASE_LOG_EVENT: AllowlistedLogEventInput = Object.freeze({
  event_name: "session.lifecycle.transition",
  session_correlation_id: "correlation-session-1",
  phase: "active",
  readiness_state: "supported",
  source_state: "active",
  limit_state: "none",
  reservation_state: "reserved",
  settlement_state: "none",
  outcome: "started",
  tariff_id: "tariff-synthetic-1",
  latency_bucket: "lt_100ms",
  retry_count: 0,
  redacted_failure_class: "none",
});

const ALL_FIELD_LOG_EVENT: AllowlistedLogEvent = Object.freeze({
  ...BASE_LOG_EVENT,
  server_timestamp: "1999-01-01T00:00:00.000Z",
});

type LoggerHarness = {
  readonly logger: Logger;
  readonly sink: LogSink;
  readonly metrics: MetricsRegistry;
  readonly records: AllowlistedLogRecord[];
};

function createLoggerHarness(
  now: () => string = () => FIXED_LOG_CLOCK,
): LoggerHarness {
  const records: AllowlistedLogRecord[] = [];
  const sink: LogSink = {
    write: (record: AllowlistedLogRecord) => {
      records.push(record);
    },
  };
  const metrics = createMetricsRegistry();
  const logger = createLogger({ sink, metrics, now });
  return { logger, sink, metrics, records };
}

function redactionRejections(metrics: MetricsRegistry): number {
  const series = scalarSeries(
    metrics.snapshot(),
    "redaction_rejections_total",
  );
  return series.length === 0 ? 0 : series[0]!.value;
}

function asLogInput(value: unknown): AllowlistedLogEventInput {
  return value as AllowlistedLogEventInput;
}

function expectDroppedOnce(
  harness: LoggerHarness,
  value: unknown,
): void {
  const before = redactionRejections(harness.metrics);
  expect(() => harness.logger.log(asLogInput(value))).not.toThrow();
  expect(harness.records).toEqual([]);
  expect(redactionRejections(harness.metrics)).toBe(before + 1);
}

describe("allowlist structured logger", () => {
  it("fixes the exact fourteen-field allowlist from the shared vocabulary", () => {
    expect(ALLOWLISTED_LOG_FIELDS).toHaveLength(14);
    expect([...ALLOWLISTED_LOG_FIELDS]).toEqual([
      ...EXPECTED_ALLOWLISTED_LOG_FIELDS,
    ]);
    expect(new Set(ALLOWLISTED_LOG_FIELDS).size).toBe(14);
    expectTypeOf<AllowlistedLogField>().toEqualTypeOf<
      (typeof EXPECTED_ALLOWLISTED_LOG_FIELDS)[number]
    >();
    expectTypeOf<AllowlistedLogRecord>().toMatchTypeOf<AllowlistedLogEvent>();
  });

  it("accepts a full allowlisted event, overrides server_timestamp from the injected clock, and emits a fresh plain record", () => {
    const harness = createLoggerHarness();
    const before = { ...ALL_FIELD_LOG_EVENT };

    harness.logger.log(ALL_FIELD_LOG_EVENT);

    expect(harness.records).toEqual([
      { ...ALL_FIELD_LOG_EVENT, server_timestamp: FIXED_LOG_CLOCK },
    ]);
    expect(redactionRejections(harness.metrics)).toBe(0);
    expect(ALL_FIELD_LOG_EVENT).toEqual(before);

    const record = harness.records[0]!;
    expect(record).not.toBe(ALL_FIELD_LOG_EVENT);
    expect(Object.getPrototypeOf(record)).toBe(Object.prototype);
    expect(Object.getOwnPropertySymbols(record)).toEqual([]);
    expect(Object.keys(record)).toEqual([...ALLOWLISTED_LOG_FIELDS]);
    expect(record.server_timestamp).toBe(FIXED_LOG_CLOCK);
  });

  it("accepts a minimal event and omits absent optional fields", () => {
    const harness = createLoggerHarness();

    harness.logger.log({ event_name: "boot" });

    expect(harness.records).toEqual([
      { event_name: "boot", server_timestamp: FIXED_LOG_CLOCK },
    ]);
    expect(Object.keys(harness.records[0]!)).toEqual([
      "event_name",
      "server_timestamp",
    ]);
    expect(redactionRejections(harness.metrics)).toBe(0);
  });

  it("accepts each allowlisted field through the public log seam", () => {
    const fieldSamples: Readonly<
      Record<
        Exclude<AllowlistedLogField, "event_name" | "server_timestamp">,
        string | number
      >
    > = {
      session_correlation_id: "correlation-session-1",
      phase: "active",
      readiness_state: "supported",
      source_state: "not_requested",
      limit_state: "none",
      reservation_state: "reserved",
      settlement_state: "none",
      outcome: "success",
      tariff_id: "tariff-synthetic-1",
      latency_bucket: "lt_100ms",
      retry_count: 2,
      redacted_failure_class: "none",
    };

    for (const field of ALLOWLISTED_LOG_FIELDS) {
      const harness = createLoggerHarness();
      const event: Record<string, unknown> = { event_name: "field.test" };
      if (field === "server_timestamp") {
        event.server_timestamp = "2026-01-01T00:00:00.000Z";
      } else if (field !== "event_name") {
        event[field] = fieldSamples[field];
      }

      harness.logger.log(asLogInput(event));

      const expected: Record<string, unknown> = {
        event_name: "field.test",
        server_timestamp: FIXED_LOG_CLOCK,
      };
      if (field !== "event_name" && field !== "server_timestamp") {
        expected[field] = fieldSamples[field];
      }
      expect(harness.records).toEqual([expected]);
      expect(redactionRejections(harness.metrics)).toBe(0);
    }

    const eventNameHarness = createLoggerHarness();
    eventNameHarness.logger.log({ event_name: "lifecycle.created" });
    expect(eventNameHarness.records).toEqual([
      { event_name: "lifecycle.created", server_timestamp: FIXED_LOG_CLOCK },
    ]);
  });

  it("accepts every shared phase, readiness, source, and settlement domain value", () => {
    const phases: readonly Phase[] = [
      "admitted",
      "active",
      "ending",
      "settling",
      "settled",
      "released",
      "unsettled",
      "evaluating",
      "evaluation_failed",
      "report_ready",
      "expired",
      "lost",
    ];
    const readinessStates: readonly ReadinessState[] = [
      "supported",
      "blocked",
    ];
    const sourceStates: readonly SourceState[] = [
      "not_requested",
      "requesting",
      "active",
      "denied",
      "ended",
      "unavailable",
      "blocked",
    ];
    const settlementStates: readonly SettlementState[] = [
      "none",
      "pending",
      "settled",
      "released",
      "blocked_unsettled",
    ];

    for (const phase of phases) {
      const harness = createLoggerHarness();
      harness.logger.log({ event_name: "domain.phase", phase });
      expect(harness.records).toEqual([
        { event_name: "domain.phase", phase, server_timestamp: FIXED_LOG_CLOCK },
      ]);
      expect(redactionRejections(harness.metrics)).toBe(0);
    }
    for (const readiness_state of readinessStates) {
      const harness = createLoggerHarness();
      harness.logger.log({ event_name: "domain.readiness", readiness_state });
      expect(harness.records).toEqual([
        {
          event_name: "domain.readiness",
          readiness_state,
          server_timestamp: FIXED_LOG_CLOCK,
        },
      ]);
      expect(redactionRejections(harness.metrics)).toBe(0);
    }
    for (const source_state of sourceStates) {
      const harness = createLoggerHarness();
      harness.logger.log({ event_name: "domain.source", source_state });
      expect(harness.records).toEqual([
        {
          event_name: "domain.source",
          source_state,
          server_timestamp: FIXED_LOG_CLOCK,
        },
      ]);
      expect(redactionRejections(harness.metrics)).toBe(0);
    }
    for (const settlement_state of settlementStates) {
      const harness = createLoggerHarness();
      harness.logger.log({ event_name: "domain.settlement", settlement_state });
      expect(harness.records).toEqual([
        {
          event_name: "domain.settlement",
          settlement_state,
          server_timestamp: FIXED_LOG_CLOCK,
        },
      ]);
      expect(redactionRejections(harness.metrics)).toBe(0);
    }
  });

  it("drops every prohibited field with zero sink records and one redaction rejection per event", () => {
    const harness = createLoggerHarness();

    for (const field of PROHIBITED_LOG_FIELDS) {
      const event = {
        ...BASE_LOG_EVENT,
        [field]: `synthetic-${field}`,
      };
      const snapshot = { ...event };
      expectDroppedOnce(harness, event);
      expect(event).toEqual(snapshot);
    }

    expect(harness.records).toEqual([]);
    expect(redactionRejections(harness.metrics)).toBe(
      PROHIBITED_LOG_FIELDS.length,
    );
  });

  it("drops unknown fields, nested prohibited keys, malformed objects, non-plain objects, and symbol keys", () => {
    const symbolKeyed: Record<PropertyKey, unknown> = { ...BASE_LOG_EVENT };
    symbolKeyed[Symbol("cookie")] = "synthetic-cookie";

    const hiddenKey = { ...BASE_LOG_EVENT };
    Object.defineProperty(hiddenKey, "cookie", {
      value: "synthetic-cookie",
      enumerable: false,
      configurable: true,
    });

    class SyntheticEvent {
      event_name = "synthetic.event";
    }

    const throwingProxy = new Proxy(
      { ...BASE_LOG_EVENT },
      {
        ownKeys: () => {
          throw new Error("synthetic proxy trap failure");
        },
      },
    );

    const malformed: readonly { label: string; value: unknown }[] = [
      { label: "null", value: null },
      { label: "undefined", value: undefined },
      { label: "string primitive", value: "event_name=session.created" },
      { label: "number primitive", value: 42 },
      { label: "boolean primitive", value: true },
      { label: "function", value: () => BASE_LOG_EVENT },
      { label: "array", value: [] },
      { label: "date", value: new Date(FIXED_LOG_CLOCK) },
      { label: "map", value: new Map() },
      { label: "class instance", value: new SyntheticEvent() },
      {
        label: "custom prototype",
        value: Object.assign(Object.create({}), BASE_LOG_EVENT),
      },
      { label: "empty object", value: {} },
      {
        label: "unknown field",
        value: { ...BASE_LOG_EVENT, metadata: "synthetic-metadata" },
      },
      {
        label: "nested prohibited key",
        value: {
          ...BASE_LOG_EVENT,
          metadata: { cookie: "synthetic-cookie" },
        },
      },
      {
        label: "nested object in allowlisted field",
        value: { ...BASE_LOG_EVENT, outcome: { nested: "synthetic" } },
      },
      {
        label: "non-allowlisted symbol key",
        value: symbolKeyed,
      },
      {
        label: "non-enumerable prohibited key",
        value: hiddenKey,
      },
      {
        label: "throwing proxy trap",
        value: throwingProxy,
      },
    ];

    for (const entry of malformed) {
      const harness = createLoggerHarness();
      expectDroppedOnce(harness, entry.value);
    }
  });

  it("rejects accessor properties without invoking getters", () => {
    let getterCalls = 0;
    const accessorEvent = { ...BASE_LOG_EVENT };
    Object.defineProperty(accessorEvent, "outcome", {
      enumerable: true,
      configurable: true,
      get() {
        getterCalls += 1;
        return "started";
      },
    });

    const harness = createLoggerHarness();
    expectDroppedOnce(harness, accessorEvent);

    expect(getterCalls).toBe(0);
  });

  it("drops invalid values for every allowlisted field", () => {
    const invalidCases: readonly {
      field: AllowlistedLogField;
      value: unknown;
    }[] = [
      { field: "event_name", value: "" },
      { field: "event_name", value: "   " },
      { field: "event_name", value: 42 },
      { field: "event_name", value: null },
      { field: "event_name", value: undefined },
      { field: "session_correlation_id", value: "" },
      { field: "session_correlation_id", value: 42 },
      { field: "session_correlation_id", value: {} },
      { field: "session_correlation_id", value: undefined },
      { field: "server_timestamp", value: "" },
      { field: "server_timestamp", value: "not-a-timestamp" },
      { field: "server_timestamp", value: "2026-02-31T00:00:00.000Z" },
      { field: "server_timestamp", value: 1700000000000 },
      { field: "server_timestamp", value: null },
      { field: "phase", value: "unknown_phase" },
      { field: "phase", value: "" },
      { field: "phase", value: 1 },
      { field: "readiness_state", value: "pending" },
      { field: "readiness_state", value: ["supported"] },
      { field: "source_state", value: "recording" },
      { field: "source_state", value: false },
      { field: "limit_state", value: "" },
      { field: "limit_state", value: 42 },
      { field: "reservation_state", value: "" },
      { field: "reservation_state", value: null },
      { field: "settlement_state", value: "unknown" },
      { field: "settlement_state", value: "settled " },
      { field: "outcome", value: "" },
      { field: "outcome", value: 42 },
      { field: "tariff_id", value: "" },
      { field: "tariff_id", value: {} },
      { field: "latency_bucket", value: "" },
      { field: "latency_bucket", value: [] },
      { field: "retry_count", value: -1 },
      { field: "retry_count", value: 1.5 },
      { field: "retry_count", value: Number.NaN },
      { field: "retry_count", value: Number.POSITIVE_INFINITY },
      { field: "retry_count", value: Number.MAX_SAFE_INTEGER + 1 },
      { field: "retry_count", value: "0" },
      { field: "retry_count", value: null },
      { field: "retry_count", value: true },
      { field: "redacted_failure_class", value: "" },
      { field: "redacted_failure_class", value: 42 },
    ];

    for (const invalid of invalidCases) {
      const harness = createLoggerHarness();
      const event = {
        ...BASE_LOG_EVENT,
        [invalid.field]: invalid.value,
      };
      expectDroppedOnce(harness, event);
    }
  });

  it("increments redaction_rejections_total exactly once per drop and leaves other metrics untouched", () => {
    const harness = createLoggerHarness();
    const before = harness.metrics.snapshot();

    harness.logger.log(
      asLogInput({ ...BASE_LOG_EVENT, cookie: "synthetic-cookie" }),
    );

    const after = harness.metrics.snapshot();
    expect(scalarSeries(after, "redaction_rejections_total")).toEqual([
      { labels: {}, value: 1 },
    ]);
    expect(
      after.metrics.filter(
        (metric) => metric.name !== "redaction_rejections_total",
      ),
    ).toEqual(
      before.metrics.filter(
        (metric) => metric.name !== "redaction_rejections_total",
      ),
    );

    harness.logger.log(
      asLogInput({ ...BASE_LOG_EVENT, report_text: "synthetic-report" }),
    );
    expect(
      scalarSeries(
        harness.metrics.snapshot(),
        "redaction_rejections_total",
      ),
    ).toEqual([{ labels: {}, value: 2 }]);

    harness.logger.log(BASE_LOG_EVENT);
    expect(
      scalarSeries(
        harness.metrics.snapshot(),
        "redaction_rejections_total",
      ),
    ).toEqual([{ labels: {}, value: 2 }]);

    const incrementCalls: unknown[][] = [];
    const countingMetrics: LoggerMetricIncrement = {
      increment: ((...args: unknown[]) => {
        incrementCalls.push(args);
      }) as unknown as LoggerMetricIncrement["increment"],
    };
    const sinkRecords: AllowlistedLogRecord[] = [];
    const countingLogger = createLogger({
      sink: {
        write: (record: AllowlistedLogRecord) => {
          sinkRecords.push(record);
        },
      },
      metrics: countingMetrics,
      now: () => FIXED_LOG_CLOCK,
    });
    countingLogger.log(
      asLogInput({ ...BASE_LOG_EVENT, capability: "synthetic-capability" }),
    );
    expect(incrementCalls).toEqual([["redaction_rejections_total"]]);
    expect(sinkRecords).toEqual([]);
  });

  it("emits fresh plain copies so inputs and earlier records are isolated", () => {
    const harness = createLoggerHarness();
    const expected = { ...BASE_LOG_EVENT, server_timestamp: FIXED_LOG_CLOCK };

    harness.logger.log({ ...BASE_LOG_EVENT });
    harness.logger.log({ ...BASE_LOG_EVENT });

    expect(harness.records).toHaveLength(2);
    const first = harness.records[0]!;
    const second = harness.records[1]!;
    expect(first).toEqual(expected);
    expect(second).toEqual(expected);
    expect(first).not.toBe(second);
    expect(Object.getPrototypeOf(first)).toBe(Object.prototype);

    (first as unknown as Record<string, unknown>).event_name = "tampered";
    expect(harness.records[1]).toEqual(expected);

    const mutableInput: Record<string, unknown> = { ...BASE_LOG_EVENT };
    const secondHarness = createLoggerHarness();
    secondHarness.logger.log(asLogInput(mutableInput));
    mutableInput.event_name = "mutated-after-log";
    mutableInput.outcome = "mutated-after-log";
    expect(secondHarness.records).toEqual([expected]);
  });

  it("contains sink exceptions without throwing or counting a redaction rejection", () => {
    let writeCalls = 0;
    const metrics = createMetricsRegistry();
    const logger = createLogger({
      sink: {
        write: () => {
          writeCalls += 1;
          throw new Error("synthetic sink failure");
        },
      },
      metrics,
      now: () => FIXED_LOG_CLOCK,
    });

    expect(() => logger.log(BASE_LOG_EVENT)).not.toThrow();
    expect(() => logger.log(BASE_LOG_EVENT)).not.toThrow();

    expect(writeCalls).toBe(2);
    expect(redactionRejections(metrics)).toBe(0);
  });

  it("contains metric increment exceptions during redaction drops", () => {
    let incrementCalls = 0;
    const metrics: LoggerMetricIncrement = {
      increment: (() => {
        incrementCalls += 1;
        throw new Error("synthetic metrics failure");
      }) as unknown as LoggerMetricIncrement["increment"],
    };
    const records: AllowlistedLogRecord[] = [];
    const logger = createLogger({
      sink: {
        write: (record: AllowlistedLogRecord) => {
          records.push(record);
        },
      },
      metrics,
      now: () => FIXED_LOG_CLOCK,
    });

    expect(() =>
      logger.log(asLogInput({ ...BASE_LOG_EVENT, topic: "synthetic-topic" })),
    ).not.toThrow();
    expect(incrementCalls).toBe(1);
    expect(records).toEqual([]);

    expect(() => logger.log(BASE_LOG_EVENT)).not.toThrow();
    expect(records).toEqual([
      { ...BASE_LOG_EVENT, server_timestamp: FIXED_LOG_CLOCK },
    ]);
    expect(incrementCalls).toBe(1);
  });

  it("contains clock failures and invalid clock values by dropping the event once", () => {
    const clockCases: readonly { label: string; now: () => string }[] = [
      {
        label: "throws",
        now: () => {
          throw new Error("synthetic clock failure");
        },
      },
      { label: "empty", now: () => "" },
      { label: "non-iso", now: () => "not-a-timestamp" },
      { label: "invalid date", now: () => "2026-02-31T00:00:00.000Z" },
      { label: "non-string", now: () => 123 as unknown as string },
    ];

    for (const clockCase of clockCases) {
      const harness = createLoggerHarness(clockCase.now);
      expectDroppedOnce(harness, BASE_LOG_EVENT);
      expect(harness.records).toEqual([]);
    }
  });

  it("validates the injected sink, metrics, and clock options", () => {
    const validSink: LogSink = { write: () => undefined };
    const validMetrics: LoggerMetricIncrement = createMetricsRegistry();

    expect(() =>
      createLogger(null as unknown as CreateLoggerOptions),
    ).toThrow(TypeError);
    expect(() =>
      createLogger({} as unknown as CreateLoggerOptions),
    ).toThrow(TypeError);
    expect(() =>
      createLogger({
        sink: {} as LogSink,
        metrics: validMetrics,
      }),
    ).toThrow(TypeError);
    expect(() =>
      createLogger({
        sink: validSink,
        metrics: {} as unknown as LoggerMetricIncrement,
      }),
    ).toThrow(TypeError);
    expect(() =>
      createLogger({
        sink: validSink,
        metrics: validMetrics,
        now: "not-a-function" as unknown as () => string,
      }),
    ).toThrow(TypeError);

    const logger = createLogger({
      sink: validSink,
      metrics: validMetrics,
      now: () => FIXED_LOG_CLOCK,
    });
    expectTypeOf(logger).toEqualTypeOf<Logger>();
    expectTypeOf(logger.log).parameter(0).toEqualTypeOf<AllowlistedLogEventInput>();
  });

  it("never serializes, logs, or mutates a rejected payload", () => {
    const harness = createLoggerHarness();
    const consoleSpies = [
      vi.spyOn(console, "log"),
      vi.spyOn(console, "info"),
      vi.spyOn(console, "warn"),
      vi.spyOn(console, "error"),
      vi.spyOn(console, "debug"),
      vi.spyOn(console, "trace"),
    ];
    const stdoutSpy = vi.spyOn(process.stdout, "write");
    const stderrSpy = vi.spyOn(process.stderr, "write");
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const stringifySpy = vi.spyOn(JSON, "stringify");

    const payload = Object.freeze({
      ...BASE_LOG_EVENT,
      cookie: "session=synthetic-cookie",
      direct_identifier: "synthetic-participant@example.invalid",
    });
    const snapshot = { ...payload };

    const result = harness.logger.log(asLogInput(payload));

    const stringifyCalls = stringifySpy.mock.calls.length;
    stringifySpy.mockRestore();
    const consoleCalls = consoleSpies.map((spy) => spy.mock.calls.length);
    for (const spy of consoleSpies) spy.mockRestore();
    const stdoutCalls = stdoutSpy.mock.calls.length;
    const stderrCalls = stderrSpy.mock.calls.length;
    const fetchCalls = fetchSpy.mock.calls.length;
    stdoutSpy.mockRestore();
    stderrSpy.mockRestore();
    fetchSpy.mockRestore();

    expect(result).toBeUndefined();
    expect(stringifyCalls).toBe(0);
    expect(consoleCalls.every((count) => count === 0)).toBe(true);
    expect(stdoutCalls).toBe(0);
    expect(stderrCalls).toBe(0);
    expect(fetchCalls).toBe(0);
    expect(harness.records).toEqual([]);
    expect(redactionRejections(harness.metrics)).toBe(1);
    expect(payload).toEqual(snapshot);
  });

  it("logs representative lifecycle, route, relay, and evaluation events and rejects every prohibited field in each matrix", () => {
    const representativeEvents: readonly {
      readonly category: string;
      readonly event: AllowlistedLogEventInput;
    }[] = [
      {
        category: "lifecycle",
        event: {
          event_name: "session.lifecycle.transition",
          session_correlation_id: "correlation-session-1",
          phase: "active",
          readiness_state: "supported",
          limit_state: "none",
          reservation_state: "reserved",
          settlement_state: "none",
          outcome: "started",
          retry_count: 0,
        },
      },
      {
        category: "route",
        event: {
          event_name: "readiness.blocked",
          session_correlation_id: "correlation-session-2",
          phase: "admitted",
          readiness_state: "blocked",
          source_state: "not_requested",
          outcome: "READINESS_BLOCKED",
          latency_bucket: "lt_100ms",
          redacted_failure_class: "readiness_blocked",
        },
      },
      {
        category: "relay",
        event: {
          event_name: "relay_envelope_rejected",
          session_correlation_id: "correlation-session-3",
          phase: "active",
          source_state: "active",
          limit_state: "none",
          outcome: "RELAY_ENVELOPE_INVALID",
          redacted_failure_class: "malformed_envelope",
        },
      },
      {
        category: "evaluation",
        event: {
          event_name: "evaluation.completed",
          session_correlation_id: "correlation-session-4",
          phase: "report_ready",
          settlement_state: "settled",
          outcome: "success",
          tariff_id: "tariff-synthetic-1",
          latency_bucket: "lt_1s",
          retry_count: 1,
        },
      },
    ];

    const allowlisted = new Set<string>(ALLOWLISTED_LOG_FIELDS);
    for (const representative of representativeEvents) {
      const acceptedHarness = createLoggerHarness();
      acceptedHarness.logger.log(representative.event);

      const expected = {
        ...representative.event,
        server_timestamp: FIXED_LOG_CLOCK,
      };
      expect(acceptedHarness.records).toEqual([expected]);
      expect(redactionRejections(acceptedHarness.metrics)).toBe(0);
      for (const key of Object.keys(acceptedHarness.records[0]!)) {
        expect(allowlisted.has(key)).toBe(true);
      }

      const rejectedHarness = createLoggerHarness();
      for (const field of PROHIBITED_LOG_FIELDS) {
        const rejected = {
          ...representative.event,
          [field]: `synthetic-${field}`,
        };
        const rejectedSnapshot = { ...rejected };
        expectDroppedOnce(rejectedHarness, rejected);
        expect(rejected).toEqual(rejectedSnapshot);
      }
      expect(rejectedHarness.records).toEqual([]);
      expect(redactionRejections(rejectedHarness.metrics)).toBe(
        PROHIBITED_LOG_FIELDS.length,
      );
    }
  });

  it("performs no console, filesystem, network, or telemetry calls while logging", () => {
    const consoleSpies = [
      vi.spyOn(console, "log"),
      vi.spyOn(console, "info"),
      vi.spyOn(console, "warn"),
      vi.spyOn(console, "error"),
      vi.spyOn(console, "debug"),
      vi.spyOn(console, "trace"),
    ];
    const stdoutSpy = vi.spyOn(process.stdout, "write");
    const stderrSpy = vi.spyOn(process.stderr, "write");
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const harness = createLoggerHarness();

    harness.logger.log(BASE_LOG_EVENT);
    harness.logger.log(
      asLogInput({ ...BASE_LOG_EVENT, unredacted_transcript: "synthetic" }),
    );

    for (const spy of consoleSpies) expect(spy).not.toHaveBeenCalled();
    expect(stdoutSpy).not.toHaveBeenCalled();
    expect(stderrSpy).not.toHaveBeenCalled();
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(harness.records).toHaveLength(1);
    expect(redactionRejections(harness.metrics)).toBe(1);
  });

  it("imports only the verified shared vocabulary and the metrics registry module, with no I/O or serialization", () => {
    const source = readFileSync(resolve(HERE, "logger.ts"), "utf8");

    const importSpecifiers = [
      ...source.matchAll(/\bfrom\s+["']([^"']+)["']/g),
    ].map((match) => match[1]);
    expect(importSpecifiers).toEqual(["../contracts", "./metrics", "./metrics"]);
    expect(source.match(/^\s*import\b/gm)).toHaveLength(3);
    expect(source.match(/^\s*import type\s*\{/gm)).toHaveLength(2);
    expect(source).toMatch(
      /^\s*import\s*\{\s*createMetricsRegistry\s*\}\s*from\s*"\.\/metrics";/m,
    );
    expect(source).not.toMatch(/\brequire\s*\(/);
    expect(source).not.toMatch(/\bimport\s*\(/);

    const code = source
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/.*$/gm, "");

    const forbiddenSourcePatterns: readonly RegExp[] = [
      /\bnode:fs\b/,
      /\bfrom\s+["'](?:node:)?fs["']/,
      /\bwriteFile\b/,
      /\breadFile\b/,
      /\bappendFile\b/,
      /\bcreateWriteStream\b/,
      /\bnode:child_process\b/,
      /\bfetch\s*\(/,
      /\bXMLHttpRequest\b/,
      /\bWebSocket\b/,
      /\bhttp\s*\./,
      /\bhttps\s*\./,
      /\bnet\s*\./,
      /\bconsole\s*\./,
      /\bprocess\s*\./,
      /\bsetInterval\s*\(/,
      /\bsetTimeout\s*\(/,
      /\blocalStorage\b/,
      /\bsessionStorage\b/,
      /\bindexedDB\b/,
      /\bJSON\s*\./,
      /\btelemetry\b/i,
    ];
    for (const pattern of forbiddenSourcePatterns) {
      expect(code).not.toMatch(pattern);
    }
  });
});

/* -------------------------------------------------------------------------- */
/* MAMBO-4752-12-F3 — ring sink, composition, cross-domain zero-leak matrices */
/* -------------------------------------------------------------------------- */

function makeLogRecord(
  overrides: Partial<AllowlistedLogRecord> = {},
): AllowlistedLogRecord {
  return {
    ...BASE_LOG_EVENT,
    server_timestamp: FIXED_LOG_CLOCK,
    ...overrides,
  };
}

const PROHIBITED_FIXTURE_MARKER = "synthetic-prohibited-fixture-marker";

type ProhibitedFieldClass = {
  readonly prohibitedClass: string;
  readonly canonical: string;
  readonly aliases: readonly string[];
  readonly caseVariants: readonly string[];
};

/**
 * Every prohibited log-field class from the spec observability section, with
 * canonical key, alias keys, and case variants. Any key outside the exact
 * fourteen-field allowlist must drop the whole event.
 */
const PROHIBITED_FIELD_CLASS_MATRIX: readonly ProhibitedFieldClass[] = [
  {
    prohibitedClass: "raw_media",
    canonical: "raw_media",
    aliases: ["rawMedia", "media_bytes", "media_payload"],
    caseVariants: ["RAW_MEDIA", "RawMedia"],
  },
  {
    prohibitedClass: "frame_bytes",
    canonical: "frame_bytes",
    aliases: ["frameBytes", "video_frame", "frame_payload"],
    caseVariants: ["FRAME_BYTES", "FrameBytes"],
  },
  {
    prohibitedClass: "unredacted_transcript",
    canonical: "unredacted_transcript",
    aliases: ["transcript", "unredactedTranscript", "transcript_text"],
    caseVariants: ["UNREDACTED_TRANSCRIPT", "UnredactedTranscript"],
  },
  {
    prohibitedClass: "topic_text",
    canonical: "topic",
    aliases: ["topic_text", "topicText", "session_topic"],
    caseVariants: ["TOPIC", "Topic"],
  },
  {
    prohibitedClass: "report_text",
    canonical: "report_text",
    aliases: ["reportText", "report_body", "report_summary"],
    caseVariants: ["REPORT_TEXT", "ReportText"],
  },
  {
    prohibitedClass: "evidence_summary_text",
    canonical: "evidence_summary_text",
    aliases: ["evidenceSummaryText", "evidence_summary", "evidence_text"],
    caseVariants: ["EVIDENCE_SUMMARY_TEXT", "EvidenceSummaryText"],
  },
  {
    prohibitedClass: "provider_credentials",
    canonical: "provider_credentials",
    aliases: ["providerCredentials", "api_key", "apiKey"],
    caseVariants: ["PROVIDER_CREDENTIALS", "ProviderCredentials"],
  },
  {
    prohibitedClass: "signing_material",
    canonical: "signing_material",
    aliases: ["signingMaterial", "signing_key", "signingKey"],
    caseVariants: ["SIGNING_MATERIAL", "SigningMaterial"],
  },
  {
    prohibitedClass: "session_secret",
    canonical: "session_secret",
    aliases: ["sessionSecret", "session_token", "sessionToken"],
    caseVariants: ["SESSION_SECRET", "SessionSecret"],
  },
  {
    prohibitedClass: "capability_value",
    canonical: "capability",
    aliases: ["capability_value", "capabilityValue", "capability_secret"],
    caseVariants: ["CAPABILITY", "Capability"],
  },
  {
    prohibitedClass: "capability_hash",
    canonical: "capability_hash",
    aliases: ["capabilityHash", "capability_digest", "capabilityDigest"],
    caseVariants: ["CAPABILITY_HASH", "CapabilityHash"],
  },
  {
    prohibitedClass: "recovery_value",
    canonical: "recovery_value",
    aliases: ["recoveryValue", "recovery_token", "recoveryToken"],
    caseVariants: ["RECOVERY_VALUE", "RecoveryValue"],
  },
  {
    prohibitedClass: "cookie",
    canonical: "cookie",
    aliases: ["cookies", "set_cookie", "setCookie"],
    caseVariants: ["COOKIE", "Cookie"],
  },
  {
    prohibitedClass: "attestation_body",
    canonical: "attestation_body",
    aliases: ["attestationBody", "attestation_payload", "attestation"],
    caseVariants: ["ATTESTATION_BODY", "AttestationBody"],
  },
  {
    prohibitedClass: "attestation_signature",
    canonical: "attestation_signature",
    aliases: ["attestationSignature", "attestation_sig", "attestationSig"],
    caseVariants: ["ATTESTATION_SIGNATURE", "AttestationSignature"],
  },
  {
    prohibitedClass: "direct_identifier",
    canonical: "direct_identifier",
    aliases: ["directIdentifier", "email", "participant_email", "full_name"],
    caseVariants: ["DIRECT_IDENTIFIER", "DirectIdentifier"],
  },
];

type ProhibitedVariant = {
  readonly variant: string;
  readonly event: unknown;
};

function prohibitedFieldVariants(
  base: AllowlistedLogEventInput,
  fieldClass: ProhibitedFieldClass,
): ProhibitedVariant[] {
  const value = `${PROHIBITED_FIXTURE_MARKER}:${fieldClass.prohibitedClass}`;
  const variants: ProhibitedVariant[] = [];

  for (const key of [
    fieldClass.canonical,
    ...fieldClass.aliases,
    ...fieldClass.caseVariants,
  ]) {
    variants.push({
      variant: `top-level:${key}`,
      event: { ...base, [key]: value },
    });
  }

  const primaryCaseVariant = fieldClass.caseVariants[0]!;
  variants.push(
    {
      variant: `nested-allowlisted-canonical:${fieldClass.canonical}`,
      event: { ...base, outcome: { [fieldClass.canonical]: value } },
    },
    {
      variant: `nested-allowlisted-case:${primaryCaseVariant}`,
      event: { ...base, outcome: { [primaryCaseVariant]: value } },
    },
    {
      variant: `nested-allowlisted-alias:${fieldClass.aliases[0]!}`,
      event: { ...base, limit_state: { [fieldClass.aliases[0]!]: value } },
    },
    {
      variant: `nested-container:${fieldClass.canonical}`,
      event: { ...base, context: { [fieldClass.canonical]: value } },
    },
    {
      variant: `nested-deep:${fieldClass.canonical}`,
      event: {
        ...base,
        outcome: { nested: { [fieldClass.canonical]: value } },
      },
    },
  );

  return variants;
}

type CrossDomainProbe = {
  readonly label: string;
  readonly event: AllowlistedLogEventInput;
};

type CrossDomainZeroLeakMatrixEntry = {
  readonly domain: "lifecycle_or_route" | "relay" | "evaluation";
  readonly representative: AllowlistedLogEventInput;
  readonly probes: readonly CrossDomainProbe[];
};

const LIFECYCLE_PROBE_EVENT: AllowlistedLogEventInput = {
  event_name: "session.lifecycle.transition",
  session_correlation_id: "correlation-lifecycle-1",
  phase: "active",
  readiness_state: "supported",
  source_state: "active",
  limit_state: "none",
  reservation_state: "reserved",
  settlement_state: "none",
  outcome: "started",
  retry_count: 0,
};

const ROUTE_PROBE_EVENT: AllowlistedLogEventInput = {
  event_name: "readiness.blocked",
  session_correlation_id: "correlation-route-1",
  phase: "admitted",
  readiness_state: "blocked",
  source_state: "not_requested",
  outcome: "READINESS_BLOCKED",
  latency_bucket: "lt_100ms",
  redacted_failure_class: "readiness_blocked",
};

const RELAY_ACCEPTED_PROBE_EVENT: AllowlistedLogEventInput = {
  event_name: "relay_envelope_accepted",
  session_correlation_id: "correlation-relay-1",
  phase: "active",
  source_state: "active",
  limit_state: "none",
  outcome: "accepted",
  tariff_id: "tariff-synthetic-1",
  latency_bucket: "lt_250ms",
};

const RELAY_REJECTED_PROBE_EVENT: AllowlistedLogEventInput = {
  event_name: "relay_envelope_rejected",
  session_correlation_id: "correlation-relay-2",
  phase: "active",
  source_state: "active",
  outcome: "RELAY_ENVELOPE_INVALID",
  redacted_failure_class: "malformed_envelope",
};

const EVALUATION_COMPLETED_PROBE_EVENT: AllowlistedLogEventInput = {
  event_name: "evaluation.completed",
  session_correlation_id: "correlation-evaluation-1",
  phase: "report_ready",
  settlement_state: "settled",
  outcome: "success",
  tariff_id: "tariff-synthetic-1",
  latency_bucket: "lt_1s",
  retry_count: 1,
};

const EVALUATION_RETRY_PROBE_EVENT: AllowlistedLogEventInput = {
  event_name: "evaluation.retry",
  session_correlation_id: "correlation-evaluation-2",
  phase: "evaluating",
  settlement_state: "settled",
  outcome: "retry_scheduled",
  retry_count: 2,
  redacted_failure_class: "provider_timeout",
};

/**
 * `cross_domain_zero_leak_matrix` — the three observability domains with a
 * valid representative event and the probe events that must reject every
 * prohibited class (canonical, alias, case, and nested variants).
 */
const cross_domain_zero_leak_matrix: readonly CrossDomainZeroLeakMatrixEntry[] =
  [
    {
      domain: "lifecycle_or_route",
      representative: LIFECYCLE_PROBE_EVENT,
      probes: [
        { label: "lifecycle.transition", event: LIFECYCLE_PROBE_EVENT },
        { label: "route.readiness_blocked", event: ROUTE_PROBE_EVENT },
      ],
    },
    {
      domain: "relay",
      representative: RELAY_ACCEPTED_PROBE_EVENT,
      probes: [
        { label: "relay.envelope_accepted", event: RELAY_ACCEPTED_PROBE_EVENT },
        { label: "relay.envelope_rejected", event: RELAY_REJECTED_PROBE_EVENT },
      ],
    },
    {
      domain: "evaluation",
      representative: EVALUATION_COMPLETED_PROBE_EVENT,
      probes: [
        {
          label: "evaluation.completed",
          event: EVALUATION_COMPLETED_PROBE_EVENT,
        },
        { label: "evaluation.retry", event: EVALUATION_RETRY_PROBE_EVENT },
      ],
    },
  ];

const PROHIBITED_FIELD_CLASSES_SAMPLE = PROHIBITED_FIELD_CLASS_MATRIX.map(
  (fieldClass) => fieldClass.canonical,
);

describe("in-memory log sink", () => {
  it("stores records in insertion order up to capacity and evicts the oldest first", () => {
    const sink = createInMemoryLogSink({ capacity: 3 });

    expect(sink.capacity).toBe(3);
    expect(sink.size).toBe(0);
    expect(sink.records).toEqual([]);

    for (let index = 0; index < 5; index += 1) {
      sink.write(makeLogRecord({ event_name: `event-${index}` }));
    }

    expect(sink.size).toBe(3);
    expect(sink.records.map((record) => record.event_name)).toEqual([
      "event-2",
      "event-3",
      "event-4",
    ]);

    sink.write(makeLogRecord({ event_name: "event-5" }));
    expect(sink.size).toBe(3);
    expect(sink.records.map((record) => record.event_name)).toEqual([
      "event-3",
      "event-4",
      "event-5",
    ]);

    sink.clear();
    expect(sink.size).toBe(0);
    expect(sink.records).toEqual([]);

    sink.write(makeLogRecord({ event_name: "event-after-clear" }));
    expect(sink.records.map((record) => record.event_name)).toEqual([
      "event-after-clear",
    ]);
  });

  it("defaults to a bounded positive capacity and rejects invalid capacity options", () => {
    const defaultSink = createInMemoryLogSink();
    expect(Number.isSafeInteger(defaultSink.capacity)).toBe(true);
    expect(defaultSink.capacity).toBeGreaterThan(0);
    expect(createInMemoryLogSink({}).capacity).toBe(defaultSink.capacity);

    for (let index = 0; index < defaultSink.capacity + 2; index += 1) {
      defaultSink.write(makeLogRecord({ event_name: `default-${index}` }));
    }
    expect(defaultSink.size).toBe(defaultSink.capacity);
    expect(defaultSink.records[0]!.event_name).toBe("default-2");
    expect(defaultSink.records.at(-1)!.event_name).toBe(
      `default-${defaultSink.capacity + 1}`,
    );

    expect(() => createInMemoryLogSink({ capacity: 0 })).toThrow(RangeError);
    expect(() => createInMemoryLogSink({ capacity: -1 })).toThrow(RangeError);
    expect(() => createInMemoryLogSink({ capacity: 1.5 })).toThrow(TypeError);
    expect(() => createInMemoryLogSink({ capacity: Number.NaN })).toThrow(
      TypeError,
    );
    expect(() => createInMemoryLogSink({ capacity: Number.POSITIVE_INFINITY })).toThrow(
      TypeError,
    );
    expect(() =>
      createInMemoryLogSink({ capacity: "3" as unknown as number }),
    ).toThrow(TypeError);
    expect(() =>
      createInMemoryLogSink({ capacity: null as unknown as number }),
    ).toThrow(TypeError);
    expect(() =>
      createInMemoryLogSink(null as unknown as InMemoryLogSinkOptions),
    ).toThrow(TypeError);
    expect(() =>
      createInMemoryLogSink([] as unknown as InMemoryLogSinkOptions),
    ).toThrow(TypeError);
  });

  it("returns fresh copies so callers cannot mutate retained records", () => {
    const sink = createInMemoryLogSink({ capacity: 2 });
    const written = makeLogRecord({ event_name: "original" });

    sink.write(written);
    (written as { event_name: string }).event_name = "mutated-input";
    expect(sink.records[0]!.event_name).toBe("original");

    const view = sink.records as AllowlistedLogRecord[];
    expect(view).not.toBe(sink.records);
    view.push(makeLogRecord({ event_name: "injected-view" }));
    (view[0] as { event_name: string }).event_name = "mutated-view";

    expect(sink.size).toBe(1);
    expect(sink.records).toHaveLength(1);
    expect(sink.records[0]!.event_name).toBe("original");
  });

  it("stores only accepted records when wired through createObservability", () => {
    const observability = createObservability({
      sinkCapacity: 2,
      now: () => FIXED_LOG_CLOCK,
    });

    observability.logger.log(LIFECYCLE_PROBE_EVENT);
    observability.logger.log(RELAY_ACCEPTED_PROBE_EVENT);
    expect(observability.sink.size).toBe(2);
    expect(redactionRejections(observability.metrics)).toBe(0);

    for (const fieldClass of PROHIBITED_FIELD_CLASSES_SAMPLE) {
      observability.logger.log(
        asLogInput({
          ...EVALUATION_COMPLETED_PROBE_EVENT,
          [fieldClass]: `${PROHIBITED_FIXTURE_MARKER}:${fieldClass}`,
        }),
      );
    }
    expect(redactionRejections(observability.metrics)).toBe(
      PROHIBITED_FIELD_CLASSES_SAMPLE.length,
    );
    expect(observability.sink.size).toBe(2);
    expect(observability.sink.records.map((record) => record.event_name)).toEqual([
      "session.lifecycle.transition",
      "relay_envelope_accepted",
    ]);

    observability.logger.log(EVALUATION_COMPLETED_PROBE_EVENT);
    expect(observability.sink.size).toBe(2);
    expect(observability.sink.records.map((record) => record.event_name)).toEqual([
      "relay_envelope_accepted",
      "evaluation.completed",
    ]);
    expect(JSON.stringify(observability.sink.records)).not.toContain(
      PROHIBITED_FIXTURE_MARKER,
    );
  });
});

describe("observability composition", () => {
  it("returns isolated wired logger, metrics registry, and bounded sink instances", () => {
    const first = createObservability({
      sinkCapacity: 2,
      now: () => FIXED_LOG_CLOCK,
    });
    const second = createObservability({
      sinkCapacity: 2,
      now: () => FIXED_LOG_CLOCK,
    });

    expectTypeOf(first).toEqualTypeOf<Observability>();
    expectTypeOf(first.logger).toEqualTypeOf<Logger>();
    expectTypeOf(first.metrics).toEqualTypeOf<MetricsRegistry>();
    expectTypeOf(first.sink).toEqualTypeOf<InMemoryLogSink>();

    expect(first).not.toBe(second);
    expect(first.logger).not.toBe(second.logger);
    expect(first.metrics).not.toBe(second.metrics);
    expect(first.sink).not.toBe(second.sink);
    expect(first.sink.capacity).toBe(2);

    first.logger.log(LIFECYCLE_PROBE_EVENT);
    expect(first.sink.size).toBe(1);
    expect(second.sink.size).toBe(0);
    expect(redactionRejections(first.metrics)).toBe(0);
    expect(redactionRejections(second.metrics)).toBe(0);

    first.logger.log(
      asLogInput({ ...LIFECYCLE_PROBE_EVENT, cookie: "synthetic-cookie" }),
    );
    expect(first.sink.size).toBe(1);
    expect(redactionRejections(first.metrics)).toBe(1);
    expect(redactionRejections(second.metrics)).toBe(0);

    second.logger.log(
      asLogInput({ ...RELAY_ACCEPTED_PROBE_EVENT, topic: "synthetic-topic" }),
    );
    expect(second.sink.size).toBe(0);
    expect(redactionRejections(second.metrics)).toBe(1);
    expect(redactionRejections(first.metrics)).toBe(1);
  });

  it("wires the composed logger to the returned registry and sink with no metric mutation on acceptance", () => {
    const observability = createObservability({ now: () => FIXED_LOG_CLOCK });

    observability.logger.log(ROUTE_PROBE_EVENT);
    observability.logger.log(EVALUATION_RETRY_PROBE_EVENT);

    expect(observability.sink.records).toEqual([
      { ...ROUTE_PROBE_EVENT, server_timestamp: FIXED_LOG_CLOCK },
      { ...EVALUATION_RETRY_PROBE_EVENT, server_timestamp: FIXED_LOG_CLOCK },
    ]);
    expect(observability.metrics.snapshot()).toEqual(
      createMetricsRegistry().snapshot(),
    );

    observability.logger.log(
      asLogInput({ ...ROUTE_PROBE_EVENT, direct_identifier: "synthetic-id" }),
    );

    expect(observability.sink.records).toHaveLength(2);
    const snapshot = observability.metrics.snapshot();
    expect(
      snapshot.metrics
        .filter((metric) => metric.series.length > 0)
        .map((metric) => metric.name),
    ).toEqual(["redaction_rejections_total"]);
    expect(scalarSeries(snapshot, "redaction_rejections_total")).toEqual([
      { labels: {}, value: 1 },
    ]);
  });

  it("validates composition options and surfaces invalid clock options", () => {
    expect(() =>
      createObservability(null as unknown as ObservabilityOptions),
    ).toThrow(TypeError);
    expect(() =>
      createObservability([] as unknown as ObservabilityOptions),
    ).toThrow(TypeError);
    expect(() =>
      createObservability({ sinkCapacity: 0 }),
    ).toThrow(RangeError);
    expect(() =>
      createObservability({
        now: "not-a-function" as unknown as () => string,
      }),
    ).toThrow(TypeError);

    const defaultComposed = createObservability();
    expect(defaultComposed.sink.capacity).toBeGreaterThan(0);
    expect(() => defaultComposed.logger.log(ROUTE_PROBE_EVENT)).not.toThrow();
    expect(defaultComposed.sink.records).toHaveLength(1);
    expect(defaultComposed.sink.records[0]!.server_timestamp).toMatch(
      /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/,
    );
    expect(redactionRejections(defaultComposed.metrics)).toBe(0);
  });

  it("contains sink failures without throwing, counting a redaction, or mutating metrics", () => {
    const metrics = createMetricsRegistry();
    const before = metrics.snapshot();
    let writeCalls = 0;
    const logger = createLogger({
      sink: {
        write: () => {
          writeCalls += 1;
          throw new Error("synthetic sink failure");
        },
      },
      metrics,
      now: () => FIXED_LOG_CLOCK,
    });

    expect(() => logger.log(LIFECYCLE_PROBE_EVENT)).not.toThrow();
    expect(() => logger.log(EVALUATION_COMPLETED_PROBE_EVENT)).not.toThrow();
    expect(() => logger.log(RELAY_REJECTED_PROBE_EVENT)).not.toThrow();

    expect(writeCalls).toBe(3);
    expect(redactionRejections(metrics)).toBe(0);
    expect(metrics.snapshot()).toEqual(before);
  });

  it("keeps the dependency direction one-way: metrics.ts never imports logger.ts", () => {
    const metricsSource = readFileSync(resolve(HERE, "metrics.ts"), "utf8");
    const metricsSpecifiers = [
      ...metricsSource.matchAll(/\bfrom\s+["']([^"']+)["']/g),
    ].map((match) => match[1]);
    expect(metricsSpecifiers).toEqual(["../contracts"]);
    expect(metricsSource).not.toMatch(/\brequire\s*\(/);
    expect(metricsSource).not.toMatch(/\bimport\s*\(/);

    const metricsCode = metricsSource
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/\/\/.*$/gm, "");
    expect(metricsCode).not.toMatch(/["'][^"']*logger[^"']*["']/);
    expect(metricsCode).not.toMatch(/\bcreateLogger\b/);
    expect(metricsCode).not.toMatch(/\bcreateInMemoryLogSink\b/);
    expect(metricsCode).not.toMatch(/\bcreateObservability\b/);

    const loggerSource = readFileSync(resolve(HERE, "logger.ts"), "utf8");
    expect(loggerSource).toMatch(
      /^\s*import\s*\{\s*createMetricsRegistry\s*\}\s*from\s*"\.\/metrics";/m,
    );
    expect(loggerSource).not.toMatch(/from\s+["']\.\/logger["']/);
  });
});

const LEGAL_LABELED_METRIC_CALLS: readonly {
  readonly name: MetricName;
  readonly labels: AllowlistedMetricLabels;
}[] = [
  { name: "readiness_blocks_total", labels: { reason: "REVOKED" } },
  { name: "cutoffs_total", labels: { trigger: "time" } },
  { name: "cutoffs_total", labels: { trigger: "spend" } },
  {
    name: "stale_acquisition_disposals_total",
    labels: { cause: "generation_stale" },
  },
  { name: "recovery_outcomes_total", labels: { outcome: "AUTH_INVALID" } },
  { name: "relay_terminations_total", labels: { cause: "generation_stale" } },
  { name: "evaluation_retries_total", labels: { result: "exhausted" } },
  { name: "invalid_evidence_total", labels: { reason: "cross_session" } },
  { name: "retention_expiries_total", labels: { class: "evidence" } },
];

describe("labeled metrics vocabulary enforcement", () => {
  it("exercises every labeled metric with vocabulary-legal label values", () => {
    const covered = new Set(
      LEGAL_LABELED_METRIC_CALLS.map((entry) => entry.name as string),
    );
    expect([...covered].sort()).toEqual([...LABELED_COUNTER_NAMES].sort());

    for (const entry of LEGAL_LABELED_METRIC_CALLS) {
      const registry = createObservability().metrics;
      unsafe(registry).increment(entry.name, entry.labels);

      const snapshot = registry.snapshot();
      expect(scalarSeries(snapshot, entry.name)).toEqual([
        { labels: entry.labels, value: 1 },
      ]);
      for (const metric of snapshot.metrics) {
        if (metric.name === entry.name) {
          continue;
        }
        expect(metric.series).toEqual([]);
      }
    }
  });

  it("rejects illegal label keys, values, and containers without mutating registry state", () => {
    const allowlistedLabelKeys = [
      "reason",
      "trigger",
      "cause",
      "outcome",
      "result",
      "class",
    ] as const;

    for (const entry of LEGAL_LABELED_METRIC_CALLS) {
      const registry = seededRegistry();
      const labelKey = Object.keys(entry.labels)[0]!;
      const otherKey =
        allowlistedLabelKeys.find((key) => key !== labelKey) ?? "reason";

      expectRejectedWithoutMutation(
        registry,
        () => unsafe(registry).increment(entry.name),
        "MISSING_METRIC_LABEL",
      );
      expectRejectedWithoutMutation(
        registry,
        () =>
          unsafe(registry).increment(entry.name, {
            ...entry.labels,
            [otherKey]: "synthetic-extra",
          }),
        "EXTRA_METRIC_LABEL",
      );
      expectRejectedWithoutMutation(
        registry,
        () =>
          unsafe(registry).increment(entry.name, {
            ...entry.labels,
            [Symbol("label")]: "synthetic-symbol",
          }),
        "EXTRA_METRIC_LABEL",
      );
      expectRejectedWithoutMutation(
        registry,
        () =>
          unsafe(registry).increment(entry.name, {
            ...entry.labels,
            [labelKey]: "",
          }),
        "INVALID_METRIC_LABEL_VALUE",
      );
      expectRejectedWithoutMutation(
        registry,
        () =>
          unsafe(registry).increment(entry.name, {
            ...entry.labels,
            [labelKey]: "   ",
          }),
        "INVALID_METRIC_LABEL_VALUE",
      );
      expectRejectedWithoutMutation(
        registry,
        () =>
          unsafe(registry).increment(entry.name, {
            ...entry.labels,
            [labelKey]: 42,
          }),
        "INVALID_METRIC_LABEL_VALUE",
      );
      expectRejectedWithoutMutation(
        registry,
        () => unsafe(registry).increment(entry.name, null),
        "INVALID_METRIC_LABELS",
      );
      expectRejectedWithoutMutation(
        registry,
        () => unsafe(registry).increment(entry.name, []),
        "INVALID_METRIC_LABELS",
      );

      if (entry.name === "cutoffs_total") {
        expectRejectedWithoutMutation(
          registry,
          () =>
            unsafe(registry).increment(entry.name, { trigger: "budget" }),
          "INVALID_METRIC_LABEL_VALUE",
        );
        expectRejectedWithoutMutation(
          registry,
          () =>
            unsafe(registry).increment(entry.name, { trigger: "TIME" }),
          "INVALID_METRIC_LABEL_VALUE",
        );
      }
    }
  });
});

describe("cross_domain_zero_leak_matrix", () => {
  it("covers the lifecycle-or-route, relay, and evaluation domains", () => {
    expect(cross_domain_zero_leak_matrix.map((entry) => entry.domain)).toEqual([
      "lifecycle_or_route",
      "relay",
      "evaluation",
    ]);
    for (const entry of cross_domain_zero_leak_matrix) {
      expect(entry.probes.length).toBeGreaterThan(0);
      for (const probe of entry.probes) {
        expect(probe.event.event_name.length).toBeGreaterThan(0);
      }
    }
  });

  it("drops every prohibited class variant per domain with zero sink records and exactly one rejection per event", () => {
    let totalDropped = 0;

    for (const domainEntry of cross_domain_zero_leak_matrix) {
      for (const probe of domainEntry.probes) {
        const observability = createObservability({
          sinkCapacity: 8,
          now: () => FIXED_LOG_CLOCK,
        });
        let expectedRejections = 0;

        for (const fieldClass of PROHIBITED_FIELD_CLASS_MATRIX) {
          const variants = prohibitedFieldVariants(probe.event, fieldClass);
          expect(variants.length).toBeGreaterThan(5);

          for (const variant of variants) {
            const payloadSnapshot = JSON.stringify(variant.event);
            expect(() =>
              observability.logger.log(asLogInput(variant.event)),
            ).not.toThrow();

            expectedRejections += 1;
            totalDropped += 1;

            expect(observability.sink.records).toEqual([]);
            expect(observability.sink.size).toBe(0);
            expect(redactionRejections(observability.metrics)).toBe(
              expectedRejections,
            );
            expect(JSON.stringify(variant.event)).toBe(payloadSnapshot);
          }
        }

        const snapshot = observability.metrics.snapshot();
        expect(
          snapshot.metrics
            .filter((metric) => metric.series.length > 0)
            .map((metric) => metric.name),
        ).toEqual(["redaction_rejections_total"]);
        expect(scalarSeries(snapshot, "redaction_rejections_total")).toEqual([
          { labels: {}, value: expectedRejections },
        ]);
      }
    }

    expect(totalDropped).toBeGreaterThanOrEqual(
      cross_domain_zero_leak_matrix.length *
        PROHIBITED_FIELD_CLASS_MATRIX.length,
    );
  });

  it("emits only allowlisted fields for valid representative events in every domain and serializes cleanly", () => {
    const allowlisted = new Set<string>(ALLOWLISTED_LOG_FIELDS);

    for (const domainEntry of cross_domain_zero_leak_matrix) {
      const observability = createObservability({
        sinkCapacity: 4,
        now: () => FIXED_LOG_CLOCK,
      });
      const input: Record<string, unknown> = {
        ...domainEntry.representative,
      };

      observability.logger.log(asLogInput(input));

      expect(redactionRejections(observability.metrics)).toBe(0);
      expect(observability.sink.size).toBe(1);
      const records = observability.sink.records;
      expect(records).toHaveLength(1);
      const record = records[0]!;

      expect(record).toEqual({
        ...domainEntry.representative,
        server_timestamp: FIXED_LOG_CLOCK,
      });
      expect(Object.getPrototypeOf(record)).toBe(Object.prototype);

      const keys = Object.keys(record);
      expect(keys.length).toBeGreaterThanOrEqual(2);
      for (const key of keys) {
        expect(allowlisted.has(key)).toBe(true);
      }
      for (const value of Object.values(record)) {
        expect(["string", "number"]).toContain(typeof value);
        if (typeof value === "string") {
          expect(value.trim().length).toBeGreaterThan(0);
        }
      }

      const serialized = JSON.stringify(record);
      expect(serialized).not.toContain(PROHIBITED_FIXTURE_MARKER);
      expect(serialized).not.toContain("[object Object]");
      expect(serialized).not.toContain("undefined");
      for (const fieldClass of PROHIBITED_FIELD_CLASS_MATRIX) {
        expect(serialized).not.toContain(fieldClass.canonical);
      }
      const roundTripped: unknown = JSON.parse(serialized);
      expect(roundTripped).toEqual(record);
      expect(Object.keys(roundTripped as Record<string, unknown>).sort()).toEqual(
        [...keys].sort(),
      );

      input.event_name = "mutated-after-log";
      expect(observability.sink.records[0]!.event_name).toBe(
        domainEntry.representative.event_name,
      );
      expect(observability.metrics.snapshot()).toEqual(
        createMetricsRegistry().snapshot(),
      );
    }
  });

  it("serializes a minimal accepted event without placeholder or absent optional fields", () => {
    const observability = createObservability({ now: () => FIXED_LOG_CLOCK });
    observability.logger.log({ event_name: "session.minimal" });

    const record = observability.sink.records[0]!;
    expect(record).toEqual({
      event_name: "session.minimal",
      server_timestamp: FIXED_LOG_CLOCK,
    });
    expect(Object.keys(record)).toEqual(["event_name", "server_timestamp"]);
    expect(JSON.parse(JSON.stringify(record))).toEqual(record);
    expect(JSON.stringify(record)).not.toContain("null");
    expect(JSON.stringify(record)).not.toContain("undefined");
  });

  it("keeps rejected fixture payloads out of sink records when accepted and rejected events interleave", () => {
    const observability = createObservability({
      sinkCapacity: 3,
      now: () => FIXED_LOG_CLOCK,
    });

    observability.logger.log(
      asLogInput({
        ...LIFECYCLE_PROBE_EVENT,
        cookie: `${PROHIBITED_FIXTURE_MARKER}:cookie`,
      }),
    );
    observability.logger.log(LIFECYCLE_PROBE_EVENT);
    observability.logger.log(
      asLogInput({
        ...RELAY_ACCEPTED_PROBE_EVENT,
        raw_media: `${PROHIBITED_FIXTURE_MARKER}:raw_media`,
      }),
    );
    observability.logger.log(EVALUATION_COMPLETED_PROBE_EVENT);

    expect(redactionRejections(observability.metrics)).toBe(2);
    expect(observability.sink.size).toBe(2);
    expect(observability.sink.records.map((record) => record.event_name)).toEqual([
      "session.lifecycle.transition",
      "evaluation.completed",
    ]);
    expect(JSON.stringify(observability.sink.records)).not.toContain(
      PROHIBITED_FIXTURE_MARKER,
    );
  });
});
