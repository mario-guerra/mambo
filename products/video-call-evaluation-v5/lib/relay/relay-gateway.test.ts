import { describe, expect, it } from "vitest";

import type {
  ProviderAdapter,
  ProviderOpenRequest,
  ProviderTransport,
  ProviderTransportRelayResult,
  ProviderTransportSession,
  ProviderUsageEvent,
  RelayEnvelope,
} from "../contracts";
import { createHarness, createSession } from "../../tests/support/session-authority-harness";
import type { Harness } from "../../tests/support/session-authority-harness";
import { createProviderAdapter } from "./provider-adapter";
import { ProviderTransportError } from "./provider-errors";
import { RelayGatewayService, createRelayGateway } from "./gateway";
import { isRelayGatewayError } from "./errors";
import { RelaySourceRegistry, createRelaySourceRegistry } from "./source-state";

type RelayBehavior = (
  session: ProviderTransportSession,
  envelope: RelayEnvelope,
) => Promise<ProviderTransportRelayResult> | ProviderTransportRelayResult;

type OpenBehavior = (
  request: ProviderOpenRequest,
) => Promise<ProviderTransportSession> | ProviderTransportSession;

class MockProviderTransport implements ProviderTransport {
  readonly openCalls: ProviderOpenRequest[] = [];
  readonly openKeys: string[][] = [];
  readonly relayCalls: Array<{
    readonly session: ProviderTransportSession;
    readonly envelope: RelayEnvelope;
    readonly dataAtSend: string;
  }> = [];
  readonly closeCalls: ProviderTransportSession[] = [];
  openBehavior: OpenBehavior | null = null;
  relayBehavior: RelayBehavior | null = null;

  open(request: ProviderOpenRequest): Promise<ProviderTransportSession> {
    this.openCalls.push(request);
    this.openKeys.push(Object.keys(request));
    if (this.openBehavior !== null) {
      return Promise.resolve(this.openBehavior(request));
    }
    return Promise.resolve({
      providerSessionId: "provider-session-1",
      connectionState: "connected",
    });
  }

  relay(
    session: ProviderTransportSession,
    envelope: RelayEnvelope,
  ): Promise<ProviderTransportRelayResult> {
    this.relayCalls.push({
      session,
      envelope,
      dataAtSend: envelope.payload.data,
    });
    if (this.relayBehavior !== null) {
      return Promise.resolve(this.relayBehavior(session, envelope));
    }
    return Promise.resolve({ accepted: true, connectionState: "connected" });
  }

  close(session: ProviderTransportSession): Promise<void> {
    this.closeCalls.push(session);
    return Promise.resolve();
  }

  observeUsage(): Promise<ProviderUsageEvent[]> {
    return Promise.resolve([]);
  }
}

const PLACEHOLDER_BINDING = {
  organizationId: "placeholder-org",
  projectId: "placeholder-project",
  modelId: "placeholder-model",
  transport: "placeholder-transport",
} as const;

function audioEnvelope(overrides: Partial<RelayEnvelope> = {}): RelayEnvelope {
  return {
    kind: "audio",
    sourceKind: "microphone",
    authorizationGeneration: 0,
    sequence: 1,
    payload: { mimeType: "audio/pcm", data: "AAECAwQ=" },
    ...overrides,
  };
}

function visualEnvelope(
  sourceKind: "camera" | "screen",
  overrides: Partial<RelayEnvelope> = {},
): RelayEnvelope {
  return {
    kind: "visual",
    sourceKind,
    authorizationGeneration: 0,
    sequence: 2,
    payload: { mimeType: "image/jpeg", data: "BQYHCA==" },
    ...overrides,
  };
}

function createGatewayFixture(options: {
  harness?: Harness;
  readiness?: { verify: (input: { durationMinutes: number; serverNow: Date }) => unknown };
} = {}) {
  const harness = options.harness ?? createHarness();
  const registry = createRelaySourceRegistry();
  const transport = new MockProviderTransport();
  const verifier = {
    verify:
      options.readiness?.verify ??
      ((input: { durationMinutes: number; serverNow: Date }) =>
        harness.readiness({
          durationMinutes: input.durationMinutes as never,
          serverNow: input.serverNow,
        })),
  };
  const adapter: ProviderAdapter = createProviderAdapter(
    "production",
    transport,
    {
      readinessVerifier: verifier as never,
      bindingContext: { ...PLACEHOLDER_BINDING },
      supportedModalities: ["audio", "visual"],
    },
  );
  let authenticated = true;
  const gateway = createRelayGateway({
    authority: harness.authority,
    provider: adapter,
    sourceStates: registry,
    sessionAuthenticated: () => authenticated,
    clock: harness.time.clock,
    logger: harness.logger,
    metrics: harness.metrics,
  });
  return {
    harness,
    registry,
    transport,
    adapter,
    gateway,
    setAuthenticated(value: boolean) {
      authenticated = value;
    },
  };
}

function markAllSourcesActive(
  registry: RelaySourceRegistry,
  sessionId: string,
  generation?: number,
): void {
  for (const source of ["microphone", "camera", "screen"] as const) {
    registry.setSourceState(sessionId, source, "active", generation);
  }
}

async function expectRejection(
  gateway: RelayGatewayService,
  harness: Harness,
  transport: MockProviderTransport,
  sessionId: string,
  generation: number,
  envelope: RelayEnvelope,
  expectedReason: string,
): Promise<void> {
  const capabilityCountBefore = harness.repository.capabilityCount;
  const openCallsBefore = transport.openCalls.length;
  const relayCallsBefore = transport.relayCalls.length;
  try {
    await gateway.accept(sessionId, generation, envelope);
    throw new Error("expected relay rejection");
  } catch (error) {
    expect(isRelayGatewayError(error)).toBe(true);
    if (isRelayGatewayError(error)) {
      expect(error.code).toBe("relay_rejected");
      expect(error.failure.error.code).toBe("relay_rejected");
      expect(error.reason).toBe(expectedReason);
      expect(error.retryable).toBe(false);
      expect(error.failure.error.message).not.toContain("AAECAwQ=");
      expect(error.failure.error.message).not.toContain("BQYHCA==");
    }
  }
  expect(transport.openCalls.length).toBe(openCallsBefore);
  expect(transport.relayCalls.length).toBe(relayCallsBefore);
  expect(harness.repository.capabilityCount).toBe(capabilityCountBefore);
  expect(envelope.payload.data).toBe("");
}

describe("RelayGateway: authorized relay", () => {
  it("accepts an authorized microphone envelope, activates the session, and clears buffers", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);
    const capabilityCountBefore = fixture.harness.repository.capabilityCount;
    const capabilityHash = fixture.harness.repository.capabilityKernel.hash(
      created.capability,
    );
    const envelope = audioEnvelope();

    const response = await fixture.gateway.accept(
      created.sessionId,
      0,
      envelope,
    );

    expect(response).toEqual({
      accepted: true,
      connectionState: "connected",
    });
    expect(fixture.harness.repository.getSession(created.sessionId)?.phase).toBe(
      "active",
    );
    expect(fixture.transport.openCalls).toHaveLength(1);
    expect(fixture.transport.openCalls[0]).toEqual({
      sessionId: created.sessionId,
      modalities: ["audio", "visual"],
    });
    expect(fixture.transport.openKeys[0]).toEqual(["sessionId", "modalities"]);
    expect(fixture.transport.relayCalls).toHaveLength(1);
    expect(fixture.transport.relayCalls[0].dataAtSend).toBe("AAECAwQ=");
    // Both the caller's transient envelope and the adapter's normalized copy
    // are cleared after send.
    expect(envelope.payload.data).toBe("");
    expect(fixture.transport.relayCalls[0].envelope.payload.data).toBe("");
    // No capability is consumed per relay envelope.
    expect(fixture.harness.repository.capabilityCount).toBe(capabilityCountBefore);
    expect(fixture.harness.repository.getCapability(capabilityHash)?.consumed).toBe(
      false,
    );
  });

  it("accepts subsequent visual envelopes without reopening the provider session", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);

    await fixture.gateway.accept(created.sessionId, 0, audioEnvelope());
    const visual = visualEnvelope("camera");
    const response = await fixture.gateway.accept(
      created.sessionId,
      0,
      visual,
    );

    expect(response).toEqual({
      accepted: true,
      connectionState: "connected",
    });
    expect(fixture.transport.openCalls).toHaveLength(1);
    expect(fixture.transport.relayCalls).toHaveLength(2);
    expect(visual.payload.data).toBe("");
    expect(fixture.harness.repository.getSession(created.sessionId)?.phase).toBe(
      "active",
    );
  });

  it("uses the incremented generation from select_sources and accepts screen when selected", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness, {
      cameraSelected: false,
      screenSelected: true,
    });
    markAllSourcesActive(fixture.registry, created.sessionId, 0);
    const selected = await fixture.harness.authority.command(created.sessionId, {
      capability: created.capability,
      action: "select_sources",
      payload: {
        sourceSelections: { microphone: true, camera: false, screen: true },
      },
    });
    expect(selected.authorizationGeneration).toBe(1);
    fixture.registry.setSourceState(created.sessionId, "microphone", "active", 1);
    fixture.registry.setSourceState(created.sessionId, "screen", "active", 1);

    await expect(
      fixture.gateway.accept(
        created.sessionId,
        0,
        audioEnvelope({ authorizationGeneration: 0 }),
      ),
    ).rejects.toSatisfy(
      (error: unknown) => isRelayGatewayError(error) && error.reason === "stale_generation",
    );
    expect(fixture.transport.relayCalls).toHaveLength(0);

    await expect(
      fixture.gateway.accept(
        created.sessionId,
        1,
        audioEnvelope({ authorizationGeneration: 1 }),
      ),
    ).resolves.toMatchObject({ accepted: true });
    const screen = visualEnvelope("screen", { authorizationGeneration: 1 });
    await expect(
      fixture.gateway.accept(created.sessionId, 1, screen),
    ).resolves.toMatchObject({ accepted: true });
  });
});

describe("RelayGateway: rejections have zero provider transmission", () => {
  it("rejects unauthenticated sessions", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);
    fixture.setAuthenticated(false);
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      0,
      audioEnvelope(),
      "session_unauthenticated",
    );
  });

  it("rejects malformed session identifiers, generations, and envelopes", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);

    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      "",
      0,
      audioEnvelope(),
      "malformed_session",
    );
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      -1,
      audioEnvelope(),
      "malformed_generation",
    );
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      0,
      audioEnvelope({ payload: { mimeType: "", data: "AAECAwQ=" } }),
      "malformed_envelope",
    );
  });

  it("rejects missing sessions and non-relay lifecycle phases", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);

    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      "missing-session",
      0,
      audioEnvelope(),
      "session_not_found",
    );

    await fixture.harness.authority.command(created.sessionId, {
      capability: created.capability,
      action: "end_session",
    });
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      0,
      audioEnvelope(),
      "session_not_active",
    );
  });

  it("rejects stale, mismatched, unselected, and stale-source-generation envelopes", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness, {
      screenSelected: false,
    });
    markAllSourcesActive(fixture.registry, created.sessionId, 0);

    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      1,
      audioEnvelope(),
      "stale_generation",
    );
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      0,
      audioEnvelope({ authorizationGeneration: 2 }),
      "stale_generation",
    );
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      0,
      audioEnvelope({ sourceKind: "camera" }),
      "modality_source_mismatch",
    );
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      0,
      visualEnvelope("screen"),
      "source_not_selected",
    );

    // Stale source generation snapshot: session generation advanced to 1 but
    // the fresh-source snapshot still reports generation 0.
    const selected = await fixture.harness.authority.command(created.sessionId, {
      capability: created.capability,
      action: "select_sources",
      payload: {
        sourceSelections: { microphone: true, camera: true, screen: false },
      },
    });
    expect(selected.authorizationGeneration).toBe(1);
    fixture.registry.setSourceState(created.sessionId, "microphone", "active", 0);
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      1,
      audioEnvelope({ authorizationGeneration: 1 }),
      "source_stale_generation",
    );
  });

  it("rejects every non-active source freshness state", async () => {
    const states = [
      "not_requested",
      "requesting",
      "denied",
      "ended",
      "unavailable",
      "blocked",
    ] as const;
    for (const state of states) {
      const fixture = createGatewayFixture();
      const created = await createSession(fixture.harness);
      markAllSourcesActive(fixture.registry, created.sessionId, 0);
      fixture.registry.setSourceState(created.sessionId, "microphone", state);
      await expectRejection(
        fixture.gateway,
        fixture.harness,
        fixture.transport,
        created.sessionId,
        0,
        audioEnvelope(),
        "source_not_fresh",
      );
    }

    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      0,
      audioEnvelope(),
      "source_not_fresh",
    );
  });

  it("rejects envelopes the F2 session authority refuses (readiness and activation rules)", async () => {
    let permit = true;
    const harness = createHarness({
      readiness: (input) => {
        const decision = harnessReadiness(input.durationMinutes, input.serverNow);
        if (!permit) {
          return { ...decision, capturePermitted: false as const, reason: "revoked" as const };
        }
        return decision;
      },
    });
    const fixture = createGatewayFixture({ harness });
    const created = await createSession(harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);

    // Visual-only input cannot activate a created session.
    await expectRejection(
      fixture.gateway,
      harness,
      fixture.transport,
      created.sessionId,
      0,
      visualEnvelope("camera"),
      "authority_rejected",
    );

    permit = false;
    await expectRejection(
      fixture.gateway,
      harness,
      fixture.transport,
      created.sessionId,
      0,
      audioEnvelope(),
      "authority_rejected",
    );
  });

  it("rejects every envelope after the terminal relay gate opens", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);
    fixture.gateway.openRelayGate(created.sessionId);

    expect(fixture.gateway.isRelayGateOpen(created.sessionId)).toBe(true);
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      0,
      audioEnvelope(),
      "relay_gate_open",
    );
  });
});

function harnessReadiness(durationMinutes: number, serverNow: Date) {
  const windowSeconds = durationMinutes * 60 + 300;
  return {
    capturePermitted: true,
    reason: "supported" as const,
    checkedAtServer: serverNow.toISOString(),
    validUntilServer: new Date(
      serverNow.getTime() + windowSeconds * 1000,
    ).toISOString(),
    operatingWindowSeconds: windowSeconds,
  };
}

describe("RelayGateway: provider failure and terminal handling", () => {
  it("opens the gate, revokes authority, and triggers safe end on a send timeout without retry", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);
    fixture.transport.relayBehavior = () => {
      throw new ProviderTransportError("send_timeout");
    };
    const envelope = audioEnvelope();

    await expect(
      fixture.gateway.accept(created.sessionId, 0, envelope),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isRelayGatewayError(error) &&
        error.reason === "provider_connection_lost" &&
        error.code === "relay_rejected",
    );

    // Never retried: exactly one provider relay attempt.
    expect(fixture.transport.relayCalls).toHaveLength(1);
    expect(envelope.payload.data).toBe("");
    expect(fixture.gateway.isRelayGateOpen(created.sessionId)).toBe(true);
    expect(fixture.harness.repository.getSession(created.sessionId)?.phase).toBe(
      "ending",
    );
    expect(
      fixture.harness.repository.getSession(created.sessionId)?.settlementState,
    ).toBe("settling");
    expect(fixture.harness.repository.getSession(created.sessionId)?.authorizationGeneration).toBe(
      1,
    );
    expect(
      fixture.harness.metrics.snapshot().totals.relay_terminations,
    ).toBe(1);
    expect(
      fixture.harness.logSink
        .snapshot()
        .some(
          (event) =>
            event.event === "relay.terminated" &&
            event.failureClass === "terminal_connection_loss",
        ),
    ).toBe(true);
    const snapshot = await fixture.harness.authority.snapshot(
      created.sessionId,
      created.sessionCookie,
    );
    expect(snapshot.connectionStateHint).toBe("lost");
    expect(snapshot.phase).toBe("ending");
    expect(snapshot.settlementState).toBe("settling");

    // No further provider transmission through the open gate.
    await expectRejection(
      fixture.gateway,
      fixture.harness,
      fixture.transport,
      created.sessionId,
      1,
      audioEnvelope({ authorizationGeneration: 1 }),
      "relay_gate_open",
    );
  });

  it("treats an accepted=false lost result as terminal and returns no accepted success", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);
    fixture.transport.relayBehavior = () => ({
      accepted: false,
      connectionState: "lost",
    });

    await expect(
      fixture.gateway.accept(created.sessionId, 0, audioEnvelope()),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isRelayGatewayError(error) && error.reason === "provider_connection_lost",
    );
    expect(fixture.gateway.isRelayGateOpen(created.sessionId)).toBe(true);
    expect(fixture.harness.repository.getSession(created.sessionId)?.phase).toBe(
      "ending",
    );
  });

  it("rejects a non-terminal provider refusal without opening the gate", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);
    fixture.transport.relayBehavior = () => ({
      accepted: false,
      connectionState: "connected",
    });

    await expect(
      fixture.gateway.accept(created.sessionId, 0, audioEnvelope()),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isRelayGatewayError(error) && error.reason === "provider_rejected",
    );
    expect(fixture.gateway.isRelayGateOpen(created.sessionId)).toBe(false);
    expect(fixture.harness.repository.getSession(created.sessionId)?.phase).toBe(
      "active",
    );
    expect(fixture.transport.relayCalls).toHaveLength(1);
  });

  it("rejects provider open failures, invalid sessions, and malformed results as terminal", async () => {
    const scenarios: Array<{
      name: string;
      configure: (transport: MockProviderTransport) => void;
      reason: string;
    }> = [
      {
        name: "open timeout error",
        configure: (transport) => {
          transport.openBehavior = () => {
            throw new ProviderTransportError("open_timeout");
          };
        },
        reason: "provider_connection_lost",
      },
      {
        name: "generic open error",
        configure: (transport) => {
          transport.openBehavior = () => {
            throw new Error("placeholder open failure");
          };
        },
        reason: "provider_open_failed",
      },
      {
        name: "invalid session response",
        configure: (transport) => {
          transport.openBehavior = () =>
            ({ providerSessionId: "", connectionState: "connected" }) as never;
        },
        reason: "provider_response_invalid",
      },
      {
        name: "lost session response",
        configure: (transport) => {
          transport.openBehavior = () => ({
            providerSessionId: "provider-session-1",
            connectionState: "lost",
          });
        },
        reason: "provider_connection_lost",
      },
      {
        name: "malformed relay result",
        configure: (transport) => {
          transport.relayBehavior = () =>
            ({ accepted: "yes", connectionState: "connected" }) as never;
        },
        reason: "provider_response_invalid",
      },
    ];

    for (const scenario of scenarios) {
      const fixture = createGatewayFixture();
      const created = await createSession(fixture.harness);
      markAllSourcesActive(fixture.registry, created.sessionId, 0);
      scenario.configure(fixture.transport);
      await expect(
        fixture.gateway.accept(created.sessionId, 0, audioEnvelope()),
      ).rejects.toSatisfy(
        (error: unknown) =>
          isRelayGatewayError(error) && error.reason === scenario.reason,
      );
      expect(fixture.transport.relayCalls.length).toBeLessThanOrEqual(1);
      expect(fixture.gateway.isRelayGateOpen(created.sessionId)).toBe(true);
      expect(
        fixture.harness.repository.getSession(created.sessionId)?.phase,
      ).toBe("ending");
    }
  });

  it("never leaks envelope payload, capability, cookie, or hashes into logs on terminal failure", async () => {
    const fixture = createGatewayFixture();
    const created = await createSession(fixture.harness);
    markAllSourcesActive(fixture.registry, created.sessionId, 0);
    fixture.transport.relayBehavior = () => ({
      accepted: false,
      connectionState: "lost",
    });
    const record = fixture.harness.repository.getSession(created.sessionId);

    await expect(
      fixture.gateway.accept(created.sessionId, 0, audioEnvelope()),
    ).rejects.toBeDefined();

    const logged = JSON.stringify(fixture.harness.logSink.snapshot());
    expect(logged).not.toContain("AAECAwQ=");
    expect(logged).not.toContain(created.capability);
    expect(logged).not.toContain(created.sessionCookie);
    expect(logged).not.toContain(created.recoveryCookie);
    expect(logged).not.toContain(record?.capabilityChainHeadHash ?? "never");
  });
});
