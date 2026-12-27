"use client";

import { useCallback, useEffect, useState } from "react";

import type {
  CreateSessionResponse,
  LifecycleMutationResponse,
  LimitView,
  Phase,
  ReadinessDecision,
  Report,
  SessionSnapshot,
} from "../lib/contracts";
import {
  InterviewView,
  type ConnectionState,
} from "./interview/InterviewView";
import {
  SetupView,
  type SetupSelection,
  type SetupSourceKind,
  type SetupSourceStates,
} from "./setup/SetupView";
import {
  StateView,
  type FailureSurface,
  type NextActionKind,
} from "./states/StateView";

const INITIAL_SELECTION: SetupSelection = {
  topic: "",
  durationMinutes: 10,
  spendCapDollars: 3,
  sourceSelection: { camera: false, screen: false },
};

const INITIAL_SOURCE_STATES: SetupSourceStates = {
  microphone: "not_requested",
  camera: "not_requested",
  screen: "not_requested",
};

const PENDING_READINESS: ReadinessDecision = {
  schema_version: "readiness.v1",
  decisionId: "pending-initial-check",
  state: "blocked",
  capturePermitted: false,
  reasonCodes: ["CONFIG_UNVERIFIABLE"],
  evaluatedAt: "1970-01-01T00:00:00.000Z",
  validUntil: "1970-01-01T00:00:00.000Z",
  window: { durationMinutes: 10, settlementGraceMinutes: 5 },
  binding: {
    org: "unverified",
    project: "unverified",
    model: "gpt-realtime",
    transportContract: "server-owned-websocket.v1",
  },
  providerPosture: {
    summary:
      "Checking server-owned provider readiness and deployment attestation...",
  },
  policyVersion: "readiness.v1",
};

const INITIAL_LIMITS: LimitView = {
  elapsedSeconds: 0,
  durationSeconds: 600,
  trustedSpendDollars: "$0.00",
  spendCapDollars: "$3.00",
  inFlightAttributableDollars: "$0.00",
  warning: "none",
  cutoffReached: false,
};

export function RehearsalApp() {
  const [selection, setSelection] = useState<SetupSelection>(INITIAL_SELECTION);
  const [readiness, setReadiness] =
    useState<ReadinessDecision>(PENDING_READINESS);
  const [readinessLoading, setReadinessLoading] = useState(true);
  const [sourceStates, setSourceStates] = useState<SetupSourceStates>(
    INITIAL_SOURCE_STATES,
  );
  const [sessionId, setSessionId] = useState<string | null>(null);
  const [capability, setCapability] = useState<string | null>(null);
  const [phase, setPhase] = useState<Phase | "setup">("setup");
  const [limits, setLimits] = useState<LimitView>(INITIAL_LIMITS);
  const [connectionState, setConnectionState] =
    useState<ConnectionState>("not_started");
  const [failureSurface, setFailureSurface] = useState<FailureSurface | null>(
    null,
  );
  const [report, setReport] = useState<Report | null>(null);
  const [busy, setBusy] = useState(false);

  const checkReadiness = useCallback(
    async (durationMinutes: 5 | 10 | 15) => {
      setReadinessLoading(true);
      try {
        const res = await fetch("/api/readiness/check", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            schema_version: "readiness.v1",
            durationMinutes,
          }),
        });
        if (res.ok) {
          const data = (await res.json()) as ReadinessDecision;
          setReadiness(data);
          if (!data.capturePermitted) {
            setFailureSurface({ surface: "provider_blocked", readiness: data });
          } else {
            setFailureSurface((prev) =>
              prev?.surface === "provider_blocked" ? null : prev,
            );
          }
        }
      } catch {
        setFailureSurface({ surface: "connection_lost" });
      } finally {
        setReadinessLoading(false);
      }
    },
    [],
  );

  useEffect(() => {
    let cancelled = false;
    fetch("/api/readiness/check", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        schema_version: "readiness.v1",
        durationMinutes: selection.durationMinutes,
      }),
    })
      .then(async (res) => {
        if (cancelled) return;
        if (res.ok) {
          const data = (await res.json()) as ReadinessDecision;
          if (cancelled) return;
          setReadiness(data);
          if (!data.capturePermitted) {
            setFailureSurface({ surface: "provider_blocked", readiness: data });
          } else {
            setFailureSurface((prev) =>
              prev?.surface === "provider_blocked" ? null : prev,
            );
          }
        }
      })
      .catch(() => {
        if (!cancelled) {
          setFailureSurface({ surface: "connection_lost" });
        }
      })
      .finally(() => {
        if (!cancelled) {
          setReadinessLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [selection.durationMinutes]);

  const handleSelectionChange = useCallback((next: SetupSelection) => {
    setSelection(next);
  }, []);

  const handleRequestSource = useCallback((source: SetupSourceKind) => {
    setSourceStates((prev) => ({
      ...prev,
      [source]: readiness.capturePermitted ? "requesting" : "blocked",
    }));
  }, [readiness.capturePermitted]);

  const handleCreateAndStart = useCallback(async () => {
    if (!readiness.capturePermitted || busy) return;
    setBusy(true);
    try {
      const createRes = await fetch("/api/sessions", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          schema_version: "session.v1",
          durationMinutes: selection.durationMinutes,
          spendCapDollars: selection.spendCapDollars,
          ...(selection.presetId ? { presetId: selection.presetId } : {}),
          topic: selection.topic.trim() || "General interview rehearsal",
          sourceSelection: selection.sourceSelection,
        }),
      });
      if (!createRes.ok) {
        setFailureSurface({
          surface: "provider_blocked",
          readiness,
        });
        return;
      }
      const created = (await createRes.json()) as CreateSessionResponse;
      setSessionId(created.sessionId);
      setCapability(created.capability);
      setLimits(created.limits);
      setPhase(created.phase);

      const startRes = await fetch(
        `/api/sessions/${encodeURIComponent(created.sessionId)}/lifecycle`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            schema_version: "session.v1",
            capability: created.capability,
            action: "start",
          }),
        },
      );
      if (startRes.ok) {
        const started = (await startRes.json()) as LifecycleMutationResponse;
        setPhase(started.phase);
        setCapability(started.successor);
        setLimits(started.limits);
        setConnectionState("connected");
        setFailureSurface(null);
      }
    } catch {
      setFailureSurface({ surface: "connection_lost" });
    } finally {
      setBusy(false);
    }
  }, [busy, readiness, selection]);

  const handleEndSession = useCallback(async () => {
    if (!sessionId || !capability || busy) return;
    setBusy(true);
    try {
      const endRes = await fetch(
        `/api/sessions/${encodeURIComponent(sessionId)}/lifecycle`,
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            schema_version: "session.v1",
            capability,
            action: "end",
          }),
        },
      );
      if (endRes.ok) {
        const ended = (await endRes.json()) as LifecycleMutationResponse;
        setPhase(ended.phase);
        setCapability(ended.successor);
        setLimits(ended.limits);
        setConnectionState("not_started");
        if (ended.phase === "report_ready") {
          const reportRes = await fetch(
            `/api/sessions/${encodeURIComponent(sessionId)}/report`,
          );
          if (reportRes.ok) {
            setReport((await reportRes.json()) as Report);
          }
        }
      }
    } catch {
      setFailureSurface({ surface: "connection_lost" });
    } finally {
      setBusy(false);
    }
  }, [busy, capability, sessionId]);

  useEffect(() => {
    if (!sessionId || phase !== "active") return;
    const timer = setInterval(() => {
      void (async () => {
        try {
          const snapRes = await fetch(
            `/api/sessions/${encodeURIComponent(sessionId)}/snapshot`,
          );
          if (!snapRes.ok) return;
          const snap = (await snapRes.json()) as SessionSnapshot;
          setPhase(snap.phase);
          setLimits(snap.limits);
          if (snap.limits.cutoffReached) {
            setFailureSurface({ surface: "cutoff" });
          }
        } catch {
          setConnectionState("degraded");
        }
      })();
    }, 5_000);
    return () => clearInterval(timer);
  }, [phase, sessionId]);

  const handleStateAction = useCallback(
    (action: NextActionKind) => {
      if (action === "start_new_rehearsal" || action === "leave") {
        setSessionId(null);
        setCapability(null);
        setPhase("setup");
        setReport(null);
        setSourceStates(INITIAL_SOURCE_STATES);
        void checkReadiness(selection.durationMinutes);
      } else if (action === "retry_connection") {
        void checkReadiness(selection.durationMinutes);
      }
    },
    [checkReadiness, selection.durationMinutes],
  );

  // SetupView already renders the authoritative provider_blocked StateView
  // when setup is blocked (`!readiness.capturePermitted`); suppress only that
  // duplicate global notice. A provider_blocked surface that arises while
  // capture is permitted (for example a failed POST /api/sessions) must keep
  // rendering through the global StateView, and so must any surface outside
  // setup.
  const providerBlockedInSetup =
    phase === "setup" &&
    failureSurface?.surface === "provider_blocked" &&
    !readiness.capturePermitted;

  return (
    <main className="mx-auto max-w-4xl space-y-6 bg-slate-50 p-6 md:p-10">
      <header className="flex flex-wrap items-center justify-between gap-4 border-b border-slate-200 pb-4">
        <div>
          <h1 className="text-2xl font-semibold">Rehearsal v4</h1>
          <p className="text-sm text-slate-600">
            Interview rehearsal with server-owned readiness, spend bounds, and
            transient media controls.
          </p>
        </div>
        <div className="flex items-center gap-3">
          <span className="rounded-full border border-slate-200 bg-white px-3 py-1 text-xs font-semibold uppercase tracking-wide text-slate-700">
            Phase: {phase}
          </span>
          <button
            type="button"
            onClick={() => void checkReadiness(selection.durationMinutes)}
            disabled={readinessLoading}
            className="rounded-lg border border-slate-300 bg-white px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500 disabled:cursor-not-allowed disabled:opacity-50"
          >
            {readinessLoading ? "Checking readiness..." : "Recheck readiness"}
          </button>
        </div>
      </header>

      {phase === "setup" ? (
        <section className="space-y-6">
          <SetupView
            readiness={readiness}
            sourceStates={sourceStates}
            initialSelection={selection}
            onSelectionChange={handleSelectionChange}
            onRequestSource={handleRequestSource}
          />
          <div className="flex flex-wrap items-center gap-4">
            <button
              type="button"
              onClick={() => void handleCreateAndStart()}
              disabled={!readiness.capturePermitted || busy}
              className="rounded-lg bg-indigo-600 px-4 py-2 text-sm font-semibold text-white shadow-sm hover:bg-indigo-700 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-indigo-500 focus-visible:ring-offset-2 disabled:cursor-not-allowed disabled:bg-slate-200 disabled:text-slate-500"
            >
              {busy ? "Starting rehearsal..." : "Start rehearsal"}
            </button>
            {!readiness.capturePermitted ? (
              <span className="text-xs text-slate-500">
                Start stays disabled until server readiness permits capture.
              </span>
            ) : null}
          </div>
        </section>
      ) : (
        <InterviewView
          limits={limits}
          sourceStates={sourceStates}
          connectionState={connectionState}
          endAllowed={phase === "active" && !busy}
          onEnd={() => void handleEndSession()}
        />
      )}

      {failureSurface && !providerBlockedInSetup ? (
        <section aria-label="Status notice">
          <StateView surface={failureSurface} onAction={handleStateAction} />
        </section>
      ) : null}

      {report ? (
        <section className="space-y-2 rounded-xl border border-slate-200 bg-white p-6 shadow-sm">
          <h2 className="text-lg font-semibold text-slate-900">
            Rehearsal Report
          </h2>
          <p className="text-xs text-slate-600">{report.rehearsalDisclaimer}</p>
          <p className="text-xs text-slate-600">{report.fairnessBoundary}</p>
        </section>
      ) : null}
    </main>
  );
}
