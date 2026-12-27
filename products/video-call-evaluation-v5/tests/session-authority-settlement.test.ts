import { describe, expect, it } from "vitest";

import { SETTLEMENT_GRACE_SECONDS } from "../lib/contracts";
import { isSessionAuthorityError } from "../lib/session/errors";
import { SETTLEMENT_DEADLINE_MS } from "../lib/session/settlement";
import {
  createHarness,
  createSession,
  makeUsageEvent,
} from "./support/session-authority-harness";

function usage(
  harness: ReturnType<typeof createHarness>,
  sessionId: string,
  chargeUsd = 0.5,
  overrides: Parameters<typeof makeUsageEvent>[1] = {},
) {
  return harness.authority.systemTransition(sessionId, {
    type: "usage",
    serverNow: harness.time.clock.nowServer(),
    usageEvent: makeUsageEvent(sessionId, { chargeUsd, ...overrides }),
  });
}

async function endSession(
  harness: ReturnType<typeof createHarness>,
  sessionId: string,
  capability: string,
) {
  return harness.authority.command(sessionId, { capability, action: "end_session" });
}

describe("provider usage and settlement", () => {
  it("reports accepted usage as attributable in-flight spend, not trusted accrued", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie } = await createSession(harness, {
      spendCapDollars: 3,
    });

    const state = await usage(harness, sessionId, 0.75);
    expect(state.attributableInFlightCents).toBe(75);
    expect(state.trustedAccruedCents).toBe(0);

    const snapshot = await harness.authority.snapshot(sessionId, sessionCookie);
    expect(snapshot.attributableInFlightCents).toBe(75);
    expect(snapshot.trustedAccruedCents).toBe(0);
    expect(snapshot.warningReason).toBe("none");
    expect(snapshot.limitState).toBe("none");
  });

  it("settles a reservation only when final supported provider accounting is present", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await usage(harness, sessionId, 0.5);
    await usage(harness, sessionId, 0.25);
    const ended = await endSession(harness, sessionId, capability);
    expect(ended.phase).toBe("ending");
    expect(ended.state.settlementState).toBe("settling");
    expect(ended.state.reservationState).toBe("reserved");
    expect(harness.scheduler.pendingCount).toBe(1);

    const finalized = harness.authority.finalizeSettlement(sessionId);
    expect(finalized.settlementState).toBe("settled");
    expect(finalized.state.phase).toBe("settled");
    expect(finalized.state.settlementState).toBe("settled");
    expect(finalized.state.reservationState).toBe("settled");
    expect(finalized.state.trustedAccruedCents).toBe(75);
    expect(finalized.state.attributableInFlightCents).toBe(0);
    expect(record.phase).toBe("settled");
    expect(
      harness.authority.ledger.listSessionEntries(sessionId).map((e) => e.state),
    ).toEqual(["settled", "settled"]);
    expect(harness.metrics.snapshot().totals.settlement_latency).toBeGreaterThanOrEqual(
      0,
    );
    expect(harness.logSink.snapshot().map((event) => event.event)).toContain(
      "session_settled",
    );
    // The settlement deadline is cancelled once settlement completes.
    expect(harness.scheduler.pendingCount).toBe(0);
    harness.time.advance(SETTLEMENT_DEADLINE_MS);
    harness.scheduler.runDue();
    expect(record.settlementState).toBe("settled");
  });

  it("moves to settling phase when provider accounting arrives after ending", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await endSession(harness, sessionId, capability);
    expect(record.phase).toBe("ending");

    const settling = await usage(harness, sessionId, 0.4);
    expect(settling.phase).toBe("settling");
    expect(settling.settlementState).toBe("settling");
    expect(settling.attributableInFlightCents).toBe(40);

    const finalized = harness.authority.finalizeSettlement(sessionId);
    expect(finalized.settlementState).toBe("settled");
  });

  it("blocks settlement and keeps the reservation unsettled when no usage was observed", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await endSession(harness, sessionId, capability);

    const finalized = harness.authority.finalizeSettlement(sessionId);
    expect(finalized.settlementState).toBe("blocked_unsettled");
    expect(finalized.state.phase).toBe("blocked");
    expect(finalized.state.settlementState).toBe("blocked_unsettled");
    expect(finalized.state.reservationState).toBe("reserved");
    expect(record.reservationState).toBe("reserved");
    expect(harness.metrics.snapshot().totals.stuck_reservations).toBe(1);
    const blockedLog = harness.logSink
      .snapshot()
      .find((event) => event.event === "settlement_blocked");
    expect(blockedLog?.failureClass).toBe("missing_usage");
  });

  it("blocks settlement for unsupported tariff usage and never silently releases it", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await endSession(harness, sessionId, capability);

    await expect(
      usage(harness, sessionId, 0.5, { tariffId: "unknown-tariff" }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "internal_error",
    );

    expect(record.settlementState).toBe("blocked_unsettled");
    expect(record.phase).toBe("blocked");
    expect(harness.authority.ledger.usageEntryCount(sessionId)).toBe(0);
    expect(harness.authority.ledger.hasUnsupportedUsage(sessionId)).toBe(true);

    const finalized = harness.authority.finalizeSettlement(sessionId);
    expect(finalized.settlementState).toBe("blocked_unsettled");
    expect(harness.authority.releaseSession(sessionId)).toEqual({
      ok: false,
      reason: "settlement_blocked",
    });
    expect(record.reservationState).toBe("reserved");
  });

  it("blocks settlement for malformed and unattributable usage", async () => {
    const harness = createHarness();
    const first = await createSession(harness);
    await endSession(harness, first.sessionId, first.capability);

    await expect(
      harness.authority.systemTransition(first.sessionId, {
        type: "usage",
        serverNow: harness.time.clock.nowServer(),
        usageEvent: "not-an-event" as never,
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "internal_error",
    );
    expect(first.record.settlementState).toBe("blocked_unsettled");

    const second = await createSession(harness);
    await endSession(harness, second.sessionId, second.capability);
    await expect(
      harness.authority.systemTransition(second.sessionId, {
        type: "usage",
        serverNow: harness.time.clock.nowServer(),
        usageEvent: makeUsageEvent("some-other-session", { chargeUsd: 0.5 }),
      }),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "internal_error",
    );
    expect(second.record.settlementState).toBe("blocked_unsettled");
    expect(second.record.phase).toBe("blocked");
  });

  it("blocks a settlement superseded by late provider usage", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await usage(harness, sessionId, 0.5);
    await endSession(harness, sessionId, capability);
    expect(harness.authority.finalizeSettlement(sessionId).settlementState).toBe(
      "settled",
    );
    expect(record.reservationState).toBe("settled");

    await expect(usage(harness, sessionId, 0.25)).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "internal_error",
    );
    expect(record.settlementState).toBe("blocked_unsettled");
    expect(record.phase).toBe("blocked");
    expect(record.reservationState).toBe("partially_settled");
    // The late usage was still recorded truthfully in the ledger.
    expect(harness.authority.ledger.usageEntryCount(sessionId)).toBe(2);
  });

  it("blocks settlement when the 300-second settlement deadline elapses after ending", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await endSession(harness, sessionId, capability);

    harness.time.advance(SETTLEMENT_GRACE_SECONDS * 1000 - 1_000);
    expect(harness.scheduler.runDue()).toBe(0);
    expect(record.settlementState).toBe("settling");

    harness.time.advance(1_000);
    expect(harness.scheduler.runDue()).toBe(1);
    expect(record.settlementState).toBe("blocked_unsettled");
    expect(record.phase).toBe("blocked");
    expect(record.reservationState).toBe("reserved");
    expect(harness.metrics.snapshot().totals.stuck_reservations).toBe(1);
    const blockedLog = harness.logSink
      .snapshot()
      .find((event) => event.event === "settlement_blocked");
    expect(blockedLog?.failureClass).toBe("settlement_deadline_exceeded");
  });
});

describe("explicit release", () => {
  it("releases a settling session with zero relay envelopes and zero provider usage", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await endSession(harness, sessionId, capability);

    const released = harness.authority.releaseSession(sessionId);
    expect(released.ok).toBe(true);
    if (!released.ok) {
      return;
    }
    expect(released.state.phase).toBe("released");
    expect(released.state.settlementState).toBe("released");
    expect(released.state.reservationState).toBe("released");
    expect(record.settlementState).toBe("released");
    expect(harness.scheduler.pendingCount).toBe(0);
    expect(harness.logSink.snapshot().map((event) => event.event)).toContain(
      "session_released",
    );
    // Settlement finalization is idempotent and preserves the release.
    expect(harness.authority.finalizeSettlement(sessionId).settlementState).toBe(
      "released",
    );
  });

  it("refuses release once any relay envelope was accepted", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    const relayed = harness.authority.acceptRelayEnvelope(sessionId, 0, {
      kind: "audio",
      sourceKind: "microphone",
      authorizationGeneration: 0,
      sequence: 1,
      payload: { mimeType: "audio/pcm", data: "AAEC" },
    });
    expect(relayed.ok).toBe(true);
    await endSession(harness, sessionId, capability);

    expect(harness.authority.releaseSession(sessionId)).toEqual({
      ok: false,
      reason: "relay_envelopes_present",
    });
    expect(record.settlementState).toBe("settling");
    expect(record.reservationState).toBe("reserved");
  });

  it("refuses release once any provider usage was observed", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    await usage(harness, sessionId, 0.01);
    await endSession(harness, sessionId, capability);

    expect(harness.authority.releaseSession(sessionId)).toEqual({
      ok: false,
      reason: "provider_usage_present",
    });
    expect(record.settlementState).toBe("settling");
  });

  it("refuses release before ending and after a blocked settlement", async () => {
    const harness = createHarness();
    const { sessionId, capability, record } = await createSession(harness);
    expect(harness.authority.releaseSession(sessionId)).toEqual({
      ok: false,
      reason: "not_settling",
    });
    expect(harness.authority.releaseSession("missing-session")).toEqual({
      ok: false,
      reason: "session_not_found",
    });

    await endSession(harness, sessionId, capability);
    harness.time.advance(SETTLEMENT_DEADLINE_MS);
    harness.scheduler.runDue();
    expect(record.settlementState).toBe("blocked_unsettled");
    expect(harness.authority.releaseSession(sessionId)).toEqual({
      ok: false,
      reason: "settlement_blocked",
    });
    expect(record.reservationState).toBe("reserved");
  });
});

describe("settlement transitions require a settled or released reservation", () => {
  it("refuses to finalize settlement before ending", async () => {
    const harness = createHarness();
    const { sessionId } = await createSession(harness);
    expect(() => harness.authority.finalizeSettlement(sessionId)).toThrow(
      /not entered settlement/,
    );
  });

  it("records settlement latency from ending to settlement", async () => {
    const harness = createHarness();
    const { sessionId, capability } = await createSession(harness);
    await usage(harness, sessionId, 0.5);
    await endSession(harness, sessionId, capability);
    harness.time.advance(12_000);
    const finalized = harness.authority.finalizeSettlement(sessionId);
    expect(finalized.settlementState).toBe("settled");
    expect(harness.metrics.snapshot().totals.settlement_latency).toBe(12_000);
  });
});
