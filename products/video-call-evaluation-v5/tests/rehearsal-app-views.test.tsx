import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  COMPLETED_REPORT_FIXTURE,
  READINESS_BLOCKED_FIXTURE,
  READINESS_SUPPORTED_FIXTURE,
  SESSION_BOUNDS_FIXTURE,
  SNAPSHOT_RESPONSE_FIXTURE,
} from "../lib/contracts/fixtures";
import type { RehearsalControllerState } from "../lib/integration/rehearsal-controller";

const hoisted = vi.hoisted(() => ({
  binding: null as unknown,
}));

vi.mock("../lib/integration/use-rehearsal-app", () => ({
  useRehearsalApp: () => hoisted.binding,
}));

import { RehearsalApp } from "../components/RehearsalApp";

function mockController() {
  return {
    setTopic: vi.fn(),
    setPreset: vi.fn(),
    setDuration: vi.fn(),
    setSpendCap: vi.fn(),
    setSourceSelection: vi.fn(),
    recheckReadiness: vi.fn(),
    startSession: vi.fn(async () => undefined),
    handleNextAction: vi.fn(),
    endSession: vi.fn(async () => undefined),
    requestEvaluation: vi.fn(async () => undefined),
  };
}

function baseState(
  overrides: Partial<RehearsalControllerState> = {},
): RehearsalControllerState {
  return {
    screen: "setup",
    topic: "A rehearsal topic",
    preset: "",
    durationMinutes: 10,
    spendCapDollars: 3,
    sourceSelections: { microphone: true, camera: false, screen: false },
    sourceStates: {
      microphone: "not_requested",
      camera: "not_requested",
      screen: "not_requested",
    },
    readiness: READINESS_BLOCKED_FIXTURE,
    readinessPending: false,
    startPending: false,
    commandPending: false,
    snapshotPending: false,
    reportPending: false,
    recoveryPending: false,
    session: null,
    surface: null,
    report: null,
    evidence: [],
    reportStatus: "idle",
    pendingMessage: null,
    errorMessage: null,
    ...overrides,
  };
}

function setBinding(state: RehearsalControllerState, controller = mockController()) {
  hoisted.binding = { state, controller };
  return controller;
}

beforeEach(() => {
  hoisted.binding = null;
});

describe("RehearsalApp view mapping", () => {
  it("renders pending and error status lines during setup without duplicating the blocked notice", () => {
    setBinding(
      baseState({
        readiness: READINESS_SUPPORTED_FIXTURE,
        pendingMessage: "Checking server readiness…",
        errorMessage: "The server could not be reached. No success is implied.",
      }),
    );
    const html = renderToStaticMarkup(createElement(RehearsalApp));
    expect(html).toContain('data-pending="true"');
    expect(html).toContain("Checking server readiness…");
    expect(html).toContain('data-error="true"');
    expect(html).toContain(
      "The server could not be reached. No success is implied.",
    );
    expect(html).not.toContain("provider_blocked");
  });

  it("maps authoritative session snapshot data into InterviewView and gates the end action", () => {
    setBinding(
      baseState({
        screen: "interview",
        readiness: READINESS_SUPPORTED_FIXTURE,
        session: {
          sessionId: "session-fixture-1",
          capability: "capability-fixture-1",
          authorizationGeneration: 2,
          bounds: SESSION_BOUNDS_FIXTURE,
          spendCapDollars: 3,
          sourceSelections: { microphone: true, camera: false, screen: false },
          phase: "active",
          snapshot: {
            ...SNAPSHOT_RESPONSE_FIXTURE,
            phase: "active",
            elapsedSecondsServer: 30,
            trustedAccruedCents: 20,
            attributableInFlightCents: 10,
            connectionStateHint: "connected",
          },
        },
      }),
    );
    const html = renderToStaticMarkup(createElement(RehearsalApp));
    expect(html).toContain("Active rehearsal");
    expect(html).toContain('data-phase="active"');
    expect(html).toContain('data-readout="elapsed">00:30<');
    expect(html).toContain('data-readout="trusted-spend">$0.20<');
    expect(html).toContain('data-readout="in-flight-spend">$0.10<');
    expect(html).toContain('data-connection-state="connected"');
    expect(html).not.toMatch(
      /<button[^>]*data-action="end-session"[^>]*\sdisabled=""/,
    );
    expect(html).not.toContain('data-action="request-evaluation"');
  });

  it("exposes evaluation only for a settled session and disables mutation once capability is gone", () => {
    setBinding(
      baseState({
        screen: "interview",
        readiness: READINESS_SUPPORTED_FIXTURE,
        session: {
          sessionId: "session-fixture-1",
          capability: "capability-fixture-2",
          authorizationGeneration: 2,
          bounds: SESSION_BOUNDS_FIXTURE,
          spendCapDollars: 3,
          sourceSelections: { microphone: true, camera: false, screen: false },
          phase: "settled",
          snapshot: {
            ...SNAPSHOT_RESPONSE_FIXTURE,
            phase: "settled",
            settlementState: "settled",
          },
        },
      }),
    );
    const html = renderToStaticMarkup(createElement(RehearsalApp));
    expect(html).toContain('data-action="request-evaluation"');
    expect(html).toContain("Request evaluation");
    expect(html).toMatch(
      /<button[^>]*data-action="end-session"[^>]*\sdisabled=""/,
    );

    setBinding(
      baseState({
        screen: "interview",
        session: {
          sessionId: "session-fixture-1",
          capability: null,
          authorizationGeneration: 2,
          bounds: SESSION_BOUNDS_FIXTURE,
          spendCapDollars: 3,
          sourceSelections: { microphone: true, camera: false, screen: false },
          phase: "active",
          snapshot: null,
        },
      }),
    );
    const noCapability = renderToStaticMarkup(createElement(RehearsalApp));
    expect(noCapability).toMatch(
      /<button[^>]*data-action="end-session"[^>]*\sdisabled=""/,
    );
    expect(noCapability).toContain("Authoritative phase:");
  });

  it("renders truthful expired state surfaces with only their supplied actions", () => {
    setBinding(
      baseState({
        screen: "state",
        session: {
          sessionId: "session-fixture-1",
          capability: null,
          authorizationGeneration: 2,
          bounds: SESSION_BOUNDS_FIXTURE,
          spendCapDollars: 3,
          sourceSelections: { microphone: true, camera: false, screen: false },
          phase: "expired",
          snapshot: null,
        },
        surface: {
          surface: "expired",
          title: "Report expired",
          message: "The report has expired and cannot be recovered.",
          nextActions: ["return_to_setup"],
        },
        reportStatus: "expired",
      }),
    );
    const html = renderToStaticMarkup(createElement(RehearsalApp));
    expect(html).toContain('data-state="expired"');
    expect(html).toContain('role="alert"');
    expect(html).toContain("Report expired");
    expect(html).toContain("Return to setup");
    expect(html).not.toContain('data-next-action="retry_evaluation"');
    expect(html).not.toContain("provider_blocked");
  });

  it("renders ReportView only when a report exists and passes no fabricated evidence", () => {
    setBinding(
      baseState({
        screen: "report",
        session: {
          sessionId: "session-fixture-1",
          capability: "capability-fixture-2",
          authorizationGeneration: 2,
          bounds: SESSION_BOUNDS_FIXTURE,
          spendCapDollars: 3,
          sourceSelections: { microphone: true, camera: false, screen: false },
          phase: "report_ready",
          snapshot: null,
        },
        report: COMPLETED_REPORT_FIXTURE,
        evidence: [],
        reportStatus: "ready",
      }),
    );
    const html = renderToStaticMarkup(createElement(RehearsalApp));
    expect(html).toContain("Interview rehearsal report");
    expect(html).toContain(COMPLETED_REPORT_FIXTURE.rehearsalOnlyDisclaimer);
    expect(html).toContain(COMPLETED_REPORT_FIXTURE.fairnessBoundary);
    expect(html).toContain("No evidence records were supplied.");
    expect(html).not.toContain("href=\"#evidence-");
  });
});
