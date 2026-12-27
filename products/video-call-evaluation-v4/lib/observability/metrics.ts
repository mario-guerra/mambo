/**
 * Typed in-process metrics registry — component C11 (MAMBO-4752-12-F1).
 *
 * VERIFIED-FACTS (read directly from the pinned-base tree before this module
 * was written; every citation is `path:line` in this repository):
 *
 * 1. Shared metric vocabulary:
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:279-292`
 *      declares the closed `MetricName` union with exactly the 13 required
 *      metric names.
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:294`
 *      declares `MetricUnit = "count" | "seconds"`.
 *    - `products/video-call-evaluation-v4/lib/contracts/index.ts:296-303`
 *      declares `AllowlistedMetricLabels` with the six allowlisted label keys
 *      (`reason`, `trigger: "time" | "spend"`, `cause`, `outcome`, `result`,
 *      `class`).
 *    - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:526-542`
 *      fixes each metric's kind and label domain: eleven counters, one gauge
 *      (`active_sessions_gauge`), and one histogram
 *      (`settlement_latency_seconds`, seconds).
 *    - The shared vocabulary is present, internally consistent, and no
 *      verification take files a contradiction against it; this module
 *      consumes `MetricName`, `MetricUnit`, and `AllowlistedMetricLabels`
 *      verbatim and never redefines a shared name, unit, or label key.
 * 2. Registered product checks:
 *    - `config/test-commands.v2.toml:114-128` registers install, build, test,
 *      and lint for `products/video-call-evaluation-v4`.
 *    - `products/video-call-evaluation-v4/package.json:13-14` maps
 *      `test = vitest run` and `lint = eslint . --max-warnings=0 && tsc --noEmit`.
 *    - `products/video-call-evaluation-v4/vitest.config.ts:24-29` already
 *      collects `lib/**\/*.test.{ts,tsx}`.
 * 3. Lock status:
 *    - `.lockedfiles:5-18` protects no path under
 *      `products/video-call-evaluation-v4/lib/observability/` or
 *      `products/video-call-evaluation-v4/docs/reports/`. No locked file is
 *      created, modified, or deleted by this ticket.
 *
 * Design: an in-process registry of counters, one gauge, and one histogram.
 * All state is process-local memory; there is no filesystem persistence, no
 * network client, no external telemetry vendor, no console output, and no
 * ambient clock. Every rejected operation throws a typed
 * `MetricsRegistryError` before any state mutation. `snapshot()` returns deep
 * copies so callers can never mutate live registry internals.
 */

import type {
  AllowlistedMetricLabels,
  MetricName,
  MetricUnit,
} from "../contracts";

/** The three metric kinds fixed by the spec observability table. */
export type MetricKind = "counter" | "gauge" | "histogram";

/** The single registered gauge name from the shared vocabulary. */
export type GaugeMetricName = "active_sessions_gauge";

/** The single registered histogram name from the shared vocabulary. */
export type HistogramMetricName = "settlement_latency_seconds";

/**
 * The eleven registered counter names, derived from the shared `MetricName`
 * union rather than duplicated here.
 */
export type CounterMetricName = Exclude<
  MetricName,
  GaugeMetricName | HistogramMetricName
>;

/** Allowlisted label keys, derived from the shared vocabulary. */
export type MetricLabelKey = keyof AllowlistedMetricLabels;

/**
 * One label domain attached to a registered metric. `allowedValues === null`
 * means any non-empty string; an explicit array constrains the value to that
 * closed set (the spec fixes `trigger` to `time | spend`).
 */
export type MetricLabelDomain = {
  readonly key: MetricLabelKey;
  readonly allowedValues: readonly string[] | null;
};

type CountUnit = Extract<MetricUnit, "count">;
type SecondsUnit = Extract<MetricUnit, "seconds">;

/** Required label object for one vocabulary label key. */
type RequiredLabel<K extends MetricLabelKey> = {
  readonly [P in K]: NonNullable<AllowlistedMetricLabels[P]>;
};

/** No metric in the shared vocabulary takes more than zero or one label. */
export type NoMetricLabels = Readonly<Record<string, never>>;

/**
 * Compile-time label domains per metric name, constrained by the shared
 * `AllowlistedMetricLabels` value types. The runtime registry still validates
 * every call (including untyped JavaScript callers) so missing, extra, and
 * invalid label values are rejected without mutating state.
 */
export type MetricLabelsByName = {
  readonly readiness_blocks_total: RequiredLabel<"reason">;
  readonly capture_before_readiness_rejections_total: NoMetricLabels;
  readonly active_sessions_gauge: NoMetricLabels;
  readonly cutoffs_total: RequiredLabel<"trigger">;
  readonly stale_acquisition_disposals_total: RequiredLabel<"cause">;
  readonly stuck_reservations_total: NoMetricLabels;
  readonly settlement_latency_seconds: NoMetricLabels;
  readonly recovery_outcomes_total: RequiredLabel<"outcome">;
  readonly relay_terminations_total: RequiredLabel<"cause">;
  readonly evaluation_retries_total: RequiredLabel<"result">;
  readonly invalid_evidence_total: RequiredLabel<"reason">;
  readonly redaction_rejections_total: NoMetricLabels;
  readonly retention_expiries_total: RequiredLabel<"class">;
};

export type CounterSeriesSnapshot = {
  readonly labels: AllowlistedMetricLabels;
  readonly value: number;
};

export type GaugeSeriesSnapshot = {
  readonly labels: AllowlistedMetricLabels;
  readonly value: number;
};

export type HistogramSeriesSnapshot = {
  readonly labels: AllowlistedMetricLabels;
  readonly count: number;
  readonly sumSeconds: number;
  readonly observations: readonly number[];
};

export type CounterMetricSnapshot = {
  readonly name: CounterMetricName;
  readonly kind: "counter";
  readonly unit: CountUnit;
  readonly labels: readonly MetricLabelDomain[];
  readonly series: readonly CounterSeriesSnapshot[];
};

export type GaugeMetricSnapshot = {
  readonly name: GaugeMetricName;
  readonly kind: "gauge";
  readonly unit: CountUnit;
  readonly labels: readonly MetricLabelDomain[];
  readonly series: readonly GaugeSeriesSnapshot[];
};

export type HistogramMetricSnapshot = {
  readonly name: HistogramMetricName;
  readonly kind: "histogram";
  readonly unit: SecondsUnit;
  readonly labels: readonly MetricLabelDomain[];
  readonly series: readonly HistogramSeriesSnapshot[];
};

export type MetricSnapshot =
  | CounterMetricSnapshot
  | GaugeMetricSnapshot
  | HistogramMetricSnapshot;

/**
 * Deep-copied snapshot of every registered metric: its definition (name,
 * kind, unit, label domains) and all observed series. Contains plain data
 * only — no persistence handles and no external telemetry references.
 */
export type MetricsSnapshot = {
  readonly metrics: readonly MetricSnapshot[];
};

/**
 * Typed in-process metrics registry. Operations are constrained by kind at
 * compile time and re-validated at runtime; every rejection throws a
 * `MetricsRegistryError` and leaves registry state unchanged.
 */
export type MetricsRegistry = {
  increment<N extends CounterMetricName>(
    name: N,
    labels?: MetricLabelsByName[N],
  ): void;
  setGauge(
    name: GaugeMetricName,
    value: number,
    labels?: MetricLabelsByName[GaugeMetricName],
  ): void;
  observeSeconds(
    name: HistogramMetricName,
    seconds: number,
    labels?: MetricLabelsByName[HistogramMetricName],
  ): void;
  snapshot(): MetricsSnapshot;
};

/** Closed rejection-code vocabulary for registry input validation. */
export const METRICS_REGISTRY_ERROR_CODES = Object.freeze([
  "UNKNOWN_METRIC",
  "WRONG_METRIC_KIND",
  "MISSING_METRIC_LABEL",
  "EXTRA_METRIC_LABEL",
  "INVALID_METRIC_LABELS",
  "INVALID_METRIC_LABEL_VALUE",
  "INVALID_GAUGE_VALUE",
  "INVALID_HISTOGRAM_VALUE",
] as const);

export type MetricsRegistryErrorCode =
  (typeof METRICS_REGISTRY_ERROR_CODES)[number];

/** Typed metrics-registry rejection carrying one stable taxonomy code. */
export class MetricsRegistryError extends Error {
  readonly code: MetricsRegistryErrorCode;

  constructor(code: MetricsRegistryErrorCode, message?: string) {
    super(message ?? `metrics registry rejected: ${code}`);
    this.name = "MetricsRegistryError";
    this.code = code;
  }
}

/** Type guard for `MetricsRegistryError`. */
export function isMetricsRegistryError(
  value: unknown,
): value is MetricsRegistryError {
  return value instanceof MetricsRegistryError;
}

type MetricDefinitionBase = {
  readonly labels: readonly MetricLabelDomain[];
};

type CounterMetricDefinition = MetricDefinitionBase & {
  readonly name: CounterMetricName;
  readonly kind: "counter";
  readonly unit: CountUnit;
};

type GaugeMetricDefinition = MetricDefinitionBase & {
  readonly name: GaugeMetricName;
  readonly kind: "gauge";
  readonly unit: CountUnit;
};

type HistogramMetricDefinition = MetricDefinitionBase & {
  readonly name: HistogramMetricName;
  readonly kind: "histogram";
  readonly unit: SecondsUnit;
};

type MetricDefinition =
  | CounterMetricDefinition
  | GaugeMetricDefinition
  | HistogramMetricDefinition;

type DefinitionOfKind<K extends MetricKind> = Extract<
  MetricDefinition,
  { readonly kind: K }
>;

const TRIGGER_LABEL_VALUES: readonly NonNullable<
  AllowlistedMetricLabels["trigger"]
>[] = Object.freeze(["time", "spend"]);

const NO_LABELS: readonly MetricLabelDomain[] = Object.freeze([]);

/**
 * The exactly-13 required observability metrics, in spec table order
 * (`spec.md:530-542`), with names, kinds, units, and label domains derived
 * from the verified shared vocabulary.
 */
const METRIC_DEFINITIONS: readonly MetricDefinition[] = Object.freeze([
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
    labels: NO_LABELS,
  },
  {
    name: "active_sessions_gauge",
    kind: "gauge",
    unit: "count",
    labels: NO_LABELS,
  },
  {
    name: "cutoffs_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "trigger", allowedValues: TRIGGER_LABEL_VALUES }],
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
    labels: NO_LABELS,
  },
  {
    name: "settlement_latency_seconds",
    kind: "histogram",
    unit: "seconds",
    labels: NO_LABELS,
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
    labels: NO_LABELS,
  },
  {
    name: "retention_expiries_total",
    kind: "counter",
    unit: "count",
    labels: [{ key: "class", allowedValues: null }],
  },
]);

const DEFINITIONS_BY_NAME: ReadonlyMap<string, MetricDefinition> = new Map(
  METRIC_DEFINITIONS.map((definition) => [definition.name, definition]),
);

type NormalizedLabels = {
  readonly key: string;
  readonly labels: AllowlistedMetricLabels;
};

type CounterSeriesState = {
  readonly key: string;
  readonly labels: AllowlistedMetricLabels;
  value: number;
};

type GaugeSeriesState = {
  readonly key: string;
  readonly labels: AllowlistedMetricLabels;
  value: number;
};

type HistogramSeriesState = {
  readonly key: string;
  readonly labels: AllowlistedMetricLabels;
  count: number;
  sumSeconds: number;
  readonly observations: number[];
};

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function requireDefinition<K extends MetricKind>(
  name: unknown,
  expectedKind: K,
): DefinitionOfKind<K> {
  const definition =
    typeof name === "string" ? DEFINITIONS_BY_NAME.get(name) : undefined;
  if (definition === undefined) {
    throw new MetricsRegistryError("UNKNOWN_METRIC", "unknown metric name");
  }
  if (definition.kind !== expectedKind) {
    throw new MetricsRegistryError(
      "WRONG_METRIC_KIND",
      `metric ${definition.name} is a ${definition.kind}, not a ${expectedKind}`,
    );
  }
  return definition as DefinitionOfKind<K>;
}

function normalizeLabels(
  definition: MetricDefinition,
  labels: unknown,
): NormalizedLabels {
  const domains = definition.labels;

  if (labels === undefined) {
    if (domains.length > 0) {
      throw new MetricsRegistryError(
        "MISSING_METRIC_LABEL",
        `metric ${definition.name} requires label ${domains[0]!.key}`,
      );
    }
    return { key: "", labels: {} };
  }

  if (!isPlainRecord(labels)) {
    throw new MetricsRegistryError(
      "INVALID_METRIC_LABELS",
      `metric ${definition.name} labels must be a plain object`,
    );
  }

  const allowedKeys = new Set<string>(domains.map((domain) => domain.key));
  const ownKeys = Object.getOwnPropertyNames(labels);
  const hasSymbolKeys = Object.getOwnPropertySymbols(labels).length > 0;
  if (hasSymbolKeys || ownKeys.some((key) => !allowedKeys.has(key))) {
    throw new MetricsRegistryError(
      "EXTRA_METRIC_LABEL",
      `metric ${definition.name} does not accept the supplied label`,
    );
  }

  for (const domain of domains) {
    if (!Object.prototype.hasOwnProperty.call(labels, domain.key)) {
      throw new MetricsRegistryError(
        "MISSING_METRIC_LABEL",
        `metric ${definition.name} requires label ${domain.key}`,
      );
    }
  }

  const normalized: Record<string, string> = {};
  for (const domain of domains) {
    const raw = labels[domain.key];
    if (typeof raw !== "string" || raw.trim().length === 0) {
      throw new MetricsRegistryError(
        "INVALID_METRIC_LABEL_VALUE",
        `metric ${definition.name} label ${domain.key} must be a non-empty string`,
      );
    }
    if (domain.allowedValues !== null && !domain.allowedValues.includes(raw)) {
      throw new MetricsRegistryError(
        "INVALID_METRIC_LABEL_VALUE",
        `metric ${definition.name} label ${domain.key} must be one of ${domain.allowedValues.join(", ")}`,
      );
    }
    normalized[domain.key] = raw;
  }

  const key =
    domains.length === 0
      ? ""
      : JSON.stringify(domains.map((domain) => [domain.key, normalized[domain.key]]));
  return { key, labels: normalized as AllowlistedMetricLabels };
}

function cloneLabelDomains(
  domains: readonly MetricLabelDomain[],
): readonly MetricLabelDomain[] {
  return domains.map((domain) => ({
    key: domain.key,
    allowedValues:
      domain.allowedValues === null ? null : [...domain.allowedValues],
  }));
}

function sortedSeriesStates<S extends { readonly key: string }>(
  series: Map<string, S> | undefined,
): S[] {
  if (series === undefined) {
    return [];
  }
  return [...series.values()].sort((left, right) =>
    left.key < right.key ? -1 : left.key > right.key ? 1 : 0,
  );
}

function snapshotCounterSeries(
  series: Map<string, CounterSeriesState> | undefined,
): readonly CounterSeriesSnapshot[] {
  return sortedSeriesStates(series).map((state) => ({
    labels: { ...state.labels },
    value: state.value,
  }));
}

function snapshotGaugeSeries(
  series: Map<string, GaugeSeriesState> | undefined,
): readonly GaugeSeriesSnapshot[] {
  return sortedSeriesStates(series).map((state) => ({
    labels: { ...state.labels },
    value: state.value,
  }));
}

function snapshotHistogramSeries(
  series: Map<string, HistogramSeriesState> | undefined,
): readonly HistogramSeriesSnapshot[] {
  return sortedSeriesStates(series).map((state) => ({
    labels: { ...state.labels },
    count: state.count,
    sumSeconds: state.sumSeconds,
    observations: [...state.observations],
  }));
}

/**
 * Create an empty in-process metrics registry with exactly the 13 required
 * observability metrics registered from the verified shared vocabulary.
 */
export function createMetricsRegistry(): MetricsRegistry {
  const counters = new Map<
    CounterMetricName,
    Map<string, CounterSeriesState>
  >();
  const gauges = new Map<GaugeMetricName, Map<string, GaugeSeriesState>>();
  const histograms = new Map<
    HistogramMetricName,
    Map<string, HistogramSeriesState>
  >();

  function increment<N extends CounterMetricName>(
    name: N,
    labels?: MetricLabelsByName[N],
  ): void {
    const definition = requireDefinition(name, "counter");
    const normalized = normalizeLabels(definition, labels);
    let series = counters.get(definition.name);
    if (series === undefined) {
      series = new Map<string, CounterSeriesState>();
      counters.set(definition.name, series);
    }
    const existing = series.get(normalized.key);
    if (existing === undefined) {
      series.set(normalized.key, {
        key: normalized.key,
        labels: normalized.labels,
        value: 1,
      });
    } else {
      existing.value += 1;
    }
  }

  function setGauge(
    name: GaugeMetricName,
    value: number,
    labels?: MetricLabelsByName[GaugeMetricName],
  ): void {
    const definition = requireDefinition(name, "gauge");
    if (
      typeof value !== "number" ||
      !Number.isSafeInteger(value) ||
      value < 0
    ) {
      throw new MetricsRegistryError(
        "INVALID_GAUGE_VALUE",
        `metric ${definition.name} requires a non-negative safe integer value`,
      );
    }
    const normalized = normalizeLabels(definition, labels);
    let series = gauges.get(definition.name);
    if (series === undefined) {
      series = new Map<string, GaugeSeriesState>();
      gauges.set(definition.name, series);
    }
    series.set(normalized.key, {
      key: normalized.key,
      labels: normalized.labels,
      value,
    });
  }

  function observeSeconds(
    name: HistogramMetricName,
    seconds: number,
    labels?: MetricLabelsByName[HistogramMetricName],
  ): void {
    const definition = requireDefinition(name, "histogram");
    if (
      typeof seconds !== "number" ||
      !Number.isFinite(seconds) ||
      seconds < 0
    ) {
      throw new MetricsRegistryError(
        "INVALID_HISTOGRAM_VALUE",
        `metric ${definition.name} requires a finite non-negative seconds observation`,
      );
    }
    const normalized = normalizeLabels(definition, labels);
    let series = histograms.get(definition.name);
    if (series === undefined) {
      series = new Map<string, HistogramSeriesState>();
      histograms.set(definition.name, series);
    }
    const existing = series.get(normalized.key);
    if (existing === undefined) {
      series.set(normalized.key, {
        key: normalized.key,
        labels: normalized.labels,
        count: 1,
        sumSeconds: seconds,
        observations: [seconds],
      });
    } else {
      existing.count += 1;
      existing.sumSeconds += seconds;
      existing.observations.push(seconds);
    }
  }

  function snapshot(): MetricsSnapshot {
    const metrics: MetricSnapshot[] = [];
    for (const definition of METRIC_DEFINITIONS) {
      if (definition.kind === "counter") {
        metrics.push({
          name: definition.name,
          kind: "counter",
          unit: definition.unit,
          labels: cloneLabelDomains(definition.labels),
          series: snapshotCounterSeries(counters.get(definition.name)),
        });
      } else if (definition.kind === "gauge") {
        metrics.push({
          name: definition.name,
          kind: "gauge",
          unit: definition.unit,
          labels: cloneLabelDomains(definition.labels),
          series: snapshotGaugeSeries(gauges.get(definition.name)),
        });
      } else {
        metrics.push({
          name: definition.name,
          kind: "histogram",
          unit: definition.unit,
          labels: cloneLabelDomains(definition.labels),
          series: snapshotHistogramSeries(histograms.get(definition.name)),
        });
      }
    }
    return { metrics };
  }

  return { increment, setGauge, observeSeconds, snapshot };
}
