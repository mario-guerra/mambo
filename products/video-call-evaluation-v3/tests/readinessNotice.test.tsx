// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { ReadinessNotice } from "@/app/components/ReadinessNotice";
import { READINESS_SCHEMA_VERSION } from "@/src/readiness";
import type { ReadinessStatus } from "@/src/readiness";

afterEach(() => {
  cleanup();
});

const READY_DATA: ReadinessStatus = {
  state: "ready",
  supported: true,
  fresh: true,
  capturePermitted: true,
  reasons: [],
  checkedAt: "2026-01-01T00:00:30.000Z",
  expiresAt: "2026-01-01T00:05:00.000Z",
};

/**
 * Renders the real `ReadinessNotice` component (not a copy or a
 * reimplementation) directly against constructed envelopes, through its
 * actual public render seam, proving the component itself — not just the
 * page that happens to wrap it today — respects the supported schema
 * version and never derives eligibility independently of
 * `data.capturePermitted`.
 */
describe("ReadinessNotice — schema-version handling", () => {
  it("renders the ready state when the envelope carries the supported schema version and a fully permitted decision", () => {
    render(<ReadinessNotice response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: READY_DATA }} />);

    expect(screen.getByText(/Ready/i)).toBeTruthy();
    expect(screen.getByText(/provider verification is confirmed/i)).toBeTruthy();
  });

  it("does not contradict a capturePermitted=true decision by claiming interview/capture capability is disabled", () => {
    render(<ReadinessNotice response={{ schemaVersion: READINESS_SCHEMA_VERSION, data: READY_DATA }} />);

    const body = document.body.textContent ?? "";
    expect(body).not.toMatch(/cannot start an interview/i);
    expect(body).not.toMatch(/no microphone, camera, screen\s*share, or session capability is enabled/i);
  });

  it("renders a blocked notice, not the ready state, when the envelope's schema version is unsupported, even though data reports capturePermitted=true", () => {
    render(
      <ReadinessNotice
        response={{ schemaVersion: "rehearsal-v3.v2-unreleased", data: READY_DATA }}
      />,
    );

    expect(screen.getByText(/Blocked/i)).toBeTruthy();
    expect(screen.queryByText(/provider verification is confirmed/i)).toBeNull();
  });

  it("does not render any field of data (reasons, checkedAt) when the schema version is unsupported", () => {
    render(
      <ReadinessNotice
        response={{ schemaVersion: "rehearsal-v3.v2-unreleased", data: READY_DATA }}
      />,
    );

    expect(screen.queryByTestId("readiness-reasons")).toBeNull();
    expect(screen.queryByTestId("readiness-checked-at")).toBeNull();
  });

  it("renders the server-provided blocked reasons verbatim for a supported-version blocked envelope, without deriving permission locally", () => {
    render(
      <ReadinessNotice
        response={{
          schemaVersion: READINESS_SCHEMA_VERSION,
          data: {
            state: "blocked",
            supported: false,
            fresh: false,
            capturePermitted: false,
            reasons: ["live_provider_facts_absent"],
            checkedAt: "2026-01-01T00:00:00.000Z",
          },
        }}
      />,
    );

    expect(screen.getByText(/Blocked/i)).toBeTruthy();
    expect(screen.getByTestId("readiness-reasons").textContent).toContain("live_provider_facts_absent");
  });
});
