/**
 * Closed-set product metrics sink (MAMBO-57569-04-C1OBSERVABILITY).
 *
 * Implements the `Metrics` seam from `lib/contracts/index.ts`:
 * `record(name: MetricName, value: number): void`. The contract
 * `METRIC_NAMES` tuple is the compile-time and runtime closed metric set:
 * an unknown name or an invalid value fails closed with an
 * `ObservabilityError` before any sink state changes.
 *
 * All state is process-local memory in emission order; `snapshot()` returns a
 * deep copy whose `totals` keys follow the contract `METRIC_NAMES` order and
 * whose `samples` are in insertion order, so repeated runs from fixed
 * fixtures produce identical snapshots.
 */

import { METRIC_NAMES } from "../contracts";
import type { MetricName, Metrics } from "../contracts";
import { ObservabilityError } from "./errors";

const METRIC_NAME_SET: ReadonlySet<string> = new Set<string>(METRIC_NAMES);

/** One accepted metric emission. */
export interface MetricSample {
  readonly name: MetricName;
  readonly value: number;
}

/**
 * Deep-copied snapshot of the metrics sink. `totals` carries the accumulated
 * value of every name in the closed metric set (zero when never recorded) in
 * contract order; `samples` lists every accepted `record` call in order.
 */
export interface MetricsSnapshot {
  readonly totals: Readonly<Record<MetricName, number>>;
  readonly samples: readonly MetricSample[];
}

/** Deterministic in-memory implementation of the contract `Metrics` seam. */
export class InMemoryMetrics implements Metrics {
  readonly #samples: MetricSample[] = [];

  record(name: MetricName, value: number): void {
    if (typeof name !== "string" || !METRIC_NAME_SET.has(name)) {
      throw new ObservabilityError(
        "unknown_metric",
        "metric name is not in the closed metric set",
      );
    }
    if (
      typeof value !== "number" ||
      !Number.isFinite(value) ||
      value < 0
    ) {
      throw new ObservabilityError(
        "invalid_metric_value",
        "metric value must be a finite non-negative number",
      );
    }
    this.#samples.push({ name, value });
  }

  snapshot(): MetricsSnapshot {
    const totals = {} as Record<MetricName, number>;
    for (const name of METRIC_NAMES) {
      totals[name] = 0;
    }
    for (const sample of this.#samples) {
      totals[sample.name] += sample.value;
    }
    return {
      totals,
      samples: this.#samples.map((sample) => ({
        name: sample.name,
        value: sample.value,
      })),
    };
  }

  clear(): void {
    this.#samples.length = 0;
  }

  get size(): number {
    return this.#samples.length;
  }
}

/** Constructs an empty deterministic in-memory metrics sink. */
export function createInMemoryMetrics(): InMemoryMetrics {
  return new InMemoryMetrics();
}
