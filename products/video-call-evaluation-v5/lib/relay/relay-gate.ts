/**
 * Rehearsal v5 — per-session terminal relay gate (MAMBO-57569-03-F3).
 *
 * A terminal provider connection loss opens the gate for that session. An
 * open gate rejects every subsequent envelope before any authority check or
 * provider transmission; it is never silently re-closed for the same
 * session. Only opaque session identifiers are retained, never media,
 * capabilities, secrets, or hashes.
 */

import type { SessionId } from "../contracts";

export class RelayGate {
  readonly #open = new Set<SessionId>();

  /** Opens (trips) the gate for one session; subsequent relays are rejected. */
  open(sessionId: SessionId): void {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw new TypeError("Relay gate sessionId must be a non-empty string");
    }
    this.#open.add(sessionId);
  }

  /** True when the session's terminal relay gate is open (rejecting). */
  isOpen(sessionId: SessionId): boolean {
    return typeof sessionId === "string" && this.#open.has(sessionId);
  }

  get openCount(): number {
    return this.#open.size;
  }
}

/** Constructs an empty per-session relay gate. */
export function createRelayGate(): RelayGate {
  return new RelayGate();
}
