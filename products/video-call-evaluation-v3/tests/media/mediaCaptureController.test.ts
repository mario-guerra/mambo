import { describe, it, expect, vi } from "vitest";
import { createMediaCaptureController } from "@/src/media/mediaCaptureController";
import type { MediaAdapter } from "@/src/media/browserMediaAdapter";
import type { MediaStreamLike, MediaStreamTrackLike } from "@/src/media/types";

/** A controllable, deterministic `MediaStreamTrackLike`: records listeners so a test can fire its own `ended` event. */
function createFakeTrack(): MediaStreamTrackLike & { fireEnded(): void; stop: ReturnType<typeof vi.fn<() => void>> } {
  const listeners = new Set<() => void>();
  return {
    stop: vi.fn<() => void>(),
    addEventListener(type, listener) {
      if (type === "ended") listeners.add(listener);
    },
    removeEventListener(type, listener) {
      if (type === "ended") listeners.delete(listener);
    },
    fireEnded() {
      for (const listener of listeners) listener();
    },
  };
}

function createFakeStream(tracks: MediaStreamTrackLike[] = [createFakeTrack()]): MediaStreamLike {
  return { getTracks: () => tracks };
}

/** A deferred-promise adapter: each `request*` call is independently controllable (resolve/reject whenever the test chooses), recording every call and every `stopStream` invocation. */
function createDeferredAdapter() {
  const deferred: Record<string, { resolve: (s: MediaStreamLike) => void; reject: (e: unknown) => void }[]> = {
    microphone: [],
    camera: [],
    screen: [],
  };
  const calls = { microphone: 0, camera: 0, screen: 0 };
  const stopStream = vi.fn();

  function makeRequest(source: "microphone" | "camera" | "screen") {
    return () =>
      new Promise<MediaStreamLike>((resolve, reject) => {
        calls[source] += 1;
        deferred[source].push({ resolve, reject });
      });
  }

  const adapter: MediaAdapter = {
    requestMicrophone: makeRequest("microphone"),
    requestCamera: makeRequest("camera"),
    requestScreen: makeRequest("screen"),
    stopStream,
  };

  return { adapter, deferred, calls, stopStream };
}

const PERMITTED = { selected: true, capturePermitted: true };

describe("mediaCaptureController — readiness blocking", () => {
  it("never calls the adapter when capturePermitted is not exactly true", async () => {
    const { adapter, calls } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    await controller.requestSource("microphone", { selected: true, capturePermitted: false });

    expect(calls.microphone).toBe(0);
    expect(controller.getState("microphone")).toBe("not_requested");
  });
});

describe("mediaCaptureController — source selection requirement", () => {
  it("never calls the adapter when the source is not selected", async () => {
    const { adapter, calls } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    await controller.requestSource("camera", { selected: false, capturePermitted: true });

    expect(calls.camera).toBe(0);
    expect(controller.getState("camera")).toBe("not_requested");
  });
});

describe("mediaCaptureController — independent source transitions", () => {
  it("transitions not_requested -> requesting -> active on successful acquisition", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    expect(controller.getState("microphone")).toBe("not_requested");
    const pending = controller.requestSource("microphone", PERMITTED);
    expect(controller.getState("microphone")).toBe("requesting");

    deferred.microphone[0].resolve(createFakeStream());
    await pending;

    expect(controller.getState("microphone")).toBe("active");
  });

  it("requesting one source never changes another source's state", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const pending = controller.requestSource("camera", PERMITTED);
    expect(controller.getState("camera")).toBe("requesting");
    expect(controller.getState("microphone")).toBe("not_requested");
    expect(controller.getState("screen")).toBe("not_requested");

    deferred.camera[0].resolve(createFakeStream());
    await pending;

    expect(controller.getState("camera")).toBe("active");
    expect(controller.getState("microphone")).toBe("not_requested");
    expect(controller.getState("screen")).toBe("not_requested");
  });

  it("notifies subscribers on every state transition", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);
    const listener = vi.fn();
    const unsubscribe = controller.subscribe(listener);

    const pending = controller.requestSource("screen", PERMITTED);
    expect(listener).toHaveBeenCalledTimes(1); // -> requesting

    deferred.screen[0].resolve(createFakeStream());
    await pending;
    expect(listener).toHaveBeenCalledTimes(2); // -> active

    unsubscribe();
  });

  it("does not call the adapter again while a request is already in flight or active", async () => {
    const { adapter, calls, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const first = controller.requestSource("microphone", PERMITTED);
    await controller.requestSource("microphone", PERMITTED); // while "requesting"
    expect(calls.microphone).toBe(1);

    deferred.microphone[0].resolve(createFakeStream());
    await first;
    await controller.requestSource("microphone", PERMITTED); // while "active"
    expect(calls.microphone).toBe(1);
  });

  it("transitions active -> ended when a track fires a native ended event", async () => {
    const { adapter, deferred, stopStream } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);
    const track = createFakeTrack();

    const pending = controller.requestSource("camera", PERMITTED);
    deferred.camera[0].resolve(createFakeStream([track]));
    await pending;
    expect(controller.getState("camera")).toBe("active");

    track.fireEnded();

    expect(controller.getState("camera")).toBe("ended");
    expect(stopStream).toHaveBeenCalledTimes(1);
  });
});

describe("mediaCaptureController — acquisition-error classification outcomes", () => {
  it("denied permission/policy rejection -> denied", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const pending = controller.requestSource("microphone", PERMITTED);
    deferred.microphone[0].reject(new DOMException("simulated NotAllowedError", "NotAllowedError"));
    await pending;

    expect(controller.getState("microphone")).toBe("denied");
  });

  it("verified device unavailability -> unavailable", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const pending = controller.requestSource("camera", PERMITTED);
    deferred.camera[0].reject(new DOMException("simulated NotFoundError", "NotFoundError"));
    await pending;

    expect(controller.getState("camera")).toBe("unavailable");
  });

  it("acquisition abort restores not_requested when nothing else supersedes it", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const pending = controller.requestSource("screen", PERMITTED);
    deferred.screen[0].reject(new DOMException("simulated AbortError", "AbortError"));
    await pending;

    expect(controller.getState("screen")).toBe("not_requested");
  });

  it("unknown failure fails closed as blocked", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const pending = controller.requestSource("microphone", PERMITTED);
    deferred.microphone[0].reject(new Error("unexpected"));
    await pending;

    expect(controller.getState("microphone")).toBe("blocked");
  });

  it("a concurrent terminal transition (explicit stop) wins over a later-resolving abort: state stays ended, not reverted to not_requested", async () => {
    const { adapter, deferred, stopStream } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const pending = controller.requestSource("camera", PERMITTED);
    expect(controller.getState("camera")).toBe("requesting");

    // A concurrent terminal transition arrives before the in-flight
    // acquisition settles (e.g. the participant stops the source while
    // the permission prompt is still open).
    controller.stopSource("camera");
    expect(controller.getState("camera")).toBe("ended");

    // The in-flight acquisition now rejects with AbortError; this must
    // not overwrite the already-terminal "ended" state.
    deferred.camera[0].reject(new DOMException("simulated AbortError", "AbortError"));
    await pending;

    expect(controller.getState("camera")).toBe("ended");
    expect(stopStream).toHaveBeenCalledTimes(1);
  });

  it("a concurrent terminal transition also prevents a late-resolving success from being presented as active, and releases the orphaned stream", async () => {
    const { adapter, deferred, stopStream } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);
    const lateTrack = createFakeTrack();

    const pending = controller.requestSource("screen", PERMITTED);
    controller.stopSource("screen");
    expect(controller.getState("screen")).toBe("ended");

    deferred.screen[0].resolve(createFakeStream([lateTrack]));
    await pending;

    expect(controller.getState("screen")).toBe("ended");
    // Once for the explicit stop (no stream was active yet), once more
    // to release the orphaned late-arriving stream.
    expect(stopStream).toHaveBeenCalledTimes(2);
    expect(stopStream).toHaveBeenLastCalledWith(expect.objectContaining({ getTracks: expect.any(Function) }));
  });
});

describe("mediaCaptureController — revocation (concurrent blocked terminal transition)", () => {
  it("stops an active source's stream and transitions it to blocked, not ended", async () => {
    const { adapter, deferred, stopStream } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);
    const stream = createFakeStream();

    const pending = controller.requestSource("microphone", PERMITTED);
    deferred.microphone[0].resolve(stream);
    await pending;
    expect(controller.getState("microphone")).toBe("active");

    controller.revokeSource("microphone");

    expect(controller.getState("microphone")).toBe("blocked");
    expect(stopStream).toHaveBeenCalledWith(stream);
  });

  it("transitions a still in-flight (requesting) source straight to blocked", async () => {
    const { adapter } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    controller.requestSource("camera", PERMITTED);
    expect(controller.getState("camera")).toBe("requesting");

    controller.revokeSource("camera");

    expect(controller.getState("camera")).toBe("blocked");
  });

  it("is a no-op on a source already in a terminal state (not_requested)", () => {
    const { adapter, stopStream } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    controller.revokeSource("screen");

    expect(controller.getState("screen")).toBe("not_requested");
    expect(stopStream).toHaveBeenCalledTimes(1); // idempotent no-op call, nothing to stop
  });

  it("is idempotent when called repeatedly", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const pending = controller.requestSource("microphone", PERMITTED);
    deferred.microphone[0].resolve(createFakeStream());
    await pending;

    controller.revokeSource("microphone");
    expect(controller.getState("microphone")).toBe("blocked");

    expect(() => controller.revokeSource("microphone")).not.toThrow();
    expect(controller.getState("microphone")).toBe("blocked");
  });

  it("supersedes a later-resolving abort: state stays blocked, not reverted to not_requested", async () => {
    const { adapter, deferred } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    const pending = controller.requestSource("screen", PERMITTED);
    controller.revokeSource("screen");
    expect(controller.getState("screen")).toBe("blocked");

    deferred.screen[0].reject(new DOMException("simulated AbortError", "AbortError"));
    await pending;

    expect(controller.getState("screen")).toBe("blocked");
  });

  it("supersedes a late-resolving success: never presented as active, and the orphaned stream is released", async () => {
    const { adapter, deferred, stopStream } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);
    const lateTrack = createFakeTrack();

    const pending = controller.requestSource("camera", PERMITTED);
    controller.revokeSource("camera");
    expect(controller.getState("camera")).toBe("blocked");

    deferred.camera[0].resolve(createFakeStream([lateTrack]));
    await pending;

    expect(controller.getState("camera")).toBe("blocked");
    expect(stopStream).toHaveBeenCalledTimes(2); // once for the revoke, once for the orphaned late stream
  });
});

describe("mediaCaptureController — idempotent explicit stop", () => {
  it("stops an active source's stream and transitions it to ended", async () => {
    const { adapter, deferred, stopStream } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);
    const stream = createFakeStream();

    const pending = controller.requestSource("microphone", PERMITTED);
    deferred.microphone[0].resolve(stream);
    await pending;

    controller.stopSource("microphone");

    expect(controller.getState("microphone")).toBe("ended");
    expect(stopStream).toHaveBeenCalledWith(stream);
  });

  it("is a no-op when called again (idempotent) or when nothing was ever requested", () => {
    const { adapter } = createDeferredAdapter();
    const controller = createMediaCaptureController(adapter);

    expect(() => controller.stopSource("camera")).not.toThrow();
    expect(controller.getState("camera")).toBe("not_requested");

    expect(() => controller.stopSource("camera")).not.toThrow();
    expect(controller.getState("camera")).toBe("not_requested");
  });
});
