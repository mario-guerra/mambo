/**
 * Rehearsal v5 participant entry point.
 *
 * Renders the participant setup surface (`SetupView`, C1) that every rehearsal
 * starts on, with local form state for the topic/preset fields, the duration
 * and spend-cap radios, and the per-source selection.
 *
 * Readiness is fail-closed: this lane delivers props-only views with no API
 * route wiring, so no server-side readiness decision has been granted. Capture
 * therefore stays refused (`capturePermitted: false`), every capture control
 * renders disabled, and `SetupView` remains the sole renderer of the one
 * blocked-provider notice. The page issues no fetch, storage, or capture API
 * calls; server-backed readiness rechecks, session start, and the interview,
 * state, and report surfaces are wired by the vertical-integration lane
 * (MAMBO-57569-05).
 */

"use client";

import { useState } from "react";

import {
  DEFAULT_DURATION_MINUTES,
  DEFAULT_SPEND_CAP_DOLLARS,
} from "../lib/contracts";
import type {
  DurationMinutes,
  ReadinessDecision,
  SourceKind,
  SourceSelections,
  SourceState,
  SpendCapDollars,
} from "../lib/contracts";
import { SetupView } from "../components/setup/SetupView";

/**
 * Readiness before any server verification: capture is refused and no
 * operating window is granted (`operatingWindowSeconds: 0`), so the setup
 * surface cannot enable capture on unverified configuration.
 */
const UNVERIFIED_READINESS: ReadinessDecision = {
  capturePermitted: false,
  reason: "unverifiable_configuration",
  checkedAtServer: "1970-01-01T00:00:00.000Z",
  validUntilServer: "1970-01-01T00:00:00.000Z",
  operatingWindowSeconds: 0,
};

/** Microphone is required; camera and screen start independently unselected. */
const INITIAL_SOURCE_SELECTIONS: SourceSelections = {
  microphone: true,
  camera: false,
  screen: false,
};

/** No capture source has been requested until readiness admits capture. */
const INITIAL_SOURCE_STATES: Record<SourceKind, SourceState> = {
  microphone: "not_requested",
  camera: "not_requested",
  screen: "not_requested",
};

export default function HomePage() {
  const [topic, setTopic] = useState("");
  const [preset, setPreset] = useState("");
  const [durationMinutes, setDurationMinutes] = useState<DurationMinutes>(
    DEFAULT_DURATION_MINUTES,
  );
  const [spendCapDollars, setSpendCapDollars] = useState<SpendCapDollars>(
    DEFAULT_SPEND_CAP_DOLLARS,
  );
  const [sourceSelections, setSourceSelections] = useState<SourceSelections>(
    INITIAL_SOURCE_SELECTIONS,
  );

  const handleSourceSelectionChange = (
    source: SourceKind,
    selected: boolean,
  ) => {
    setSourceSelections((current) => {
      if (current[source] === selected) {
        return current;
      }
      return { ...current, [source]: selected };
    });
  };

  return (
    <main className="min-h-screen">
      <header className="border-b border-slate-200 bg-white px-6 py-4">
        <p className="text-lg font-semibold text-slate-900">Rehearsal v5</p>
      </header>
      <SetupView
        topic={topic}
        preset={preset}
        durationMinutes={durationMinutes}
        spendCapDollars={spendCapDollars}
        sourceSelections={sourceSelections}
        sourceStates={INITIAL_SOURCE_STATES}
        readiness={UNVERIFIED_READINESS}
        onTopicChange={setTopic}
        onPresetChange={setPreset}
        onDurationChange={setDurationMinutes}
        onSpendCapChange={setSpendCapDollars}
        onSourceSelectionChange={handleSourceSelectionChange}
      />
    </main>
  );
}
