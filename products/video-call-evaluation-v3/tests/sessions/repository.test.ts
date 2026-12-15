import { describe, it, expect } from "vitest";
import { createCredentialAuthority, createDeterministicTestKey, createInMemoryDerivationKeyProvider } from "@/src/sessions/credentialAuthority";
import { InMemorySessionRepository } from "@/src/sessions/repository";
import type { MediaSelection } from "@/src/sessions/types";

const KEY = createDeterministicTestKey("key-1", "repo-test-seed", "active");

const MEDIA_SELECTION: MediaSelection = { microphone: true, camera: false, screen: false };

function buildRepository(ids: string[] = []) {
  let index = 0;
  const idGenerator = () => {
    const id = ids[index] ?? `generated-${index}`;
    index += 1;
    return id;
  };
  return new InMemorySessionRepository(createCredentialAuthority(createInMemoryDerivationKeyProvider([KEY])), idGenerator);
}

function createFixtureSession(repo: InMemorySessionRepository, sessionId = "session-1") {
  const created = repo.createSession({
    topic: "Behavioral practice",
    maxDurationSeconds: 600,
    maxSpendCents: 500,
    mediaSelection: MEDIA_SELECTION,
    supportingVerificationExpiresAt: "2026-01-01T01:00:00.000Z",
    now: "2026-01-01T00:00:00.000Z",
  });
  expect(created.ok).toBe(true);
  if (!created.ok) throw new Error("unreachable");
  return created;
}

describe("InMemorySessionRepository.createSession", () => {
  it("reserves exactly the requested maxSpendCents", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    expect(created.snapshot.reservedCents).toBe(500);
    expect(created.snapshot.phase).toBe("active");
    expect(created.snapshot.accruedTrustedCents).toBe(0);
  });

  it("persists no raw capability or recovery-cookie value anywhere in the repository's own records", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const capabilityRecord = repo.getCurrentCapabilityRecord("session-1");
    const recoveryRecord = repo.getRecoveryAuthority("session-1");
    expect(capabilityRecord).not.toBeNull();
    expect(recoveryRecord).not.toBeNull();
    const serializedCapability = JSON.stringify(capabilityRecord);
    const serializedRecovery = JSON.stringify(recoveryRecord);
    expect(serializedCapability).not.toContain(created.capability);
    expect(serializedRecovery).not.toContain(created.recoveryCookie);
    // Only a hash/metadata shape is present.
    expect(capabilityRecord).toMatchObject({ sessionId: "session-1", scope: "active_control", generation: 0, consumed: false });
    expect(recoveryRecord).toMatchObject({ sessionId: "session-1", revoked: false });
  });

  it("a plain snapshot read (not the creation response) never carries a capability value", () => {
    const repo = buildRepository(["session-1"]);
    createFixtureSession(repo);
    const snapshot = repo.getSnapshot("session-1");
    expect(snapshot?.capability).toBeUndefined();
  });
});

describe("InMemorySessionRepository.consumeCapability", () => {
  it("atomically consumes the current capability and issues a successor", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const result = repo.consumeCapability({
      sessionId: "session-1",
      submittedCapabilityValue: created.capability,
      now: "2026-01-01T00:10:00.000Z",
      nextExpiresAt: "2026-01-01T01:00:00.000Z",
      nextScope: "active_control",
    });
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.successor.generation).toBe(1);
    expect(result.successor.value).not.toBe(created.capability);
    const currentRecord = repo.getCurrentCapabilityRecord("session-1");
    expect(currentRecord?.hash).toBe(result.successorHash);
    expect(currentRecord?.predecessorHash).not.toBeNull();
  });

  it("rejects replaying the same (now-consumed) capability a second time", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const first = repo.consumeCapability({
      sessionId: "session-1",
      submittedCapabilityValue: created.capability,
      now: "2026-01-01T00:10:00.000Z",
      nextExpiresAt: "2026-01-01T01:00:00.000Z",
      nextScope: "active_control",
    });
    expect(first.ok).toBe(true);
    const replay = repo.consumeCapability({
      sessionId: "session-1",
      submittedCapabilityValue: created.capability,
      now: "2026-01-01T00:10:01.000Z",
      nextExpiresAt: "2026-01-01T01:00:00.000Z",
      nextScope: "active_control",
    });
    expect(replay).toEqual({ ok: false, reason: "already_consumed" });
  });

  it("allows only one atomic consumption/transition under concurrent submission of the same capability", async () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const submit = () =>
      Promise.resolve(
        repo.consumeCapability({
          sessionId: "session-1",
          submittedCapabilityValue: created.capability,
          now: "2026-01-01T00:10:00.000Z",
          nextExpiresAt: "2026-01-01T01:00:00.000Z",
          nextScope: "active_control",
        }),
      );
    const results = await Promise.all([submit(), submit(), submit(), submit(), submit()]);
    const accepted = results.filter((result) => result.ok);
    const rejected = results.filter((result) => !result.ok);
    expect(accepted).toHaveLength(1);
    expect(rejected).toHaveLength(4);
    for (const rejection of rejected) {
      expect(rejection).toEqual({ ok: false, reason: "already_consumed" });
    }
  });

  it("rejects an unknown capability value", () => {
    const repo = buildRepository(["session-1"]);
    createFixtureSession(repo);
    const result = repo.consumeCapability({
      sessionId: "session-1",
      submittedCapabilityValue: "not-a-real-capability",
      now: "2026-01-01T00:10:00.000Z",
      nextExpiresAt: "2026-01-01T01:00:00.000Z",
      nextScope: "active_control",
    });
    expect(result).toEqual({ ok: false, reason: "unknown_capability" });
  });

  it("rejects a capability submitted against the wrong session", () => {
    const repo = buildRepository(["session-1", "session-2"]);
    const createdOne = createFixtureSession(repo, "session-1");
    repo.createSession({
      topic: "Other",
      maxDurationSeconds: 600,
      maxSpendCents: 100,
      mediaSelection: MEDIA_SELECTION,
      supportingVerificationExpiresAt: "2026-01-01T01:00:00.000Z",
      now: "2026-01-01T00:00:00.000Z",
    });
    const result = repo.consumeCapability({
      sessionId: "session-2",
      submittedCapabilityValue: createdOne.capability,
      now: "2026-01-01T00:10:00.000Z",
      nextExpiresAt: "2026-01-01T01:00:00.000Z",
      nextScope: "active_control",
    });
    expect(result.ok).toBe(false);
  });
});

describe("InMemorySessionRepository.recoverCurrentHead — lost acknowledgement", () => {
  it("a committed successor is recoverable without retrying the already-consumed capability", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const consumeResult = repo.consumeCapability({
      sessionId: "session-1",
      submittedCapabilityValue: created.capability,
      now: "2026-01-01T00:10:00.000Z",
      nextExpiresAt: "2026-01-01T01:00:00.000Z",
      nextScope: "active_control",
    });
    expect(consumeResult.ok).toBe(true);
    if (!consumeResult.ok) return;

    // The participant never received the successor (lost acknowledgement):
    // recovery must still deterministically reissue it.
    const recovered = repo.recoverCurrentHead({
      sessionId: "session-1",
      cookieValue: created.recoveryCookie,
      now: "2026-01-01T00:20:00.000Z",
    });
    expect(recovered.ok).toBe(true);
    if (!recovered.ok) return;
    expect(recovered.capability).toBe(consumeResult.successor.value);

    // Retrying the original (now-consumed) capability is still rejected.
    const retry = repo.consumeCapability({
      sessionId: "session-1",
      submittedCapabilityValue: created.capability,
      now: "2026-01-01T00:21:00.000Z",
      nextExpiresAt: "2026-01-01T01:00:00.000Z",
      nextScope: "active_control",
    });
    expect(retry).toEqual({ ok: false, reason: "already_consumed" });
  });
});

describe("InMemorySessionRepository.recoverCurrentHead", () => {
  it("deterministically reissues the identical current capability head on repeated reads", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const firstRead = repo.recoverCurrentHead({ sessionId: "session-1", cookieValue: created.recoveryCookie, now: "2026-01-01T00:05:00.000Z" });
    const secondRead = repo.recoverCurrentHead({ sessionId: "session-1", cookieValue: created.recoveryCookie, now: "2026-01-01T00:06:00.000Z" });
    expect(firstRead.ok).toBe(true);
    expect(secondRead.ok).toBe(true);
    if (firstRead.ok && secondRead.ok) {
      expect(firstRead.capability).toBe(created.capability);
      expect(secondRead.capability).toBe(created.capability);
    }
  });

  it("is read-only: it never advances generation, consumption, expiry, or revocation state", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const before = repo.getCurrentCapabilityRecord("session-1");
    repo.recoverCurrentHead({ sessionId: "session-1", cookieValue: created.recoveryCookie, now: "2026-01-01T00:05:00.000Z" });
    const after = repo.getCurrentCapabilityRecord("session-1");
    expect(after).toEqual(before);
  });

  it("concurrent recovery reads are all read-only and return the same current head", async () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const reads = await Promise.all(
      Array.from({ length: 5 }, () =>
        Promise.resolve(repo.recoverCurrentHead({ sessionId: "session-1", cookieValue: created.recoveryCookie, now: "2026-01-01T00:05:00.000Z" })),
      ),
    );
    for (const read of reads) {
      expect(read.ok).toBe(true);
      if (read.ok) {
        expect(read.capability).toBe(created.capability);
      }
    }
    expect(repo.getCurrentCapabilityRecord("session-1")?.generation).toBe(0);
  });

  it("rejects an absent recovery cookie", () => {
    const repo = buildRepository(["session-1"]);
    createFixtureSession(repo);
    const result = repo.recoverCurrentHead({ sessionId: "session-1", cookieValue: "", now: "2026-01-01T00:05:00.000Z" });
    expect(result).toEqual({ ok: false, reason: "missing" });
  });

  it("rejects a malformed recovery cookie without disclosing the session's snapshot", () => {
    const repo = buildRepository(["session-1"]);
    createFixtureSession(repo);
    const result = repo.recoverCurrentHead({ sessionId: "session-1", cookieValue: "garbage-value", now: "2026-01-01T00:05:00.000Z" });
    expect(result.ok).toBe(false);
    expect(JSON.stringify(result)).not.toContain("session-1");
  });

  it("rejects a cross-session recovery cookie without disclosing the target session's snapshot", () => {
    const repo = buildRepository(["session-1", "session-2"]);
    const sessionOne = createFixtureSession(repo, "session-1");
    repo.createSession({
      topic: "Other",
      maxDurationSeconds: 600,
      maxSpendCents: 250,
      mediaSelection: MEDIA_SELECTION,
      supportingVerificationExpiresAt: "2026-01-01T01:00:00.000Z",
      now: "2026-01-01T00:00:00.000Z",
    });
    const crossSessionRead = repo.recoverCurrentHead({
      sessionId: "session-2",
      cookieValue: sessionOne.recoveryCookie,
      now: "2026-01-01T00:05:00.000Z",
    });
    expect(crossSessionRead).toEqual({ ok: false, reason: "cross_session" });
  });

  it("rejects an expired recovery cookie", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const result = repo.recoverCurrentHead({ sessionId: "session-1", cookieValue: created.recoveryCookie, now: "2026-01-02T00:00:00.000Z" });
    expect(result).toEqual({ ok: false, reason: "expired" });
  });

  it("rejects a revoked recovery cookie", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    repo.revokeRecoveryAuthority("session-1");
    const result = repo.recoverCurrentHead({ sessionId: "session-1", cookieValue: created.recoveryCookie, now: "2026-01-01T00:05:00.000Z" });
    expect(result).toEqual({ ok: false, reason: "revoked" });
  });

  it("rejects recovery for an unknown session id", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    const result = repo.recoverCurrentHead({ sessionId: "no-such-session", cookieValue: created.recoveryCookie, now: "2026-01-01T00:05:00.000Z" });
    expect(result).toEqual({ ok: false, reason: "unknown" });
  });
});

describe("InMemorySessionRepository audit events", () => {
  it("records audit events without any raw capability or recovery-cookie value", () => {
    const repo = buildRepository(["session-1"]);
    const created = createFixtureSession(repo);
    repo.appendAuditEvent({ sessionId: created.snapshot.sessionId, action: "session_created", result: "accepted", reasons: [], occurredAt: "2026-01-01T00:00:00.000Z" });
    const serialized = JSON.stringify(repo.listAuditEvents());
    expect(serialized).not.toContain(created.capability);
    expect(serialized).not.toContain(created.recoveryCookie);
  });
});
