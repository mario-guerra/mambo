/**
 * Rehearsal v5 — wired participant application shell
 * (MAMBO-57569-05-INTEGRATION).
 *
 * Maps the orchestration controller's route-backed state onto the existing
 * props-only `SetupView`, `InterviewView`, `StateView`, and `ReportView`
 * components. The shell holds no fetch, storage, capture, provider, media,
 * evaluation, spend, or retention logic and renders no readiness notice of
 * its own; `SetupView` remains the sole renderer of the blocked-provider
 * surface.
 */

"use client";

import { useRehearsalApp } from "../lib/integration/use-rehearsal-app";
import { SetupView } from "./setup/SetupView";
import { InterviewView } from "./interview/InterviewView";
import { StateView } from "./states";
import { ReportView } from "./report/ReportView";

const PENDING_CLASS =
  "rounded-xl border border-slate-200 bg-white p-4 text-sm text-slate-700";

export function RehearsalApp() {
  const { controller, state } = useRehearsalApp();
  const session = state.session;
  const snapshot = session?.snapshot ?? null;
  const bounds = snapshot?.bounds ?? session?.bounds ?? null;

  const endSessionDisabled =
    state.commandPending ||
    state.recoveryPending ||
    session === null ||
    session.capability === null ||
    (session.phase !== "created" && session.phase !== "active");

  const canRequestEvaluation =
    session !== null &&
    session.capability !== null &&
    !state.commandPending &&
    !state.recoveryPending &&
    (session.phase === "settled" || session.phase === "released");

  return (
    <div data-rehearsal-app="true" className="pb-12">
      {state.pendingMessage === null ? null : (
        <p
          role="status"
          aria-live="polite"
          data-pending="true"
          className={`mx-auto mt-4 max-w-4xl px-6 text-sm text-slate-700 ${PENDING_CLASS}`}
        >
          {state.pendingMessage}
        </p>
      )}
      {state.errorMessage === null ? null : (
        <p
          role="status"
          aria-live="polite"
          data-error="true"
          className="mx-auto mt-4 max-w-4xl px-6 text-sm text-rose-800"
        >
          {state.errorMessage}
        </p>
      )}

      {state.screen === "setup" ? (
        <SetupView
          topic={state.topic}
          preset={state.preset}
          durationMinutes={state.durationMinutes}
          spendCapDollars={state.spendCapDollars}
          sourceSelections={state.sourceSelections}
          sourceStates={state.sourceStates}
          readiness={state.readiness}
          nextActions={
            state.readiness.capturePermitted
              ? undefined
              : ["recheck_readiness"]
          }
          onTopicChange={controller.setTopic}
          onPresetChange={controller.setPreset}
          onDurationChange={controller.setDuration}
          onSpendCapChange={controller.setSpendCap}
          onSourceSelectionChange={controller.setSourceSelection}
          onRecheckReadiness={controller.recheckReadiness}
          onStart={() => {
            void controller.startSession();
          }}
          onNextAction={controller.handleNextAction}
        />
      ) : null}

      {state.screen === "interview" && session !== null && bounds !== null ? (
        <div>
          <InterviewView
            phase={session.phase}
            bounds={bounds}
            elapsedSeconds={snapshot?.elapsedSecondsServer ?? 0}
            trustedAccruedCents={snapshot?.trustedAccruedCents ?? 0}
            attributableInFlightCents={
              snapshot?.attributableInFlightCents ?? 0
            }
            warningReason={snapshot?.warningReason ?? "none"}
            limitState={snapshot?.limitState ?? "none"}
            connectionState={snapshot?.connectionStateHint ?? "closed"}
            sourceStates={state.sourceStates}
            endSessionDisabled={endSessionDisabled}
            onEndSession={() => {
              void controller.endSession();
            }}
          />
          {canRequestEvaluation ? (
            <div className="mx-auto flex max-w-4xl px-6">
              <button
                type="button"
                data-action="request-evaluation"
                onClick={() => {
                  void controller.requestEvaluation();
                }}
                className="rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white hover:bg-indigo-700 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500"
              >
                Request evaluation
              </button>
            </div>
          ) : null}
        </div>
      ) : null}

      {state.screen === "state" && state.surface !== null ? (
        <StateView
          surface={state.surface.surface}
          title={state.surface.title}
          message={state.surface.message}
          nextActions={state.surface.nextActions}
          onNextAction={controller.handleNextAction}
        />
      ) : null}

      {state.screen === "report" && state.report !== null ? (
        <ReportView report={state.report} evidence={state.evidence} />
      ) : null}
    </div>
  );
}
