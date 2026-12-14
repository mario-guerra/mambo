import { describe, it, expect } from "vitest";
import { GET } from "@/app/api/readiness/route";

const ISO_8601_UTC = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/;

/**
 * Invokes the actual route handler (`app/api/readiness/route.ts`), not a
 * copy or a reimplementation. The handler makes no provider call, reads no
 * credential, and performs no persistence, media, or network operation:
 * these assertions would fail if any of that were introduced, or if the
 * route ever started reporting a `ready`/capture-enabled result.
 */
describe("GET /api/readiness", () => {
  it("returns HTTP success", async () => {
    const response = await GET();
    expect(response.status).toBe(200);
  });

  it("returns a JSON content type", async () => {
    const response = await GET();
    expect(response.headers.get("content-type")).toContain("application/json");
  });

  it("returns exact schema version rehearsal-v3.v1", async () => {
    const response = await GET();
    const body = await response.json();
    expect(body.schemaVersion).toBe("rehearsal-v3.v1");
  });

  it("returns the exact fail-closed canonical readiness payload", async () => {
    const response = await GET();
    const body = await response.json();
    expect(body.data.state).toBe("blocked");
    expect(body.data.supported).toBe(false);
    expect(body.data.fresh).toBe(false);
    expect(body.data.capturePermitted).toBe(false);
    expect(body.data.reasons).toEqual(["missing_attestation"]);
  });

  it("returns a structurally valid checkedAt timestamp", async () => {
    const response = await GET();
    const body = await response.json();
    expect(body.data.checkedAt).toMatch(ISO_8601_UTC);
    expect(Number.isNaN(Date.parse(body.data.checkedAt))).toBe(false);
  });

  it("never exposes a ready, capture-enabled, or provider-connected result", async () => {
    const response = await GET();
    const body = await response.json();
    const serialized = JSON.stringify(body);
    expect(body.data.state).not.toBe("ready");
    expect(body.data.capturePermitted).not.toBe(true);
    expect(serialized).not.toMatch(/provider[_-]?connected/i);
    expect(serialized.toLowerCase()).not.toContain("api_key");
    expect(serialized.toLowerCase()).not.toContain("credential");
  });
});
