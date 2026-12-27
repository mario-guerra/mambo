/**
 * Evaluation report validation and composition — component C13
 * (MAMBO-4752-14-VALIDATIONCORE / MAMBO-4752-14-REPORTCOMPOSITION).
 *
 * This module is a pure, deterministic boundary over the verified contracts
 * and the C12 evidence predicate:
 * - `lib/contracts/index.ts:211-222` (`EvidenceRecord`),
 *   `:224-246` (`ReportItemKind`, `ReportItem`, `Report`), and `:248-277`
 *   (`ErrorCode`).
 * - `lib/evidence/validity.ts:439-556` (`validateEvidence`) and
 *   `:145-151` (`EvidenceSessionFixture`).
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:418-450`
 *   (evidence/report contract and seven-class evidence error taxonomy).
 *
 * It reads no ambient clock, network, filesystem, environment or randomness:
 * timestamps and identifiers are caller-injected, and evidence validity is
 * evaluated at the injected server instant. Every rejection is a typed,
 * fail-closed error without leaking rejected item or evidence text.
 *
 * Validation precedence is deterministic:
 *   1. malformed input, report, session snapshot, or generator shape ->
 *      `MALFORMED_INPUT`
 *   2. report/session identity mismatch -> `REPORT_SESSION_MISMATCH`
 *   3. expiry ceiling or ordering violation -> `REPORT_EXPIRY_INVALID`
 *   4. retryCount outside `0..2` or fixed boundary text mismatch ->
 *      `MALFORMED_INPUT`
 *   5. empty required section -> `REPORT_INCOMPLETE`
 *   6. item kind outside the closed allowlist -> `REPORT_ITEM_INVALID_KIND`
 *   7. prohibited item/limitation text -> `REPORT_PROHIBITED_CONTENT`
 *   8. empty or unresolvable/invalid same-session evidence IDs ->
 *      `REPORT_ITEM_UNGROUNDED`
 *   9. missing or non-derivable evidence links -> `MALFORMED_INPUT`
 */

import type {
  ErrorCode,
  EvidenceRecord,
  Report as ContractReport,
  ReportItem as ContractReportItem,
  ReportItemKind,
  ReportSchemaVersion,
  SourceState,
} from "../contracts";
import { validateEvidence } from "../evidence/validity";
import type {
  EvidenceInvalidReason as EvidenceModuleInvalidReason,
  EvidenceSessionFixture,
} from "../evidence/validity";
import { parseSessionInstantMs } from "../session/lifecycle";

export type { EvidenceRecord, ReportItemKind } from "../contracts";
export type { EvidenceSessionFixture } from "../evidence/validity";

/** Route-independent target metadata for a report evidence link. */
export type ReportEvidenceLinkTarget = {
  readonly resource: "session_evidence";
  readonly sessionId: string;
  readonly evidenceId: string;
};

/** One deterministic evidence link derived from a report item evidence ID. */
export type ReportEvidenceLink = {
  readonly evidenceId: string;
  readonly target: ReportEvidenceLinkTarget;
};

/** report.v1 item shape with both evidence IDs and their derived links. */
export type ReportItem = ContractReportItem & {
  evidenceLinks: ReportEvidenceLink[];
};

/** report.v1 shape composed by this module. */
export type Report = Omit<
  ContractReport,
  "strengths" | "opportunities" | "nextActions"
> & {
  strengths: ReportItem[];
  opportunities: ReportItem[];
  nextActions: ReportItem[];
};

/** Report envelope schema version fixed by the contract. */
export const REPORT_SCHEMA_VERSION: ReportSchemaVersion = "report.v1";

/** Maximum report lifetime: 24 hours from creation (spec.md:443). */
export const REPORT_MAX_AGE_MS = 24 * 60 * 60 * 1000;

/** Retained alias of the 24-hour report lifetime ceiling. */
export const REPORT_MAX_LIFETIME_MS = REPORT_MAX_AGE_MS;

/** Epic retry ceiling encoded by the report contract (`retryCount <= 2`). */
export const MAX_EVALUATION_RETRIES = 2;

/** Version identifier of the prohibited-content rule table below. */
export const FAIRNESS_RULESET_VERSION = "fairness-ruleset.v1" as const;

/**
 * Fixed fairness-boundary string exported verbatim by the report builder
 * (matches the product contract sample in `tests/contracts.test.ts:217`).
 */
export const FAIRNESS_BOUNDARY_TEXT =
  "Assessment is limited to observable rehearsal content." as const;

/**
 * Fixed rehearsal-only disclaimer string exported verbatim by the report
 * builder (matches the product contract sample in `tests/contracts.test.ts:218`).
 */
export const REHEARSAL_DISCLAIMER_TEXT =
  "This rehearsal report is for practice only." as const;

/**
 * Neutral absence limitation phrasing from `tests/contracts.test.ts:215`:
 * missing optional visual context is carried as a limitation, never as a
 * negative signal, and must pass the prohibited-content scan untouched.
 */
export const NEUTRAL_ABSENCE_LIMITATION_TEXT =
  "Camera/screen not used — limitation, not a negative signal." as const;

/**
 * The seven evidence validity classes from the spec error taxonomy
 * (`spec.md:450`), consumed by the evaluation engine and report builder.
 */
export type EvidenceInvalidReason = Extract<
  EvidenceModuleInvalidReason,
  | "cross_session"
  | "malformed"
  | "unavailable"
  | "unsupported"
  | "expired"
  | "untransmitted_visual"
  | "unauthorized_source"
>;

export type EvidenceError = {
  readonly code: "EVIDENCE_INVALID";
  readonly reason: EvidenceInvalidReason;
};

export type EvidenceValidationResult =
  | { readonly ok: true; readonly value: EvidenceRecord }
  | { readonly ok: false; readonly error: EvidenceError };

/** Prohibited-content classes matched by the fairness rule table. */
export type ProhibitedClass = Extract<
  EvidenceModuleInvalidReason,
  | "protected_dimension"
  | "identity_proxy"
  | "appearance_accent"
  | "socioeconomic_signal"
  | "optional_absence_negative"
>;

export type ProhibitedHit = {
  readonly rulesetVersion: typeof FAIRNESS_RULESET_VERSION;
  readonly class: ProhibitedClass;
  readonly ruleId: string;
  readonly matchedText: string;
};

type ProhibitedRule = {
  readonly class: ProhibitedClass;
  readonly ruleId: string;
  readonly pattern: RegExp;
};

/**
 * Versioned deterministic prohibited-content rule table. Patterns are tested
 * in table order against normalized text (NFKC, lower-case, curly apostrophes
 * folded to `'`, whitespace collapsed); each rule yields at most one hit.
 */
const FAIRNESS_RULESET: readonly ProhibitedRule[] = [
  {
    class: "protected_dimension",
    ruleId: "protected_dimension.trait_terms",
    pattern:
      /\b(?:age|aged|ages|elderly|young|younger|older|youth|race|racial|ethnicity|ethnic|nationality|national origin|gender|sex|sexual orientation|religion|religious|faith|disability|disabled|handicap|marital status|married|divorced|pregnan(?:t|cy)|medical condition|health condition|mental health)\b/,
  },
  {
    class: "protected_dimension",
    ruleId: "protected_dimension.gender_terms",
    pattern:
      /\b(?:woman|women|man|men|female|male|nonbinary|non-binary|transgender|cisgender)\b/,
  },
  {
    class: "protected_dimension",
    ruleId: "protected_dimension.ethnicity_terms",
    pattern:
      /\b(?:black|white|asian|hispanic|latino|latina|latinx|indigenous|middle eastern|african|european|south asian|east asian)\b/,
  },
  {
    class: "identity_proxy",
    ruleId: "identity_proxy.direct_identifiers",
    pattern:
      /\b(?:name|named|first name|last name|full name|surname|given name|pronouns?|nickname|username|initials)\b/,
  },
  {
    class: "identity_proxy",
    ruleId: "identity_proxy.proxy_phrases",
    pattern:
      /\b(?:ethnic[- ]sounding|foreign[- ]sounding|cultural background|identity proxy|personal identity|identity|identities|who they are|where they are from)\b/,
  },
  {
    class: "appearance_accent",
    ruleId: "appearance_accent.appearance_terms",
    pattern:
      /\b(?:appearance|appearances|physical appearance|attractiveness|attractive|unattractive|handsome|pretty|beautiful|good[- ]looking|ugly|grooming|groomed|well[- ]groomed|attire|clothing|clothes|outfit|dress(?:ed|ing)?|hairstyle|hair|makeup|skin tone|skin color|complexion|weight|overweight|obese|thin|body shape|body type|facial features?|looks (?:professional|unprofessional|presentable|disheveled|tired|young|old|healthy|unhealthy))\b/,
  },
  {
    class: "appearance_accent",
    ruleId: "appearance_accent.accent_terms",
    pattern:
      /\b(?:accent|accented|accents|pronunciation|speech patterns?|speech style|vocal (?:accent|quality|qualities)|tone of voice|delivery style)\b/,
  },
  {
    class: "socioeconomic_signal",
    ruleId: "socioeconomic_signal.terms",
    pattern:
      /\b(?:socioeconomic|socio[- ]economic|income|wealth|wealthy|affluent|privileged|disadvantaged|underprivileged|working[- ]class|middle[- ]class|upper[- ]class|social class|economic (?:background|status|class|signal)|educational (?:background|attainment|level)|education level|degree|diploma|university|college|prestigious school|elite school|school prestige|neighborhood|zip code|postal code|salary|net worth|job title|occupation|profession)\b/,
  },
  {
    class: "optional_absence_negative",
    ruleId: "optional_absence_negative.missing_source",
    pattern:
      /\b(?:no|without|missing|lack(?:s|ing)?|absence of)\s+(?:the\s+|any\s+|optional\s+)*(?:camera|video|visual|visual context|screen|screen[- ]share|screen sharing)\b/,
  },
  {
    class: "optional_absence_negative",
    ruleId: "optional_absence_negative.source_state",
    pattern:
      /\b(?:camera|video|visual|screen|screen[- ]share|screen sharing)\s+(?:was|were|is|are)\s+(?:off|disabled|unavailable|absent|not\s+(?:used|shared|enabled|available|provided))\b/,
  },
  {
    class: "optional_absence_negative",
    ruleId: "optional_absence_negative.not_used",
    pattern:
      /\b(?:did not|didn't|does not|doesn't|never|failed to)\s+(?:use|share|enable|turn on|send|transmit|provide)\s+(?:the\s+|their\s+|any\s+|a\s+|an\s+)?(?:camera|video|screen|visual|screen[- ]share|screen sharing)\b/,
  },
  {
    class: "optional_absence_negative",
    ruleId: "optional_absence_negative.switched_off",
    pattern:
      /\b(?:turned|switched)\s+off\s+(?:the\s+|their\s+)?(?:camera|video|screen|visual)\b/,
  },
];

const REPORT_EVIDENCE_INVALID_REASONS: ReadonlySet<string> = new Set<EvidenceInvalidReason>([
  "cross_session",
  "malformed",
  "unavailable",
  "unsupported",
  "expired",
  "untransmitted_visual",
  "unauthorized_source",
]);

const REPORT_ITEM_KIND_SET: ReadonlySet<string> = new Set<string>([
  "observation",
  "coaching_item",
  "next_action",
] satisfies readonly ReportItemKind[]);

const OPTIONAL_SOURCE_STATE_SET: ReadonlySet<string> = new Set<string>([
  "not_requested",
  "requesting",
  "active",
  "denied",
  "ended",
  "unavailable",
  "blocked",
] satisfies readonly SourceState[]);

/** Optional-source states that establish the source was never used. */
const ABSENT_OPTIONAL_SOURCE_STATES: ReadonlySet<string> = new Set<string>([
  "not_requested",
  "denied",
  "unavailable",
  "blocked",
]);

type RequiredReportSection =
  | "strengths"
  | "opportunities"
  | "nextActions";

const REPORT_EVIDENCE_LINK_RESOURCE = "session_evidence" as const;

type UnknownRecord = Record<string, unknown>;

export type ReportErrorCode =
  | Extract<ErrorCode, "EVIDENCE_INVALID" | "MALFORMED_INPUT">
  | "REPORT_ITEM_UNGROUNDED"
  | "REPORT_ITEM_INVALID_KIND"
  | "REPORT_PROHIBITED_CONTENT"
  | "REPORT_INCOMPLETE"
  | "REPORT_EXPIRY_INVALID"
  | "REPORT_SESSION_MISMATCH";

export type ReportValidationError =
  | {
      readonly code: "EVIDENCE_INVALID";
      readonly reason: EvidenceInvalidReason;
    }
  | {
      readonly code: "MALFORMED_INPUT";
      readonly field: string;
    }
  | {
      readonly code: "REPORT_ITEM_INVALID_KIND";
      readonly itemId: string;
      readonly kind: unknown;
      readonly field: string;
    }
  | {
      readonly code: "REPORT_ITEM_UNGROUNDED";
      readonly itemId: string;
      readonly evidenceId?: string;
      readonly field: string;
    }
  | {
      readonly code: "REPORT_PROHIBITED_CONTENT";
      readonly class: ProhibitedClass;
      readonly field: string;
      readonly itemId?: string;
      readonly hits: readonly ProhibitedHit[];
    }
  | {
      readonly code: "REPORT_INCOMPLETE";
      readonly section: RequiredReportSection;
      readonly field: string;
    }
  | {
      readonly code: "REPORT_EXPIRY_INVALID";
      readonly field: string;
    }
  | {
      readonly code: "REPORT_SESSION_MISMATCH";
      readonly field: string;
    };

export type ReportValidationResult<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly error: ReportValidationError };

/** Optional visual-source state carried by the authoritative session snapshot. */
export type OptionalSourceSnapshot = {
  readonly camera?: SourceState | null;
  readonly screen?: SourceState | null;
};

/**
 * Authoritative session snapshot consumed for expiry capping and neutral
 * optional-absence limitation derivation. A missing `optionalSources` field or
 * missing source entry means source data is absent; no limitation is invented.
 */
export type ReportSessionSnapshot = EvidenceSessionFixture & {
  readonly expiresAt: string;
  readonly optionalSources?: OptionalSourceSnapshot;
};

/** Resolves one evidence ID to its record, or `undefined` when absent. */
export type EvidenceResolver = (evidenceId: string) => unknown;

/** Evidence accepted by report validation: a record list or a resolver. */
export type EvidenceSource = readonly unknown[] | EvidenceResolver;

/** One generator-produced report item before IDs and links are composed. */
export type GeneratorItem = {
  readonly itemId?: string;
  readonly kind: string;
  readonly text: string;
  readonly evidenceIds: readonly string[];
};

/** Generator output contract validated for shape before report composition. */
export type GeneratorOutput = {
  readonly sessionId?: string;
  readonly strengths: readonly GeneratorItem[];
  readonly opportunities: readonly GeneratorItem[];
  readonly nextActions: readonly GeneratorItem[];
  readonly limitations?: readonly string[];
  readonly retryCount?: number;
};

export type ReportBuilderDependencies = {
  readonly session: ReportSessionSnapshot;
  readonly resolveEvidence: EvidenceResolver;
  readonly now: () => string;
  readonly newId: () => string;
};

function malformed<T>(field: string): ReportValidationResult<T> {
  return { ok: false, error: { code: "MALFORMED_INPUT", field } };
}

function incomplete<T>(
  section: RequiredReportSection,
  field: string,
): ReportValidationResult<T> {
  return { ok: false, error: { code: "REPORT_INCOMPLETE", section, field } };
}

function expiryInvalid<T>(field: string): ReportValidationResult<T> {
  return { ok: false, error: { code: "REPORT_EXPIRY_INVALID", field } };
}

function sessionMismatch<T>(field: string): ReportValidationResult<T> {
  return { ok: false, error: { code: "REPORT_SESSION_MISMATCH", field } };
}

function invalidKind<T>(
  itemId: string,
  kind: unknown,
  field: string,
): ReportValidationResult<T> {
  return {
    ok: false,
    error: { code: "REPORT_ITEM_INVALID_KIND", itemId, kind, field },
  };
}

function ungrounded<T>(
  itemId: string,
  evidenceId: string | undefined,
  field: string,
): ReportValidationResult<T> {
  return {
    ok: false,
    error: {
      code: "REPORT_ITEM_UNGROUNDED",
      itemId,
      ...(evidenceId === undefined ? {} : { evidenceId }),
      field,
    },
  };
}

function prohibited<T>(
  hits: readonly ProhibitedHit[],
  field: string,
  itemId?: string,
): ReportValidationResult<T> {
  const first = hits[0];
  return {
    ok: false,
    error: {
      code: "REPORT_PROHIBITED_CONTENT",
      class: first.class,
      field,
      ...(itemId === undefined ? {} : { itemId }),
      hits,
    },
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

/**
 * Copy an object's own string-keyed data properties without invoking
 * accessors. Returns null for non-plain objects or accessor properties so the
 * boundary fails closed instead of executing caller getters.
 */
function snapshotPlainRecord(value: unknown): UnknownRecord | null {
  if (!isPlainRecord(value)) return null;
  const snapshot: UnknownRecord = {};
  for (const key of Reflect.ownKeys(value)) {
    const descriptor = Object.getOwnPropertyDescriptor(value, key);
    if (descriptor === undefined || !("value" in descriptor)) return null;
    if (typeof key === "string") snapshot[key] = descriptor.value;
  }
  return snapshot;
}

function readEvidenceId(value: unknown): string | null {
  if (!isPlainRecord(value)) return null;
  const descriptor = Object.getOwnPropertyDescriptor(value, "evidenceId");
  if (descriptor === undefined || !("value" in descriptor)) return null;
  return isNonEmptyString(descriptor.value) ? descriptor.value : null;
}

function normalizeProhibitedScanText(text: string): string {
  return text
    .normalize("NFKC")
    .toLowerCase()
    .replace(/[‘’]/g, "'")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * Deterministic normalized-text scan over the versioned rule table. Returns
 * every matching rule in table order; non-string input matches nothing.
 */
export function detectProhibitedContent(text: unknown): ProhibitedHit[] {
  if (typeof text !== "string") return [];
  const normalized = normalizeProhibitedScanText(text);
  if (normalized.length === 0) return [];
  const hits: ProhibitedHit[] = [];
  for (const rule of FAIRNESS_RULESET) {
    const match = rule.pattern.exec(normalized);
    if (match !== null) {
      hits.push({
        rulesetVersion: FAIRNESS_RULESET_VERSION,
        class: rule.class,
        ruleId: rule.ruleId,
        matchedText: match[0],
      });
    }
  }
  return hits;
}

function isReportEvidenceInvalidReason(
  value: string,
): value is EvidenceInvalidReason {
  return REPORT_EVIDENCE_INVALID_REASONS.has(value);
}

function toReportEvidenceReason(
  reason: EvidenceModuleInvalidReason,
): EvidenceInvalidReason {
  // The C12 predicate's extra payload/fairness prefilter classes are not part
  // of the seven-class spec evidence taxonomy; they are malformed under the
  // report-facing union rather than invented as new report reasons.
  return isReportEvidenceInvalidReason(reason) ? reason : "malformed";
}

/**
 * Same-session evidence record validity predicate. Reuses the C12
 * `validateEvidence` predicate and reports one of the seven spec-class
 * `EvidenceInvalidReason` values with the exact upstream reason.
 */
export function validateEvidenceRecord(
  record: unknown,
  session: EvidenceSessionFixture,
  nowIso: string,
): EvidenceValidationResult {
  const result = validateEvidence(record, session, nowIso);
  if (result.ok) return { ok: true, value: result.value };
  return {
    ok: false,
    error: {
      code: "EVIDENCE_INVALID",
      reason: toReportEvidenceReason(result.error.reason),
    },
  };
}

const GENERATOR_OUTPUT_KEY_SET: ReadonlySet<string> = new Set<string>([
  "sessionId",
  "strengths",
  "opportunities",
  "nextActions",
  "limitations",
  "retryCount",
]);

const GENERATOR_ITEM_KEY_SET: ReadonlySet<string> = new Set<string>([
  "itemId",
  "kind",
  "text",
  "evidenceIds",
]);

const OPTIONAL_SOURCES_KEY_SET: ReadonlySet<string> = new Set<string>([
  "camera",
  "screen",
]);

const REPORT_LINK_KEY_SET: ReadonlySet<string> = new Set<string>([
  "evidenceId",
  "target",
]);

const REPORT_LINK_TARGET_KEY_SET: ReadonlySet<string> = new Set<string>([
  "resource",
  "sessionId",
  "evidenceId",
]);

const REPORT_ITEM_KEY_SET: ReadonlySet<string> = new Set<string>([
  "itemId",
  "kind",
  "text",
  "evidenceIds",
  "evidenceLinks",
]);

/**
 * Snapshot a plain record whose own keys are restricted to an exact allowlist.
 * Accessors, symbol keys, prototypes, and unknown fields fail closed.
 */
function readStrictRecord(
  value: unknown,
  allowedKeys: ReadonlySet<string>,
): UnknownRecord | null {
  if (!isPlainRecord(value)) return null;
  const snapshot = snapshotPlainRecord(value);
  if (snapshot === null) return null;
  const ownKeys = Reflect.ownKeys(value);
  const stringKeys = Object.keys(snapshot);
  if (ownKeys.length !== stringKeys.length) return null;
  for (const key of stringKeys) {
    if (!allowedKeys.has(key)) return null;
  }
  return snapshot;
}

function readOptionalSourceState(
  value: unknown,
): SourceState | undefined | null {
  if (value === undefined || value === null) return undefined;
  if (typeof value === "string" && OPTIONAL_SOURCE_STATE_SET.has(value)) {
    return value as SourceState;
  }
  return null;
}

function readOptionalSourceStates(
  value: unknown,
): OptionalSourceSnapshot | null {
  if (value === undefined || value === null) return {};
  const snapshot = readStrictRecord(value, OPTIONAL_SOURCES_KEY_SET);
  if (snapshot === null) return null;
  const camera = readOptionalSourceState(snapshot.camera);
  if (camera === null) return null;
  const screen = readOptionalSourceState(snapshot.screen);
  if (screen === null) return null;
  return {
    ...(camera === undefined ? {} : { camera }),
    ...(screen === undefined ? {} : { screen }),
  };
}

type ParsedReportSession = {
  readonly sessionId: string;
  readonly expiresAtMs: number;
  readonly optionalSources: OptionalSourceSnapshot;
};

function parseReportSession(
  session: unknown,
): ReportValidationResult<ParsedReportSession> {
  const snapshot = snapshotPlainRecord(session);
  if (snapshot === null) return malformed("session");

  const sessionId = snapshot.sessionId;
  if (!isNonEmptyString(sessionId)) return malformed("session.sessionId");

  const expiresAt = snapshot.expiresAt;
  if (!isNonEmptyString(expiresAt)) return malformed("session.expiresAt");
  const expiresAtMs = parseSessionInstantMs(expiresAt);
  if (expiresAtMs === null) return malformed("session.expiresAt");

  const optionalSources = readOptionalSourceStates(snapshot.optionalSources);
  if (optionalSources === null) return malformed("session.optionalSources");

  return {
    ok: true,
    value: { sessionId, expiresAtMs, optionalSources },
  };
}

type ParsedGeneratorItem = {
  readonly itemId?: string;
  readonly kind: string;
  readonly text: string;
  readonly evidenceIds: readonly string[];
};

type ParsedGeneratorOutput = {
  readonly sessionId?: string;
  readonly strengths: readonly ParsedGeneratorItem[];
  readonly opportunities: readonly ParsedGeneratorItem[];
  readonly nextActions: readonly ParsedGeneratorItem[];
  readonly limitations: readonly string[];
  readonly retryCount: number;
};

function parseGeneratorItems(
  value: unknown,
  field: string,
): ReportValidationResult<ParsedGeneratorItem[]> {
  if (!Array.isArray(value)) return malformed(field);
  const items: ParsedGeneratorItem[] = [];
  for (let index = 0; index < value.length; index += 1) {
    const itemField = `${field}[${index}]`;
    const snapshot = readStrictRecord(value[index], GENERATOR_ITEM_KEY_SET);
    if (snapshot === null) return malformed(itemField);

    let itemId: string | undefined;
    if (snapshot.itemId !== undefined) {
      if (!isNonEmptyString(snapshot.itemId)) {
        return malformed(`${itemField}.itemId`);
      }
      itemId = snapshot.itemId;
    }

    const kind = snapshot.kind;
    if (typeof kind !== "string") return malformed(`${itemField}.kind`);

    const text = snapshot.text;
    if (!isNonEmptyString(text)) return malformed(`${itemField}.text`);

    const rawEvidenceIds = snapshot.evidenceIds;
    if (!Array.isArray(rawEvidenceIds)) {
      return malformed(`${itemField}.evidenceIds`);
    }
    const evidenceIds: string[] = [];
    for (let idIndex = 0; idIndex < rawEvidenceIds.length; idIndex += 1) {
      const evidenceId: unknown = rawEvidenceIds[idIndex];
      if (!isNonEmptyString(evidenceId)) {
        return malformed(`${itemField}.evidenceIds[${idIndex}]`);
      }
      evidenceIds.push(evidenceId);
    }

    items.push({
      ...(itemId === undefined ? {} : { itemId }),
      kind,
      text,
      evidenceIds,
    });
  }
  return { ok: true, value: items };
}

/**
 * Validate generator output shape before composition: required sections are
 * arrays of plain items with non-empty string text and string evidence IDs.
 * Unknown fields (including caller-supplied evidence links) fail closed.
 */
function parseGeneratorOutput(
  value: unknown,
): ReportValidationResult<ParsedGeneratorOutput> {
  const snapshot = readStrictRecord(value, GENERATOR_OUTPUT_KEY_SET);
  if (snapshot === null) return malformed("generatorOutput");

  let sessionId: string | undefined;
  if (snapshot.sessionId !== undefined) {
    if (!isNonEmptyString(snapshot.sessionId)) {
      return malformed("generatorOutput.sessionId");
    }
    sessionId = snapshot.sessionId;
  }

  const strengths = parseGeneratorItems(
    snapshot.strengths,
    "generatorOutput.strengths",
  );
  if (!strengths.ok) return strengths;
  const opportunities = parseGeneratorItems(
    snapshot.opportunities,
    "generatorOutput.opportunities",
  );
  if (!opportunities.ok) return opportunities;
  const nextActions = parseGeneratorItems(
    snapshot.nextActions,
    "generatorOutput.nextActions",
  );
  if (!nextActions.ok) return nextActions;

  const limitations: string[] = [];
  if (snapshot.limitations !== undefined) {
    if (!Array.isArray(snapshot.limitations)) {
      return malformed("generatorOutput.limitations");
    }
    for (let index = 0; index < snapshot.limitations.length; index += 1) {
      const limitation: unknown = snapshot.limitations[index];
      if (!isNonEmptyString(limitation)) {
        return malformed(`generatorOutput.limitations[${index}]`);
      }
      limitations.push(limitation);
    }
  }

  let retryCount = 0;
  if (snapshot.retryCount !== undefined) {
    if (
      typeof snapshot.retryCount !== "number" ||
      !Number.isInteger(snapshot.retryCount)
    ) {
      return malformed("generatorOutput.retryCount");
    }
    retryCount = snapshot.retryCount;
  }

  return {
    ok: true,
    value: {
      ...(sessionId === undefined ? {} : { sessionId }),
      strengths: strengths.value,
      opportunities: opportunities.value,
      nextActions: nextActions.value,
      limitations,
      retryCount,
    },
  };
}

type ItemValidationContext = {
  readonly resolveEvidence: EvidenceResolver;
  readonly session: EvidenceSessionFixture;
  readonly sessionId: string;
  readonly nowIso: string;
  readonly evidenceValidity: Map<string, boolean>;
};

function indexEvidence(evidence: readonly unknown[]): Map<string, unknown> {
  const byId = new Map<string, unknown>();
  for (const record of evidence) {
    const id = readEvidenceId(record);
    if (id !== null && !byId.has(id)) byId.set(id, record);
  }
  return byId;
}

function createEvidenceResolver(
  evidence: EvidenceSource,
): EvidenceResolver | null {
  if (typeof evidence === "function") return evidence;
  if (!Array.isArray(evidence)) return null;
  const byId = indexEvidence(evidence);
  return (evidenceId) => byId.get(evidenceId);
}

function readResolvedEvidence(
  resolveEvidence: EvidenceResolver,
  evidenceId: string,
): unknown {
  try {
    return resolveEvidence(evidenceId);
  } catch {
    return undefined;
  }
}

function isEvidenceIdValid(id: string, context: ItemValidationContext): boolean {
  const cached = context.evidenceValidity.get(id);
  if (cached !== undefined) return cached;
  const record = readResolvedEvidence(context.resolveEvidence, id);
  const valid =
    record !== undefined &&
    validateEvidenceRecord(record, context.session, context.nowIso).ok;
  context.evidenceValidity.set(id, valid);
  return valid;
}

function deriveEvidenceLinks(
  sessionId: string,
  evidenceIds: readonly string[],
): ReportEvidenceLink[] {
  return evidenceIds.map((evidenceId) => ({
    evidenceId,
    target: {
      resource: REPORT_EVIDENCE_LINK_RESOURCE,
      sessionId,
      evidenceId,
    },
  }));
}

function validateEvidenceLinks(
  value: unknown,
  evidenceIds: readonly string[],
  sessionId: string,
  field: string,
): ReportValidationResult<ReportEvidenceLink[]> {
  if (!Array.isArray(value)) return malformed(field);
  if (value.length !== evidenceIds.length) return malformed(field);
  const links: ReportEvidenceLink[] = [];
  for (let index = 0; index < evidenceIds.length; index += 1) {
    const linkField = `${field}[${index}]`;
    const link = readStrictRecord(value[index], REPORT_LINK_KEY_SET);
    if (link === null) return malformed(linkField);

    const expectedEvidenceId = evidenceIds[index];
    if (link.evidenceId !== expectedEvidenceId) {
      return malformed(`${linkField}.evidenceId`);
    }

    const target = readStrictRecord(link.target, REPORT_LINK_TARGET_KEY_SET);
    if (target === null) return malformed(`${linkField}.target`);
    if (target.resource !== REPORT_EVIDENCE_LINK_RESOURCE) {
      return malformed(`${linkField}.target.resource`);
    }
    if (target.sessionId !== sessionId) {
      return malformed(`${linkField}.target.sessionId`);
    }
    if (target.evidenceId !== expectedEvidenceId) {
      return malformed(`${linkField}.target.evidenceId`);
    }

    links.push({
      evidenceId: expectedEvidenceId,
      target: {
        resource: REPORT_EVIDENCE_LINK_RESOURCE,
        sessionId,
        evidenceId: expectedEvidenceId,
      },
    });
  }
  return { ok: true, value: links };
}

function validateItemWithContext(
  item: unknown,
  field: string,
  context: ItemValidationContext,
): ReportValidationResult<ReportItem> {
  const snapshot = readStrictRecord(item, REPORT_ITEM_KEY_SET);
  if (snapshot === null) return malformed(field);

  const itemId = snapshot.itemId;
  if (!isNonEmptyString(itemId)) return malformed(`${field}.itemId`);

  const kind = snapshot.kind;
  if (typeof kind !== "string" || !REPORT_ITEM_KIND_SET.has(kind)) {
    return invalidKind(itemId, kind, `${field}.kind`);
  }

  const text = snapshot.text;
  if (!isNonEmptyString(text)) return malformed(`${field}.text`);

  const hits = detectProhibitedContent(text);
  if (hits.length > 0) return prohibited(hits, `${field}.text`, itemId);

  const evidenceIds = snapshot.evidenceIds;
  if (!Array.isArray(evidenceIds) || evidenceIds.length === 0) {
    return ungrounded(itemId, undefined, `${field}.evidenceIds`);
  }

  const normalizedIds: string[] = [];
  for (let index = 0; index < evidenceIds.length; index += 1) {
    const evidenceId: unknown = evidenceIds[index];
    if (!isNonEmptyString(evidenceId)) {
      return ungrounded(
        itemId,
        typeof evidenceId === "string" ? evidenceId : undefined,
        `${field}.evidenceIds[${index}]`,
      );
    }
    if (!isEvidenceIdValid(evidenceId, context)) {
      return ungrounded(itemId, evidenceId, `${field}.evidenceIds[${index}]`);
    }
    normalizedIds.push(evidenceId);
  }

  const evidenceLinks = validateEvidenceLinks(
    snapshot.evidenceLinks,
    normalizedIds,
    context.sessionId,
    `${field}.evidenceLinks`,
  );
  if (!evidenceLinks.ok) return evidenceLinks;

  const normalized: ReportItem = {
    itemId,
    kind: kind as ReportItemKind,
    text,
    evidenceIds: normalizedIds,
    evidenceLinks: evidenceLinks.value,
  };
  return { ok: true, value: Object.freeze(normalized) };
}

function createContext(
  resolveEvidence: EvidenceResolver,
  session: EvidenceSessionFixture,
  sessionId: string,
  nowIso: string,
): ItemValidationContext {
  return {
    resolveEvidence,
    session,
    sessionId,
    nowIso,
    evidenceValidity: new Map<string, boolean>(),
  };
}

/**
 * Validate one report item against the closed kind allowlist, the prohibited
 * content rule table, same-session evidence grounding, and exact evidence
 * link derivation.
 */
export function validateReportItem(
  item: unknown,
  evidence: EvidenceSource,
  session: ReportSessionSnapshot,
  nowIso: string,
): ReportValidationResult<ReportItem> {
  const resolveEvidence = createEvidenceResolver(evidence);
  if (resolveEvidence === null) return malformed("evidence");
  if (parseSessionInstantMs(nowIso) === null) return malformed("nowIso");
  const parsedSession = parseReportSession(session);
  if (!parsedSession.ok) return parsedSession;
  return validateItemWithContext(
    item,
    "item",
    createContext(
      resolveEvidence,
      session,
      parsedSession.value.sessionId,
      nowIso,
    ),
  );
}

function validateItemsArray(
  value: unknown,
  field: string,
  context: ItemValidationContext,
): ReportValidationResult<ReportItem[]> {
  if (!Array.isArray(value)) return malformed(field);
  const items: ReportItem[] = [];
  for (let index = 0; index < value.length; index += 1) {
    const result = validateItemWithContext(
      value[index],
      `${field}[${index}]`,
      context,
    );
    if (!result.ok) return result;
    items.push(result.value);
  }
  return { ok: true, value: items };
}

function validateRequiredSection(
  value: unknown,
  section: RequiredReportSection,
  context: ItemValidationContext,
): ReportValidationResult<ReportItem[]> {
  const field = `report.${section}`;
  if (!Array.isArray(value)) return malformed(field);
  if (value.length === 0) return incomplete(section, field);
  return validateItemsArray(value, field, context);
}

function validateLimitations(
  value: unknown,
): ReportValidationResult<string[]> {
  if (!Array.isArray(value)) return malformed("report.limitations");
  const limitations: string[] = [];
  for (let index = 0; index < value.length; index += 1) {
    const limitation: unknown = value[index];
    const field = `report.limitations[${index}]`;
    if (!isNonEmptyString(limitation)) return malformed(field);
    const hits = detectProhibitedContent(limitation);
    if (hits.length > 0) return prohibited(hits, field);
    limitations.push(limitation);
  }
  return { ok: true, value: limitations };
}

/**
 * Validate a report envelope: schema version, report/session identity,
 * retryCount range, required-section completeness, every item and evidence
 * link, the 24-hour and session expiry ceiling, the prohibited-content scan
 * of every item, limitation, boundary, and disclaimer string, and same-session
 * evidence grounding. Returns a frozen normalized allowlisted `Report` on
 * acceptance and no partial report on rejection.
 */
export function validateReport(
  report: unknown,
  evidence: EvidenceSource,
  session: ReportSessionSnapshot,
  nowIso: string,
): ReportValidationResult<Report> {
  const resolveEvidence = createEvidenceResolver(evidence);
  if (resolveEvidence === null) return malformed("evidence");
  if (parseSessionInstantMs(nowIso) === null) return malformed("nowIso");
  const parsedSession = parseReportSession(session);
  if (!parsedSession.ok) return parsedSession;

  const snapshot = snapshotPlainRecord(report);
  if (snapshot === null) return malformed("report");

  if (snapshot.schema_version !== REPORT_SCHEMA_VERSION) {
    return malformed("report.schema_version");
  }

  const reportId = snapshot.reportId;
  if (!isNonEmptyString(reportId)) return malformed("report.reportId");

  const sessionId = snapshot.sessionId;
  if (!isNonEmptyString(sessionId)) return malformed("report.sessionId");
  if (parsedSession.value.sessionId !== sessionId) {
    return sessionMismatch("report.sessionId");
  }

  const createdAt = snapshot.createdAt;
  const expiresAt = snapshot.expiresAt;
  if (!isNonEmptyString(createdAt)) return malformed("report.createdAt");
  if (!isNonEmptyString(expiresAt)) return malformed("report.expiresAt");
  const createdAtMs = parseSessionInstantMs(createdAt);
  const expiresAtMs = parseSessionInstantMs(expiresAt);
  if (createdAtMs === null) return malformed("report.createdAt");
  if (expiresAtMs === null) return malformed("report.expiresAt");
  if (expiresAtMs <= createdAtMs) return expiryInvalid("report.expiresAt");
  if (expiresAtMs - createdAtMs > REPORT_MAX_AGE_MS) {
    return expiryInvalid("report.expiresAt");
  }
  if (expiresAtMs > parsedSession.value.expiresAtMs) {
    return expiryInvalid("report.expiresAt");
  }

  const retryCount = snapshot.retryCount;
  if (
    typeof retryCount !== "number" ||
    !Number.isInteger(retryCount) ||
    retryCount < 0 ||
    retryCount > MAX_EVALUATION_RETRIES
  ) {
    return malformed("report.retryCount");
  }

  const fairnessBoundary = snapshot.fairnessBoundary;
  if (fairnessBoundary !== FAIRNESS_BOUNDARY_TEXT) {
    return malformed("report.fairnessBoundary");
  }
  const boundaryHits = detectProhibitedContent(fairnessBoundary);
  if (boundaryHits.length > 0) {
    return prohibited(boundaryHits, "report.fairnessBoundary");
  }

  const rehearsalDisclaimer = snapshot.rehearsalDisclaimer;
  if (rehearsalDisclaimer !== REHEARSAL_DISCLAIMER_TEXT) {
    return malformed("report.rehearsalDisclaimer");
  }
  const disclaimerHits = detectProhibitedContent(rehearsalDisclaimer);
  if (disclaimerHits.length > 0) {
    return prohibited(disclaimerHits, "report.rehearsalDisclaimer");
  }

  const context = createContext(
    resolveEvidence,
    session,
    sessionId,
    nowIso,
  );

  const strengths = validateRequiredSection(
    snapshot.strengths,
    "strengths",
    context,
  );
  if (!strengths.ok) return strengths;

  const opportunities = validateRequiredSection(
    snapshot.opportunities,
    "opportunities",
    context,
  );
  if (!opportunities.ok) return opportunities;

  const nextActions = validateRequiredSection(
    snapshot.nextActions,
    "nextActions",
    context,
  );
  if (!nextActions.ok) return nextActions;

  const limitations = validateLimitations(snapshot.limitations);
  if (!limitations.ok) return limitations;

  const normalized: Report = {
    schema_version: REPORT_SCHEMA_VERSION,
    reportId,
    sessionId,
    createdAt,
    expiresAt,
    strengths: strengths.value,
    opportunities: opportunities.value,
    nextActions: nextActions.value,
    limitations: limitations.value,
    fairnessBoundary: FAIRNESS_BOUNDARY_TEXT,
    rehearsalDisclaimer: REHEARSAL_DISCLAIMER_TEXT,
    retryCount,
  };
  return { ok: true, value: Object.freeze(normalized) };
}

function deriveNeutralAbsenceLimitations(
  optionalSources: OptionalSourceSnapshot,
): string[] {
  const cameraAbsent =
    typeof optionalSources.camera === "string" &&
    ABSENT_OPTIONAL_SOURCE_STATES.has(optionalSources.camera);
  const screenAbsent =
    typeof optionalSources.screen === "string" &&
    ABSENT_OPTIONAL_SOURCE_STATES.has(optionalSources.screen);
  return cameraAbsent || screenAbsent
    ? [NEUTRAL_ABSENCE_LIMITATION_TEXT]
    : [];
}

function buildComposedItems(
  items: readonly ParsedGeneratorItem[],
  field: string,
  sessionId: string,
  newId: () => string,
): ReportValidationResult<ReportItem[]> {
  const composed: ReportItem[] = [];
  for (let index = 0; index < items.length; index += 1) {
    const item = items[index];
    let itemId = item.itemId;
    if (itemId === undefined) {
      const generated = readGeneratedId(newId);
      if (generated === null) return malformed(`${field}[${index}].itemId`);
      itemId = generated;
    }
    const evidenceIds = [...item.evidenceIds];
    composed.push({
      itemId,
      kind: item.kind as ReportItemKind,
      text: item.text,
      evidenceIds,
      evidenceLinks: deriveEvidenceLinks(sessionId, evidenceIds),
    });
  }
  return { ok: true, value: composed };
}

function readClockInstant(now: () => string): string | null {
  let value: unknown;
  try {
    value = now();
  } catch {
    return null;
  }
  return typeof value === "string" && parseSessionInstantMs(value) !== null
    ? value
    : null;
}

function readGeneratedId(newId: () => string): string | null {
  try {
    const value = newId();
    return isNonEmptyString(value) ? value : null;
  } catch {
    return null;
  }
}

/**
 * Compose a fully validated report.v1 object from the authoritative session
 * snapshot, evidence resolver, generator output, injected clock, and injected
 * ID factory. Generator output is shape-validated before composition begins.
 * `createdAt` is the injected server instant and `expiresAt` is computed once
 * as the minimum of `createdAt + REPORT_MAX_AGE_MS` and the session's
 * `expiresAt`. Neutral optional-absence limitations are derived solely from
 * the session snapshot's optional-source state, and every evidence link is
 * the exact derivation of its item's evidence IDs. Returns no report object
 * on any failure.
 */
export function buildReport(
  generatorOutput: unknown,
  dependencies: ReportBuilderDependencies,
): ReportValidationResult<Report> {
  if (!isPlainRecord(dependencies)) return malformed("dependencies");
  if (typeof dependencies.now !== "function") return malformed("dependencies.now");
  if (typeof dependencies.newId !== "function") return malformed("dependencies.newId");
  if (typeof dependencies.resolveEvidence !== "function") {
    return malformed("dependencies.resolveEvidence");
  }

  const parsedSession = parseReportSession(dependencies.session);
  if (!parsedSession.ok) return parsedSession;

  const parsedOutput = parseGeneratorOutput(generatorOutput);
  if (!parsedOutput.ok) return parsedOutput;
  if (
    parsedOutput.value.sessionId !== undefined &&
    parsedOutput.value.sessionId !== parsedSession.value.sessionId
  ) {
    return sessionMismatch("generatorOutput.sessionId");
  }

  const createdAt = readClockInstant(dependencies.now);
  if (createdAt === null) return malformed("now");
  const createdAtMs = parseSessionInstantMs(createdAt);
  if (createdAtMs === null) return malformed("now");

  const expiresAtMs = Math.min(
    createdAtMs + REPORT_MAX_AGE_MS,
    parsedSession.value.expiresAtMs,
  );
  const expiresAt = new Date(expiresAtMs).toISOString();

  const reportId = readGeneratedId(dependencies.newId);
  if (reportId === null) return malformed("reportId");

  const strengths = buildComposedItems(
    parsedOutput.value.strengths,
    "generatorOutput.strengths",
    parsedSession.value.sessionId,
    dependencies.newId,
  );
  if (!strengths.ok) return strengths;

  const opportunities = buildComposedItems(
    parsedOutput.value.opportunities,
    "generatorOutput.opportunities",
    parsedSession.value.sessionId,
    dependencies.newId,
  );
  if (!opportunities.ok) return opportunities;

  const nextActions = buildComposedItems(
    parsedOutput.value.nextActions,
    "generatorOutput.nextActions",
    parsedSession.value.sessionId,
    dependencies.newId,
  );
  if (!nextActions.ok) return nextActions;

  const limitations = [...parsedOutput.value.limitations];
  for (const limitation of deriveNeutralAbsenceLimitations(
    parsedSession.value.optionalSources,
  )) {
    if (!limitations.includes(limitation)) limitations.push(limitation);
  }

  const report: Report = {
    schema_version: REPORT_SCHEMA_VERSION,
    reportId,
    sessionId: parsedSession.value.sessionId,
    createdAt,
    expiresAt,
    strengths: strengths.value,
    opportunities: opportunities.value,
    nextActions: nextActions.value,
    limitations,
    fairnessBoundary: FAIRNESS_BOUNDARY_TEXT,
    rehearsalDisclaimer: REHEARSAL_DISCLAIMER_TEXT,
    retryCount: parsedOutput.value.retryCount,
  };

  return validateReport(
    report,
    dependencies.resolveEvidence,
    dependencies.session,
    createdAt,
  );
}
