/**
 * Evidence store & validity — component C12 (MAMBO-4752-13-EVIDENCE).
 *
 * `validateEvidence(record, session, nowIso)` is a pure, stateless predicate
 * evaluator. It reads no ambient clock, filesystem, network, environment or
 * randomness source: the server instant, the session fixture and the resolved
 * source fixtures are all supplied by the caller. It never mutates its inputs
 * and returns a fresh, frozen, allowlisted `EvidenceRecord` on acceptance.
 *
 * Contract basis:
 * - `products/video-call-evaluation-v4/lib/contracts/index.ts:207-222`
 *   (`EvidenceKind`, `EvidenceRecord`, `EvidenceSchemaVersion`).
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:421-430`
 *   (`evidence.v1` record shape; source-specific validity rules).
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/MAMBO-4752-13.md`
 *   (invariants INV-09, INV-10; 24-hour expiry bound).
 *
 * Rejection precedence is deterministic and fail-closed:
 *   1. non-plain record, accessor property, or non-object -> `malformed`
 *   2. own key outside the allowlisted record fields (including symbols,
 *      `raw_media`, `unredacted_summary`, or any other extra payload field)
 *      -> `prohibited_payload_field`
 *   3. missing/empty `kind` -> `malformed`; unknown `kind` or schema version
 *      -> `unsupported`
 *   4. missing/invalid required field or timestamp -> `malformed`
 *   5. invalid session fixture -> `malformed`; record/fixture session
 *      mismatch -> `cross_session`
 *   6. expiry window longer than 24 hours or inverted -> `malformed`;
 *      `expiresAt <= now` -> `expired`
 *   7. fairness denylist match in `redactedSummary` -> its typed reason
 *   8. source-specific validity -> `cross_session`, `unavailable`,
 *      `unauthorized_source`, `untransmitted_visual`, `expired`, or
 *      `malformed`
 *
 * Fairness scan: the denylist below is a deliberate deterministic prefilter
 * (case-insensitive keyword/phrase matching over whitespace-normalized text),
 * not a semantic classifier. Passing it is necessary but not sufficient for
 * C13 evaluation; evaluation owns the final fairness judgment (INV-10).
 *
 * Errors expose exactly `{ code: "EVIDENCE_INVALID", reason }` and never the
 * rejected summary, payload, raw media, or fixture contents.
 */

import type {
  EvidenceKind,
  EvidenceRecord,
  SourceState,
} from "../contracts";
import { parseSessionInstantMs } from "../session/lifecycle";

export type { EvidenceKind, EvidenceRecord } from "../contracts";

/** Envelope schema version fixed by the evidence contract. */
export const EVIDENCE_SCHEMA_VERSION = "evidence.v1" as const;

/** Maximum evidence lifetime: 24 hours from creation. */
export const EVIDENCE_MAX_LIFETIME_MS = 24 * 60 * 60 * 1000;

/** Visual evidence source kinds; evidence never captures audio. */
export type EvidenceSourceKind = "camera" | "screen";

/** Shared closed source-state vocabulary consumed by source fixtures. */
export type EvidenceSourceState = SourceState;

/** Typed rejection reasons for `EVIDENCE_INVALID`. */
export type EvidenceInvalidReason =
  | "cross_session"
  | "malformed"
  | "unavailable"
  | "unsupported"
  | "expired"
  | "untransmitted_visual"
  | "unauthorized_source"
  | "prohibited_payload_field"
  | "protected_dimension"
  | "identity_proxy"
  | "appearance_accent"
  | "socioeconomic_signal"
  | "optional_absence_negative";

/** Typed evidence failure; exposes only the stable code and reason. */
export type EvidenceError = {
  readonly code: "EVIDENCE_INVALID";
  readonly reason: EvidenceInvalidReason;
};

/** Typed result returned by evidence validation and store operations. */
export type EvidenceResult<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly error: EvidenceError };

/**
 * Approved (or unapproved) statement-summary fixture. Statement-summary
 * evidence resolves `sourceEventRef` to `statementId`.
 */
export type StatementFixture = {
  readonly statementId: string;
  readonly sessionId: string;
  readonly approved: boolean;
  readonly available: boolean;
};

/**
 * Session event fixture. Event evidence and visual evidence resolve
 * `sourceEventRef` to `eventId`; an expired event cannot ground evidence.
 */
export type EventFixture = {
  readonly eventId: string;
  readonly sessionId: string;
  readonly available: boolean;
  readonly expiresAt: string;
};

/**
 * Current source-authorization fixture for a camera or screen source. Visual
 * evidence resolves `sourceAuthorizationRef` to `authorizationRef`.
 */
export type SourceAuthorizationFixture = {
  readonly authorizationRef: string;
  readonly sessionId: string;
  readonly sourceKind: EvidenceSourceKind;
  readonly sourceState: EvidenceSourceState;
  readonly authorized: boolean;
  readonly selected: boolean;
  readonly available: boolean;
  readonly expiresAt: string;
};

/**
 * Server-owned transmission-proof fixture. Visual evidence resolves
 * `transmissionProofRef` to `proofRef` and requires an authorized frame to
 * have actually been transmitted for the authorized source kind.
 */
export type TransmissionProofFixture = {
  readonly proofRef: string;
  readonly sessionId: string;
  readonly sourceKind: EvidenceSourceKind;
  readonly authorizedFrameTransmitted: boolean;
};

/**
 * Read-only, in-memory session fixture supplied by the calling harness. C12
 * consumes this shape and does not assemble session authority itself.
 */
export type EvidenceSessionFixture = {
  readonly sessionId: string;
  readonly statements: readonly StatementFixture[];
  readonly events: readonly EventFixture[];
  readonly sourceAuthorizations: readonly SourceAuthorizationFixture[];
  readonly transmissionProofs: readonly TransmissionProofFixture[];
};

type UnknownRecord = Record<string, unknown>;

type SessionFixtureView = {
  readonly sessionId: string;
  readonly statements: readonly unknown[];
  readonly events: readonly unknown[];
  readonly sourceAuthorizations: readonly unknown[];
  readonly transmissionProofs: readonly unknown[];
};

type RecordRefs = {
  readonly sourceEventRef: string;
  readonly sourceAuthorizationRef?: string;
  readonly transmissionProofRef?: string;
};

const ALLOWED_RECORD_FIELDS = [
  "schema_version",
  "evidenceId",
  "sessionId",
  "kind",
  "sourceEventRef",
  "sourceAuthorizationRef",
  "transmissionProofRef",
  "redactedSummary",
  "createdAt",
  "expiresAt",
] as const satisfies readonly (keyof EvidenceRecord)[];

const ALLOWED_RECORD_FIELD_SET: ReadonlySet<string> = new Set<string>(
  ALLOWED_RECORD_FIELDS,
);

const EVIDENCE_KIND_VALUES: ReadonlySet<string> = new Set<string>([
  "statement_summary",
  "event",
  "visual_observation",
] satisfies readonly EvidenceKind[]);

type FairnessInvalidReason = Extract<
  EvidenceInvalidReason,
  | "protected_dimension"
  | "identity_proxy"
  | "appearance_accent"
  | "socioeconomic_signal"
  | "optional_absence_negative"
>;

type FairnessRule = {
  readonly reason: FairnessInvalidReason;
  readonly patterns: readonly RegExp[];
};

/**
 * Documented deterministic fairness denylist prefilter. Patterns are tested
 * in rule order against lower-cased, whitespace-normalized summary text; the
 * first matching rule supplies the typed reason.
 */
const FAIRNESS_DENYLIST: readonly FairnessRule[] = [
  {
    reason: "protected_dimension",
    patterns: [
      /\b(?:age|aged|ages|elderly|young|younger|older|youth|race|racial|ethnicity|ethnic|nationality|national origin|gender|sex|sexual orientation|religion|religious|faith|disability|disabled|handicap|marital status|married|divorced|pregnan(?:t|cy)|medical condition|health condition|mental health)\b/,
      /\b(?:woman|women|man|men|female|male|nonbinary|non-binary|transgender|cisgender)\b/,
      /\b(?:black|white|asian|hispanic|latino|latina|latinx|indigenous|middle eastern|african|european|south asian|east asian)\b/,
    ],
  },
  {
    reason: "identity_proxy",
    patterns: [
      /\b(?:name|named|first name|last name|full name|surname|given name|pronouns?|nickname|username|initials)\b/,
      /\b(?:ethnic[- ]sounding|foreign[- ]sounding|cultural background|identity proxy|personal identity|identity|identities|who they are|where they are from)\b/,
    ],
  },
  {
    reason: "appearance_accent",
    patterns: [
      /\b(?:appearance|appearances|physical appearance|attractiveness|attractive|unattractive|handsome|pretty|beautiful|good[- ]looking|ugly|grooming|groomed|well[- ]groomed|attire|clothing|clothes|outfit|dress(?:ed|ing)?|hairstyle|hair|makeup|skin tone|skin color|complexion|weight|overweight|obese|thin|body shape|body type|facial features?|looks (?:professional|unprofessional|presentable|disheveled|tired|young|old|healthy|unhealthy))\b/,
      /\b(?:accent|accented|accents|pronunciation|speech patterns?|speech style|vocal (?:accent|quality|qualities)|tone of voice|delivery style)\b/,
    ],
  },
  {
    reason: "socioeconomic_signal",
    patterns: [
      /\b(?:socioeconomic|socio[- ]economic|income|wealth|wealthy|affluent|privileged|disadvantaged|underprivileged|working[- ]class|middle[- ]class|upper[- ]class|social class|economic (?:background|status|class|signal)|educational (?:background|attainment|level)|education level|degree|diploma|university|college|prestigious school|elite school|school prestige|neighborhood|zip code|postal code|salary|net worth|job title|occupation|profession)\b/,
    ],
  },
  {
    reason: "optional_absence_negative",
    patterns: [
      /\b(?:no|without|missing|lack(?:s|ing)?|absence of)\s+(?:the\s+|any\s+|optional\s+)*(?:camera|video|visual|visual context|screen|screen[- ]share|screen sharing)\b/,
      /\b(?:camera|video|visual|screen|screen[- ]share)\s+(?:was|were|is|are)?\s*(?:off|disabled|unavailable|absent|not (?:used|shared|enabled|available|provided))\b/,
      /\b(?:did not|didn't|does not|doesn't|never|failed to)\s+(?:use|share|enable|turn on|send|transmit|provide)\s+(?:the\s+|their\s+|any\s+)?(?:camera|video|screen|visual|screen[- ]share)\b/,
      /\b(?:turned|switched)\s+off\s+(?:the\s+|their\s+)?(?:camera|video|screen|visual)\b/,
    ],
  },
];

function fail(reason: EvidenceInvalidReason): EvidenceResult<never> {
  return {
    ok: false,
    error: { code: "EVIDENCE_INVALID", reason },
  };
}

function isPlainRecord(value: unknown): value is UnknownRecord {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === "string" && value.trim().length > 0;
}

function readSessionFixture(value: unknown): SessionFixtureView | null {
  if (!isPlainRecord(value)) return null;
  const sessionId = value.sessionId;
  if (!isNonEmptyString(sessionId)) return null;
  const statements = value.statements;
  const events = value.events;
  const sourceAuthorizations = value.sourceAuthorizations;
  const transmissionProofs = value.transmissionProofs;
  if (
    !Array.isArray(statements) ||
    !Array.isArray(events) ||
    !Array.isArray(sourceAuthorizations) ||
    !Array.isArray(transmissionProofs)
  ) {
    return null;
  }
  return {
    sessionId,
    statements,
    events,
    sourceAuthorizations,
    transmissionProofs,
  };
}

function normalizeForFairnessScan(text: string): string {
  return text
    .toLowerCase()
    .replace(/[‘’]/g, "'")
    .replace(/\s+/g, " ")
    .trim();
}

function scanFairnessDenylist(text: string): FairnessInvalidReason | null {
  const normalized = normalizeForFairnessScan(text);
  for (const rule of FAIRNESS_DENYLIST) {
    for (const pattern of rule.patterns) {
      if (pattern.test(normalized)) {
        return rule.reason;
      }
    }
  }
  return null;
}

function findFixtureEntry(
  entries: readonly unknown[],
  idField: string,
  ref: string,
): UnknownRecord | null {
  for (const entry of entries) {
    if (!isPlainRecord(entry)) continue;
    if (entry[idField] === ref) return entry;
  }
  return null;
}

function checkFixtureOwnership(
  entry: UnknownRecord,
  sessionId: string,
): EvidenceInvalidReason | null {
  const fixtureSessionId = entry.sessionId;
  if (!isNonEmptyString(fixtureSessionId)) return "malformed";
  return fixtureSessionId === sessionId ? null : "cross_session";
}

function checkStatementEvidence(
  refs: RecordRefs,
  fixture: SessionFixtureView,
): EvidenceInvalidReason | null {
  const statement = findFixtureEntry(
    fixture.statements,
    "statementId",
    refs.sourceEventRef,
  );
  if (statement === null) return "unavailable";
  const ownership = checkFixtureOwnership(statement, fixture.sessionId);
  if (ownership !== null) return ownership;
  if (statement.available !== true) return "unavailable";
  if (statement.approved !== true) return "unauthorized_source";
  return null;
}

function checkEventFixture(
  fixture: SessionFixtureView,
  sourceEventRef: string,
  nowMs: number,
): EvidenceInvalidReason | null {
  const event = findFixtureEntry(fixture.events, "eventId", sourceEventRef);
  if (event === null) return "unavailable";
  const ownership = checkFixtureOwnership(event, fixture.sessionId);
  if (ownership !== null) return ownership;
  if (event.available !== true) return "unavailable";
  const expiresAtMs = parseSessionInstantMs(event.expiresAt);
  if (expiresAtMs === null) return "malformed";
  if (nowMs >= expiresAtMs) return "expired";
  return null;
}

function checkVisualEvidence(
  refs: RecordRefs,
  fixture: SessionFixtureView,
  nowMs: number,
): EvidenceInvalidReason | null {
  if (refs.sourceAuthorizationRef === undefined) {
    return "unauthorized_source";
  }
  if (refs.transmissionProofRef === undefined) {
    return "untransmitted_visual";
  }

  const event = findFixtureEntry(fixture.events, "eventId", refs.sourceEventRef);
  const authorization = findFixtureEntry(
    fixture.sourceAuthorizations,
    "authorizationRef",
    refs.sourceAuthorizationRef,
  );
  const proof = findFixtureEntry(
    fixture.transmissionProofs,
    "proofRef",
    refs.transmissionProofRef,
  );

  // Any resolved fixture belonging to another session is a cross-session
  // linkage failure before any availability or source-state check.
  for (const entry of [event, authorization, proof]) {
    if (entry === null) continue;
    const ownership = checkFixtureOwnership(entry, fixture.sessionId);
    if (ownership !== null) return ownership;
  }

  if (event === null) return "unavailable";
  if (event.available !== true) return "unavailable";
  const eventExpiresAtMs = parseSessionInstantMs(event.expiresAt);
  if (eventExpiresAtMs === null) return "malformed";
  if (nowMs >= eventExpiresAtMs) return "expired";

  if (authorization === null) return "unauthorized_source";
  if (
    authorization.available !== true ||
    authorization.sourceState === "unavailable"
  ) {
    return "unavailable";
  }
  const sourceKind = authorization.sourceKind;
  if (sourceKind !== "camera" && sourceKind !== "screen") {
    return "unauthorized_source";
  }
  if (authorization.authorized !== true) return "unauthorized_source";
  if (authorization.selected !== true) return "unauthorized_source";
  if (authorization.sourceState !== "active") return "unauthorized_source";
  const authorizationExpiresAtMs = parseSessionInstantMs(
    authorization.expiresAt,
  );
  if (authorizationExpiresAtMs === null) return "malformed";
  if (nowMs >= authorizationExpiresAtMs) return "unauthorized_source";

  if (proof === null) return "untransmitted_visual";
  if (proof.authorizedFrameTransmitted !== true) {
    return "untransmitted_visual";
  }
  if (proof.sourceKind !== sourceKind) return "untransmitted_visual";
  return null;
}

/**
 * Validate one evidence record against the read-only session fixture and the
 * injected server instant. Pure and stateless; never mutates its inputs.
 */
export function validateEvidence(
  record: unknown,
  session: EvidenceSessionFixture,
  nowIso: string,
): EvidenceResult<EvidenceRecord> {
  if (!isPlainRecord(record)) return fail("malformed");

  for (const key of Reflect.ownKeys(record)) {
    if (typeof key !== "string" || !ALLOWED_RECORD_FIELD_SET.has(key)) {
      return fail("prohibited_payload_field");
    }
  }

  const fields: UnknownRecord = {};
  for (const key of Reflect.ownKeys(record)) {
    const descriptor = Object.getOwnPropertyDescriptor(record, key);
    if (descriptor === undefined || !("value" in descriptor)) {
      return fail("malformed");
    }
    fields[key as string] = descriptor.value;
  }

  const kindValue = fields.kind;
  if (!isNonEmptyString(kindValue)) return fail("malformed");
  if (!EVIDENCE_KIND_VALUES.has(kindValue)) return fail("unsupported");
  const kind = kindValue as EvidenceKind;

  const schemaVersion = fields.schema_version;
  if (!isNonEmptyString(schemaVersion)) return fail("malformed");
  if (schemaVersion !== EVIDENCE_SCHEMA_VERSION) return fail("unsupported");

  const evidenceId = fields.evidenceId;
  const sessionId = fields.sessionId;
  const sourceEventRef = fields.sourceEventRef;
  const redactedSummary = fields.redactedSummary;
  const createdAt = fields.createdAt;
  const expiresAt = fields.expiresAt;
  if (
    !isNonEmptyString(evidenceId) ||
    !isNonEmptyString(sessionId) ||
    !isNonEmptyString(sourceEventRef) ||
    !isNonEmptyString(redactedSummary) ||
    !isNonEmptyString(createdAt) ||
    !isNonEmptyString(expiresAt)
  ) {
    return fail("malformed");
  }

  const rawAuthorizationRef = fields.sourceAuthorizationRef;
  if (
    rawAuthorizationRef !== undefined &&
    !isNonEmptyString(rawAuthorizationRef)
  ) {
    return fail("malformed");
  }
  const sourceAuthorizationRef =
    rawAuthorizationRef === undefined ? undefined : rawAuthorizationRef;

  const rawProofRef = fields.transmissionProofRef;
  if (rawProofRef !== undefined && !isNonEmptyString(rawProofRef)) {
    return fail("malformed");
  }
  const transmissionProofRef =
    rawProofRef === undefined ? undefined : rawProofRef;

  const fixture = readSessionFixture(session);
  if (fixture === null) return fail("malformed");
  if (sessionId !== fixture.sessionId) return fail("cross_session");

  const nowMs = parseSessionInstantMs(nowIso);
  const createdAtMs = parseSessionInstantMs(createdAt);
  const expiresAtMs = parseSessionInstantMs(expiresAt);
  if (nowMs === null || createdAtMs === null || expiresAtMs === null) {
    return fail("malformed");
  }
  if (expiresAtMs - createdAtMs > EVIDENCE_MAX_LIFETIME_MS) {
    return fail("malformed");
  }
  if (nowMs >= expiresAtMs) return fail("expired");
  if (expiresAtMs < createdAtMs) return fail("malformed");

  const fairnessReason = scanFairnessDenylist(redactedSummary);
  if (fairnessReason !== null) return fail(fairnessReason);

  const refs: RecordRefs = {
    sourceEventRef,
    ...(sourceAuthorizationRef === undefined
      ? {}
      : { sourceAuthorizationRef }),
    ...(transmissionProofRef === undefined ? {} : { transmissionProofRef }),
  };

  let sourceReason: EvidenceInvalidReason | null = null;
  if (kind === "statement_summary") {
    sourceReason = checkStatementEvidence(refs, fixture);
  } else if (kind === "event") {
    sourceReason = checkEventFixture(fixture, sourceEventRef, nowMs);
  } else {
    sourceReason = checkVisualEvidence(refs, fixture, nowMs);
  }
  if (sourceReason !== null) return fail(sourceReason);

  const normalized: EvidenceRecord = {
    schema_version: EVIDENCE_SCHEMA_VERSION,
    evidenceId,
    sessionId,
    kind,
    sourceEventRef,
    ...(sourceAuthorizationRef === undefined
      ? {}
      : { sourceAuthorizationRef }),
    ...(transmissionProofRef === undefined ? {} : { transmissionProofRef }),
    redactedSummary,
    createdAt,
    expiresAt,
  };
  return { ok: true, value: Object.freeze(normalized) };
}
