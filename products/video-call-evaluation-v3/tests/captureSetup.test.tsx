// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { act, cleanup, render, screen, fireEvent } from "@testing-library/react";
import { CaptureSetup } from "@/app/components/CaptureSetup";
import { READINESS_SCHEMA_VERSION } from "@/src/readiness";
import type { ReadinessStatus } from "@/src/readiness";

afterEach(() => {
  cleanup();
});

/**
 * `CaptureSetup` evaluates readiness against the real system clock (no
 * clock-injection seam is exposed through its public props), so this
 * fixture's `checkedAt`/`expiresAt` are derived from the actual time the
 * test runs rather than a hardcoded past instant: `evaluateRuntimeReadiness`
 * (MAMBO-69249-03-01 remediation) now fails closed once `expiresAt` has
 * passed relative to the evaluating clock, so a fixed past timestamp
 * would eventually (and did, once wall-clock time passed it) make this
 * "ready" fixture spuriously look expired/blocked.
 */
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

const BLOCKED: ReadinessStatus = {
  state: "blocked",
  supported: false,
  fresh: false,
  capturePermitted: false,
  reasons: ["live_provider_facts_absent"],
  checkedAt: "2026-01-01T00:00:00.000Z",
};

const DISCLOSURE_TEST_IDS = [
  "disclosure-microphone",
  "disclosure-camera",
  "disclosure-screen-share",
  "disclosure-provider-destination",
  "disclosure-retention",
  "disclosure-provider-data-control",
];

describe("CaptureSetup — disclosure rendering", () => {
  it("renders all six required disclosures regardless of readiness state", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: BLOCKED }} />);
    for (const testId of DISCLOSURE_TEST_IDS) {
      expect(screen.getByTestId(testId)).toBeTruthy();
    }
  });

  it("each disclosure has non-empty, visible text content", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: BLOCKED }} />);
    for (const testId of DISCLOSURE_TEST_IDS) {
      expect(screen.getByTestId(testId).textContent?.trim().length ?? 0).toBeGreaterThan(10);
    }
  });

  it("discloses microphone, camera, and screen sharing by name", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: BLOCKED }} />);
    expect(screen.getByTestId("disclosure-microphone").textContent).toMatch(/microphone/i);
    expect(screen.getByTestId("disclosure-camera").textContent).toMatch(/camera/i);
    expect(screen.getByTestId("disclosure-screen-share").textContent).toMatch(/screen/i);
  });

  it("discloses the provider destination, application retention, and provider data-control posture separately", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: BLOCKED }} />);
    expect(screen.getByTestId("disclosure-provider-destination").textContent).toMatch(/provider/i);
    expect(screen.getByTestId("disclosure-retention").textContent).toMatch(/retain|retention/i);
    expect(screen.getByTestId("disclosure-provider-data-control").textContent).toMatch(
      /data.control|zero data retention|no.training/i,
    );
  });
});

describe("CaptureSetup — disclosure-before-controls ordering", () => {
  it("places every disclosure element before the source-selection controls in document order", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: READY }} />);
    const disclosures = screen.getByTestId("capture-setup-disclosures");
    const controls = screen.getByTestId("capture-source-controls");
    // Node.DOCUMENT_POSITION_FOLLOWING (4): `controls` follows `disclosures`.
    expect(disclosures.compareDocumentPosition(controls) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});

describe("CaptureSetup — ready-state enablement", () => {
  it("mounts enabled camera and screen-sharing controls when the decision is coherently capturePermitted=true", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: READY }} />);
    const camera = screen.getByRole("checkbox", { name: /include camera/i }) as HTMLInputElement;
    const screenShare = screen.getByRole("checkbox", { name: /include screen sharing/i }) as HTMLInputElement;
    expect(camera.disabled).toBe(false);
    expect(screenShare.disabled).toBe(false);
  });

  it("does not render the blocked/unavailable notice when capture is permitted", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: READY }} />);
    expect(screen.queryByTestId("capture-setup-blocked")).toBeNull();
  });

  it("lets the participant toggle camera/screen selection without representing the source as active", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: READY }} />);
    const camera = screen.getByRole("checkbox", { name: /include camera/i }) as HTMLInputElement;
    fireEvent.click(camera);
    expect(camera.checked).toBe(true);

    const body = document.body.textContent ?? "";
    expect(body).not.toMatch(/camera is active/i);
    expect(body).not.toMatch(/camera on\b/i);
    expect(body).not.toMatch(/now (live|streaming|recording)/i);
  });

  it("never calls a browser persistence API when rendering or toggling selections", () => {
    const localSetItem = vi.spyOn(window.localStorage, "setItem");
    const sessionSetItem = vi.spyOn(window.sessionStorage, "setItem");

    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: READY }} />);
    const camera = screen.getByRole("checkbox", { name: /include camera/i });
    fireEvent.click(camera);
    const screenShare = screen.getByRole("checkbox", { name: /include screen sharing/i });
    fireEvent.click(screenShare);

    expect(localSetItem).not.toHaveBeenCalled();
    expect(sessionSetItem).not.toHaveBeenCalled();

    localSetItem.mockRestore();
    sessionSetItem.mockRestore();
  });
});

describe("CaptureSetup — blocked/malformed readiness disablement", () => {
  it("renders no capture-source control and a blocked notice for the canonical fail-closed decision", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: BLOCKED }} />);
    expect(screen.queryByTestId("capture-source-controls")).toBeNull();
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
  });

  it("renders no capture-source control for an unsupported schema version, even though data reports capturePermitted=true", () => {
    render(<CaptureSetup response={{ schemaVersion: "rehearsal-v3.v2-unreleased", data: READY }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
  });

  it("renders no capture-source control when data is missing entirely", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: undefined }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("renders no capture-source control when data is null", () => {
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: null }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("renders no capture-source control when capturePermitted is omitted entirely", () => {
    const { capturePermitted: _omit, ...rest } = READY;
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: rest }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("renders no capture-source control for a stale decision (reasons present, capturePermitted=false)", () => {
    const stale: ReadinessStatus = {
      state: "blocked",
      supported: true,
      fresh: false,
      capturePermitted: false,
      reasons: ["stale"],
      checkedAt: "2026-01-01T00:00:00.000Z",
      expiresAt: "2026-01-01T00:05:00.000Z",
    };
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: stale }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("renders no capture-source control for an unsupported-contract decision, even if capturePermitted/state/fresh/reasons look ready (contradictory payload)", () => {
    const contradictory = { ...READY, supported: false };
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: contradictory }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("renders no capture-source control for a shape-valid state=blocked payload with a contradictory capturePermitted=true", () => {
    const contradictory = { ...BLOCKED, capturePermitted: true };
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: contradictory }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("renders no capture-source control when reasons is a malformed non-array value", () => {
    const malformed = { ...BLOCKED, reasons: "live_provider_facts_absent" };
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: malformed }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
  });

  it("renders no capture-source control for a structurally/coherently ready decision whose expiresAt has already passed", () => {
    const expired: ReadinessStatus = {
      ...READY,
      checkedAt: new Date(NOW_MS - 10 * 60 * 1000).toISOString(),
      expiresAt: new Date(NOW_MS - 60 * 1000).toISOString(),
    };
    render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: expired }} />);
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
  });

  /**
   * MAMBO-69249-03-01 remediation
   * (`readiness-expiry-does-not-revoke-rendered-controls`): a decision
   * that was coherently `capturePermitted: true` *at mount time* must
   * not stay permitted forever just because this component never
   * receives a new `response` prop. `evaluateRuntimeReadiness` already
   * demotes a *newly evaluated* envelope to `"blocked"` once its
   * `expiresAt` has passed relative to the real clock, but a control
   * mounted while permitted was previously never revisited once that
   * same instant was reached: this test uses a short, real-clock
   * `expiresAt` and fake timers to advance past it without ever
   * re-rendering with a new prop, proving the component itself revokes
   * the already-mounted controls when the decision goes stale.
   */
  it("revokes already-mounted capture controls once the permitted decision's expiresAt is reached, with no new response prop", () => {
    vi.useFakeTimers();
    try {
      const mountMs = Date.now();
      const expiresInMs = 2000;
      const shortLived: ReadinessStatus = {
        ...READY,
        checkedAt: new Date(mountMs).toISOString(),
        expiresAt: new Date(mountMs + expiresInMs).toISOString(),
      };
      render(<CaptureSetup response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: shortLived }} />);

      expect(screen.getByRole("checkbox", { name: /include camera/i })).toBeTruthy();
      expect(screen.queryByTestId("capture-setup-blocked")).toBeNull();

      act(() => {
        vi.advanceTimersByTime(expiresInMs + 1);
      });

      expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
      expect(screen.getByTestId("capture-setup-blocked")).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });
});
