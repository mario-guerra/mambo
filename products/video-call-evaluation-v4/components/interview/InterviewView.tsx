/**
 * VERIFIED-FACTS — MAMBO-4752-11-F3 (active interview view, warnings, and
 * end action; component C10 active view).
 *
 * Facts read from the pinned-base tree 9b70bac before authoring this module:
 *
 * - `LimitView` contract shape: `lib/contracts/index.ts:124-131` declares
 *   `elapsedSeconds` (`:125`), `durationSeconds` (`:126`), `trustedSpendDollars`
 *   (`:127`), `spendCapDollars` (`:128`) and
 *   `warning: "none" | "time" | "spend" | "both"` (`:130`). The C6 authority
 *   already renders participant-facing amounts as dollar-only strings
 *   (`lib/spend/authority.ts:319` `formatDollars`, applied at `:539`), so the
 *   component prints the supplied strings verbatim and performs no money
 *   arithmetic.
 * - `SourceState` contract union: `lib/contracts/index.ts:134-141`
 *   (`not_requested | requesting | active | denied | ended | unavailable |
 *   blocked`). Participant-facing source labels come from the committed
 *   `sourceStateLabel` (`components/states/StateView.tsx:140-146`), which
 *   fails closed to `Unknown` for unrecognized runtime values.
 * - Connection status vocabulary: the rehearsal-v4 architecture names
 *   `ConnectionState` for C10 at
 *   `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:226`; the
 *   repository's committed connection-state vocabulary is
 *   `"not_started" | "connected" | "degraded" | "lost"`
 *   (`docs/tickets/01a2a939-049d-7552-bbe7-640ad83af06a/spec.md:252`). It is
 *   not yet declared in `lib/contracts/index.ts`, so `ConnectionState` is
 *   declared and exported here from that documented vocabulary.
 * - Warning trigger and announcement: epic
 *   `docs/epics/MAMBO-E-03-rehearsal-v4.md:114` (active view shows elapsed
 *   time, duration bound, trusted spend and cap in dollars, source state,
 *   warning state, connection state and end action) and `:115` (at 80% time
 *   or trusted spend the warning is visible and announced accessibly), AC-14
 *   at `:235` and AC-21 at `:242`. The warning is consumed verbatim; the 80%
 *   derivation belongs to the C6 authority and is never recomputed here.
 * - Test harness: `package.json:13` defines `test = vitest run` and `:14`
 *   defines `lint = eslint . --max-warnings=0 && tsc --noEmit`;
 *   `vitest.config.ts:28` collects `components/**\/*.test.{ts,tsx}` so the
 *   interview suite in `components/views.test.tsx` runs under the registered
 *   command. `@testing-library/react` 16.3.3, `jsdom` 31.3.0 and React 19 are
 *   already pinned (`package.json:19-20`, `:24-25`, `:33`); no dependency is
 *   added.
 * - `.lockedfiles:5-18` protects none of `components/**` or
 *   `components/views.test.tsx`; no locked file is touched.
 *
 * The component is presentational: every elapsed/duration value, dollar
 * amount, source state, connection state, warning and end-action gate is
 * rendered only from its props. It never reads a clock, runs a timer, calls a
 * server, or derives a limit, warning or cutoff locally.
 */

"use client";

import type { LimitView, SourceState } from "../../lib/contracts";
import { sourceStateLabel } from "../states/StateView";

/** The three independent capture sources shown on the active interview. */
export type InterviewSourceKind = "microphone" | "camera" | "screen";

/** Authoritative per-source state supplied by the caller. */
export type InterviewSourceStates = Readonly<
  Record<InterviewSourceKind, SourceState>
>;

/** Declared once so every consumer iterates the same three sources in order. */
export const INTERVIEW_SOURCE_KINDS: readonly InterviewSourceKind[] =
  Object.freeze(["microphone", "camera", "screen"]);

/**
 * Closed connection-status vocabulary supplied by the caller. Rendered exactly
 * as supplied; the view never infers or advances connection state.
 */
export type ConnectionState = "not_started" | "connected" | "degraded" | "lost";

const CONNECTION_STATE_LABELS: Readonly<Record<ConnectionState, string>> =
  Object.freeze({
    not_started: "Not started",
    connected: "Connected",
    degraded: "Degraded",
    lost: "Lost",
  });

const UNKNOWN_CONNECTION_STATE_LABEL = "Unknown";

/** Truthful participant-facing label for a supplied connection state. */
export function connectionStateLabel(state: ConnectionState): string {
  const label: string | undefined = CONNECTION_STATE_LABELS[state];
  if (label === undefined) {
    return UNKNOWN_CONNECTION_STATE_LABEL;
  }
  return label;
}

const WARNING_HEADINGS: Readonly<Record<string, string>> = Object.freeze({
  time: "Time is approaching the session duration limit.",
  spend: "Spend is approaching the session spend cap.",
});

const UNKNOWN_WARNING_TEXT =
  "The supplied limit warning state is not one of the declared warning states.";

/**
 * Format a supplied count of seconds as `mm:ss`. Only the supplied number is
 * used: no clock is read and no time is accumulated. A value that is not a
 * finite non-negative number renders the unavailable marker instead of an
 * invented time.
 */
export function formatInterviewClock(seconds: number): string {
  if (
    typeof seconds !== "number" ||
    !Number.isFinite(seconds) ||
    seconds < 0
  ) {
    return "--:--";
  }
  const wholeSeconds = Math.floor(seconds);
  const minutes = Math.floor(wholeSeconds / 60);
  const remainderSeconds = wholeSeconds % 60;
  return `${String(minutes).padStart(2, "0")}:${String(
    remainderSeconds,
  ).padStart(2, "0")}`;
}

/**
 * Truthful participant-facing dollar text for a supplied dollar amount. The
 * authority already supplies dollar-only strings; the component prints the
 * supplied text verbatim and never reformats or computes it.
 */
function dollarText(value: string): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    return "Unavailable";
  }
  return value.trim();
}

function warningMessages(warning: LimitView["warning"]): readonly string[] {
  switch (warning) {
    case "none":
      return [];
    case "time":
      return [WARNING_HEADINGS.time];
    case "spend":
      return [WARNING_HEADINGS.spend];
    case "both":
      return [WARNING_HEADINGS.time, WARNING_HEADINGS.spend];
    default:
      return [UNKNOWN_WARNING_TEXT];
  }
}

export type InterviewViewProps = {
  /** Authoritative limit view; consumed verbatim. */
  readonly limits: LimitView;
  /** Authoritative per-source states displayed through `sourceStateLabel`. */
  readonly sourceStates: InterviewSourceStates;
  /** Authoritative connection state rendered as supplied. */
  readonly connectionState: ConnectionState;
  /** Authoritative gate for the End action; never derived locally. */
  readonly endAllowed: boolean;
  /** Invoked when a participant activates the enabled End action. */
  readonly onEnd?: () => void;
};

/**
 * Presentational active interview view. Renders the supplied elapsed time and
 * duration, trusted spend and spend cap in dollars, each source state, the
 * supplied connection state, an accessible limit-warning live region, and an
 * End action enabled only when the caller supplies `endAllowed === true`.
 */
export function InterviewView({
  limits,
  sourceStates,
  connectionState,
  endAllowed,
  onEnd,
}: InterviewViewProps) {
  const warnings = warningMessages(limits.warning);
  const rawWarning = (limits as { readonly warning?: unknown }).warning;
  const dataWarning = typeof rawWarning === "string" ? rawWarning : "unknown";
  const rawConnection = connectionState as unknown;
  const dataConnection =
    typeof rawConnection === "string" ? rawConnection : "unknown";
  const endEnabled = endAllowed === true;

  return (
    <section
      aria-label="Active interview"
      className="max-w-xl rounded-md border border-gray-300 p-6"
    >
      <h2 className="text-xl font-semibold">Active interview</h2>

      <dl className="mt-3 grid grid-cols-2 gap-x-4 gap-y-1">
        <div>
          <dt className="font-medium">Elapsed time</dt>
          <dd data-elapsed-seconds={limits.elapsedSeconds}>
            {formatInterviewClock(limits.elapsedSeconds)}
          </dd>
        </div>
        <div>
          <dt className="font-medium">Duration</dt>
          <dd data-duration-seconds={limits.durationSeconds}>
            {formatInterviewClock(limits.durationSeconds)}
          </dd>
        </div>
        <div>
          <dt className="font-medium">Trusted spend</dt>
          <dd data-trusted-spend>{dollarText(limits.trustedSpendDollars)}</dd>
        </div>
        <div>
          <dt className="font-medium">Spend cap</dt>
          <dd data-spend-cap>{dollarText(limits.spendCapDollars)}</dd>
        </div>
      </dl>

      {warnings.length > 0 ? (
        <div
          role="status"
          aria-live="polite"
          aria-atomic="true"
          aria-label="Session limit warning"
          data-warning={dataWarning}
          className="mt-4 rounded border border-amber-400 bg-amber-50 p-3"
        >
          <ul className="list-disc pl-5">
            {warnings.map((message, index) => (
              <li key={`${dataWarning}-${index}`}>{message}</li>
            ))}
          </ul>
        </div>
      ) : null}

      <div className="mt-4">
        <h3 className="font-medium">Capture sources</h3>
        <ul aria-label="Capture sources">
          {INTERVIEW_SOURCE_KINDS.map((kind) => {
            const state = sourceStates[kind];
            const label = sourceStateLabel(state);
            return (
              <li key={kind} data-source={kind} className="mt-1">
                <span>{kind}: </span>
                <span data-source-state={kind}>{label.label}</span>
              </li>
            );
          })}
        </ul>
      </div>

      <p className="mt-4" data-connection={dataConnection}>
        <span>Connection: </span>
        <span data-connection-state>{connectionStateLabel(connectionState)}</span>
      </p>

      <button
        type="button"
        data-end-action
        disabled={!endEnabled}
        onClick={() => {
          if (endEnabled) {
            onEnd?.();
          }
        }}
        className="mt-4 rounded border border-gray-400 px-3 py-1 disabled:cursor-not-allowed disabled:opacity-50"
      >
        End interview
      </button>
    </section>
  );
}
