import { describe, it, expect } from "vitest";
import { createFixedClock } from "@/src/readiness/clock";
import { hashOpaqueCredential } from "@/src/sessions/credentialAuthority";
import {
  bootstrapBrowserAdmissionSubject,
  createInMemoryBrowserAdmissionRepository,
  validateBrowserAdmissionSubject,
} from "@/src/sessions/browserAdmission";

describe("bootstrapBrowserAdmissionSubject", () => {
  it("mints a fresh subject when none is presented", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    const clock = createFixedClock("2026-01-01T00:00:00.000Z");
    const result = bootstrapBrowserAdmissionSubject(undefined, repo, clock);
    expect(result.minted).toBe(true);
    if (result.minted) {
      expect(validateBrowserAdmissionSubject(result.cookieValue, repo, clock.nowIso())).toEqual({ ok: true });
    }
  });

  it("reuses a currently valid presented subject without minting a new one", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    const clock = createFixedClock("2026-01-01T00:00:00.000Z");
    const first = bootstrapBrowserAdmissionSubject(undefined, repo, clock);
    expect(first.minted).toBe(true);
    if (!first.minted) return;
    const second = bootstrapBrowserAdmissionSubject(first.cookieValue, repo, clock);
    expect(second).toEqual({ minted: false });
  });

  it("mints a replacement when the presented subject is expired", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    const mintClock = createFixedClock("2026-01-01T00:00:00.000Z");
    const first = bootstrapBrowserAdmissionSubject(undefined, repo, mintClock);
    expect(first.minted).toBe(true);
    if (!first.minted) return;
    const laterClock = createFixedClock("2026-01-03T00:00:00.000Z"); // > 24h TTL later
    const second = bootstrapBrowserAdmissionSubject(first.cookieValue, repo, laterClock);
    expect(second.minted).toBe(true);
  });

  it("mints a replacement when the presented subject is malformed", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    const clock = createFixedClock("2026-01-01T00:00:00.000Z");
    const result = bootstrapBrowserAdmissionSubject("not-base64url!!!", repo, clock);
    expect(result.minted).toBe(true);
  });
});

describe("validateBrowserAdmissionSubject", () => {
  it("rejects an absent cookie", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    expect(validateBrowserAdmissionSubject(undefined, repo, "2026-01-01T00:00:00.000Z")).toEqual({ ok: false, reason: "missing" });
  });

  it("rejects an empty-string cookie", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    expect(validateBrowserAdmissionSubject("", repo, "2026-01-01T00:00:00.000Z")).toEqual({ ok: false, reason: "missing" });
  });

  it("rejects a malformed (non-base64url) cookie", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    expect(validateBrowserAdmissionSubject("not valid base64url!", repo, "2026-01-01T00:00:00.000Z")).toEqual({
      ok: false,
      reason: "malformed",
    });
  });

  it("rejects a well-formed but unknown (never-minted) cookie", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    expect(validateBrowserAdmissionSubject("YWJjZGVmZ2g", repo, "2026-01-01T00:00:00.000Z")).toEqual({
      ok: false,
      reason: "unknown",
    });
  });

  it("rejects a revoked subject", () => {
    const repo = createInMemoryBrowserAdmissionRepository();
    const clock = createFixedClock("2026-01-01T00:00:00.000Z");
    const minted = bootstrapBrowserAdmissionSubject(undefined, repo, clock);
    expect(minted.minted).toBe(true);
    if (!minted.minted) return;
    // Simulate server-side revocation directly against the repository seam.
    const hash = hashOpaqueCredential(minted.cookieValue);
    const record = repo.findByHash(hash);
    if (record) record.revoked = true;
    expect(validateBrowserAdmissionSubject(minted.cookieValue, repo, clock.nowIso())).toEqual({ ok: false, reason: "revoked" });
  });
});
