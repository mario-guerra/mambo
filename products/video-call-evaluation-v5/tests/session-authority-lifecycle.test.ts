import { describe, expect, it } from "vitest";

import { SESSION_MAX_TTL_MS } from "../lib/session/repository";
import { isSessionAuthorityError } from "../lib/session/errors";
import type { RelayEnvelope } from "../lib/contracts";
import {
  NOW,
  createHarness,
  createSession,
  makeReadinessDecision,
  makeUsageEvent,
} from "./support/session-authority-harness";

function relayEnvelope(overrides: Partial<RelayEnvelope> = {}): RelayEnvelope {
  return {
    kind: "audio",
    sourceKind: "microphone",
    authorizationGeneration: 0,
    sequence: 1,
    payload: { mimeType: "audio/pcm;codec=opus", data: "AAECAwQ=" },
    ...overrides,
  };
}

function selectSourcesPayload(
  overrides: Partial<Record<"microphone" | "camera" | "screen", boolean>> = {},
) {
  return {
    sourceSelections: { microphone: true, camera: true, screen: false, ...overrides },
  };
}

describe("create", () => {
  it("creates a session in created phase with the exact reservation and one capability", async () => {
    const harness = createHarness();
    const { response, record, sessionCookie, recoveryCookie } = await createSession(
      harness,
      { durationMinutes: 5, spendCapDollars: 2 },
    );

    expect(response.phase).toBe("created");
    expect(response.bounds).toEqual({
      durationMinutes: 5,
      spendCapCents: 200,
      reservationCents: 200,
    });
    expect(record.phase).toBe("created");
    expect(record.reservationState).toBe("reserved");
    expect(record.settlementState).toBe("not_started");
    expect(harness.repository.sessionCount).toBe(1);
    expect(harness.repository.capabilityCount).toBe(1);
    expect(sessionCookie).not.toBe(recoveryCookie);
    expect(
      (harness.repository.getCapability(
        harness.repository.capabilityKernel.hash(response.capability),
      ) ?? { sessionId: null }).sessionId,
    ).toBe(response.sessionId);
    expect(harness.logSink.snapshot().map((event) => event.event)).toContain(
      "session_created",
    );
  });

  it("rejects a blocked readiness decision without creating a session", async () => {
    const harness = createHarness({
      readiness: (input) =>
        makeReadinessDecision(input.durationMinutes, input.serverNow, {
          capturePermitted: false,
          reason: "revoked",
        }),
    });
    await expect(
      harness.authority.create({
        topic: "placeholder-topic",
        durationMinutes: 5,
        spendCapDollars: 1,
        cameraSelected: false,
        screenSelected: false,
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "readiness_blocked",
    );
    expect(harness.repository.sessionCount).toBe(0);
    expect(harness.repository.capabilityCount).toBe(0);
  });
});

describe("ActiveTransition: created to active", () => {
  it("activates on an authorized microphone relay envelope under current generation and readiness", async () => {
    const harness = createHarness();
    const { sessionId, record } = await createSession(harness);
    const chainHeadBefore = record.capabilityChainHeadHash;

    const decision = harness.authority.acceptRelayEnvelope(
      sessionId,
      0,
      relayEnvelope(),
    );

    expect(decision).toMatchObject({
      ok: true,
      activated: true,
      relayEnvelopeCount: 1,
    });
    if (!decision.ok) {
      return;
    }
    expect(decision.state.phase).toBe("active");
    expect(record.phase).toBe("active");
    expect(harness.metrics.snapshot().totals.active_sessions).toBe(1);
    expect(harness.logSink.snapshot().map((event) => event.event)).toContain(
      "session_activated",
    );
    // No capability is consumed per envelope.
    expect(harness.repository.capabilityCount).toBe(1);
    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
  });

  it("cannot activate from a visual-only envelope", async () => {
    const harness = createHarness();
    const { sessionId, record } = await createSession(harness);

    const decision = harness.authority.acceptRelayEnvelope(
      sessionId,
      0,
      relayEnvelope({
        kind: "visual",
        sourceKind: "camera",
        payload: { mimeType: "image/jpeg", data: "AAECAwQ=" },
      }),
    );

    expect(decision).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "activation_requires_microphone",
    });
    expect(record.phase).toBe("created");
    expect(harness.metrics.snapshot().totals.active_sessions).toBe(0);
    expect(harness.logSink.snapshot().map((event) => event.event)).not.toContain(
      "session_activated",
    );
  });

  it("refuses activation when readiness is not current", async () => {
    let current = true;
    const harness = createHarness({
      readiness: (input) =>
        current
          ? makeReadinessDecision(input.durationMinutes, input.serverNow)
          : makeReadinessDecision(input.durationMinutes, input.serverNow, {
              capturePermitted: false,
              reason: "attestation_too_old",
            }),
    });
    const { sessionId, record } = await createSession(harness);
    current = false;

    const decision = harness.authority.acceptRelayEnvelope(
      sessionId,
      0,
      relayEnvelope(),
    );
    expect(decision).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "readiness_not_current",
    });
    expect(record.phase).toBe("created");
  });

  it("rejects stale generations, unselected sources, mismatched modalities, and malformed envelopes", async () => {
    const harness = createHarness();
    const { sessionId, record } = await createSession(harness, {
      cameraSelected: false,
      screenSelected: false,
    });

    expect(
      harness.authority.acceptRelayEnvelope(sessionId, 1, relayEnvelope()),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "stale_generation",
    });
    expect(
      harness.authority.acceptRelayEnvelope(
        sessionId,
        0,
        relayEnvelope({ authorizationGeneration: 3 }),
      ),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "stale_generation",
    });
    expect(
      harness.authority.acceptRelayEnvelope(
        sessionId,
        0,
        relayEnvelope({ sourceKind: "camera" }),
      ),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "modality_source_mismatch",
    });
    expect(
      harness.authority.acceptRelayEnvelope(
        sessionId,
        0,
        relayEnvelope({
          kind: "visual",
          sourceKind: "camera",
          payload: { mimeType: "image/jpeg", data: "AAEC" },
        }),
      ),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "source_not_selected",
    });
    expect(
      harness.authority.acceptRelayEnvelope(sessionId, 0, {
        ...relayEnvelope(),
        payload: { mimeType: "", data: "AAEC" },
      }),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "malformed_envelope",
    });
    expect(
      harness.authority.acceptRelayEnvelope("missing-session", 0, relayEnvelope()),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "session_not_found",
    });

    // No rejected envelope mutated lifecycle state or relay accounting.
    expect(record.phase).toBe("created");
    // Rejected envelopes were never counted as accepted relay envelopes.
    expect(
      harness.authority.acceptRelayEnvelope(sessionId, 0, relayEnvelope()),
    ).toMatchObject({ ok: true, relayEnvelopeCount: 1 });
  });

  it("accepts camera and screen envelopes once active without re-activating", async () => {
    const harness = createHarness();
    const { sessionId } = await createSession(harness, {
      cameraSelected: true,
      screenSelected: true,
    });
    expect(harness.authority.acceptRelayEnvelope(sessionId, 0, relayEnvelope()).ok).toBe(
      true,
    );

    const visual = harness.authority.acceptRelayEnvelope(
      sessionId,
      0,
      relayEnvelope({
        kind: "visual",
        sourceKind: "screen",
        sequence: 2,
        payload: { mimeType: "image/jpeg", data: "AAEC" },
      }),
    );
    expect(visual).toMatchObject({
      ok: true,
      activated: false,
      relayEnvelopeCount: 2,
    });
    expect(harness.metrics.snapshot().totals.active_sessions).toBe(1);
  });

  it("uses the generation produced by select_sources for relay authorization", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await createSession(harness, {
      cameraSelected: false,
    });

    const selected = await harness.authority.command(sessionId, {
      capability,
      action: "select_sources",
      payload: selectSourcesPayload({ camera: true, screen: true }),
    });
    expect(selected.authorizationGeneration).toBe(1);

    expect(
      harness.authority.acceptRelayEnvelope(sessionId, 0, relayEnvelope()),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "stale_generation",
    });
    expect(
      harness.authority.acceptRelayEnvelope(
        sessionId,
        1,
        relayEnvelope({ authorizationGeneration: 1 }),
      ),
    ).toMatchObject({ ok: true, activated: true });
  });

  it("rejects relay envelopes once the session is no longer active", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await createSession(harness);
    harness.authority.acceptRelayEnvelope(sessionId, 0, relayEnvelope());
    await harness.authority.command(sessionId, {
      capability,
      action: "end_session",
    });

    expect(
      harness.authority.acceptRelayEnvelope(sessionId, 0, relayEnvelope()),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "session_not_active",
    });
  });
});

describe("command: atomic capability consumption and mutation", () => {
  it("select_sources consumes one capability, issues one successor, and increments the generation", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    const chainHeadBefore = record.capabilityChainHeadHash;

    const response = await harness.authority.command(sessionId, {
      capability,
      action: "select_sources",
      payload: selectSourcesPayload({ camera: false, screen: true }),
    });

    expect(response.phase).toBe("created");
    expect(response.authorizationGeneration).toBe(1);
    expect(response.state.sourceSelections).toEqual({
      microphone: true,
      camera: false,
      screen: true,
    });
    expect(response.successorCapability).not.toBe(capability);
    expect(harness.repository.capabilityCount).toBe(2);
    expect(
      harness.repository.getCapability(
        harness.repository.capabilityKernel.hash(capability),
      )?.consumed,
    ).toBe(true);
    const successorHash = harness.repository.capabilityKernel.hash(
      response.successorCapability,
    );
    expect(record.capabilityChainHeadHash).toBe(successorHash);
    expect(record.capabilityChainHeadHash).not.toBe(chainHeadBefore);
    expect(harness.repository.getCapability(successorHash)?.consumed).toBe(false);
  });

  it("end_session enters ending and settling without changing the generation", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);

    const response = await harness.authority.command(sessionId, {
      capability,
      action: "end_session",
    });

    expect(response.phase).toBe("ending");
    expect(response.authorizationGeneration).toBe(0);
    expect(response.state.settlementState).toBe("settling");
    expect(response.state.reservationState).toBe("reserved");
    expect(record.settlementState).toBe("settling");
    expect(harness.scheduler.pendingCount).toBe(1);
    expect(harness.repository.capabilityCount).toBe(2);
  });

  it("produces exactly one winner and one invalid_capability for competing mutations", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);

    const results = await Promise.allSettled([
      harness.authority.command(sessionId, {
        capability,
        action: "select_sources",
        payload: selectSourcesPayload({ camera: false }),
      }),
      harness.authority.command(sessionId, {
        capability,
        action: "select_sources",
        payload: selectSourcesPayload({ screen: true }),
      }),
    ]);

    const fulfilled = results.filter((result) => result.status === "fulfilled");
    const rejected = results.filter((result) => result.status === "rejected");
    expect(fulfilled).toHaveLength(1);
    expect(rejected).toHaveLength(1);
    const rejection = (rejected[0] as PromiseRejectedResult).reason;
    expect(isSessionAuthorityError(rejection)).toBe(true);
    expect((rejection as { code: string }).code).toBe("invalid_capability");

    // Exactly one mutation, one consumed capability, and one successor.
    expect(record.authorizationGeneration).toBe(1);
    expect(harness.repository.capabilityCount).toBe(2);
  });

  it("does not consume the capability or issue a successor when a precondition is rejected", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);

    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "request_evaluation",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) &&
        error.code === "evaluation_not_authorized",
    );

    expect(harness.repository.capabilityCount).toBe(1);
    expect(
      harness.repository.getCapability(
        harness.repository.capabilityKernel.hash(capability),
      )?.consumed,
    ).toBe(false);
    expect(record.phase).toBe("created");

    // The same capability still authorizes an accepted mutation afterwards.
    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "select_sources",
        payload: selectSourcesPayload(),
      }),
    ).resolves.toMatchObject({ phase: "created" });
  });

  it("rejects select_sources without the required microphone without consuming authority", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await createSession(harness);

    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "select_sources",
        payload: {
          sourceSelections: { microphone: false, camera: true, screen: false },
        },
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "malformed_request",
    );
    expect(harness.repository.capabilityCount).toBe(1);
    expect(
      harness.repository.getCapability(
        harness.repository.capabilityKernel.hash(capability),
      )?.consumed,
    ).toBe(false);
  });

  it("rejects malformed commands without mutating state", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);

    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "unknown_action",
      } as never),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "malformed_request",
    );
    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "end_session",
        payload: { unexpected: true },
      } as never),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "malformed_request",
    );
    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "select_sources",
        payload: { sourceSelections: { microphone: true, camera: "yes" } },
      } as never),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "malformed_request",
    );
    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "end_session",
        extra: true,
      } as never),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "malformed_request",
    );
    expect(harness.repository.capabilityCount).toBe(1);
    expect(record.phase).toBe("created");
  });

  it("fails closed with invalid_capability for malformed, cross-session, revoked, and duplicate capabilities", async () => {
    const harness = createHarness();
    const first = await createSession(harness);
    const second = await createSession(harness);

    // Malformed value.
    await expect(
      harness.authority.command(first.sessionId, {
        capability: "not-a-capability",
        action: "end_session",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "invalid_capability",
    );
    // Missing value.
    await expect(
      harness.authority.command(first.sessionId, {
        action: "end_session",
      } as never),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "invalid_capability",
    );
    // Cross-session value.
    await expect(
      harness.authority.command(first.sessionId, {
        capability: second.capability,
        action: "end_session",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "invalid_capability",
    );
    // Revoked value.
    harness.repository.revokeCapability(
      harness.repository.capabilityKernel.hash(first.capability),
    );
    await expect(
      harness.authority.command(first.sessionId, {
        capability: first.capability,
        action: "end_session",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "invalid_capability",
    );

    expect(first.record.phase).toBe("created");
    expect(second.record.phase).toBe("created");
    expect(harness.repository.capabilityCount).toBe(2);
  });

  it("rejects a duplicate submission after the successor was issued", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await createSession(harness);
    await harness.authority.command(sessionId, {
      capability,
      action: "select_sources",
      payload: selectSourcesPayload(),
    });

    await expect(
      harness.authority.command(sessionId, {
        capability,
        action: "select_sources",
        payload: selectSourcesPayload(),
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "invalid_capability",
    );
    expect(harness.repository.capabilityCount).toBe(2);
  });

  it("rejects commands for unknown and expired sessions", async () => {
    const harness = createHarness();
    await expect(
      harness.authority.command("missing-session", {
        capability: "x",
        action: "end_session",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "session_not_found",
    );

    const { sessionId, capability } = await createSession(harness);
    harness.time.advance(SESSION_MAX_TTL_MS);
    await expect(
      harness.authority.command(sessionId, { capability, action: "end_session" }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "session_expired",
    );
  });
});

describe("cutoff", () => {
  it("cuts off at the selected duration on lazy server-time evaluation and revokes relay authority", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie, record } = await createSession(harness, {
      durationMinutes: 5,
      spendCapDollars: 1,
    });

    harness.time.advance(299_000);
    const before = await harness.authority.snapshot(sessionId, sessionCookie);
    expect(before.limitState).toBe("warning");
    expect(before.warningReason).toBe("time_80");
    expect(before.phase).toBe("created");

    harness.time.advance(1_000);
    const cutoff = await harness.authority.snapshot(sessionId, sessionCookie);
    expect(cutoff.elapsedSecondsServer).toBe(300);
    expect(cutoff.limitState).toBe("cutoff");
    expect(cutoff.phase).toBe("ending");
    expect(cutoff.settlementState).toBe("settling");
    expect(cutoff.authorizationGeneration).toBe(1);
    expect(record.reservationState).toBe("reserved");
    expect(record.phase).toBe("ending");
    expect(harness.metrics.snapshot().totals.cutoffs).toBe(1);
    expect(harness.logSink.snapshot().map((event) => event.event)).toContain(
      "session_cutoff",
    );
    expect(harness.scheduler.pendingCount).toBe(1);

    // Relay authority is revoked: no envelope is accepted any more.
    expect(
      harness.authority.acceptRelayEnvelope(
        sessionId,
        1,
        relayEnvelope({ authorizationGeneration: 1 }),
      ),
    ).toEqual({
      ok: false,
      code: "relay_rejected",
      reason: "session_not_active",
    });
  });

  it("cuts off when attributable in-flight spend reaches the cap", async () => {
    const harness = createHarness();
    const { sessionId, record } = await createSession(harness, {
      spendCapDollars: 1,
      durationMinutes: 10,
    });

    const warned = await harness.authority.systemTransition(sessionId, {
      type: "usage",
      serverNow: harness.time.clock.nowServer(),
      usageEvent: makeUsageEvent(sessionId, { chargeUsd: 0.8 }),
    });
    expect(warned.limitState).toBe("warning");
    expect(warned.warningReason).toBe("spend_80");
    expect(warned.attributableInFlightCents).toBe(80);
    expect(warned.phase).toBe("created");

    const cutoff = await harness.authority.systemTransition(sessionId, {
      type: "usage",
      serverNow: harness.time.clock.nowServer(),
      usageEvent: makeUsageEvent(sessionId, { chargeUsd: 0.2 }),
    });
    expect(cutoff.limitState).toBe("cutoff");
    expect(cutoff.phase).toBe("ending");
    expect(cutoff.settlementState).toBe("settling");
    expect(cutoff.authorizationGeneration).toBe(1);
    expect(cutoff.attributableInFlightCents).toBe(100);
    expect(record.ledgerEntryIds).toHaveLength(2);
    expect(harness.metrics.snapshot().totals.cutoffs).toBe(1);
  });

  it("reservation alone never warns or cuts off", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie, record } = await createSession(harness, {
      spendCapDollars: 5,
      durationMinutes: 10,
    });

    const snapshot = await harness.authority.snapshot(sessionId, sessionCookie);
    expect(snapshot.spendCapCents).toBe(500);
    expect(snapshot.trustedAccruedCents).toBe(0);
    expect(snapshot.attributableInFlightCents).toBe(0);
    expect(snapshot.warningReason).toBe("none");
    expect(snapshot.limitState).toBe("none");
    expect(record.reservationState).toBe("reserved");
    expect(record.phase).toBe("created");
  });

  it("applies an explicit cutoff transition once and is idempotent afterwards", async () => {
    const harness = createHarness();
    const { sessionId, record } = await createSession(harness);
    harness.authority.acceptRelayEnvelope(sessionId, 0, relayEnvelope());

    const cut = await harness.authority.systemTransition(sessionId, {
      type: "cutoff",
      serverNow: harness.time.clock.nowServer(),
    });
    expect(cut.phase).toBe("ending");
    expect(cut.settlementState).toBe("settling");
    expect(cut.authorizationGeneration).toBe(1);
    expect(record.phase).toBe("ending");

    const again = await harness.authority.systemTransition(sessionId, {
      type: "cutoff",
      serverNow: harness.time.clock.nowServer(),
    });
    expect(again.phase).toBe("ending");
    expect(again.authorizationGeneration).toBe(1);
    expect(harness.metrics.snapshot().totals.cutoffs).toBe(1);
    expect(harness.scheduler.pendingCount).toBe(1);
  });
});

describe("revocation and expiry transitions", () => {
  it("revokes stale authority and blocks the session", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);

    const state = await harness.authority.systemTransition(sessionId, {
      type: "revocation",
      serverNow: harness.time.clock.nowServer(),
      reason: "attestation revoked",
    });

    expect(state.phase).toBe("blocked");
    expect(state.settlementState).toBe("settling");
    expect(state.authorizationGeneration).toBe(1);
    expect(record.phase).toBe("blocked");
    expect(harness.repository.getCapability(record.capabilityChainHeadHash)?.revoked).toBe(
      true,
    );
    expect(harness.scheduler.pendingCount).toBe(1);

    await expect(
      harness.authority.command(sessionId, { capability, action: "end_session" }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "invalid_capability",
    );
    expect(harness.logSink.snapshot().map((event) => event.event)).toContain(
      "session_revoked",
    );

    await expect(
      harness.authority.systemTransition(sessionId, {
        type: "revocation",
        serverNow: harness.time.clock.nowServer(),
        reason: "",
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "malformed_request",
    );
  });

  it("refuses expiry before the absolute 24-hour expiry", async () => {
    const harness = createHarness();
    const { sessionId } = await createSession(harness);
    await expect(
      harness.authority.systemTransition(sessionId, {
        type: "expiry",
        serverNow: new Date(NOW.getTime() + SESSION_MAX_TTL_MS - 1_000),
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "malformed_request",
    );
  });

  it("expires at the absolute 24-hour boundary, revoking authority and blocking an unsettled reservation", async () => {
    const harness = createHarness();
    const { sessionId, record, capability } = await createSession(harness);
    const expiresAt = new Date(record.expiresAtServer);

    harness.time.set(expiresAt);
    const state = await harness.authority.systemTransition(sessionId, {
      type: "expiry",
      serverNow: expiresAt,
    });

    expect(state.phase).toBe("expired");
    expect(state.settlementState).toBe("blocked_unsettled");
    expect(state.reservationState).toBe("reserved");
    expect(record.capabilityChainHeadHash.length).toBeGreaterThan(0);
    expect(harness.repository.getCapability(record.capabilityChainHeadHash)?.revoked).toBe(
      true,
    );
    expect(harness.metrics.snapshot().totals.stuck_reservations).toBe(1);

    await expect(
      harness.authority.command(sessionId, { capability, action: "end_session" }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "session_expired",
    );
    // The expiry transition is idempotent.
    await expect(
      harness.authority.systemTransition(sessionId, {
        type: "expiry",
        serverNow: new Date(expiresAt.getTime() + 1_000),
      }),
    ).resolves.toMatchObject({ phase: "expired" });
  });

  it("never extends the absolute expiry through capability rotation", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    const expiresAtBefore = record.expiresAtServer;

    let current = capability;
    for (let round = 0; round < 3; round += 1) {
      const response = await harness.authority.command(sessionId, {
        capability: current,
        action: "select_sources",
        payload: selectSourcesPayload({ screen: round % 2 === 0 }),
      });
      current = response.successorCapability;
    }

    expect(record.expiresAtServer).toBe(expiresAtBefore);
    const successor = harness.repository.getCapability(
      harness.repository.capabilityKernel.hash(current),
    );
    expect(successor?.expiresAtServer).toBe(expiresAtBefore);
  });

  it("keeps a settled settlement state when the session later expires", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await harness.authority.systemTransition(sessionId, {
      type: "usage",
      serverNow: harness.time.clock.nowServer(),
      usageEvent: makeUsageEvent(sessionId, { chargeUsd: 0.5 }),
    });
    await harness.authority.command(sessionId, { capability, action: "end_session" });
    const settled = harness.authority.finalizeSettlement(sessionId);
    expect(settled.settlementState).toBe("settled");

    const expiresAt = new Date(record.expiresAtServer);
    harness.time.set(expiresAt);
    const expired = await harness.authority.systemTransition(sessionId, {
      type: "expiry",
      serverNow: expiresAt,
    });
    expect(expired.phase).toBe("expired");
    expect(expired.settlementState).toBe("settled");
    expect(expired.reservationState).toBe("settled");
  });
});

describe("readSessionProjection and connection state hint", () => {
  it("projects authoritative session state and reports the transport connection hint", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie } = await createSession(harness);

    const projection = harness.authority.readSessionProjection(sessionId);
    expect(projection).toMatchObject({
      phase: "created",
      spendCapCents: 300,
      elapsedSecondsServer: 0,
      settlementState: "not_started",
      reservationState: "reserved",
      retryCount: 0,
    });
    expect(harness.authority.readSessionProjection("missing-session")).toBeNull();

    const initial = await harness.authority.snapshot(sessionId, sessionCookie);
    expect(initial.connectionStateHint).toBe("closed");
    expect(harness.authority.reportConnectionState(sessionId, "connected")).toBe(
      true,
    );
    const connected = await harness.authority.snapshot(sessionId, sessionCookie);
    expect(connected.connectionStateHint).toBe("connected");
    expect(harness.authority.reportConnectionState("missing-session", "lost")).toBe(
      false,
    );
    expect(() =>
      harness.authority.reportConnectionState(sessionId, "weird" as never),
    ).toThrow(RangeError);
  });
});
