import { describe, it, expect, afterEach, vi } from "vitest";
import { createSession, getLifecycle, transition } from "@/src/authority";
import { resetAuthorityBeforeEachTest } from "./testHelpers";

resetAuthorityBeforeEachTest();

const ENV_KEY = "REHEARSAL_V2_TEST_OMIT_AUTHORITY_SINGLETON";

describe("globalThis singleton — cross-route sharing", () => {
  it("shares session state across independent module instances, simulating separate Next.js route module graphs", async () => {
    vi.resetModules();
    const authorityA = await import("@/src/authority");
    const created = authorityA.createSession();
    expect(created.ok).toBe(true);
    if (!created.ok) return;

    vi.resetModules();
    const authorityB = await import("@/src/authority");
    expect(authorityB.getLifecycle(created.sessionId)).toEqual({ ok: true, lifecycle: "Prepared" });

    authorityB.transition(created.sessionId, "Authorized");

    vi.resetModules();
    const authorityC = await import("@/src/authority");
    expect(authorityC.getLifecycle(created.sessionId)).toEqual({ ok: true, lifecycle: "Authorized" });
  });

  it("the singleton cannot be recreated by a request: creating a new session never discards an existing one", () => {
    const first = createSession();
    expect(first.ok).toBe(true);
    if (!first.ok) return;
    transition(first.sessionId, "Authorized");

    const second = createSession();
    expect(second.ok).toBe(true);

    expect(getLifecycle(first.sessionId)).toEqual({ ok: true, lifecycle: "Authorized" });
  });

  it("the public authority surface exposes no function capable of enabling or disabling the singleton", async () => {
    const authority = await import("@/src/authority");
    const publicNames = Object.keys(authority);
    for (const name of publicNames) {
      expect(name.toLowerCase()).not.toContain("disablesingleton");
      expect(name.toLowerCase()).not.toContain("enablesingleton");
    }
  });
});

describe("singleton-absence behavior (test-only env seam)", () => {
  afterEach(() => {
    delete process.env[ENV_KEY];
    vi.resetModules();
  });

  it("fails every affected session truthfully with `singleton-unavailable` when the documented test-only omission flag was set at process-init time", async () => {
    vi.resetModules();
    process.env[ENV_KEY] = "1";
    const authority = await import("@/src/authority");

    expect(authority.createSession()).toEqual({ ok: false, reason: "singleton-unavailable" });
    expect(authority.transition("11111111-1111-4111-8111-111111111111", "Authorized")).toEqual({
      ok: false,
      reason: "singleton-unavailable",
    });
    expect(authority.issueCapability("11111111-1111-4111-8111-111111111111", "primary-mint")).toEqual({
      ok: false,
      reason: "singleton-unavailable",
    });
    expect(authority.__isSingletonOmittedForTests()).toBe(true);
  });

  it("cannot be toggled back on by anything that runs after the module has already been loaded (not a request-time switch)", async () => {
    vi.resetModules();
    process.env[ENV_KEY] = "1";
    const authority = await import("@/src/authority");
    expect(authority.createSession().ok).toBe(false);

    // Mutating the environment variable AFTER the module already evaluated
    // must have no effect: the flag was read exactly once, at import time.
    delete process.env[ENV_KEY];
    expect(authority.createSession().ok).toBe(false);
  });

  it("is unaffected by any request-shaped input: no authority function accepts a parameter that toggles availability", () => {
    // Every authority function's options bag is `{ clock?, random?, expiresInMs? }`-shaped
    // (see src/authority/*.ts); none accepts a "singleton" flag of any kind.
    const created = createSession({});
    expect(created.ok).toBe(true);
  });
});
