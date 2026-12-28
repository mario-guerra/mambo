import { createHash } from "node:crypto";

import { afterEach, describe, expect, it, vi } from "vitest";

import type {
  ApiFailure,
  RelayAcceptedResponse,
  SessionCommandResponse,
} from "../../../lib/contracts";
import {
  buildCookieHeader,
  buildRequest,
  createRouteTestRuntime,
  createSessionThroughRoute,
  expectNoStore,
  readEnvelope,
} from "./_support/harness";

const TOPIC_SENTINEL = "sentinel-topic-marker";
const PRESET_SENTINEL = "sentinel-preset-marker";
const CAPABILITY_SENTINEL = "sentinel-capability-marker";
const PAYLOAD_SENTINEL = "sentinel-relay-payload-marker";
const PROVIDER_FAILURE_SENTINEL = "sentinel-provider-failure-marker";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("redaction and log capture for session routes", () => {
  it("never emits capabilities, recovery values, cookies, hashes, payload bytes, or provider failures into logs, storage, or safe errors", async () => {
    const storageWrites: Array<{
      readonly area: string;
      readonly key: string;
      readonly value: string;
    }> = [];
    const makeStorage = (area: string) => ({
      length: 0,
      clear: () => {},
      getItem: () => null,
      key: () => null,
      removeItem: () => {},
      setItem: (key: string, value: string) => {
        storageWrites.push({ area, key, value });
      },
    });
    vi.stubGlobal("localStorage", makeStorage("local"));
    vi.stubGlobal("sessionStorage", makeStorage("session"));

    const consoleSpies = (
      ["log", "info", "warn", "error", "debug"] as const
    ).map((method) => vi.spyOn(console, method));

    let relayAttempts = 0;
    const harness = createRouteTestRuntime({
      providerTransportOptions: {
        relay: async () => {
          relayAttempts += 1;
          if (relayAttempts === 1) {
            return { accepted: true, connectionState: "connected" };
          }
          throw new Error(PROVIDER_FAILURE_SENTINEL);
        },
      },
    });

    const created = await createSessionThroughRoute(harness, {
      topic: TOPIC_SENTINEL,
      preset: PRESET_SENTINEL,
    });
    const cookie = buildCookieHeader(created.sessionCookie);

    const selectionResponse = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie,
        body: {
          capability: created.capability,
          action: "select_sources",
          payload: {
            sourceSelections: {
              microphone: true,
              camera: true,
              screen: false,
            },
          },
        },
      }),
      created.sessionId,
    );
    expect(selectionResponse.status).toBe(200);
    expectNoStore(selectionResponse);
    const selectionBody = await readEnvelope<SessionCommandResponse>(
      selectionResponse,
    );
    if (!selectionBody.ok) {
      throw new Error("selection command failed");
    }
    const successorCapability = selectionBody.data.successorCapability;
    const generation = selectionBody.data.authorizationGeneration;

    const invalidCapabilityResponse = await harness.handlers.command(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/commands`,
        method: "POST",
        cookie,
        body: {
          capability: CAPABILITY_SENTINEL,
          action: "end_session",
        },
      }),
      created.sessionId,
    );
    expect(invalidCapabilityResponse.status).toBe(403);
    const invalidCapabilityText = await invalidCapabilityResponse.text();

    harness.runtime.sourceStates.setSourceState(
      created.sessionId,
      "microphone",
      "active",
      generation,
    );
    const relayResponse = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie,
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: generation,
          sequence: 1,
          payload: { mimeType: "audio/webm", data: PAYLOAD_SENTINEL },
        },
      }),
      created.sessionId,
    );
    expect(relayResponse.status).toBe(200);
    const relayBody = await readEnvelope<RelayAcceptedResponse>(relayResponse);
    expect(relayBody.ok).toBe(true);

    const failingRelayResponse = await harness.handlers.relay(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/relay`,
        method: "POST",
        cookie,
        body: {
          kind: "audio",
          sourceKind: "microphone",
          authorizationGeneration: generation,
          sequence: 2,
          payload: { mimeType: "audio/webm", data: PAYLOAD_SENTINEL },
        },
      }),
      created.sessionId,
    );
    expect(failingRelayResponse.status).toBe(403);
    expectNoStore(failingRelayResponse);
    const failingRelayText = await failingRelayResponse.text();
    const failingRelayBody = JSON.parse(failingRelayText) as ApiFailure;
    expect(failingRelayBody.ok).toBe(false);
    expect(failingRelayBody.error.code).toBe("relay_rejected");

    const recoveryResponse = await harness.handlers.recovery(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/recovery`,
        cookie: buildCookieHeader(undefined, created.recoveryCookie),
      }),
      created.sessionId,
    );
    expect(recoveryResponse.status).toBe(200);
    const snapshotResponse = await harness.handlers.snapshot(
      buildRequest({
        path: `/api/sessions/${created.sessionId}/snapshot`,
        cookie,
      }),
      created.sessionId,
    );
    expect(snapshotResponse.status).toBe(200);

    const capabilityHash =
      harness.runtime.repository.capabilityKernel.hash(created.capability);
    const successorHash =
      harness.runtime.repository.capabilityKernel.hash(successorCapability);
    const sessionCookieHash = sha256Hex(created.sessionCookie);
    const recoveryCookieHash = sha256Hex(created.recoveryCookie);

    const forbiddenInLogsAndErrors = [
      TOPIC_SENTINEL,
      PRESET_SENTINEL,
      CAPABILITY_SENTINEL,
      PAYLOAD_SENTINEL,
      PROVIDER_FAILURE_SENTINEL,
      created.capability,
      successorCapability,
      created.sessionCookie,
      created.recoveryCookie,
      capabilityHash,
      successorHash,
      sessionCookieHash,
      recoveryCookieHash,
    ];

    const serializedLogs = harness.logger.serialized();
    expect(harness.logger.events.length).toBeGreaterThan(0);
    expect(harness.logger.events.some((event) => event.event === "session_created")).toBe(true);
    expect(harness.logger.events.some((event) => event.event === "session_activated")).toBe(true);
    const serializedErrors = `${invalidCapabilityText}\n${failingRelayText}`;
    const serializedMetrics = harness.metrics.serialized();
    for (const token of forbiddenInLogsAndErrors) {
      expect(serializedLogs).not.toContain(token);
      expect(serializedErrors).not.toContain(token);
      expect(serializedMetrics).not.toContain(token);
    }

    expect(storageWrites).toHaveLength(0);

    const record = harness.runtime.repository.getSession(created.sessionId);
    expect(record).not.toBeNull();
    if (record === null) {
      return;
    }
    expect(record.recoveryCookieHash).toBe(recoveryCookieHash);
    expect(record.capabilityChainHeadHash).toBe(successorHash);
    const serializedRecord = JSON.stringify(record);
    for (const secretToken of [
      TOPIC_SENTINEL,
      PRESET_SENTINEL,
      CAPABILITY_SENTINEL,
      PAYLOAD_SENTINEL,
      PROVIDER_FAILURE_SENTINEL,
      created.capability,
      successorCapability,
      created.sessionCookie,
      created.recoveryCookie,
    ]) {
      expect(serializedRecord).not.toContain(secretToken);
    }
    const storedCapability =
      harness.runtime.repository.getCapability(successorHash);
    expect(storedCapability).not.toBeNull();
    expect(JSON.stringify(storedCapability)).not.toContain(successorCapability);

    for (const spy of consoleSpies) {
      expect(spy).not.toHaveBeenCalled();
    }
  });
});
