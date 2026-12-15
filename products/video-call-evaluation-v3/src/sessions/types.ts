/**
 * Canonical Rehearsal v3 session-lifecycle domain types
 * (MAMBO-69249-04-01 Technical step 3; spec basis:
 * `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md`, "Session
 * Authority and Spend Lifecycle" typed interfaces and "Data Model" table).
 *
 * This member implements only session admission, exact reservation
 * creation, initial lifecycle-capability issuance, and non-consuming
 * recovery. Later members (MAMBO-69249-04-02/-03, per this ticket's
 * "Blocks") add end/evaluation/retry/cutoff/rate-limit behavior; the
 * `SessionPhase`/`ReservationStatus` unions below are declared in full per
 * the architecture contract even though this member's own code paths only
 * ever produce the `"active"` phase / `"reserved"` reservation status
 * (the `RehearsalSessionLifecycle` TLA+ model's own `Init` state, per
 * `spec.md`'s embedded `design-manifest.v1`: `phase = "active"`,
 * `reservation = "reserved"`, `providerOpen = TRUE`).
 */

/** `spec.md:257` `SessionSnapshot.phase` union, declared in full. */
export type SessionPhase =
  | "ready"
  | "active"
  | "ending"
  | "settling"
  | "settled"
  | "evaluation_pending"
  | "reported"
  | "blocked"
  | "failed";

/** Reservation lifecycle states (`spec.md`'s `RehearsalSessionLifecycle` TLA+ `reservation` variable domain). */
export type ReservationStatus = "reserved" | "settled" | "released" | "stuck";

/** `spec.md:257` `SessionSnapshot.limitState` union. */
export type LimitState = "normal" | "warning" | "cutoff";

/**
 * Lifecycle-capability scopes. This member issues and ever produces only
 * `"active_control"` (per this ticket's UI/UX section: "initial
 * `active_control` capability where applicable") — the capability that
 * authorizes the next state-changing action against an active session.
 * Later members add `"end"`/`"evaluation"`/`"evaluation_retry"`/`"report"`
 * scopes for the successor chain `spec.md`'s TLA+ model describes
 * (`end_head` -> `evaluation_head` -> `retry_head` -> `report_head`); this
 * union is intentionally not widened to those scopes yet, since no code
 * path in this member ever derives or consumes them.
 */
export type CapabilityScope = "active_control";

/** `spec.md:256` `CreateSessionRequest.mediaSelection`. */
export type MediaSelection = {
  microphone: true;
  camera: boolean;
  screen: boolean;
};

/** `spec.md:256` `CreateSessionRequest`, carried in the common request envelope (`ApiRequest<T> = T & { schemaVersion: string }`). */
export type CreateSessionRequestPayload = {
  schemaVersion: string;
  topic: string;
  preset?: "behavioral" | "technical" | "portfolio";
  maxDurationSeconds: number;
  maxSpendCents: number;
  mediaSelection: MediaSelection;
};

/** `spec.md:257` `SessionSnapshot` — the authoritative session state returned to the participant. */
export type SessionSnapshot = {
  sessionId: string;
  phase: SessionPhase;
  elapsedSeconds: number;
  maxDurationSeconds: number;
  reservedCents: number;
  accruedTrustedCents: number;
  settledCents?: number;
  limitState: LimitState;
  /**
   * The current lifecycle capability's *raw* bearer value. Present only
   * in the two responses the architecture contract permits it in: the
   * creation response (issuing) and the recovery response (reissuing).
   * Every other snapshot read in this product must omit this field. No
   * persisted repository record ever stores this raw value (see
   * `repository.ts`/`credentialAuthority.ts`): it exists only in these
   * transient response objects.
   */
  capability?: string;
};

/**
 * Persisted capability record (`spec.md`'s Data Model `CapabilityRecord`
 * row: "hash, action scope, predecessor, consumed/expiry state"). Only a
 * one-way hash of the bearer value and non-secret derivation metadata are
 * ever stored — never the raw value itself (MAMBO-69249-04-01 Technical
 * step 6: "persist only capability hashes and non-secret derivation
 * metadata").
 */
export type CapabilityRecord = {
  hash: string;
  sessionId: string;
  scope: CapabilityScope;
  generation: number;
  predecessorHash: string | null;
  derivationKeyId: string;
  expiresAt: string;
  consumed: boolean;
  consumedAt: string | null;
};

/**
 * Persisted recovery authority (`spec.md`'s Data Model `RecoveryAuthority`
 * row: "cookie hash, session ID, expiry, revoked state"). Only a one-way
 * hash of the cookie value is ever stored.
 */
export type RecoveryAuthorityRecord = {
  cookieHash: string;
  sessionId: string;
  derivationKeyId: string;
  expiresAt: string;
  revoked: boolean;
};

/**
 * Redacted lifecycle audit event. Deliberately has no field capable of
 * carrying a raw capability, recovery-cookie, or derivation-key value —
 * only reason codes, identifiers, and timestamps (MAMBO-69249-04-01
 * Technical step 3: "redacted lifecycle audit events"; Validation:
 * "lifecycle audit events are redacted and contain none of the raw issued
 * capability or recovery-cookie values").
 */
export type LifecycleAuditAction = "session_admission_rejected" | "session_created" | "session_recovery";

export type LifecycleAuditEvent = {
  /** `null` for an admission rejection recorded before any session row exists. */
  sessionId: string | null;
  action: LifecycleAuditAction;
  result: "accepted" | "rejected";
  reasons: string[];
  occurredAt: string;
};
