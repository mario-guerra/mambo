/**
 * Rehearsal v5 — React binding for the participant orchestration controller
 * (MAMBO-57569-05-INTEGRATION).
 *
 * Keeps React hooks and browser timer wiring outside the presentational
 * `components/` tree. Server rendering uses the controller's fail-closed
 * initial state and performs no I/O; the first readiness request starts after
 * mount, and snapshot reconciliation polls at the contract interval.
 */

"use client";

import { useEffect, useState, useSyncExternalStore } from "react";

import {
  createRehearsalController,
  REHEARSAL_RECONCILIATION_INTERVAL_MS,
  type RehearsalController,
  type RehearsalControllerState,
} from "./rehearsal-controller";
import {
  createHttpRehearsalTransport,
  type RehearsalTransport,
} from "./rehearsal-transport";

export interface UseRehearsalAppOptions {
  readonly transport?: RehearsalTransport;
  readonly reconciliationIntervalMs?: number;
}

export interface RehearsalAppBinding {
  readonly controller: RehearsalController;
  readonly state: RehearsalControllerState;
}

export function useRehearsalApp(
  options: UseRehearsalAppOptions = {},
): RehearsalAppBinding {
  const [controller] = useState<RehearsalController>(() =>
    createRehearsalController({
      transport: options.transport ?? createHttpRehearsalTransport(),
    }),
  );

  useEffect(() => {
    controller.start();
  }, [controller]);

  const state = useSyncExternalStore(
    controller.subscribe,
    controller.getState,
    controller.getState,
  );

  const sessionId = state.session?.sessionId ?? null;
  const shouldPoll =
    sessionId !== null &&
    state.screen !== "report" &&
    state.surface === null;

  useEffect(() => {
    if (!shouldPoll || sessionId === null) {
      return;
    }
    const interval = window.setInterval(
      () => {
        void controller.refreshSnapshot();
      },
      options.reconciliationIntervalMs ??
        REHEARSAL_RECONCILIATION_INTERVAL_MS,
    );
    return () => {
      window.clearInterval(interval);
    };
  }, [
    controller,
    options.reconciliationIntervalMs,
    sessionId,
    shouldPoll,
  ]);

  return { controller, state };
}
