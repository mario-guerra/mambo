/**
 * VERIFIED-FACTS — MAMBO-4752-11-F2 (participant setup view and readiness
 * gate, component C10 setup).
 *
 * Facts read from the pinned-base tree 49df257 before authoring this module:
 *
 * - `CreateSessionRequest` contract shape: `lib/contracts/index.ts:57-64`
 *   (`schema_version`, `durationMinutes: 5 | 10 | 15` at `:59`,
 *   `spendCapDollars: 1 | 2 | 3 | 4 | 5` at `:60`, optional `presetId?: string`
 *   at `:61`, `topic: string` at `:62`, `sourceSelection: { camera: boolean;
 *   screen: boolean }` at `:63`). The architecture contract repeats the same
 *   shape with the documented defaults (`durationMinutes` default 10,
 *   `spendCapDollars` default 3, microphone required) at
 *   `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:283-289`.
 *   `CreateSessionRequestShape` below is the local presentation projection of
 *   that contract shape used to type `SetupSelection`.
 * - `ReadinessDecision` contract: `lib/contracts/index.ts:38-55`, with
 *   `capturePermitted` at `:42` and `reasonCodes: ReadinessReason[]` at `:43`.
 *   `capturePermitted` is consumed verbatim as opaque truth; this component
 *   never recomputes readiness. `CreateSessionRequest` validation in
 *   `app/api/sessions/route.ts:326-410` confirms the same request fields
 *   (non-empty topic, optional non-empty preset id, strict boolean
 *   `camera`/`screen`).
 * - `SourceState` contract union: `lib/contracts/index.ts:134-141`
 *   (`not_requested | requesting | active | denied | ended | unavailable |
 *   blocked`). Participant-facing source labels come from
 *   `sourceStateLabel` (`components/states/StateView.tsx:140-146`); the
 *   blocked readiness explanation reuses the committed `StateView`
 *   `provider_blocked` surface (`components/states/StateView.tsx:280-302`,
 *   `:457`), which renders the supplied `reasonCodes` verbatim.
 * - Bounds and defaults: `lib/spend/authority.ts:38` (`DurationMinutes`),
 *   `:41` (`SpendCapDollars`), `:184-187` (exactly 5/10/15 minutes and
 *   exactly $1-$5), and participant-facing dollar-only formatting at
 *   `:319-325`; epic AC-29 at
 *   `docs/epics/MAMBO-E-03-rehearsal-v4.md:250`.
 * - Disclosure content and ordering: epic `docs/epics/MAMBO-E-03-rehearsal-v4.md:50`
 *   (microphone, optional camera, optional screen, provider destination,
 *   purpose, transient processing, application retention windows, separately
 *   identified provider data-control posture; independent sources; required
 *   microphone), AC-02 at `:223`, and the setup sequence at
 *   `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:137-163`
 *   ("blocked ⇒ controls disabled, reason shown"; "Enable microphone" is the
 *   capture control).
 * - Test harness: `package.json:13` defines `test = vitest run` and `:14`
 *   defines `lint = eslint . --max-warnings=0 && tsc --noEmit`;
 *   `vitest.config.ts:28` collects `components/**\/*.test.{ts,tsx}` so the
 *   setup suite added to `components/views.test.tsx` runs under the
 *   registered command. `@testing-library/react` 16.3.3 and `jsdom` 31.3.0
 *   are already pinned at `package.json:24-25` and `:33`; no dependency is
 *   added.
 * - `.lockedfiles:5-18` protects none of `components/setup/**` or
 *   `components/views.test.tsx`; no locked file is touched.
 *
 * The component is presentational: every rendered readiness state, reason
 * code, source state, and selection is derived only from its props. It never
 * calls a server, reads a clock, stores media, or invents lifecycle state.
 * Its only local state is the interactive form draft seeded from
 * `initialSelection` (or the documented defaults 10 minutes and $3).
 */

"use client";

import { useId, useState, type ChangeEvent } from "react";

import type {
  CreateSessionRequest,
  ReadinessDecision,
  SourceState,
} from "../../lib/contracts";
import {
  StateView,
  sourceStateBadgeClass,
  sourceStateLabel,
} from "../states/StateView";

/** The three independent capture sources; microphone is required. */
export type SetupSourceKind = "microphone" | "camera" | "screen";

/** Declared once so every consumer iterates the same three values in order. */
export const SETUP_SOURCE_KINDS: readonly SetupSourceKind[] = Object.freeze([
  "microphone",
  "camera",
  "screen",
]);

/** Authoritative per-source state supplied by the caller. */
export type SetupSourceStates = Readonly<Record<SetupSourceKind, SourceState>>;

/**
 * Local projection of the `session.v1` `CreateSessionRequest` contract shape
 * (`lib/contracts/index.ts:57-64`), excluding only `schema_version`.
 */
type CreateSessionRequestShape = Pick<
  CreateSessionRequest,
  "topic" | "presetId" | "durationMinutes" | "spendCapDollars" | "sourceSelection"
>;

/**
 * Presentation selection for the setup controls: topic, optional preset,
 * supported duration and dollar spend-cap choices, and the independent
 * camera/screen selection (microphone is required and therefore not an
 * optional selection field).
 */
export type SetupSelection = {
  readonly topic: CreateSessionRequestShape["topic"];
  readonly presetId?: NonNullable<CreateSessionRequestShape["presetId"]>;
  readonly durationMinutes: CreateSessionRequestShape["durationMinutes"];
  readonly spendCapDollars: CreateSessionRequestShape["spendCapDollars"];
  readonly sourceSelection: Readonly<
    CreateSessionRequestShape["sourceSelection"]
  >;
};

/** Partial initial selection; omitted fields fall back to the defaults. */
export type InitialSetupSelection = {
  readonly topic?: string;
  readonly presetId?: string;
  readonly durationMinutes?: CreateSessionRequestShape["durationMinutes"];
  readonly spendCapDollars?: CreateSessionRequestShape["spendCapDollars"];
  readonly sourceSelection?: Partial<
    CreateSessionRequestShape["sourceSelection"]
  >;
};

type DurationChoice = CreateSessionRequestShape["durationMinutes"];
type SpendCapChoice = CreateSessionRequestShape["spendCapDollars"];

/** Authoritative duration choices: exactly 5, 10 and 15 minutes. */
const DURATION_CHOICES: readonly DurationChoice[] = Object.freeze([5, 10, 15]);

/** Authoritative spend-cap choices: exactly $1 through $5. */
const SPEND_CAP_CHOICES: readonly SpendCapChoice[] = Object.freeze([
  1, 2, 3, 4, 5,
]);

/** Documented defaults (`spec.md:283-289`, epic AC-29). */
const DEFAULT_DURATION_MINUTES: DurationChoice = 10;
const DEFAULT_SPEND_CAP_DOLLARS: SpendCapChoice = 3;

export type SetupViewProps = {
  /** Authoritative readiness decision; `capturePermitted` is opaque truth. */
  readonly readiness: ReadinessDecision;
  /** Authoritative per-source states displayed through `sourceStateLabel`. */
  readonly sourceStates: SetupSourceStates;
  /** Optional initial selection; omitted fields use the documented defaults. */
  readonly initialSelection?: InitialSetupSelection;
  /** Invoked with the complete next selection after any participant change. */
  readonly onSelectionChange?: (selection: SetupSelection) => void;
  /** Invoked with the source whose capture control a participant activates. */
  readonly onRequestSource?: (source: SetupSourceKind) => void;
};

function isDurationChoice(value: unknown): value is DurationChoice {
  return value === 5 || value === 10 || value === 15;
}

function isSpendCapChoice(value: unknown): value is SpendCapChoice {
  return value === 1 || value === 2 || value === 3 || value === 4 || value === 5;
}

function normalizeSelection(
  initial: InitialSetupSelection | undefined,
): SetupSelection {
  const topic = typeof initial?.topic === "string" ? initial.topic : "";
  const rawPresetId = initial?.presetId;
  const presetId =
    typeof rawPresetId === "string" && rawPresetId.length > 0
      ? rawPresetId
      : undefined;
  const durationMinutes = isDurationChoice(initial?.durationMinutes)
    ? initial.durationMinutes
    : DEFAULT_DURATION_MINUTES;
  const spendCapDollars = isSpendCapChoice(initial?.spendCapDollars)
    ? initial.spendCapDollars
    : DEFAULT_SPEND_CAP_DOLLARS;
  const camera = initial?.sourceSelection?.camera === true;
  const screen = initial?.sourceSelection?.screen === true;
  const sourceSelection = { camera, screen };
  if (presetId === undefined) {
    return { topic, durationMinutes, spendCapDollars, sourceSelection };
  }
  return { topic, presetId, durationMinutes, spendCapDollars, sourceSelection };
}

function sourceIsBusy(state: SourceState): boolean {
  return state === "active" || state === "requesting";
}

function withoutPreset(selection: SetupSelection): SetupSelection {
  return {
    topic: selection.topic,
    durationMinutes: selection.durationMinutes,
    spendCapDollars: selection.spendCapDollars,
    sourceSelection: {
      camera: selection.sourceSelection.camera,
      screen: selection.sourceSelection.screen,
    },
  };
}

/**
 * Presentational participant setup view. Renders the topic and optional
 * preset controls, the exact 5/10/15-minute duration and $1-$5 spend-cap
 * choices with defaults 10 and $3, the capture/retention/provider disclosures
 * before every capture control, the readiness-blocked explanation from the
 * supplied `reasonCodes`, and independent source selection/state and enable
 * controls. Capture controls are enabled only when the supplied
 * `readiness.capturePermitted === true` and the source is not already
 * `active` or `requesting`.
 */
export function SetupView({
  readiness,
  sourceStates,
  initialSelection,
  onSelectionChange,
  onRequestSource,
}: SetupViewProps) {
  const idPrefix = useId();
  const [selection, setSelection] = useState<SetupSelection>(() =>
    normalizeSelection(initialSelection),
  );
  const capturePermitted = readiness.capturePermitted === true;

  function commitSelection(next: SetupSelection): void {
    setSelection(next);
    onSelectionChange?.(next);
  }

  function handleTopicChange(event: ChangeEvent<HTMLInputElement>): void {
    commitSelection({ ...selection, topic: event.target.value });
  }

  function handlePresetChange(event: ChangeEvent<HTMLInputElement>): void {
    const value = event.target.value;
    commitSelection(
      value.length === 0 ? withoutPreset(selection) : { ...selection, presetId: value },
    );
  }

  function handleDurationChange(minutes: DurationChoice): void {
    if (selection.durationMinutes === minutes) return;
    commitSelection({ ...selection, durationMinutes: minutes });
  }

  function handleSpendCapChange(dollars: SpendCapChoice): void {
    if (selection.spendCapDollars === dollars) return;
    commitSelection({ ...selection, spendCapDollars: dollars });
  }

  function handleSourceSelectionChange(
    kind: "camera" | "screen",
    checked: boolean,
  ): void {
    commitSelection({
      ...selection,
      sourceSelection: { ...selection.sourceSelection, [kind]: checked },
    });
  }

  const providerDestination =
    readiness.binding.model.trim().length > 0 &&
    readiness.binding.transportContract.trim().length > 0
      ? `the configured provider (${readiness.binding.model} over ${readiness.binding.transportContract})`
      : "the configured provider";
  const providerPostureSummary = readiness.providerPosture.summary.trim();
  const providerPostureText =
    providerPostureSummary.length > 0
      ? providerPostureSummary
      : "not supplied by the readiness decision";

  const disclosures: readonly string[] = [
    "Microphone (required): audio is captured while the interview is active.",
    "Camera (optional): video is captured only when you select and enable the camera.",
    "Screen (optional): screen content is captured only when you select and enable screen sharing.",
    `Provider destination: captured media is relayed through the server-owned session channel to ${providerDestination}.`,
    "Purpose: captured media is used only to conduct this rehearsal interview and produce your feedback report.",
    "Transient processing: raw audio, video, screen content, sampled frames, and relay buffers are transient and are not stored in browser storage, server storage, reports, evidence records, or structured logs.",
    "Application retention: reports and evidence expire within 24 hours, and redacted operational records expire within 90 days.",
    `Provider data-control posture: ${providerPostureText}.`,
  ];

  return (
    <section
      aria-labelledby={`${idPrefix}-setup-heading`}
      className="max-w-3xl space-y-6"
    >
      <h1
        id={`${idPrefix}-setup-heading`}
        className="text-2xl font-semibold text-slate-900"
      >
        Set up your rehearsal
      </h1>

      <section
        aria-labelledby={`${idPrefix}-selection-heading`}
        className="space-y-4 rounded-xl border border-slate-200 bg-white p-6 shadow-sm"
      >
        <h2
          id={`${idPrefix}-selection-heading`}
          className="text-xl font-semibold text-slate-900"
        >
          Rehearsal setup
        </h2>
        <div>
          <label
            htmlFor={`${idPrefix}-topic`}
            className="block text-sm font-medium text-slate-700"
          >
            Topic
          </label>
          <input
            id={`${idPrefix}-topic`}
            name="topic"
            type="text"
            required
            autoComplete="off"
            placeholder="e.g. System design interview"
            value={selection.topic}
            onChange={handleTopicChange}
            className="mt-1 w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 placeholder:text-slate-400 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500"
          />
        </div>
        <div>
          <label
            htmlFor={`${idPrefix}-preset`}
            className="block text-sm font-medium text-slate-700"
          >
            Interview preset (optional)
          </label>
          <input
            id={`${idPrefix}-preset`}
            name="presetId"
            type="text"
            autoComplete="off"
            placeholder="e.g. Behavioral"
            value={selection.presetId ?? ""}
            onChange={handlePresetChange}
            className="mt-1 w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 placeholder:text-slate-400 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500"
          />
        </div>
        <fieldset>
          <legend className="text-sm font-medium text-slate-700">
            Duration
          </legend>
          <div className="mt-2 flex flex-wrap gap-2">
            {DURATION_CHOICES.map((minutes) => {
              const selected = selection.durationMinutes === minutes;
              return (
                <label
                  key={minutes}
                  className={
                    selected
                      ? "inline-flex cursor-pointer items-center gap-2 rounded-lg border border-indigo-500 bg-indigo-50 px-3 py-2 text-sm font-medium text-indigo-700"
                      : "inline-flex cursor-pointer items-center gap-2 rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm text-slate-700 hover:border-slate-400"
                  }
                >
                  <input
                    type="radio"
                    name={`${idPrefix}-duration`}
                    value={minutes}
                    checked={selected}
                    onChange={() => handleDurationChange(minutes)}
                    className="h-4 w-4 accent-indigo-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500 focus-visible:ring-offset-2"
                  />
                  {minutes} minutes
                </label>
              );
            })}
          </div>
        </fieldset>
        <fieldset>
          <legend className="text-sm font-medium text-slate-700">
            Spend cap (dollars)
          </legend>
          <div className="mt-2 flex flex-wrap gap-2">
            {SPEND_CAP_CHOICES.map((dollars) => {
              const selected = selection.spendCapDollars === dollars;
              return (
                <label
                  key={dollars}
                  className={
                    selected
                      ? "inline-flex cursor-pointer items-center gap-2 rounded-lg border border-indigo-500 bg-indigo-50 px-3 py-2 text-sm font-medium text-indigo-700"
                      : "inline-flex cursor-pointer items-center gap-2 rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm text-slate-700 hover:border-slate-400"
                  }
                >
                  <input
                    type="radio"
                    name={`${idPrefix}-spend-cap`}
                    value={dollars}
                    checked={selected}
                    onChange={() => handleSpendCapChange(dollars)}
                    className="h-4 w-4 accent-indigo-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500 focus-visible:ring-offset-2"
                  />
                  {`$${dollars}`}
                </label>
              );
            })}
          </div>
        </fieldset>
      </section>

      <section
        aria-labelledby={`${idPrefix}-disclosure-heading`}
        data-disclosure-region="true"
        className="rounded-xl border border-slate-200 bg-slate-50 p-5"
      >
        <h2
          id={`${idPrefix}-disclosure-heading`}
          className="text-xl font-semibold text-slate-900"
        >
          Before you enable capture
        </h2>
        <ul className="mt-3 list-disc space-y-1.5 pl-5 text-sm text-slate-700">
          {disclosures.map((disclosure, index) => (
            <li key={index}>{disclosure}</li>
          ))}
        </ul>
      </section>

      {!capturePermitted ? (
        <div data-readiness-blocked="true">
          <StateView surface={{ surface: "provider_blocked", readiness }} />
        </div>
      ) : null}

      <section
        aria-labelledby={`${idPrefix}-sources-heading`}
        className="space-y-3 rounded-xl border border-slate-200 bg-white p-6 shadow-sm"
      >
        <h2
          id={`${idPrefix}-sources-heading`}
          className="text-xl font-semibold text-slate-900"
        >
          Capture sources
        </h2>
        <p className="text-sm text-slate-600">
          Microphone is required for an interview. Camera and screen are
          independently optional.
        </p>
        <ul className="grid gap-4 sm:grid-cols-3">
          {SETUP_SOURCE_KINDS.map((kind) => {
            const state = sourceStates[kind];
            const sourceState = sourceStateLabel(state);
            const captureControlDisabled =
              !capturePermitted || sourceIsBusy(state);
            const label =
              kind === "microphone"
                ? "Microphone (required)"
                : kind === "camera"
                  ? "Camera (optional)"
                  : "Screen (optional)";
            return (
              <li
                key={kind}
                data-source={kind}
                className="rounded-xl border border-slate-200 bg-slate-50 p-4 shadow-sm"
              >
                <div>
                  {kind === "microphone" ? (
                    <label className="inline-flex items-center gap-2 text-sm font-medium text-slate-800">
                      <input
                        type="checkbox"
                        data-source-selection="microphone"
                        checked
                        disabled
                        readOnly
                        aria-required="true"
                        className="h-4 w-4 rounded border-slate-300 accent-indigo-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500"
                      />
                      {label}
                    </label>
                  ) : (
                    <label className="inline-flex items-center gap-2 text-sm font-medium text-slate-800">
                      <input
                        type="checkbox"
                        data-source-selection={kind}
                        checked={selection.sourceSelection[kind]}
                        disabled={captureControlDisabled}
                        onChange={(event) =>
                          handleSourceSelectionChange(kind, event.target.checked)
                        }
                        className="h-4 w-4 rounded border-slate-300 accent-indigo-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500 disabled:cursor-not-allowed disabled:opacity-50"
                      />
                      {label}
                    </label>
                  )}
                </div>
                <p className="mt-3 text-xs text-slate-500">
                  <span>Source state: </span>
                  <span
                    data-source-state={kind}
                    className={`inline-flex items-center rounded-full border px-2 py-0.5 text-xs font-medium ${sourceStateBadgeClass(state)}`}
                  >
                    {sourceState.label}
                  </span>
                </p>
                <button
                  type="button"
                  data-capture-control={kind}
                  disabled={captureControlDisabled}
                  onClick={() => onRequestSource?.(kind)}
                  className="mt-3 w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 text-sm font-medium text-slate-700 hover:bg-slate-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500 disabled:cursor-not-allowed disabled:bg-slate-100 disabled:text-slate-400"
                >
                  Enable {kind}
                </button>
              </li>
            );
          })}
        </ul>
      </section>
    </section>
  );
}
