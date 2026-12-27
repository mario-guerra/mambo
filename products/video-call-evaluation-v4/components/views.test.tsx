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
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ReadinessDecision, SourceState } from "../lib/contracts";
import type { FailureSurface, NextActionKind } from "./states/StateView";
import { sourceStateLabel, StateView } from "./states/StateView";

afterEach(cleanup);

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
