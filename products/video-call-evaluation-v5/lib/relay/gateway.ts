/**
 * Rehearsal v5 — relay gateway (MAMBO-57569-03-F3).
 *
 * Implements the frozen `RelayGateway` seam from `lib/contracts`:
 * `accept(sessionId, authorizationGeneration, envelope)`. Every envelope is
 * gated, in order, on:
 *   - the per-session terminal relay gate being closed;
 *   - structurally valid session, generation, and envelope;
 *   - an authenticated session (injected auth predicate);
 *   - an existing session in a phase that accepts relay (`created`/`active`);
 *   - the current authorization generation (argument, envelope, projection);
 *   - authorized modality/source pairing and current source selection;
 *   - a fresh active source whose generation is current;
 *   - the F2 session authority gate (lifecycle, selection, readiness recheck,
 *     and `created -> active` activation on an authorized microphone envelope).
 *
 * Rejections throw `RelayGatewayError` (`code: "relay_rejected"`) with zero
 * provider transmission, zero capability consumption, and the transient
 * envelope buffer cleared. Accepted envelopes are sent to the injected
 * `ProviderAdapter` exactly once (never retried) and their transient buffer
 * is cleared afterwards. A terminal provider connection failure opens the
 * per-session relay gate, revokes relay authority, stops capture through the
 * authoritative lifecycle transition, and triggers safe end before
 * settlement; no fabricated accepted-success is returned.
 */

import type {
  AuthorizationGeneration,
  Clock,
  ConnectionState,
  Logger,
  Metrics,
  Modality,
  ProviderAdapter,
  ProviderOpenRequest,
  ProviderTransportSession,
  RelayAcceptedResponse,
  RelayEnvelope,
  RelayGateway as RelayGatewaySeam,
  SessionId,
  SessionState,
  SourceKind,
  SourceSelections,
} from "../contracts";
import { CONNECTION_STATES, MODALITIES } from "../contracts";
import type { RelayAuthorityPort } from "./authority-port";
import {
  RelayGatewayError,
  type RelayRejectionReason,
} from "./errors";
import {
  clearRelayEnvelopeBuffer,
  isPlainRecord,
  isWellFormedRelayEnvelope,
} from "./envelope";
import {
  RelayGate,
  createRelayGate,
} from "./relay-gate";
import {
  type RelaySourceStateProvider,
} from "./source-state";
import {
  createTerminalConnectionLossHandler,
  type TerminalConnectionLossHandler,
} from "./terminal";
import {
  isProviderAdapterError,
  isTerminalProviderTransportError,
} from "./provider-errors";

export interface RelayGatewayOptions {
  readonly authority: RelayAuthorityPort;
  readonly provider: ProviderAdapter;
  /** Fresh per-source state lookup; a missing or non-active source rejects. */
  readonly sourceStates: RelaySourceStateProvider;
  /** Session-authentication predicate satisfied by the route's cookie check. */
  readonly sessionAuthenticated: (sessionId: SessionId) => boolean;
  readonly clock: Clock;
  readonly logger?: Logger;
  readonly metrics?: Metrics;
  /** Optional shared terminal gate; defaults to a fresh per-gateway gate. */
  readonly relayGate?: RelayGate;
}

const CONNECTION_STATE_SET: ReadonlySet<string> = new Set<string>(
  CONNECTION_STATES,
);
const MODALITY_SET: ReadonlySet<string> = new Set<string>(MODALITIES);
const ACTIVE_PHASES: ReadonlySet<string> = new Set<string>(["created", "active"]);

interface RelayResultShape {
  readonly accepted: boolean;
  readonly connectionState: ConnectionState;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isSafeNonNegativeInteger(value: unknown): value is number {
  return (
    typeof value === "number" &&
    Number.isSafeInteger(value) &&
    value >= 0
  );
}

function isWellFormedRelayResult(value: unknown): value is RelayResultShape {
  return (
    isPlainRecord(value) &&
    typeof value.accepted === "boolean" &&
    typeof value.connectionState === "string" &&
    CONNECTION_STATE_SET.has(value.connectionState)
  );
}

function isWellFormedProviderSession(
  value: unknown,
): value is ProviderTransportSession {
  return (
    isPlainRecord(value) &&
    isNonEmptyString(value.providerSessionId) &&
    typeof value.connectionState === "string" &&
    CONNECTION_STATE_SET.has(value.connectionState)
  );
}

function sourceMatchesModality(
  kind: RelayEnvelope["kind"],
  sourceKind: SourceKind,
): boolean {
  return (
    (kind === "audio" && sourceKind === "microphone") ||
    (kind === "visual" &&
      (sourceKind === "camera" || sourceKind === "screen"))
  );
}

function modalitiesForSelections(selections: SourceSelections): Modality[] {
  const modalities: Modality[] = [];
  if (selections.microphone === true) {
    modalities.push("audio");
  }
  if (selections.camera === true || selections.screen === true) {
    modalities.push("visual");
  }
  return modalities.filter((modality) => MODALITY_SET.has(modality));
}

function isTerminalConnectionState(state: ConnectionState): boolean {
  return state === "lost" || state === "closed";
}

export class RelayGatewayService implements RelayGatewaySeam {
  readonly #authority: RelayAuthorityPort;
  readonly #provider: ProviderAdapter;
  readonly #sourceStates: RelaySourceStateProvider;
  readonly #sessionAuthenticated: (sessionId: SessionId) => boolean;
  readonly #clock: Clock;
  readonly #gate: RelayGate;
  readonly #providerSessions = new Map<SessionId, ProviderTransportSession>();
  readonly #terminalHandler: TerminalConnectionLossHandler;

  constructor(options: RelayGatewayOptions) {
    if (typeof options !== "object" || options === null) {
      throw new TypeError("RelayGateway options must be an object");
    }
    if (
      typeof options.authority !== "object" ||
      options.authority === null ||
      typeof options.authority.acceptRelayEnvelope !== "function" ||
      typeof options.authority.readSessionProjection !== "function" ||
      typeof options.authority.reportConnectionState !== "function" ||
      typeof options.authority.systemTransition !== "function"
    ) {
      throw new TypeError("RelayGateway requires a SessionAuthority port");
    }
    if (
      typeof options.provider !== "object" ||
      options.provider === null ||
      typeof options.provider.open !== "function" ||
      typeof options.provider.relay !== "function" ||
      typeof options.provider.close !== "function" ||
      typeof options.provider.observeUsage !== "function"
    ) {
      throw new TypeError("RelayGateway requires a ProviderAdapter");
    }
    if (
      typeof options.sourceStates !== "object" ||
      options.sourceStates === null ||
      typeof options.sourceStates.getSourceStates !== "function"
    ) {
      throw new TypeError("RelayGateway requires a source freshness provider");
    }
    if (typeof options.sessionAuthenticated !== "function") {
      throw new TypeError("RelayGateway requires a session authentication predicate");
    }
    if (
      typeof options.clock !== "object" ||
      options.clock === null ||
      typeof options.clock.nowServer !== "function"
    ) {
      throw new TypeError("RelayGateway requires a Clock");
    }
    this.#authority = options.authority;
    this.#provider = options.provider;
    this.#sourceStates = options.sourceStates;
    this.#sessionAuthenticated = options.sessionAuthenticated;
    this.#clock = options.clock;
    this.#gate = options.relayGate ?? createRelayGate();
    this.#terminalHandler = createTerminalConnectionLossHandler({
      authority: this.#authority,
      openRelayGate: (sessionId) => this.openRelayGate(sessionId),
      clock: this.#clock,
      logger: options.logger,
      metrics: options.metrics,
    });
  }

  /** Opens the terminal per-session relay gate; subsequent relays reject. */
  openRelayGate(sessionId: SessionId): void {
    this.#gate.open(sessionId);
  }

  /** True when the per-session terminal relay gate is open (rejecting). */
  isRelayGateOpen(sessionId: SessionId): boolean {
    return this.#gate.isOpen(sessionId);
  }

  async accept(
    sessionId: SessionId,
    authorizationGeneration: AuthorizationGeneration,
    envelope: RelayEnvelope,
  ): Promise<RelayAcceptedResponse> {
    try {
      if (!isNonEmptyString(sessionId)) {
        throw new RelayGatewayError("malformed_session");
      }
      if (!isSafeNonNegativeInteger(authorizationGeneration)) {
        throw new RelayGatewayError("malformed_generation");
      }
      if (this.#gate.isOpen(sessionId)) {
        throw new RelayGatewayError("relay_gate_open", ["end_session"]);
      }
      const rawEnvelope: unknown = envelope;
      if (!isWellFormedRelayEnvelope(rawEnvelope)) {
        throw new RelayGatewayError("malformed_envelope");
      }

      let authenticated = false;
      try {
        authenticated = this.#sessionAuthenticated(sessionId) === true;
      } catch {
        authenticated = false;
      }
      if (!authenticated) {
        throw new RelayGatewayError("session_unauthenticated");
      }

      let projection: SessionState | null;
      try {
        projection = this.#authority.readSessionProjection(sessionId);
      } catch {
        projection = null;
      }
      if (projection === null) {
        throw new RelayGatewayError("session_not_found", ["return_to_setup"]);
      }
      if (!ACTIVE_PHASES.has(projection.phase)) {
        throw new RelayGatewayError("session_not_active");
      }
      if (
        projection.authorizationGeneration !== authorizationGeneration ||
        rawEnvelope.authorizationGeneration !== authorizationGeneration
      ) {
        throw new RelayGatewayError("stale_generation");
      }
      if (!sourceMatchesModality(rawEnvelope.kind, rawEnvelope.sourceKind)) {
        throw new RelayGatewayError("modality_source_mismatch");
      }
      if (projection.sourceSelections[rawEnvelope.sourceKind] !== true) {
        throw new RelayGatewayError("source_not_selected");
      }

      let sourceStates;
      try {
        sourceStates = this.#sourceStates.getSourceStates(sessionId);
      } catch {
        sourceStates = null;
      }
      const sourceSnapshot =
        sourceStates === null ? undefined : sourceStates[rawEnvelope.sourceKind];
      if (sourceSnapshot === undefined || sourceSnapshot.state !== "active") {
        throw new RelayGatewayError("source_not_fresh");
      }
      if (
        sourceSnapshot.authorizationGeneration !== undefined &&
        sourceSnapshot.authorizationGeneration !== authorizationGeneration
      ) {
        throw new RelayGatewayError("source_stale_generation");
      }

      let decision;
      try {
        decision = this.#authority.acceptRelayEnvelope(
          sessionId,
          authorizationGeneration,
          rawEnvelope,
        );
      } catch {
        throw new RelayGatewayError("authority_rejected");
      }
      if (!decision.ok) {
        throw new RelayGatewayError("authority_rejected");
      }

      const providerSession = await this.#ensureProviderSession(
        sessionId,
        decision.state,
        rawEnvelope.kind,
      );

      let result: unknown;
      try {
        result = await this.#provider.relay(providerSession, rawEnvelope);
      } catch (error) {
        if (
          isProviderAdapterError(error) &&
          error.code === "invalid_response"
        ) {
          this.#providerSessions.delete(sessionId);
          this.#terminalHandler(sessionId);
          throw new RelayGatewayError("provider_response_invalid");
        }
        if (isTerminalProviderTransportError(error)) {
          this.#providerSessions.delete(sessionId);
          this.#terminalHandler(sessionId);
          throw new RelayGatewayError("provider_connection_lost");
        }
        throw new RelayGatewayError("provider_send_failed");
      }

      if (!isWellFormedRelayResult(result)) {
        this.#providerSessions.delete(sessionId);
        this.#terminalHandler(sessionId);
        throw new RelayGatewayError("provider_response_invalid");
      }

      try {
        this.#authority.reportConnectionState(
          sessionId,
          result.connectionState,
        );
      } catch {
        // The connection hint is diagnostic; relay outcome still stands.
      }

      if (isTerminalConnectionState(result.connectionState)) {
        this.#providerSessions.delete(sessionId);
        this.#terminalHandler(sessionId);
        throw new RelayGatewayError("provider_connection_lost");
      }
      if (result.accepted !== true) {
        throw new RelayGatewayError("provider_rejected");
      }
      return {
        accepted: true,
        connectionState: result.connectionState,
      };
    } finally {
      // Buffers clear after send or discard on every path.
      clearRelayEnvelopeBuffer(envelope);
    }
  }

  async #ensureProviderSession(
    sessionId: SessionId,
    state: SessionState,
    fallbackModality: Modality,
  ): Promise<ProviderTransportSession> {
    const existing = this.#providerSessions.get(sessionId);
    if (existing !== undefined) {
      if (isTerminalConnectionState(existing.connectionState)) {
        this.#providerSessions.delete(sessionId);
        this.#terminalHandler(sessionId);
        throw new RelayGatewayError("provider_connection_lost");
      }
      return existing;
    }

    const modalities = modalitiesForSelections(state.sourceSelections);
    const request: ProviderOpenRequest = {
      sessionId,
      modalities:
        modalities.length > 0 ? modalities : [fallbackModality],
    };
    let opened: unknown;
    try {
      opened = await this.#provider.open(request);
    } catch (error) {
      this.#terminalHandler(sessionId);
      if (
        isProviderAdapterError(error) &&
        error.code === "invalid_response"
      ) {
        throw new RelayGatewayError("provider_response_invalid");
      }
      if (isTerminalProviderTransportError(error)) {
        throw new RelayGatewayError("provider_connection_lost");
      }
      throw new RelayGatewayError("provider_open_failed");
    }
    if (!isWellFormedProviderSession(opened)) {
      this.#terminalHandler(sessionId);
      throw new RelayGatewayError("provider_response_invalid");
    }
    if (isTerminalConnectionState(opened.connectionState)) {
      this.#terminalHandler(sessionId);
      throw new RelayGatewayError("provider_connection_lost");
    }
    this.#providerSessions.set(sessionId, opened);
    return opened;
  }
}

/** Constructs the relay gateway over injected authority, provider, and ports. */
export function createRelayGateway(
  options: RelayGatewayOptions,
): RelayGatewayService {
  return new RelayGatewayService(options);
}

export type { RelayRejectionReason };
