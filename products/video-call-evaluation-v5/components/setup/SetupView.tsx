/**
 * Presentational setup surface (C1).
 *
 * Renders topic/preset fields, duration and spend-cap radios, independent
 * camera/screen selections, the capture/retention disclosure callout,
 * readiness gating, responsive per-source cards with status badges, and the
 * sole blocked-provider notice. Capture controls stay disabled until
 * `readiness.capturePermitted === true`. The component holds no wiring,
 * storage, fetch, or capture API calls; it renders props and forwards
 * callbacks only.
 */

"use client";

import {
  EVIDENCE_TTL_HOURS,
  OPERATIONAL_RECORD_TTL_DAYS,
  REPORT_TTL_HOURS,
  SOURCE_KINDS,
  SUPPORTED_DURATION_MINUTES,
  SUPPORTED_SPEND_CAP_DOLLARS,
} from "../../lib/contracts";
import type {
  DurationMinutes,
  NextAction,
  ReadinessDecision,
  SourceKind,
  SourceSelections,
  SourceState,
  SpendCapDollars,
} from "../../lib/contracts";
import { AlertCard, SourceBadge, sourceKindLabel } from "../states";

const INPUT_CLASS =
  "w-full rounded-lg border border-slate-300 bg-white px-3 py-2 text-sm text-slate-900 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500";

const RADIO_CARD_CLASS =
  "flex cursor-pointer items-center gap-2 rounded-xl border border-slate-200 bg-white px-4 py-3 text-sm font-medium text-slate-700 focus-within:ring-2 focus-within:ring-indigo-500";

const SECONDARY_BUTTON_CLASS =
  "rounded-lg border border-slate-300 bg-white px-4 py-2 text-sm font-medium text-slate-800 hover:bg-slate-50 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500";

const PRIMARY_BUTTON_CLASS =
  "rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white hover:bg-indigo-700 disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-500 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500";

export interface SetupViewProps {
  topic: string;
  preset?: string;
  durationMinutes: DurationMinutes;
  spendCapDollars: SpendCapDollars;
  sourceSelections: SourceSelections;
  sourceStates: Record<SourceKind, SourceState>;
  readiness: ReadinessDecision;
  nextActions?: readonly NextAction[];
  onTopicChange?: (topic: string) => void;
  onPresetChange?: (preset: string) => void;
  onDurationChange?: (durationMinutes: DurationMinutes) => void;
  onSpendCapChange?: (spendCapDollars: SpendCapDollars) => void;
  onSourceSelectionChange?: (source: SourceKind, selected: boolean) => void;
  onEnableSource?: (source: SourceKind) => void;
  onRecheckReadiness?: () => void;
  onStart?: () => void;
  onNextAction?: (action: NextAction) => void;
}

interface SourceCardProps {
  kind: SourceKind;
  selected: boolean;
  state: SourceState;
  capturePermitted: boolean;
  onSelectionChange?: (source: SourceKind, selected: boolean) => void;
  onEnable?: (source: SourceKind) => void;
}

function SourceCard({
  kind,
  selected,
  state,
  capturePermitted,
  onSelectionChange,
  onEnable,
}: SourceCardProps) {
  const required = kind === "microphone";
  const label = sourceKindLabel(kind);
  const selectionDisabled = required || !capturePermitted;
  return (
    <div
      data-source-card={kind}
      className="rounded-xl border border-slate-200 bg-white p-4 shadow-sm"
    >
      <div className="flex items-start justify-between gap-2">
        <h3 className="text-sm font-semibold text-slate-900">{label}</h3>
        <SourceBadge sourceKind={kind} state={state} />
      </div>
      <p className="mt-1 text-xs text-slate-500">
        {required
          ? "Required for an interview rehearsal."
          : "Optional capture source; select independently."}
      </p>
      <label className="mt-3 flex items-center gap-2 text-sm text-slate-700">
        <input
          type="checkbox"
          name={`source-${kind}`}
          data-source-selection={kind}
          checked={required ? true : selected}
          disabled={selectionDisabled}
          onChange={(event) =>
            onSelectionChange?.(kind, event.target.checked)
          }
          className="h-4 w-4 accent-indigo-600"
        />
        <span>
          {required ? `${label} (required)` : `Select ${label.toLowerCase()}`}
        </span>
      </label>
      <button
        type="button"
        data-enable-source={kind}
        disabled={!capturePermitted}
        onClick={() => onEnable?.(kind)}
        className="mt-3 w-full rounded-lg border border-slate-300 bg-white px-3 py-1.5 text-sm font-medium text-slate-800 hover:bg-slate-50 disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-500 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500"
      >
        Enable {label.toLowerCase()}
      </button>
    </div>
  );
}

export function SetupView({
  topic,
  preset,
  durationMinutes,
  spendCapDollars,
  sourceSelections,
  sourceStates,
  readiness,
  nextActions,
  onTopicChange,
  onPresetChange,
  onDurationChange,
  onSpendCapChange,
  onSourceSelectionChange,
  onEnableSource,
  onRecheckReadiness,
  onStart,
  onNextAction,
}: SetupViewProps) {
  const capturePermitted = readiness.capturePermitted === true;
  return (
    <section
      aria-labelledby="setup-heading"
      className="mx-auto flex max-w-4xl flex-col gap-6 p-6"
    >
      <header>
        <h1 id="setup-heading" className="text-2xl font-semibold text-slate-900">
          Set up rehearsal
        </h1>
        <p className="mt-1 text-sm text-slate-700">
          Choose a topic, duration, spend cap, and capture sources before
          readiness verification.
        </p>
      </header>

      {capturePermitted ? (
        <p
          role="status"
          aria-live="polite"
          data-readiness="permitted"
          className="rounded-xl border border-emerald-200 bg-emerald-50 p-4 text-sm text-emerald-800"
        >
          Capture is permitted for the selected duration. Readiness was checked
          on the server.
        </p>
      ) : (
        <AlertCard
          tone="rose"
          role="alert"
          ariaLive="assertive"
          state="provider_blocked"
          title="Provider blocked"
          message={`Capture is blocked because provider readiness did not pass (${readiness.reason}). Capture controls stay disabled while readiness is blocked.`}
          nextActions={nextActions}
          onNextAction={onNextAction}
        />
      )}

      <div className="rounded-xl border border-slate-200 bg-white p-6 shadow-sm">
        <div className="flex flex-col gap-4">
          <div className="flex flex-col gap-2">
            <label
              htmlFor="setup-topic"
              className="text-sm font-medium text-slate-700"
            >
              Topic
            </label>
            <input
              id="setup-topic"
              name="topic"
              type="text"
              value={topic}
              onChange={(event) => onTopicChange?.(event.target.value)}
              className={INPUT_CLASS}
            />
          </div>

          <div className="flex flex-col gap-2">
            <label
              htmlFor="setup-preset"
              className="text-sm font-medium text-slate-700"
            >
              Interview preset (optional)
            </label>
            <input
              id="setup-preset"
              name="preset"
              type="text"
              value={preset ?? ""}
              onChange={(event) => onPresetChange?.(event.target.value)}
              className={INPUT_CLASS}
            />
          </div>

          <fieldset>
            <legend className="text-sm font-medium text-slate-700">
              Duration
            </legend>
            <div className="mt-2 flex flex-wrap gap-2">
              {SUPPORTED_DURATION_MINUTES.map((minutes) => (
                <label key={minutes} className={RADIO_CARD_CLASS}>
                  <input
                    type="radio"
                    name="duration-minutes"
                    value={minutes}
                    checked={durationMinutes === minutes}
                    onChange={() => onDurationChange?.(minutes)}
                    className="h-4 w-4 accent-indigo-600"
                  />
                  <span>{minutes} minutes</span>
                </label>
              ))}
            </div>
          </fieldset>

          <fieldset>
            <legend className="text-sm font-medium text-slate-700">
              Spend cap (USD)
            </legend>
            <div className="mt-2 flex flex-wrap gap-2">
              {SUPPORTED_SPEND_CAP_DOLLARS.map((dollars) => (
                <label key={dollars} className={RADIO_CARD_CLASS}>
                  <input
                    type="radio"
                    name="spend-cap-dollars"
                    value={dollars}
                    checked={spendCapDollars === dollars}
                    onChange={() => onSpendCapChange?.(dollars)}
                    className="h-4 w-4 accent-indigo-600"
                  />
                  <span>${dollars}</span>
                </label>
              ))}
            </div>
          </fieldset>
        </div>
      </div>

      <section
        aria-labelledby="setup-disclosure-heading"
        className="rounded-xl border border-slate-200 bg-slate-50 p-5"
      >
        <h2
          id="setup-disclosure-heading"
          className="text-base font-semibold text-slate-900"
        >
          Capture and retention disclosure
        </h2>
        <ul className="mt-3 list-disc space-y-2 pl-5 text-sm text-slate-700">
          <li>
            Microphone capture is required. Camera and screen capture are
            independently optional.
          </li>
          <li>
            Purpose: an audio interviewer conducts a bounded interview
            rehearsal; authorized visual context may support relevant
            follow-up questions.
          </li>
          <li>
            Provider destination: relayed media goes only through the
            server-owned provider transport. Provider credentials stay
            server-side.
          </li>
          <li>
            Transient processing: raw audio, video, screen content, sampled
            frames, and relay buffers are transient and are never persisted.
          </li>
          <li>
            Application retention: session evidence expires within{" "}
            {EVIDENCE_TTL_HOURS} hours and reports expire within{" "}
            {REPORT_TTL_HOURS} hours of creation; redacted operational records
            expire within {OPERATIONAL_RECORD_TTL_DAYS} days.
          </li>
          <li>
            Provider data-control posture: provider retention and data-control
            posture is verified separately; unsupported or unverifiable
            provider capability stays disabled.
          </li>
        </ul>
      </section>

      <section aria-labelledby="setup-sources-heading">
        <h2
          id="setup-sources-heading"
          className="text-base font-semibold text-slate-900"
        >
          Capture sources
        </h2>
        <div className="mt-4 grid gap-4 sm:grid-cols-3">
          {SOURCE_KINDS.map((kind) => (
            <SourceCard
              key={kind}
              kind={kind}
              selected={sourceSelections[kind]}
              state={sourceStates[kind]}
              capturePermitted={capturePermitted}
              onSelectionChange={onSourceSelectionChange}
              onEnable={onEnableSource}
            />
          ))}
        </div>
      </section>

      <div className="flex flex-wrap gap-3">
        <button
          type="button"
          data-action="recheck-readiness"
          onClick={() => onRecheckReadiness?.()}
          className={SECONDARY_BUTTON_CLASS}
        >
          Recheck readiness
        </button>
        <button
          type="button"
          data-action="start-rehearsal"
          disabled={!capturePermitted}
          onClick={() => onStart?.()}
          className={PRIMARY_BUTTON_CLASS}
        >
          Start rehearsal
        </button>
      </div>
    </section>
  );
}
