/**
 * Rehearsal v5 — server-owned TLS provider transport (MAMBO-57569-03-F3).
 *
 * Implements the frozen `ProviderTransport` seam from `lib/contracts` over an
 * injected TLS socket factory (the default factory uses Node's `node:tls` and
 * is server-only). The transport:
 *   - bounds open and close at 10,000 ms and every send at 5,000 ms using the
 *     injected clock/scheduler;
 *   - never retries a relay envelope;
 *   - treats a terminal connection loss (socket close/error, send failure,
 *     send timeout) as terminal: it marks the session connection `lost` and
 *     invokes the injected terminal handler, which opens the per-session
 *     relay gate, revokes authority, and triggers safe end before settlement;
 *   - never returns a fabricated accepted-success for a failed send;
 *   - keeps the provider credential in memory for the TLS handshake only and
 *     never stores, logs, or echoes it, and never persists media or frames.
 *
 * The module reads the credential from an injected server environment at
 * `open` time. No ambient browser global is touched, and construction fails
 * closed when running with a browser `window`/`document` global.
 */

import { connect as tlsConnect } from "node:tls";

import type {
  Clock,
  Modality,
  ProviderOpenRequest,
  ProviderTransport as ProviderTransportSeam,
  ProviderTransportRelayResult,
  ProviderTransportSession,
  ProviderUsageEvent,
  RelayEnvelope,
  SessionId,
} from "../contracts";
import { CONNECTION_STATES, MODALITIES, SOURCE_KINDS } from "../contracts";
import type { Scheduler, ScheduledTask } from "../session/scheduler";
import {
  ProviderTransportError,
  isProviderTransportError,
} from "./provider-errors";

/** Open and close are bounded at 10,000 ms. */
export const PROVIDER_OPEN_TIMEOUT_MS = 10_000;
export const PROVIDER_CLOSE_TIMEOUT_MS = 10_000;

/** Every relay send is bounded at 5,000 ms and is never retried. */
export const PROVIDER_SEND_TIMEOUT_MS = 5_000;

/** Default server environment key carrying the provider credential. */
export const PROVIDER_CREDENTIAL_ENV_KEY = "REHEARSAL_PROVIDER_API_KEY";

/** Structural TLS endpoint configuration supplied by the server deployment. */
export interface ProviderTlsEndpoint {
  readonly host: string;
  readonly port: number;
  readonly servername: string;
  readonly rejectUnauthorized?: boolean;
  readonly caBase64?: string;
}

export type ProviderTlsSocketEvent = "data" | "close" | "end" | "error";

/** Minimal structural TLS socket consumed by the transport. */
export interface ProviderTlsSocket {
  write(chunk: Uint8Array): Promise<void> | void;
  close(): Promise<void> | void;
  destroy?(): void;
  on(event: ProviderTlsSocketEvent, listener: (...args: unknown[]) => void): void;
  off?(event: ProviderTlsSocketEvent, listener: (...args: unknown[]) => void): void;
  removeListener?(
    event: ProviderTlsSocketEvent,
    listener: (...args: unknown[]) => void,
  ): void;
}

export type ProviderTlsSocketFactory = (
  endpoint: ProviderTlsEndpoint,
) => ProviderTlsSocket | Promise<ProviderTlsSocket>;

export interface TlsProviderTransportOptions {
  readonly endpoint: ProviderTlsEndpoint;
  /** Injected server environment; defaults to `process.env` in server runtimes. */
  readonly environment?: Readonly<Record<string, string | undefined>>;
  /** Environment key carrying the credential; defaults to `PROVIDER_CREDENTIAL_ENV_KEY`. */
  readonly credentialKey?: string;
  /** Injected socket factory; the default uses `node:tls`. */
  readonly socketFactory?: ProviderTlsSocketFactory;
  readonly clock: Clock;
  readonly scheduler: Scheduler;
  /** Required terminal connection-loss handler (gate, authority, safe end). */
  readonly onTerminalConnectionLoss: (
    sessionId: SessionId,
  ) => void | Promise<void>;
}

interface InternalConnection {
  readonly sessionId: SessionId;
  readonly providerSessionId: string;
  readonly session: ProviderTransportSession;
  readonly socket: ProviderTlsSocket;
  readonly usageQueue: ProviderUsageEvent[];
  buffer: string;
  closing: boolean;
  closed: boolean;
  terminalNotified: boolean;
  listeners: {
    readonly event: ProviderTlsSocketEvent;
    readonly listener: (...args: unknown[]) => void;
  }[];
}

const CONNECTION_STATE_SET: ReadonlySet<string> = new Set<string>(
  CONNECTION_STATES,
);
const MODALITY_SET: ReadonlySet<string> = new Set<string>(MODALITIES);
const SOURCE_KIND_SET: ReadonlySet<string> = new Set<string>(SOURCE_KINDS);

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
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

function isBrowserGlobalPresent(): boolean {
  const scope = globalThis as { window?: unknown; document?: unknown };
  return typeof scope.window !== "undefined" || typeof scope.document !== "undefined";
}

function isWellFormedEnvelope(envelope: unknown): envelope is RelayEnvelope {
  if (!isPlainRecord(envelope)) {
    return false;
  }
  if (
    typeof envelope.kind !== "string" ||
    !MODALITY_SET.has(envelope.kind)
  ) {
    return false;
  }
  if (
    typeof envelope.sourceKind !== "string" ||
    !SOURCE_KIND_SET.has(envelope.sourceKind)
  ) {
    return false;
  }
  if (!isSafeNonNegativeInteger(envelope.authorizationGeneration)) {
    return false;
  }
  if (!isSafeNonNegativeInteger(envelope.sequence)) {
    return false;
  }
  if (!isPlainRecord(envelope.payload)) {
    return false;
  }
  if (
    !isNonEmptyString(envelope.payload.mimeType) ||
    typeof envelope.payload.data !== "string"
  ) {
    return false;
  }
  return true;
}

function isWellFormedOpenRequest(
  request: unknown,
): request is ProviderOpenRequest {
  if (!isPlainRecord(request)) {
    return false;
  }
  if (!isNonEmptyString(request.sessionId)) {
    return false;
  }
  if (!Array.isArray(request.modalities) || request.modalities.length === 0) {
    return false;
  }
  const seen = new Set<string>();
  for (const modality of request.modalities) {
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
  session: unknown,
): session is ProviderTransportSession {
  if (!isPlainRecord(session)) {
    return false;
  }
  if (!isNonEmptyString(session.providerSessionId)) {
    return false;
  }
  if (
    typeof session.connectionState !== "string" ||
    !CONNECTION_STATE_SET.has(session.connectionState)
  ) {
    return false;
  }
  return true;
}

function encodeFrame(frame: Record<string, unknown>): Uint8Array {
  return new TextEncoder().encode(`${JSON.stringify(frame)}\n`);
}

function normalizeEndpoint(endpoint: unknown): ProviderTlsEndpoint {
  if (!isPlainRecord(endpoint)) {
    throw new ProviderTransportError("invalid_config");
  }
  if (
    !isNonEmptyString(endpoint.host) ||
    !isNonEmptyString(endpoint.servername) ||
    typeof endpoint.port !== "number" ||
    !Number.isSafeInteger(endpoint.port) ||
    endpoint.port <= 0 ||
    endpoint.port > 65_535
  ) {
    throw new ProviderTransportError("invalid_config");
  }
  if (
    endpoint.rejectUnauthorized !== undefined &&
    typeof endpoint.rejectUnauthorized !== "boolean"
  ) {
    throw new ProviderTransportError("invalid_config");
  }
  if (
    endpoint.caBase64 !== undefined &&
    typeof endpoint.caBase64 !== "string"
  ) {
    throw new ProviderTransportError("invalid_config");
  }
  return {
    host: endpoint.host,
    port: endpoint.port,
    servername: endpoint.servername,
    rejectUnauthorized: endpoint.rejectUnauthorized ?? true,
    caBase64: endpoint.caBase64,
  };
}

function decodeDataChunk(chunk: unknown): string | null {
  if (typeof chunk === "string") {
    return chunk;
  }
  if (chunk instanceof Uint8Array) {
    return new TextDecoder().decode(chunk);
  }
  if (isPlainRecord(chunk) && typeof chunk.data === "string") {
    return chunk.data;
  }
  return null;
}

function parseUsageFrame(
  raw: unknown,
  sessionId: SessionId,
): ProviderUsageEvent | null {
  if (!isPlainRecord(raw) || raw.type !== "usage") {
    return null;
  }
  if (!isNonEmptyString(raw.providerEventId)) {
    return null;
  }
  if (typeof raw.modality !== "string" || !MODALITY_SET.has(raw.modality)) {
    return null;
  }
  if (!isNonEmptyString(raw.tariffId)) {
    return null;
  }
  if (!isNonEmptyString(raw.tariffEffectiveDate)) {
    return null;
  }
  if (
    !isNonEmptyString(raw.occurredAtServer) ||
    !Number.isFinite(Date.parse(raw.occurredAtServer))
  ) {
    return null;
  }
  if (
    typeof raw.chargeUsd !== "number" ||
    !Number.isFinite(raw.chargeUsd) ||
    raw.chargeUsd < 0
  ) {
    return null;
  }
  if (raw.sessionId !== undefined && raw.sessionId !== sessionId) {
    // A provider frame claiming another session is never attributed here.
    return null;
  }
  return {
    providerEventId: raw.providerEventId,
    sessionId,
    modality: raw.modality as Modality,
    tariffId: raw.tariffId,
    tariffEffectiveDate: raw.tariffEffectiveDate,
    occurredAtServer: raw.occurredAtServer,
    chargeUsd: raw.chargeUsd,
  };
}

function isProviderTlsSocket(value: unknown): value is ProviderTlsSocket {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as { write?: unknown }).write === "function" &&
    typeof (value as { close?: unknown }).close === "function" &&
    typeof (value as { on?: unknown }).on === "function"
  );
}

function createDefaultTlsSocketFactory(): ProviderTlsSocketFactory {
  return (endpoint: ProviderTlsEndpoint): Promise<ProviderTlsSocket> => {
    return new Promise<ProviderTlsSocket>((resolve, reject) => {
      const socket = tlsConnect({
        host: endpoint.host,
        port: endpoint.port,
        servername: endpoint.servername,
        rejectUnauthorized: endpoint.rejectUnauthorized ?? true,
        ca:
          endpoint.caBase64 === undefined
            ? undefined
            : Buffer.from(endpoint.caBase64, "base64"),
      });
      socket.once("secureConnect", () => {
        const wrapped: ProviderTlsSocket = {
          write(chunk: Uint8Array): Promise<void> {
            return new Promise<void>((writeResolve, writeReject) => {
              socket.write(Buffer.from(chunk), (error) => {
                if (error) {
                  writeReject(error);
                  return;
                }
                writeResolve();
              });
            });
          },
          close(): Promise<void> {
            return new Promise<void>((closeResolve) => {
              socket.once("close", () => closeResolve());
              socket.end();
            });
          },
          destroy(): void {
            socket.destroy();
          },
          on(event, listener) {
            socket.on(event, listener as never);
          },
          off(event, listener) {
            socket.off(event, listener as never);
          },
          removeListener(event, listener) {
            socket.removeListener(event, listener as never);
          },
        };
        resolve(wrapped);
      });
      socket.once("error", (error) => {
        socket.destroy();
        reject(error);
      });
    });
  };
}

/**
 * Server-owned TLS provider transport. Construction fails closed when the
 * runtime is not server-side or when configuration/dependencies are invalid.
 */
export class TlsProviderTransport implements ProviderTransportSeam {
  readonly #endpoint: ProviderTlsEndpoint;
  readonly #environment: Readonly<Record<string, string | undefined>>;
  readonly #credentialKey: string;
  readonly #socketFactory: ProviderTlsSocketFactory;
  readonly #clock: Clock;
  readonly #scheduler: Scheduler;
  readonly #onTerminalConnectionLoss: (
    sessionId: SessionId,
  ) => void | Promise<void>;
  readonly #connections = new Map<string, InternalConnection>();
  #providerSequence = 0;

  constructor(options: TlsProviderTransportOptions) {
    if (isBrowserGlobalPresent()) {
      throw new ProviderTransportError("server_only");
    }
    if (typeof options !== "object" || options === null) {
      throw new ProviderTransportError("invalid_config");
    }
    this.#endpoint = normalizeEndpoint(options.endpoint);
    if (
      options.environment !== undefined &&
      (typeof options.environment !== "object" || options.environment === null)
    ) {
      throw new ProviderTransportError("invalid_config");
    }
    this.#environment = options.environment ?? process.env;
    if (
      options.credentialKey !== undefined &&
      !isNonEmptyString(options.credentialKey)
    ) {
      throw new ProviderTransportError("invalid_config");
    }
    this.#credentialKey = options.credentialKey ?? PROVIDER_CREDENTIAL_ENV_KEY;
    if (
      options.socketFactory !== undefined &&
      typeof options.socketFactory !== "function"
    ) {
      throw new ProviderTransportError("invalid_config");
    }
    this.#socketFactory =
      options.socketFactory ?? createDefaultTlsSocketFactory();
    if (
      typeof options.clock !== "object" ||
      options.clock === null ||
      typeof options.clock.nowServer !== "function"
    ) {
      throw new ProviderTransportError("invalid_config");
    }
    if (
      typeof options.scheduler !== "object" ||
      options.scheduler === null ||
      typeof options.scheduler.schedule !== "function"
    ) {
      throw new ProviderTransportError("invalid_config");
    }
    if (typeof options.onTerminalConnectionLoss !== "function") {
      throw new ProviderTransportError("invalid_config");
    }
    this.#clock = options.clock;
    this.#scheduler = options.scheduler;
    this.#onTerminalConnectionLoss = options.onTerminalConnectionLoss;
  }

  async open(
    request: ProviderOpenRequest,
  ): Promise<ProviderTransportSession> {
    if (!isWellFormedOpenRequest(request)) {
      throw new ProviderTransportError("open_request_invalid");
    }
    const credential = this.#readCredential();
    const providerSessionId = `provider-session-${(this.#providerSequence += 1)}`;
    const session: ProviderTransportSession = {
      providerSessionId,
      connectionState: "reconnecting",
    };

    let socket: ProviderTlsSocket | null = null;
    const openWork = (async (): Promise<ProviderTlsSocket> => {
      const created = await this.#socketFactory(this.#endpoint);
      if (!isProviderTlsSocket(created)) {
        throw new ProviderTransportError("open_failed");
      }
      socket = created;
      let lostDuringOpen = false;
      const onOpenClose = (): void => {
        lostDuringOpen = true;
      };
      const onOpenError = (): void => {
        lostDuringOpen = true;
      };
      created.on("close", onOpenClose);
      created.on("error", onOpenError);
      try {
        await created.write(
          encodeFrame({
            type: "open",
            sessionId: request.sessionId,
            modalities: [...request.modalities],
            authorization: credential,
          }),
        );
      } finally {
        detachSocketListener(created, "close", onOpenClose);
        detachSocketListener(created, "error", onOpenError);
      }
      if (lostDuringOpen) {
        throw new ProviderTransportError("connection_lost");
      }
      return created;
    })();

    let openedSocket: ProviderTlsSocket;
    try {
      openedSocket = await this.#withTimeout(
        openWork,
        PROVIDER_OPEN_TIMEOUT_MS,
        "open_timeout",
        () => destroySocket(socket),
      );
    } catch (error) {
      destroySocket(socket);
      this.#notifyTerminal(request.sessionId);
      throw this.#normalizeOpenError(error);
    }

    const connection: InternalConnection = {
      sessionId: request.sessionId,
      providerSessionId,
      session,
      socket: openedSocket,
      usageQueue: [],
      buffer: "",
      closing: false,
      closed: false,
      terminalNotified: false,
      listeners: [],
    };
    this.#attachListeners(connection);
    session.connectionState = "connected";
    this.#connections.set(providerSessionId, connection);
    return session;
  }

  async relay(
    session: ProviderTransportSession,
    envelope: RelayEnvelope,
  ): Promise<ProviderTransportRelayResult> {
    const connection = this.#requireConnection(session);
    if (!isWellFormedEnvelope(envelope)) {
      throw new ProviderTransportError("invalid_envelope");
    }
    if (connection.closing) {
      return { accepted: false, connectionState: "closed" };
    }
    if (connection.closed) {
      return {
        accepted: false,
        connectionState: connection.session.connectionState,
      };
    }
    if (connection.session.connectionState !== "connected") {
      this.#handleConnectionLoss(connection);
      return { accepted: false, connectionState: connection.session.connectionState };
    }

    let writePromise: Promise<void> | void;
    try {
      writePromise = connection.socket.write(
        encodeFrame({ type: "relay", envelope }),
      );
    } catch {
      return this.#failSend(connection);
    }

    try {
      await this.#withTimeout(
        Promise.resolve(writePromise),
        PROVIDER_SEND_TIMEOUT_MS,
        "send_timeout",
        () => destroySocket(connection.socket),
      );
    } catch {
      return this.#failSend(connection);
    }

    if (connection.closed || connection.session.connectionState !== "connected") {
      this.#handleConnectionLoss(connection);
      return { accepted: false, connectionState: "lost" };
    }
    return { accepted: true, connectionState: "connected" };
  }

  async close(session: ProviderTransportSession): Promise<void> {
    const connection = this.#requireConnection(session);
    if (connection.closed || connection.closing) {
      return;
    }
    connection.closing = true;
    try {
      await this.#withTimeout(
        Promise.resolve(connection.socket.close()),
        PROVIDER_CLOSE_TIMEOUT_MS,
        "close_timeout",
        () => destroySocket(connection.socket),
      );
    } catch (error) {
      destroySocket(connection.socket);
      connection.closing = false;
      connection.closed = true;
      connection.session.connectionState = "lost";
      this.#detachListeners(connection);
      if (!connection.terminalNotified) {
        connection.terminalNotified = true;
        this.#notifyTerminal(connection.sessionId);
      }
      if (
        isProviderTransportError(error) &&
        error.code === "close_timeout"
      ) {
        throw new ProviderTransportError("close_timeout");
      }
      throw new ProviderTransportError("close_failed");
    }
    connection.closing = false;
    connection.closed = true;
    connection.session.connectionState = "closed";
    this.#detachListeners(connection);
  }

  async observeUsage(
    session: ProviderTransportSession,
  ): Promise<ProviderUsageEvent[]> {
    const connection = this.#requireConnection(session);
    const events = connection.usageQueue.splice(0, connection.usageQueue.length);
    return events.map((event) => ({ ...event }));
  }

  /* --------------------------------------------------------------------- */
  /* Internal transport helpers                                            */
  /* --------------------------------------------------------------------- */

  #readCredential(): string {
    let raw: unknown;
    try {
      raw = this.#environment[this.#credentialKey];
    } catch {
      raw = undefined;
    }
    if (!isNonEmptyString(raw)) {
      throw new ProviderTransportError("credential_unavailable");
    }
    return raw;
  }

  #requireConnection(
    session: ProviderTransportSession,
  ): InternalConnection {
    if (!isWellFormedTransportSession(session)) {
      throw new ProviderTransportError("invalid_session");
    }
    const connection = this.#connections.get(session.providerSessionId);
    if (connection === undefined) {
      throw new ProviderTransportError("session_not_open");
    }
    return connection;
  }

  async #withTimeout<T>(
    work: Promise<T>,
    timeoutMs: number,
    timeoutCode: "open_timeout" | "send_timeout" | "close_timeout",
    onTimeout: () => void,
  ): Promise<T> {
    try {
      const now = this.#clock.nowServer();
      if (!(now instanceof Date) || !Number.isFinite(now.getTime())) {
        throw new ProviderTransportError(timeoutCode);
      }
    } catch {
      throw new ProviderTransportError(timeoutCode);
    }
    let task: ScheduledTask | null = null;
    const timeoutError = new ProviderTransportError(timeoutCode);
    let timer: Promise<never>;
    try {
      timer = new Promise<never>((_, reject) => {
        task = this.#scheduler.schedule(timeoutMs, () => {
          try {
            onTimeout();
          } catch {
            // Destroying the socket is best-effort; the timeout still rejects.
          }
          reject(timeoutError);
        });
      });
    } catch {
      throw timeoutError;
    }
    try {
      return await Promise.race([work, timer]);
    } finally {
      if (task !== null) {
        try {
          (task as ScheduledTask).cancel();
        } catch {
          // Cancelling a settled timeout is a no-op.
        }
      }
    }
  }

  #normalizeOpenError(error: unknown): ProviderTransportError {
    if (isProviderTransportError(error)) {
      return error;
    }
    return new ProviderTransportError("open_failed");
  }

  #attachListeners(connection: InternalConnection): void {
    const onData = (...args: unknown[]) => {
      this.#handleSocketData(connection, args[0]);
    };
    const onClose = () => {
      this.#handleSocketClosed(connection);
    };
    const onEnd = () => {
      this.#handleSocketClosed(connection);
    };
    const onError = () => {
      if (connection.closing) {
        return;
      }
      this.#handleConnectionLoss(connection);
    };
    this.#listen(connection, "data", onData);
    this.#listen(connection, "close", onClose);
    this.#listen(connection, "end", onEnd);
    this.#listen(connection, "error", onError);
  }

  #listen(
    connection: InternalConnection,
    event: ProviderTlsSocketEvent,
    listener: (...args: unknown[]) => void,
  ): void {
    connection.socket.on(event, listener);
    connection.listeners.push({ event, listener });
  }

  #detachListeners(connection: InternalConnection): void {
    const socket = connection.socket;
    for (const entry of connection.listeners) {
      try {
        if (typeof socket.off === "function") {
          socket.off(entry.event, entry.listener);
        } else if (typeof socket.removeListener === "function") {
          socket.removeListener(entry.event, entry.listener);
        }
      } catch {
        // Detaching listeners is best-effort during close.
      }
    }
    connection.listeners.length = 0;
  }

  #handleSocketData(connection: InternalConnection, chunk: unknown): void {
    if (connection.closing || connection.closed) {
      return;
    }
    const text = decodeDataChunk(chunk);
    if (text === null) {
      return;
    }
    connection.buffer += text;
    let newlineIndex = connection.buffer.indexOf("\n");
    while (newlineIndex >= 0) {
      const line = connection.buffer.slice(0, newlineIndex);
      connection.buffer = connection.buffer.slice(newlineIndex + 1);
      if (line.trim().length > 0) {
        let parsed: unknown;
        try {
          parsed = JSON.parse(line) as unknown;
        } catch {
          parsed = null;
        }
        const usage = parseUsageFrame(parsed, connection.sessionId);
        if (usage !== null) {
          connection.usageQueue.push(usage);
        }
      }
      newlineIndex = connection.buffer.indexOf("\n");
    }
    // Bound the transient buffer so a hostile/oversized frame cannot grow
    // without limit; no raw media is ever retained.
    if (connection.buffer.length > 65_536) {
      connection.buffer = "";
    }
  }

  #handleSocketClosed(connection: InternalConnection): void {
    if (connection.closing) {
      connection.closed = true;
      connection.session.connectionState = "closed";
      return;
    }
    this.#handleConnectionLoss(connection);
  }

  #handleConnectionLoss(connection: InternalConnection): void {
    if (connection.closed || connection.closing) {
      return;
    }
    connection.closed = true;
    connection.session.connectionState = "lost";
    this.#detachListeners(connection);
    destroySocket(connection.socket);
    if (!connection.terminalNotified) {
      connection.terminalNotified = true;
      this.#notifyTerminal(connection.sessionId);
    }
  }

  #failSend(connection: InternalConnection): ProviderTransportRelayResult {
    connection.session.connectionState = "lost";
    if (!connection.terminalNotified) {
      connection.terminalNotified = true;
      connection.closed = true;
      this.#detachListeners(connection);
      destroySocket(connection.socket);
      this.#notifyTerminal(connection.sessionId);
    }
    return { accepted: false, connectionState: "lost" };
  }

  #notifyTerminal(sessionId: SessionId): void {
    try {
      const result = this.#onTerminalConnectionLoss(sessionId);
      if (result !== undefined && typeof (result as Promise<void>).catch === "function") {
        void (result as Promise<void>).catch(() => {});
      }
    } catch {
      // Terminal handling failure never fabricates an accepted relay result.
    }
  }
}

function detachSocketListener(
  socket: ProviderTlsSocket,
  event: ProviderTlsSocketEvent,
  listener: (...args: unknown[]) => void,
): void {
  try {
    if (typeof socket.off === "function") {
      socket.off(event, listener);
    } else if (typeof socket.removeListener === "function") {
      socket.removeListener(event, listener);
    }
  } catch {
    // Removing a listener from a broken socket is best-effort.
  }
}

function destroySocket(socket: ProviderTlsSocket | null): void {
  if (socket === null) {
    return;
  }
  try {
    if (typeof socket.destroy === "function") {
      socket.destroy();
      return;
    }
    void Promise.resolve(socket.close()).catch(() => {});
  } catch {
    // Destroying a broken socket is best-effort.
  }
}

/** Constructs the server-owned TLS provider transport. */
export function createTlsProviderTransport(
  options: TlsProviderTransportOptions,
): TlsProviderTransport {
  return new TlsProviderTransport(options);
}
