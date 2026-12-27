import { describe, expect, it } from "vitest";

import type {
  BrowserMediaEnvironment,
  BrowserMediaStreamLike,
  BrowserMediaTrackLike,
  CaptureAuthorityPort,
  CaptureAuthorizationContext,
} from "../capture";
import { createCaptureController } from "../capture";
import { createHarness, createSession } from "../../tests/support/session-authority-harness";
import { createRelayGate } from "./relay-gate";
import { createRelaySourceRegistry } from "./source-state";
import { createRelayGateway } from "./gateway";
import { createProviderAdapter } from "./provider-adapter";
import {
  createTlsProviderTransport,
  type ProviderTlsSocket,
} from "./provider-transport";
import {
  createTerminalConnectionLossHandler,
} from "./terminal";
import { isRelayGatewayError } from "./errors";

class FakeTrack implements BrowserMediaTrackLike {
  readonly kind = "audio";
  readyState = "live";
  stopCalls = 0;
  readonly listeners = new Set<() => void>();

  stop(): void {
    this.stopCalls += 1;
    this.readyState = "ended";
  }

  addEventListener(_type: "ended", listener: () => void): void {
    this.listeners.add(listener);
  }

  removeEventListener(_type: "ended", listener: () => void): void {
    this.listeners.delete(listener);
  }
}

class FakeStream implements BrowserMediaStreamLike {
  constructor(readonly tracks: FakeTrack[]) {}
  getTracks(): readonly BrowserMediaTrackLike[] {
    return this.tracks;
  }
}

class FakeMediaEnvironment implements BrowserMediaEnvironment {
  readonly tracks = [new FakeTrack()];
  readonly streams: FakeStream[] = [];

  requestUserMedia(): Promise<BrowserMediaStreamLike> {
    const stream = new FakeStream(this.tracks);
    this.streams.push(stream);
    return Promise.resolve(stream);
  }

  requestDisplayMedia(): Promise<BrowserMediaStreamLike> {
    return this.requestUserMedia();
  }

  getTracks(stream: BrowserMediaStreamLike): readonly BrowserMediaTrackLike[] {
    return stream.getTracks();
  }

  stopTrack(track: BrowserMediaTrackLike): void {
    track.stop();
  }

  subscribeTrackEnded(
    track: BrowserMediaTrackLike,
    listener: () => void,
  ): () => void {
    const fakeTrack = track as FakeTrack;
    fakeTrack.addEventListener("ended", listener);
    return () => fakeTrack.removeEventListener("ended", listener);
  }
}

class FakeSocket implements ProviderTlsSocket {
  readonly writes: string[] = [];
  readonly listeners = new Map<string, Set<(...args: unknown[]) => void>>();
  writeImpl: ((chunk: Uint8Array) => Promise<void> | void) | null = null;
  destroyed = 0;

  write(chunk: Uint8Array): Promise<void> | void {
    this.writes.push(new TextDecoder().decode(chunk));
    if (this.writeImpl !== null) {
      return this.writeImpl(chunk);
    }
    return undefined;
  }

  close(): Promise<void> | void {
    return undefined;
  }

  destroy(): void {
    this.destroyed += 1;
  }

  on(event: string, listener: (...args: unknown[]) => void): void {
    const set = this.listeners.get(event) ?? new Set();
    set.add(listener);
    this.listeners.set(event, set);
  }

  off(event: string, listener: (...args: unknown[]) => void): void {
    this.listeners.get(event)?.delete(listener);
  }

  removeListener(event: string, listener: (...args: unknown[]) => void): void {
    this.off(event, listener);
  }

  emit(event: string, ...args: unknown[]): void {
    for (const listener of [...(this.listeners.get(event) ?? [])]) {
      listener(...args);
    }
  }

  writeCount(): number {
    return this.writes.length;
  }
}

function createIntegrationFixture(options: {
  failRelayWrite?: boolean;
} = {}) {
  const harness = createHarness();
  const gate = createRelayGate();
  const registry = createRelaySourceRegistry();
  const sockets: FakeSocket[] = [];
  const socketFactory = () => {
    const socket = new FakeSocket();
    if (options.failRelayWrite === true) {
      socket.writeImpl = (chunk) => {
        const frame = JSON.parse(new TextDecoder().decode(chunk)) as {
          type?: string;
        };
        if (frame.type === "relay") {
          return Promise.reject(new Error("placeholder connection loss"));
        }
        return undefined;
      };
    }
    sockets.push(socket);
    return socket;
  };
  const terminalHandler = createTerminalConnectionLossHandler({
    authority: harness.authority,
    openRelayGate: (sessionId) => gate.open(sessionId),
    clock: harness.time.clock,
    logger: harness.logger,
    metrics: harness.metrics,
  });
  const transport = createTlsProviderTransport({
    endpoint: {
      host: "placeholder-provider.invalid",
      port: 443,
      servername: "placeholder-provider.invalid",
    },
    environment: { REHEARSAL_PROVIDER_API_KEY: "placeholder-credential" },
    socketFactory,
    clock: harness.time.clock,
    scheduler: harness.scheduler,
    onTerminalConnectionLoss: terminalHandler,
  });
  const adapter = createProviderAdapter("production", transport, {
    readinessVerifier: {
      verify: (input) =>
        harness.readiness({
          durationMinutes: input.durationMinutes,
          serverNow: input.serverNow,
        }),
    },
    bindingContext: {
      organizationId: "placeholder-org",
      projectId: "placeholder-project",
      modelId: "placeholder-model",
      transport: "placeholder-transport",
    },
    supportedModalities: ["audio", "visual"],
  });
  const gateway = createRelayGateway({
    authority: harness.authority,
    provider: adapter,
    sourceStates: registry,
    sessionAuthenticated: () => true,
    clock: harness.time.clock,
    logger: harness.logger,
    metrics: harness.metrics,
    relayGate: gate,
  });
  return {
    harness,
    gate,
    registry,
    transport,
    adapter,
    gateway,
    sockets,
    lastSocket: () => sockets[sockets.length - 1],
  };
}

function wireCapture(
  fixture: ReturnType<typeof createIntegrationFixture>,
  sessionId: string,
) {
  const subscribers = new Set<() => void>();
  const media = new FakeMediaEnvironment();
  const authority: CaptureAuthorityPort = {
    readContext(): CaptureAuthorizationContext | null {
      const projection = fixture.harness.authority.readSessionProjection(sessionId);
      if (projection === null) {
        return null;
      }
      return {
        sessionId,
        authorizationGeneration: projection.authorizationGeneration,
        selectionRevision: 0,
        phase: projection.phase,
        capturePermitted: true,
        sessionAuthorityCurrent: true,
        sourceSelections: projection.sourceSelections,
      };
    },
    subscribe(listener: () => void): () => void {
      subscribers.add(listener);
      return () => subscribers.delete(listener);
    },
  };
  const controller = createCaptureController({
    media,
    clock: fixture.harness.time.clock,
    scheduler: fixture.harness.scheduler,
    authority,
  });
  return {
    media,
    controller,
    notifyAuthorityChanged() {
      for (const listener of [...subscribers]) {
        listener();
      }
    },
  };
}

describe("Terminal provider connection failure", () => {
  it("opens the gate, revokes authority, stops capture via authoritative state, and safe-ends before settlement", async () => {
    const fixture = createIntegrationFixture({ failRelayWrite: true });
    const created = await createSession(fixture.harness);
    fixture.registry.setSourceState(created.sessionId, "microphone", "active", 0);
    fixture.registry.setSourceState(created.sessionId, "camera", "active", 0);
    const capture = wireCapture(fixture, created.sessionId);
    await capture.controller.begin("microphone", {
      trusted: true,
      userActivationActive: true,
    }, 0, 0);
    expect(capture.controller.stateOf("microphone")).toBe("active");
    expect(capture.media.tracks[0].stopCalls).toBe(0);

    const envelope = {
      kind: "audio" as const,
      sourceKind: "microphone" as const,
      authorizationGeneration: 0,
      sequence: 1,
      payload: { mimeType: "audio/pcm", data: "AAECAwQ=" },
    };
    await expect(
      fixture.gateway.accept(created.sessionId, 0, envelope),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isRelayGatewayError(error) &&
        error.reason === "provider_connection_lost" &&
        error.code === "relay_rejected",
    );

    // 1. Per-session relay gate is open and rejects without provider I/O.
    expect(fixture.gateway.isRelayGateOpen(created.sessionId)).toBe(true);
    const writesAfterFailure = fixture.lastSocket().writeCount();
    await expect(
      fixture.gateway.accept(created.sessionId, 1, {
        ...envelope,
        authorizationGeneration: 1,
        payload: { mimeType: "audio/pcm", data: "AAECAwQ=" },
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isRelayGatewayError(error) && error.reason === "relay_gate_open",
    );
    expect(fixture.lastSocket().writeCount()).toBe(writesAfterFailure);

    // 2. Relay authority is revoked and safe end happens before settlement.
    const record = fixture.harness.repository.getSession(created.sessionId);
    expect(record?.authorizationGeneration).toBe(1);
    expect(record?.phase).toBe("ending");
    expect(record?.settlementState).toBe("settling");
    const snapshot = await fixture.harness.authority.snapshot(
      created.sessionId,
      created.sessionCookie,
    );
    expect(snapshot.connectionStateHint).toBe("lost");
    expect(snapshot.phase).toBe("ending");
    expect(snapshot.settlementState).toBe("settling");

    // 3. Capture stops through the authoritative phase/generation change.
    capture.notifyAuthorityChanged();
    expect(capture.controller.stateOf("microphone")).toBe("blocked");
    expect(capture.media.tracks[0].stopCalls).toBe(1);
    expect(capture.controller.isRelayEligible("microphone")).toBe(false);

    // 4. Terminal handling is idempotent and never fabricates an accepted success.
    expect(fixture.harness.metrics.snapshot().totals.relay_terminations).toBe(1);
    const terminateEvents = fixture.harness.logSink
      .snapshot()
      .filter((event) => event.event === "relay.terminated");
    expect(terminateEvents).toHaveLength(1);
    expect(terminateEvents[0]).toMatchObject({
      event: "relay.terminated",
      phase: "ending",
      sourceState: "ended",
      outcome: "failure",
      failureClass: "terminal_connection_loss",
    });

    // 5. No raw media, capability, cookie, or hash reaches the logs.
    const logged = JSON.stringify(fixture.harness.logSink.snapshot());
    expect(logged).not.toContain("AAECAwQ=");
    expect(logged).not.toContain(created.capability);
    expect(logged).not.toContain(created.sessionCookie);
    expect(logged).not.toContain(created.recoveryCookie);
    expect(logged).not.toContain(record?.capabilityChainHeadHash ?? "never");
    expect(logged).not.toContain("placeholder-credential");
  });

  it("handles an unsolicited provider socket close after an accepted relay as terminal", async () => {
    const fixture = createIntegrationFixture();
    const created = await createSession(fixture.harness);
    fixture.registry.setSourceState(created.sessionId, "microphone", "active", 0);
    fixture.registry.setSourceState(created.sessionId, "camera", "active", 0);
    const capture = wireCapture(fixture, created.sessionId);
    await capture.controller.begin("microphone", {
      trusted: true,
      userActivationActive: true,
    }, 0, 0);

    const accepted = await fixture.gateway.accept(created.sessionId, 0, {
      kind: "audio",
      sourceKind: "microphone",
      authorizationGeneration: 0,
      sequence: 1,
      payload: { mimeType: "audio/pcm", data: "AAECAwQ=" },
    });
    expect(accepted).toEqual({ accepted: true, connectionState: "connected" });
    expect(
      fixture.harness.repository.getSession(created.sessionId)?.phase,
    ).toBe("active");

    fixture.lastSocket().emit("close");

    expect(fixture.gateway.isRelayGateOpen(created.sessionId)).toBe(true);
    expect(
      fixture.harness.repository.getSession(created.sessionId)?.phase,
    ).toBe("ending");
    expect(
      fixture.harness.repository.getSession(created.sessionId)?.settlementState,
    ).toBe("settling");
    expect(
      fixture.harness.repository.getSession(created.sessionId)
        ?.authorizationGeneration,
    ).toBe(1);
    capture.notifyAuthorityChanged();
    expect(capture.controller.stateOf("microphone")).toBe("blocked");
    expect(capture.media.tracks[0].stopCalls).toBe(1);
    expect(fixture.harness.metrics.snapshot().totals.relay_terminations).toBe(1);
  });
});
