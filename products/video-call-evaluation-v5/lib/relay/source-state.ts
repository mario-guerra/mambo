/**
 * Rehearsal v5 — relay source freshness registry (MAMBO-57569-03-F3).
 *
 * The session authority owns lifecycle, generation, selection, and readiness;
 * per-source capture freshness (active versus requesting, denied, ended,
 * unavailable, or blocked) is supplied through this narrow injected port.
 * A source snapshot may also carry the generation under which it became
 * active, in which case a stale generation rejects the envelope even before
 * provider transmission.
 */

import type {
  AuthorizationGeneration,
  SessionId,
  SourceKind,
  SourceState,
} from "../contracts";
import { SOURCE_KINDS, SOURCE_STATES } from "../contracts";

export interface RelaySourceStateSnapshot {
  readonly state: SourceState;
  readonly authorizationGeneration?: AuthorizationGeneration;
}

export type RelaySourceStateMap = Partial<
  Record<SourceKind, RelaySourceStateSnapshot>
>;

/** Injected fresh-source lookup consumed by `RelayGateway.accept`. */
export interface RelaySourceStateProvider {
  getSourceStates(sessionId: SessionId): RelaySourceStateMap | null;
}

const SOURCE_KIND_SET: ReadonlySet<string> = new Set<string>(SOURCE_KINDS);
const SOURCE_STATE_SET: ReadonlySet<string> = new Set<string>(SOURCE_STATES);

function isSourceKind(value: unknown): value is SourceKind {
  return typeof value === "string" && SOURCE_KIND_SET.has(value);
}

function isSourceState(value: unknown): value is SourceState {
  return typeof value === "string" && SOURCE_STATE_SET.has(value);
}

/**
 * Deterministic in-memory source freshness registry. Callers report the
 * authoritative per-source state; the registry stores only closed state
 * tokens and opaque generation numbers, never media or payloads.
 */
export class RelaySourceRegistry implements RelaySourceStateProvider {
  readonly #sessions = new Map<SessionId, RelaySourceStateMap>();

  setSourceState(
    sessionId: SessionId,
    source: SourceKind,
    state: SourceState,
    authorizationGeneration?: AuthorizationGeneration,
  ): void {
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw new TypeError("Relay source sessionId must be a non-empty string");
    }
    if (!isSourceKind(source)) {
      throw new RangeError("Relay source kind is not supported");
    }
    if (!isSourceState(state)) {
      throw new RangeError("Relay source state is not supported");
    }
    if (
      authorizationGeneration !== undefined &&
      (typeof authorizationGeneration !== "number" ||
        !Number.isSafeInteger(authorizationGeneration) ||
        authorizationGeneration < 0)
    ) {
      throw new RangeError(
        "Relay source authorizationGeneration must be a non-negative integer",
      );
    }
    const current = this.#sessions.get(sessionId) ?? {};
    const snapshot: RelaySourceStateSnapshot =
      authorizationGeneration === undefined
        ? { state }
        : { state, authorizationGeneration };
    this.#sessions.set(sessionId, { ...current, [source]: snapshot });
  }

  getSourceStates(sessionId: SessionId): RelaySourceStateMap | null {
    const current = this.#sessions.get(sessionId);
    if (current === undefined) {
      return null;
    }
    const copy: RelaySourceStateMap = {};
    for (const source of SOURCE_KINDS) {
      const snapshot = current[source];
      if (snapshot !== undefined) {
        copy[source] = { ...snapshot };
      }
    }
    return copy;
  }

  clearSession(sessionId: SessionId): void {
    this.#sessions.delete(sessionId);
  }

  clear(): void {
    this.#sessions.clear();
  }
}

/** Constructs an empty source freshness registry. */
export function createRelaySourceRegistry(): RelaySourceRegistry {
  return new RelaySourceRegistry();
}
