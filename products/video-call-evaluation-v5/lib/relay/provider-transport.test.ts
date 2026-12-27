import { afterEach, describe, expect, it, vi } from "vitest";

import type { Clock, ProviderOpenRequest, RelayEnvelope } from "../contracts";
import { ManualScheduler } from "../session/scheduler";
import {
  PROVIDER_CLOSE_TIMEOUT_MS,
  PROVIDER_CREDENTIAL_ENV_KEY,
  PROVIDER_OPEN_TIMEOUT_MS,
  PROVIDER_SEND_TIMEOUT_MS,
  createTlsProviderTransport,
} from "./provider-transport";
import type {
  ProviderTlsSocket,
  ProviderTlsSocketEvent,
} from "./provider-transport";
import {
  ProviderTransportError,
  isProviderTransportError,
} from "./provider-errors";

type SocketListener = (...args: unknown[]) => void;

class FakeTlsSocket implements ProviderTlsSocket {
  readonly writes: string[] = [];
  readonly listeners = new Map<ProviderTlsSocketEvent, Set<SocketListener>>();
  writeImpl: ((chunk: Uint8Array) => Promise<void> | void) | null = null;
  closeImpl: (() => Promise<void> | void) | null = null;
  destroyCalls = 0;
  closeCalls = 0;

  write(chunk: Uint8Array): Promise<void> | void {
    this.writes.push(new TextDecoder().decode(chunk));
    if (this.writeImpl !== null) {
      return this.writeImpl(chunk);
    }
    return undefined;
  }

  close(): Promise<void> | void {
    this.closeCalls += 1;
    if (this.closeImpl !== null) {
      return this.closeImpl();
    }
    return undefined;
  }

  destroy(): void {
    this.destroyCalls += 1;
  }

  on(event: ProviderTlsSocketEvent, listener: SocketListener): void {
    const set = this.listeners.get(event) ?? new Set<SocketListener>();
    set.add(listener);
    this.listeners.set(event, set);
  }

  off(event: ProviderTlsSocketEvent, listener: SocketListener): void {
    this.listeners.get(event)?.delete(listener);
  }

  removeListener(event: ProviderTlsSocketEvent, listener: SocketListener): void {
    this.off(event, listener);
  }

  emit(event: ProviderTlsSocketEvent, ...args: unknown[]): void {
    for (const listener of [...(this.listeners.get(event) ?? [])]) {
      listener(...args);
    }
  }

  decodedWrites(): Array<Record<string, unknown>> {
    return this.writes.flatMap((text) =>
      text
        .split("\n")
        .filter((line) => line.trim().length > 0)
        .map((line) => JSON.parse(line) as Record<string, unknown>),
    );
  }
}

const NOW = new Date("2026-03-02T09:00:00.000Z");

function createClock(initial: Date): {
  clock: Clock;
  advance(ms: number): void;
} {
  let current = initial.getTime();
  return {
    clock: { nowServer: () => new Date(current) },
    advance(ms: number) {
      current += ms;
    },
  };
}

const ENDPOINT = {
  host: "placeholder-provider.invalid",
  port: 443,
  servername: "placeholder-provider.invalid",
} as const;

function createTransportFixture(options: {
  environment?: Record<string, string | undefined>;
} = {}) {
  const time = createClock(NOW);
  const scheduler = new ManualScheduler(time.clock);
  const sockets: FakeTlsSocket[] = [];
  const socketFactory = vi.fn(() => {
    const socket = new FakeTlsSocket();
    sockets.push(socket);
    return socket;
  });
  const terminalCalls: string[] = [];
  const transport = createTlsProviderTransport({
    endpoint: { ...ENDPOINT },
    environment:
      options.environment ?? {
        [PROVIDER_CREDENTIAL_ENV_KEY]: "placeholder-credential",
      },
    socketFactory,
    clock: time.clock,
    scheduler,
    onTerminalConnectionLoss: (sessionId) => {
      terminalCalls.push(sessionId);
    },
  });
  return {
    transport,
    sockets,
    socketFactory,
    terminalCalls,
    time,
    scheduler,
    advance(ms: number) {
      time.advance(ms);
      return scheduler.runDue();
    },
    lastSocket: () => sockets[sockets.length - 1],
  };
}

function envelope(overrides: Partial<RelayEnvelope> = {}): RelayEnvelope {
  return {
    kind: "audio",
    sourceKind: "microphone",
    authorizationGeneration: 1,
    sequence: 1,
    payload: { mimeType: "audio/pcm", data: "AAECAwQ=" },
    ...overrides,
  };
}

const OPEN_REQUEST: ProviderOpenRequest = {
  sessionId: "placeholder-session-1",
  modalities: ["audio", "visual"],
};

async function rejection(promise: Promise<unknown>): Promise<unknown> {
  try {
    await promise;
  } catch (error) {
    return error;
  }
  throw new Error("expected promise to reject");
}


function expectTransportError(fn: () => unknown, code: string): void {
  try {
    fn();
  } catch (error) {
    expect(isProviderTransportError(error)).toBe(true);
    if (isProviderTransportError(error)) {
      expect(error.code).toBe(code);
    }
    return;
  }
  throw new Error(`expected ProviderTransportError(${code})`);
}

const ORIGINAL_WINDOW = (globalThis as { window?: unknown }).window;

afterEach(() => {
  const scope = globalThis as { window?: unknown };
  if (ORIGINAL_WINDOW === undefined) {
    delete scope.window;
  } else {
    scope.window = ORIGINAL_WINDOW;
  }
});

describe("TlsProviderTransport: configuration and open", () => {
  it("exports the contractual timeout bounds", () => {
    expect(PROVIDER_OPEN_TIMEOUT_MS).toBe(10_000);
    expect(PROVIDER_CLOSE_TIMEOUT_MS).toBe(10_000);
    expect(PROVIDER_SEND_TIMEOUT_MS).toBe(5_000);
  });

  it("opens a server-owned TLS session and sends the handshake over the socket", async () => {
    const fixture = createTransportFixture();

    const session = await fixture.transport.open({
      sessionId: OPEN_REQUEST.sessionId,
      modalities: [...OPEN_REQUEST.modalities],
    });

    expect(session).toMatchObject({
      providerSessionId: "provider-session-1",
      connectionState: "connected",
    });
    expect(fixture.socketFactory).toHaveBeenCalledTimes(1);
    expect(fixture.socketFactory).toHaveBeenCalledWith({
      ...ENDPOINT,
      rejectUnauthorized: true,
      caBase64: undefined,
    });
    const socket = fixture.lastSocket();
    expect(socket.writes).toHaveLength(1);
    expect(socket.decodedWrites()[0]).toEqual({
      type: "open",
      sessionId: OPEN_REQUEST.sessionId,
      modalities: ["audio", "visual"],
      authorization: "placeholder-credential",
    });
    expect(fixture.terminalCalls).toEqual([]);
  });

  it("fails closed when the provider credential is absent from the server environment", async () => {
    const fixture = createTransportFixture({ environment: {} });
    const error = await rejection(fixture.transport.open(OPEN_REQUEST));
    expect(isProviderTransportError(error)).toBe(true);
    expect((error as ProviderTransportError).code).toBe("credential_unavailable");
    expect(fixture.socketFactory).not.toHaveBeenCalled();
    expect(fixture.terminalCalls).toEqual([]);
  });

  it("rejects malformed open requests before any socket construction", async () => {
    const fixture = createTransportFixture();
    for (const request of [
      { sessionId: "", modalities: ["audio"] },
      { sessionId: "placeholder-session-1", modalities: [] },
      { sessionId: "placeholder-session-1", modalities: ["video"] },
      { sessionId: "placeholder-session-1", modalities: ["audio", "audio"] },
    ]) {
      const error = await rejection(
        fixture.transport.open(request as never),
      );
      expect((error as ProviderTransportError).code).toBe("open_request_invalid");
    }
    expect(fixture.socketFactory).not.toHaveBeenCalled();
  });

  it("times out open at 10,000 ms, destroys the socket, and handles terminal loss", async () => {
    const fixture = createTransportFixture();
    fixture.socketFactory.mockImplementation(() => {
      const socket = new FakeTlsSocket();
      socket.writeImpl = () => new Promise<void>(() => {});
      fixture.sockets.push(socket);
      return socket;
    });

    let settled = false;
    const pending = fixture.transport.open(OPEN_REQUEST).then(
      () => {
        settled = true;
        return "resolved" as const;
      },
      (error: unknown) => {
        settled = true;
        return error;
      },
    );
    await Promise.resolve();
    expect(settled).toBe(false);

    expect(fixture.advance(PROVIDER_OPEN_TIMEOUT_MS - 1)).toBe(0);
    await Promise.resolve();
    expect(settled).toBe(false);

    expect(fixture.advance(1)).toBe(1);
    const outcome = await pending;
    expect(settled).toBe(true);
    expect(isProviderTransportError(outcome)).toBe(true);
    expect((outcome as ProviderTransportError).code).toBe("open_timeout");
    expect(fixture.lastSocket().destroyCalls).toBeGreaterThanOrEqual(1);
    expect(fixture.terminalCalls).toEqual([OPEN_REQUEST.sessionId]);
  });

  it("fails closed when the transport is constructed in a browser runtime", () => {
    const scope = globalThis as { window?: unknown };
    scope.window = {};
    try {
      expectTransportError(() => createTransportFixture(), "server_only");
    } finally {
      delete scope.window;
    }
  });

  it("rejects invalid TLS configuration", () => {
    const time = createClock(NOW);
    const scheduler = new ManualScheduler(time.clock);
    expectTransportError(
      () =>
        createTlsProviderTransport({
          endpoint: { host: "", port: 443, servername: "placeholder" },
          clock: time.clock,
          scheduler,
          onTerminalConnectionLoss: () => {},
        }),
      "invalid_config",
    );
    expectTransportError(
      () =>
        createTlsProviderTransport({
          endpoint: { ...ENDPOINT, port: 0 },
          clock: time.clock,
          scheduler,
          onTerminalConnectionLoss: () => {},
        }),
      "invalid_config",
    );
    expectTransportError(
      () =>
        createTlsProviderTransport({
          endpoint: { ...ENDPOINT },
          clock: time.clock,
          scheduler,
          onTerminalConnectionLoss: undefined as never,
        }),
      "invalid_config",
    );
  });
});

describe("TlsProviderTransport: relay send, timeout, and no retry", () => {
  it("sends an envelope once and reports connected acceptance", async () => {
    const fixture = createTransportFixture();
    const session = await fixture.transport.open(OPEN_REQUEST);

    const result = await fixture.transport.relay(session, envelope());

    expect(result).toEqual({ accepted: true, connectionState: "connected" });
    const socket = fixture.lastSocket();
    expect(socket.writes).toHaveLength(2);
    expect(socket.decodedWrites()[1]).toMatchObject({
      type: "relay",
      envelope: {
        kind: "audio",
        sourceKind: "microphone",
        authorizationGeneration: 1,
        sequence: 1,
      },
    });
  });

  it("times out a send at 5,000 ms, does not retry, and never fabricates success", async () => {
    const fixture = createTransportFixture();
    const session = await fixture.transport.open(OPEN_REQUEST);
    const socket = fixture.lastSocket();
    socket.writeImpl = () => new Promise<void>(() => {});

    let settled = false;
    const pending = fixture.transport.relay(session, envelope()).then((value) => {
      settled = true;
      return value;
    });
    await Promise.resolve();
    expect(settled).toBe(false);

    expect(fixture.advance(PROVIDER_SEND_TIMEOUT_MS - 1)).toBe(0);
    await Promise.resolve();
    expect(settled).toBe(false);

    expect(fixture.advance(1)).toBe(1);
    const result = await pending;
    expect(result).toEqual({ accepted: false, connectionState: "lost" });
    expect(settled).toBe(true);
    // One handshake write plus exactly one relay write: never retried.
    expect(socket.writes).toHaveLength(2);
    expect(fixture.terminalCalls).toEqual([OPEN_REQUEST.sessionId]);
    expect(session.connectionState).toBe("lost");

    const after = await fixture.transport.relay(session, envelope());
    expect(after).toEqual({ accepted: false, connectionState: "lost" });
    expect(socket.writes).toHaveLength(2);
  });

  it("returns a lost result once on send failure without retrying or leaking credentials", async () => {
    const fixture = createTransportFixture();
    const session = await fixture.transport.open(OPEN_REQUEST);
    const socket = fixture.lastSocket();
    socket.writeImpl = () =>
      Promise.reject(
        new Error("placeholder socket failure credential=placeholder-credential"),
      );

    const result = await fixture.transport.relay(session, envelope());

    expect(result).toEqual({ accepted: false, connectionState: "lost" });
    expect(socket.writes).toHaveLength(2);
    expect(fixture.terminalCalls).toEqual([OPEN_REQUEST.sessionId]);
    expect(session.connectionState).toBe("lost");
    expect(JSON.stringify(result)).not.toContain("placeholder-credential");
  });

  it("rejects invalid envelopes, invalid sessions, and unknown sessions", async () => {
    const fixture = createTransportFixture();
    const session = await fixture.transport.open(OPEN_REQUEST);
    const socket = fixture.lastSocket();

    const badEnvelope = await rejection(
      fixture.transport.relay(
        session,
        envelope({ payload: { mimeType: "", data: "AAEC" } }),
      ),
    );
    expect((badEnvelope as ProviderTransportError).code).toBe("invalid_envelope");

    const badSession = await rejection(
      fixture.transport.relay(null as never, envelope()),
    );
    expect((badSession as ProviderTransportError).code).toBe("invalid_session");

    const unknownSession = await rejection(
      fixture.transport.relay(
        { providerSessionId: "missing-provider", connectionState: "connected" },
        envelope(),
      ),
    );
    expect((unknownSession as ProviderTransportError).code).toBe("session_not_open");
    expect(socket.writes).toHaveLength(1);
  });
});

describe("TlsProviderTransport: close and connection loss", () => {
  it("closes normally within the 10,000 ms bound and is idempotent", async () => {
    const fixture = createTransportFixture();
    const session = await fixture.transport.open(OPEN_REQUEST);
    const socket = fixture.lastSocket();

    await fixture.transport.close(session);
    expect(session.connectionState).toBe("closed");
    expect(socket.closeCalls).toBe(1);
    expect(fixture.terminalCalls).toEqual([]);

    await fixture.transport.close(session);
    expect(socket.closeCalls).toBe(1);
  });

  it("times out close at 10,000 ms and destroys the socket", async () => {
    const fixture = createTransportFixture();
    const session = await fixture.transport.open(OPEN_REQUEST);
    const socket = fixture.lastSocket();
    socket.closeImpl = () => new Promise<void>(() => {});

    let settled = false;
    const pending = fixture.transport.close(session).then(
      () => {
        settled = true;
        return "resolved" as const;
      },
      (error: unknown) => {
        settled = true;
        return error;
      },
    );
    await Promise.resolve();
    expect(settled).toBe(false);
    expect(fixture.advance(PROVIDER_CLOSE_TIMEOUT_MS - 1)).toBe(0);
    await Promise.resolve();
    expect(settled).toBe(false);
    expect(fixture.advance(1)).toBe(1);

    const error = await pending;
    expect(isProviderTransportError(error)).toBe(true);
    expect((error as ProviderTransportError).code).toBe("close_timeout");
    expect(socket.destroyCalls).toBeGreaterThanOrEqual(1);
    expect(session.connectionState).toBe("lost");
    expect(fixture.terminalCalls).toEqual([OPEN_REQUEST.sessionId]);
  });

  it("handles socket close and error events as terminal connection loss exactly once", async () => {
    for (const event of ["close", "error"] as const) {
      const fixture = createTransportFixture();
      const session = await fixture.transport.open(OPEN_REQUEST);
      const socket = fixture.lastSocket();

      if (event === "error") {
        socket.emit("error", new Error("placeholder socket error"));
      } else {
        socket.emit("close");
      }

      expect(session.connectionState).toBe("lost");
      expect(fixture.terminalCalls).toEqual([OPEN_REQUEST.sessionId]);
      expect(socket.destroyCalls).toBeGreaterThanOrEqual(1);

      socket.emit("close");
      socket.emit("error", new Error("second placeholder failure"));
      expect(fixture.terminalCalls).toEqual([OPEN_REQUEST.sessionId]);

      const result = await fixture.transport.relay(session, envelope());
      expect(result).toEqual({ accepted: false, connectionState: "lost" });
      expect(socket.writes).toHaveLength(1);
    }
  });
});

describe("TlsProviderTransport: server-observed usage observation", () => {
  it("queues valid usage frames bound to the session and drains them once", async () => {
    const fixture = createTransportFixture();
    const session = await fixture.transport.open(OPEN_REQUEST);
    const socket = fixture.lastSocket();
    const validFrame = JSON.stringify({
      type: "usage",
      providerEventId: "provider-event-1",
      modality: "audio",
      tariffId: "placeholder-tariff",
      tariffEffectiveDate: "2026-03-01",
      occurredAtServer: NOW.toISOString(),
      chargeUsd: 0.01,
    });
    const wrongSessionFrame = JSON.stringify({
      type: "usage",
      sessionId: "other-session",
      providerEventId: "provider-event-2",
      modality: "audio",
      tariffId: "placeholder-tariff",
      tariffEffectiveDate: "2026-03-01",
      occurredAtServer: NOW.toISOString(),
      chargeUsd: 0.02,
    });
    const malformed = "{not-json";
    const mediaFrame = JSON.stringify({
      type: "frame",
      bytes: "raw-media-placeholder",
    });

    // Deliver the valid frame split across two data events plus noise.
    socket.emit("data", validFrame.slice(0, 12));
    socket.emit(
      "data",
      `${validFrame.slice(12)}\n${wrongSessionFrame}\n${malformed}\n${mediaFrame}\n`,
    );

    const first = await fixture.transport.observeUsage(session);
    expect(first).toEqual([
      {
        providerEventId: "provider-event-1",
        sessionId: OPEN_REQUEST.sessionId,
        modality: "audio",
        tariffId: "placeholder-tariff",
        tariffEffectiveDate: "2026-03-01",
        occurredAtServer: NOW.toISOString(),
        chargeUsd: 0.01,
      },
    ]);
    expect(JSON.stringify(first)).not.toContain("raw-media-placeholder");
    await expect(fixture.transport.observeUsage(session)).resolves.toEqual([]);
  });
});
