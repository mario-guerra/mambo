import { describe, it, expect, beforeAll } from "vitest";
import { NextRequest } from "next/server";
import { GET as readinessGet } from "@/app/api/readiness/route";
import { POST as sessionsPost } from "@/app/api/sessions/route";
import { SESSIONS_SCHEMA_VERSION } from "@/src/sessions/requestValidation";
import { BROWSER_ADMISSION_COOKIE_NAME } from "@/src/sessions/browserAdmission";

function buildRequest(url: string, init: { method?: string; headers?: Record<string, string>; body?: string } = {}) {
  return new NextRequest(url, { method: init.method ?? "GET", headers: init.headers, body: init.body });
}

function cookieHeaderFromSetCookie(setCookieHeaders: string[]): string {
  return setCookieHeaders.map((header) => header.split(";")[0]).join("; ");
}

async function mintAdmissionCookieHeader(): Promise<string> {
  const response = await readinessGet(buildRequest("https://rehearsal.example/api/readiness"));
  const setCookies = response.headers.getSetCookie();
  const admissionSetCookie = setCookies.find((header) => header.startsWith(`${BROWSER_ADMISSION_COOKIE_NAME}=`));
  expect(admissionSetCookie).toBeDefined();
  return cookieHeaderFromSetCookie([admissionSetCookie as string]);
}

const VALID_BODY = {
  schemaVersion: SESSIONS_SCHEMA_VERSION,
  topic: "Behavioral practice",
  maxDurationSeconds: 600,
  maxSpendCents: 500,
  mediaSelection: { microphone: true, camera: false, screen: false },
};

describe("GET /api/readiness — browser-session admission bootstrap", () => {
  it("mints a __Host- prefixed, Secure, HttpOnly, SameSite=Strict, path=/ admission cookie", async () => {
    const response = await readinessGet(buildRequest("https://rehearsal.example/api/readiness"));
    const setCookies = response.headers.getSetCookie();
    const admissionSetCookie = setCookies.find((header) => header.startsWith(`${BROWSER_ADMISSION_COOKIE_NAME}=`));
    expect(admissionSetCookie).toBeDefined();
    const attrs = (admissionSetCookie as string).toLowerCase();
    expect(attrs).toContain("path=/");
    expect(attrs).toContain("secure");
    expect(attrs).toContain("httponly");
    expect(attrs).toContain("samesite=strict");
  });

  it("does not re-mint (no Set-Cookie) when a currently valid admission cookie is presented", async () => {
    const cookieHeader = await mintAdmissionCookieHeader();
    const response = await readinessGet(buildRequest("https://rehearsal.example/api/readiness", { headers: { cookie: cookieHeader } }));
    const setCookies = response.headers.getSetCookie();
    expect(setCookies.find((header) => header.startsWith(`${BROWSER_ADMISSION_COOKIE_NAME}=`))).toBeUndefined();
  });

  it("the readiness decision itself is unchanged by admission bootstrapping", async () => {
    const response = await readinessGet(buildRequest("https://rehearsal.example/api/readiness"));
    const body = await response.json();
    expect(body.schemaVersion).toBe("rehearsal-v3.v1");
    expect(body.data.reasons).toEqual(["live_provider_facts_absent"]);
  });
});

describe("POST /api/sessions — browser-session admission authority", () => {
  it("rejects a create-session request with a missing admission cookie", async () => {
    const response = await sessionsPost(
      buildRequest("https://rehearsal.example/api/sessions", { method: "POST", body: JSON.stringify(VALID_BODY) }),
    );
    expect(response.status).toBe(401);
    const body = await response.json();
    expect(body.error.code).toBe("unauthenticated_admission");
  });

  it("rejects a create-session request with a malformed admission cookie", async () => {
    const response = await sessionsPost(
      buildRequest("https://rehearsal.example/api/sessions", {
        method: "POST",
        headers: { cookie: `${BROWSER_ADMISSION_COOKIE_NAME}=not valid base64url!` },
        body: JSON.stringify(VALID_BODY),
      }),
    );
    expect(response.status).toBe(401);
  });

  it("rejects a create-session request with an unknown (never-minted) admission cookie", async () => {
    const response = await sessionsPost(
      buildRequest("https://rehearsal.example/api/sessions", {
        method: "POST",
        headers: { cookie: `${BROWSER_ADMISSION_COOKIE_NAME}=YWJjZGVmZ2g` },
        body: JSON.stringify(VALID_BODY),
      }),
    );
    expect(response.status).toBe(401);
  });

  describe("with a valid admission cookie", () => {
    let cookieHeader: string;

    beforeAll(async () => {
      cookieHeader = await mintAdmissionCookieHeader();
    });

    it("rejects an unsupported request schemaVersion", async () => {
      const response = await sessionsPost(
        buildRequest("https://rehearsal.example/api/sessions", {
          method: "POST",
          headers: { cookie: cookieHeader },
          body: JSON.stringify({ ...VALID_BODY, schemaVersion: "unsupported.v0" }),
        }),
      );
      expect(response.status).toBe(400);
      const body = await response.json();
      expect(body.error.code).toBe("unsupported_schema_version");
    });

    it("rejects a negative maxSpendCents before any mutation", async () => {
      const response = await sessionsPost(
        buildRequest("https://rehearsal.example/api/sessions", {
          method: "POST",
          headers: { cookie: cookieHeader },
          body: JSON.stringify({ ...VALID_BODY, maxSpendCents: -1 }),
        }),
      );
      expect(response.status).toBe(400);
      const body = await response.json();
      expect(body.error.code).toBe("invalid_request");
    });

    it("rejects malformed JSON request bodies without throwing", async () => {
      const response = await sessionsPost(
        buildRequest("https://rehearsal.example/api/sessions", {
          method: "POST",
          headers: { cookie: cookieHeader },
          body: "{not json",
        }),
      );
      expect(response.status).toBe(400);
    });

    it("rejects admission in this product's current real wiring: no live provider deployment authority exists yet", async () => {
      // This is this product's documented fail-closed baseline (see
      // docs/mambo-69249-02-verified-facts.md §3.1): with the real
      // (unmocked) production admission sources, every request is
      // rejected with `verification_rejected` regardless of how
      // well-formed it is. The full accept path is exercised separately
      // in `tests/sessionsRouteAccepted.test.ts` against injected
      // fixture verification input.
      const response = await sessionsPost(
        buildRequest("https://rehearsal.example/api/sessions", {
          method: "POST",
          headers: { cookie: cookieHeader },
          body: JSON.stringify(VALID_BODY),
        }),
      );
      expect(response.status).toBe(403);
      const body = await response.json();
      expect(body.error.code).toBe("verification_rejected");
    });
  });
});
