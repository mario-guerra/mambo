// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { CaptureSetup } from "@/app/components/CaptureSetup";
import { READINESS_SCHEMA_VERSION } from "@/src/readiness";
import type { ReadinessStatus } from "@/src/readiness";

/**
 * Mocks only the deepest platform-touching seam
 * (`createBrowserMediaAdapter`), preserving every other real export
 * (`MediaApiUnavailableError`) via `importOriginal` -- the same
 * repository-controlled-response substitution pattern this product's
 * other tests already use (`tests/setupRouteIntegration.test.tsx`
 * mocking only `readinessEnvelope`). Every layer above this mock --
 * `CaptureSetup`, its capture-control buttons and trusted-event
 * handler, `useMediaCaptureController`,
 * `createProductionMediaCaptureController`, and
 * `createMediaCaptureController` -- is the real, committed, unmodified
 * production code.
 */
const requestMicrophone = vi.fn();
const requestCamera = vi.fn();
const requestScreen = vi.fn();
const stopStream = vi.fn();

vi.mock("@/src/media/browserMediaAdapter", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/src/media/browserMediaAdapter")>();
  return {
    ...actual,
    createBrowserMediaAdapter: () => ({
      requestMicrophone,
      requestCamera,
      requestScreen,
      stopStream,
    }),
  };
});

afterEach(() => {
  cleanup();
  requestMicrophone.mockReset();
  requestCamera.mockReset();
  requestScreen.mockReset();
  stopStream.mockReset();
});

const NOW_MS = Date.now();
const READY: ReadinessStatus = {
  state: "ready",
  supported: true,
  fresh: true,
  capturePermitted: true,
  reasons: [],
  checkedAt: new Date(NOW_MS).toISOString(),
  expiresAt: new Date(NOW_MS + 5 * 60 * 1000).toISOString(),
};

function renderReady() {
  return render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: READY }} />);
}

describe("capture controls — independent accessible state labels", () => {
  it("renders an independent not_requested state label for microphone, camera, and screen", () => {
    renderReady();
    expect(screen.getByTestId("source-state-microphone").textContent).toBe("Not requested");
    expect(screen.getByTestId("source-state-camera").textContent).toBe("Not requested");
    expect(screen.getByTestId("source-state-screen").textContent).toBe("Not requested");
  });

  it("each state label is an accessible live status region", () => {
    renderReady();
    for (const source of ["microphone", "camera", "screen"]) {
      const el = screen.getByTestId(`source-state-${source}`);
      expect(el.getAttribute("role")).toBe("status");
      expect(el.getAttribute("aria-live")).toBe("polite");
    }
  });
});

describe("capture controls — source selection requirement", () => {
  it("microphone's request button is enabled without any checkbox (always selected)", () => {
    renderReady();
    expect((screen.getByTestId("request-source-microphone") as HTMLButtonElement).disabled).toBe(false);
  });

  it("camera and screen request buttons are disabled until their checkbox is selected", () => {
    renderReady();
    expect((screen.getByTestId("request-source-camera") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("request-source-screen") as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByRole("checkbox", { name: /include camera/i }));
    expect((screen.getByTestId("request-source-camera") as HTMLButtonElement).disabled).toBe(false);
  });
});

describe("capture controls — trusted-event rejection", () => {
  it("an untrusted (jsdom-dispatched) click never calls the production media adapter", async () => {
    renderReady();
    const button = screen.getByTestId("request-source-microphone");

    await act(async () => {
      fireEvent.click(button); // jsdom-dispatched events are never isTrusted
    });

    expect(requestMicrophone).not.toHaveBeenCalled();
    expect(screen.getByTestId("source-state-microphone").textContent).toBe("Not requested");
  });

  it("an explicitly untrusted native click event is also rejected before any controller/adapter call", async () => {
    renderReady();
    const button = screen.getByTestId("request-source-microphone");

    await act(async () => {
      const event = new MouseEvent("click", { bubbles: true, cancelable: true });
      expect(event.isTrusted).toBe(false);
      button.dispatchEvent(event);
    });

    expect(requestMicrophone).not.toHaveBeenCalled();
  });
});
