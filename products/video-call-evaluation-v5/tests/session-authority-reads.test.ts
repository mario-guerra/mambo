import { describe, expect, it } from "vitest";

import { SESSION_MAX_TTL_MS } from "../lib/session/repository";
import { isSessionAuthorityError } from "../lib/session/errors";
import { SessionAuthorityService } from "../lib/session/authority";
import { CookieAuthority } from "../lib/session/cookies";
import { ManualScheduler } from "../lib/session/scheduler";
import { SessionRepository } from "../lib/session/repository";
import { InMemoryTariffRegistry } from "../lib/spend";
import {
  DEFAULT_TARIFFS,
  createClock,
  createHarness,
  createSession,
  makeReadinessDecision,
} from "./support/session-authority-harness";

describe("recovery", () => {
  it("returns the authoritative phase and chain head without consuming authority", async () => {
    const harness = createHarness();
    const { sessionId, recoveryCookie, record } = await createSession(harness);
    const chainHeadBefore = record.capabilityChainHeadHash;

    const recovery = await harness.authority.recover(sessionId, recoveryCookie);
    expect(recovery).toEqual({
      phase: "created",
      capabilityChainHead: chainHeadBefore,
    });
    expect(harness.repository.capabilityCount).toBe(1);
    expect(
      harness.repository.getCapability(chainHeadBefore)?.consumed,
    ).toBe(false);
    expect(record.phase).toBe("created");
    expect(
      Date.parse(record.expiresAtServer) - Date.parse(record.createdAtServer),
    ).toBe(SESSION_MAX_TTL_MS);
  });

  it("reflects a rotated chain head after an accepted mutation without replaying it", async () => {
    const harness = createHarness();
    const { sessionId, recoveryCookie, capability, record } = await createSession(
      harness,
    );
    const command = await harness.authority.command(sessionId, {
      capability,
      action: "select_sources",
      payload: {
        sourceSelections: { microphone: true, camera: false, screen: true },
      },
    });

    const recovery = await harness.authority.recover(sessionId, recoveryCookie);
    expect(recovery.capabilityChainHead).toBe(
      harness.repository.capabilityKernel.hash(command.successorCapability),
    );
    expect(recovery.capabilityChainHead).toBe(record.capabilityChainHeadHash);
    expect(record.authorizationGeneration).toBe(1);
    expect(harness.repository.capabilityCount).toBe(2);
  });

  it("authenticates only by the recovery cookie and never crosses sessions", async () => {
    const harness = createHarness();
    const first = await createSession(harness);
    const second = await createSession(harness);

    const failures = await Promise.all([
      harness.authority
        .recover(first.sessionId, first.sessionCookie)
        .catch((error: unknown) => error),
      harness.authority
        .recover(first.sessionId, second.recoveryCookie)
        .catch((error: unknown) => error),
      harness.authority
        .recover(first.sessionId, "v1.epoch.secret")
        .catch((error: unknown) => error),
      harness.authority
        .recover(first.sessionId, first.capability)
        .catch((error: unknown) => error),
      harness.authority
        .recover("missing-session", first.recoveryCookie)
        .catch((error: unknown) => error),
    ]);

    for (const failure of failures) {
      expect(isSessionAuthorityError(failure)).toBe(true);
      expect((failure as { code: string }).code).toBe("session_not_found");
    }
    expect(harness.repository.capabilityCount).toBe(2);
  });

  it("reports process loss truthfully for a cookie minted by another process epoch", async () => {
    const harness = createHarness({ processEpoch: "epoch-process-one" });
    const { sessionId, recoveryCookie } = await createSession(harness);

    const time = createClock(harness.time.clock.nowServer());
    const repository = new SessionRepository({
      clock: time.clock,
      processEpoch: "epoch-process-two",
    });
    const authority = new SessionAuthorityService({
      repository,
      cookieAuthority: new CookieAuthority({ processEpoch: repository.processEpoch }),
      readinessVerifier: {
        verify: (input) => makeReadinessDecision(input.durationMinutes, input.serverNow),
      },
      clock: time.clock,
      scheduler: new ManualScheduler(time.clock),
      tariffRegistry: new InMemoryTariffRegistry(DEFAULT_TARIFFS),
    });

    await expect(
      authority.recover(sessionId, recoveryCookie),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "process_loss",
    );
    expect(repository.sessionCount).toBe(0);
  });

  it("returns session_expired after the absolute 24-hour expiry", async () => {
    const harness = createHarness();
    const { sessionId, recoveryCookie } = await createSession(harness);
    harness.time.advance(SESSION_MAX_TTL_MS);

    await expect(
      harness.authority.recover(sessionId, recoveryCookie),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "session_expired",
    );
  });

  it("never extends the absolute expiry", async () => {
    const harness = createHarness();
    const { sessionId, recoveryCookie, sessionCookie, record } = await createSession(
      harness,
    );
    const expiresAtBefore = record.expiresAtServer;

    harness.time.advance(45_000);
    await harness.authority.recover(sessionId, recoveryCookie);
    await harness.authority.snapshot(sessionId, sessionCookie);

    expect(record.expiresAtServer).toBe(expiresAtBefore);
  });
});

describe("snapshot", () => {
  it("returns the authoritative reconciliation payload without consuming capabilities", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie, record } = await createSession(harness, {
      durationMinutes: 15,
      spendCapDollars: 4,
    });
    const chainHeadBefore = record.capabilityChainHeadHash;

    harness.time.advance(15_000);
    const snapshot = await harness.authority.snapshot(sessionId, sessionCookie);

    expect(snapshot).toEqual({
      phase: "created",
      connectionStateHint: "closed",
      bounds: {
        durationMinutes: 15,
        spendCapCents: 400,
        reservationCents: 400,
      },
      elapsedSecondsServer: 15,
      trustedAccruedCents: 0,
      attributableInFlightCents: 0,
      spendCapCents: 400,
      warningReason: "none",
      limitState: "none",
      sourceSelections: { microphone: true, camera: true, screen: false },
      authorizationGeneration: 0,
      capabilityChainHead: chainHeadBefore,
      settlementState: "not_started",
    });
    expect(harness.repository.capabilityCount).toBe(1);
    expect(harness.repository.getCapability(chainHeadBefore)?.consumed).toBe(false);
    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
  });

  it("authenticates only by the session cookie and never crosses sessions", async () => {
    const harness = createHarness();
    const first = await createSession(harness);
    const second = await createSession(harness);

    for (const attempt of [
      harness.authority.snapshot(first.sessionId, first.recoveryCookie),
      harness.authority.snapshot(first.sessionId, second.sessionCookie),
      harness.authority.snapshot(first.sessionId, "not-a-cookie"),
      harness.authority.snapshot("missing-session", first.sessionCookie),
    ]) {
      await expect(attempt).rejects.toSatisfy(
        (error: unknown) =>
          isSessionAuthorityError(error) && error.code === "session_not_found",
      );
    }
  });

  it("triggers lazy server-time limit evaluation for warning and cutoff", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie, record } = await createSession(harness, {
      durationMinutes: 5,
      spendCapDollars: 1,
    });

    // Reconciliation at 15-second intervals stays well inside the bucket:
    // each 15 s interval refills three snapshot tokens.
    for (let step = 1; step <= 15; step += 1) {
      harness.time.advance(15_000);
      const snapshot = await harness.authority.snapshot(sessionId, sessionCookie);
      expect(snapshot.elapsedSecondsServer).toBe(step * 15);
    }
    expect(record.warningReason).toBe("none");
    expect(record.limitState).toBe("none");

    // 80% of a five-minute session is 240 seconds.
    harness.time.advance(15_000);
    const warning = await harness.authority.snapshot(sessionId, sessionCookie);
    expect(warning.elapsedSecondsServer).toBe(240);
    expect(warning.warningReason).toBe("time_80");
    expect(warning.limitState).toBe("warning");
    expect(record.phase).toBe("created");

    harness.time.advance(60_000);
    const cutoff = await harness.authority.snapshot(sessionId, sessionCookie);
    expect(cutoff.elapsedSecondsServer).toBe(300);
    expect(cutoff.limitState).toBe("cutoff");
    expect(cutoff.phase).toBe("ending");
    expect(cutoff.settlementState).toBe("settling");
  });

  it("reports process loss for a session cookie minted by another process epoch", async () => {
    const harness = createHarness({ processEpoch: "epoch-process-one" });
    const { sessionId, sessionCookie } = await createSession(harness);

    const time = createClock(harness.time.clock.nowServer());
    const repository = new SessionRepository({
      clock: time.clock,
      processEpoch: "epoch-process-two",
    });
    const authority = new SessionAuthorityService({
      repository,
      cookieAuthority: new CookieAuthority({ processEpoch: repository.processEpoch }),
      readinessVerifier: {
        verify: (input) => makeReadinessDecision(input.durationMinutes, input.serverNow),
      },
      clock: time.clock,
      scheduler: new ManualScheduler(time.clock),
      tariffRegistry: new InMemoryTariffRegistry(DEFAULT_TARIFFS),
    });

    await expect(
      authority.snapshot(sessionId, sessionCookie),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "process_loss",
    );
  });

  it("never consumes the chain head or extends expiry across repeated snapshots", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie, record } = await createSession(harness);
    const expiresAtBefore = record.expiresAtServer;
    const chainHeadBefore = record.capabilityChainHeadHash;

    for (let attempt = 0; attempt < 5; attempt += 1) {
      harness.time.advance(15_000);
      const snapshot = await harness.authority.snapshot(sessionId, sessionCookie);
      expect(snapshot.capabilityChainHead).toBe(chainHeadBefore);
    }

    expect(record.expiresAtServer).toBe(expiresAtBefore);
    expect(record.capabilityChainHeadHash).toBe(chainHeadBefore);
    expect(harness.repository.capabilityCount).toBe(1);
  });

  it("reports session_expired after the absolute expiry and drops the projection", async () => {
    const harness = createHarness();
    const { sessionId, sessionCookie } = await createSession(harness);
    harness.time.advance(SESSION_MAX_TTL_MS);

    await expect(
      harness.authority.snapshot(sessionId, sessionCookie),
    ).rejects.toSatisfy(
      (error: unknown) =>
        isSessionAuthorityError(error) && error.code === "session_expired",
    );
    expect(harness.authority.readSessionProjection(sessionId)).toBeNull();
  });
});
