import { randomUUID } from "node:crypto";
import type { Clock } from "../readiness/clock";
import { hashOpaqueCredential, type CredentialAuthority } from "./credentialAuthority";
import type {
  CapabilityRecord,
  CapabilityScope,
  LifecycleAuditEvent,
  MediaSelection,
  RecoveryAuthorityRecord,
  SessionSnapshot,
} from "./types";

/**
 * Internal persisted session row. Deliberately carries no raw capability
 * or recovery-cookie value anywhere (MAMBO-69249-04-01 Technical step 4:
 * "without exposing raw secrets"; step 6: "persist only capability hashes
 * and non-secret derivation metadata").
 */
type SessionRow = {
  sessionId: string;
  topic: string;
  preset?: "behavioral" | "technical" | "portfolio";
  maxDurationSeconds: number;
  maxSpendCents: number;
  mediaSelection: MediaSelection;
  reservedCents: number;
  accruedTrustedCents: number;
  settledCents?: number;
  /** The authoritative supporting-verification-decision expiry recorded at admission (MAMBO-69249-04-01 Technical step 5). */
  supportingVerificationExpiresAt: string;
  createdAt: string;
};

export type CreateSessionInput = {
  topic: string;
  preset?: "behavioral" | "technical" | "portfolio";
  maxDurationSeconds: number;
  maxSpendCents: number;
  mediaSelection: MediaSelection;
  supportingVerificationExpiresAt: string;
  now: string;
};

export type CreateSessionOutcome =
  | { ok: true; snapshot: SessionSnapshot; capability: string; recoveryCookie: string; recoveryExpiresAt: string }
  | { ok: false; reason: "derivation_key_unavailable" };

export type ConsumeCapabilityOutcome =
  | { ok: true; successorHash: string; successor: { value: string; expiresAt: string; generation: number } }
  | { ok: false; reason: "unknown_capability" | "already_consumed" | "expired" | "cross_session" | "derivation_key_unavailable" };

export type RecoveryOutcome =
  | { ok: true; snapshot: SessionSnapshot; capability: string | null }
  | { ok: false; reason: "missing" | "malformed" | "unknown" | "expired" | "revoked" | "cross_session" };

/**
 * The atomic in-memory repository boundary (MAMBO-69249-04-01 Technical
 * step 4). Every method here runs to completion synchronously before
 * awaiting anything, so two calls issued concurrently (e.g. via
 * `Promise.all`) can never interleave their read-check-write sections:
 * JavaScript's run-to-completion semantics make this the atomic boundary
 * the ticket requires without a separate lock primitive. Production
 * persistence (a real database) is explicitly out of scope for this
 * ticket (`MAMBO-69249-04.md` §5 "Permitted new dependencies": "an
 * in-memory repository ... [is] permitted").
 */
export class InMemorySessionRepository {
  private readonly sessions = new Map<string, SessionRow>();
  /** Every capability ever issued for a session, newest last; the current head is the single non-consumed entry. */
  private readonly capabilitiesBySession = new Map<string, CapabilityRecord[]>();
  private readonly recoveryBySession = new Map<string, RecoveryAuthorityRecord>();
  private readonly auditEvents: LifecycleAuditEvent[] = [];

  constructor(
    private readonly credentialAuthority: CredentialAuthority,
    private readonly idGenerator: () => string = randomUUID,
  ) {}

  private currentCapability(sessionId: string): CapabilityRecord | undefined {
    const chain = this.capabilitiesBySession.get(sessionId);
    if (!chain || chain.length === 0) {
      return undefined;
    }
    return chain[chain.length - 1];
  }

  private snapshotOf(row: SessionRow, capability?: string): SessionSnapshot {
    return {
      sessionId: row.sessionId,
      phase: "active",
      elapsedSeconds: 0,
      maxDurationSeconds: row.maxDurationSeconds,
      reservedCents: row.reservedCents,
      accruedTrustedCents: row.accruedTrustedCents,
      ...(row.settledCents !== undefined ? { settledCents: row.settledCents } : {}),
      limitState: "normal",
      ...(capability !== undefined ? { capability } : {}),
    };
  }

  /**
   * Creates a session, its exact reservation, and its initial
   * `"active_control"` lifecycle capability as one atomic unit. Returns
   * the raw capability and recovery-cookie values exactly once: no
   * subsequent read of this repository can ever recover them except
   * through `recoverCurrentHead`'s deterministic re-derivation of the
   * still-current capability.
   */
  createSession(input: CreateSessionInput): CreateSessionOutcome {
    const sessionId = this.idGenerator();
    const capabilityIssue = this.credentialAuthority.issueCapability({
      sessionId,
      generation: 0,
      scope: "active_control",
      expiresAt: input.supportingVerificationExpiresAt,
    });
    if (!capabilityIssue.ok) {
      return { ok: false, reason: "derivation_key_unavailable" };
    }
    const recoveryIssue = this.credentialAuthority.issueRecoveryCookie({
      sessionId,
      expiresAt: input.supportingVerificationExpiresAt,
    });
    if (!recoveryIssue.ok) {
      return { ok: false, reason: "derivation_key_unavailable" };
    }

    const row: SessionRow = {
      sessionId,
      topic: input.topic,
      preset: input.preset,
      maxDurationSeconds: input.maxDurationSeconds,
      maxSpendCents: input.maxSpendCents,
      mediaSelection: input.mediaSelection,
      reservedCents: input.maxSpendCents,
      accruedTrustedCents: 0,
      supportingVerificationExpiresAt: input.supportingVerificationExpiresAt,
      createdAt: input.now,
    };
    this.sessions.set(sessionId, row);
    this.capabilitiesBySession.set(sessionId, [
      {
        hash: capabilityIssue.hash,
        sessionId,
        scope: "active_control",
        generation: 0,
        predecessorHash: null,
        derivationKeyId: capabilityIssue.derivationKeyId,
        expiresAt: input.supportingVerificationExpiresAt,
        consumed: false,
        consumedAt: null,
      },
    ]);
    this.recoveryBySession.set(sessionId, {
      cookieHash: recoveryIssue.hash,
      sessionId,
      derivationKeyId: recoveryIssue.derivationKeyId,
      expiresAt: input.supportingVerificationExpiresAt,
      revoked: false,
    });

    return {
      ok: true,
      snapshot: this.snapshotOf(row, capabilityIssue.value),
      capability: capabilityIssue.value,
      recoveryCookie: recoveryIssue.value,
      recoveryExpiresAt: input.supportingVerificationExpiresAt,
    };
  }

  getSnapshot(sessionId: string): SessionSnapshot | null {
    const row = this.sessions.get(sessionId);
    if (!row) {
      return null;
    }
    return this.snapshotOf(row);
  }

  getCurrentCapabilityRecord(sessionId: string): CapabilityRecord | null {
    return this.currentCapability(sessionId) ?? null;
  }

  /**
   * Atomically consumes the submitted capability (identified only by its
   * hash, matching the single current unconsumed record for this exact
   * session) and issues its successor, both in one synchronous critical
   * section (MAMBO-69249-04-01 Technical step 4: "capability-head
   * validation, consumption, transition, and successor persistence").
   * Resubmitting an already-consumed hash — including a second concurrent
   * submission racing the first — always finds `consumed: true` and is
   * rejected: exactly one submission of a given capability is ever
   * accepted.
   */
  consumeCapability(args: {
    sessionId: string;
    submittedCapabilityValue: string;
    now: string;
    nextExpiresAt: string;
    nextScope: CapabilityScope;
  }): ConsumeCapabilityOutcome {
    const chain = this.capabilitiesBySession.get(args.sessionId);
    if (!chain) {
      return { ok: false, reason: "unknown_capability" };
    }
    const submittedHash = hashOpaqueCredential(args.submittedCapabilityValue);
    const record = chain.find((entry) => entry.hash === submittedHash);
    if (!record || record.sessionId !== args.sessionId) {
      return { ok: false, reason: record ? "cross_session" : "unknown_capability" };
    }
    if (record.consumed) {
      return { ok: false, reason: "already_consumed" };
    }
    if (record !== chain[chain.length - 1]) {
      // A non-current (already-superseded) hash resubmitted: reject the
      // same way an already-consumed hash is rejected, never silently
      // reactivating a stale head.
      return { ok: false, reason: "already_consumed" };
    }
    if (!(Date.parse(args.now) < Date.parse(record.expiresAt))) {
      return { ok: false, reason: "expired" };
    }

    const nextGeneration = record.generation + 1;
    const successorIssue = this.credentialAuthority.issueCapability({
      sessionId: args.sessionId,
      generation: nextGeneration,
      scope: args.nextScope,
      expiresAt: args.nextExpiresAt,
    });
    if (!successorIssue.ok) {
      return { ok: false, reason: "derivation_key_unavailable" };
    }

    // Mutation of both the consumed record and the new successor happens
    // synchronously, with no `await` between the lookup above and this
    // write: no concurrent caller can observe a state where `record` is
    // marked consumed without its successor already being persisted, or
    // vice versa.
    record.consumed = true;
    record.consumedAt = args.now;
    chain.push({
      hash: successorIssue.hash,
      sessionId: args.sessionId,
      scope: args.nextScope,
      generation: nextGeneration,
      predecessorHash: record.hash,
      derivationKeyId: successorIssue.derivationKeyId,
      expiresAt: args.nextExpiresAt,
      consumed: false,
      consumedAt: null,
    });

    return {
      ok: true,
      successorHash: successorIssue.hash,
      successor: { value: successorIssue.value, expiresAt: args.nextExpiresAt, generation: nextGeneration },
    };
  }

  getRecoveryAuthority(sessionId: string): RecoveryAuthorityRecord | null {
    return this.recoveryBySession.get(sessionId) ?? null;
  }

  /** Test/operator-only seam simulating server-side revocation (`spec.md`'s `RecoveryAuthority` "revoked state"). */
  revokeRecoveryAuthority(sessionId: string): void {
    const record = this.recoveryBySession.get(sessionId);
    if (record) {
      record.revoked = true;
    }
  }

  /**
   * Read-only, non-consuming recovery (MAMBO-69249-04-01 Technical step 7).
   * Validates session binding, expiry, revocation, and cookie integrity,
   * then deterministically re-derives the current capability head's exact
   * bearer value without advancing generation, consumption, expiry, or
   * revocation state. Rejects a cross-session cookie (one hashing to a
   * different session's `RecoveryAuthorityRecord`) the same way an
   * unknown cookie is rejected, without ever returning that other
   * session's snapshot.
   */
  recoverCurrentHead(args: { sessionId: string; cookieValue: string; now: string }): RecoveryOutcome {
    if (!args.cookieValue || args.cookieValue.length === 0) {
      return { ok: false, reason: "missing" };
    }
    const row = this.sessions.get(args.sessionId);
    if (!row) {
      return { ok: false, reason: "unknown" };
    }
    const recovery = this.recoveryBySession.get(args.sessionId);
    if (!recovery) {
      return { ok: false, reason: "unknown" };
    }
    const presentedHash = hashOpaqueCredential(args.cookieValue);
    if (presentedHash !== recovery.cookieHash) {
      // Either malformed/unknown for this session, or a cookie minted for
      // a *different* session (cross-session): neither case may disclose
      // this session's snapshot.
      return { ok: false, reason: "cross_session" };
    }
    if (recovery.revoked) {
      return { ok: false, reason: "revoked" };
    }
    if (!(Date.parse(args.now) < Date.parse(recovery.expiresAt))) {
      return { ok: false, reason: "expired" };
    }

    const current = this.currentCapability(args.sessionId);
    if (!current || current.consumed) {
      // No outstanding (unconsumed) capability to reissue — still a valid
      // recovery read, just with no current head to return.
      return { ok: true, snapshot: this.snapshotOf(row), capability: null };
    }
    const rederived = this.credentialAuthority.rederiveCapability({
      sessionId: args.sessionId,
      generation: current.generation,
      scope: current.scope,
      expiresAt: current.expiresAt,
      derivationKeyId: current.derivationKeyId,
    });
    if (!rederived.ok) {
      // Defensive: a key retired between issuance and recovery. The read
      // itself remains valid; only the reissued raw value is unavailable.
      return { ok: true, snapshot: this.snapshotOf(row), capability: null };
    }
    return { ok: true, snapshot: this.snapshotOf(row, rederived.value), capability: rederived.value };
  }

  appendAuditEvent(event: LifecycleAuditEvent): void {
    this.auditEvents.push(event);
  }

  listAuditEvents(): readonly LifecycleAuditEvent[] {
    return this.auditEvents;
  }
}
