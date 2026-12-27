/**
 * Presentational interview surface (C1).
 *
 * Renders authoritative time and spend readouts with tabular numerals and
 * dollar formatting from integer-cent props, amber warning/cutoff surfaces
 * with accessible roles and live regions, a connection-state surface, a
 * high-visibility rose end-session control, and per-source status badges.
 * No wiring, storage, fetch, or capture API calls live here.
 */

"use client";

import { SOURCE_KINDS } from "../../lib/contracts";
import type {
  ConnectionState,
  LimitState,
  Phase,
  SessionBounds,
  SourceKind,
  SourceState,
  WarningReason,
} from "../../lib/contracts";
import {
  AlertCard,
  SourceBadge,
  formatCentsAsDollars,
  formatClockSeconds,
  phaseLabel,
  warningReasonLabel,
} from "../states";

export interface InterviewViewProps {
  phase: Phase;
  bounds: SessionBounds;
  elapsedSeconds: number;
  trustedAccruedCents: number;
  attributableInFlightCents: number;
  warningReason: WarningReason;
  limitState: LimitState;
  connectionState: ConnectionState;
  sourceStates: Record<SourceKind, SourceState>;
  endSessionDisabled?: boolean;
  onEndSession?: () => void;
}

function warningMessage(reason: WarningReason): string {
  switch (reason) {
    case "time_80":
      return "80% of the selected duration has elapsed.";
    case "spend_80":
      return "80% of the selected spend cap has been reached.";
    case "both":
      return "80% of the selected duration and spend cap has been reached.";
    case "none":
    default:
      return "A usage warning threshold has been reached.";
  }
}

function ConnectionSurface({ state }: { state: ConnectionState }) {
  switch (state) {
    case "lost":
      return (
        <AlertCard
          tone="amber"
          role="alert"
          ariaLive="assertive"
          state="connection_lost"
          title="Connection lost"
          message="The provider connection was lost. Capture and relay have stopped."
        />
      );
    case "reconnecting":
      return (
        <AlertCard
          tone="amber"
          role="status"
          ariaLive="polite"
          state="connection_reconnecting"
          title="Reconnecting"
          message="The provider connection is reconnecting. Authoritative state is being reconciled."
        />
      );
    case "connected":
      return (
        <div
          role="status"
          aria-live="polite"
          data-connection-state="connected"
          className="rounded-xl border border-emerald-200 bg-emerald-50 p-5 text-emerald-900"
        >
          <p className="text-base font-semibold text-emerald-800">Connected</p>
          <p className="mt-1 text-sm text-emerald-700">
            The provider connection is connected.
          </p>
        </div>
      );
    case "closed":
      return (
        <div
          role="status"
          aria-live="polite"
          data-connection-state="closed"
          className="rounded-xl border border-slate-200 bg-slate-50 p-5 text-slate-900"
        >
          <p className="text-base font-semibold text-slate-800">Connection closed</p>
          <p className="mt-1 text-sm text-slate-700">
            The provider connection is closed.
          </p>
        </div>
      );
    default:
      return (
        <div
          role="status"
          aria-live="polite"
          data-connection-state="unknown"
          className="rounded-xl border border-slate-200 bg-slate-50 p-5 text-slate-900"
        >
          <p className="text-base font-semibold text-slate-800">Connection state unknown</p>
          <p className="mt-1 text-sm text-slate-700">
            No authoritative connection state was supplied.
          </p>
        </div>
      );
  }
}

export function InterviewView({
  phase,
  bounds,
  elapsedSeconds,
  trustedAccruedCents,
  attributableInFlightCents,
  warningReason,
  limitState,
  connectionState,
  sourceStates,
  endSessionDisabled = false,
  onEndSession,
}: InterviewViewProps) {
  const showCutoff = limitState === "cutoff";
  const showWarning =
    !showCutoff && (limitState === "warning" || warningReason !== "none");
  const warningDetail =
    warningReason === "none"
      ? warningMessage(warningReason)
      : `${warningReasonLabel(warningReason)}.`;

  return (
    <section
      aria-labelledby="interview-heading"
      className="mx-auto flex max-w-4xl flex-col gap-6 p-6"
    >
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1
            id="interview-heading"
            className="text-2xl font-semibold text-slate-900"
          >
            Active rehearsal
          </h1>
          <p className="mt-1 text-sm text-slate-700">
            Authoritative phase:{" "}
            <span data-phase={phase} className="font-medium text-slate-900">
              {phaseLabel(phase)}
            </span>
          </p>
        </div>
        <button
          type="button"
          data-action="end-session"
          disabled={endSessionDisabled}
          onClick={() => onEndSession?.()}
          className="rounded-lg bg-rose-600 px-4 py-2 text-sm font-semibold text-white hover:bg-rose-700 disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-500 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-rose-500"
        >
          End session
        </button>
      </header>

      <ConnectionSurface state={connectionState} />

      {showWarning ? (
        <AlertCard
          tone="amber"
          role="status"
          ariaLive="polite"
          state="warning"
          title="Usage warning"
          message={warningDetail}
        />
      ) : null}

      {showCutoff ? (
        <AlertCard
          tone="amber"
          role="alert"
          ariaLive="assertive"
          state="cutoff"
          title="Session cutoff"
          message="The selected duration or spend cap was reached. Capture and relay have stopped."
        />
      ) : null}

      <div className="grid gap-4 sm:grid-cols-2">
        <div className="rounded-xl border border-slate-200 bg-white p-6 shadow-sm">
          <h2 className="text-sm font-medium text-slate-500">Elapsed time</h2>
          <p className="mt-1 text-2xl font-semibold text-slate-900">
            <span className="tabular-nums" data-readout="elapsed">
              {formatClockSeconds(elapsedSeconds)}
            </span>
            <span className="text-base font-normal text-slate-500"> of </span>
            <span className="tabular-nums" data-readout="duration">
              {formatClockSeconds(bounds.durationMinutes * 60)}
            </span>
          </p>
        </div>

        <div className="rounded-xl border border-slate-200 bg-white p-6 shadow-sm">
          <h2 className="text-sm font-medium text-slate-500">Trusted spend</h2>
          <p className="mt-1 text-2xl font-semibold text-slate-900">
            <span className="tabular-nums" data-readout="trusted-spend">
              {formatCentsAsDollars(trustedAccruedCents)}
            </span>
            <span className="text-base font-normal text-slate-500"> of </span>
            <span className="tabular-nums" data-readout="spend-cap">
              {formatCentsAsDollars(bounds.spendCapCents)}
            </span>
          </p>
          <p className="mt-1 text-sm text-slate-500">
            Attributable in-flight:{" "}
            <span className="tabular-nums" data-readout="in-flight-spend">
              {formatCentsAsDollars(attributableInFlightCents)}
            </span>
          </p>
        </div>
      </div>

      <section
        aria-labelledby="interview-sources-heading"
        className="rounded-xl border border-slate-200 bg-white p-6 shadow-sm"
      >
        <h2
          id="interview-sources-heading"
          className="text-base font-semibold text-slate-900"
        >
          Capture sources
        </h2>
        <div className="mt-3 flex flex-wrap gap-2">
          {SOURCE_KINDS.map((kind) => (
            <SourceBadge
              key={kind}
              sourceKind={kind}
              state={sourceStates[kind]}
            />
          ))}
        </div>
      </section>
    </section>
  );
}
