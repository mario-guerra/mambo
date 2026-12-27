import { describe, expect, it } from "vitest";

import { createRelayGate } from "./relay-gate";
import { RelaySourceRegistry, createRelaySourceRegistry } from "./source-state";
import {
  clearRelayEnvelopeBuffer,
  isWellFormedRelayEnvelope,
  normalizeRelayEnvelope,
} from "./envelope";
import type { RelayEnvelope } from "../contracts";

function envelope(): RelayEnvelope {
  return {
    kind: "audio",
    sourceKind: "microphone",
    authorizationGeneration: 0,
    sequence: 0,
    payload: { mimeType: "audio/pcm", data: "AAECAwQ=" },
  };
}

describe("RelayGate", () => {
  it("opens per session without affecting other sessions", () => {
    const gate = createRelayGate();
    expect(gate.isOpen("session-fixture-1")).toBe(false);
    gate.open("session-fixture-1");
    expect(gate.isOpen("session-fixture-1")).toBe(true);
    expect(gate.isOpen("session-fixture-2")).toBe(false);
    expect(gate.openCount).toBe(1);
    gate.open("session-fixture-1");
    expect(gate.openCount).toBe(1);
    expect(() => gate.open("")).toThrow(TypeError);
  });
});

describe("RelaySourceRegistry", () => {
  it("stores closed per-source states as defensive copies", () => {
    const registry: RelaySourceRegistry = createRelaySourceRegistry();
    expect(registry.getSourceStates("session-fixture-1")).toBeNull();

    registry.setSourceState("session-fixture-1", "microphone", "active", 2);
    registry.setSourceState("session-fixture-1", "camera", "ended");
    const states = registry.getSourceStates("session-fixture-1");
    expect(states).toEqual({
      microphone: { state: "active", authorizationGeneration: 2 },
      camera: { state: "ended" },
    });

    // Mutating the returned copy cannot alter registry state.
    if (states?.microphone !== undefined) {
      (states as { microphone: { state: string } }).microphone.state = "blocked";
    }
    expect(registry.getSourceStates("session-fixture-1")?.microphone).toEqual({
      state: "active",
      authorizationGeneration: 2,
    });

    registry.clearSession("session-fixture-1");
    expect(registry.getSourceStates("session-fixture-1")).toBeNull();
  });

  it("rejects invalid source kinds, states, session ids, and generations", () => {
    const registry = createRelaySourceRegistry();
    expect(() =>
      registry.setSourceState("", "microphone", "active"),
    ).toThrow(TypeError);
    expect(() =>
      registry.setSourceState("session-fixture-1", "speaker" as never, "active"),
    ).toThrow(RangeError);
    expect(() =>
      registry.setSourceState(
        "session-fixture-1",
        "microphone",
        "expired" as never,
      ),
    ).toThrow(RangeError);
    expect(() =>
      registry.setSourceState("session-fixture-1", "microphone", "active", -1),
    ).toThrow(RangeError);
  });
});

describe("relay envelope helpers", () => {
  it("validates the frozen envelope shape and rejects malformed values", () => {
    const valid = envelope();
    expect(isWellFormedRelayEnvelope(valid)).toBe(true);
    expect(isWellFormedRelayEnvelope(null)).toBe(false);
    expect(
      isWellFormedRelayEnvelope({ ...valid, kind: "data" }),
    ).toBe(false);
    expect(
      isWellFormedRelayEnvelope({ ...valid, sourceKind: "speaker" }),
    ).toBe(false);
    expect(
      isWellFormedRelayEnvelope({ ...valid, authorizationGeneration: -1 }),
    ).toBe(false);
    expect(
      isWellFormedRelayEnvelope({ ...valid, sequence: 1.5 }),
    ).toBe(false);
    expect(
      isWellFormedRelayEnvelope({ ...valid, payload: { mimeType: "", data: "" } }),
    ).toBe(false);
  });

  it("normalizes only contract fields and clears the transient buffer", () => {
    const source = {
      ...envelope(),
      extra: "drop-me",
      payload: { mimeType: "audio/pcm", data: "AAECAwQ=", extra: "drop-me" },
    } as unknown as RelayEnvelope;
    const normalized = normalizeRelayEnvelope(source);
    expect(normalized).toEqual(envelope());
    expect(Object.keys(normalized.payload).sort()).toEqual(["data", "mimeType"]);

    clearRelayEnvelopeBuffer(normalized);
    expect(normalized.payload.data).toBe("");
    expect(source.payload.data).toBe("AAECAwQ=");

    const frozen = Object.freeze({
      ...envelope(),
      payload: Object.freeze({ mimeType: "audio/pcm", data: "AAECAwQ=" }),
    });
    expect(() => clearRelayEnvelopeBuffer(frozen)).not.toThrow();
  });
});
