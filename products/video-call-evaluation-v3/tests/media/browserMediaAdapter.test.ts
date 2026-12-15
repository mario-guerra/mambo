// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { createBrowserMediaAdapter, MediaApiUnavailableError } from "@/src/media/browserMediaAdapter";

const originalMediaDevices = navigator.mediaDevices;

function defineMediaDevices(value: unknown) {
  Object.defineProperty(navigator, "mediaDevices", { value, configurable: true });
}

afterEach(() => {
  defineMediaDevices(originalMediaDevices);
  vi.restoreAllMocks();
});

function fakeTrack() {
  return { stop: vi.fn(), addEventListener: vi.fn(), removeEventListener: vi.fn() };
}

function fakeStream(tracks: ReturnType<typeof fakeTrack>[]) {
  return { getTracks: () => tracks };
}

describe("createBrowserMediaAdapter — requests only the media the selected source needs", () => {
  it("requestMicrophone calls getUserMedia with audio-only constraints", async () => {
    const getUserMedia = vi.fn().mockResolvedValue(fakeStream([fakeTrack()]));
    defineMediaDevices({ getUserMedia, getDisplayMedia: vi.fn() });

    const adapter = createBrowserMediaAdapter();
    await adapter.requestMicrophone();

    expect(getUserMedia).toHaveBeenCalledTimes(1);
    expect(getUserMedia).toHaveBeenCalledWith({ audio: true, video: false });
  });

  it("requestCamera calls getUserMedia with video-only constraints", async () => {
    const getUserMedia = vi.fn().mockResolvedValue(fakeStream([fakeTrack()]));
    defineMediaDevices({ getUserMedia, getDisplayMedia: vi.fn() });

    const adapter = createBrowserMediaAdapter();
    await adapter.requestCamera();

    expect(getUserMedia).toHaveBeenCalledTimes(1);
    expect(getUserMedia).toHaveBeenCalledWith({ audio: false, video: true });
  });

  it("requestScreen calls getDisplayMedia, never getUserMedia", async () => {
    const getUserMedia = vi.fn();
    const getDisplayMedia = vi.fn().mockResolvedValue(fakeStream([fakeTrack()]));
    defineMediaDevices({ getUserMedia, getDisplayMedia });

    const adapter = createBrowserMediaAdapter();
    await adapter.requestScreen();

    expect(getDisplayMedia).toHaveBeenCalledTimes(1);
    expect(getDisplayMedia).toHaveBeenCalledWith({ video: true });
    expect(getUserMedia).not.toHaveBeenCalled();
  });
});

describe("createBrowserMediaAdapter — verified API absence", () => {
  it("throws MediaApiUnavailableError when navigator.mediaDevices itself is absent", async () => {
    defineMediaDevices(undefined);
    const adapter = createBrowserMediaAdapter();
    await expect(adapter.requestMicrophone()).rejects.toBeInstanceOf(MediaApiUnavailableError);
  });

  it("throws MediaApiUnavailableError when getUserMedia is not a function on an otherwise-present mediaDevices", async () => {
    defineMediaDevices({ getDisplayMedia: vi.fn() });
    const adapter = createBrowserMediaAdapter();
    await expect(adapter.requestCamera()).rejects.toBeInstanceOf(MediaApiUnavailableError);
  });

  it("throws MediaApiUnavailableError when getDisplayMedia is not a function on an otherwise-present mediaDevices", async () => {
    defineMediaDevices({ getUserMedia: vi.fn() });
    const adapter = createBrowserMediaAdapter();
    await expect(adapter.requestScreen()).rejects.toBeInstanceOf(MediaApiUnavailableError);
  });
});

describe("createBrowserMediaAdapter — idempotent stream stopping", () => {
  it("stops every track of a stream", () => {
    const tracks = [fakeTrack(), fakeTrack()];
    const adapter = createBrowserMediaAdapter();
    adapter.stopStream(fakeStream(tracks));
    expect(tracks[0].stop).toHaveBeenCalledTimes(1);
    expect(tracks[1].stop).toHaveBeenCalledTimes(1);
  });

  it("is safe to call twice on the same stream (idempotent)", () => {
    const track = fakeTrack();
    const stream = fakeStream([track]);
    const adapter = createBrowserMediaAdapter();
    adapter.stopStream(stream);
    expect(() => adapter.stopStream(stream)).not.toThrow();
    expect(track.stop).toHaveBeenCalledTimes(2);
  });

  it("is a no-op when passed undefined", () => {
    const adapter = createBrowserMediaAdapter();
    expect(() => adapter.stopStream(undefined)).not.toThrow();
  });
});
