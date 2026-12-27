// @vitest-environment jsdom
/**
 * VERIFIED-FACTS — MAMBO-4752-11-F1 (state surfaces and source-state
 * truthfulness).
 *
 * PHASE-0 VERIFIED FACTS (read from the pinned-base tree f7728a8 before this
 * suite was written):
 *
 * Contracts:
 * - `products/video-call-evaluation-v4/lib/contracts/index.ts:134-141`
 *   declares the closed seven-value `SourceState` union
 *   (`not_requested | requesting | active | denied | ended | unavailable |
 *   blocked`); `lib/capture/sourceManager.ts:70` re-exports that exact union.
 * - `lib/contracts/index.ts:38-55` declares `ReadinessDecision`, with
 *   `state` at `:41`, `capturePermitted` at `:42`, and `reasonCodes` at `:43`
 *   typed from `ReadinessReason` (`:24-36`). The `provider_blocked` tests
 *   pass full decisions and assert the supplied reason codes are rendered
 *   verbatim, never recomputed from `state` or `capturePermitted`.
 * - `lib/contracts/index.ts:248-277` declares `ErrorCode`, including
 *   `RECOVERY_AUTH_INVALID` at `:260` and `RECOVERY_RATE_LIMITED` at `:261`;
 *   the recovery tests distinguish both codes.
 * - `lib/session/lifecycle.ts:35` fixes `DEFAULT_MAX_EVALUATION_RETRIES = 2`;
 *   `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:355-356`
 *   allows `retry_evaluation` only for `retryCount < 2` and rejects it at
 *   `retryCount === 2`; `:350` restricts terminal `unsettled` to leave/start
 *   a new session; `:357` makes expiry non-revivable.
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:52` (F-17)
 *   names the eleven truthful surfaces, and
 *   `docs/epics/MAMBO-E-03-rehearsal-v4.md:242` (AC-21) requires truthful
 *   states and valid next actions; `:155,157,161` are INV-02, INV-04, and
 *   INV-08.
 *
 * Harness and config:
 * - `products/video-call-evaluation-v4/package.json:13` defines
 *   `test = vitest run`; `:14` defines `lint = eslint . --max-warnings=0 &&
 *   tsc --noEmit`; React runtime is already pinned at `:19-20`
 *   (`react`/`react-dom` 19.3.1); DOM test utilities are already pinned at
 *   `:24-25` (`@testing-library/dom` 10.4.2, `@testing-library/react`
 *   16.3.3) and `:33` (`jsdom` 31.3.0). No dependency is added.
 * - `vitest.config.ts:2` loads `@vitejs/plugin-react`, `:7-11` mirrors the
 *   `@/*` alias, and `:13` keeps the default environment `node`;
 *   `:21-25` at the pinned base collected only `tests/**`, `lib/**`, and
 *   `app/**` (so `components/**` was not collected), while `:26` excludes
 *   `tests/browser/**`. This take widens `include` to add
 *   `components/**\/*.test.{ts,tsx}` (collection only; no check relaxed) so
 *   this deliverable suite runs under the registered `pnpm run test`.
 * - Per-file jsdom opt-in matches the committed precedent at
 *   `tests/scaffold.test.ts:1` (`// @vitest-environment jsdom`) with
 *   `@testing-library/react` imported at `:4`; `tsconfig.json:9` sets
 *   `jsx: "react-jsx"`, `:12-14` maps `@/*`, and `:21` includes `**\/*.tsx`
 *   so `components/states/StateView.tsx` type-checks under `strict`.
 * - Registered repository commands for this product are
 *   `config/test-commands.v2.toml:114-128`: frozen install (`:114-116`),
 *   `pnpm run build` (`:118-120`), `pnpm run test` (`:122-124`), and
 *   `pnpm run lint` (`:126-128`), all with cwd
 *   `products/video-call-evaluation-v4`.
 *
 * `.lockedfiles` status:
 * - `.lockedfiles:5-18` protects `contracts/schemas/*`, `contracts/tests/*`,
 *   `docs/policies/*`, `docs/architecture/adr/*`,
 *   `docs/architecture/reference-architecture.md`, `docs/critiques/*`,
 *   `docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
 *   `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
 *   `.gitignore`, and `AGENTS.md`. **No blocker**: none of the deliverable
 *   paths (`components/states/StateView.tsx`, `components/views.test.tsx`)
 *   nor the collecting config (`vitest.config.ts`) matches any glob.
 *
 * State-surface test suites below:
 * 1. `sourceStateLabel` truthfulness: all seven declared states mapped,
 *    distinct labels, only `active` marked active, unknown runtime state
 *    fails closed.
 * 2. All eleven declared surfaces render distinct, authoritative content and
 *    accessible status announcements.
 * 3. Next-action guards: retry ceiling at `retryCount === 2`, terminal
 *    `unsettled_usage` actions, no cutoff resume/continue/retry, no
 *    expired-report retry/revive/retrieve, no capture action for
 *    `provider_blocked`/`revoked`, and recovery-code-specific actions.
 * 4. Action callback wiring and malformed runtime input fail-closed paths.
 */

import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { LimitView, ReadinessDecision, SourceState } from "../lib/contracts";
import type {
  ConnectionState,
  InterviewSourceKind,
} from "./interview/InterviewView";
import {
  connectionStateLabel,
  formatInterviewClock,
  InterviewView,
} from "./interview/InterviewView";
import type { SetupSelection, SetupSourceKind } from "./setup/SetupView";
import { SetupView } from "./setup/SetupView";
import { RehearsalApp } from "./RehearsalApp";
import type { FailureSurface, NextActionKind } from "./states/StateView";
import {
  sourceStateLabel,
  STATE_SURFACE_TONE_CLASSES,
  stateSurfaceTone,
  StateView,
} from "./states/StateView";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const ALL_SOURCE_STATES: readonly SourceState[] = [
  "not_requested",
  "requesting",
  "active",
  "denied",
  "ended",
  "unavailable",
  "blocked",
];

const ALL_SURFACE_NAMES = [
  "permission_denied",
  "device_unavailable",
  "provider_blocked",
  "revoked",
  "expiry",
  "connection_lost",
  "cutoff",
  "unsettled_usage",
  "recovery_rejected",
  "evaluation_failed",
  "expired_report",
] as const;

const NEXT_ACTION_KINDS: readonly NextActionKind[] = [
  "retry_source",
  "retry_connection",
  "retry_recovery",
  "retry_evaluation",
  "leave",
  "start_new_rehearsal",
];

function readinessDecision(
  overrides: Partial<ReadinessDecision> = {},
): ReadinessDecision {
  return {
    schema_version: "readiness.v1",
    decisionId: "decision-fixture",
    state: "blocked",
    capturePermitted: false,
    reasonCodes: ["SIG_INVALID"],
    evaluatedAt: "2026-12-27T00:00:00.000Z",
    validUntil: "2026-12-27T00:15:00.000Z",
    window: { durationMinutes: 10, settlementGraceMinutes: 5 },
    binding: {
      org: "org-fixture",
      project: "project-fixture",
      model: "model-fixture",
      transportContract: "transport-fixture",
    },
    providerPosture: { summary: "fixture" },
    policyVersion: "provider-facts.v1",
    ...overrides,
  };
}

const ALL_SURFACES: readonly FailureSurface[] = [
  { surface: "permission_denied", source: "microphone" },
  { surface: "device_unavailable", source: "camera" },
  {
    surface: "provider_blocked",
    readiness: readinessDecision({ reasonCodes: ["SIG_INVALID"] }),
  },
  { surface: "revoked" },
  { surface: "expiry", expiresAt: "2026-12-27T12:00:00.000Z" },
  { surface: "connection_lost" },
  { surface: "cutoff", trigger: "time" },
  { surface: "unsettled_usage" },
  { surface: "recovery_rejected", errorCode: "RECOVERY_AUTH_INVALID" },
  { surface: "evaluation_failed", retryCount: 1 },
  { surface: "expired_report", expiresAt: "2026-12-27T12:00:00.000Z" },
];

function visibleActionKinds(): NextActionKind[] {
  return screen
    .queryAllByRole("button")
    .map((button) => button.getAttribute("data-next-action"))
    .filter((value): value is NextActionKind => value !== null);
}

function visibleActionLabels(): string[] {
  return screen
    .queryAllByRole("button")
    .map((button) => (button.textContent ?? "").trim());
}

function renderStatus(surface: FailureSurface) {
  render(<StateView surface={surface} />);
  return screen.getByRole("status");
}

describe("sourceStateLabel", () => {
  it("maps every declared SourceState to a distinct truthful label", () => {
    const expected: Readonly<Record<SourceState, string>> = {
      not_requested: "Not requested",
      requesting: "Requesting",
      active: "Active",
      denied: "Denied",
      ended: "Ended",
      unavailable: "Unavailable",
      blocked: "Blocked",
    };

    const labels: string[] = [];
    for (const state of ALL_SOURCE_STATES) {
      const result = sourceStateLabel(state);
      expect(result.label).toBe(expected[state]);
      expect(result.label.trim().length).toBeGreaterThan(0);
      labels.push(result.label);
    }
    expect(new Set(labels).size).toBe(ALL_SOURCE_STATES.length);
  });

  it("marks only active as active and never marks any other state active", () => {
    expect(sourceStateLabel("active")).toEqual({
      label: "Active",
      isActive: true,
    });
    for (const state of ALL_SOURCE_STATES) {
      if (state === "active") continue;
      expect(sourceStateLabel(state).isActive).toBe(false);
    }
  });

  it("fails closed for an unrecognized runtime source state", () => {
    const unknown = sourceStateLabel("bogus" as SourceState);
    expect(unknown.isActive).toBe(false);
    expect(unknown.label).toBe("Unknown");
  });
});

describe("StateView declared surfaces", () => {
  it("renders distinct truthful content for each of the eleven surfaces", () => {
    expect(ALL_SURFACES.map((surface) => surface.surface)).toEqual([
      ...ALL_SURFACE_NAMES,
    ]);

    const titles = new Set<string>();
    const bodies = new Set<string>();
    const renderedKinds: string[] = [];

    for (const surface of ALL_SURFACES) {
      const view = render(<StateView surface={surface} />);
      const region = screen.getByRole("status");
      const surfaceName = region.getAttribute("data-surface");
      expect(surfaceName).toBe(surface.surface);
      expect(region.getAttribute("aria-live")).toBe("polite");
      expect(region.getAttribute("aria-atomic")).toBe("true");

      const heading = within(region).getByRole("heading", { level: 2 });
      const title = (heading.textContent ?? "").trim();
      const body = (region.textContent ?? "").trim();
      expect(title.length).toBeGreaterThan(0);
      expect(body.length).toBeGreaterThan(title.length);
      titles.add(title);
      bodies.add(body);
      renderedKinds.push(surfaceName ?? "");
      view.unmount();
    }

    expect(renderedKinds).toEqual([...ALL_SURFACE_NAMES]);
    expect(titles.size).toBe(ALL_SURFACE_NAMES.length);
    expect(bodies.size).toBe(ALL_SURFACE_NAMES.length);
  });

  it("renders permission denial and unavailable device surfaces with source-specific truth", () => {
    const denied = renderStatus({
      surface: "permission_denied",
      source: "microphone",
    });
    expect(denied.textContent).toMatch(/permission for the microphone was denied/i);
    expect(denied.textContent).toMatch(/source state: denied/i);
    expect(visibleActionKinds()).toEqual(["retry_source", "leave"]);
    expect(visibleActionLabels()).toContain("Retry microphone access");
    cleanup();

    const unavailable = renderStatus({
      surface: "device_unavailable",
      source: "screen",
    });
    expect(unavailable.textContent).toMatch(/the screen is unavailable/i);
    expect(unavailable.textContent).toMatch(/source state: unavailable/i);
    expect(visibleActionKinds()).toEqual(["retry_source", "leave"]);
    expect(visibleActionLabels()).toContain("Retry screen access");
    cleanup();

    const invalidSource = renderStatus({
      surface: "device_unavailable",
      source: "printer",
    } as unknown as FailureSurface);
    expect(invalidSource.textContent).toMatch(/a capture source is unavailable/i);
    expect(visibleActionKinds()).toEqual(["leave"]);
  });

  it("renders provider-blocked reason codes verbatim and never recomputes readiness", () => {
    const decision = readinessDecision({
      state: "blocked",
      capturePermitted: false,
      reasonCodes: ["SIG_INVALID", "PRIVACY_POSTURE_UNSUPPORTED"],
    });
    const region = renderStatus({
      surface: "provider_blocked",
      readiness: decision,
    });
    const renderedCodes = Array.from(
      region.querySelectorAll("[data-detail-code]"),
    ).map((element) => element.getAttribute("data-detail-code"));
    expect(renderedCodes).toEqual([
      "SIG_INVALID",
      "PRIVACY_POSTURE_UNSUPPORTED",
    ]);
    expect(region.textContent).toMatch(/signature could not be validated/i);
    expect(region.textContent).toMatch(/privacy posture is not supported/i);
    expect(region.textContent).not.toMatch(/older than the permitted 24 hours/i);
    expect(visibleActionKinds()).toEqual(["leave"]);
    cleanup();

    const contradictory = readinessDecision({
      state: "supported",
      capturePermitted: true,
      reasonCodes: ["REVOKED"],
    });
    const second = renderStatus({
      surface: "provider_blocked",
      readiness: contradictory,
    });
    const secondCodes = Array.from(
      second.querySelectorAll("[data-detail-code]"),
    ).map((element) => element.getAttribute("data-detail-code"));
    expect(secondCodes).toEqual(["REVOKED"]);
    expect(second.textContent).toMatch(/has been revoked/i);
    expect(second.textContent).not.toMatch(/reports the provider as supported/i);
    cleanup();

    const emptyReasons = renderStatus({
      surface: "provider_blocked",
      readiness: readinessDecision({ reasonCodes: [] }),
    });
    expect(emptyReasons.querySelectorAll("[data-detail-code]")).toHaveLength(0);
    expect(emptyReasons.textContent).toMatch(
      /no readiness reason code was supplied/i,
    );
    expect(visibleActionKinds()).toEqual(["leave"]);
    cleanup();

    const unknownReason = renderStatus({
      surface: "provider_blocked",
      readiness: readinessDecision({
        reasonCodes: ["NOT_A_REASON"] as unknown as ReadinessDecision["reasonCodes"],
      }),
    });
    const unknownCodes = Array.from(
      unknownReason.querySelectorAll("[data-detail-code]"),
    ).map((element) => element.getAttribute("data-detail-code"));
    expect(unknownCodes).toEqual(["NOT_A_REASON"]);
    expect(unknownReason.textContent).toMatch(
      /unrecognized readiness reason code/i,
    );
    expect(visibleActionKinds()).toEqual(["leave"]);
  });

  it("renders provider block and revocation with no capture action", () => {
    for (const surface of [
      {
        surface: "provider_blocked",
        readiness: readinessDecision({ reasonCodes: ["REVOKED"] }),
      },
      { surface: "revoked" },
    ] satisfies readonly FailureSurface[]) {
      render(<StateView surface={surface} />);
      const actions = visibleActionKinds();
      expect(actions).toEqual(["leave"]);
      expect(actions).not.toContain("retry_source");
      for (const label of visibleActionLabels()) {
        expect(label).not.toMatch(
          /capture|microphone|camera|screen|grant|enable/i,
        );
      }
      cleanup();
    }
  });

  it("renders the revoked surface truthfully", () => {
    const region = renderStatus({ surface: "revoked" });
    expect(region.textContent).toMatch(/authorization has been revoked/i);
    expect(region.textContent).toMatch(/capture is no longer permitted/i);
  });

  it("renders session expiry with supplied expiry time and no resume action", () => {
    const region = renderStatus({
      surface: "expiry",
      expiresAt: "2026-12-27T12:00:00.000Z",
    });
    expect(region.textContent).toMatch(/session has expired/i);
    expect(region.textContent).toMatch(
      /expired at 2026-12-27T12:00:00\.000Z/i,
    );
    expect(visibleActionKinds()).toEqual(["start_new_rehearsal", "leave"]);
    expect(visibleActionLabels().join(" ")).not.toMatch(/resume|retry/i);
    cleanup();

    const withoutTime = renderStatus({ surface: "expiry" });
    expect(withoutTime.textContent).not.toMatch(/undefined/i);
    expect(withoutTime.textContent).not.toMatch(/expired at/i);
  });

  it("renders connection loss with only retry and leave actions", () => {
    const region = renderStatus({ surface: "connection_lost" });
    expect(region.textContent).toMatch(/connection to the session authority was lost/i);
    expect(visibleActionKinds()).toEqual(["retry_connection", "leave"]);
    expect(visibleActionLabels()).toContain("Retry connection");
  });

  it("renders cutoff for time, spend, and unknown triggers with no resume, continue, or retry", () => {
    const cases: readonly {
      readonly trigger?: "time" | "spend";
      readonly pattern: RegExp;
    }[] = [
      { trigger: "time", pattern: /duration limit was reached/i },
      { trigger: "spend", pattern: /spend cap was reached/i },
      { pattern: /session cutoff was reached/i },
    ];

    for (const testCase of cases) {
      render(
        <StateView
          surface={{ surface: "cutoff", trigger: testCase.trigger }}
        />,
      );
      expect(screen.getByRole("status").textContent).toMatch(testCase.pattern);
      expect(visibleActionKinds()).toEqual(["leave"]);
      for (const label of visibleActionLabels()) {
        expect(label).not.toMatch(/resume|continue|retry/i);
      }
      cleanup();
    }
  });

  it("offers terminal unsettled usage only leave and start_new_rehearsal", () => {
    const region = renderStatus({ surface: "unsettled_usage" });
    expect(region.textContent).toMatch(/usage for this session could not be settled/i);
    expect(visibleActionKinds()).toEqual(["leave", "start_new_rehearsal"]);
    expect(new Set(visibleActionLabels())).toEqual(
      new Set(["Leave", "Start a new rehearsal"]),
    );
    for (const label of visibleActionLabels()) {
      expect(label).not.toMatch(/retry|continue|evaluation/i);
    }
  });

  it("distinguishes recovery rejection codes and exposes only their valid actions", () => {
    const authInvalid = renderStatus({
      surface: "recovery_rejected",
      errorCode: "RECOVERY_AUTH_INVALID",
    });
    expect(authInvalid.textContent).toMatch(/RECOVERY_AUTH_INVALID/);
    expect(authInvalid.textContent).toMatch(/invalid, expired, or revoked/i);
    expect(visibleActionKinds()).toEqual(["start_new_rehearsal", "leave"]);
    expect(visibleActionKinds()).not.toContain("retry_recovery");
    cleanup();

    const rateLimited = renderStatus({
      surface: "recovery_rejected",
      errorCode: "RECOVERY_RATE_LIMITED",
    });
    expect(rateLimited.textContent).toMatch(/RECOVERY_RATE_LIMITED/);
    expect(rateLimited.textContent).toMatch(/too many recovery attempts/i);
    expect(visibleActionKinds()).toEqual(["retry_recovery", "leave"]);
    cleanup();

    const malformedSurface = {
      surface: "recovery_rejected",
      errorCode: "MALFORMED_INPUT",
    } as unknown as FailureSurface;
    const malformed = renderStatus(malformedSurface);
    expect(malformed.textContent).toMatch(/unrecognized error code: MALFORMED_INPUT/i);
    expect(visibleActionKinds()).toEqual(["leave"]);
  });

  it("guards retry_evaluation at the two-retry ceiling and fails closed on invalid counts", () => {
    for (const retryCount of [0, 1]) {
      render(
        <StateView
          surface={{ surface: "evaluation_failed", retryCount }}
        />,
      );
      expect(visibleActionKinds()).toEqual(["retry_evaluation", "leave"]);
      expect(screen.getByRole("status").textContent).toMatch(
        new RegExp(`retry count: ${retryCount} of 2`, "i"),
      );
      cleanup();
    }

    for (const retryCount of [2, 3]) {
      render(
        <StateView
          surface={{ surface: "evaluation_failed", retryCount }}
        />,
      );
      expect(visibleActionKinds()).toEqual(["leave"]);
      expect(visibleActionKinds()).not.toContain("retry_evaluation");
      expect(screen.getByRole("status").textContent).toMatch(
        /evaluation retry limit has been reached/i,
      );
      cleanup();
    }

    for (const retryCount of [-1, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      render(
        <StateView
          surface={{ surface: "evaluation_failed", retryCount }}
        />,
      );
      expect(visibleActionKinds()).toEqual(["leave"]);
      const text = screen.getByRole("status").textContent ?? "";
      expect(text).toMatch(/retry count is not a valid attempt count/i);
      expect(text).not.toMatch(/NaN|Infinity/i);
      cleanup();
    }
  });

  it("renders expired report with no retry, revive, or retrieve action", () => {
    const region = renderStatus({
      surface: "expired_report",
      expiresAt: "2026-12-27T12:00:00.000Z",
    });
    expect(region.textContent).toMatch(/report has expired/i);
    expect(region.textContent).toMatch(
      /expired at 2026-12-27T12:00:00\.000Z/i,
    );
    expect(visibleActionKinds()).toEqual(["start_new_rehearsal", "leave"]);
    for (const label of visibleActionLabels()) {
      expect(label).not.toMatch(/retry|revive|retrieve/i);
    }
    cleanup();

    const withoutTime = renderStatus({ surface: "expired_report" });
    expect(withoutTime.textContent).not.toMatch(/undefined/i);
  });

  it("fails closed when a source surface carries an unrecognized source", () => {
    const region = renderStatus({
      surface: "permission_denied",
      source: "printer",
    } as unknown as FailureSurface);
    expect(region.textContent).toMatch(/a capture source was denied/i);
    expect(region.textContent).toMatch(/source state: denied/i);
    expect(visibleActionKinds()).toEqual(["leave"]);
    expect(visibleActionKinds()).not.toContain("retry_source");
  });

  it("fails closed for an unrecognized runtime surface", () => {
    render(
      <StateView
        surface={{ surface: "not_a_declared_surface" } as unknown as FailureSurface}
      />,
    );
    const region = screen.getByRole("status");
    expect(region.getAttribute("data-surface")).toBe("not_a_declared_surface");
    expect(region.textContent).toMatch(/state unavailable/i);
    expect(region.textContent).toMatch(/no action is offered/i);
    expect(visibleActionKinds()).toEqual([]);
  });
});

describe("StateView next-action wiring", () => {
  it("exposes only declared next-action identifiers across all surfaces", () => {
    for (const surface of ALL_SURFACES) {
      render(<StateView surface={surface} />);
      for (const kind of visibleActionKinds()) {
        expect(NEXT_ACTION_KINDS).toContain(kind);
      }
      cleanup();
    }
  });

  it("invokes onAction with the exact action identifier for every exposed action", () => {
    const onAction = vi.fn();
    for (const surface of ALL_SURFACES) {
      render(<StateView surface={surface} onAction={onAction} />);
      for (const button of screen.queryAllByRole("button")) {
        onAction.mockClear();
        fireEvent.click(button);
        expect(onAction).toHaveBeenCalledTimes(1);
        expect(onAction).toHaveBeenCalledWith(
          button.getAttribute("data-next-action"),
        );
      }
      cleanup();
    }
  });

  it("does not throw when an action is activated without an onAction handler", () => {
    render(<StateView surface={{ surface: "connection_lost" }} />);
    expect(() =>
      fireEvent.click(screen.getByRole("button", { name: "Retry connection" })),
    ).not.toThrow();
  });
});

// ---------------------------------------------------------------------------
// MAMBO-4752-11-F2 — participant setup view and readiness gate
//
// Verified against the pinned-base tree 49df257:
// - `lib/contracts/index.ts:57-64` declares `CreateSessionRequest` with
//   `durationMinutes: 5 | 10 | 15` (`:59`), `spendCapDollars: 1 | 2 | 3 | 4 |
//   5` (`:60`), optional `presetId?: string` (`:61`), `topic: string` (`:62`)
//   and `sourceSelection: { camera: boolean; screen: boolean }` (`:63`);
//   `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:283-289`
//   documents defaults 10 minutes and $3 and a required microphone.
// - `lib/contracts/index.ts:38-55` declares `ReadinessDecision` with
//   `capturePermitted` at `:42` and `reasonCodes` at `:43`;
//   `components/states/StateView.tsx:140-146` exports `sourceStateLabel` and
//   `:280-302` renders the supplied reason codes for `provider_blocked`.
// - Epic `docs/epics/MAMBO-E-03-rehearsal-v4.md:50` requires the disclosure
//   items and ordering; AC-02 at `:223` requires disclosure before enabled
//   capture controls with independent microphone/camera/screen; AC-29 at
//   `:250` fixes the choices and dollar-only dollars.
// - `vitest.config.ts:28` collects `components/**/*.test.{ts,tsx}`; these
//   suites exercise the production `SetupView` with stubbed authoritative
//   readiness and source states and no new dependency.
// ---------------------------------------------------------------------------

function permittedReadiness(
  overrides: Partial<ReadinessDecision> = {},
): ReadinessDecision {
  return readinessDecision({
    state: "supported",
    capturePermitted: true,
    reasonCodes: ["READINESS_SUPPORTED"],
    ...overrides,
  });
}

function setupSourceStates(
  overrides: Partial<Record<SetupSourceKind, SourceState>> = {},
): Record<SetupSourceKind, SourceState> {
  return {
    microphone: "not_requested",
    camera: "not_requested",
    screen: "not_requested",
    ...overrides,
  };
}

function lastSelection(mock: {
  mock: { calls: unknown[][] };
}): SetupSelection {
  const calls = mock.mock.calls;
  return calls[calls.length - 1][0] as SetupSelection;
}

describe("SetupView", () => {
  it("renders exactly the 5/10/15-minute duration choices with default 10", () => {
    render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
      />,
    );

    const group = screen.getByRole("group", { name: "Duration" });
    const radios = within(group).getAllByRole("radio") as HTMLInputElement[];
    expect(radios).toHaveLength(3);
    expect(radios.map((radio) => radio.value)).toEqual(["5", "10", "15"]);
    expect(
      radios.map((radio) =>
        (radio.closest("label")?.textContent ?? "").trim(),
      ),
    ).toEqual(["5 minutes", "10 minutes", "15 minutes"]);
    expect(radios.filter((radio) => radio.checked)).toHaveLength(1);
    expect(radios.find((radio) => radio.checked)?.value).toBe("10");
  });

  it("renders exactly the $1-$5 spend-cap choices with default $3 in dollars only", () => {
    const { container } = render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
      />,
    );

    const group = screen.getByRole("group", { name: "Spend cap (dollars)" });
    const radios = within(group).getAllByRole("radio") as HTMLInputElement[];
    expect(radios).toHaveLength(5);
    expect(radios.map((radio) => radio.value)).toEqual([
      "1",
      "2",
      "3",
      "4",
      "5",
    ]);
    const labels = radios.map((radio) =>
      (radio.closest("label")?.textContent ?? "").trim(),
    );
    expect(labels).toEqual(["$1", "$2", "$3", "$4", "$5"]);
    expect(radios.filter((radio) => radio.checked)).toHaveLength(1);
    expect(radios.find((radio) => radio.checked)?.value).toBe("3");
    expect(
      (radios.find((radio) => radio.checked)?.closest("label")?.textContent ??
        "").trim(),
    ).toBe("$3");

    const text = container.textContent ?? "";
    expect(text).not.toMatch(/cent/i);
    expect(text).not.toMatch(/¢/);
    const dollarAmounts = text.match(/\$\d+(?:\.\d+)?/g) ?? [];
    expect(new Set(dollarAmounts)).toEqual(
      new Set(["$1", "$2", "$3", "$4", "$5"]),
    );
    expect(text).not.toMatch(/\$\d+\.\d+/);
  });

  it("honors a supplied initial selection and fails closed to defaults on malformed values", () => {
    const first = render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
        initialSelection={{
          topic: "architecture review",
          presetId: "technical",
          durationMinutes: 15,
          spendCapDollars: 5,
          sourceSelection: { camera: true, screen: true },
        }}
      />,
    );
    expect((screen.getByLabelText("Topic") as HTMLInputElement).value).toBe(
      "architecture review",
    );
    expect(
      (
        screen.getByLabelText(
          "Interview preset (optional)",
        ) as HTMLInputElement
      ).value,
    ).toBe("technical");
    expect(
      (screen.getByRole("radio", { name: "15 minutes" }) as HTMLInputElement)
        .checked,
    ).toBe(true);
    expect(
      (screen.getByRole("radio", { name: "$5" }) as HTMLInputElement).checked,
    ).toBe(true);
    expect(
      (screen.getByRole("checkbox", { name: /camera/i }) as HTMLInputElement)
        .checked,
    ).toBe(true);
    expect(
      (screen.getByRole("checkbox", { name: /screen/i }) as HTMLInputElement)
        .checked,
    ).toBe(true);
    first.unmount();

    render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
        initialSelection={{
          durationMinutes: 7 as unknown as 10,
          spendCapDollars: 9 as unknown as 3,
          sourceSelection: { camera: "yes" as unknown as boolean },
        }}
      />,
    );
    expect(
      (screen.getByRole("radio", { name: "10 minutes" }) as HTMLInputElement)
        .checked,
    ).toBe(true);
    expect(
      (screen.getByRole("radio", { name: "$3" }) as HTMLInputElement).checked,
    ).toBe(true);
    expect(
      (screen.getByRole("checkbox", { name: /camera/i }) as HTMLInputElement)
        .checked,
    ).toBe(false);
    expect(
      (screen.getByRole("checkbox", { name: /screen/i }) as HTMLInputElement)
        .checked,
    ).toBe(false);
  });

  it("renders the disclosure region before every capture control in DOM order", () => {
    for (const readiness of [
      permittedReadiness(),
      readinessDecision({
        state: "blocked",
        capturePermitted: false,
        reasonCodes: ["SIG_INVALID"],
      }),
    ]) {
      const { container, unmount } = render(
        <SetupView
          readiness={readiness}
          sourceStates={setupSourceStates()}
        />,
      );
      const disclosure = container.querySelector(
        '[data-disclosure-region="true"]',
      );
      expect(disclosure).not.toBeNull();
      const captureControls = Array.from(
        container.querySelectorAll("[data-capture-control]"),
      );
      expect(captureControls).toHaveLength(3);
      const selectionControls = Array.from(
        container.querySelectorAll("[data-source-selection]"),
      );
      expect(selectionControls).toHaveLength(3);
      for (const control of [...captureControls, ...selectionControls]) {
        expect(disclosure?.contains(control)).toBe(false);
        expect(
          (disclosure as Element).compareDocumentPosition(control) &
            Node.DOCUMENT_POSITION_FOLLOWING,
        ).toBeTruthy();
      }
      unmount();
    }
  });

  it("discloses every required setup item truthfully", () => {
    const readiness = permittedReadiness({
      binding: {
        org: "org-fixture",
        project: "project-fixture",
        model: "model-fixture",
        transportContract: "transport-fixture",
      },
      providerPosture: { summary: "provider-posture-fixture" },
    });
    const { container } = render(
      <SetupView
        readiness={readiness}
        sourceStates={setupSourceStates()}
      />,
    );
    const disclosure = container.querySelector(
      '[data-disclosure-region="true"]',
    );
    const text = disclosure?.textContent ?? "";
    expect(text).toMatch(/microphone \(required\)/i);
    expect(text).toMatch(/camera \(optional\)/i);
    expect(text).toMatch(/screen \(optional\)/i);
    expect(text).toMatch(/provider destination/i);
    expect(text).toContain("model-fixture");
    expect(text).toContain("transport-fixture");
    expect(text).toMatch(/purpose/i);
    expect(text).toMatch(/transient processing/i);
    expect(text).toMatch(/not stored/i);
    expect(text).toMatch(/application retention/i);
    expect(text).toMatch(/24 hours/i);
    expect(text).toMatch(/90 days/i);
    expect(text).toMatch(/provider data-control posture/i);
    expect(text).toContain("provider-posture-fixture");
  });

  it("disables every capture control when capturePermitted is false and renders supplied reason codes", () => {
    const onRequestSource = vi.fn();
    const readiness = readinessDecision({
      state: "blocked",
      capturePermitted: false,
      reasonCodes: ["SIG_INVALID", "PRIVACY_POSTURE_UNSUPPORTED"],
    });
    const { container } = render(
      <SetupView
        readiness={readiness}
        sourceStates={setupSourceStates()}
        onRequestSource={onRequestSource}
      />,
    );

    const controls = Array.from(
      container.querySelectorAll<HTMLButtonElement>("[data-capture-control]"),
    );
    expect(controls).toHaveLength(3);
    for (const control of controls) {
      expect(control.disabled).toBe(true);
      fireEvent.click(control);
    }
    expect(onRequestSource).not.toHaveBeenCalled();

    for (const checkbox of Array.from(
      container.querySelectorAll<HTMLInputElement>(
        '[data-source-selection="camera"], [data-source-selection="screen"]',
      ),
    )) {
      expect(checkbox.disabled).toBe(true);
    }

    const blocked = container.querySelector(
      '[data-readiness-blocked="true"]',
    );
    expect(blocked).not.toBeNull();
    const renderedCodes = Array.from(
      (blocked as Element).querySelectorAll("[data-detail-code]"),
    ).map((element) => element.getAttribute("data-detail-code"));
    expect(renderedCodes).toEqual([
      "SIG_INVALID",
      "PRIVACY_POSTURE_UNSUPPORTED",
    ]);
    expect(blocked?.textContent).toMatch(/signature could not be validated/i);
    expect(blocked?.textContent).toMatch(
      /privacy posture is not supported/i,
    );
    expect(blocked?.textContent).not.toMatch(
      /reports the provider as supported/i,
    );
  });

  it("treats capturePermitted as opaque truth without recomputing readiness", () => {
    const contradictedBlocked = readinessDecision({
      state: "supported",
      capturePermitted: false,
      reasonCodes: ["EXPIRY_INSUFFICIENT"],
    });
    const blockedRender = render(
      <SetupView
        readiness={contradictedBlocked}
        sourceStates={setupSourceStates()}
      />,
    );
    const blocked = blockedRender.container.querySelector(
      '[data-readiness-blocked="true"]',
    );
    expect(blocked).not.toBeNull();
    const blockedCodes = Array.from(
      (blocked as Element).querySelectorAll("[data-detail-code]"),
    ).map((element) => element.getAttribute("data-detail-code"));
    expect(blockedCodes).toEqual(["EXPIRY_INSUFFICIENT"]);
    for (const control of Array.from(
      blockedRender.container.querySelectorAll<HTMLButtonElement>(
        "[data-capture-control]",
      ),
    )) {
      expect(control.disabled).toBe(true);
    }
    blockedRender.unmount();

    const contradictedPermitted = readinessDecision({
      state: "blocked",
      capturePermitted: true,
      reasonCodes: ["REVOKED"],
    });
    const permittedRender = render(
      <SetupView
        readiness={contradictedPermitted}
        sourceStates={setupSourceStates()}
      />,
    );
    expect(
      permittedRender.container.querySelector('[data-readiness-blocked="true"]'),
    ).toBeNull();
    for (const control of Array.from(
      permittedRender.container.querySelectorAll<HTMLButtonElement>(
        "[data-capture-control]",
      ),
    )) {
      expect(control.disabled).toBe(false);
    }
  });

  it("enables capture only when permitted and the source is not active or requesting", () => {
    const onRequestSource = vi.fn();
    const states = setupSourceStates({
      microphone: "active",
      camera: "requesting",
      screen: "not_requested",
    });
    const { container } = render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={states}
        onRequestSource={onRequestSource}
      />,
    );
    const control = (kind: SetupSourceKind): HTMLButtonElement =>
      container.querySelector(
        `[data-capture-control="${kind}"]`,
      ) as HTMLButtonElement;

    expect(control("microphone").disabled).toBe(true);
    expect(control("camera").disabled).toBe(true);
    expect(control("screen").disabled).toBe(false);
    fireEvent.click(control("microphone"));
    fireEvent.click(control("camera"));
    expect(onRequestSource).not.toHaveBeenCalled();
    fireEvent.click(control("screen"));
    expect(onRequestSource).toHaveBeenCalledTimes(1);
    expect(onRequestSource).toHaveBeenCalledWith("screen");
  });

  it("leaves capture enableable for non-busy declared source states and displays truthful source labels", () => {
    for (const state of [
      "not_requested",
      "denied",
      "ended",
      "unavailable",
      "blocked",
    ] as const) {
      const { container, unmount } = render(
        <SetupView
          readiness={permittedReadiness()}
          sourceStates={setupSourceStates({ camera: state })}
        />,
      );
      const cameraControl = container.querySelector(
        '[data-capture-control="camera"]',
      ) as HTMLButtonElement;
      expect(cameraControl.disabled).toBe(false);
      const label = container.querySelector('[data-source-state="camera"]');
      expect(label?.textContent).toBe(sourceStateLabel(state).label);
      unmount();
    }

    const labeled = render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates({
          microphone: "active",
          camera: "denied",
          screen: "unavailable",
        })}
      />,
    );
    expect(
      labeled.container.querySelector('[data-source-state="microphone"]')
        ?.textContent,
    ).toBe("Active");
    expect(
      labeled.container.querySelector('[data-source-state="camera"]')
        ?.textContent,
    ).toBe("Denied");
    expect(
      labeled.container.querySelector('[data-source-state="screen"]')
        ?.textContent,
    ).toBe("Unavailable");
  });

  it("marks microphone required and keeps camera and screen selections independent", () => {
    const onSelectionChange = vi.fn();
    render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
        onSelectionChange={onSelectionChange}
      />,
    );
    const microphone = screen.getByRole("checkbox", {
      name: /microphone \(required\)/i,
    }) as HTMLInputElement;
    const camera = screen.getByRole("checkbox", {
      name: /camera \(optional\)/i,
    }) as HTMLInputElement;
    const screenShare = screen.getByRole("checkbox", {
      name: /screen \(optional\)/i,
    }) as HTMLInputElement;

    expect(microphone.checked).toBe(true);
    expect(microphone.disabled).toBe(true);
    expect(microphone.getAttribute("aria-required")).toBe("true");
    expect(camera.checked).toBe(false);
    expect(screenShare.checked).toBe(false);

    fireEvent.click(camera);
    expect(camera.checked).toBe(true);
    expect(screenShare.checked).toBe(false);
    expect(microphone.checked).toBe(true);
    expect(lastSelection(onSelectionChange).sourceSelection).toEqual({
      camera: true,
      screen: false,
    });

    fireEvent.click(screenShare);
    expect(camera.checked).toBe(true);
    expect(screenShare.checked).toBe(true);
    expect(lastSelection(onSelectionChange).sourceSelection).toEqual({
      camera: true,
      screen: true,
    });

    fireEvent.click(camera);
    expect(camera.checked).toBe(false);
    expect(screenShare.checked).toBe(true);
    expect(microphone.checked).toBe(true);
    expect(lastSelection(onSelectionChange).sourceSelection).toEqual({
      camera: false,
      screen: true,
    });
  });

  it("invokes onSelectionChange with the complete next selection for every control", () => {
    const onSelectionChange = vi.fn();
    render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
        onSelectionChange={onSelectionChange}
      />,
    );
    const topic = screen.getByLabelText("Topic") as HTMLInputElement;
    const preset = screen.getByLabelText(
      "Interview preset (optional)",
    ) as HTMLInputElement;

    fireEvent.change(topic, { target: { value: "design review" } });
    expect(onSelectionChange).toHaveBeenLastCalledWith({
      topic: "design review",
      durationMinutes: 10,
      spendCapDollars: 3,
      sourceSelection: { camera: false, screen: false },
    });

    fireEvent.change(preset, { target: { value: "behavioral" } });
    expect(onSelectionChange).toHaveBeenLastCalledWith({
      topic: "design review",
      presetId: "behavioral",
      durationMinutes: 10,
      spendCapDollars: 3,
      sourceSelection: { camera: false, screen: false },
    });

    fireEvent.change(preset, { target: { value: "" } });
    expect(onSelectionChange).toHaveBeenLastCalledWith({
      topic: "design review",
      durationMinutes: 10,
      spendCapDollars: 3,
      sourceSelection: { camera: false, screen: false },
    });
    expect(lastSelection(onSelectionChange)).not.toHaveProperty("presetId");

    const durationGroup = screen.getByRole("group", { name: "Duration" });
    fireEvent.click(
      within(durationGroup).getByRole("radio", { name: "15 minutes" }),
    );
    expect(onSelectionChange).toHaveBeenLastCalledWith({
      topic: "design review",
      durationMinutes: 15,
      spendCapDollars: 3,
      sourceSelection: { camera: false, screen: false },
    });

    const spendGroup = screen.getByRole("group", {
      name: "Spend cap (dollars)",
    });
    fireEvent.click(within(spendGroup).getByRole("radio", { name: "$5" }));
    expect(onSelectionChange).toHaveBeenLastCalledWith({
      topic: "design review",
      durationMinutes: 15,
      spendCapDollars: 5,
      sourceSelection: { camera: false, screen: false },
    });
  });

  it("does not invoke onSelectionChange when a default choice is re-selected", () => {
    const onSelectionChange = vi.fn();
    render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
        onSelectionChange={onSelectionChange}
      />,
    );
    const durationGroup = screen.getByRole("group", { name: "Duration" });
    fireEvent.click(
      within(durationGroup).getByRole("radio", { name: "10 minutes" }),
    );
    const spendGroup = screen.getByRole("group", {
      name: "Spend cap (dollars)",
    });
    fireEvent.click(within(spendGroup).getByRole("radio", { name: "$3" }));
    expect(onSelectionChange).not.toHaveBeenCalled();
  });

  it("invokes onRequestSource with the activated source and tolerates omitted handlers", () => {
    const onRequestSource = vi.fn();
    const first = render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
        onRequestSource={onRequestSource}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Enable microphone" }));
    expect(onRequestSource).toHaveBeenLastCalledWith("microphone");
    fireEvent.click(screen.getByRole("button", { name: "Enable camera" }));
    expect(onRequestSource).toHaveBeenLastCalledWith("camera");
    fireEvent.click(screen.getByRole("button", { name: "Enable screen" }));
    expect(onRequestSource).toHaveBeenLastCalledWith("screen");
    expect(onRequestSource).toHaveBeenCalledTimes(3);
    first.unmount();

    render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
      />,
    );
    expect(() =>
      fireEvent.change(screen.getByLabelText("Topic"), {
        target: { value: "no handler" },
      }),
    ).not.toThrow();
    expect(() =>
      fireEvent.click(
        screen.getByRole("button", { name: "Enable microphone" }),
      ),
    ).not.toThrow();
  });
});

// ---------------------------------------------------------------------------
// MAMBO-4752-11-F3 — active interview view, warnings, and end action
//
// Verified against the pinned-base tree 9b70bac:
// - `lib/contracts/index.ts:124-131` declares `LimitView` with
//   `elapsedSeconds`, `durationSeconds`, `trustedSpendDollars`,
//   `spendCapDollars` and `warning: "none" | "time" | "spend" | "both"`;
//   `lib/spend/authority.ts:319` formats participant-facing dollars as
//   dollar-only strings, so the view prints them verbatim.
// - `lib/contracts/index.ts:134-141` declares the closed seven-value
//   `SourceState` union; `components/states/StateView.tsx:140-146` exports
//   `sourceStateLabel`, which these suites exercise through the production
//   `InterviewView`.
// - Connection vocabulary `"not_started" | "connected" | "degraded" | "lost"`
//   is the committed repository vocabulary
//   (`docs/tickets/01a2a939-049d-7552-bbe7-640ad83af06a/spec.md:252`).
// - Epic `docs/epics/MAMBO-E-03-rehearsal-v4.md:114-115` requires the active
//   view to show authoritative elapsed time, duration bound, trusted spend and
//   cap in dollars, source state, warning state, connection state and end
//   action, with the 80% warning visible and accessibly announced; AC-14 at
//   `:235` and AC-21 at `:242`.
// - `vitest.config.ts:28` collects `components/**/*.test.{ts,tsx}`, so this
//   suite runs under the registered `pnpm run test`.
// ---------------------------------------------------------------------------

function limitView(overrides: Partial<LimitView> = {}): LimitView {
  return {
    elapsedSeconds: 125,
    durationSeconds: 600,
    trustedSpendDollars: "$0.42",
    spendCapDollars: "$3",
    inFlightAttributableDollars: "$0",
    warning: "none",
    cutoffReached: false,
    ...overrides,
  };
}

function interviewSourceStates(
  overrides: Partial<Record<InterviewSourceKind, SourceState>> = {},
): Record<InterviewSourceKind, SourceState> {
  return {
    microphone: "active",
    camera: "not_requested",
    screen: "not_requested",
    ...overrides,
  };
}

function renderInterview(
  overrides: {
    limits?: Partial<LimitView>;
    sourceStates?: Partial<Record<InterviewSourceKind, SourceState>>;
    connectionState?: ConnectionState;
    endAllowed?: boolean;
    onEnd?: () => void;
  } = {},
) {
  return render(
    <InterviewView
      limits={limitView(overrides.limits)}
      sourceStates={interviewSourceStates(overrides.sourceStates)}
      connectionState={overrides.connectionState ?? "connected"}
      endAllowed={overrides.endAllowed ?? true}
      onEnd={overrides.onEnd}
    />,
  );
}

const ALL_CONNECTION_STATES: readonly ConnectionState[] = [
  "not_started",
  "connected",
  "degraded",
  "lost",
];

describe("InterviewView", () => {
  it("renders supplied elapsed and duration as mm:ss from supplied seconds only", () => {
    const { container } = renderInterview({
      limits: { elapsedSeconds: 125, durationSeconds: 600 },
    });

    expect(
      container.querySelector("[data-elapsed-seconds]")?.textContent,
    ).toBe("02:05");
    expect(
      container.querySelector("[data-duration-seconds]")?.textContent,
    ).toBe("10:00");
    expect(
      container
        .querySelector("[data-elapsed-seconds]")
        ?.getAttribute("data-elapsed-seconds"),
    ).toBe("125");
    expect(
      container
        .querySelector("[data-duration-seconds]")
        ?.getAttribute("data-duration-seconds"),
    ).toBe("600");
  });

  it("formats boundary supplied seconds as mm:ss and fails closed on unusable values", () => {
    const cases: ReadonlyArray<readonly [number, string]> = [
      [0, "00:00"],
      [59, "00:59"],
      [60, "01:00"],
      [899, "14:59"],
      [900, "15:00"],
      [3600, "60:00"],
      [-1, "--:--"],
      [Number.NaN, "--:--"],
      [Number.POSITIVE_INFINITY, "--:--"],
    ];

    for (const [seconds, expected] of cases) {
      expect(formatInterviewClock(seconds)).toBe(expected);
      const { container, unmount } = renderInterview({
        limits: { elapsedSeconds: seconds, durationSeconds: seconds },
      });
      expect(
        container.querySelector("[data-elapsed-seconds]")?.textContent,
      ).toBe(expected);
      expect(
        container.querySelector("[data-duration-seconds]")?.textContent,
      ).toBe(expected);
      unmount();
    }
  });

  it("renders trusted spend and spend cap verbatim in supplied dollars", () => {
    const { container } = renderInterview({
      limits: { trustedSpendDollars: "$1.42", spendCapDollars: "$5" },
    });

    expect(container.querySelector("[data-trusted-spend]")?.textContent).toBe(
      "$1.42",
    );
    expect(container.querySelector("[data-spend-cap]")?.textContent).toBe("$5");
    // No cent-reformatted or unit-converted duplicate is introduced.
    expect(container.textContent).not.toContain("142");
    expect(container.textContent).not.toContain("cents");
  });

  it("renders inconsistent dollar amounts verbatim without clamping or recomputing", () => {
    const { container } = renderInterview({
      limits: {
        trustedSpendDollars: "$4.99",
        spendCapDollars: "$1",
        warning: "none",
      },
    });

    expect(container.querySelector("[data-trusted-spend]")?.textContent).toBe(
      "$4.99",
    );
    expect(container.querySelector("[data-spend-cap]")?.textContent).toBe("$1");
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("fails closed when a supplied dollar amount is empty or not a string", () => {
    const empty = renderInterview({
      limits: { trustedSpendDollars: "   ", spendCapDollars: "$3" },
    });
    expect(
      empty.container.querySelector("[data-trusted-spend]")?.textContent,
    ).toBe("Unavailable");
    expect(empty.container.querySelector("[data-spend-cap]")?.textContent).toBe(
      "$3",
    );
    empty.unmount();

    const malformed = render(
      <InterviewView
        limits={
          limitView({
            spendCapDollars: null as unknown as string,
          })
        }
        sourceStates={interviewSourceStates()}
        connectionState="connected"
        endAllowed
      />,
    );
    expect(
      malformed.container.querySelector("[data-spend-cap]")?.textContent,
    ).toBe("Unavailable");
  });

  it("derives no warning from elapsed time or spend when the supplied warning is none", () => {
    const { container } = renderInterview({
      limits: {
        elapsedSeconds: 599,
        durationSeconds: 600,
        trustedSpendDollars: "$2.99",
        spendCapDollars: "$3",
        warning: "none",
        cutoffReached: true,
      },
    });

    // 99.8% elapsed and 99.7% spend would cross the 80% threshold, yet the
    // supplied "none" warning is consumed verbatim and nothing is announced.
    expect(screen.queryByRole("status")).toBeNull();
    expect(
      container.querySelector('[aria-label="Session limit warning"]'),
    ).toBeNull();
    expect(container.textContent).not.toContain("approaching");
  });

  it("announces a supplied warning even when elapsed time and spend are zero", () => {
    renderInterview({
      limits: {
        elapsedSeconds: 0,
        durationSeconds: 900,
        trustedSpendDollars: "$0",
        spendCapDollars: "$5",
        warning: "both",
      },
    });

    const region = screen.getByRole("status");
    expect(region.textContent).toContain(
      "Time is approaching the session duration limit.",
    );
    expect(region.textContent).toContain(
      "Spend is approaching the session spend cap.",
    );
  });

  it("renders the time warning visibly and in an accessible live region", () => {
    renderInterview({ limits: { warning: "time" } });

    const region = screen.getByRole("status", {
      name: "Session limit warning",
    });
    expect(region.getAttribute("aria-live")).toBe("polite");
    expect(region.getAttribute("aria-atomic")).toBe("true");
    expect(region.getAttribute("data-warning")).toBe("time");
    expect(region.textContent).toContain(
      "Time is approaching the session duration limit.",
    );
    expect(region.textContent).not.toContain(
      "Spend is approaching the session spend cap.",
    );
  });

  it("renders the spend warning visibly and in an accessible live region", () => {
    renderInterview({ limits: { warning: "spend" } });

    const region = screen.getByRole("status", {
      name: "Session limit warning",
    });
    expect(region.getAttribute("aria-live")).toBe("polite");
    expect(region.getAttribute("data-warning")).toBe("spend");
    expect(region.textContent).toContain(
      "Spend is approaching the session spend cap.",
    );
    expect(region.textContent).not.toContain(
      "Time is approaching the session duration limit.",
    );
  });

  it("renders both warning messages for the both warning state", () => {
    renderInterview({ limits: { warning: "both" } });

    const region = screen.getByRole("status", {
      name: "Session limit warning",
    });
    expect(region.getAttribute("data-warning")).toBe("both");
    expect(within(region).getAllByRole("listitem")).toHaveLength(2);
  });

  it("renders no warning content when the warning state is none", () => {
    const { container } = renderInterview({ limits: { warning: "none" } });

    expect(screen.queryByRole("status")).toBeNull();
    expect(container.querySelector("[data-warning]")).toBeNull();
    expect(container.textContent).not.toContain("approaching");
  });

  it("fails closed for an unrecognized runtime warning state", () => {
    renderInterview({
      limits: { warning: "reserved" as unknown as LimitView["warning"] },
    });

    const region = screen.getByRole("status", {
      name: "Session limit warning",
    });
    expect(region.getAttribute("data-warning")).toBe("reserved");
    expect(region.textContent).toContain(
      "The supplied limit warning state is not one of the declared warning states.",
    );
  });

  it("renders every source status truthfully through the shared source-state mapping", () => {
    for (const kind of ["microphone", "camera", "screen"] as const) {
      for (const state of ALL_SOURCE_STATES) {
        const { container, unmount } = renderInterview({
          sourceStates: { [kind]: state },
        });
        const cell = container.querySelector(`[data-source-state="${kind}"]`);
        expect(cell?.textContent).toBe(sourceStateLabel(state).label);
        unmount();
      }
    }
  });

  it("renders distinct independent source statuses for microphone, camera, and screen", () => {
    const { container } = renderInterview({
      sourceStates: {
        microphone: "active",
        camera: "denied",
        screen: "unavailable",
      },
    });

    expect(
      container.querySelector('[data-source-state="microphone"]')?.textContent,
    ).toBe("Active");
    expect(
      container.querySelector('[data-source-state="camera"]')?.textContent,
    ).toBe("Denied");
    expect(
      container.querySelector('[data-source-state="screen"]')?.textContent,
    ).toBe("Unavailable");
  });

  it("fails closed for an unrecognized runtime source state", () => {
    const { container } = renderInterview({
      sourceStates: {
        microphone: "transmitting" as unknown as SourceState,
      },
    });

    expect(
      container.querySelector('[data-source-state="microphone"]')?.textContent,
    ).toBe("Unknown");
  });

  it("renders each declared connection state truthfully and fails closed on unknown", () => {
    for (const state of ALL_CONNECTION_STATES) {
      const { container, unmount } = renderInterview({
        connectionState: state,
      });
      expect(
        container.querySelector("[data-connection-state]")?.textContent,
      ).toBe(connectionStateLabel(state));
      expect(
        container.querySelector("[data-connection]")?.getAttribute(
          "data-connection",
        ),
      ).toBe(state);
      unmount();
    }

    const { container } = renderInterview({
      connectionState: "half_open" as unknown as ConnectionState,
    });
    expect(
      container.querySelector("[data-connection-state]")?.textContent,
    ).toBe("Unknown");
    expect(
      container.querySelector("[data-connection]")?.getAttribute(
        "data-connection",
      ),
    ).toBe("half_open");
  });

  it("enables the End action only when endAllowed is true and invokes onEnd", () => {
    const onEnd = vi.fn();
    renderInterview({ endAllowed: true, onEnd });
    const enabled = screen.getByRole("button", {
      name: "End interview",
    }) as HTMLButtonElement;
    expect(enabled.disabled).toBe(false);
    fireEvent.click(enabled);
    expect(onEnd).toHaveBeenCalledTimes(1);
  });

  it("disables the End action when endAllowed is false and does not invoke onEnd", () => {
    const onEnd = vi.fn();
    renderInterview({ endAllowed: false, onEnd });
    const disabled = screen.getByRole("button", {
      name: "End interview",
    }) as HTMLButtonElement;
    expect(disabled.disabled).toBe(true);
    fireEvent.click(disabled);
    expect(onEnd).not.toHaveBeenCalled();
  });

  it("does not derive the End gate from limits, warnings, or cutoff state", () => {
    const onEnd = vi.fn();
    // Expired-looking limits with an authoritative false gate stay disabled.
    const blocked = renderInterview({
      limits: {
        elapsedSeconds: 900,
        durationSeconds: 900,
        trustedSpendDollars: "$3",
        spendCapDollars: "$3",
        warning: "both",
        cutoffReached: true,
      },
      endAllowed: false,
      onEnd,
    });
    expect(
      blocked.container.querySelector("[data-end-action]")?.hasAttribute("disabled"),
    ).toBe(true);
    expect(onEnd).not.toHaveBeenCalled();
    blocked.unmount();

    // Fresh limits with an authoritative true gate are enabled.
    const allowed = renderInterview({
      limits: {
        elapsedSeconds: 0,
        durationSeconds: 900,
        trustedSpendDollars: "$0",
        spendCapDollars: "$5",
        warning: "none",
        cutoffReached: false,
      },
      endAllowed: true,
    });
    expect(
      allowed.container
        .querySelector("[data-end-action]")
        ?.hasAttribute("disabled"),
    ).toBe(false);
  });

  it("treats a non-boolean endAllowed as not allowed and tolerates an omitted handler", () => {
    const onEnd = vi.fn();
    const { container, unmount } = render(
      <InterviewView
        limits={limitView()}
        sourceStates={interviewSourceStates()}
        connectionState="connected"
        endAllowed={undefined as unknown as boolean}
        onEnd={onEnd}
      />,
    );
    expect(
      container.querySelector("[data-end-action]")?.hasAttribute("disabled"),
    ).toBe(true);
    unmount();

    render(
      <InterviewView
        limits={limitView()}
        sourceStates={interviewSourceStates()}
        connectionState="connected"
        endAllowed
      />,
    );
    expect(() =>
      fireEvent.click(screen.getByRole("button", { name: "End interview" })),
    ).not.toThrow();
  });
});

// ---------------------------------------------------------------------------
// MAMBO-4753-01 — Tailwind visual polish, provider-blocked dedupe, and visual
// tokens across StateView, SetupView, InterviewView, and RehearsalApp.
// ---------------------------------------------------------------------------

function jsonOk(body: unknown) {
  return { ok: true, json: async () => body };
}

describe("StateView visual tokens", () => {
  const ROSE_SURFACE_NAMES = [
    "permission_denied",
    "device_unavailable",
    "provider_blocked",
    "revoked",
    "expiry",
    "unsettled_usage",
    "recovery_rejected",
    "evaluation_failed",
    "expired_report",
  ] as const;
  const AMBER_SURFACE_NAMES = ["connection_lost", "cutoff"] as const;

  function surfaceFor(name: string): FailureSurface {
    const found = ALL_SURFACES.find((surface) => surface.surface === name);
    if (found === undefined) {
      throw new Error(`fixture missing for ${name}`);
    }
    return found;
  }

  it("styles rose surfaces with the static rose alert mapping", () => {
    for (const name of ROSE_SURFACE_NAMES) {
      expect(stateSurfaceTone(name)).toBe("rose");
      const { container, unmount } = render(
        <StateView surface={surfaceFor(name)} />,
      );
      const region = container.querySelector('[role="status"]');
      expect(region).not.toBeNull();
      expect(region?.className).toContain(
        STATE_SURFACE_TONE_CLASSES.rose.container,
      );
      expect(region?.className).toContain("rounded-xl");
      expect(region?.className).not.toContain("bg-amber-50");
      const actionButton = container.querySelector("[data-next-action]");
      expect(actionButton?.className).toContain("focus-visible:ring-2");
      expect(actionButton?.className).toContain(
        STATE_SURFACE_TONE_CLASSES.rose.action,
      );
      unmount();
    }
  });

  it("styles amber surfaces with the static amber alert mapping", () => {
    for (const name of AMBER_SURFACE_NAMES) {
      expect(stateSurfaceTone(name)).toBe("amber");
      const { container, unmount } = render(
        <StateView surface={surfaceFor(name)} />,
      );
      const region = container.querySelector('[role="status"]');
      expect(region?.className).toContain(
        STATE_SURFACE_TONE_CLASSES.amber.container,
      );
      expect(region?.className).not.toContain("bg-rose-50");
      unmount();
    }
  });

  it("fails closed to the neutral tone for an unrecognized surface", () => {
    expect(stateSurfaceTone("not_a_surface")).toBe("neutral");
    const { container } = render(
      <StateView
        surface={{ surface: "not_a_surface" } as unknown as FailureSurface}
      />,
    );
    const region = container.querySelector('[role="status"]');
    expect(region?.className).toContain(
      STATE_SURFACE_TONE_CLASSES.neutral.container,
    );
    expect(region?.className).not.toContain("bg-rose-50");
    expect(region?.className).not.toContain("bg-amber-50");
  });
});

describe("SetupView styled controls", () => {
  it("renders styled capture cards, native radio cards, inputs, and secondary buttons", () => {
    const { container } = render(
      <SetupView
        readiness={permittedReadiness()}
        sourceStates={setupSourceStates()}
      />,
    );

    const topic = screen.getByLabelText("Topic");
    expect(topic.className).toContain("rounded-lg");
    expect(topic.className).toContain("focus-visible:ring-2");
    expect(topic.className).toContain("focus-visible:ring-indigo-500");
    const preset = screen.getByLabelText("Interview preset (optional)");
    expect(preset.className).toContain("focus-visible:ring-indigo-500");

    const radios = Array.from(
      container.querySelectorAll<HTMLInputElement>('input[type="radio"]'),
    );
    expect(radios).toHaveLength(8);
    for (const radio of radios) {
      expect(radio.type).toBe("radio");
      expect(radio.name).not.toBe("");
      expect(radio.value).not.toBe("");
      expect(radio.className).toContain("focus-visible:ring-indigo-500");
      const card = radio.closest("label");
      expect(card?.className).toContain("rounded-lg");
      expect(card?.className).toContain("border");
    }
    expect(
      (
        screen.getByRole("radio", { name: "10 minutes" }) as HTMLInputElement
      ).closest("label")?.className,
    ).toContain("border-indigo-500");

    const captureList = container.querySelector(
      'ul[class*="sm:grid-cols-3"]',
    );
    expect(captureList).not.toBeNull();
    const captureCards = Array.from(
      container.querySelectorAll("li[data-source]"),
    );
    expect(captureCards).toHaveLength(3);
    for (const card of captureCards) {
      expect(card.className).toContain("rounded-xl");
      expect(card.className).toContain("border-slate-200");
    }
    expect(
      container.querySelector('[data-source-state="microphone"]')?.className,
    ).toContain("rounded-full");

    for (const kind of ["microphone", "camera", "screen"] as const) {
      const button = container.querySelector(
        `[data-capture-control="${kind}"]`,
      );
      expect(button?.className).toContain("border-slate-300");
      expect(button?.className).toContain("focus-visible:ring-2");
    }

    const disclosure = container.querySelector(
      '[data-disclosure-region="true"]',
    );
    expect(disclosure?.className).toContain("bg-slate-50");
    expect(disclosure?.className).toContain("rounded-xl");
  });

  it("renders the authoritative provider-blocked StateView with rose alert styling", () => {
    const { container } = render(
      <SetupView
        readiness={readinessDecision({
          state: "blocked",
          capturePermitted: false,
          reasonCodes: ["SIG_INVALID"],
        })}
        sourceStates={setupSourceStates()}
      />,
    );

    const blocked = container.querySelector('[data-readiness-blocked="true"]');
    const region = blocked?.querySelector('[role="status"]');
    expect(region).not.toBeNull();
    expect(region?.getAttribute("data-surface")).toBe("provider_blocked");
    expect(region?.className).toContain(
      STATE_SURFACE_TONE_CLASSES.rose.container,
    );
    expect(blocked?.textContent).toContain("Provider readiness blocked");
  });
});

describe("InterviewView styled dashboard", () => {
  it("uses tabular-nums, semantic badges, an amber warning banner, and a rose end control", () => {
    const { container } = renderInterview({
      limits: { warning: "time" },
      sourceStates: {
        microphone: "active",
        camera: "denied",
        screen: "unavailable",
      },
      connectionState: "connected",
      endAllowed: true,
    });

    for (const selector of [
      "[data-elapsed-seconds]",
      "[data-duration-seconds]",
      "[data-trusted-spend]",
      "[data-spend-cap]",
    ]) {
      expect(container.querySelector(selector)?.className).toContain(
        "tabular-nums",
      );
    }

    const warning = screen.getByRole("status", {
      name: "Session limit warning",
    });
    expect(warning.className).toContain("border-amber-300");
    expect(warning.className).toContain("bg-amber-50");

    expect(
      container.querySelector('[data-source-state="microphone"]')?.className,
    ).toContain("bg-emerald-50");
    expect(
      container.querySelector('[data-source-state="camera"]')?.className,
    ).toContain("bg-rose-50");
    expect(
      container.querySelector('[data-source-state="screen"]')?.className,
    ).toContain("bg-rose-50");
    expect(
      container.querySelector("[data-connection-state]")?.className,
    ).toContain("bg-emerald-50");

    const end = screen.getByRole("button", { name: "End interview" });
    expect(end.className).toContain("bg-rose-600");
    expect(end.className).toContain("hover:bg-rose-700");
    expect(end.className).toContain("disabled:bg-slate-200");
  });

  it("maps every declared source state and connection state to a semantic badge tone", () => {
    const sourceBadgeExpectations: ReadonlyArray<
      readonly [SourceState, string]
    > = [
      ["not_requested", "bg-slate-100"],
      ["requesting", "bg-indigo-50"],
      ["active", "bg-emerald-50"],
      ["denied", "bg-rose-50"],
      ["ended", "bg-slate-100"],
      ["unavailable", "bg-rose-50"],
      ["blocked", "bg-rose-50"],
    ];
    for (const [state, expected] of sourceBadgeExpectations) {
      const { container, unmount } = renderInterview({
        sourceStates: { camera: state },
      });
      expect(
        container.querySelector('[data-source-state="camera"]')?.className,
      ).toContain(expected);
      unmount();
    }

    const connectionBadgeExpectations: ReadonlyArray<
      readonly [ConnectionState, string]
    > = [
      ["not_started", "bg-slate-100"],
      ["connected", "bg-emerald-50"],
      ["degraded", "bg-amber-50"],
      ["lost", "bg-rose-50"],
    ];
    for (const [state, expected] of connectionBadgeExpectations) {
      const { container, unmount } = renderInterview({
        connectionState: state,
      });
      expect(
        container.querySelector("[data-connection-state]")?.className,
      ).toContain(expected);
      unmount();
    }
  });
});

describe("RehearsalApp provider-blocked dedupe", () => {
  it("renders the provider-blocked notice exactly once in setup", async () => {
    const blocked = readinessDecision({
      state: "blocked",
      capturePermitted: false,
      reasonCodes: ["SIG_INVALID"],
    });
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(jsonOk(blocked)));
    const { container } = render(<RehearsalApp />);

    await waitFor(() => {
      expect(screen.getAllByText("Provider readiness blocked")).toHaveLength(1);
    });
    expect(screen.getAllByRole("status")).toHaveLength(1);
    expect(
      container.querySelector('section[aria-label="Status notice"]'),
    ).toBeNull();
    expect(
      container.querySelector('[data-readiness-blocked="true"]')?.textContent,
    ).toContain("Provider readiness blocked");
  });

  it("renders exactly one provider-blocked notice when session creation fails in setup", async () => {
    const permitted = permittedReadiness();
    const fetchMock = vi.fn(async (input: string) => {
      if (input === "/api/readiness/check") {
        return jsonOk(permitted);
      }
      if (input === "/api/sessions") {
        return { ok: false, status: 503, json: async () => ({}) };
      }
      throw new Error(`unexpected fetch: ${input}`);
    });
    vi.stubGlobal("fetch", fetchMock);
    const { container } = render(<RehearsalApp />);

    const start = screen.getByRole("button", {
      name: "Start rehearsal",
    }) as HTMLButtonElement;
    await waitFor(() => expect(start.disabled).toBe(false));
    fireEvent.click(start);

    await waitFor(() => {
      expect(screen.getAllByText("Provider readiness blocked")).toHaveLength(1);
    });
    const notice = container.querySelector(
      'section[aria-label="Status notice"]',
    );
    expect(
      notice?.querySelector('[data-surface="provider_blocked"]'),
    ).not.toBeNull();
    expect(container.querySelector('[data-readiness-blocked="true"]')).toBeNull();
    expect(screen.getAllByRole("status")).toHaveLength(1);
  });

  it("keeps rendering other failure surfaces through the global StateView", async () => {
    vi.stubGlobal("fetch", vi.fn().mockRejectedValue(new Error("offline")));
    const { container } = render(<RehearsalApp />);

    await waitFor(() => {
      expect(screen.getByText("Connection lost")).toBeTruthy();
    });
    const notice = container.querySelector(
      'section[aria-label="Status notice"]',
    );
    expect(
      notice?.querySelector('[data-surface="connection_lost"]'),
    ).not.toBeNull();
  });

  it("keeps rendering provider_blocked through the global StateView outside setup", async () => {
    const permitted = permittedReadiness();
    const blocked = readinessDecision({
      state: "blocked",
      capturePermitted: false,
      reasonCodes: ["SIG_INVALID"],
    });
    let readinessChecks = 0;
    const fetchMock = vi.fn(async (input: string) => {
      if (input === "/api/readiness/check") {
        readinessChecks += 1;
        return jsonOk(readinessChecks === 1 ? permitted : blocked);
      }
      if (input === "/api/sessions") {
        return jsonOk({
          schema_version: "session.v1",
          sessionId: "session-1",
          phase: "admitted",
          bounds: { durationMinutes: 10, spendCapDollars: 3 },
          capability: "capability-1",
          capabilityExpiresAt: "2026-12-27T00:20:00.000Z",
          readiness: permitted,
          limits: limitView(),
        });
      }
      if (input.endsWith("/lifecycle")) {
        return jsonOk({
          schema_version: "session.v1",
          phase: "active",
          successor: "capability-2",
          limits: limitView(),
          settlementState: "none",
          allowedNextActions: [],
        });
      }
      throw new Error(`unexpected fetch: ${input}`);
    });
    vi.stubGlobal("fetch", fetchMock);
    const { container } = render(<RehearsalApp />);

    const start = screen.getByRole("button", {
      name: "Start rehearsal",
    }) as HTMLButtonElement;
    await waitFor(() => expect(start.disabled).toBe(false));
    fireEvent.click(start);
    await waitFor(() => {
      expect(
        screen.getByRole("heading", { name: "Active interview" }),
      ).toBeTruthy();
    });

    fireEvent.click(
      screen.getByRole("button", { name: "Recheck readiness" }),
    );
    await waitFor(() => {
      expect(screen.getByText("Provider readiness blocked")).toBeTruthy();
    });
    const notice = container.querySelector(
      'section[aria-label="Status notice"]',
    );
    expect(
      notice?.querySelector('[data-surface="provider_blocked"]'),
    ).not.toBeNull();
    expect(screen.getAllByText("Provider readiness blocked")).toHaveLength(1);
  });

  it("styles the rehearsal shell actions with primary and secondary treatments", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValue(jsonOk(permittedReadiness())),
    );
    render(<RehearsalApp />);

    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: "Recheck readiness" }),
      ).toBeTruthy();
    });
    expect(
      screen.getByRole("button", { name: "Start rehearsal" }).className,
    ).toContain("bg-indigo-600");
    expect(
      screen.getByRole("button", { name: "Recheck readiness" }).className,
    ).toContain("border-slate-300");
    expect(
      screen.getByRole("heading", { level: 1, name: "Rehearsal v4" }).className,
    ).toBe("text-2xl font-semibold");
  });
});
