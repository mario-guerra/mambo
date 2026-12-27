import { afterEach, describe, expect, it, vi } from "vitest";

import type {
  ProviderOpenRequest,
  ProviderTransport,
  ProviderTransportRelayResult,
  ProviderTransportSession,
  ProviderUsageEvent,
  ReadinessBindingContext,
  ReadinessDecision,
  ReadinessVerifyInput,
  RelayEnvelope,
  RuntimeProfile,
} from "../contracts";
import { createProviderAdapter } from "./provider-adapter";
import type { ProviderAdapterConfig } from "./provider-adapter";
import {
  ProviderAdapterError,
  isProviderAdapterError,
} from "./provider-errors";

class MockProviderTransport implements ProviderTransport {
  readonly openCalls: ProviderOpenRequest[] = [];
  readonly relayCalls: Array<{
    readonly session: ProviderTransportSession;
    readonly envelope: RelayEnvelope;
    readonly dataAtSend: string;
  }> = [];
  readonly closeCalls: ProviderTransportSession[] = [];
  readonly observeCalls: ProviderTransportSession[] = [];
  openImpl: (request: ProviderOpenRequest) => Promise<ProviderTransportSession> =
    () =>
      Promise.resolve({
        providerSessionId: "provider-session-1",
        connectionState: "connected",
      });
  relayImpl: (
    session: ProviderTransportSession,
    envelope: RelayEnvelope,
  ) => Promise<ProviderTransportRelayResult> = () =>
    Promise.resolve({ accepted: true, connectionState: "connected" });
  observeImpl: () => Promise<ProviderUsageEvent[]> = () => Promise.resolve([]);

  open(request: ProviderOpenRequest): Promise<ProviderTransportSession> {
    this.openCalls.push(request);
    return this.openImpl(request);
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
    return this.relayImpl(session, envelope);
  }

  close(session: ProviderTransportSession): Promise<void> {
    this.closeCalls.push(session);
    return Promise.resolve();
  }

  observeUsage(session: ProviderTransportSession): Promise<ProviderUsageEvent[]> {
    this.observeCalls.push(session);
    return this.observeImpl();
  }
}

const PLACEHOLDER_BINDING: ReadinessBindingContext = {
  organizationId: "placeholder-organization",
  projectId: "placeholder-project",
  modelId: "placeholder-model",
  transport: "placeholder-transport",
};

const SERVER_NOW = new Date("2026-03-02T09:00:00.000Z");

function makeDecision(overrides: Partial<ReadinessDecision> = {}): ReadinessDecision {
  const windowSeconds = 900;
  return {
    capturePermitted: true,
    reason: "supported",
    checkedAtServer: SERVER_NOW.toISOString(),
    validUntilServer: new Date(
      SERVER_NOW.getTime() + windowSeconds * 1000,
    ).toISOString(),
    operatingWindowSeconds: windowSeconds,
    ...overrides,
  };
}

function createConfig(
  overrides: Partial<ProviderAdapterConfig> = {},
): ProviderAdapterConfig {
  return {
    readinessVerifier: { verify: () => makeDecision() },
    bindingContext: { ...PLACEHOLDER_BINDING },
    supportedModalities: ["audio", "visual"],
    ...overrides,
  };
}

const SESSION: ProviderTransportSession = {
  providerSessionId: "provider-session-1",
  connectionState: "connected",
};

function relayEnvelope(overrides: Partial<RelayEnvelope> = {}): RelayEnvelope {
  return {
    kind: "audio",
    sourceKind: "microphone",
    authorizationGeneration: 1,
    sequence: 1,
    payload: { mimeType: "audio/pcm", data: "AAECAwQ=" },
    ...overrides,
  };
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


function expectAdapterError(fn: () => unknown, code: string): void {
  try {
    fn();
  } catch (error) {
    expect(isProviderAdapterError(error)).toBe(true);
    if (isProviderAdapterError(error)) {
      expect(error.code).toBe(code);
    }
    return;
  }
  throw new Error(`expected ProviderAdapterError(${code})`);
}

describe("createProviderAdapter: explicit profile, config, and transport", () => {
  it("fails closed when the runtime profile is missing or not a supported literal", () => {
    const transport = new MockProviderTransport();
    const config = createConfig();

    expectAdapterError(() => (
      createProviderAdapter(undefined as unknown as RuntimeProfile, transport, config)
    ), "profile_required");
    expectAdapterError(() => (
      createProviderAdapter(null as unknown as RuntimeProfile, transport, config)
    ), "profile_required");
    expectAdapterError(() => (
      createProviderAdapter("test" as unknown as RuntimeProfile, transport, config)
    ), "invalid_profile");
    expect(transport.openCalls).toHaveLength(0);
  });

  it("fails closed when the server config is absent or invalid", () => {
    const transport = new MockProviderTransport();

    expectAdapterError(() => (
      createProviderAdapter("production", transport)
    ), "config_required");
    expectAdapterError(() => (
      createProviderAdapter("production", transport, null as unknown as ProviderAdapterConfig)
    ), "config_required");
    expectAdapterError(() => (
      createProviderAdapter("production", transport, {} as ProviderAdapterConfig)
    ), "invalid_config");
    expectAdapterError(() => (
      createProviderAdapter("production", transport, createConfig({ bindingContext: {} as never }))
    ), "invalid_config");
    expectAdapterError(() => (
      createProviderAdapter(
        "production",
        transport,
        createConfig({ supportedModalities: [] as never }),
      )
    ), "invalid_config");
    expectAdapterError(() => (
      createProviderAdapter(
        "production",
        transport,
        createConfig({ supportedModalities: ["video"] as never }),
      )
    ), "invalid_config");
    expect(transport.openCalls).toHaveLength(0);
  });

  it("fails closed when the injected transport is missing or incomplete", () => {
    expectAdapterError(() => (
      createProviderAdapter(
        "production",
        {} as ProviderTransport,
        createConfig(),
      )
    ), "invalid_transport");
  });

  it("fails closed in a browser runtime (server-only guard)", () => {
    const transport = new MockProviderTransport();
    const scope = globalThis as { window?: unknown };
    scope.window = {};
    try {
      expectAdapterError(
        () => createProviderAdapter("production", transport, createConfig()),
        "server_only",
      );
      expectAdapterError(
        () =>
          createProviderAdapter("deterministic_test", transport, createConfig()),
        "server_only",
      );
      expect(transport.openCalls).toHaveLength(0);
    } finally {
      delete scope.window;
    }
  });

  it("returns a fresh adapter bound to the requested profile with no shared fallback or test adapter", () => {
    const transportA = new MockProviderTransport();
    const transportB = new MockProviderTransport();
    const production = createProviderAdapter("production", transportA, createConfig());
    const deterministic = createProviderAdapter(
      "deterministic_test",
      transportB,
      createConfig(),
    );

    expect(production.profile).toBe("production");
    expect(deterministic.profile).toBe("deterministic_test");
    expect(production).not.toBe(deterministic);
    // Production uses only its explicit injected transport; constructing the
    // deterministic adapter never shares or overrides it.
    expect(transportA.openCalls).toHaveLength(0);
    expect(transportB.openCalls).toHaveLength(0);
  });

  it("fails closed for a non-object profile error code without constructing an adapter", () => {
    expect(() =>
      createProviderAdapter(
        {} as RuntimeProfile,
        new MockProviderTransport(),
        createConfig(),
      ),
    ).toThrow(ProviderAdapterError);
  });
});

describe("ProviderAdapter: production request construction against a mocked transport", () => {
  it("verifies readiness through the configured verifier and supplies the configured binding", () => {
    const transport = new MockProviderTransport();
    const verify = vi.fn((input: ReadinessVerifyInput) => {
      void input;
      return makeDecision();
    });
    const adapter = createProviderAdapter("production", transport, {
      readinessVerifier: { verify },
      bindingContext: { ...PLACEHOLDER_BINDING },
      supportedModalities: ["audio", "visual"],
    });

    const decision = adapter.verifyReadiness({
      durationMinutes: 10,
      serverNow: SERVER_NOW,
    });

    expect(decision).toEqual(makeDecision());
    expect(verify).toHaveBeenCalledTimes(1);
    expect(verify.mock.calls[0][0]).toEqual({
      durationMinutes: 10,
      serverNow: SERVER_NOW,
      bindingContext: PLACEHOLDER_BINDING,
    });
  });

  it("uses a caller-supplied binding when present and returns a blocked decision on malformed input", () => {
    const transport = new MockProviderTransport();
    const verify = vi.fn((input: ReadinessVerifyInput) => {
      void input;
      return makeDecision();
    });
    const adapter = createProviderAdapter("production", transport, {
      readinessVerifier: { verify },
      bindingContext: { ...PLACEHOLDER_BINDING },
      supportedModalities: ["audio", "visual"],
    });
    const callerBinding = {
      organizationId: "placeholder-caller-org",
      projectId: "placeholder-caller-project",
      modelId: "placeholder-caller-model",
      transport: "placeholder-caller-transport",
    };

    adapter.verifyReadiness({
      durationMinutes: 5,
      serverNow: SERVER_NOW,
      bindingContext: callerBinding,
    });
    expect(verify.mock.calls[0][0].bindingContext).toEqual(callerBinding);

    const malformed = adapter.verifyReadiness(
      null as unknown as ReadinessVerifyInput,
    );
    expect(malformed).toMatchObject({
      capturePermitted: false,
      reason: "malformed_input",
    });
    expect(verify).toHaveBeenCalledTimes(1);
  });

  it("fails closed when the readiness verifier throws or returns a malformed decision", () => {
    const throwing = createProviderAdapter("production", new MockProviderTransport(), {
      readinessVerifier: {
        verify: () => {
          throw new Error("placeholder verifier failure");
        },
      },
      bindingContext: { ...PLACEHOLDER_BINDING },
      supportedModalities: ["audio", "visual"],
    });
    expect(
      throwing.verifyReadiness({ durationMinutes: 10, serverNow: SERVER_NOW }),
    ).toMatchObject({
      capturePermitted: false,
      reason: "unverifiable_configuration",
    });

    const malformed = createProviderAdapter("production", new MockProviderTransport(), {
      readinessVerifier: {
        verify: () => ({ capturePermitted: true } as never),
      },
      bindingContext: { ...PLACEHOLDER_BINDING },
      supportedModalities: ["audio", "visual"],
    });
    expect(
      malformed.verifyReadiness({ durationMinutes: 10, serverNow: SERVER_NOW }),
    ).toMatchObject({
      capturePermitted: false,
      reason: "unverifiable_configuration",
    });
  });

  it("builds a normalized ProviderOpenRequest for the mocked transport", async () => {
    const transport = new MockProviderTransport();
    const adapter = createProviderAdapter(
      "production",
      transport,
      createConfig(),
    );

    const session = await adapter.open({
      sessionId: "placeholder-session-1",
      modalities: ["audio", "visual"],
    });

    expect(session).toEqual(SESSION);
    expect(transport.openCalls).toEqual([
      { sessionId: "placeholder-session-1", modalities: ["audio", "visual"] },
    ]);
  });

  it("rejects malformed open requests and unsupported modalities before the transport", async () => {
    const transport = new MockProviderTransport();
    const adapter = createProviderAdapter(
      "production",
      transport,
      createConfig({ supportedModalities: ["audio"] }),
    );

    await expect(
      adapter.open({
        sessionId: "placeholder-session-1",
        modalities: ["visual"],
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "unsupported_modality",
    );
    await expect(
      adapter.open({
        sessionId: "",
        modalities: ["audio"],
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "invalid_request",
    );
    await expect(
      adapter.open({
        sessionId: "placeholder-session-1",
        modalities: ["audio", "audio"],
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "invalid_request",
    );
    expect(transport.openCalls).toHaveLength(0);
  });

  it("fails closed when the transport returns a malformed session", async () => {
    const transport = new MockProviderTransport();
    transport.openImpl = () =>
      Promise.resolve({ providerSessionId: "", connectionState: "connected" });
    const adapter = createProviderAdapter(
      "production",
      transport,
      createConfig(),
    );
    await expect(
      adapter.open({ sessionId: "placeholder-session-1", modalities: ["audio"] }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "invalid_response",
    );
  });

  it("relays a normalized envelope exactly once and clears its transient buffer", async () => {
    const transport = new MockProviderTransport();
    const adapter = createProviderAdapter(
      "production",
      transport,
      createConfig(),
    );
    const envelope = {
      ...relayEnvelope(),
      extraField: "must-not-forward",
      payload: { mimeType: "audio/pcm", data: "AAECAwQ=", extra: "drop" },
    } as unknown as RelayEnvelope;

    const result = await adapter.relay(SESSION, envelope);

    expect(result).toEqual({ accepted: true, connectionState: "connected" });
    expect(transport.relayCalls).toHaveLength(1);
    expect(transport.relayCalls[0].session).toBe(SESSION);
    expect(transport.relayCalls[0].dataAtSend).toBe("AAECAwQ=");
    expect(transport.relayCalls[0].envelope).toEqual({
      kind: "audio",
      sourceKind: "microphone",
      authorizationGeneration: 1,
      sequence: 1,
      payload: { mimeType: "audio/pcm", data: "" },
    });
    expect(Object.keys(transport.relayCalls[0].envelope).sort()).toEqual([
      "authorizationGeneration",
      "kind",
      "payload",
      "sequence",
      "sourceKind",
    ]);
    // The caller's envelope is untouched; the adapter's transient copy cleared.
    expect(envelope.payload.data).toBe("AAECAwQ=");
  });

  it("rejects invalid envelopes, unsupported modality kinds, and malformed results", async () => {
    const transport = new MockProviderTransport();
    const adapter = createProviderAdapter(
      "production",
      transport,
      createConfig({ supportedModalities: ["audio"] }),
    );

    await expect(
      adapter.relay(SESSION, relayEnvelope({ payload: { mimeType: "", data: "AAEC" } })),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "invalid_envelope",
    );
    await expect(
      adapter.relay(
        SESSION,
        relayEnvelope({
          kind: "visual",
          sourceKind: "camera",
          payload: { mimeType: "image/jpeg", data: "BQYH" },
        }),
      ),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "unsupported_modality",
    );
    await expect(
      adapter.relay(
        { providerSessionId: "", connectionState: "connected" },
        relayEnvelope(),
      ),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "invalid_session",
    );

    transport.relayImpl = () =>
      Promise.resolve({ accepted: "yes" } as unknown as ProviderTransportRelayResult);
    await expect(adapter.relay(SESSION, relayEnvelope())).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "invalid_response",
    );
    expect(transport.relayCalls).toHaveLength(1);
  });

  it("delegates close and observeUsage to the transport", async () => {
    const transport = new MockProviderTransport();
    const usage: ProviderUsageEvent = {
      providerEventId: "provider-event-1",
      sessionId: "placeholder-session-1",
      modality: "audio",
      tariffId: "placeholder-tariff",
      tariffEffectiveDate: "2026-03-01",
      occurredAtServer: SERVER_NOW.toISOString(),
      chargeUsd: 0.01,
    };
    transport.observeImpl = () => Promise.resolve([usage]);
    const adapter = createProviderAdapter(
      "production",
      transport,
      createConfig(),
    );

    await adapter.close(SESSION);
    expect(transport.closeCalls).toEqual([SESSION]);

    const observed = await adapter.observeUsage(SESSION);
    expect(observed).toEqual([usage]);
    expect(observed[0]).not.toBe(usage);
    expect(transport.observeCalls).toEqual([SESSION]);

    transport.observeImpl = () =>
      Promise.resolve([{ providerEventId: "placeholder-event" } as never]);
    await expect(adapter.observeUsage(SESSION)).rejects.toSatisfy(
      (error: unknown) =>
        isProviderAdapterError(error) && error.code === "invalid_response",
    );
  });

  it("does not leak provider configuration into transport requests", async () => {
    const transport = new MockProviderTransport();
    const adapter = createProviderAdapter(
      "production",
      transport,
      createConfig(),
    );
    await adapter.open({
      sessionId: "placeholder-session-1",
      modalities: ["audio"],
    });
    await adapter.relay(SESSION, relayEnvelope());

    const serialized = JSON.stringify({
      open: transport.openCalls,
      relay: transport.relayCalls.map((call) => ({
        session: call.session,
        envelope: call.envelope,
      })),
    });
    expect(serialized).not.toContain("placeholder-organization");
    expect(serialized).not.toContain("placeholder-project");
    expect(serialized).not.toContain("readinessVerifier");
  });
});
