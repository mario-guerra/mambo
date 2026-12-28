/**
 * Rehearsal v5 — session API server integration surface (MAMBO-57569-03-F4).
 *
 * The integration lane binds the five server ports once with
 * `bindSessionRuntime`; every route bundle then resolves the process-scoped
 * runtime singleton. Tests compose isolated runtimes with
 * `createSessionRuntime` and pass them to the handler factories.
 */

export {
  RuntimeDependencyError,
  assertServerRuntime,
  createSessionRuntime,
} from "./runtime";
export type {
  SessionRuntime,
  SessionRuntimeOptions,
  SessionRuntimePorts,
} from "./runtime";
export {
  SESSION_RUNTIME_BINDING_GLOBAL_KEY,
  SESSION_RUNTIME_GLOBAL_KEY,
  bindSessionRuntime,
  getGlobalSessionRuntime,
} from "./global-runtime";
export {
  createCreateSessionHandler,
  createSessionCommandHandler,
  createSessionRecoveryHandler,
  createSessionRelayHandler,
  createSessionRouteHandlers,
  createSessionSnapshotHandler,
} from "./handler";
export type {
  CreateSessionPostHandler,
  SessionCommandPostHandler,
  SessionHandlerDependencies,
  SessionRecoveryGetHandler,
  SessionRelayPostHandler,
  SessionRouteHandlers,
  SessionSnapshotGetHandler,
} from "./handler";
export {
  createSessionReportHandler,
} from "./report";
export type {
  SessionReportGetHandler,
  SessionReportHandlerDependencies,
} from "./report";
export {
  MAX_CONTROL_BODY_BYTES,
  MAX_RELAY_BODY_BYTES,
  readJsonBody,
} from "./body";
export {
  failureResponse,
  failureResponseFromError,
  internalErrorResponse,
  isClosedFailure,
  successResponse,
} from "./envelope";
