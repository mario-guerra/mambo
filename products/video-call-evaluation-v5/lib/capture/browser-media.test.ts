import { describe, expect, it, vi } from "vitest";

import {
  createBrowserMediaEnvironment,
  createBrowserNavigationPort,
  type BrowserMediaDevicesLike,
  type BrowserPageHideTarget,
} from "./browser-media";
import type {
  BrowserMediaStreamLike,
  BrowserMediaTrackLike,
} from "./types";

class FakeTrack implements BrowserMediaTrackLike {
  readonly kind: string;
  readyState = "live";
  stopCalls = 0;
  readonly listeners = new Set<() => void>();

  constructor(kind = "audio") {
    this.kind = kind;
  }

  stop(): void {
    this.stopCalls += 1;
    this.readyState = "ended";
  }

  addEventListener(_type: "ended", listener: () => void): void {
    this.listeners.add(listener);
  }

  removeEventListener(_type: "ended", listener: () => void): void {
    this.listeners.delete(listener);
  }

  fireEnded(): void {
    this.readyState = "ended";
    for (const listener of [...this.listeners]) {
      listener();
    }
  }
}

class FakeStream implements BrowserMediaStreamLike {
  constructor(readonly tracks: readonly FakeTrack[]) {}

  getTracks(): readonly BrowserMediaTrackLike[] {
    return this.tracks;
  }
}

describe("createBrowserMediaEnvironment", () => {
  it("wraps getUserMedia with audio-only microphone and video-only camera constraints", async () => {
    const calls: unknown[] = [];
    const stream = new FakeStream([new FakeTrack()]);
    const devices: BrowserMediaDevicesLike = {
      getUserMedia: (constraints) => {
        calls.push(constraints);
        return Promise.resolve(stream);
      },
    };
    const environment = createBrowserMediaEnvironment(devices);

    await expect(environment.requestUserMedia("microphone")).resolves.toBe(stream);
    await expect(environment.requestUserMedia("camera")).resolves.toBe(stream);

    expect(calls).toEqual([
      { audio: true, video: false },
      { audio: false, video: true },
    ]);
  });

  it("maps screen capture to getDisplayMedia and fails closed when it is absent", async () => {
    const displayCalls: unknown[] = [];
    const stream = new FakeStream([new FakeTrack("video")]);
    const environment = createBrowserMediaEnvironment({
      getUserMedia: () => Promise.resolve(stream),
      getDisplayMedia: (constraints) => {
        displayCalls.push(constraints);
        return Promise.resolve(stream);
      },
    });

    await expect(environment.requestDisplayMedia()).resolves.toBe(stream);
    expect(displayCalls).toEqual([{ video: true, audio: false }]);

    const missing = createBrowserMediaEnvironment({
      getUserMedia: () => Promise.resolve(stream),
    });
    await expect(missing.requestDisplayMedia()).rejects.toSatisfy(
      (error: unknown) =>
        error instanceof Error && error.name === "NotSupportedError",
    );
  });

  it("stops tracks and attaches/detaches ended listeners through the port", () => {
    const stream = new FakeStream([new FakeTrack()]);
    const environment = createBrowserMediaEnvironment({
      getUserMedia: () => Promise.resolve(stream),
    });
    const track = stream.tracks[0];
    const listener = vi.fn();
    const unsubscribe = environment.subscribeTrackEnded(track, listener);

    track.fireEnded();
    expect(listener).toHaveBeenCalledTimes(1);
    unsubscribe();
    track.fireEnded();
    expect(listener).toHaveBeenCalledTimes(1);

    environment.stopTrack(track);
    expect(track.stopCalls).toBe(1);
  });

  it("rejects a mediaDevices surface without getUserMedia", () => {
    expect(() =>
      createBrowserMediaEnvironment({} as BrowserMediaDevicesLike),
    ).toThrow(TypeError);
  });
});

describe("createBrowserNavigationPort", () => {
  it("subscribes to pagehide and removes the listener on unsubscribe", () => {
    const listeners = new Set<() => void>();
    const target: BrowserPageHideTarget = {
      addEventListener(_type, listener) {
        listeners.add(listener);
      },
      removeEventListener(_type, listener) {
        listeners.delete(listener);
      },
    };
    const navigation = createBrowserNavigationPort(target);
    const onHide = vi.fn();
    const unsubscribe = navigation.onPageHide(onHide);

    expect(listeners.size).toBe(1);
    for (const listener of [...listeners]) listener();
    expect(onHide).toHaveBeenCalledTimes(1);

    unsubscribe();
    expect(listeners.size).toBe(0);
  });

  it("rejects a target without lifecycle listeners", () => {
    expect(() =>
      createBrowserNavigationPort({} as BrowserPageHideTarget),
    ).toThrow(TypeError);
  });
});
