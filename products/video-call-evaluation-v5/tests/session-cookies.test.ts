import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";

import {
  COOKIE_SECRET_LENGTH,
  CookieAuthority,
  RECOVERY_COOKIE_NAME,
  SESSION_COOKIE_NAME,
  SESSION_COOKIE_PATH,
  type CookieKind,
  type MintedCookie,
} from "../lib/session/cookies";

const PROCESS_EPOCH = "epoch-fixture-1";
const NOW = new Date("2026-01-01T00:00:00.000Z");

function authority(processEpoch = PROCESS_EPOCH): CookieAuthority {
  return new CookieAuthority({ processEpoch });
}

function attributesOf(setCookieHeader: string): string[] {
  return setCookieHeader.split("; ").slice(1);
}

describe("CookieAuthority minting", () => {
  it("mints session and recovery cookies with distinct 256-bit random values and hash-only storage forms", () => {
    const cookies = authority();
    const expiresAt = new Date(NOW.getTime() + 60 * 60 * 1000);
    const session = cookies.mintSessionCookie(expiresAt, NOW);
    const recovery = cookies.mintRecoveryCookie(expiresAt, NOW);

    expect(session.kind).toBe("session");
    expect(session.name).toBe(SESSION_COOKIE_NAME);
    expect(recovery.kind).toBe("recovery");
    expect(recovery.name).toBe(RECOVERY_COOKIE_NAME);
    expect(session.value).not.toBe(recovery.value);

    for (const cookie of [session, recovery]) {
      const parts = cookie.value.split(".");
      expect(parts).toHaveLength(3);
      expect(parts[0]).toBe("v1");
      expect(parts[1]).toBe(PROCESS_EPOCH);
      expect(parts[2]).toHaveLength(COOKIE_SECRET_LENGTH);
      expect(Buffer.from(parts[2], "base64url")).toHaveLength(32);
      expect(cookie.hash).toMatch(/^[0-9a-f]{64}$/);
      expect(cookie.hash).toBe(
        createHash("sha256").update(cookie.value, "utf8").digest("hex"),
      );
      expect(cookie.hash).not.toBe(cookie.value);
      expect(cookie.hash).not.toContain(cookie.value);
    }
    expect(session.value.split(".")[2]).not.toBe(
      recovery.value.split(".")[2],
    );
  });

  it("mints a fresh distinct value on every call", () => {
    const cookies = authority();
    const expiresAt = new Date(NOW.getTime() + 60 * 60 * 1000);
    const values = new Set<string>();
    for (let index = 0; index < 100; index += 1) {
      values.add(cookies.mintSessionCookie(expiresAt, NOW).value);
      values.add(cookies.mintRecoveryCookie(expiresAt, NOW).value);
    }
    expect(values.size).toBe(200);
  });

  it("sets Secure, HttpOnly, SameSite=Strict, and Path=/api/sessions on every cookie", () => {
    const cookies = authority();
    const expiresAt = new Date(NOW.getTime() + 60 * 60 * 1000);
    for (const cookie of [
      cookies.mintSessionCookie(expiresAt, NOW),
      cookies.mintRecoveryCookie(expiresAt, NOW),
    ]) {
      expect(cookie.setCookieHeader).toContain(`${cookie.name}=${cookie.value}`);
      expect(cookie.setCookieHeader).toContain("Secure");
      expect(cookie.setCookieHeader).toContain("HttpOnly");
      expect(cookie.setCookieHeader).toContain("SameSite=Strict");
      expect(cookie.setCookieHeader).toContain(
        `Path=${SESSION_COOKIE_PATH}`,
      );
      expect(cookie.setCookieHeader).toContain(`Max-Age=${cookie.maxAgeSeconds}`);
      expect(cookie.setCookieHeader.endsWith("Path=/api/sessions")).toBe(true);
    }
  });

  it("bounds Max-Age by the remaining absolute expiry", () => {
    const cookies = authority();
    const cases: Array<{ remainingMs: number; expected: number }> = [
      { remainingMs: 24 * 60 * 60 * 1000, expected: 86400 },
      { remainingMs: 90_500, expected: 90 },
      { remainingMs: 12_999, expected: 12 },
      { remainingMs: 1500, expected: 1 },
      { remainingMs: 999, expected: 0 },
      { remainingMs: 0, expected: 0 },
      { remainingMs: -5000, expected: 0 },
    ];
    for (const testCase of cases) {
      const expiresAt = new Date(NOW.getTime() + testCase.remainingMs);
      const cookie = cookies.mintSessionCookie(expiresAt, NOW);
      expect(cookie.maxAgeSeconds).toBe(testCase.expected);
      expect(cookie.maxAgeSeconds).toBeLessThanOrEqual(
        Math.max(0, testCase.remainingMs / 1000),
      );
      expect(cookie.setCookieHeader).toContain(
        `Max-Age=${testCase.expected}`,
      );
    }
  });

  it("rejects malformed dates, kinds, and process epochs", () => {
    const cookies = authority();
    const expiresAt = new Date(NOW.getTime() + 60_000);

    expect(() =>
      cookies.mintSessionCookie(new Date("not-a-date"), NOW),
    ).toThrow(TypeError);
    expect(() =>
      cookies.mintSessionCookie(expiresAt, new Date("not-a-date")),
    ).toThrow(TypeError);
    expect(() =>
      cookies.mint("other" as CookieKind, expiresAt, NOW),
    ).toThrow(TypeError);

    for (const badEpoch of ["", "has space", "has.dot", "a".repeat(65), 123]) {
      expect(
        () =>
          new CookieAuthority({
            processEpoch: badEpoch as unknown as string,
          }),
      ).toThrow(TypeError);
    }
    expect(() =>
      new CookieAuthority(null as unknown as { processEpoch: string }),
    ).toThrow(TypeError);
  });
});

describe("CookieAuthority parsing", () => {
  it("round-trips a minted cookie into its hash, epoch, and secret", () => {
    const cookies = authority();
    const expiresAt = new Date(NOW.getTime() + 60 * 60 * 1000);
    const minted = cookies.mintRecoveryCookie(expiresAt, NOW);

    const parsed = cookies.parse("recovery", minted.value);
    expect(parsed).not.toBeNull();
    expect(parsed).toEqual({
      kind: "recovery",
      name: RECOVERY_COOKIE_NAME,
      value: minted.value,
      hash: minted.hash,
      processEpoch: PROCESS_EPOCH,
      secret: minted.value.split(".")[2],
    });
  });

  it("extracts session and recovery cookies from a Cookie header", () => {
    const cookies = authority();
    const expiresAt = new Date(NOW.getTime() + 60 * 60 * 1000);
    const session = cookies.mintSessionCookie(expiresAt, NOW);
    const recovery = cookies.mintRecoveryCookie(expiresAt, NOW);

    const parsed = cookies.parseCookieHeader(
      `theme=dark; ${SESSION_COOKIE_NAME}=${session.value}; ${RECOVERY_COOKIE_NAME}=${recovery.value}`,
    );
    expect(parsed.session).toMatchObject({
      kind: "session",
      name: SESSION_COOKIE_NAME,
      value: session.value,
      hash: session.hash,
    });
    expect(parsed.recovery).toMatchObject({
      kind: "recovery",
      name: RECOVERY_COOKIE_NAME,
      value: recovery.value,
      hash: recovery.hash,
    });
    expect(cookies.parseCookieHeader(null)).toEqual({
      session: null,
      recovery: null,
    });
    expect(cookies.parseCookieHeader("")).toEqual({
      session: null,
      recovery: null,
    });
  });

  it("rejects malformed cookie values", () => {
    const cookies = authority();
    const minted = cookies.mintSessionCookie(
      new Date(NOW.getTime() + 60_000),
      NOW,
    );
    const [version, epoch, secret] = minted.value.split(".");

    const malformed = [
      "",
      `${version}.${epoch}`,
      `${version}.${epoch}.${secret}.extra`,
      `v2.${epoch}.${secret}`,
      `${version}.bad epoch.${secret}`,
      `${version}.${"a".repeat(65)}.${secret}`,
      `${version}.${epoch}.${secret.slice(0, -1)}`,
      `${version}.${epoch}.${secret}A`,
      `${version}.${epoch}.${"A".repeat(42)}B`,
      `${version}.${epoch}.${secret}=`,
      123 as unknown as string,
      null as unknown as string,
    ];
    for (const raw of malformed) {
      expect(cookies.parse("session", raw)).toBeNull();
    }
    expect(cookies.parse("other" as CookieKind, minted.value)).toBeNull();
  });

  it("leaves a malformed cookie out of a parsed Cookie header", () => {
    const cookies = authority();
    const minted = cookies.mintSessionCookie(
      new Date(NOW.getTime() + 60_000),
      NOW,
    );
    const parsed = cookies.parseCookieHeader(
      `${SESSION_COOKIE_NAME}=not-a-cookie; ${RECOVERY_COOKIE_NAME}=${minted.value}`,
    );
    expect(parsed.session).toBeNull();
    expect(parsed.recovery?.value).toBe(minted.value);
  });
});

describe("CookieAuthority expiry", () => {
  it("expires cookies with Max-Age=0 and identical path and attributes", () => {
    const cookies = authority();
    const minted = cookies.mintSessionCookie(
      new Date(NOW.getTime() + 60_000),
      NOW,
    );
    const expired = cookies.expireSessionCookie();

    expect(expired).toBe(
      `${SESSION_COOKIE_NAME}=; Max-Age=0; Secure; HttpOnly; SameSite=Strict; Path=/api/sessions`,
    );
    expect(attributesOf(expired).slice(1)).toEqual(
      attributesOf(minted.setCookieHeader).slice(1),
    );
    expect(expired).toContain("Max-Age=0");
    expect(expired).toContain("Path=/api/sessions");
    expect(expired).toContain("Secure");
    expect(expired).toContain("HttpOnly");
    expect(expired).toContain("SameSite=Strict");
  });

  it("expires both session and recovery cookies with the same attributes", () => {
    const cookies = authority();
    const all = cookies.expireAll();
    expect(all.session).toBe(cookies.expireSessionCookie());
    expect(all.recovery).toBe(cookies.expireRecoveryCookie());
    expect(all.session.startsWith(`${SESSION_COOKIE_NAME}=;`)).toBe(true);
    expect(all.recovery.startsWith(`${RECOVERY_COOKIE_NAME}=;`)).toBe(true);
    expect(attributesOf(all.session)).toEqual(attributesOf(all.recovery));
    expect(all.session).toContain("Max-Age=0");
    expect(all.recovery).toContain("Max-Age=0");
    expect(() => cookies.expire("other" as CookieKind)).toThrow(TypeError);
  });

  it("never returns the plaintext value in the hash field", () => {
    const cookies = authority();
    const minted: MintedCookie = cookies.mintRecoveryCookie(
      new Date(NOW.getTime() + 60_000),
      NOW,
    );
    expect(minted.hash).not.toBe(minted.value);
    expect(minted.hash).toMatch(/^[0-9a-f]{64}$/);
  });
});
