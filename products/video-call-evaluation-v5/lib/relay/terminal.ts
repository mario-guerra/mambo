/**
 * Rehearsal v5 — terminal provider connection-loss handling
 * (MAMBO-57569-03-F3).
 *
 * One terminal provider connection failure must, in order:
 *   1. open the per-session relay gate (no further provider transmission);
 *   2. record the authoritative connection state `lost`;
 *   3. revoke relay authority and enter safe end before settlement through
 *      the F2 `cutoff` system transition (generation incremented, phase
 *      `ending`, settlement `settling`);
 *   4. record the `relay_terminations` metric and an allowlist-only
 *      `relay.terminated` log event with a safe failure class.
 *
 * Capture stops through the authoritative phase/generation change, never
 * through a direct cross-layer call. Repeated notifications are idempotent:
 * once the session has left `created`/`active`, only the gate and connection
 * hint are refreshed.
 */

import type { Clock, Logger, Metrics, SessionId } from "../contracts";
import type { RelayAuthorityPort } from "./authority-port";

export interface TerminalConnectionLossOptions {
  readonly authority: Pick<
    RelayAuthorityPort,
    "readSessionProjection" | "reportConnectionState" | "systemTransition"
  >;
  readonly openRelayGate: (sessionId: SessionId) => void;
  readonly clock: Clock;
  readonly logger?: Logger;
  readonly metrics?: Metrics;
}

export type TerminalConnectionLossHandler = (sessionId: SessionId) => void;

function safeRecordMetric(
  metrics: Metrics | undefined,
  name: "relay_terminations",
  value: number,
): void {
  if (metrics === undefined) {
    return;
  }
  try {
    metrics.record(name, value);
  } catch {
    // Observability is best-effort and never delays safe end.
  }
}

/**
 * Creates the idempotent terminal connection-loss handler. It performs no I/O
 * and never logs payload bytes, credentials, capabilities, or hashes.
 */
export function createTerminalConnectionLossHandler(
  options: TerminalConnectionLossOptions,
): TerminalConnectionLossHandler {
  if (
    typeof options !== "object" ||
    options === null ||
    typeof options.authority !== "object" ||
    options.authority === null ||
    typeof options.authority.readSessionProjection !== "function" ||
    typeof options.authority.reportConnectionState !== "function" ||
    typeof options.authority.systemTransition !== "function" ||
    typeof options.openRelayGate !== "function"
  ) {
    throw new TypeError(
      "Terminal connection-loss handler requires authority and gate dependencies",
    );
  }
  if (
    typeof options.clock !== "object" ||
    options.clock === null ||
    typeof options.clock.nowServer !== "function"
  ) {
    throw new TypeError("Terminal connection-loss handler requires a Clock");
  }

  return (sessionId: SessionId): void => {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      return;
    }
    // 1. Open the per-session relay gate first.
    try {
      options.openRelayGate(sessionId);
    } catch {
      // A gate that cannot be opened still proceeds to authoritative safe end.
    }

    let projection = null;
    try {
      projection = options.authority.readSessionProjection(sessionId);
    } catch {
      projection = null;
    }

    // 2. Record the authoritative connection hint.
    try {
      options.authority.reportConnectionState(sessionId, "lost");
    } catch {
      // Connection hint is diagnostic; safe end still proceeds.
    }

    if (projection === null) {
      return;
    }
    if (projection.phase !== "created" && projection.phase !== "active") {
      // Safe end already happened; refresh only the gate and connection hint.
      return;
    }

    let now: Date;
    try {
      now = options.clock.nowServer();
      if (!(now instanceof Date) || !Number.isFinite(now.getTime())) {
        return;
      }
    } catch {
      return;
    }

    // 3. Revoke relay authority and trigger safe end before settlement.
    try {
      void options.authority
        .systemTransition(sessionId, { type: "cutoff", serverNow: now })
        .catch(() => {});
    } catch {
      // If authority rejects, no success is claimed; the gate stays open.
    }

    safeRecordMetric(options.metrics, "relay_terminations", 1);
    if (options.logger !== undefined) {
      try {
        options.logger.log({
          event: "relay.terminated",
          sessionCorrelationId: sessionId,
          serverTimestamp: now.toISOString(),
          phase: "ending",
          sourceState: "ended",
          outcome: "failure",
          failureClass: TERMINAL_CONNECTION_LOSS_FAILURE_CLASS,
        });
      } catch {
        // Logging is best-effort and never fabricates a relay success.
      }
    }
  };
}

export const TERMINAL_CONNECTION_LOSS_FAILURE_CLASS =
  "terminal_connection_loss" as const;
