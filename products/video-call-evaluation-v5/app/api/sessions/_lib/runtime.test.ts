import { afterEach, describe, expect, it, vi } from "vitest";

import type { ApiFailure } from "../../../../lib/contracts";
import { GET as snapshotGet } from "../[id]/snapshot/route";
import { POST as createSessionPost } from "../route";
import {
  SESSION_RUNTIME_BINDING_GLOBAL_KEY,
  SESSION_RUNTIME_GLOBAL_KEY,
  bindSessionRuntime,
  getGlobalSessionRuntime,
} from "./global-runtime";
import {
  RuntimeDependencyError,
  assertServerRuntime,
  createSessionRuntime,
} from "./runtime";
import type { SessionRuntimePorts } from "./runtime";
import {
  buildCookieHeader,
  buildRequest,
  createRouteTestRuntime,
  createSessionThroughRoute,
  extractSessionCookies,
  readEnvelope,
} from "../_support/harness";

function clearGlobalRuntime(): void {
  const scope = globalThis as unknown as Record<symbol, unknown>;
  delete scope[SESSION_RUNTIME_GLOBAL_KEY];
  delete scope[SESSION_RUNTIME_BINDING_GLOBAL_KEY];
}

afterEach(() => {
  vi.unstubAllGlobals();
  clearGlobalRuntime();
});

describe("RuntimeDI composition", () => {
  it("binds all five required ports into one composed authority and relay gateway", () => {
    const harness = createRouteTestRuntime();

    expect(harness.runtime.authority).toBeDefined();
    expect(harness.runtime.relayGateway).toBeDefined();
    expect(harness.runtime.repository.sessionCount).toBe(0);
    expect(harness.runtime.readinessVerifier).toBe(harness.ports.readinessVerifier);
    expect(harness.runtime.evaluator).toBe(harness.ports.evaluator);
    expect(harness.runtime.providerAdapter).toBe(harness.ports.providerAdapter);
    expect(harness.runtime.logger).toBe(harness.ports.logger);
    expect(harness.runtime.metrics).toBe(harness.ports.metrics);
  });

  it.each([
    "readinessVerifier",
    "evaluator",
    "providerAdapter",
    "logger",
    "metrics",
  ] as const)(
    "fails closed when the %s port is unbound",
    (dependency) => {
      const harness = createRouteTestRuntime();
      const partial: Record<string, unknown> = { ...harness.ports };
      delete partial[dependency];

      expect(() =>
        createSessionRuntime(partial as unknown as SessionRuntimePorts),
      ).toThrow(RuntimeDependencyError);
      expect(() =>
        createSessionRuntime(partial as unknown as SessionRuntimePorts),
      ).toThrow(new RegExp(dependency));
    },
  );

  it("fails closed when a bound port is present but malformed", () => {
    const harness = createRouteTestRuntime();

    expect(() =>
      createSessionRuntime({
        ...harness.ports,
        readinessVerifier: {} as unknown as SessionRuntimePorts["readinessVerifier"],
      }),
    ).toThrow(/readinessVerifier/);
    const adapter = harness.ports.providerAdapter;
    expect(() =>
      createSessionRuntime({
        ...harness.ports,
        providerAdapter: {
          profile: "browser_default",
          verifyReadiness: adapter.verifyReadiness,
          open: adapter.open,
          relay: adapter.relay,
          close: adapter.close,
          observeUsage: adapter.observeUsage,
        } as unknown as SessionRuntimePorts["providerAdapter"],
      }),
    ).toThrow(/RuntimeProfile/);
  });

  it("constructs isolated repositories for independently injected runtimes", async () => {
    const first = createRouteTestRuntime({
      generateSessionId: () => "session-isolated-fixture-1",
    });
    const second = createRouteTestRuntime({
      generateSessionId: () => "session-isolated-fixture-2",
    });

    const created = await createSessionThroughRoute(first);

    expect(first.runtime.repository).not.toBe(second.runtime.repository);
    expect(first.runtime.repository.sessionCount).toBe(1);
    expect(second.runtime.repository.sessionCount).toBe(0);
    expect(second.runtime.repository.getSession(created.sessionId)).toBeNull();
  });
});

describe("GlobalRepositorySingleton", () => {
  it("shares one process-scoped runtime and repository across route bundles", async () => {
    clearGlobalRuntime();
    const harness = createRouteTestRuntime();
    bindSessionRuntime(harness.ports, {
      clock: harness.time.clock,
      scheduler: harness.scheduler,
      tariffRegistry: harness.tariffRegistry,
      generateSessionId: () => "session-global-fixture-1",
    });

    const createdResponse = await createSessionPost(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: {
          topic: "placeholder-topic",
          durationMinutes: 10,
          spendCapDollars: 3,
          cameraSelected: false,
          screenSelected: false,
        },
      }),
    );
    expect(createdResponse.status).toBe(200);
    const createdEnvelope = await readEnvelope<{ sessionId: string }>(
      createdResponse,
    );
    expect(createdEnvelope.ok).toBe(true);
    if (!createdEnvelope.ok) {
      return;
    }
    const cookies = extractSessionCookies(createdResponse);

    const firstRuntime = getGlobalSessionRuntime();
    const secondRuntime = getGlobalSessionRuntime();
    expect(secondRuntime).toBe(firstRuntime);
    expect(secondRuntime.repository).toBe(firstRuntime.repository);
    expect(firstRuntime.repository.sessionCount).toBe(1);

    const snapshotResponse = await snapshotGet(
      buildRequest({
        path: `/api/sessions/${createdEnvelope.data.sessionId}/snapshot`,
        cookie: buildCookieHeader(cookies.session),
      }),
      { params: Promise.resolve({ id: createdEnvelope.data.sessionId }) },
    );
    expect(snapshotResponse.status).toBe(200);
    expect(snapshotResponse.headers.get("Cache-Control")).toBe("no-store");
    const snapshotEnvelope = await readEnvelope<{ phase: string }>(
      snapshotResponse,
    );
    expect(snapshotEnvelope.ok).toBe(true);
    if (snapshotEnvelope.ok) {
      expect(snapshotEnvelope.data.phase).toBe("created");
    }
  });

  it("fails closed when the global runtime dependencies are unbound", async () => {
    clearGlobalRuntime();

    expect(() => getGlobalSessionRuntime()).toThrow(RuntimeDependencyError);

    const response = await createSessionPost(
      buildRequest({
        path: "/api/sessions",
        method: "POST",
        body: {
          topic: "placeholder-topic",
          durationMinutes: 10,
          spendCapDollars: 3,
          cameraSelected: false,
          screenSelected: false,
        },
      }),
    );

    expect(response.status).toBe(500);
    expect(response.headers.get("Cache-Control")).toBe("no-store");
    const body = (await response.json()) as ApiFailure;
    expect(body.ok).toBe(false);
    expect(body.error.code).toBe("internal_error");
  });

  it("rejects global runtime access and composition in a browser runtime", () => {
    const harness = createRouteTestRuntime();
    vi.stubGlobal("window", {});

    expect(() => assertServerRuntime()).toThrow(/server-only/);
    expect(() => createSessionRuntime(harness.ports)).toThrow(/server-only/);
    expect(() => bindSessionRuntime(harness.ports)).toThrow(/server-only/);
    expect(() => getGlobalSessionRuntime()).toThrow(/server-only/);
  });
});
