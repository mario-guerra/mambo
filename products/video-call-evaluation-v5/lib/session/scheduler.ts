/**
 * Rehearsal v5 — injected scheduler port (MAMBO-57569-03-F2).
 *
 * Session expiry, settlement deadlines, and rate-bucket refill must never
 * depend on wall-clock timers inside domain logic. This port is the injected
 * `Scheduler` named by the ticket; `ManualScheduler` is the deterministic test
 * implementation driven by the injected `Clock`, and `TimerScheduler` is the
 * production adapter over `setTimeout`.
 */

import type { Clock } from "../contracts";

/** Handle for one scheduled callback; cancel prevents a pending callback. */
export interface ScheduledTask {
  cancel(): void;
}

/** Injected scheduler used for settlement deadlines. */
export interface Scheduler {
  schedule(delayMs: number, callback: () => void): ScheduledTask;
}

function assertDelayMs(delayMs: unknown): asserts delayMs is number {
  if (typeof delayMs !== "number" || !Number.isFinite(delayMs)) {
    throw new TypeError("Scheduler delayMs must be a finite number");
  }
  if (delayMs < 0) {
    throw new RangeError("Scheduler delayMs must not be negative");
  }
}

interface ManualTask {
  dueAtMs: number;
  sequence: number;
  callback: () => void;
  cancelled: boolean;
}

/**
 * Deterministic scheduler driven by an injected `Clock`. A task becomes due
 * when `clock.nowServer()` reaches `schedule` time plus its delay; `runDue()`
 * executes every due task in due order.
 */
export class ManualScheduler implements Scheduler {
  readonly #clock: Clock;
  #tasks: ManualTask[] = [];
  #sequence = 0;

  constructor(clock: Clock) {
    if (
      typeof clock !== "object" ||
      clock === null ||
      typeof clock.nowServer !== "function"
    ) {
      throw new TypeError("ManualScheduler requires a Clock");
    }
    this.#clock = clock;
  }

  schedule(delayMs: number, callback: () => void): ScheduledTask {
    assertDelayMs(delayMs);
    if (typeof callback !== "function") {
      throw new TypeError("Scheduler callback must be a function");
    }
    const task: ManualTask = {
      dueAtMs: this.#now().getTime() + delayMs,
      sequence: (this.#sequence += 1),
      callback,
      cancelled: false,
    };
    this.#tasks.push(task);
    return {
      cancel: () => {
        task.cancelled = true;
        this.#tasks = this.#tasks.filter((candidate) => candidate !== task);
      },
    };
  }

  /**
   * Executes every task whose due time has been reached by the injected clock.
   * Tasks scheduled by a callback during this call are only executed when
   * they are themselves due. Returns the number of callbacks executed.
   */
  runDue(): number {
    const nowMs = this.#now().getTime();
    const due = this.#tasks
      .filter((task) => !task.cancelled && task.dueAtMs <= nowMs)
      .sort((left, right) => left.dueAtMs - right.dueAtMs || left.sequence - right.sequence);
    let executed = 0;
    for (const task of due) {
      if (task.cancelled) {
        continue;
      }
      this.#tasks = this.#tasks.filter((candidate) => candidate !== task);
      executed += 1;
      task.callback();
    }
    return executed;
  }

  get pendingCount(): number {
    return this.#tasks.length;
  }

  #now(): Date {
    const now = this.#clock.nowServer();
    if (!(now instanceof Date) || Number.isNaN(now.getTime())) {
      throw new TypeError("Clock.nowServer() must return a valid Date");
    }
    return now;
  }
}

/** Production scheduler adapter over `setTimeout` with timer unref. */
export class TimerScheduler implements Scheduler {
  schedule(delayMs: number, callback: () => void): ScheduledTask {
    assertDelayMs(delayMs);
    if (typeof callback !== "function") {
      throw new TypeError("Scheduler callback must be a function");
    }
    const handle: ReturnType<typeof setTimeout> = setTimeout(() => {
      callback();
    }, delayMs);
    const maybeUnref = handle as unknown as { unref?: () => void };
    if (typeof maybeUnref.unref === "function") {
      maybeUnref.unref();
    }
    return {
      cancel: () => {
        clearTimeout(handle);
      },
    };
  }
}
