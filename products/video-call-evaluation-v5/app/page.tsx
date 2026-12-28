/**
 * Rehearsal v5 participant entry point (MAMBO-57569-05-INTEGRATION).
 *
 * Renders the complete wired participant application through `RehearsalApp`.
 * The shell starts from a fail-closed readiness state, performs no network
 * request during server rendering, and connects setup, interview, truthful
 * state surfaces, and report views to the live API routes. All readiness,
 * session, command, recovery, snapshot, relay, and report route access is
 * owned by the orchestration layer; `SetupView` remains the sole renderer of
 * the blocked-provider notice.
 */

import { RehearsalApp } from "../components/RehearsalApp";

export default function HomePage() {
  return (
    <main className="min-h-screen">
      <header className="border-b border-slate-200 bg-white px-6 py-4">
        <p className="text-lg font-semibold text-slate-900">Rehearsal v5</p>
      </header>
      <RehearsalApp />
    </main>
  );
}
