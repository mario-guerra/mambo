/**
 * C1 presentational view suite (MAMBO-57569-04-C1PRESENTATION).
 *
 * Every test renders the production component through its public props seam
 * with canonical fixtures from `lib/contracts/fixtures.ts`. The suite covers
 * readiness gating, semantic rose/amber surfaces, accessible roles and live
 * regions, tabular-nums dollar/clock readouts, per-source badges, the single
 * `provider_blocked` renderer, prop/callback forwarding, report item kinds,
 * and in-page evidence anchors.
 */

import { readFile, readdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createElement, isValidElement } from "react";
import type { ReactElement, ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

import {
  API_FAILURE_CAP_READINESS_FIXTURE,
  COMPLETED_REPORT_FIXTURE,
  EVIDENCE_FIXTURES,
  READINESS_BLOCKED_FIXTURE,
  READINESS_SUPPORTED_FIXTURE,
  SESSION_BOUNDS_FIXTURE,
  SESSION_CREATION_REQUEST_FIXTURE,
  SNAPSHOT_RESPONSE_FIXTURE,
  SOURCE_SELECTIONS_FIXTURE,
} from "../lib/contracts/fixtures";
import {
  DEFAULT_DURATION_MINUTES,
  DEFAULT_SPEND_CAP_DOLLARS,
  NEXT_ACTIONS,
  REPORT_ITEM_KINDS,
  SOURCE_KINDS,
  SOURCE_STATES,
  SUPPORTED_DURATION_MINUTES,
  SUPPORTED_SPEND_CAP_DOLLARS,
} from "../lib/contracts";
import type { NextAction, ReportRecord, SourceState } from "../lib/contracts";
import HomePage from "../app/page";
import { SetupView } from "../components/setup/SetupView";
import type { SetupViewProps } from "../components/setup/SetupView";
import { InterviewView } from "../components/interview/InterviewView";
import type { InterviewViewProps } from "../components/interview/InterviewView";
import {
  AMBER_STATE_SURFACES,
  ROSE_STATE_SURFACES,
  StateView,
} from "../components/states";
import type { StateSurface } from "../components/states";
import { ReportView } from "../components/report/ReportView";
import type { ReportViewProps } from "../components/report/ReportView";

const PRODUCT_ROOT = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "..",
);
const COMPONENTS_ROOT = path.join(PRODUCT_ROOT, "components");

type HostElement = ReactElement<Record<string, unknown>>;

/**
 * Expands the element tree returned by calling the pure presentational
 * components as plain functions (no hooks) so node-environment tests can
 * inspect host props and invoke supplied callbacks.
 */
function flattenElements(node: ReactNode): ReactElement[] {
  if (Array.isArray(node)) {
    return node.flatMap((child) => flattenElements(child));
  }
  if (!isValidElement(node)) {
    return [];
  }
  const element = node as HostElement;
  if (typeof element.type === "function") {
    const render = element.type as (
      props: Record<string, unknown>,
    ) => ReactNode;
    return flattenElements(render(element.props));
  }
  const children = element.props.children as ReactNode;
  return [element, ...flattenElements(children)];
}

function findHostElements(
  root: ReactNode,
  predicate: (element: HostElement) => boolean,
): HostElement[] {
  return flattenElements(root).filter(
    (element) =>
      typeof element.type === "string" &&
      predicate(element as HostElement),
  ) as HostElement[];
}

function propOf<T>(element: HostElement, name: string): T {
  return element.props[name] as T;
}

function hasAttr(element: HostElement, name: string, value?: string): boolean {
  const actual = element.props[name];
  return value === undefined ? actual !== undefined : actual === value;
}

function findHostElementsByAttr(
  root: ReactNode,
  attribute: string,
  value?: string,
): HostElement[] {
  return findHostElements(root, (element) =>
    hasAttr(element, attribute, value),
  );
}

function setupProps(overrides: Partial<SetupViewProps> = {}): SetupViewProps {
  return {
    topic: SESSION_CREATION_REQUEST_FIXTURE.topic,
    preset: SESSION_CREATION_REQUEST_FIXTURE.preset,
    durationMinutes: SESSION_CREATION_REQUEST_FIXTURE.durationMinutes,
    spendCapDollars: SESSION_CREATION_REQUEST_FIXTURE.spendCapDollars,
    sourceSelections: { ...SOURCE_SELECTIONS_FIXTURE },
    sourceStates: {
      microphone: "active",
      camera: "active",
      screen: "not_requested",
    },
    readiness: READINESS_SUPPORTED_FIXTURE,
    ...overrides,
  };
}

function interviewProps(
  overrides: Partial<InterviewViewProps> = {},
): InterviewViewProps {
  return {
    phase: SNAPSHOT_RESPONSE_FIXTURE.phase,
    bounds: SESSION_BOUNDS_FIXTURE,
    elapsedSeconds: SNAPSHOT_RESPONSE_FIXTURE.elapsedSecondsServer,
    trustedAccruedCents: SNAPSHOT_RESPONSE_FIXTURE.trustedAccruedCents,
    attributableInFlightCents:
      SNAPSHOT_RESPONSE_FIXTURE.attributableInFlightCents,
    warningReason: SNAPSHOT_RESPONSE_FIXTURE.warningReason,
    limitState: SNAPSHOT_RESPONSE_FIXTURE.limitState,
    connectionState: SNAPSHOT_RESPONSE_FIXTURE.connectionStateHint,
    sourceStates: {
      microphone: "active",
      camera: "active",
      screen: "not_requested",
    },
    ...overrides,
  };
}

function reportProps(overrides: Partial<ReportViewProps> = {}): ReportViewProps {
  return {
    report: COMPLETED_REPORT_FIXTURE,
    evidence: EVIDENCE_FIXTURES,
    ...overrides,
  };
}

async function listComponentFiles(dir: string): Promise<string[]> {
  const entries = await readdir(dir, { withFileTypes: true });
  const nested = await Promise.all(
    entries.map(async (entry) => {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        return listComponentFiles(full);
      }
      return /\.(ts|tsx)$/.test(entry.name) ? [full] : [];
    }),
  );
  return nested.flat();
}

function stripComments(source: string): string {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/^\s*\/\/.*$/gm, "");
}

describe("SetupView", () => {
  it("renders topic and preset fields from the fixture request props", () => {
    const html = renderToStaticMarkup(<SetupView {...setupProps()} />);
    expect(html).toContain('id="setup-topic"');
    expect(html).toContain('name="topic"');
    expect(html).toContain(
      `value="${SESSION_CREATION_REQUEST_FIXTURE.topic}"`,
    );
    expect(html).toContain(
      `value="${SESSION_CREATION_REQUEST_FIXTURE.preset}"`,
    );
    expect(html).toContain(">Topic<");
    expect(html).toContain(">Interview preset (optional)<");
  });

  it("renders native duration and spend-cap radios for every supported value", () => {
    const tree = <SetupView {...setupProps()} />;
    const html = renderToStaticMarkup(tree);

    const durationRadios = findHostElements(
      tree,
      (element) =>
        element.type === "input" &&
        propOf<unknown>(element, "type") === "radio" &&
        propOf<unknown>(element, "name") === "duration-minutes",
    );
    expect(
      durationRadios.map((radio) => propOf<number>(radio, "value")),
    ).toEqual([...SUPPORTED_DURATION_MINUTES]);
    expect(
      durationRadios
        .filter((radio) => propOf<boolean>(radio, "checked"))
        .map((radio) => propOf<number>(radio, "value")),
    ).toEqual([SESSION_CREATION_REQUEST_FIXTURE.durationMinutes]);

    const spendRadios = findHostElements(
      tree,
      (element) =>
        element.type === "input" &&
        propOf<unknown>(element, "type") === "radio" &&
        propOf<unknown>(element, "name") === "spend-cap-dollars",
    );
    expect(spendRadios.map((radio) => propOf<number>(radio, "value"))).toEqual(
      [...SUPPORTED_SPEND_CAP_DOLLARS],
    );
    expect(
      spendRadios
        .filter((radio) => propOf<boolean>(radio, "checked"))
        .map((radio) => propOf<number>(radio, "value")),
    ).toEqual([SESSION_CREATION_REQUEST_FIXTURE.spendCapDollars]);

    for (const minutes of SUPPORTED_DURATION_MINUTES) {
      expect(html).toContain(`>${minutes} minutes<`);
    }
    for (const dollars of SUPPORTED_SPEND_CAP_DOLLARS) {
      expect(html).toContain(`>$${dollars}<`);
    }
  });

  it("renders the disclosure callout before capture controls with every required disclosure", () => {
    const html = renderToStaticMarkup(<SetupView {...setupProps()} />);
    const disclosureIndex = html.indexOf("Capture and retention disclosure");
    const captureSourcesIndex = html.indexOf("Capture sources");
    const firstEnableIndex = html.indexOf('data-enable-source="microphone"');
    const startIndex = html.indexOf('data-action="start-rehearsal"');

    expect(disclosureIndex).toBeGreaterThanOrEqual(0);
    expect(disclosureIndex).toBeLessThan(captureSourcesIndex);
    expect(disclosureIndex).toBeLessThan(firstEnableIndex);
    expect(disclosureIndex).toBeLessThan(startIndex);
    expect(html).toContain("bg-slate-50");
    expect(html).toContain("border-slate-200");
    expect(html).toContain("Microphone capture is required");
    expect(html).toContain("Camera and screen capture");
    expect(html).toContain("independently optional");
    expect(html).toContain("Provider destination");
    expect(html).toContain("server-owned provider transport");
    expect(html).toContain("Transient processing");
    expect(html).toContain("never persisted");
    expect(html).toContain("Application retention");
    expect(html).toContain("24 hours");
    expect(html).toContain("90 days");
    expect(html).toContain("Provider data-control posture");
    expect(html).toContain("stays disabled");
  });

  it("enables capture controls when readiness permits capture", () => {
    const tree = <SetupView {...setupProps()} />;
    const enableButtons = findHostElementsByAttr(tree, "data-enable-source");
    expect(enableButtons).toHaveLength(SOURCE_KINDS.length);
    for (const button of enableButtons) {
      expect(propOf<boolean>(button, "disabled")).toBe(false);
    }
    const start = findHostElementsByAttr(
      tree,
      "data-action",
      "start-rehearsal",
    )[0];
    expect(propOf<boolean>(start, "disabled")).toBe(false);
    expect(
      propOf<boolean>(
        findHostElementsByAttr(tree, "data-source-selection", "camera")[0],
        "disabled",
      ),
    ).toBe(false);
    expect(
      propOf<boolean>(
        findHostElementsByAttr(tree, "data-source-selection", "screen")[0],
        "disabled",
      ),
    ).toBe(false);
  });

  it("disables every capture control and renders exactly one blocked-provider notice when readiness blocks capture", () => {
    const tree = (
      <SetupView
        {...setupProps({
          readiness: READINESS_BLOCKED_FIXTURE,
          nextActions: API_FAILURE_CAP_READINESS_FIXTURE.error.nextActions,
        })}
      />
    );
    const html = renderToStaticMarkup(tree);

    expect((html.match(/provider_blocked/g) ?? []).length).toBe(1);
    expect(html).toContain('role="alert"');
    expect(html).toContain('aria-live="assertive"');
    expect(html).toContain("bg-rose-50");
    expect(html).toContain("border-rose-200");
    expect(html).toContain(READINESS_BLOCKED_FIXTURE.reason);

    const enableButtons = findHostElementsByAttr(tree, "data-enable-source");
    expect(enableButtons).toHaveLength(SOURCE_KINDS.length);
    for (const button of enableButtons) {
      expect(propOf<boolean>(button, "disabled")).toBe(true);
    }
    expect(html).toMatch(
      /<button[^>]*data-enable-source="microphone"[^>]*disabled/,
    );
    const start = findHostElementsByAttr(
      tree,
      "data-action",
      "start-rehearsal",
    )[0];
    expect(propOf<boolean>(start, "disabled")).toBe(true);
    expect(
      propOf<boolean>(
        findHostElementsByAttr(tree, "data-source-selection", "camera")[0],
        "disabled",
      ),
    ).toBe(true);
    expect(
      propOf<boolean>(
        findHostElementsByAttr(tree, "data-source-selection", "screen")[0],
        "disabled",
      ),
    ).toBe(true);
    // Recheck stays available so a blocked participant can recover.
    const recheck = findHostElementsByAttr(
      tree,
      "data-action",
      "recheck-readiness",
    )[0];
    expect(propOf<boolean | undefined>(recheck, "disabled")).not.toBe(true);
  });

  it("renders responsive per-source cards with badges reflecting each supplied SourceState", () => {
    const props = setupProps({
      sourceStates: {
        microphone: "active",
        camera: "denied",
        screen: "unavailable",
      },
    });
    const html = renderToStaticMarkup(<SetupView {...props} />);
    expect(html).toContain("grid gap-4 sm:grid-cols-3");
    expect(html).toContain('data-source-card="microphone"');
    expect(html).toContain('data-source-card="camera"');
    expect(html).toContain('data-source-card="screen"');
    expect(html).toContain('data-source-state="active"');
    expect(html).toContain('data-source-state="denied"');
    expect(html).toContain('data-source-state="unavailable"');
    expect(html).toContain("Microphone: Active");
    expect(html).toContain("Camera: Denied");
    expect(html).toContain("Screen: Unavailable");
  });

  it("maps every SourceState to a truthful badge label and tone in SetupView", () => {
    const expectedLabels: Record<SourceState, string> = {
      not_requested: "Not requested",
      requesting: "Requesting",
      active: "Active",
      denied: "Denied",
      ended: "Ended",
      unavailable: "Unavailable",
      blocked: "Blocked",
    };
    for (const state of SOURCE_STATES) {
      const html = renderToStaticMarkup(
        <SetupView
          {...setupProps({
            sourceStates: {
              microphone: state,
              camera: "not_requested",
              screen: "not_requested",
            },
          })}
        />,
      );
      expect(html).toContain(`data-source-state="${state}"`);
      expect(html).toContain(`Microphone: ${expectedLabels[state]}`);
      if (state !== "active") {
        expect(html).not.toContain("Microphone: Active");
      }
    }
  });

  it("renders only the supplied NextAction values in the blocked-provider notice", () => {
    const supplied: NextAction[] = ["recheck_readiness", "return_to_setup"];
    const tree = (
      <SetupView
        {...setupProps({
          readiness: READINESS_BLOCKED_FIXTURE,
          nextActions: supplied,
        })}
      />
    );
    const actionButtons = findHostElementsByAttr(tree, "data-next-action");
    expect(
      actionButtons.map((button) => propOf<string>(button, "data-next-action")),
    ).toEqual(supplied);
    const html = renderToStaticMarkup(tree);
    expect(html).toContain("Recheck readiness");
    expect(html).toContain("Return to setup");
    expect(html).not.toContain("Recover session");
    expect(html).not.toContain("Retry evaluation");

    const emptyTree = (
      <SetupView
        {...setupProps({
          readiness: READINESS_BLOCKED_FIXTURE,
          nextActions: [],
        })}
      />
    );
    expect(findHostElementsByAttr(emptyTree, "data-next-action")).toHaveLength(0);

    const noneTree = (
      <SetupView
        {...setupProps({
          readiness: READINESS_BLOCKED_FIXTURE,
          nextActions: ["none"],
        })}
      />
    );
    expect(findHostElementsByAttr(noneTree, "data-next-action")).toHaveLength(0);
  });

  it("forwards every setup callback prop", () => {
    const onTopicChange = vi.fn();
    const onPresetChange = vi.fn();
    const onDurationChange = vi.fn();
    const onSpendCapChange = vi.fn();
    const onSourceSelectionChange = vi.fn();
    const onEnableSource = vi.fn();
    const onRecheckReadiness = vi.fn();
    const onStart = vi.fn();
    const onNextAction = vi.fn();

    const tree = (
      <SetupView
        {...setupProps({
          readiness: READINESS_BLOCKED_FIXTURE,
          nextActions: ["recheck_readiness"],
          onTopicChange,
          onPresetChange,
          onDurationChange,
          onSpendCapChange,
          onSourceSelectionChange,
          onEnableSource,
          onRecheckReadiness,
          onStart,
          onNextAction,
        })}
      />
    );

    const topic = findHostElementsByAttr(tree, "id", "setup-topic")[0];
    propOf<(event: unknown) => void>(topic, "onChange")({
      target: { value: "new-topic" },
    });
    expect(onTopicChange).toHaveBeenCalledWith("new-topic");

    const preset = findHostElementsByAttr(tree, "id", "setup-preset")[0];
    propOf<(event: unknown) => void>(preset, "onChange")({
      target: { value: "new-preset" },
    });
    expect(onPresetChange).toHaveBeenCalledWith("new-preset");

    const duration15 = findHostElementsByAttr(tree, "name", "duration-minutes").find(
      (radio) => propOf<number>(radio, "value") === 15,
    );
    expect(duration15).toBeDefined();
    propOf<(event: unknown) => void>(duration15!, "onChange")({});
    expect(onDurationChange).toHaveBeenCalledWith(15);

    const spend5 = findHostElementsByAttr(
      tree,
      "name",
      "spend-cap-dollars",
    ).find((radio) => propOf<number>(radio, "value") === 5);
    expect(spend5).toBeDefined();
    propOf<(event: unknown) => void>(spend5!, "onChange")({});
    expect(onSpendCapChange).toHaveBeenCalledWith(5);

    const cameraSelection = findHostElementsByAttr(
      tree,
      "data-source-selection",
      "camera",
    )[0];
    propOf<(event: unknown) => void>(cameraSelection, "onChange")({
      target: { checked: false },
    });
    expect(onSourceSelectionChange).toHaveBeenCalledWith("camera", false);

    const enableCamera = findHostElementsByAttr(
      tree,
      "data-enable-source",
      "camera",
    )[0];
    propOf<() => void>(enableCamera, "onClick")();
    expect(onEnableSource).toHaveBeenCalledWith("camera");

    const recheck = findHostElementsByAttr(
      tree,
      "data-action",
      "recheck-readiness",
    )[0];
    propOf<() => void>(recheck, "onClick")();
    expect(onRecheckReadiness).toHaveBeenCalledTimes(1);

    const start = findHostElementsByAttr(
      tree,
      "data-action",
      "start-rehearsal",
    )[0];
    propOf<() => void>(start, "onClick")();
    expect(onStart).toHaveBeenCalledTimes(1);

    const nextAction = findHostElementsByAttr(
      tree,
      "data-next-action",
      "recheck_readiness",
    )[0];
    propOf<() => void>(nextAction, "onClick")();
    expect(onNextAction).toHaveBeenCalledWith("recheck_readiness");
  });
});

describe("StateViews", () => {
  it("renders distinct rose alert cards for every rose surface", () => {
    const titles: string[] = [];
    for (const surface of ROSE_STATE_SURFACES) {
      const html = renderToStaticMarkup(<StateView surface={surface} />);
      expect(html).toContain(`data-state="${surface}"`);
      expect(html).toContain('data-tone="rose"');
      expect(html).toContain('role="alert"');
      expect(html).toContain('aria-live="assertive"');
      expect(html).toContain("bg-rose-50");
      expect(html).toContain("border-rose-200");
      expect(html).toContain("text-rose-900");
      expect(html).not.toContain("bg-amber-50");
      const titleMatch = html.match(
        /text-base font-semibold text-rose-800">([^<]+)</,
      );
      expect(titleMatch).not.toBeNull();
      titles.push(titleMatch![1]);
    }
    expect(new Set(titles).size).toBe(ROSE_STATE_SURFACES.length);
  });

  it("renders amber warning, cutoff, and connection-lost cards with accessible roles", () => {
    const titles: string[] = [];
    const expectedRoles: Record<(typeof AMBER_STATE_SURFACES)[number], string> = {
      warning: "status",
      cutoff: "alert",
      connection_lost: "alert",
    };
    const expectedLive: Record<(typeof AMBER_STATE_SURFACES)[number], string> = {
      warning: "polite",
      cutoff: "assertive",
      connection_lost: "assertive",
    };
    for (const surface of AMBER_STATE_SURFACES) {
      const html = renderToStaticMarkup(<StateView surface={surface} />);
      expect(html).toContain(`data-state="${surface}"`);
      expect(html).toContain('data-tone="amber"');
      expect(html).toContain(`role="${expectedRoles[surface]}"`);
      expect(html).toContain(`aria-live="${expectedLive[surface]}"`);
      expect(html).toContain("bg-amber-50");
      expect(html).toContain("border-amber-200");
      expect(html).toContain("text-amber-900");
      expect(html).not.toContain("bg-rose-50");
      const titleMatch = html.match(
        /text-base font-semibold text-amber-800">([^<]+)</,
      );
      expect(titleMatch).not.toBeNull();
      titles.push(titleMatch![1]);
    }
    expect(new Set(titles).size).toBe(AMBER_STATE_SURFACES.length);
  });

  it("renders only supplied NextAction values and all of them when supplied", () => {
    const suppliedActions = NEXT_ACTIONS.filter((action) => action !== "none");
    const tree = <StateView surface="blocked" nextActions={suppliedActions} />;
    const buttons = findHostElementsByAttr(tree, "data-next-action");
    expect(buttons.map((button) => propOf<string>(button, "data-next-action"))).toEqual(
      suppliedActions,
    );
    const html = renderToStaticMarkup(tree);
    for (const label of [
      "Review disclosure",
      "Recheck readiness",
      "Recover session",
      "Enable microphone",
      "Select optional source",
      "End session",
      "Retry evaluation",
      "View report",
      "Return to setup",
    ]) {
      expect(html).toContain(label);
    }
    expect(buttons).toHaveLength(9);
  });

  it("filters out none, duplicates, and unknown runtime values while preserving supplied order", () => {
    const supplied = [
      "view_report",
      "none",
      "recheck_readiness",
      "view_report",
      "not_a_real_action",
    ] as unknown as NextAction[];
    const tree = <StateView surface="failed" nextActions={supplied} />;
    const buttons = findHostElementsByAttr(tree, "data-next-action");
    expect(buttons.map((button) => propOf<string>(button, "data-next-action"))).toEqual(
      ["view_report", "recheck_readiness"],
    );
  });

  it("renders no action buttons when no NextAction values are supplied", () => {
    for (const element of [
      <StateView key="absent" surface="denied" />,
      <StateView key="empty" surface="denied" nextActions={[]} />,
      <StateView key="none" surface="denied" nextActions={["none"]} />,
    ]) {
      expect(findHostElementsByAttr(element, "data-next-action")).toHaveLength(0);
      expect(renderToStaticMarkup(element)).not.toContain("data-next-action");
    }
  });

  it("forwards the onNextAction callback with the clicked action", () => {
    const onNextAction = vi.fn();
    const tree = (
      <StateView
        surface="revoked"
        nextActions={["recover_session", "return_to_setup"]}
        onNextAction={onNextAction}
      />
    );
    const button = findHostElementsByAttr(
      tree,
      "data-next-action",
      "return_to_setup",
    )[0];
    propOf<() => void>(button, "onClick")();
    expect(onNextAction).toHaveBeenCalledWith("return_to_setup");
  });

  it("allows supplied title and message overrides", () => {
    const html = renderToStaticMarkup(
      <StateView
        surface="unavailable"
        title="Camera unavailable"
        message="No camera track was supplied."
      />,
    );
    expect(html).toContain("Camera unavailable");
    expect(html).toContain("No camera track was supplied.");
    expect(html).not.toContain("Source unavailable");
  });
});

describe("InterviewView", () => {
  it("renders tabular-nums elapsed, duration, and dollar spend readouts from cents props", () => {
    const html = renderToStaticMarkup(
      <InterviewView
        {...interviewProps({
          elapsedSeconds: 30,
          bounds: SESSION_BOUNDS_FIXTURE,
          trustedAccruedCents: 20,
          attributableInFlightCents: 10,
        })}
      />,
    );
    expect(html).toContain(
      '<span class="tabular-nums" data-readout="elapsed">00:30</span>',
    );
    expect(html).toContain(
      '<span class="tabular-nums" data-readout="duration">10:00</span>',
    );
    expect(html).toContain(
      '<span class="tabular-nums" data-readout="trusted-spend">$0.20</span>',
    );
    expect(html).toContain(
      '<span class="tabular-nums" data-readout="in-flight-spend">$0.10</span>',
    );
    expect(html).toContain(
      '<span class="tabular-nums" data-readout="spend-cap">$3.00</span>',
    );

    const other = renderToStaticMarkup(
      <InterviewView
        {...interviewProps({
          elapsedSeconds: 605,
          bounds: SESSION_BOUNDS_FIXTURE,
          trustedAccruedCents: 1,
          attributableInFlightCents: 1234,
        })}
      />,
    );
    expect(other).toContain(
      '<span class="tabular-nums" data-readout="elapsed">10:05</span>',
    );
    expect(other).toContain(
      '<span class="tabular-nums" data-readout="trusted-spend">$0.01</span>',
    );
    expect(other).toContain(
      '<span class="tabular-nums" data-readout="in-flight-spend">$12.34</span>',
    );
  });

  it("renders an amber accessible warning surface when a warning reason is supplied", () => {
    const html = renderToStaticMarkup(
      <InterviewView
        {...interviewProps({
          warningReason: "time_80",
          limitState: "warning",
        })}
      />,
    );
    expect(html).toContain('data-state="warning"');
    expect(html).toContain('data-tone="amber"');
    expect(html).toContain('role="status"');
    expect(html).toContain('aria-live="polite"');
    expect(html).toContain("bg-amber-50");
    expect(html).toContain("border-amber-200");
    expect(html).toContain("Time warning: 80% of the selected duration has elapsed");
    expect(html).toContain("80% of the selected duration has elapsed.");
    expect(html).not.toContain('data-state="cutoff"');

    const both = renderToStaticMarkup(
      <InterviewView
        {...interviewProps({
          warningReason: "both",
          limitState: "warning",
        })}
      />,
    );
    expect(both).toContain("Time and spend warning");
  });

  it("renders an amber accessible cutoff surface when the limit state is cutoff", () => {
    const html = renderToStaticMarkup(
      <InterviewView
        {...interviewProps({
          warningReason: "both",
          limitState: "cutoff",
        })}
      />,
    );
    expect(html).toContain('data-state="cutoff"');
    expect(html).toContain('data-tone="amber"');
    expect(html).toContain('role="alert"');
    expect(html).toContain('aria-live="assertive"');
    expect(html).toContain("bg-amber-50");
    expect(html).toContain("Session cutoff");
    expect(html).toContain("Capture and relay have stopped.");
    expect(html).not.toContain('data-state="warning"');
  });

  it("renders no warning or cutoff surface when neither threshold applies", () => {
    const html = renderToStaticMarkup(
      <InterviewView
        {...interviewProps({ warningReason: "none", limitState: "none" })}
      />,
    );
    expect(html).not.toContain('data-state="warning"');
    expect(html).not.toContain('data-state="cutoff"');
    expect(html).not.toContain("bg-amber-50");
  });

  it("renders the connection-state surface with truthful amber alert states", () => {
    const lost = renderToStaticMarkup(
      <InterviewView {...interviewProps({ connectionState: "lost" })} />,
    );
    expect(lost).toContain('data-state="connection_lost"');
    expect(lost).toContain('data-tone="amber"');
    expect(lost).toContain('role="alert"');
    expect(lost).toContain('aria-live="assertive"');
    expect(lost).toContain("bg-amber-50");
    expect(lost).toContain("Connection lost");

    const reconnecting = renderToStaticMarkup(
      <InterviewView {...interviewProps({ connectionState: "reconnecting" })} />,
    );
    expect(reconnecting).toContain('data-state="connection_reconnecting"');
    expect(reconnecting).toContain('data-tone="amber"');
    expect(reconnecting).toContain('role="status"');
    expect(reconnecting).toContain('aria-live="polite"');
    expect(reconnecting).toContain("Reconnecting");

    const connected = renderToStaticMarkup(
      <InterviewView {...interviewProps({ connectionState: "connected" })} />,
    );
    expect(connected).toContain('data-connection-state="connected"');
    expect(connected).toContain('role="status"');
    expect(connected).toContain('aria-live="polite"');
    expect(connected).not.toContain("bg-amber-50");

    const closed = renderToStaticMarkup(
      <InterviewView {...interviewProps({ connectionState: "closed" })} />,
    );
    expect(closed).toContain('data-connection-state="closed"');
    expect(closed).toContain("Connection closed");
  });

  it("renders a rose end-session CTA that forwards the callback and honors disabled state", () => {
    const onEndSession = vi.fn();
    const tree = (
      <InterviewView {...interviewProps({ onEndSession })} />
    );
    const button = findHostElementsByAttr(tree, "data-action", "end-session")[0];
    expect(propOf<boolean>(button, "disabled")).toBe(false);
    const html = renderToStaticMarkup(tree);
    expect(html).toContain("bg-rose-600");
    expect(html).toContain("text-white");
    expect(html).toContain("End session");
    propOf<() => void>(button, "onClick")();
    expect(onEndSession).toHaveBeenCalledTimes(1);

    const disabledHtml = renderToStaticMarkup(
      <InterviewView
        {...interviewProps({ endSessionDisabled: true, onEndSession })}
      />,
    );
    expect(disabledHtml).toMatch(
      /<button[^>]*data-action="end-session"[^>]*disabled/,
    );
  });

  it("renders source badges reflecting the supplied per-source states", () => {
    const html = renderToStaticMarkup(
      <InterviewView
        {...interviewProps({
          sourceStates: {
            microphone: "active",
            camera: "denied",
            screen: "not_requested",
          },
        })}
      />,
    );
    expect(html).toContain("Microphone: Active");
    expect(html).toContain("Camera: Denied");
    expect(html).toContain("Screen: Not requested");
    expect(html).toContain('data-source-state="active"');
    expect(html).toContain('data-source-state="denied"');
    expect(html).toContain('data-source-state="not_requested"');
  });

  it("renders the authoritative phase label from the Phase prop", () => {
    const html = renderToStaticMarkup(
      <InterviewView {...interviewProps({ phase: "active" })} />,
    );
    expect(html).toContain('data-phase="active"');
    expect(html).toContain("Authoritative phase:");
    expect(html).toContain(">Active<");
  });
});

describe("ReportView", () => {
  it("renders every report section, limitations, fairness boundary, and disclaimer", () => {
    const html = renderToStaticMarkup(<ReportView {...reportProps()} />);
    expect(html).toContain("Strengths");
    expect(html).toContain("Opportunities");
    expect(html).toContain("Next actions");
    expect(html).toContain("Limitations");
    expect(html).toContain("Fairness boundary");
    expect(html).toContain("Evidence");
    expect(html).toContain('data-section="rehearsal-only-disclaimer"');
    expect(html).toContain(COMPLETED_REPORT_FIXTURE.rehearsalOnlyDisclaimer);
    expect(html).toContain(COMPLETED_REPORT_FIXTURE.fairnessBoundary);
    for (const limitation of COMPLETED_REPORT_FIXTURE.limitations) {
      expect(html).toContain(limitation);
    }
    for (const item of [
      ...COMPLETED_REPORT_FIXTURE.strengths,
      ...COMPLETED_REPORT_FIXTURE.opportunities,
      ...COMPLETED_REPORT_FIXTURE.nextActions,
    ]) {
      expect(html).toContain(item.text);
    }
  });

  it("renders every report item with its allowed kind and visible kind label", () => {
    const tree = <ReportView {...reportProps()} />;
    const html = renderToStaticMarkup(tree);
    const items = [
      ...COMPLETED_REPORT_FIXTURE.strengths,
      ...COMPLETED_REPORT_FIXTURE.opportunities,
      ...COMPLETED_REPORT_FIXTURE.nextActions,
    ];
    const rendered = findHostElementsByAttr(tree, "data-report-item");
    expect(rendered).toHaveLength(items.length);
    for (const item of items) {
      const element = rendered.find(
        (candidate) => propOf<string>(candidate, "data-report-item") === item.itemId,
      );
      expect(element).toBeDefined();
      expect(propOf<string>(element!, "data-item-kind")).toBe(item.kind);
    }
    expect(REPORT_ITEM_KINDS).toContain(
      propOf<string>(rendered[0], "data-item-kind"),
    );
    expect(html).toContain("Observation");
    expect(html).toContain("Coaching");
    expect(html).toContain("Next action");
  });

  it("renders in-page evidence anchors that resolve to the rendered evidence list", () => {
    const tree = <ReportView {...reportProps()} />;
    const html = renderToStaticMarkup(tree);

    const links = findHostElements(
      tree,
      (element) => element.type === "a" && hasAttr(element, "data-evidence-link"),
    );
    const targets = findHostElements(
      tree,
      (element) => element.type === "li" && hasAttr(element, "data-evidence-id"),
    );
    const targetIds = new Set(targets.map((target) => propOf<string>(target, "id")));
    const citedIds = [
      ...COMPLETED_REPORT_FIXTURE.strengths,
      ...COMPLETED_REPORT_FIXTURE.opportunities,
      ...COMPLETED_REPORT_FIXTURE.nextActions,
    ].flatMap((item) => item.evidenceIds);

    expect(links.length).toBeGreaterThanOrEqual(citedIds.length);
    for (const link of links) {
      const evidenceId = propOf<string>(link, "data-evidence-link");
      expect(propOf<string>(link, "href")).toBe(`#evidence-${evidenceId}`);
      expect(targetIds.has(`evidence-${evidenceId}`)).toBe(true);
      expect(html).toContain(`href="#evidence-${evidenceId}"`);
    }
    for (const evidenceId of citedIds) {
      expect(
        links.some(
          (link) => propOf<string>(link, "data-evidence-link") === evidenceId,
        ),
      ).toBe(true);
      expect(html).toContain(`id="evidence-${evidenceId}"`);
    }
    expect(targetIds.size).toBe(EVIDENCE_FIXTURES.length);
    for (const record of EVIDENCE_FIXTURES) {
      expect(html).toContain(`id="evidence-${record.evidenceId}"`);
    }
    expect(html).toContain("placeholder-statement-summary");
    expect(html).toContain("placeholder-lifecycle-event");
    expect(html).toContain("placeholder-interview-event");
    expect(html).toContain("placeholder-visual-observation");
    expect(html).toContain("Statement summary");
    expect(html).toContain("Transmitted visual observation");
  });

  it("does not emit broken anchors when a cited evidence id is not in the supplied list", () => {
    const reportWithMissing: ReportRecord = {
      ...COMPLETED_REPORT_FIXTURE,
      strengths: [
        {
          ...COMPLETED_REPORT_FIXTURE.strengths[0],
          evidenceIds: ["evidence-missing"],
        },
      ],
    };
    const html = renderToStaticMarkup(
      <ReportView report={reportWithMissing} evidence={EVIDENCE_FIXTURES} />,
    );
    expect(html).not.toContain('href="#evidence-evidence-missing"');
    expect(html).not.toContain('id="evidence-evidence-missing"');
    expect(html).toContain('data-missing-evidence="evidence-missing"');
    expect(html).toContain("evidence-missing (not available)");
  });

  it("renders an empty-state message when no evidence records are supplied", () => {
    const html = renderToStaticMarkup(
      <ReportView report={COMPLETED_REPORT_FIXTURE} evidence={[]} />,
    );
    expect(html).toContain("No evidence records were supplied.");
    expect(html).not.toContain("href=\"#evidence-");
  });
});

describe("participant view boundaries", () => {
  it("keeps provider_blocked in SetupView markup exactly once and nowhere else", () => {
    const blocked = renderToStaticMarkup(
      <SetupView
        {...setupProps({
          readiness: READINESS_BLOCKED_FIXTURE,
          nextActions: API_FAILURE_CAP_READINESS_FIXTURE.error.nextActions,
        })}
      />,
    );
    expect((blocked.match(/provider_blocked/g) ?? []).length).toBe(1);

    const permitted = renderToStaticMarkup(<SetupView {...setupProps()} />);
    expect(permitted).not.toContain("provider_blocked");

    const interview = renderToStaticMarkup(
      <InterviewView {...interviewProps()} />,
    );
    expect(interview).not.toContain("provider_blocked");

    const report = renderToStaticMarkup(<ReportView {...reportProps()} />);
    expect(report).not.toContain("provider_blocked");

    for (const surface of [...ROSE_STATE_SURFACES, ...AMBER_STATE_SURFACES]) {
      const stateHtml = renderToStaticMarkup(
        <StateView surface={surface as StateSurface} />,
      );
      expect(stateHtml).not.toContain("provider_blocked");
    }
  });

  it("contains no wiring, storage, capture APIs, or placeholder success labels", async () => {
    const files = await listComponentFiles(COMPONENTS_ROOT);
    expect(files.length).toBeGreaterThan(0);

    const forbidden: ReadonlyArray<{ label: string; pattern: RegExp }> = [
      { label: "fetch", pattern: /\bfetch\s*\(/ },
      { label: "XMLHttpRequest", pattern: /\bXMLHttpRequest\b/ },
      {
        label: "browser storage",
        pattern: /\b(localStorage|sessionStorage|indexedDB)\b/,
      },
      {
        label: "capture API",
        pattern: /\b(getUserMedia|getDisplayMedia|mediaDevices)\b/,
      },
      { label: "API route wiring", pattern: /\/api\// },
      { label: "page/router wiring", pattern: /from\s+["']next\// },
      {
        label: "React state or effects",
        pattern: /\buse(State|Effect|Reducer|Ref|Callback|Memo)\s*\(/,
      },
      { label: "DOM globals", pattern: /\b(window|document)\s*\./ },
      { label: "TODO marker", pattern: /\b(TODO|FIXME)\b/ },
      { label: "placeholder label", pattern: /placeholder/i },
      { label: "raw HTML injection", pattern: /dangerouslySetInnerHTML/ },
    ];

    for (const file of files) {
      const code = stripComments(await readFile(file, "utf8"));
      for (const { label, pattern } of forbidden) {
        expect(pattern.test(code), `${label} found in ${file}`).toBe(false);
      }
    }
  });

  it("keeps the provider_blocked literal in SetupView source and nowhere else", async () => {
    const files = await listComponentFiles(COMPONENTS_ROOT);
    let setupCount = 0;
    for (const file of files) {
      const source = await readFile(file, "utf8");
      const count = (source.match(/provider_blocked/g) ?? []).length;
      if (file.endsWith(path.join("setup", "SetupView.tsx"))) {
        setupCount = count;
      } else {
        expect(count, `unexpected provider_blocked in ${file}`).toBe(0);
      }
    }
    expect(setupCount).toBe(1);
  });
});

describe("HomePage entry point", () => {
  /** Returns the rendered open tags of every `<input>` carrying `attribute="value"`. */
  const inputTags = (html: string, attribute: string, value: string) =>
    (html.match(/<input[^>]*>/g) ?? []).filter((tag) =>
      tag.includes(`${attribute}="${value}"`),
    );

  it("renders the participant setup surface instead of a scaffold placeholder", () => {
    const html = renderToStaticMarkup(createElement(HomePage));

    expect(html).toContain("Rehearsal v5");
    expect(html).toContain("Set up rehearsal");
    expect(html).toContain('id="setup-topic"');
    expect(html).toContain('id="setup-preset"');
    expect(html).toContain("Capture and retention disclosure");
    expect(html).toContain("Capture sources");
    expect(html).toContain('data-action="start-rehearsal"');
    expect(html.toLowerCase()).not.toContain("placeholder");
  });

  it("gates capture fail-closed until server readiness is wired into the page", () => {
    const html = renderToStaticMarkup(createElement(HomePage));

    expect((html.match(/provider_blocked/g) ?? []).length).toBe(1);
    expect(html).not.toContain('data-readiness="permitted"');
    expect(html).toContain("unverifiable_configuration");

    const enableButtons = (
      html.match(/<button[^>]*data-enable-source="[^"]+"[^>]*>/g) ?? []
    );
    expect(enableButtons).toHaveLength(SOURCE_KINDS.length);
    for (const button of enableButtons) {
      expect(button, `enable control is not gated: ${button}`).toContain(
        "disabled",
      );
    }

    const start = (
      html.match(/<button[^>]*data-action="start-rehearsal"[^>]*>/g) ?? []
    )[0];
    expect(start).toBeDefined();
    expect(start).toContain("disabled");
  });

  it("starts from the contract defaults with microphone required and optional sources unselected", () => {
    const html = renderToStaticMarkup(createElement(HomePage));

    const checkedValue = (name: string) => {
      const radios = inputTags(html, "name", name).filter((tag) =>
        tag.includes('checked=""'),
      );
      expect(radios).toHaveLength(1);
      return radios[0].match(/value="([^"]*)"/)?.[1];
    };

    expect(checkedValue("duration-minutes")).toBe(
      String(DEFAULT_DURATION_MINUTES),
    );
    expect(checkedValue("spend-cap-dollars")).toBe(
      String(DEFAULT_SPEND_CAP_DOLLARS),
    );

    const microphone = inputTags(html, "data-source-selection", "microphone")[0];
    const camera = inputTags(html, "data-source-selection", "camera")[0];
    const screen = inputTags(html, "data-source-selection", "screen")[0];
    expect(microphone).toContain('checked=""');
    expect(camera).not.toContain('checked=""');
    expect(screen).not.toContain('checked=""');

    expect(
      (html.match(/data-source-state="not_requested"/g) ?? []).length,
    ).toBe(SOURCE_KINDS.length);
    expect(html).toContain("Microphone: Not requested");
    expect(html).toContain("Camera: Not requested");
    expect(html).toContain("Screen: Not requested");
  });

  it("issues no network request while rendering the entry point", () => {
    const fetchSpy = vi.fn(() => {
      throw new Error("the entry point must not issue requests");
    });
    vi.stubGlobal("fetch", fetchSpy);
    try {
      renderToStaticMarkup(createElement(HomePage));
      expect(fetchSpy).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
