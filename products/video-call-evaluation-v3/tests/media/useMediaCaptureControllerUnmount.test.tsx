// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from "vitest";
import { renderHook } from "@testing-library/react";
import { useMediaCaptureController } from "@/app/components/useMediaCaptureController";

/**
 * Regression coverage for MAMBO-69249-03-02's remediation finding
 * `media-lifecycle-revocation`: before this fix, `useMediaCaptureController`
 * constructed a controller and never tore it down, so an active (or
 * still-settling) stream could outlive the component that requested it.
 * Mocks only the deepest platform-touching seam
 * (`createBrowserMediaAdapter`), exactly as `tests/captureControls.test.tsx`
 * already does, so the real, unmodified hook and controller are under
 * test.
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
  requestMicrophone.mockReset();
  requestCamera.mockReset();
  requestScreen.mockReset();
  stopStream.mockReset();
});

describe("useMediaCaptureController — real unmount teardown", () => {
  it("stops an active source's live stream via the adapter when the owning component unmounts", async () => {
    let resolveMicrophone!: (stream: unknown) => void;
    requestMicrophone.mockReturnValue(
      new Promise((resolve) => {
        resolveMicrophone = resolve;
      }),
    );
    const fakeTrack = { stop: vi.fn(), addEventListener: vi.fn(), removeEventListener: vi.fn() };
    const fakeStream = { getTracks: () => [fakeTrack] };

    const { result, unmount } = renderHook(() => useMediaCaptureController());

    const pending = result.current.controller.requestSource("microphone", { selected: true, capturePermitted: true });
    resolveMicrophone(fakeStream);
    await pending;

    expect(result.current.controller.getState("microphone")).toBe("active");
    expect(stopStream).not.toHaveBeenCalled();

    unmount();

    expect(stopStream).toHaveBeenCalledWith(fakeStream);
  });

  it("supersedes a still-settling acquisition on unmount so it can never surface as active afterward", async () => {
    let resolveCamera!: (stream: unknown) => void;
    requestCamera.mockReturnValue(
      new Promise((resolve) => {
        resolveCamera = resolve;
      }),
    );

    const { result, unmount } = renderHook(() => useMediaCaptureController());
    const controller = result.current.controller;
    const pending = controller.requestSource("camera", { selected: true, capturePermitted: true });
    expect(controller.getState("camera")).toBe("requesting");

    // Unmount tears down every source (microphone/camera/screen), so the
    // adapter's idempotent `stopStream` is called once per source even
    // though only "camera" was ever requested here.
    unmount();
    expect(controller.getState("camera")).toBe("ended");
    expect(stopStream).toHaveBeenCalledTimes(3);

    const lateTrack = { stop: vi.fn(), addEventListener: vi.fn(), removeEventListener: vi.fn() };
    const lateStream = { getTracks: () => [lateTrack] };
    resolveCamera(lateStream);
    await pending;

    // The late-arriving stream must never be presented as active once
    // this source has already been torn down by unmount; it is instead
    // released through the adapter as an orphaned stream.
    expect(controller.getState("camera")).toBe("ended");
    expect(stopStream).toHaveBeenCalledTimes(4);
    expect(stopStream).toHaveBeenLastCalledWith(lateStream);
  });
});
