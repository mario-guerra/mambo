// @vitest-environment jsdom
import { describe, it, expect } from "vitest";
import { createBrowserAdapters } from "@/src/browser/adapters";

describe("browser adapter id generation", () => {
  it("generates ids within the provider's 32-character conversation item id cap", () => {
    // Frame evidence ids double as Realtime conversation item ids; the
    // provider rejects ids longer than 32 characters (verified live:
    // string_above_max_length), silently costing every frame.
    const adapters = createBrowserAdapters({ cameraVideo: () => null, screenVideo: () => null });
    const seen = new Set<string>();
    for (let i = 0; i < 20; i++) {
      const id = adapters.generateId();
      expect(id).toMatch(/^[0-9a-f]{32}$/);
      seen.add(id);
    }
    expect(seen.size).toBe(20);
  });
});
