import { config } from "./config";

export type UsageDimensions = Record<string, number>;

export type UsageSource = "realtime_response" | "transcription";

export type UsageSubmitOutcome = { accepted: boolean; replay: boolean; cost: number | null; cutoffReached: boolean };

export type UsageQueueAdapters = {
  submit: (payload: {
    sessionId: string;
    capability: string;
    idempotencyKey: { sessionId: string; sequence: number };
    operationId: string;
    source: UsageSource;
    dimensions: UsageDimensions;
  }) => Promise<{ ok: boolean; status: number; body?: UsageSubmitOutcome }>;
  delay: (ms: number) => Promise<void>;
};

type QueueEntry = {
  sessionId: string;
  sequence: number;
  operationId: string;
  source: UsageSource;
  dimensions: UsageDimensions;
};

export type UsageQueueState = "idle" | "processing" | "unconfirmed";

/**
 * Serializes usage submissions so at most one is unconfirmed at a time.
 * Retries network, timeout, and non-2xx failures at most twice with short
 * backoff, reusing the exact payload and idempotency key for every retry.
 * After retry exhaustion the queue enters a visible fail-closed
 * `unconfirmed` state that must block any continuation of live activity
 * until the caller explicitly recovers (new session).
 */
export class UsageQueue {
  private sequence = 0;
  private queue: QueueEntry[] = [];
  private state: UsageQueueState = "idle";
  private cutoffReached = false;
  private processing = false;

  constructor(
    private readonly sessionId: string,
    private readonly capability: string,
    private readonly adapters: UsageQueueAdapters,
  ) {}

  getState(): UsageQueueState {
    return this.state;
  }

  isCutoffReached(): boolean {
    return this.cutoffReached;
  }

  nextSequence(): number {
    return this.sequence++;
  }

  /**
   * Enqueues a usage submission and returns its assigned sequence number.
   * `operationId` identifies the Realtime connection (reservation) this
   * usage belongs to -- captured at enqueue time, so a later reconnect
   * never changes which connection's reservation an already-queued
   * submission settles.
   */
  enqueue(dimensions: UsageDimensions, operationId: string, source: UsageSource): number {
    const sequence = this.nextSequence();
    this.queue.push({ sessionId: this.sessionId, sequence, operationId, source, dimensions });
    void this.pump();
    return sequence;
  }

  private async pump(): Promise<void> {
    if (this.processing || this.state === "unconfirmed") return;
    this.processing = true;
    this.state = "processing";
    try {
      while (this.queue.length > 0) {
        const entry = this.queue[0];
        const confirmed = await this.sendWithRetry(entry);
        if (confirmed) {
          this.queue.shift();
        } else {
          this.state = "unconfirmed";
          return;
        }
      }
      this.state = "idle";
    } finally {
      this.processing = false;
    }
  }

  private async sendWithRetry(entry: QueueEntry): Promise<boolean> {
    const attempts = 1 + config.usageSubmissionMaxRetries;
    for (let attempt = 0; attempt < attempts; attempt++) {
      let response: Awaited<ReturnType<UsageQueueAdapters["submit"]>> | undefined;
      try {
        response = await this.adapters.submit({
          sessionId: entry.sessionId,
          capability: this.capability,
          idempotencyKey: { sessionId: entry.sessionId, sequence: entry.sequence },
          operationId: entry.operationId,
          source: entry.source,
          dimensions: entry.dimensions,
        });
      } catch {
        response = undefined;
      }
      if (response && response.ok && response.body) {
        if (response.body.cutoffReached) this.cutoffReached = true;
        return true;
      }
      if (attempt < attempts - 1) {
        await this.adapters.delay(config.usageSubmissionBackoffMs[attempt] ?? 750);
      }
    }
    return false;
  }

  /**
   * Drains the queue to completion, including any late submissions enqueued
   * after the call (e.g. ASR usage arriving during End Session). Returns
   * "confirmed" only once the queue is fully empty and not in a fail-closed
   * state.
   */
  async drain(): Promise<"confirmed" | "failed"> {
    await this.pump();
    while (this.processing) {
      await this.adapters.delay(0);
    }
    if (this.state === "unconfirmed" || this.queue.length > 0) return "failed";
    return "confirmed";
  }
}
