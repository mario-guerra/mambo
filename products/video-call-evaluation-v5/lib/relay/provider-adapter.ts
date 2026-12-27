/**
 * Rehearsal v5 — server-only provider adapter (MAMBO-57569-03-F3).
 *
 * Implements the frozen `ProviderAdapter` seam from `lib/contracts`.
 * `createProviderAdapter(profile, transport, config)` requires an explicit
 * `RuntimeProfile` and an explicit server configuration object; a missing or
 * malformed profile, config, or injected transport fails closed with a typed
 * `ProviderAdapterError`. No shared fallback provider and no deterministic
 * test adapter is ever selected implicitly: the injected transport is used
 * verbatim for the requested profile and each call returns a fresh adapter.
 *
 * Request construction is exercised against a mocked `ProviderTransport`:
 * `open` builds and validates a frozen-shape `ProviderOpenRequest`, `relay`
 * builds a normalized contract `RelayEnvelope` and clears its transient
 * buffer after send or discard, and `verifyReadiness` supplies the configured
 * deployment binding when the caller does not provide one.
 */

import type {
  DurationMinutes,
  Modality,
  ProviderAdapter as ProviderAdapterSeam,
  ProviderOpenRequest,
  ProviderTransport,
  ProviderTransportRelayResult,
  ProviderTransportSession,
  ProviderUsageEvent,
  ReadinessBindingContext,
  ReadinessDecision,
  ReadinessReason,
  ReadinessVerifyInput,
  ReadinessVerifier,
  RelayEnvelope,
  RuntimeProfile,
} from "../contracts";
import {
  CONNECTION_STATES,
  MODALITIES,
  RUNTIME_PROFILES,
} from "../contracts";
import {
  ProviderAdapterError,
  type ProviderAdapterErrorCode,
} from "./provider-errors";
import {
  clearRelayEnvelopeBuffer,
  isPlainRecord,
  isWellFormedRelayEnvelope,
  normalizeRelayEnvelope,
} from "./envelope";

/** Explicit server configuration required by every adapter instance. */
export interface ProviderAdapterConfig {
  /** A1 readiness verifier consumed without reinterpreting its predicates. */
  readonly readinessVerifier: ReadinessVerifier;
  /** Server-owned deployment binding used when a caller supplies none. */
  readonly bindingContext: ReadinessBindingContext;
  /** Modalities this deployment permits; requests outside this set fail closed. */
  readonly supportedModalities: readonly Modality[];
}

const RUNTIME_PROFILE_SET: ReadonlySet<string> = new Set<string>(
  RUNTIME_PROFILES,
);
const MODALITY_SET: ReadonlySet<string> = new Set<string>(MODALITIES);
const CONNECTION_STATE_SET: ReadonlySet<string> = new Set<string>(
  CONNECTION_STATES,
);
const EPOCH_ISO = "1970-01-01T00:00:00.000Z";

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function isBrowserGlobalPresent(): boolean {
  const scope = globalThis as { window?: unknown; document?: unknown };
  return typeof scope.window !== "undefined" || typeof scope.document !== "undefined";
}

function blockedDecision(
  reason: ReadinessReason,
  checkedAtServer: string,
): ReadinessDecision {
  return {
    capturePermitted: false,
    reason,
    checkedAtServer,
    validUntilServer: checkedAtServer,
    operatingWindowSeconds: 0,
  };
}

function readBindingContext(value: unknown): ReadinessBindingContext | null {
  if (!isPlainRecord(value)) {
    return null;
  }
  if (
    !isNonEmptyString(value.organizationId) ||
    !isNonEmptyString(value.projectId) ||
    !isNonEmptyString(value.modelId) ||
    !isNonEmptyString(value.transport)
  ) {
    return null;
  }
  return {
    organizationId: value.organizationId,
    projectId: value.projectId,
    modelId: value.modelId,
    transport: value.transport,
  };
}

function readSupportedModalities(value: unknown): Modality[] | null {
  if (!Array.isArray(value) || value.length === 0) {
    return null;
  }
  const seen = new Set<string>();
  const modalities: Modality[] = [];
  for (const modality of value) {
    if (typeof modality !== "string" || !MODALITY_SET.has(modality)) {
      return null;
    }
    if (seen.has(modality)) {
      return null;
    }
    seen.add(modality);
    modalities.push(modality as Modality);
  }
  return modalities;
}

function isWellFormedOpenRequest(value: unknown): value is ProviderOpenRequest {
  if (!isPlainRecord(value)) {
    return false;
  }
  for (const key of Object.keys(value)) {
    if (key !== "sessionId" && key !== "modalities") {
      return false;
    }
  }
  if (!isNonEmptyString(value.sessionId)) {
    return false;
  }
  if (!Array.isArray(value.modalities) || value.modalities.length === 0) {
    return false;
  }
  const seen = new Set<string>();
  for (const modality of value.modalities) {
    if (typeof modality !== "string" || !MODALITY_SET.has(modality)) {
      return false;
    }
    if (seen.has(modality)) {
      return false;
    }
    seen.add(modality);
  }
  return true;
}

function isWellFormedTransportSession(
  value: unknown,
): value is ProviderTransportSession {
  return (
    isPlainRecord(value) &&
    isNonEmptyString(value.providerSessionId) &&
    typeof value.connectionState === "string" &&
    CONNECTION_STATE_SET.has(value.connectionState)
  );
}

function isWellFormedRelayResult(
  value: unknown,
): value is ProviderTransportRelayResult {
  return (
    isPlainRecord(value) &&
    typeof value.accepted === "boolean" &&
    typeof value.connectionState === "string" &&
    CONNECTION_STATE_SET.has(value.connectionState)
  );
}

function isWellFormedUsageEvent(value: unknown): boolean {
  if (!isPlainRecord(value)) {
    return false;
  }
  return (
    isNonEmptyString(value.providerEventId) &&
    isNonEmptyString(value.sessionId) &&
    typeof value.modality === "string" &&
    MODALITY_SET.has(value.modality) &&
    isNonEmptyString(value.tariffId) &&
    isNonEmptyString(value.tariffEffectiveDate) &&
    isNonEmptyString(value.occurredAtServer) &&
    Number.isFinite(Date.parse(value.occurredAtServer)) &&
    typeof value.chargeUsd === "number" &&
    Number.isFinite(value.chargeUsd) &&
    value.chargeUsd >= 0
  );
}

function isReadinessDecision(value: unknown): value is ReadinessDecision {
  return (
    isPlainRecord(value) &&
    typeof value.capturePermitted === "boolean" &&
    typeof value.reason === "string" &&
    typeof value.checkedAtServer === "string" &&
    typeof value.validUntilServer === "string" &&
    typeof value.operatingWindowSeconds === "number" &&
    Number.isFinite(value.operatingWindowSeconds)
  );
}

export class ProviderAdapterService implements ProviderAdapterSeam {
  readonly profile: RuntimeProfile;
  readonly #transport: ProviderTransport;
  readonly #readinessVerifier: ReadinessVerifier;
  readonly #bindingContext: ReadinessBindingContext;
  readonly #supportedModalities: readonly Modality[];

  constructor(
    profile: RuntimeProfile,
    transport: ProviderTransport,
    config: ProviderAdapterConfig,
  ) {
    this.profile = profile;
    this.#transport = transport;
    this.#readinessVerifier = config.readinessVerifier;
    this.#bindingContext = { ...config.bindingContext };
    this.#supportedModalities = [...config.supportedModalities];
  }

  verifyReadiness(input: ReadinessVerifyInput): ReadinessDecision {
    const raw: unknown = input;
    if (!isPlainRecord(raw)) {
      return blockedDecision("malformed_input", EPOCH_ISO);
    }
    const serverNow = raw.serverNow;
    if (!(serverNow instanceof Date) || !Number.isFinite(serverNow.getTime())) {
      return blockedDecision("malformed_input", EPOCH_ISO);
    }
    const checkedAtServer = serverNow.toISOString();
    let bindingContext: ReadinessBindingContext;
    if (raw.bindingContext === undefined) {
      bindingContext = { ...this.#bindingContext };
    } else {
      const parsed = readBindingContext(raw.bindingContext);
      if (parsed === null) {
        return blockedDecision("malformed_input", checkedAtServer);
      }
      bindingContext = parsed;
    }
    const verifyInput: ReadinessVerifyInput = {
      durationMinutes: raw.durationMinutes as DurationMinutes,
      serverNow,
      bindingContext,
    };
    try {
      const decision: unknown = this.#readinessVerifier.verify(verifyInput);
      if (!isReadinessDecision(decision)) {
        return blockedDecision("unverifiable_configuration", checkedAtServer);
      }
      return decision;
    } catch {
      return blockedDecision("unverifiable_configuration", checkedAtServer);
    }
  }

  async open(
    request: ProviderOpenRequest,
  ): Promise<ProviderTransportSession> {
    if (!isWellFormedOpenRequest(request)) {
      throw new ProviderAdapterError("invalid_request");
    }
    for (const modality of request.modalities) {
      if (!this.#supportedModalities.includes(modality)) {
        throw new ProviderAdapterError("unsupported_modality");
      }
    }
    const normalized: ProviderOpenRequest = {
      sessionId: request.sessionId,
      modalities: [...request.modalities],
    };
    const session: unknown = await this.#transport.open(normalized);
    if (!isWellFormedTransportSession(session)) {
      throw new ProviderAdapterError("invalid_response");
    }
    return session;
  }

  async relay(
    session: ProviderTransportSession,
    envelope: RelayEnvelope,
  ): Promise<ProviderTransportRelayResult> {
    if (!isWellFormedTransportSession(session)) {
      throw new ProviderAdapterError("invalid_session");
    }
    const rawEnvelope: unknown = envelope;
    if (!isWellFormedRelayEnvelope(rawEnvelope)) {
      throw new ProviderAdapterError("invalid_envelope");
    }
    if (!this.#supportedModalities.includes(rawEnvelope.kind)) {
      throw new ProviderAdapterError("unsupported_modality");
    }
    const normalized = normalizeRelayEnvelope(rawEnvelope);
    try {
      const result: unknown = await this.#transport.relay(session, normalized);
      if (!isWellFormedRelayResult(result)) {
        throw new ProviderAdapterError("invalid_response");
      }
      return result;
    } finally {
      clearRelayEnvelopeBuffer(normalized);
    }
  }

  async close(session: ProviderTransportSession): Promise<void> {
    if (!isWellFormedTransportSession(session)) {
      throw new ProviderAdapterError("invalid_session");
    }
    await this.#transport.close(session);
  }

  async observeUsage(
    session: ProviderTransportSession,
  ): Promise<ProviderUsageEvent[]> {
    if (!isWellFormedTransportSession(session)) {
      throw new ProviderAdapterError("invalid_session");
    }
    const events: unknown = await this.#transport.observeUsage(session);
    if (!Array.isArray(events)) {
      throw new ProviderAdapterError("invalid_response");
    }
    for (const event of events) {
      if (!isWellFormedUsageEvent(event)) {
        throw new ProviderAdapterError("invalid_response");
      }
    }
    return events.map((event) => ({ ...(event as ProviderUsageEvent) }));
  }
}

/**
 * Creates a server-only provider adapter for an explicit `RuntimeProfile`.
 * Missing/invalid profile, missing/invalid server config, or a missing
 * transport fails closed; no fallback/test adapter is selected silently.
 */
export function createProviderAdapter(
  profile: RuntimeProfile,
  transport: ProviderTransport,
  config?: ProviderAdapterConfig,
): ProviderAdapterSeam {
  if (isBrowserGlobalPresent()) {
    throw new ProviderAdapterError("server_only");
  }
  const rawProfile: unknown = profile;
  if (rawProfile === undefined || rawProfile === null) {
    throw new ProviderAdapterError("profile_required");
  }
  if (
    typeof rawProfile !== "string" ||
    !RUNTIME_PROFILE_SET.has(rawProfile)
  ) {
    throw new ProviderAdapterError("invalid_profile");
  }
  if (
    typeof transport !== "object" ||
    transport === null ||
    typeof transport.open !== "function" ||
    typeof transport.relay !== "function" ||
    typeof transport.close !== "function" ||
    typeof transport.observeUsage !== "function"
  ) {
    throw new ProviderAdapterError("invalid_transport");
  }
  const rawConfig: unknown = config;
  if (rawConfig === undefined || rawConfig === null) {
    throw new ProviderAdapterError("config_required");
  }
  if (!isPlainRecord(rawConfig)) {
    throw new ProviderAdapterError("invalid_config");
  }
  const readinessVerifier = rawConfig.readinessVerifier as
    | ReadinessVerifier
    | undefined;
  if (
    typeof readinessVerifier !== "object" ||
    readinessVerifier === null ||
    typeof readinessVerifier.verify !== "function"
  ) {
    throw new ProviderAdapterError("invalid_config");
  }
  const bindingContext = readBindingContext(rawConfig.bindingContext);
  if (bindingContext === null) {
    throw new ProviderAdapterError("invalid_config");
  }
  const supportedModalities = readSupportedModalities(
    rawConfig.supportedModalities,
  );
  if (supportedModalities === null) {
    throw new ProviderAdapterError("invalid_config");
  }
  return new ProviderAdapterService(rawProfile as RuntimeProfile, transport, {
    readinessVerifier,
    bindingContext,
    supportedModalities,
  });
}

/** Re-exported error codes for callers that classify construction failures. */
export const PROVIDER_ADAPTER_FAILURE_CODES: readonly ProviderAdapterErrorCode[] =
  Object.freeze([
    "server_only",
    "profile_required",
    "invalid_profile",
    "config_required",
    "invalid_config",
    "invalid_transport",
    "invalid_request",
    "invalid_envelope",
    "invalid_session",
    "invalid_response",
    "unsupported_modality",
    "readiness_unavailable",
  ]);
