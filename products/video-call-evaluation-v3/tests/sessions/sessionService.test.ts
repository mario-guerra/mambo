import { describe, it, expect } from "vitest";
import { createFixedClock } from "@/src/readiness/clock";
import { createCredentialAuthority, createDeterministicTestKey, createInMemoryDerivationKeyProvider } from "@/src/sessions/credentialAuthority";
import { createInMemoryBrowserAdmissionRepository, bootstrapBrowserAdmissionSubject } from "@/src/sessions/browserAdmission";
import { InMemorySessionRepository } from "@/src/sessions/repository";
import { createSession, recoverSession, type CreateSessionDependencies } from "@/src/sessions/sessionService";
import { SESSIONS_SCHEMA_VERSION } from "@/src/sessions/requestValidation";
import type { AdmissionSources } from "@/src/sessions/admission";
import {
  ALWAYS_VALID_SIGNATURE_ADAPTER,
  VALID_FIXTURE_ATTESTATION,
  createMatchingLiveFacts,
} from "../fixtures/verificationInput";

const KEY = createDeterministicTestKey("key-1", "service-test-seed", "active");

function buildDeps(overrides: Partial<AdmissionSources> = {}): { deps: CreateSessionDependencies; clock: ReturnType<typeof createFixedClock> } {
  const clock = createFixedClock("2026-01-01T00:00:30.000Z");
  const admissionSources: AdmissionSources = {
    signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
    loadLiveProviderFacts: () => createMatchingLiveFacts(),
    loadRuntimeAttestation: () => VALID_FIXTURE_ATTESTATION,
    clock,
    settlementGraceSeconds: 30,
    ...overrides,
  };
  const deps: CreateSessionDependencies = {
    repository: new InMemorySessionRepository(createCredentialAuthority(createInMemoryDerivationKeyProvider([KEY]))),
    browserAdmissionRepository: createInMemoryBrowserAdmissionRepository(),
    admissionSources,
  };
  return { deps, clock };
}

const VALID_REQUEST_BODY = {
  schemaVersion: SESSIONS_SCHEMA_VERSION,
  topic: "Behavioral practice",
  maxDurationSeconds: 60,
  maxSpendCents: 500,
  mediaSelection: { microphone: true, camera: false, screen: false },
};

function mintAdmissionCookie(deps: CreateSessionDependencies, clock: ReturnType<typeof createFixedClock>): string {
  const bootstrap = bootstrapBrowserAdmissionSubject(undefined, deps.browserAdmissionRepository, clock);
  if (!bootstrap.minted) throw new Error("unreachable");
  return bootstrap.cookieValue;
}

describe("createSession (service orchestration)", () => {
  it("rejects a missing admission-subject cookie before any other validation", () => {
    const { deps } = buildDeps();
    const result = createSession(VALID_REQUEST_BODY, undefined, deps);
    expect(result.ok).toBe(false);
    expect(result.status).toBe(401);
    if (!result.ok) expect(result.body.error.code).toBe("unauthenticated_admission");
  });

  it("rejects a malformed admission-subject cookie", () => {
    const { deps } = buildDeps();
    const result = createSession(VALID_REQUEST_BODY, "not-a-real-cookie!!", deps);
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.body.error.code).toBe("unauthenticated_admission");
  });

  it("rejects an expired admission-subject cookie", () => {
    const { deps, clock } = buildDeps();
    const mintClock = createFixedClock("2020-01-01T00:00:00.000Z");
    const bootstrap = bootstrapBrowserAdmissionSubject(undefined, deps.browserAdmissionRepository, mintClock);
    if (!bootstrap.minted) throw new Error("unreachable");
    const result = createSession(VALID_REQUEST_BODY, bootstrap.cookieValue, deps);
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.body.error.code).toBe("unauthenticated_admission");
    void clock;
  });

  it("rejects an unsupported schema version even with a valid admission cookie", () => {
    const { deps, clock } = buildDeps();
    const cookie = mintAdmissionCookie(deps, clock);
    const result = createSession({ ...VALID_REQUEST_BODY, schemaVersion: "unsupported.v0" }, cookie, deps);
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.body.error.code).toBe("unsupported_schema_version");
  });

  it("rejects an invalid maxSpendCents even with a valid admission cookie and schema version", () => {
    const { deps, clock } = buildDeps();
    const cookie = mintAdmissionCookie(deps, clock);
    const result = createSession({ ...VALID_REQUEST_BODY, maxSpendCents: -5 }, cookie, deps);
    expect(result.ok).toBe(false);
    if (!result.ok) expect(result.body.error.code).toBe("invalid_request");
  });

  it("rejects when provider verification does not cover the requested duration", () => {
    const { deps, clock } = buildDeps({ settlementGraceSeconds: 30 });
    const cookie = mintAdmissionCookie(deps, clock);
    // 270s remaining; 250 + 30 > 270.
    const result = createSession({ ...VALID_REQUEST_BODY, maxDurationSeconds: 250 }, cookie, deps);
    expect(result.ok).toBe(false);
    expect(result.status).toBe(403);
    if (!result.ok) expect(result.body.error.code).toBe("verification_rejected");
  });

  it("accepts a fully valid request: reserves exactly maxSpendCents, issues the active_control capability, and a recovery cookie", () => {
    const { deps, clock } = buildDeps();
    const cookie = mintAdmissionCookie(deps, clock);
    const result = createSession(VALID_REQUEST_BODY, cookie, deps);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(result.status).toBe(201);
    expect(result.body.schemaVersion).toBe(SESSIONS_SCHEMA_VERSION);
    expect(result.body.data.reservedCents).toBe(500);
    expect(result.body.data.phase).toBe("active");
    expect(typeof result.body.data.capability).toBe("string");
    expect(result.recoveryCookie.value).toBeTruthy();
    expect(result.recoveryCookie.name).toContain(result.body.data.sessionId);
  });

  it("does not mint a new admission subject itself: reusing the same valid cookie across two creation calls", () => {
    const { deps, clock } = buildDeps();
    const cookie = mintAdmissionCookie(deps, clock);
    const first = createSession(VALID_REQUEST_BODY, cookie, deps);
    const second = createSession({ ...VALID_REQUEST_BODY, topic: "Second session" }, cookie, deps);
    expect(first.ok).toBe(true);
    expect(second.ok).toBe(true);
  });

  it("records redacted lifecycle audit events for both an accepted and a rejected creation, with no raw capability or recovery-cookie value anywhere in them", () => {
    const { deps, clock } = buildDeps();
    const cookie = mintAdmissionCookie(deps, clock);
    const rejected = createSession({ ...VALID_REQUEST_BODY, maxSpendCents: -1 }, cookie, deps);
    const accepted = createSession(VALID_REQUEST_BODY, cookie, deps);
    expect(rejected.ok).toBe(false);
    expect(accepted.ok).toBe(true);
    if (!accepted.ok) return;

    const events = deps.repository.listAuditEvents();
    expect(events.some((event) => event.result === "rejected" && event.action === "session_admission_rejected")).toBe(true);
    expect(events.some((event) => event.result === "accepted" && event.action === "session_created" && event.sessionId === accepted.body.data.sessionId)).toBe(
      true,
    );
    const serialized = JSON.stringify(events);
    expect(serialized).not.toContain(accepted.body.data.capability);
    expect(serialized).not.toContain(accepted.recoveryCookie.value);
  });
});

describe("recoverSession (service orchestration)", () => {
  it("returns the authoritative snapshot and reissues the current head without mutating state", () => {
    const { deps, clock } = buildDeps();
    const cookie = mintAdmissionCookie(deps, clock);
    const created = createSession(VALID_REQUEST_BODY, cookie, deps);
    expect(created.ok).toBe(true);
    if (!created.ok) return;

    const recovered = recoverSession(created.body.data.sessionId, created.recoveryCookie.value, { repository: deps.repository, clock });
    expect(recovered.ok).toBe(true);
    if (!recovered.ok) return;
    expect(recovered.body.data.currentCapability).toBe(created.body.data.capability);
    expect(recovered.body.data.snapshot.sessionId).toBe(created.body.data.sessionId);
  });

  it("rejects a missing recovery cookie", () => {
    const { deps, clock } = buildDeps();
    const result = recoverSession("some-session", undefined, { repository: deps.repository, clock });
    expect(result.ok).toBe(false);
    expect(result.status).toBe(401);
  });

  it("rejects a cross-session recovery cookie without disclosing the target session's snapshot", () => {
    const { deps, clock } = buildDeps();
    const cookie = mintAdmissionCookie(deps, clock);
    const sessionOne = createSession(VALID_REQUEST_BODY, cookie, deps);
    const sessionTwo = createSession({ ...VALID_REQUEST_BODY, topic: "Second" }, cookie, deps);
    expect(sessionOne.ok).toBe(true);
    expect(sessionTwo.ok).toBe(true);
    if (!sessionOne.ok || !sessionTwo.ok) return;

    const crossRead = recoverSession(sessionTwo.body.data.sessionId, sessionOne.recoveryCookie.value, { repository: deps.repository, clock });
    expect(crossRead.ok).toBe(false);
    expect(JSON.stringify(crossRead)).not.toContain(sessionTwo.body.data.sessionId);
  });
});
