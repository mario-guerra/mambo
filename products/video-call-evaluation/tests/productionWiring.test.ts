import { describe, it, expect } from "vitest";
import fs from "node:fs";
import path from "node:path";

const root = path.resolve(__dirname, "..");
function read(relativePath: string): string {
  return fs.readFileSync(path.join(root, relativePath), "utf8");
}

/**
 * This product has no DOM/component-rendering test harness (no jsdom, no
 * @testing-library) and the ticket does not authorize adding one as a new
 * dependency; see docs/mambo-10-02-verified-facts.md. These tests apply the
 * same static-source-assertion strategy already used by tests/security.test.ts
 * to regression-guard production UI wiring (F3, F8) that unit tests on the
 * underlying controller/adapters cannot observe.
 */
describe("F3 — production UI enforces the duration cap and configured frame interval", () => {
  it("pauses with a typed duration reason once the duration-cap tick signal fires, instead of auto-ending the session", () => {
    const page = read("app/components/HomeView.tsx");
    expect(page).toContain("controller.tickClock(1)");
    // Duration exhaustion is a typed pause reason like every other
    // guardrail (budget, frame cap, cutoff): it must never auto-invoke End
    // Session or auto-initiate evaluation on its own.
    expect(page).toMatch(/capReached[\s\S]{0,300}controller\.handleDurationExhausted\(\)/);
    expect(page).not.toMatch(/capReached[\s\S]{0,300}controller\.endSession\(\)/);
  });

  it("gates production frame sampling by the configured frame interval instead of sampling every tick", () => {
    const page = read("app/components/HomeView.tsx");
    expect(page).toContain("controller.frameIntervalSeconds");
    // The frame sampling call must be conditioned on the interval counter,
    // not unconditionally invoked on every one-second tick.
    expect(page).toMatch(/secondsSinceLastFrameSampleRef\.current\s*>=\s*controller\.frameIntervalSeconds/);
  });
});

describe("F8 — live camera and screen streams are rendered, not hidden placeholders", () => {
  it("does not render the camera/screen video elements as hidden placeholders in page.tsx", () => {
    const page = read("app/components/HomeView.tsx");
    expect(page).not.toMatch(/<video[^>]*className="hidden"/);
  });

  it("binds the controller's live MediaStream objects to the rendered video elements", () => {
    const page = read("app/components/HomeView.tsx");
    expect(page).toContain("controller.getCameraStream()");
    expect(page).toContain("controller.getScreenStream()");
    expect(page).toMatch(/cameraVideoRef\.current\.srcObject/);
    expect(page).toMatch(/screenVideoRef\.current\.srcObject/);
  });

  it("renders real <video> elements bound to the camera and screen refs inside the live-session tiles", () => {
    const liveSession = read("app/components/LiveSession.tsx");
    expect(liveSession).toMatch(/<video\s+ref=\{cameraVideoRef\}/);
    expect(liveSession).toMatch(/<video\s+ref=\{screenVideoRef\}/);
  });
});
