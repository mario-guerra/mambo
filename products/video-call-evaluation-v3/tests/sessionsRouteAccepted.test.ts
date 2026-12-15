import { describe, it, expect, vi, beforeAll, afterAll } from "vitest";
import { NextRequest } from "next/server";
import { createDeterministicTestKey, createInMemoryDerivationKeyProvider, createCredentialAuthority } from "@/src/sessions/credentialAuthority";
import { createInMemoryBrowserAdmissionRepository } from "@/src/sessions/browserAdmission";
import { InMemorySessionRepository } from "@/src/sessions/repository";
import { SESSIONS_SCHEMA_VERSION } from "@/src/sessions/requestValidation";
import { BROWSER_ADMISSION_COOKIE_NAME } from "@/src/sessions/browserAdmission";
import {
  ALWAYS_VALID_SIGNATURE_ADAPTER,
  VALID_FIXTURE_ATTESTATION,
  createMatchingLiveFacts,
} from "./fixtures/verificationInput";

const KEY = createDeterministicTestKey("route-test-key", "route-accept-seed", "active");

function buildRequest(url: string, init: { method?: string; headers?: Record<string, string>; body?: string } = {}) {
  return new NextRequest(url, { method: init.method ?? "GET", headers: init.headers, body: init.body });
}

function cookieHeaderFromSetCookie(setCookieHeaders: string[], name: string): string | undefined {
  const match = setCookieHeaders.find((header) => header.startsWith(`${name}=`));
  return match ? match.split(";")[0] : undefined;
}

const VALID_BODY = {
  schemaVersion: SESSIONS_SCHEMA_VERSION,
  topic: "Behavioral practice",
  maxDurationSeconds: 60,
  maxSpendCents: 500,
  mediaSelection: { microphone: true, camera: false, screen: false },
};

/**
 * Overrides the shared production-singleton dependencies with injected,
 * deterministic, always-valid verification fixtures and a deterministic
 * test derivation key, exactly this ticket's "Live seams" §: "Inject a
 * deterministic test key through the authority interface" /
 * "Provider-gate/readiness seam stubbed by deterministic tests". The real
 * route handlers, real cookie plumbing, and real HTTP-shaped
 * request/response objects are exercised unmodified; only the two
 * documented-absent production sources (live provider facts/attestation,
 * derivation-key material) are substituted.
 */
vi.doMock("@/src/sessions/productionSingletons", () => {
  const repository = new InMemorySessionRepository(createCredentialAuthority(createInMemoryDerivationKeyProvider([KEY])));
  const browserAdmissionRepository = createInMemoryBrowserAdmissionRepository();
  return {
    productionDependencies: {
      repository,
      browserAdmissionRepository,
      admissionSources: {
        signatureVerificationAdapter: ALWAYS_VALID_SIGNATURE_ADAPTER,
        loadLiveProviderFacts: () => createMatchingLiveFacts(),
        loadRuntimeAttestation: () => VALID_FIXTURE_ATTESTATION,
        clock: { nowIso: () => "2026-01-01T00:00:30.000Z" },
        settlementGraceSeconds: 30,
      },
    },
  };
});

let readinessGet: typeof import("@/app/api/readiness/route").GET;
let sessionsPost: typeof import("@/app/api/sessions/route").POST;
let recoveryGet: typeof import("@/app/api/sessions/[id]/recovery/route").GET;

beforeAll(async () => {
  ({ GET: readinessGet } = await import("@/app/api/readiness/route"));
  ({ POST: sessionsPost } = await import("@/app/api/sessions/route"));
  ({ GET: recoveryGet } = await import("@/app/api/sessions/[id]/recovery/route"));
});

afterAll(() => {
  vi.doUnmock("@/src/sessions/productionSingletons");
  vi.resetModules();
});

async function mintAdmissionCookie(): Promise<string> {
  const response = await readinessGet(buildRequest("https://rehearsal.example/api/readiness"));
  const header = cookieHeaderFromSetCookie(response.headers.getSetCookie(), BROWSER_ADMISSION_COOKIE_NAME);
  expect(header).toBeDefined();
  return header as string;
}

describe("POST /api/sessions — accepted admission (injected valid fixtures)", () => {
  it("creates a session, reserves exactly maxSpendCents, issues the active_control capability, and sets a Secure/HttpOnly/SameSite=Strict recovery cookie", async () => {
    const admissionCookie = await mintAdmissionCookie();
    const response = await sessionsPost(
      buildRequest("https://rehearsal.example/api/sessions", {
        method: "POST",
        headers: { cookie: admissionCookie },
        body: JSON.stringify(VALID_BODY),
      }),
    );
    expect(response.status).toBe(201);
    const body = await response.json();
    expect(body.schemaVersion).toBe(SESSIONS_SCHEMA_VERSION);
    expect(body.data.reservedCents).toBe(500);
    expect(body.data.phase).toBe("active");
    expect(typeof body.data.capability).toBe("string");

    const setCookies = response.headers.getSetCookie();
    const recoveryCookieHeader = setCookies.find((header) => header.includes(body.data.sessionId));
    expect(recoveryCookieHeader).toBeDefined();
    const attrs = (recoveryCookieHeader as string).toLowerCase();
    expect(attrs).toContain("secure");
    expect(attrs).toContain("httponly");
    expect(attrs).toContain("samesite=strict");

    // POST /api/sessions must never mint a replacement browser-session
    // admission subject itself (MAMBO-69249-04-01 Technical step 8: "do
    // not mint an admission subject within POST /api/sessions").
    expect(setCookies.some((header) => header.startsWith(`${BROWSER_ADMISSION_COOKIE_NAME}=`))).toBe(false);
  });

  it("rejects when requested duration plus settlement grace exceeds remaining verification validity", async () => {
    const admissionCookie = await mintAdmissionCookie();
    const response = await sessionsPost(
      buildRequest("https://rehearsal.example/api/sessions", {
        method: "POST",
        headers: { cookie: admissionCookie },
        body: JSON.stringify({ ...VALID_BODY, maxDurationSeconds: 250 }),
      }),
    );
    expect(response.status).toBe(403);
  });
});

describe("GET /api/sessions/{id}/recovery — accepted admission (injected valid fixtures)", () => {
  async function createAcceptedSession() {
    const admissionCookie = await mintAdmissionCookie();
    const response = await sessionsPost(
      buildRequest("https://rehearsal.example/api/sessions", {
        method: "POST",
        headers: { cookie: admissionCookie },
        body: JSON.stringify(VALID_BODY),
      }),
    );
    const body = await response.json();
    const setCookies = response.headers.getSetCookie();
    const recoveryCookieHeader = cookieHeaderFromSetCookie(setCookies, `rehearsal_recovery_${body.data.sessionId}`);
    return { sessionId: body.data.sessionId as string, capability: body.data.capability as string, recoveryCookieHeader: recoveryCookieHeader as string };
  }

  it("returns the authoritative snapshot and deterministically reissues the current capability head without mutating state", async () => {
    const { sessionId, capability, recoveryCookieHeader } = await createAcceptedSession();
    const response = await recoveryGet(
      buildRequest(`https://rehearsal.example/api/sessions/${sessionId}/recovery`, { headers: { cookie: recoveryCookieHeader } }),
      { params: Promise.resolve({ id: sessionId }) },
    );
    expect(response.status).toBe(200);
    const body = await response.json();
    expect(body.data.currentCapability).toBe(capability);
    expect(body.data.snapshot.sessionId).toBe(sessionId);
  });

  it("concurrent recovery reads are read-only and all return the same current head", async () => {
    const { sessionId, capability, recoveryCookieHeader } = await createAcceptedSession();
    const read = () =>
      recoveryGet(
        buildRequest(`https://rehearsal.example/api/sessions/${sessionId}/recovery`, { headers: { cookie: recoveryCookieHeader } }),
        { params: Promise.resolve({ id: sessionId }) },
      );
    const responses = await Promise.all([read(), read(), read()]);
    for (const response of responses) {
      expect(response.status).toBe(200);
      const body = await response.json();
      expect(body.data.currentCapability).toBe(capability);
    }
  });

  it("rejects an absent recovery cookie", async () => {
    const { sessionId } = await createAcceptedSession();
    const response = await recoveryGet(buildRequest(`https://rehearsal.example/api/sessions/${sessionId}/recovery`), {
      params: Promise.resolve({ id: sessionId }),
    });
    expect(response.status).toBe(401);
  });

  it("rejects a cross-session recovery cookie without disclosing the target session's snapshot", async () => {
    const sessionOne = await createAcceptedSession();
    const sessionTwo = await createAcceptedSession();
    const response = await recoveryGet(
      buildRequest(`https://rehearsal.example/api/sessions/${sessionTwo.sessionId}/recovery`, {
        headers: { cookie: sessionOne.recoveryCookieHeader },
      }),
      { params: Promise.resolve({ id: sessionTwo.sessionId }) },
    );
    expect(response.status).toBe(401);
    const body = await response.json();
    expect(JSON.stringify(body)).not.toContain(sessionTwo.sessionId);
  });

  it("rejects a malformed recovery cookie", async () => {
    const { sessionId } = await createAcceptedSession();
    const response = await recoveryGet(
      buildRequest(`https://rehearsal.example/api/sessions/${sessionId}/recovery`, {
        headers: { cookie: `rehearsal_recovery_${sessionId}=not-a-real-cookie!!` },
      }),
      { params: Promise.resolve({ id: sessionId }) },
    );
    expect(response.status).toBe(401);
  });

  it("rejects a revoked recovery cookie", async () => {
    const { sessionId, recoveryCookieHeader } = await createAcceptedSession();
    const { productionDependencies } = await import("@/src/sessions/productionSingletons");
    productionDependencies.repository.revokeRecoveryAuthority(sessionId);
    const response = await recoveryGet(
      buildRequest(`https://rehearsal.example/api/sessions/${sessionId}/recovery`, { headers: { cookie: recoveryCookieHeader } }),
      { params: Promise.resolve({ id: sessionId }) },
    );
    expect(response.status).toBe(401);
  });

  it("rejects an expired recovery cookie", async () => {
    const { sessionId, recoveryCookieHeader } = await createAcceptedSession();
    const { productionDependencies } = await import("@/src/sessions/productionSingletons");
    const originalClock = productionDependencies.admissionSources.clock;
    productionDependencies.admissionSources.clock = { nowIso: () => "2026-02-01T00:00:00.000Z" };
    try {
      const response = await recoveryGet(
        buildRequest(`https://rehearsal.example/api/sessions/${sessionId}/recovery`, { headers: { cookie: recoveryCookieHeader } }),
        { params: Promise.resolve({ id: sessionId }) },
      );
      expect(response.status).toBe(401);
    } finally {
      productionDependencies.admissionSources.clock = originalClock;
    }
  });
});
