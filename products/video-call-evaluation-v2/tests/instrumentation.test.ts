import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

const initializeAuthority = vi.fn();
vi.mock("@/src/authority", () => ({ initializeAuthority }));

describe("instrumentation.ts register() — production startup path", () => {
  const originalRuntime = process.env.NEXT_RUNTIME;

  beforeEach(() => {
    initializeAuthority.mockClear();
  });

  afterEach(() => {
    if (originalRuntime === undefined) delete process.env.NEXT_RUNTIME;
    else process.env.NEXT_RUNTIME = originalRuntime;
    vi.resetModules();
  });

  it("initializes the authority singleton exactly once under the nodejs runtime", async () => {
    vi.resetModules();
    process.env.NEXT_RUNTIME = "nodejs";
    const { register } = await import("../instrumentation");
    await register();
    expect(initializeAuthority).toHaveBeenCalledTimes(1);
  });

  it("never initializes authority outside the nodejs runtime (e.g. the edge runtime)", async () => {
    vi.resetModules();
    process.env.NEXT_RUNTIME = "edge";
    const { register } = await import("../instrumentation");
    await register();
    expect(initializeAuthority).not.toHaveBeenCalled();
  });
});
