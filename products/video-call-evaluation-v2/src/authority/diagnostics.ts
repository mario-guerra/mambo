import { redactCapability, sessionIdSchema, type DenialReason, type LifecycleState, type RedactedCapability, type SessionId } from "./schemas";
import { getAuthorityState } from "./state";

export type DiagnosticsSnapshotResult =
  | { ok: true; lifecycle: LifecycleState; capabilities: RedactedCapability[] }
  | { ok: false; reason: DenialReason };

/**
 * Capability-redacted diagnostic snapshot of a session: every capability
 * record ever issued for it, with `token` stripped and replaced by
 * `tokenRedacted: true`. Safe to log, assert against, or embed in a
 * report -- never includes a raw credential (MAMBO-7528-02-01 "Capability
 * redaction from typed outcomes, errors, snapshots, diagnostics, and
 * assertions").
 */
export function getDiagnosticsSnapshot(sessionId: SessionId): DiagnosticsSnapshotResult {
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };
  const capabilities: RedactedCapability[] = [];
  for (const record of session.capabilitiesByToken.values()) {
    capabilities.push(redactCapability(record));
  }
  return { ok: true, lifecycle: session.lifecycle, capabilities };
}
