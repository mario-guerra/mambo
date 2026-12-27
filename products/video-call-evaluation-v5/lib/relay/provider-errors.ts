/**
 * Rehearsal v5 — provider adapter and transport failures
 * (MAMBO-57569-03-F3).
 *
 * Both error families carry a closed code and a fixed safe message per code,
 * so a provider credential, payload, or low-level socket message can never
 * leak through a serialized error.
 */

export const PROVIDER_ADAPTER_ERROR_CODES = [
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
] as const;
export type ProviderAdapterErrorCode =
  (typeof PROVIDER_ADAPTER_ERROR_CODES)[number];

const ADAPTER_MESSAGES: Readonly<Record<ProviderAdapterErrorCode, string>> = {
  server_only: "Provider adapter is server-only.",
  profile_required: "An explicit RuntimeProfile is required.",
  invalid_profile: "RuntimeProfile is not a supported profile.",
  config_required: "Provider adapter server configuration is required.",
  invalid_config: "Provider adapter server configuration is invalid.",
  invalid_transport: "Provider adapter requires an injected ProviderTransport.",
  invalid_request: "Provider open request is invalid.",
  invalid_envelope: "Provider relay envelope is invalid.",
  invalid_session: "Provider transport session is invalid.",
  invalid_response: "Provider transport returned an invalid response.",
  unsupported_modality: "Requested modality is not supported by this provider configuration.",
  readiness_unavailable: "Provider readiness verification is unavailable.",
};

export class ProviderAdapterError extends Error {
  readonly code: ProviderAdapterErrorCode;

  constructor(code: ProviderAdapterErrorCode) {
    super(`ProviderAdapterError: ${ADAPTER_MESSAGES[code]}`);
    this.name = "ProviderAdapterError";
    this.code = code;
  }
}

export function isProviderAdapterError(
  value: unknown,
): value is ProviderAdapterError {
  return (
    value instanceof ProviderAdapterError &&
    typeof value.code === "string" &&
    (PROVIDER_ADAPTER_ERROR_CODES as readonly string[]).includes(value.code)
  );
}

export const PROVIDER_TRANSPORT_ERROR_CODES = [
  "server_only",
  "invalid_config",
  "credential_unavailable",
  "open_request_invalid",
  "open_failed",
  "open_timeout",
  "send_failed",
  "send_timeout",
  "connection_lost",
  "close_failed",
  "close_timeout",
  "session_not_open",
  "session_closed",
  "invalid_session",
  "invalid_envelope",
  "usage_unavailable",
] as const;
export type ProviderTransportErrorCode =
  (typeof PROVIDER_TRANSPORT_ERROR_CODES)[number];

const TRANSPORT_MESSAGES: Readonly<Record<ProviderTransportErrorCode, string>> = {
  server_only: "Provider transport is server-only.",
  invalid_config: "Provider transport configuration is invalid.",
  credential_unavailable: "Provider credential is unavailable in the server environment.",
  open_request_invalid: "Provider open request is invalid.",
  open_failed: "Provider transport open failed.",
  open_timeout: "Provider transport open timed out.",
  send_failed: "Provider transport send failed.",
  send_timeout: "Provider transport send timed out.",
  connection_lost: "Provider transport connection was lost.",
  close_failed: "Provider transport close failed.",
  close_timeout: "Provider transport close timed out.",
  session_not_open: "Provider transport session is not open.",
  session_closed: "Provider transport session is closed.",
  invalid_session: "Provider transport session is invalid.",
  invalid_envelope: "Provider relay envelope is invalid.",
  usage_unavailable: "Provider usage observation is unavailable.",
};

/** Failure codes that describe a terminal provider connection loss. */
export const PROVIDER_TERMINAL_ERROR_CODES: readonly ProviderTransportErrorCode[] =
  Object.freeze([
    "open_failed",
    "open_timeout",
    "send_failed",
    "send_timeout",
    "connection_lost",
    "session_closed",
    "session_not_open",
  ] as const);

export class ProviderTransportError extends Error {
  readonly code: ProviderTransportErrorCode;
  readonly retryable: boolean;

  constructor(code: ProviderTransportErrorCode, retryable = false) {
    super(`ProviderTransportError: ${TRANSPORT_MESSAGES[code]}`);
    this.name = "ProviderTransportError";
    this.code = code;
    this.retryable = retryable;
  }
}

export function isProviderTransportError(
  value: unknown,
): value is ProviderTransportError {
  return (
    value instanceof ProviderTransportError &&
    typeof value.code === "string" &&
    (PROVIDER_TRANSPORT_ERROR_CODES as readonly string[]).includes(value.code)
  );
}

export function isTerminalProviderTransportError(value: unknown): boolean {
  return (
    isProviderTransportError(value) &&
    PROVIDER_TERMINAL_ERROR_CODES.includes(value.code)
  );
}
