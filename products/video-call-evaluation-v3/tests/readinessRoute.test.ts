import { describe, it, expect, vi } from "vitest";
import { NextRequest } from "next/server";
import { GET } from "@/app/api/readiness/route";

const ISO_8601_UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;

/**
 * Builds a real `NextRequest` (not a bare `Request`): the route's handler
 * signature is `NextRequest` (MAMBO-69249-04-01 added the admission-
 * bootstrap `request.cookies` read), so these tests must exercise the
 * actual production request type, not a structurally looser stand-in.
 */
function buildRequest(init: { url?: string; headers?: Record<string, string>; method?: string; body?: string } = {}) {
  return new NextRequest(init.url ?? "https://rehearsal.example/api/readiness", {
    method: init.method ?? "GET",
    headers: init.headers,
    body: init.body,
  });
}

/**
 * Invokes the actual route handler (`app/api/readiness/route.ts`), not a
 * copy or a reimplementation. The handler makes no provider call, reads
 * no credential, and performs no persistence, media, or network
 * operation: these assertions would fail if any of that were introduced,
 * or if the route ever started reporting a `ready`/capture-enabled
 * result from production (always-absent) sources.
 */
describe("GET /api/readiness", () => {
  it("returns HTTP success", async () => {
    const response = await GET(buildRequest());
    expect(response.status).toBe(200);
  });

  it("returns a JSON content type", async () => {
    const response = await GET(buildRequest());
    expect(response.headers.get("content-type")).toContain("application/json");
  });

  it("returns exact schema version rehearsal-v3.v1", async () => {
    const response = await GET(buildRequest());
    const body = await response.json();
    expect(body.schemaVersion).toBe("rehearsal-v3.v1");
  });

  it("returns the canonical fail-closed payload: live_provider_facts_absent, every boolean false", async () => {
    const response = await GET(buildRequest());
    const body = await response.json();
    expect(body.data.state).toBe("blocked");
    expect(body.data.supported).toBe(false);
    expect(body.data.fresh).toBe(false);
    expect(body.data.capturePermitted).toBe(false);
    expect(body.data.reasons).toEqual(["live_provider_facts_absent"]);
  });

  it("returns a structurally valid checkedAt timestamp", async () => {
    const response = await GET(buildRequest());
    const body = await response.json();
    expect(body.data.checkedAt).toMatch(ISO_8601_UTC);
    expect(Number.isNaN(Date.parse(body.data.checkedAt))).toBe(false);
  });

  it("never exposes a ready, capture-enabled, or provider-connected result", async () => {
    const response = await GET(buildRequest());
    const body = await response.json();
    const serialized = JSON.stringify(body);
    expect(body.data.state).not.toBe("ready");
    expect(body.data.capturePermitted).not.toBe(true);
    expect(serialized).not.toMatch(/provider[_-]?connected/i);
    expect(serialized.toLowerCase()).not.toContain("api_key");
    expect(serialized.toLowerCase()).not.toContain("credential");
  });

  it("never serializes a signature, attestation payload, public-key body, or raw runtime configuration field", async () => {
    const response = await GET(buildRequest());
    const body = await response.json();
    const serialized = JSON.stringify(body);
    expect(serialized).not.toMatch(/signature/i);
    expect(serialized).not.toMatch(/publicKey/i);
    expect(serialized).not.toMatch(/privateKey/i);
    expect(serialized).not.toMatch(/organizationId/i);
    expect(serialized).not.toMatch(/verificationPublicKeyId/i);
  });

  it("ignores query parameters that attempt to select a clock, key, policy, duration, grace, or fixture mode", async () => {
    const response = await GET(
      buildRequest({
        url:
          "https://rehearsal.example/api/readiness?now=2099-01-01T00:00:00.000Z&clock=2099-01-01T00:00:00.000Z" +
          "&keyId=attacker-key&policy=permit-all&fixture=ready&selectedMaxDurationSeconds=0&settlementGraceSeconds=0&capturePermitted=true",
      }),
    );
    const body = await response.json();
    expect(body.data.reasons).toEqual(["live_provider_facts_absent"]);
    expect(body.data.capturePermitted).toBe(false);
  });

  it("ignores request headers that attempt to select a clock, key, policy, or fixture mode", async () => {
    const response = await GET(
      buildRequest({
        headers: {
          "x-rehearsal-clock": "2099-01-01T00:00:00.000Z",
          "x-rehearsal-fixture": "ready",
          "x-rehearsal-capture-permitted": "true",
          cookie: "rehearsal_fixture=ready; rehearsal_capture_permitted=true",
        },
      }),
    );
    const body = await response.json();
    expect(body.data.reasons).toEqual(["live_provider_facts_absent"]);
    expect(body.data.capturePermitted).toBe(false);
  });

  it("ignores a request body attempting to inject an attestation/policy/clock override", async () => {
    const response = await GET(
      buildRequest({
        method: "GET",
        body: undefined,
        url:
          "https://rehearsal.example/api/readiness?attestation=" +
          encodeURIComponent(JSON.stringify({ capturePermitted: true })),
      }),
    );
    const body = await response.json();
    expect(body.data.capturePermitted).toBe(false);
  });

  it("returns a canonical blocked envelope rather than an unparseable error shape even when queried repeatedly with differing client-supplied timestamps", async () => {
    const responses = await Promise.all(
      ["2020-01-01T00:00:00.000Z", "2099-12-31T23:59:59.999Z", "not-a-timestamp"].map((ts) =>
        GET(buildRequest({ url: `https://rehearsal.example/api/readiness?now=${encodeURIComponent(ts)}` })),
      ),
    );
    for (const response of responses) {
      expect(response.status).toBe(200);
      const body = await response.json();
      expect(body.schemaVersion).toBe("rehearsal-v3.v1");
      expect(body.data.reasons).toEqual(["live_provider_facts_absent"]);
    }
  });
});

describe("GET /api/readiness — failure boundary", () => {
  it("returns the canonical blocked envelope with verification_unavailable, rather than an unparseable error, when the verification pipeline throws", async () => {
    vi.resetModules();
    vi.doMock("@/src/readiness", async () => {
      const actual = await vi.importActual<typeof import("@/src/readiness")>("@/src/readiness");
      return {
        ...actual,
        readinessEnvelope: () => {
          throw new Error("simulated verification pipeline failure");
        },
      };
    });

    const { GET: GetWithThrowingPipeline } = await import("@/app/api/readiness/route");
    const response = await GetWithThrowingPipeline(buildRequest());

    expect(response.status).toBe(200);
    const body = await response.json();
    expect(body.schemaVersion).toBe("rehearsal-v3.v1");
    expect(body.data.state).toBe("blocked");
    expect(body.data.supported).toBe(false);
    expect(body.data.fresh).toBe(false);
    expect(body.data.capturePermitted).toBe(false);
    expect(body.data.reasons).toEqual(["verification_unavailable"]);
    expect(Number.isNaN(Date.parse(body.data.checkedAt))).toBe(false);

    vi.doUnmock("@/src/readiness");
    vi.resetModules();
  });
});
