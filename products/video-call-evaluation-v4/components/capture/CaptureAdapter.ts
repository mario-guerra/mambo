/**
 * VERIFIED-FACTS — MAMBO-4752-10-CAPTURECORE (C9 browser capture adapter seam).
 *
 * Facts read from the pinned-base tree 63da85f before authoring this module
 * (see `docs/reports/MAMBO-4752-10-verified-facts.md`):
 *
 * - `products/video-call-evaluation-v4/package.json:13` maps `test` to
 *   `vitest run`; `package.json:14` maps `lint` to `eslint . --max-warnings=0
 *   && tsc --noEmit`; `package.json:23` and `:34` pin `@playwright/test` and
 *   `playwright` at `1.65.2`.
 * - `products/video-call-evaluation-v4/tsconfig.json:4` includes the DOM lib
 *   (`lib: ["dom", "dom.iterable", "esnext"]`) and `:5` enables `strict: true`.
 * - `products/video-call-evaluation-v4/vitest.config.ts:13` runs unit suites in
 *   the `node` environment and `:21-25` collects `lib/**\/*.test.{ts,tsx}`.
 * - `.lockedfiles:5-18` protects none of `components/capture/*` or
 *   `lib/capture/*`.
 *
 * This module is the single production boundary over the browser media API
 * surface (`navigator.mediaDevices`, `window` `pagehide`, monotonic `nowMs`).
 * `lib/capture/sourceManager.ts` reaches media acquisition, stream stopping,
 * track-ended observation, navigation cleanup, and the injected clock only
 * through the `MediaCaptureAdapter` interface declared here; it contains no
 * direct browser media API reference.
 *
 * Failure mapping (ticket Technical, browser adapter bullet):
 * - absent API (`mediaDevices`, `getUserMedia`, or `getDisplayMedia` missing)
 *   maps to `SOURCE_UNAVAILABLE` and never falls back to another acquisition
 *   method;
 * - `NotAllowedError` / `SecurityError` map to `SOURCE_PERMISSION_DENIED`
 *   (capture state `denied`);
 * - `NotFoundError` / `OverconstrainedError` / `NotReadableError` /
 *   `AbortError` map to `SOURCE_UNAVAILABLE` (capture state `unavailable`);
 * - every other failure maps to `SOURCE_BLOCKED` (capture state `blocked`,
 *   fail closed).
 *
 * No storage, persistence, logging, console output, network, provider
 * credential, or provider authority is used here; streams are handed back to
 * the caller transiently and never copied or retained by this adapter.
 */

/** A live track's readiness as exposed by the browser media API. */
export type MediaTrackReadyState = "live" | "ended";

/**
 * Minimal structural interface over a live `MediaStreamTrack`. A real
 * `MediaStreamTrack` satisfies it directly; deterministic tests substitute a
 * plain object recording `stop()` and `readyState`.
 */
export type MediaTrackLike = {
  readonly readyState: MediaTrackReadyState;
  stop(): void;
  addEventListener(type: "ended", listener: () => void): void;
  removeEventListener(type: "ended", listener: () => void): void;
};

/**
 * Minimal structural interface over a live `MediaStream`. A real
 * `MediaStream` satisfies it directly.
 */
export type MediaStreamLike = {
  getTracks(): readonly MediaTrackLike[];
};

/** Stable failure codes emitted by the browser media adapter seam. */
export const CAPTURE_ADAPTER_ERROR_CODES = Object.freeze([
  "SOURCE_PERMISSION_DENIED",
  "SOURCE_UNAVAILABLE",
  "SOURCE_BLOCKED",
] as const);

export type CaptureAdapterErrorCode =
  (typeof CAPTURE_ADAPTER_ERROR_CODES)[number];

/**
 * Typed adapter failure carrying one of the stable `CaptureAdapterErrorCode`
 * values. `sourceManager.ts` maps these to the per-source `SourceState` and
 * rejects `requestSource` with the matching capture error code.
 */
export class CaptureAdapterError extends Error {
  readonly code: CaptureAdapterErrorCode;

  constructor(code: CaptureAdapterErrorCode, message?: string) {
    super(message ?? `browser media adapter failure: ${code}`);
    this.name = "CaptureAdapterError";
    this.code = code;
  }
}

/** Type guard for `CaptureAdapterError`. */
export function isCaptureAdapterError(
  value: unknown,
): value is CaptureAdapterError {
  return value instanceof CaptureAdapterError;
}

/**
 * The injectable browser media adapter seam consumed by
 * `lib/capture/sourceManager.ts`.
 *
 * - `getMicrophoneStream` / `getCameraStream` / `getScreenStream` acquire one
 *   independent source's stream;
 * - `stopStream` synchronously stops every track of a stream;
 * - `attachTrackEnded` observes native track `ended` events and returns an
 *   idempotent detach function;
 * - `attachPageHide` observes navigation cleanup and returns an idempotent
 *   detach function;
 * - `nowMs` is the injected monotonic clock used for the 15,000 ms snapshot
 *   freshness bound and the 10,000 ms / 6-per-60 s visual sampling bounds.
 */
export type MediaCaptureAdapter = {
  getMicrophoneStream(): Promise<MediaStreamLike>;
  getCameraStream(): Promise<MediaStreamLike>;
  getScreenStream(): Promise<MediaStreamLike>;
  stopStream(stream: MediaStreamLike): void;
  attachTrackEnded(stream: MediaStreamLike, listener: () => void): () => void;
  attachPageHide(listener: () => void): () => void;
  nowMs(): number;
};

/** User-media constraints this adapter requests for microphone and camera. */
export type CaptureMediaConstraints = {
  readonly audio: boolean;
  readonly video: boolean;
};

/** Display-media constraints this adapter requests for screen capture. */
export type CaptureDisplayMediaConstraints = {
  readonly video: boolean;
  readonly audio: boolean;
};

/**
 * Structural view of the browser `MediaDevices` surface. Methods are optional
 * so an absent API is detected and mapped to `SOURCE_UNAVAILABLE` instead of
 * letting a missing function throw an unrelated error.
 */
export type BrowserMediaDevices = {
  getUserMedia?(
    constraints: CaptureMediaConstraints,
  ): Promise<MediaStreamLike>;
  getDisplayMedia?(
    constraints: CaptureDisplayMediaConstraints,
  ): Promise<MediaStreamLike>;
};

/** Structural view of the window surface used for navigation cleanup. */
export type BrowserPageHideTarget = {
  addEventListener(type: "pagehide", listener: () => void): void;
  removeEventListener(type: "pagehide", listener: () => void): void;
};

/** Optional injected environment for `BrowserCaptureAdapter`. */
export type BrowserCaptureAdapterOptions = {
  /** Explicit media-device surface; `null` simulates verified API absence. */
  readonly mediaDevices?: BrowserMediaDevices | null;
  /** Explicit page-hide target; `null` simulates an absent window. */
  readonly pageHideTarget?: BrowserPageHideTarget | null;
  /** Injected monotonic clock; production defaults to `performance.now()`. */
  readonly nowMs?: () => number;
};

const DENIED_ERROR_NAMES: ReadonlySet<string> = new Set([
  "NotAllowedError",
  "SecurityError",
]);

const UNAVAILABLE_ERROR_NAMES: ReadonlySet<string> = new Set([
  "NotFoundError",
  "OverconstrainedError",
  "NotReadableError",
  "AbortError",
]);

function readErrorName(error: unknown): string | undefined {
  if (typeof error !== "object" || error === null) {
    return undefined;
  }
  const name = (error as { readonly name?: unknown }).name;
  return typeof name === "string" ? name : undefined;
}

/**
 * Map an acquisition failure onto the stable adapter error code. Fail closed:
 * anything that is not one of the documented denied/unavailable error names
 * maps to `SOURCE_BLOCKED`.
 */
export function classifyBrowserMediaError(error: unknown): CaptureAdapterErrorCode {
  if (error instanceof CaptureAdapterError) {
    return error.code;
  }
  const name = readErrorName(error);
  if (name !== undefined && DENIED_ERROR_NAMES.has(name)) {
    return "SOURCE_PERMISSION_DENIED";
  }
  if (name !== undefined && UNAVAILABLE_ERROR_NAMES.has(name)) {
    return "SOURCE_UNAVAILABLE";
  }
  return "SOURCE_BLOCKED";
}

function toCaptureAdapterError(error: unknown): CaptureAdapterError {
  if (error instanceof CaptureAdapterError) {
    return error;
  }
  const code = classifyBrowserMediaError(error);
  const name = readErrorName(error);
  const detail = name === undefined ? "" : ` (${name})`;
  return new CaptureAdapterError(
    code,
    `browser media acquisition failed${detail}: ${code}`,
  );
}

function isStreamLike(value: unknown): value is MediaStreamLike {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  return typeof (value as { readonly getTracks?: unknown }).getTracks === "function";
}

function defaultNowMs(): number {
  if (
    typeof performance !== "undefined" &&
    typeof performance.now === "function"
  ) {
    return performance.now();
  }
  return Date.now();
}

/**
 * Production implementation of `MediaCaptureAdapter` over the browser media
 * API surface. No other product module invokes browser media acquisition.
 */
export class BrowserCaptureAdapter implements MediaCaptureAdapter {
  private readonly mediaDevicesOverride: BrowserMediaDevices | null | undefined;
  private readonly pageHideTargetOverride:
    | BrowserPageHideTarget
    | null
    | undefined;
  private readonly clock: () => number;

  constructor(options: BrowserCaptureAdapterOptions = {}) {
    this.mediaDevicesOverride = options.mediaDevices;
    this.pageHideTargetOverride = options.pageHideTarget;
    this.clock = options.nowMs ?? defaultNowMs;
  }

  private resolveMediaDevices(): BrowserMediaDevices | null {
    if (this.mediaDevicesOverride !== undefined) {
      return this.mediaDevicesOverride;
    }
    if (typeof navigator === "undefined") {
      return null;
    }
    const candidate = navigator.mediaDevices;
    if (candidate === undefined || candidate === null) {
      return null;
    }
    return candidate as unknown as BrowserMediaDevices;
  }

  private resolvePageHideTarget(): BrowserPageHideTarget | null {
    if (this.pageHideTargetOverride !== undefined) {
      return this.pageHideTargetOverride;
    }
    if (typeof window === "undefined") {
      return null;
    }
    if (
      typeof window.addEventListener !== "function" ||
      typeof window.removeEventListener !== "function"
    ) {
      return null;
    }
    return window as unknown as BrowserPageHideTarget;
  }

  private async requestUserMedia(
    constraints: CaptureMediaConstraints,
  ): Promise<MediaStreamLike> {
    const mediaDevices = this.resolveMediaDevices();
    if (
      mediaDevices === null ||
      typeof mediaDevices.getUserMedia !== "function"
    ) {
      throw new CaptureAdapterError(
        "SOURCE_UNAVAILABLE",
        "browser user-media API is unavailable",
      );
    }
    try {
      const stream = await mediaDevices.getUserMedia(constraints);
      if (!isStreamLike(stream)) {
        throw new CaptureAdapterError(
          "SOURCE_BLOCKED",
          "browser user-media API returned a malformed stream",
        );
      }
      return stream;
    } catch (error) {
      throw toCaptureAdapterError(error);
    }
  }

  private async requestDisplayMedia(
    constraints: CaptureDisplayMediaConstraints,
  ): Promise<MediaStreamLike> {
    const mediaDevices = this.resolveMediaDevices();
    if (
      mediaDevices === null ||
      typeof mediaDevices.getDisplayMedia !== "function"
    ) {
      // Never fall back to user media: screen acquisition is display-media
      // only, and an absent API fails closed as unavailable.
      throw new CaptureAdapterError(
        "SOURCE_UNAVAILABLE",
        "browser display-media API is unavailable",
      );
    }
    try {
      const stream = await mediaDevices.getDisplayMedia(constraints);
      if (!isStreamLike(stream)) {
        throw new CaptureAdapterError(
          "SOURCE_BLOCKED",
          "browser display-media API returned a malformed stream",
        );
      }
      return stream;
    } catch (error) {
      throw toCaptureAdapterError(error);
    }
  }

  getMicrophoneStream(): Promise<MediaStreamLike> {
    return this.requestUserMedia({ audio: true, video: false });
  }

  getCameraStream(): Promise<MediaStreamLike> {
    return this.requestUserMedia({ audio: false, video: true });
  }

  getScreenStream(): Promise<MediaStreamLike> {
    return this.requestDisplayMedia({ video: true, audio: false });
  }

  stopStream(stream: MediaStreamLike): void {
    if (!isStreamLike(stream)) {
      return;
    }
    for (const track of stream.getTracks()) {
      track.stop();
    }
  }

  attachTrackEnded(
    stream: MediaStreamLike,
    listener: () => void,
  ): () => void {
    const tracks = stream.getTracks();
    for (const track of tracks) {
      track.addEventListener("ended", listener);
    }
    let detached = false;
    return () => {
      if (detached) {
        return;
      }
      detached = true;
      for (const track of tracks) {
        track.removeEventListener("ended", listener);
      }
    };
  }

  attachPageHide(listener: () => void): () => void {
    const target = this.resolvePageHideTarget();
    if (target === null) {
      return () => {};
    }
    target.addEventListener("pagehide", listener);
    let detached = false;
    return () => {
      if (detached) {
        return;
      }
      detached = true;
      target.removeEventListener("pagehide", listener);
    };
  }

  nowMs(): number {
    return this.clock();
  }
}
