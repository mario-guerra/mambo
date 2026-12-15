// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from "vitest";
import { act, cleanup, render } from "@testing-library/react";
import { CaptureSetup } from "@/app/components/CaptureSetup";
import { READINESS_SCHEMA_VERSION } from "@/src/readiness";
import type { ReadinessStatus } from "@/src/readiness";
import { MEDIA_SOURCE_KINDS } from "@/src/media/types";

/**
 * Regression coverage for MAMBO-69249-03-02's remediation finding
 * `media-lifecycle-revocation`: before this fix, nothing in production
 * code ever called a "concurrent blocked terminal transition" when a
 * mounted, coherently `capturePermitted: true` decision was revoked
 * (e.g. its `expiresAt` was reached) -- `SourceSelectionControls` simply
 * unmounted, silently abandoning any requesting/active stream. Mocks
 * only the one seam `CaptureSetup` uses to obtain the guarded
 * controller (`useMediaCaptureController`), exactly as granular as
 * `tests/setupRouteIntegration.test.tsx` mocking only `readinessEnvelope`
 * -- `CaptureSetup` itself (the real production component under test,
 * including its revocation effect) is never modified or bypassed.
 */
const revokeSource = vi.fn();
const stopSource = vi.fn();
const requestSource = vi.fn();
const snapshot = { microphone: "active" as const, camera: "not_requested" as const, screen: "not_requested" as const };

vi.mock("@/app/components/useMediaCaptureController", () => ({
  useMediaCaptureController: () => ({
    controller: {
      getSnapshot: () => snapshot,
      getState: (source: keyof typeof snapshot) => snapshot[source],
      subscribe: () => () => {},
      requestSource,
      stopSource,
      revokeSource,
    },
    snapshot,
  }),
}));

afterEach(() => {
  cleanup();
  revokeSource.mockReset();
  stopSource.mockReset();
  requestSource.mockReset();
});

describe("CaptureSetup — readiness-revocation media lifecycle cleanup", () => {
  it("calls the controller's revokeSource for every source the instant a mounted permitted decision's expiresAt is reached", () => {
    vi.useFakeTimers();
    try {
      const mountMs = Date.now();
      const expiresInMs = 2000;
      const shortLived: ReadinessStatus = {
        state: "ready",
        supported: true,
        fresh: true,
        capturePermitted: true,
        reasons: [],
        checkedAt: new Date(mountMs).toISOString(),
        expiresAt: new Date(mountMs + expiresInMs).toISOString(),
      };
      render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: shortLived }} />);

      expect(revokeSource).not.toHaveBeenCalled();

      act(() => {
        vi.advanceTimersByTime(expiresInMs + 1);
      });

      expect(revokeSource).toHaveBeenCalledTimes(MEDIA_SOURCE_KINDS.length);
      for (const source of MEDIA_SOURCE_KINDS) {
        expect(revokeSource).toHaveBeenCalledWith(source);
      }
    } finally {
      vi.useRealTimers();
    }
  });

  it("never calls revokeSource for a decision that renders blocked from the start (nothing to revoke)", () => {
    const blocked: ReadinessStatus = {
      state: "blocked",
      supported: false,
      fresh: false,
      capturePermitted: false,
      reasons: ["live_provider_facts_absent"],
      checkedAt: "2026-01-01T00:00:00.000Z",
    };
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: blocked }} />);

    expect(revokeSource).not.toHaveBeenCalled();
  });
});
