/**
 * Evaluation report validation and construction — component C13
 * (MAMBO-4752-14-VALIDATIONCORE).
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
 *   1. structural malformedness -> `MALFORMED_INPUT`
 *   2. item kind outside the closed allowlist -> `REPORT_ITEM_INVALID_KIND`
 *   3. prohibited item/limitation text -> `REPORT_PROHIBITED_CONTENT`
 *   4. empty or unresolvable/invalid same-session evidence IDs ->
 *      `REPORT_ITEM_UNGROUNDED`
 *   5. evidence record predicate failure -> `EVIDENCE_INVALID` with the exact
 *      spec-class reason (`validateEvidenceRecord`)
 */

import type {
  ErrorCode,
  EvidenceRecord,
  Report,
  ReportItem,
  ReportItemKind,
  ReportSchemaVersion,
} from "../contracts";
import { validateEvidence } from "../evidence/validity";
import type {
  EvidenceInvalidReason as EvidenceModuleInvalidReason,
  EvidenceSessionFixture,
} from "../evidence/validity";
import { parseSessionInstantMs } from "../session/lifecycle";

export type { EvidenceRecord, Report, ReportItem, ReportItemKind } from "../contracts";
export type { EvidenceSessionFixture } from "../evidence/validity";

/** Report envelope schema version fixed by the contract. */
export const REPORT_SCHEMA_VERSION: ReportSchemaVersion = "report.v1";

/** Maximum report lifetime: 24 hours from creation (spec.md:443). */
export const REPORT_MAX_LIFETIME_MS = 24 * 60 * 60 * 1000;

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

type UnknownRecord = Record<string, unknown>;

export type ReportErrorCode =
  | Extract<ErrorCode, "EVIDENCE_INVALID" | "MALFORMED_INPUT">
  | "REPORT_ITEM_UNGROUNDED"
  | "REPORT_ITEM_INVALID_KIND"
  | "REPORT_PROHIBITED_CONTENT";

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
    };

export type ReportValidationResult<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly error: ReportValidationError };

export type ReportOutlineItem = {
  readonly itemId?: string;
  readonly kind: string;
  readonly text: string;
  readonly evidenceIds: readonly string[];
};

export type ReportOutline = {
  readonly sessionId: string;
  readonly strengths: readonly ReportOutlineItem[];
  readonly opportunities: readonly ReportOutlineItem[];
  readonly nextActions: readonly ReportOutlineItem[];
  readonly limitations?: readonly string[];
  readonly retryCount?: number;
};

export type ReportBuilderDependencies = {
  readonly session: EvidenceSessionFixture;
  readonly evidence: readonly unknown[];
  readonly now: () => string;
  readonly newId: () => string;
};

function malformed<T>(field: string): ReportValidationResult<T> {
  return { ok: false, error: { code: "MALFORMED_INPUT", field } };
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

type ItemValidationContext = {
  readonly evidenceById: ReadonlyMap<string, unknown>;
  readonly session: EvidenceSessionFixture;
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

function isEvidenceIdValid(id: string, context: ItemValidationContext): boolean {
  const cached = context.evidenceValidity.get(id);
  if (cached !== undefined) return cached;
  const record = context.evidenceById.get(id);
  const valid =
    record !== undefined &&
    validateEvidenceRecord(record, context.session, context.nowIso).ok;
  context.evidenceValidity.set(id, valid);
  return valid;
}

function validateItemWithContext(
  item: unknown,
  field: string,
  context: ItemValidationContext,
): ReportValidationResult<ReportItem> {
  const snapshot = snapshotPlainRecord(item);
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

  const normalized: ReportItem = {
    itemId,
    kind: kind as ReportItemKind,
    text,
    evidenceIds: normalizedIds,
  };
  return { ok: true, value: Object.freeze(normalized) };
}

function createContext(
  evidence: readonly unknown[],
  session: EvidenceSessionFixture,
  nowIso: string,
): ItemValidationContext {
  return {
    evidenceById: indexEvidence(evidence),
    session,
    nowIso,
    evidenceValidity: new Map<string, boolean>(),
  };
}

/**
 * Validate one report item against the closed kind allowlist, the prohibited
 * content rule table, and same-session evidence grounding.
 */
export function validateReportItem(
  item: unknown,
  evidence: readonly unknown[],
  session: EvidenceSessionFixture,
  nowIso: string,
): ReportValidationResult<ReportItem> {
  if (!Array.isArray(evidence)) return malformed("evidence");
  if (parseSessionInstantMs(nowIso) === null) return malformed("nowIso");
  return validateItemWithContext(
    item,
    "item",
    createContext(evidence, session, nowIso),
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
 * Validate a report envelope, every report item, every limitation string,
 * the fixed fairness-boundary/disclaimer strings, and same-session evidence
 * grounding. Returns a frozen normalized allowlisted `Report` on acceptance.
 */
export function validateReport(
  report: unknown,
  evidence: readonly unknown[],
  session: EvidenceSessionFixture,
  nowIso: string,
): ReportValidationResult<Report> {
  if (!Array.isArray(evidence)) return malformed("evidence");
  if (parseSessionInstantMs(nowIso) === null) return malformed("nowIso");
  const snapshot = snapshotPlainRecord(report);
  if (snapshot === null) return malformed("report");

  if (snapshot.schema_version !== REPORT_SCHEMA_VERSION) {
    return malformed("report.schema_version");
  }

  const reportId = snapshot.reportId;
  if (!isNonEmptyString(reportId)) return malformed("report.reportId");

  const sessionId = snapshot.sessionId;
  if (!isNonEmptyString(sessionId)) return malformed("report.sessionId");
  if (!isPlainRecord(session) || session.sessionId !== sessionId) {
    return malformed("report.sessionId");
  }

  const createdAt = snapshot.createdAt;
  const expiresAt = snapshot.expiresAt;
  if (!isNonEmptyString(createdAt)) return malformed("report.createdAt");
  if (!isNonEmptyString(expiresAt)) return malformed("report.expiresAt");
  const createdAtMs = parseSessionInstantMs(createdAt);
  const expiresAtMs = parseSessionInstantMs(expiresAt);
  if (createdAtMs === null) return malformed("report.createdAt");
  if (expiresAtMs === null) return malformed("report.expiresAt");
  if (expiresAtMs <= createdAtMs) return malformed("report.expiresAt");
  if (expiresAtMs - createdAtMs > REPORT_MAX_LIFETIME_MS) {
    return malformed("report.expiresAt");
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

  const context = createContext(evidence, session, nowIso);

  const strengths = validateItemsArray(
    snapshot.strengths,
    "report.strengths",
    context,
  );
  if (!strengths.ok) return strengths;

  const opportunities = validateItemsArray(
    snapshot.opportunities,
    "report.opportunities",
    context,
  );
  if (!opportunities.ok) return opportunities;

  const nextActions = validateItemsArray(
    snapshot.nextActions,
    "report.nextActions",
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

function buildItems(
  value: unknown,
  field: string,
  newId: () => string,
): ReportValidationResult<unknown[]> {
  if (!Array.isArray(value)) return malformed(field);
  const items: unknown[] = [];
  for (let index = 0; index < value.length; index += 1) {
    const snapshot = snapshotPlainRecord(value[index]);
    if (snapshot === null) return malformed(`${field}[${index}]`);
    let itemId: unknown = snapshot.itemId;
    if (itemId === undefined) {
      try {
        itemId = newId();
      } catch {
        return malformed(`${field}[${index}].itemId`);
      }
    }
    if (!isNonEmptyString(itemId)) return malformed(`${field}[${index}].itemId`);
    items.push({
      itemId,
      kind: snapshot.kind,
      text: snapshot.text,
      evidenceIds: snapshot.evidenceIds,
    });
  }
  return { ok: true, value: items };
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
 * Construct a grounded report from an outline using the injected server
 * clock and deterministic identifier factory, then validate it. Fixed strings
 * for the fairness boundary and rehearsal-only disclaimer are set verbatim;
 * `expiresAt` is `createdAt + 24h` from the injected clock.
 */
export function buildReport(
  outline: ReportOutline,
  dependencies: ReportBuilderDependencies,
): ReportValidationResult<Report> {
  if (!isPlainRecord(dependencies)) return malformed("dependencies");
  if (typeof dependencies.now !== "function") return malformed("dependencies.now");
  if (typeof dependencies.newId !== "function") return malformed("dependencies.newId");
  if (!Array.isArray(dependencies.evidence)) return malformed("evidence");

  const snapshot = snapshotPlainRecord(outline);
  if (snapshot === null) return malformed("outline");

  const sessionId = snapshot.sessionId;
  if (!isNonEmptyString(sessionId)) return malformed("outline.sessionId");

  const createdAt = readClockInstant(dependencies.now);
  if (createdAt === null) return malformed("now");
  const createdAtMs = parseSessionInstantMs(createdAt);
  if (createdAtMs === null) return malformed("now");
  const expiresAt = new Date(
    createdAtMs + REPORT_MAX_LIFETIME_MS,
  ).toISOString();

  const reportId = readGeneratedId(dependencies.newId);
  if (reportId === null) return malformed("reportId");

  const strengths = buildItems(
    snapshot.strengths,
    "outline.strengths",
    dependencies.newId,
  );
  if (!strengths.ok) return strengths;

  const opportunities = buildItems(
    snapshot.opportunities,
    "outline.opportunities",
    dependencies.newId,
  );
  if (!opportunities.ok) return opportunities;

  const nextActions = buildItems(
    snapshot.nextActions,
    "outline.nextActions",
    dependencies.newId,
  );
  if (!nextActions.ok) return nextActions;

  const limitations = snapshot.limitations ?? [];
  if (!Array.isArray(limitations)) return malformed("outline.limitations");

  const retryCount = snapshot.retryCount ?? 0;

  const report = {
    schema_version: REPORT_SCHEMA_VERSION,
    reportId,
    sessionId,
    createdAt,
    expiresAt,
    strengths: strengths.value,
    opportunities: opportunities.value,
    nextActions: nextActions.value,
    limitations,
    fairnessBoundary: FAIRNESS_BOUNDARY_TEXT,
    rehearsalDisclaimer: REHEARSAL_DISCLAIMER_TEXT,
    retryCount,
  } as unknown as Report;

  return validateReport(report, dependencies.evidence, dependencies.session, createdAt);
}
