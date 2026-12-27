/**
 * Rehearsal v5 — relay lane public surface (MAMBO-57569-03-F3).
 *
 * Exports the `RelayGateway` implementation, the server-only provider adapter
 * and TLS provider transport, terminal connection-loss handling, the
 * per-session relay gate, source freshness registry, and closed errors. The
 * frozen `RelayGateway`, `ProviderAdapter`, `ProviderTransport`,
 * `RuntimeProfile`, `RelayEnvelope`, and `RelayAcceptedResponse` symbols are
 * imported verbatim from `lib/contracts`; no seam type is redeclared here.
 */

export {
  RELAY_REJECTION_REASONS,
  RelayGatewayError,
  isRelayGatewayError,
  relayRejectedFailure,
} from "./errors";
export type { RelayRejectionReason } from "./errors";
export {
  ProviderAdapterError,
  ProviderTransportError,
  PROVIDER_ADAPTER_ERROR_CODES,
  PROVIDER_TERMINAL_ERROR_CODES,
  PROVIDER_TRANSPORT_ERROR_CODES,
  isProviderAdapterError,
  isProviderTransportError,
  isTerminalProviderTransportError,
} from "./provider-errors";
export type {
  ProviderAdapterErrorCode,
  ProviderTransportErrorCode,
} from "./provider-errors";
export type { RelayAuthorityPort } from "./authority-port";
export { RelayGate, createRelayGate } from "./relay-gate";
export { RelaySourceRegistry, createRelaySourceRegistry } from "./source-state";
export type {
  RelaySourceStateMap,
  RelaySourceStateProvider,
  RelaySourceStateSnapshot,
} from "./source-state";
export {
  TERMINAL_CONNECTION_LOSS_FAILURE_CLASS,
  createTerminalConnectionLossHandler,
} from "./terminal";
export type {
  TerminalConnectionLossHandler,
  TerminalConnectionLossOptions,
} from "./terminal";
export {
  clearRelayEnvelopeBuffer,
  isWellFormedRelayEnvelope,
  normalizeRelayEnvelope,
} from "./envelope";
export { RelayGatewayService, createRelayGateway } from "./gateway";
export type { RelayGatewayOptions } from "./gateway";
export {
  ProviderAdapterService,
  PROVIDER_ADAPTER_FAILURE_CODES,
  createProviderAdapter,
} from "./provider-adapter";
export type { ProviderAdapterConfig } from "./provider-adapter";
export {
  PROVIDER_CLOSE_TIMEOUT_MS,
  PROVIDER_CREDENTIAL_ENV_KEY,
  PROVIDER_OPEN_TIMEOUT_MS,
  PROVIDER_SEND_TIMEOUT_MS,
  TlsProviderTransport,
  createTlsProviderTransport,
} from "./provider-transport";
export type {
  ProviderTlsEndpoint,
  ProviderTlsSocket,
  ProviderTlsSocketEvent,
  ProviderTlsSocketFactory,
  TlsProviderTransportOptions,
} from "./provider-transport";
