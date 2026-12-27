/**
 * C1 evidence validation store (MAMBO-57569-04).
 *
 * Implements the `EvidenceStore` seam from `lib/contracts/index.ts`:
 * `validateAndAppend(request): Promise<EvidenceRecord>` validates an
 * `EvidenceDraft` for the requested session and appends the resulting
 * `EvidenceRecord` to an in-memory, append-only store.
 *
 * Contract symbols (`EvidenceRecord`, `EvidenceDraft`, `EvidenceAppendRequest`,
 * `EvidenceStore`, `SessionState`, `SourceKind`, `SourceState`, `Phase`,
 * `EVIDENCE_TTL_HOURS`) are imported verbatim; no seam type is redeclared.
 * Session ownership and transmission proof are read through injected
 * read-only dependencies so the store never imports another lane.
 */

import {
  EVIDENCE_KINDS,
  EVIDENCE_TTL_HOURS,
  PHASES,
  SOURCE_KINDS,
  SOURCE_STATES,
} from "../contracts";
import type {
  EvidenceAppendRequest,
  EvidenceDraft,
  EvidenceId,
  EvidenceKind,
  EvidenceRecord,
  EvidenceStore,
  IsoTimestamp,
  Phase,
  SessionId,
  SessionState,
  SourceKind,
  SourceState,
} from "../contracts";
import { EvidenceValidationError } from "./errors";
import type { EvidenceValidationReason } from "./errors";
import type { TransmissionProof } from "./transmission-proof";

const SECOND_MS = 1000;
const HOUR_MS = 60 * 60 * SECOND_MS;
const EVIDENCE_TTL_MS = EVIDENCE_TTL_HOURS * HOUR_MS;

/** Read-only session-projection lookup supplied at construction. */
export interface EvidenceSessionReader {
  readSessionProjection(sessionId: SessionId): SessionState | null;
}

/** Read-only transmission-proof lookup supplied at construction. */
export interface EvidenceProofReader {
  readTransmissionProof(transmissionProofId: string): TransmissionProof | null;
}

export interface EvidenceStoreDependencies {
  sessions: EvidenceSessionReader;
  transmissionProofs: EvidenceProofReader;
  /** Optional deterministic evidence-id factory; defaults to a store sequence. */
  generateEvidenceId?: () => EvidenceId;
}

const DRAFT_ALLOWED_KEYS: Record<EvidenceKind, readonly string[]> = {
  statement_summary: ["kind", "statementSummary"],
  lifecycle_event: ["kind", "event", "sourceKind", "sourceState"],
  interview_event: ["kind", "event", "sourceKind", "sourceState"],
  transmitted_visual_observation: [
    "kind",
    "observation",
    "sourceKind",
    "sourceState",
    "transmissionProofId",
  ],
};

const RECORD_ALLOWED_KEYS: Record<EvidenceKind, readonly string[]> = {
  statement_summary: [
    "evidenceId",
    "sessionId",
    "kind",
    "statementSummary",
    "recordedAtServer",
    "expiresAtServer",
  ],
  lifecycle_event: [
    "evidenceId",
    "sessionId",
    "kind",
    "event",
    "sourceKind",
    "sourceState",
    "recordedAtServer",
    "expiresAtServer",
  ],
  interview_event: [
    "evidenceId",
    "sessionId",
    "kind",
    "event",
    "sourceKind",
    "sourceState",
    "recordedAtServer",
    "expiresAtServer",
  ],
  transmitted_visual_observation: [
    "evidenceId",
    "sessionId",
    "kind",
    "observation",
    "sourceKind",
    "sourceState",
    "transmissionProofId",
    "recordedAtServer",
    "expiresAtServer",
  ],
};

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function fail(
  reason: EvidenceValidationReason,
  message: string,
  sessionId: SessionId | null,
): never {
  throw new EvidenceValidationError(reason, message, { sessionId });
}

function assertAllowedKeys(
  candidate: Record<string, unknown>,
  allowed: readonly string[],
  sessionId: SessionId | null,
): void {
  const allowedKeys = new Set(allowed);
  for (const key of Object.keys(candidate)) {
    if (!allowedKeys.has(key)) {
      fail(
        "malformed",
        "evidence payload contains an unsupported field",
        sessionId,
      );
    }
  }
}

function requireText(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    fail("malformed", `${field} must be a non-empty string`, sessionId);
  }
  if (/^data:/i.test(value.trim())) {
    fail("malformed", `${field} must not carry raw media`, sessionId);
  }
  return value;
}

function requireIdentifier(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
): string {
  if (typeof value !== "string" || value.trim().length === 0) {
    fail("malformed", `${field} must be a non-empty string`, sessionId);
  }
  return value;
}

function parseIsoTimestamp(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
): number {
  if (typeof value !== "string" || value.trim().length === 0) {
    fail("malformed", `${field} must be an ISO timestamp`, sessionId);
  }
  const parsed = Date.parse(value);
  if (!Number.isFinite(parsed)) {
    fail("malformed", `${field} must be an ISO timestamp`, sessionId);
  }
  return parsed;
}

function parseServerNow(value: unknown, sessionId: SessionId | null): Date {
  if (!(value instanceof Date) || Number.isNaN(value.getTime())) {
    fail("malformed", "serverNow must be a valid Date", sessionId);
  }
  return value;
}

function parseEvidenceKind(
  value: unknown,
  sessionId: SessionId | null,
): EvidenceKind {
  if (typeof value !== "string") {
    fail("malformed", "evidence kind must be a string", sessionId);
  }
  if (!(EVIDENCE_KINDS as readonly string[]).includes(value)) {
    fail("unsupported_kind", "unsupported evidence kind", sessionId);
  }
  return value as EvidenceKind;
}

function parseSourceKind(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
): SourceKind {
  if (typeof value !== "string") {
    fail("malformed", `${field} must be a string`, sessionId);
  }
  if (!(SOURCE_KINDS as readonly string[]).includes(value)) {
    fail("unsupported_kind", `${field} is not a supported source kind`, sessionId);
  }
  return value as SourceKind;
}

function parseSourceState(
  value: unknown,
  field: string,
  sessionId: SessionId | null,
): SourceState {
  if (typeof value !== "string") {
    fail("malformed", `${field} must be a string`, sessionId);
  }
  if (!(SOURCE_STATES as readonly string[]).includes(value)) {
    fail("malformed", `${field} is not a supported source state`, sessionId);
  }
  return value as SourceState;
}

function parseTransmissionProofId(
  value: unknown,
  sessionId: SessionId | null,
): string {
  if (value === undefined || value === null) {
    fail("missing_visual_proof", "transmissionProofId is required", sessionId);
  }
  if (typeof value !== "string") {
    fail("malformed", "transmissionProofId must be a string", sessionId);
  }
  if (value.trim().length === 0) {
    fail("missing_visual_proof", "transmissionProofId is required", sessionId);
  }
  return value;
}

function parseOptionalEventSource(
  candidate: Record<string, unknown>,
  sessionId: SessionId | null,
): { sourceKind: SourceKind; sourceState: SourceState } | undefined {
  const hasSourceKind =
    candidate.sourceKind !== undefined && candidate.sourceKind !== null;
  const hasSourceState =
    candidate.sourceState !== undefined && candidate.sourceState !== null;
  if (!hasSourceKind && !hasSourceState) {
    return undefined;
  }
  if (!hasSourceKind || !hasSourceState) {
    fail(
      "malformed",
      "sourceKind and sourceState must be provided together",
      sessionId,
    );
  }
  return {
    sourceKind: parseSourceKind(candidate.sourceKind, "sourceKind", sessionId),
    sourceState: parseSourceState(
      candidate.sourceState,
      "sourceState",
      sessionId,
    ),
  };
}

function parseDraft(raw: unknown, sessionId: SessionId): EvidenceDraft {
  if (!isPlainObject(raw)) {
    fail("malformed", "draft must be an object", sessionId);
  }
  const kind = parseEvidenceKind(raw.kind, sessionId);
  assertAllowedKeys(raw, DRAFT_ALLOWED_KEYS[kind], sessionId);

  switch (kind) {
    case "statement_summary": {
      return {
        kind,
        statementSummary: requireText(
          raw.statementSummary,
          "statementSummary",
          sessionId,
        ),
      };
    }
    case "lifecycle_event": {
      const event = requireText(raw.event, "event", sessionId);
      const source = parseOptionalEventSource(raw, sessionId);
      return source
        ? { kind: "lifecycle_event", event, ...source }
        : { kind: "lifecycle_event", event };
    }
    case "interview_event": {
      const event = requireText(raw.event, "event", sessionId);
      const source = parseOptionalEventSource(raw, sessionId);
      return source
        ? { kind: "interview_event", event, ...source }
        : { kind: "interview_event", event };
    }
    case "transmitted_visual_observation": {
      const observation = requireText(raw.observation, "observation", sessionId);
      if (raw.sourceKind === undefined || raw.sourceKind === null) {
        fail("malformed", "visual observation requires sourceKind", sessionId);
      }
      if (raw.sourceState === undefined || raw.sourceState === null) {
        fail("malformed", "visual observation requires sourceState", sessionId);
      }
      const sourceKind = parseSourceKind(raw.sourceKind, "sourceKind", sessionId);
      if (sourceKind === "microphone") {
        fail(
          "unsupported_kind",
          "microphone cannot ground a visual observation",
          sessionId,
        );
      }
      const sourceState = parseSourceState(
        raw.sourceState,
        "sourceState",
        sessionId,
      );
      const transmissionProofId = parseTransmissionProofId(
        raw.transmissionProofId,
        sessionId,
      );
      return {
        kind,
        observation,
        sourceKind,
        sourceState,
        transmissionProofId,
      };
    }
  }
}

function parseRecordAsDraft(
  record: Record<string, unknown>,
  kind: EvidenceKind,
  sessionId: SessionId,
): EvidenceDraft {
  const candidate: Record<string, unknown> = { kind };
  for (const key of DRAFT_ALLOWED_KEYS[kind]) {
    if (key !== "kind" && key in record) {
      candidate[key] = record[key];
    }
  }
  return parseDraft(candidate, sessionId);
}

function validateSessionProjection(
  raw: unknown,
  sessionId: SessionId,
): SessionState {
  if (!isPlainObject(raw)) {
    fail("malformed", "session projection must be an object", sessionId);
  }
  const session = raw as unknown as SessionState;
  if (!(PHASES as readonly string[]).includes(session.phase as Phase)) {
    fail("malformed", "session projection has an unsupported phase", sessionId);
  }
  if (!isPlainObject(session.sourceSelections)) {
    fail("malformed", "session projection has no source selections", sessionId);
  }
  const selections = session.sourceSelections as Record<string, unknown>;
  for (const sourceKind of SOURCE_KINDS) {
    if (typeof selections[sourceKind] !== "boolean") {
      fail(
        "malformed",
        "session projection has an incomplete source selection",
        sessionId,
      );
    }
  }
  if (
    typeof session.authorizationGeneration !== "number" ||
    !Number.isInteger(session.authorizationGeneration) ||
    session.authorizationGeneration < 0
  ) {
    fail(
      "malformed",
      "session projection has an invalid authorizationGeneration",
      sessionId,
    );
  }
  return session;
}

function draftSource(draft: EvidenceDraft): {
  sourceKind?: SourceKind;
  sourceState?: SourceState;
} {
  if (draft.kind === "statement_summary") {
    return {};
  }
  if (draft.kind === "transmitted_visual_observation") {
    return { sourceKind: draft.sourceKind, sourceState: draft.sourceState };
  }
  return { sourceKind: draft.sourceKind, sourceState: draft.sourceState };
}

function assertSourceAvailable(draft: EvidenceDraft, sessionId: SessionId): void {
  const { sourceKind, sourceState } = draftSource(draft);
  if (sourceKind === undefined && sourceState === undefined) {
    return;
  }
  if (sourceState !== "active") {
    fail(
      "unavailable_source",
      "source state is not active for this evidence",
      sessionId,
    );
  }
}

function assertCurrentSourceAuthorization(
  draft: EvidenceDraft,
  session: SessionState,
  sessionId: SessionId,
): void {
  const { sourceKind } = draftSource(draft);
  if (sourceKind === undefined) {
    return;
  }
  if (session.sourceSelections[sourceKind] !== true) {
    fail(
      "unauthorized_source",
      "source is not currently selected and authorized in the session",
      sessionId,
    );
  }
}

function verifyTransmissionProof(
  proofId: string,
  sourceKind: SourceKind,
  session: SessionState,
  sessionId: SessionId,
  referenceTime: Date,
  requireCurrentGeneration: boolean,
  deps: EvidenceStoreDependencies,
): TransmissionProof {
  const raw = deps.transmissionProofs.readTransmissionProof(proofId);
  if (raw === null || raw === undefined || !isPlainObject(raw)) {
    fail(
      "invalid_visual_proof",
      "transmission proof reference is unknown",
      sessionId,
    );
  }
  const proof = raw as unknown as TransmissionProof;
  if (
    typeof proof.transmissionProofId !== "string" ||
    proof.transmissionProofId !== proofId
  ) {
    fail("invalid_visual_proof", "transmission proof identity is invalid", sessionId);
  }
  if (typeof proof.sessionId !== "string" || proof.sessionId.trim() === "") {
    fail(
      "invalid_visual_proof",
      "transmission proof has no session ownership",
      sessionId,
    );
  }
  if (!(SOURCE_KINDS as readonly string[]).includes(proof.sourceKind)) {
    fail(
      "invalid_visual_proof",
      "transmission proof has an unsupported source kind",
      sessionId,
    );
  }
  if (
    typeof proof.authorizationGeneration !== "number" ||
    !Number.isInteger(proof.authorizationGeneration) ||
    proof.authorizationGeneration < 0
  ) {
    fail(
      "invalid_visual_proof",
      "transmission proof has an invalid authorization generation",
      sessionId,
    );
  }
  if (typeof proof.transmitted !== "boolean") {
    fail(
      "invalid_visual_proof",
      "transmission proof has no transmission result",
      sessionId,
    );
  }
  const transmittedAt = parseIsoTimestamp(
    proof.transmittedAtServer,
    "transmissionProof.transmittedAtServer",
    sessionId,
  );
  if (proof.transmitted !== true) {
    fail(
      "invalid_visual_proof",
      "transmission proof records no actual transmission",
      sessionId,
    );
  }
  if (proof.sessionId !== sessionId) {
    fail(
      "cross_session",
      "transmission proof belongs to a different session",
      sessionId,
    );
  }
  if (proof.sourceKind !== sourceKind) {
    fail(
      "invalid_visual_proof",
      "transmission proof source does not match the observation",
      sessionId,
    );
  }
  if (
    requireCurrentGeneration &&
    proof.authorizationGeneration !== session.authorizationGeneration
  ) {
    fail(
      "invalid_visual_proof",
      "transmission proof is not from the current authorization generation",
      sessionId,
    );
  }
  const referenceMs = referenceTime.getTime();
  if (transmittedAt > referenceMs) {
    fail(
      "invalid_visual_proof",
      "transmission proof timestamp is in the future",
      sessionId,
    );
  }
  if (referenceMs >= transmittedAt + EVIDENCE_TTL_MS) {
    fail(
      "expired",
      "transmission proof is older than the evidence retention window",
      sessionId,
    );
  }
  return proof;
}

function buildRecord(
  evidenceId: EvidenceId,
  sessionId: SessionId,
  draft: EvidenceDraft,
  recordedAtServer: IsoTimestamp,
  expiresAtServer: IsoTimestamp,
): EvidenceRecord {
  switch (draft.kind) {
    case "statement_summary":
      return Object.freeze({
        evidenceId,
        sessionId,
        kind: draft.kind,
        statementSummary: draft.statementSummary,
        recordedAtServer,
        expiresAtServer,
      });
    case "lifecycle_event":
      return Object.freeze({
        evidenceId,
        sessionId,
        kind: draft.kind,
        event: draft.event,
        ...(draft.sourceKind === undefined
          ? {}
          : { sourceKind: draft.sourceKind }),
        ...(draft.sourceState === undefined
          ? {}
          : { sourceState: draft.sourceState }),
        recordedAtServer,
        expiresAtServer,
      });
    case "interview_event":
      return Object.freeze({
        evidenceId,
        sessionId,
        kind: draft.kind,
        event: draft.event,
        ...(draft.sourceKind === undefined
          ? {}
          : { sourceKind: draft.sourceKind }),
        ...(draft.sourceState === undefined
          ? {}
          : { sourceState: draft.sourceState }),
        recordedAtServer,
        expiresAtServer,
      });
    case "transmitted_visual_observation":
      return Object.freeze({
        evidenceId,
        sessionId,
        kind: draft.kind,
        observation: draft.observation,
        sourceKind: draft.sourceKind,
        sourceState: draft.sourceState,
        transmissionProofId: draft.transmissionProofId,
        recordedAtServer,
        expiresAtServer,
      });
  }
}

/**
 * In-memory append-only `EvidenceStore` implementation.
 *
 * Every accepted record is frozen, carries the server timestamp supplied by
 * the request, and expires exactly 24 hours after recording.
 */
export class InMemoryEvidenceStore implements EvidenceStore {
  readonly #deps: EvidenceStoreDependencies;
  readonly #records: EvidenceRecord[] = [];
  readonly #generateEvidenceId: () => EvidenceId;
  #sequence = 0;

  constructor(deps: EvidenceStoreDependencies) {
    if (
      typeof deps !== "object" ||
      deps === null ||
      typeof deps.sessions?.readSessionProjection !== "function" ||
      typeof deps.transmissionProofs?.readTransmissionProof !== "function"
    ) {
      throw new TypeError(
        "InMemoryEvidenceStore requires session and transmission-proof readers",
      );
    }
    this.#deps = deps;
    this.#generateEvidenceId =
      deps.generateEvidenceId ?? (() => `evidence-${++this.#sequence}`);
  }

  async validateAndAppend(request: EvidenceAppendRequest): Promise<EvidenceRecord> {
    if (!isPlainObject(request)) {
      fail("malformed", "evidence append request must be an object", null);
    }
    const sessionId = requireIdentifier(
      request.sessionId,
      "sessionId",
      null,
    );
    const serverNow = parseServerNow(request.serverNow, sessionId);
    const draft = parseDraft(request.draft, sessionId);

    const rawSession = this.#deps.sessions.readSessionProjection(sessionId);
    if (rawSession === null || rawSession === undefined) {
      fail(
        "ungrounded",
        "evidence is not grounded in an owned session",
        sessionId,
      );
    }
    const session = validateSessionProjection(rawSession, sessionId);
    if (session.phase === "expired") {
      fail("expired", "session is expired", sessionId);
    }

    assertSourceAvailable(draft, sessionId);
    assertCurrentSourceAuthorization(draft, session, sessionId);

    if (draft.kind === "transmitted_visual_observation") {
      if (session.phase !== "active") {
        fail(
          "unauthorized_source",
          "session phase does not authorize visual capture",
          sessionId,
        );
      }
      verifyTransmissionProof(
        draft.transmissionProofId,
        draft.sourceKind,
        session,
        sessionId,
        serverNow,
        true,
        this.#deps,
      );
    }

    const recordedAtMs = serverNow.getTime();
    const recordedAtServer = serverNow.toISOString();
    const expiresAtServer = new Date(
      recordedAtMs + EVIDENCE_TTL_MS,
    ).toISOString();
    const record = buildRecord(
      this.#generateEvidenceId(),
      sessionId,
      draft,
      recordedAtServer,
      expiresAtServer,
    );
    this.#records.push(record);
    return record;
  }

  /**
   * Revalidates a stored/withheld `EvidenceRecord` against the same
   * source-specific rules, session ownership, visual proof, and 24-hour
   * expiry. This is the public seam for rejecting evidence that has become
   * expired (recorded more than 24 hours earlier) or malformed, which cannot
   * arise from a freshly appended draft.
   */
  validateRecord(record: EvidenceRecord, serverNow: Date): EvidenceRecord {
    if (!isPlainObject(record)) {
      fail("malformed", "evidence record must be an object", null);
    }
    const sessionId = requireIdentifier(record.sessionId, "sessionId", null);
    const now = parseServerNow(serverNow, sessionId);
    const kind = parseEvidenceKind(record.kind, sessionId);
    assertAllowedKeys(record, RECORD_ALLOWED_KEYS[kind], sessionId);
    requireIdentifier(record.evidenceId, "evidenceId", sessionId);

    const recordedAt = parseIsoTimestamp(
      record.recordedAtServer,
      "recordedAtServer",
      sessionId,
    );
    const expiresAt = parseIsoTimestamp(
      record.expiresAtServer,
      "expiresAtServer",
      sessionId,
    );
    if (now.getTime() < recordedAt) {
      fail("malformed", "recordedAtServer is in the future", sessionId);
    }
    const ttlMs = expiresAt - recordedAt;
    if (ttlMs <= 0) {
      fail(
        "malformed",
        "expiresAtServer must be after recordedAtServer",
        sessionId,
      );
    }
    if (ttlMs > EVIDENCE_TTL_MS) {
      fail(
        "malformed",
        "expiresAtServer exceeds 24 hours after recordedAtServer",
        sessionId,
      );
    }
    if (
      now.getTime() >= expiresAt ||
      now.getTime() >= recordedAt + EVIDENCE_TTL_MS
    ) {
      fail("expired", "evidence is older than 24 hours after creation", sessionId);
    }

    const draft = parseRecordAsDraft(record, kind, sessionId);
    assertSourceAvailable(draft, sessionId);

    const rawSession = this.#deps.sessions.readSessionProjection(sessionId);
    if (rawSession === null || rawSession === undefined) {
      fail(
        "ungrounded",
        "evidence is not grounded in an owned session",
        sessionId,
      );
    }
    const session = validateSessionProjection(rawSession, sessionId);

    if (draft.kind === "transmitted_visual_observation") {
      verifyTransmissionProof(
        draft.transmissionProofId,
        draft.sourceKind,
        session,
        sessionId,
        new Date(recordedAt),
        false,
        this.#deps,
      );
    }
    return record;
  }

  /** Returns a copy of the appended records owned by one session, in order. */
  list(sessionId: SessionId): EvidenceRecord[] {
    return this.#records.filter((record) => record.sessionId === sessionId);
  }
}

/** Constructs the in-memory `EvidenceStore` implementation. */
export function createInMemoryEvidenceStore(
  deps: EvidenceStoreDependencies,
): InMemoryEvidenceStore {
  return new InMemoryEvidenceStore(deps);
}
