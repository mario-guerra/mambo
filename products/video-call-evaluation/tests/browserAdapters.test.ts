// @vitest-environment jsdom
import { describe, it, expect } from "vitest";
import { createBrowserAdapters, fitWithinFrameBounds, decodedBase64Bytes } from "@/src/browser/adapters";
import { config } from "@/src/config";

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

describe("frame capture sizing against server evidence acceptance bounds", () => {
  it("fits non-16:9 sources inside imageMaxWidth x imageMaxHeight preserving aspect ratio", () => {
    // A 16:10 laptop screen: the old independent clamp squashed it to
    // 640x360; the aspect-preserving fit is height-bound at 360 with a
    // proportionally narrower width.
    const macbook = fitWithinFrameBounds(3456, 2234);
    expect(macbook.height).toBe(config.imageMaxHeight);
    expect(macbook.width).toBeLessThanOrEqual(config.imageMaxWidth);
    expect(macbook.width / macbook.height).toBeCloseTo(3456 / 2234, 1);

    const hd = fitWithinFrameBounds(1920, 1080);
    expect(hd).toEqual({ width: config.imageMaxWidth, height: config.imageMaxHeight });

    const portrait = fitWithinFrameBounds(1080, 1920);
    expect(portrait.height).toBe(config.imageMaxHeight);
    expect(portrait.width).toBeLessThanOrEqual(config.imageMaxWidth);
  });

  it("never upscales a source smaller than the bounds", () => {
    expect(fitWithinFrameBounds(320, 180)).toEqual({ width: 320, height: 180 });
  });

  it("computes exact decoded byte length of canonical base64", () => {
    for (const bytes of [1, 2, 3, 44_999, 45_000, 45_001]) {
      const b64 = Buffer.alloc(bytes).toString("base64");
      expect(decodedBase64Bytes(b64)).toBe(bytes);
    }
  });
});
