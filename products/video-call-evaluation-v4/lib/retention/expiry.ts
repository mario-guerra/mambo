/**
 * Report/evidence retention, expiry and read-only retrieval — component C14
 * (MAMBO-4752-15).
 *
 * Contract basis:
 * - `lib/contracts/index.ts:211-222` (`EvidenceRecord`) and `:233-246`
 *   (`Report`) fix the stored shapes; `:248-277` (`ErrorCode`) fixes the
 *   shared error taxonomy consumed by the retrieval routes.
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:468-479`
 *   (`EvidenceRecord` / `Report` / `OperationalRecord` lifecycles and the
 *   hard 24-hour / 90-day retention classes), `:516-517` (deterministic,
 *   idempotent, retry-safe expiry jobs and a journal that survives process
 *   loss but is never replayed into active-session authority), and `:68`
 *   (N-07: expiry is deterministic under an injected clock; retrieval and
 *   retry never extend `expiresAt`).
 *
 * Design: all in-memory records are frozen allowlisted projections validated
 * on write. Retrieval is strictly read-only: `getReport`/`getEvidence` never
 * mutate, delete, or re-stamp `createdAt`/`expiresAt`. Expiry is a separate,
 * explicit sweep (`runExpirySweep` / `RetentionStore.sweep`) that re-scans by
 * `expiresAt <= now`, removes expired in-memory records, records bounded
 * session-scoped tombstones (so post-sweep retrieval still reports a typed
 * expired error instead of "unavailable"), compacts expired operational
 * journal records, and increments `retention_expiries_total{class}` once per
 * expired record. Sweeping twice at the same instant expires nothing the
 * second time (idempotent), and the journal is never hydrated into session
 * authority, the capability chain, or the recovery authority.
 */

import { randomUUID } from "node:crypto";

import type { EvidenceRecord, Report, ReportItem } from "../contracts";
import { createMetricsRegistry } from "../observability/metrics";
import { parseSessionInstantMs } from "../session/lifecycle";
import { runtimeNowIso } from "../session/runtime";

/** Retention classes with distinct hard-expiry ceilings (spec.md:468-475). */
export type RetentionClass = "report" | "evidence" | "operational";

/** Report hard-expiry ceiling: 24 hours from creation (spec.md:443). */
export const REPORT_RETENTION_TTL_MS = 24 * 60 * 60 * 1000;

/** Evidence hard-expiry ceiling: 24 hours from creation (spec.md:429). */
export const EVIDENCE_RETENTION_TTL_MS = 24 * 60 * 60 * 1000;

/** Operational journal record ceiling: 90 days from creation (spec.md:474). */
export const OPERATIONAL_RETENTION_TTL_MS = 90 * 24 * 60 * 60 * 1000;

/** Class TTL table consumed by effective-expiry computation. */
export const RETENTION_TTL_MS: Readonly<Record<RetentionClass, number>> =
  Object.freeze({
    report: REPORT_RETENTION_TTL_MS,
    evidence: EVIDENCE_RETENTION_TTL_MS,
    operational: OPERATIONAL_RETENTION_TTL_MS,
  });

/** Sweep cadence: deterministic clock-driven, 60 s (N-07 test ceiling). */
export const EXPIRY_SWEEP_INTERVAL_MS = 60_000;

/** Upper bound of retained expiry tombstones per session. */
export const MAX_TOMBSTONES_PER_SESSION = 256;

/** Upper bound of sessions tracked by the tombstone registry. */
export const MAX_TOMBSTONE_SESSIONS = 1024;

/** Operational journal schema tag. */
export const OPERATIONAL_SCHEMA_VERSION = "operational.v1" as const;

/**
 * Process-local metric sink for `retention_expiries_total{class}`. Satisfied
 * by the C11 `MetricsRegistry` and by deterministic test recorders.
 */
export type RetentionMetricsSink = {
  readonly increment: (
    name: "retention_expiries_total",
    labels: { readonly class: RetentionClass },
  ) => void;
};

type UnknownRecord = Record<string, unknown>;

function isUnknownRecord(value: unknown): value is UnknownRecord {
  return typeof value === "object" && value !== null && !Array.isArray(value);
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
 * Snapshot a plain record whose own keys (string and symbol) are all on the
 * exact allowlist, rejecting accessor properties. Returns `null` on any
 * violation so callers fail closed.
 */
function readStrictRecord(
  value: unknown,
  allowedKeys: ReadonlySet<string>,
): UnknownRecord | null {
  if (!isPlainRecord(value)) return null;
  const snapshot: UnknownRecord = {};
  for (const key of Reflect.ownKeys(value)) {
    if (typeof key !== "string" || !allowedKeys.has(key)) return null;
    const descriptor = Object.getOwnPropertyDescriptor(value, key);
    if (descriptor === undefined || !("value" in descriptor)) return null;
    snapshot[key] = descriptor.value;
  }
  return snapshot;
}

/**
 * Effective expiry of a record in `retentionClass`, created at `createdAtMs`:
 * the class TTL ceiling, clamped by an optional external ceiling (for example
 * the session `expiresAt`). Returns `null` on malformed input.
 */
export function effectiveExpiryMs(
  createdAtMs: number,
  retentionClass: RetentionClass,
  ceilingMs?: number | null,
): number | null {
  if (typeof createdAtMs !== "number" || !Number.isInteger(createdAtMs)) {
    return null;
  }
  if (typeof retentionClass !== "string") return null;
  if (!Object.prototype.hasOwnProperty.call(RETENTION_TTL_MS, retentionClass)) {
    return null;
  }
  const ttlMs = RETENTION_TTL_MS[retentionClass];
  let expiryMs = createdAtMs + ttlMs;
  if (!Number.isSafeInteger(expiryMs)) return null;
  if (ceilingMs !== undefined && ceilingMs !== null) {
    if (typeof ceilingMs !== "number" || !Number.isInteger(ceilingMs)) {
      return null;
    }
    if (ceilingMs < expiryMs) expiryMs = ceilingMs;
  }
  return expiryMs;
}

/**
 * ISO-instant form of {@link effectiveExpiryMs}. Returns `null` when
 * `createdAt` or the optional `ceilingAt` is not a strict ISO-8601 instant.
 */
export function effectiveExpiry(
  createdAt: string,
  retentionClass: RetentionClass,
  ceilingAt?: string,
): string | null {
  const createdAtMs = parseSessionInstantMs(createdAt);
  if (createdAtMs === null) return null;
  let ceilingMs: number | undefined;
  if (ceilingAt !== undefined) {
    const parsedCeiling = parseSessionInstantMs(ceilingAt);
    if (parsedCeiling === null) return null;
    ceilingMs = parsedCeiling;
  }
  const expiryMs = effectiveExpiryMs(createdAtMs, retentionClass, ceilingMs);
  if (expiryMs === null) return null;
  try {
    return new Date(expiryMs).toISOString();
  } catch {
    return null;
  }
}

/** Tombstone resource classes; tombstones never exist for operational records. */
export type TombstoneResourceKind = "report" | "evidence";

export type ExpiryTombstoneOptions = {
  readonly maxPerSession?: number;
  readonly maxSessions?: number;
};

/**
 * Bounded, session-scoped expiry tombstones. A tombstone records that one
 * report/evidence resource of one session expired (was removed by a sweep)
 * so retrieval returns a typed expired error instead of leaking an
 * existence-free "unavailable". Keys are session-scoped, so another session's
 * identical id is unaffected. Both per-session and total session cardinality
 * are bounded; the oldest entries are evicted first.
 */
export class ExpiryTombstoneRegistry {
  private readonly bySession = new Map<string, Map<string, string>>();
  private readonly maxPerSession: number;
  private readonly maxSessions: number;

  constructor(options: ExpiryTombstoneOptions = {}) {
    const maxPerSession =
      options.maxPerSession ?? MAX_TOMBSTONES_PER_SESSION;
    const maxSessions = options.maxSessions ?? MAX_TOMBSTONE_SESSIONS;
    if (!Number.isInteger(maxPerSession) || maxPerSession <= 0) {
      throw new RangeError("maxPerSession must be a positive integer");
    }
    if (!Number.isInteger(maxSessions) || maxSessions <= 0) {
      throw new RangeError("maxSessions must be a positive integer");
    }
    this.maxPerSession = maxPerSession;
    this.maxSessions = maxSessions;
  }

  /** Record one expired resource for `sessionId`; eviction is oldest-first. */
  record(
    sessionId: string,
    kind: TombstoneResourceKind,
    resourceId: string,
    expiredAt: string,
  ): void {
    if (!isNonEmptyString(sessionId) || !isNonEmptyString(resourceId)) return;
    const key = `${kind}\u0000${resourceId}`;
    let entries = this.bySession.get(sessionId);
    if (entries === undefined) {
      if (this.bySession.size >= this.maxSessions) {
        const oldestSession = this.bySession.keys().next().value;
        if (typeof oldestSession === "string") {
          this.bySession.delete(oldestSession);
        }
      }
      entries = new Map<string, string>();
      this.bySession.set(sessionId, entries);
    }
    if (entries.has(key)) entries.delete(key);
    while (entries.size >= this.maxPerSession) {
      const oldestKey = entries.keys().next().value;
      if (typeof oldestKey !== "string") break;
      entries.delete(oldestKey);
    }
    entries.set(key, expiredAt);
  }

  /** True when this session has a tombstone for the given resource. */
  has(
    sessionId: string,
    kind: TombstoneResourceKind,
    resourceId: string,
  ): boolean {
    const entries = this.bySession.get(sessionId);
    if (entries === undefined) return false;
    return entries.has(`${kind}\u0000${resourceId}`);
  }

  /** Number of tombstones retained for `sessionId` (0 for unseen sessions). */
  countForSession(sessionId: string): number {
    return this.bySession.get(sessionId)?.size ?? 0;
  }

  /** Total number of retained tombstones. */
  count(): number {
    let total = 0;
    for (const entries of this.bySession.values()) total += entries.size;
    return total;
  }

  /** Drop every tombstone. */
  clear(): void {
    this.bySession.clear();
  }
}

const REPORT_KEYS: ReadonlySet<string> = new Set<string>([
  "schema_version",
  "reportId",
  "sessionId",
  "createdAt",
  "expiresAt",
  "strengths",
  "opportunities",
  "nextActions",
  "limitations",
  "fairnessBoundary",
  "rehearsalDisclaimer",
  "retryCount",
]);

const REPORT_ITEM_KEYS: ReadonlySet<string> = new Set<string>([
  "itemId",
  "kind",
  "text",
  "evidenceIds",
  "evidenceLinks",
]);

const REPORT_ITEM_KINDS: ReadonlySet<string> = new Set<string>([
  "observation",
  "coaching_item",
  "next_action",
]);

const EVIDENCE_KEYS: ReadonlySet<string> = new Set<string>([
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
]);

const EVIDENCE_KINDS: ReadonlySet<string> = new Set<string>([
  "statement_summary",
  "event",
  "visual_observation",
]);

function projectReportItem(value: unknown): ReportItem | null {
  const snapshot = readStrictRecord(value, REPORT_ITEM_KEYS);
  if (snapshot === null) return null;
  const { itemId, kind, text, evidenceIds } = snapshot;
  if (!isNonEmptyString(itemId)) return null;
  if (typeof kind !== "string" || !REPORT_ITEM_KINDS.has(kind)) return null;
  if (!isNonEmptyString(text)) return null;
  if (!Array.isArray(evidenceIds) || evidenceIds.length === 0) return null;
  const ids: string[] = [];
  for (const id of evidenceIds) {
    if (!isNonEmptyString(id)) return null;
    ids.push(id);
  }
  return Object.freeze({
    itemId,
    kind: kind as ReportItem["kind"],
    text,
    evidenceIds: Object.freeze(ids) as string[],
  });
}

function projectReportItems(value: unknown): ReportItem[] | null {
  if (!Array.isArray(value) || value.length === 0) return null;
  const items: ReportItem[] = [];
  for (const entry of value) {
    const item = projectReportItem(entry);
    if (item === null) return null;
    items.push(item);
  }
  return items;
}

/** Mutable end result of a validated report projection. */
export type ReportProjection = {
  readonly report: Report;
  readonly createdAtMs: number;
  readonly expiresAtMs: number;
};

/**
 * Validate and project an untrusted report-like value to the exact contract
 * `Report` allowlist (dropping any extra fields such as derived evidence
 * links). Returns `null` on any malformed, extra, or over-24-hour input.
 */
export function projectReport(value: unknown): ReportProjection | null {
  const snapshot = readStrictRecord(value, REPORT_KEYS);
  if (snapshot === null) return null;
  if (snapshot.schema_version !== "report.v1") return null;
  const { reportId, sessionId, createdAt, expiresAt } = snapshot;
  if (
    !isNonEmptyString(reportId) ||
    !isNonEmptyString(sessionId) ||
    !isNonEmptyString(createdAt) ||
    !isNonEmptyString(expiresAt)
  ) {
    return null;
  }
  const createdAtMs = parseSessionInstantMs(createdAt);
  const expiresAtMs = parseSessionInstantMs(expiresAt);
  if (createdAtMs === null || expiresAtMs === null) return null;
  if (expiresAtMs <= createdAtMs) return null;
  if (expiresAtMs - createdAtMs > REPORT_RETENTION_TTL_MS) return null;

  const strengths = projectReportItems(snapshot.strengths);
  if (strengths === null) return null;
  const opportunities = projectReportItems(snapshot.opportunities);
  if (opportunities === null) return null;
  const nextActions = projectReportItems(snapshot.nextActions);
  if (nextActions === null) return null;

  const rawLimitations = snapshot.limitations;
  if (!Array.isArray(rawLimitations)) return null;
  const limitations: string[] = [];
  for (const limitation of rawLimitations) {
    if (typeof limitation !== "string") return null;
    limitations.push(limitation);
  }

  const fairnessBoundary = snapshot.fairnessBoundary;
  const rehearsalDisclaimer = snapshot.rehearsalDisclaimer;
  if (
    typeof fairnessBoundary !== "string" ||
    typeof rehearsalDisclaimer !== "string"
  ) {
    return null;
  }
  const retryCount = snapshot.retryCount;
  if (
    typeof retryCount !== "number" ||
    !Number.isInteger(retryCount) ||
    retryCount < 0 ||
    retryCount > 2
  ) {
    return null;
  }

  const report: Report = Object.freeze({
    schema_version: "report.v1",
    reportId,
    sessionId,
    createdAt,
    expiresAt,
    strengths: Object.freeze(strengths) as ReportItem[],
    opportunities: Object.freeze(opportunities) as ReportItem[],
    nextActions: Object.freeze(nextActions) as ReportItem[],
    limitations: Object.freeze(limitations) as string[],
    fairnessBoundary,
    rehearsalDisclaimer,
    retryCount,
  });
  return { report, createdAtMs, expiresAtMs };
}

/**
 * Validate and project an untrusted evidence record to the exact contract
 * `EvidenceRecord` allowlist. Any extra or payload-bearing field (for example
 * raw media or an unredacted transcript) fails closed with `null`.
 */
export function projectEvidenceRecord(value: unknown): EvidenceRecord | null {
  const snapshot = readStrictRecord(value, EVIDENCE_KEYS);
  if (snapshot === null) return null;
  if (snapshot.schema_version !== "evidence.v1") return null;
  const { evidenceId, sessionId, kind, sourceEventRef, redactedSummary } =
    snapshot;
  if (
    !isNonEmptyString(evidenceId) ||
    !isNonEmptyString(sessionId) ||
    !isNonEmptyString(sourceEventRef) ||
    !isNonEmptyString(redactedSummary)
  ) {
    return null;
  }
  if (typeof kind !== "string" || !EVIDENCE_KINDS.has(kind)) return null;
  const { createdAt, expiresAt } = snapshot;
  if (!isNonEmptyString(createdAt) || !isNonEmptyString(expiresAt)) {
    return null;
  }
  const createdAtMs = parseSessionInstantMs(createdAt);
  const expiresAtMs = parseSessionInstantMs(expiresAt);
  if (createdAtMs === null || expiresAtMs === null) return null;
  if (expiresAtMs <= createdAtMs) return null;
  if (expiresAtMs - createdAtMs > EVIDENCE_RETENTION_TTL_MS) return null;

  const rawAuthorizationRef = snapshot.sourceAuthorizationRef;
  if (
    rawAuthorizationRef !== undefined &&
    !isNonEmptyString(rawAuthorizationRef)
  ) {
    return null;
  }
  const rawProofRef = snapshot.transmissionProofRef;
  if (rawProofRef !== undefined && !isNonEmptyString(rawProofRef)) {
    return null;
  }

  const record: EvidenceRecord = Object.freeze({
    schema_version: "evidence.v1",
    evidenceId,
    sessionId,
    kind: kind as EvidenceRecord["kind"],
    sourceEventRef,
    ...(rawAuthorizationRef === undefined
      ? {}
      : { sourceAuthorizationRef: rawAuthorizationRef }),
    ...(rawProofRef === undefined
      ? {}
      : { transmissionProofRef: rawProofRef }),
    redactedSummary,
    createdAt,
    expiresAt,
  });
  return record;
}

/** One append-only, redacted operational journal record (90-day class). */
export type OperationalRecord = {
  readonly schema_version: typeof OPERATIONAL_SCHEMA_VERSION;
  readonly recordId: string;
  readonly sessionId: string;
  readonly event: string;
  readonly createdAt: string;
  readonly expiresAt: string;
};

const OPERATIONAL_RECORD_KEYS: ReadonlySet<string> = new Set<string>([
  "schema_version",
  "recordId",
  "sessionId",
  "event",
  "createdAt",
  "expiresAt",
]);

const OPERATIONAL_INPUT_KEYS: ReadonlySet<string> = new Set<string>([
  "sessionId",
  "event",
  "createdAt",
]);

/**
 * Injected filesystem adapter for the deployment-local operational journal.
 * `readFile` returns `null` when the journal file does not exist yet.
 */
export type OperationalJournalFileSystem = {
  readonly readFile: (path: string) => string | null;
  readonly writeFile: (path: string, contents: string) => void;
};

export type OperationalJournalOptions = {
  readonly path: string;
  readonly fileSystem: OperationalJournalFileSystem;
  readonly newRecordId?: () => string;
};

function readOperationalRecord(value: unknown): OperationalRecord | null {
  if (!isUnknownRecord(value)) return null;
  const keys = Object.keys(value);
  if (keys.length !== OPERATIONAL_RECORD_KEYS.size) return null;
  for (const key of keys) {
    if (!OPERATIONAL_RECORD_KEYS.has(key)) return null;
  }
  if (value.schema_version !== OPERATIONAL_SCHEMA_VERSION) return null;
  const { recordId, sessionId, event, createdAt, expiresAt } = value;
  if (
    !isNonEmptyString(recordId) ||
    !isNonEmptyString(sessionId) ||
    !isNonEmptyString(event) ||
    !isNonEmptyString(createdAt) ||
    !isNonEmptyString(expiresAt)
  ) {
    return null;
  }
  const createdAtMs = parseSessionInstantMs(createdAt);
  const expiresAtMs = parseSessionInstantMs(expiresAt);
  if (createdAtMs === null || expiresAtMs === null) return null;
  if (expiresAtMs <= createdAtMs) return null;
  if (expiresAtMs - createdAtMs > OPERATIONAL_RETENTION_TTL_MS) return null;
  return Object.freeze({
    schema_version: OPERATIONAL_SCHEMA_VERSION,
    recordId,
    sessionId,
    event,
    createdAt,
    expiresAt,
  });
}

export type OperationalAppendResult =
  | { readonly ok: true; readonly record: OperationalRecord }
  | { readonly ok: false; readonly error: "MALFORMED_INPUT" };

export type OperationalCompactResult = {
  readonly removed: number;
  readonly retained: number;
};

/**
 * Deployment-local append-only redacted operational journal over an injected
 * filesystem adapter + path. Records are strict allowlisted JSON lines (no
 * raw media, transcript, report/evidence text, or credential fields); the
 * 90-day expiry sweep compacts the file deterministically and idempotently.
 * The journal is a retention artefact only and is never replayed into
 * session, capability, or recovery authority.
 */
export class OperationalJournal {
  private readonly path: string;
  private readonly fileSystem: OperationalJournalFileSystem;
  private readonly newRecordId: () => string;

  constructor(options: OperationalJournalOptions) {
    if (!isUnknownRecord(options)) {
      throw new TypeError("OperationalJournal options must be an object");
    }
    if (!isNonEmptyString(options.path)) {
      throw new TypeError("OperationalJournal option `path` must be set");
    }
    const fileSystem = options.fileSystem;
    if (
      !isUnknownRecord(fileSystem) ||
      typeof fileSystem.readFile !== "function" ||
      typeof fileSystem.writeFile !== "function"
    ) {
      throw new TypeError(
        "OperationalJournal option `fileSystem` must expose readFile and writeFile",
      );
    }
    const newRecordId = options.newRecordId ?? (() => randomUUID());
    if (typeof newRecordId !== "function") {
      throw new TypeError(
        "OperationalJournal option `newRecordId` must be a function",
      );
    }
    this.path = options.path;
    this.fileSystem = fileSystem as OperationalJournalFileSystem;
    this.newRecordId = newRecordId;
  }

  /** Append one redacted operational record; malformed input is rejected. */
  append(input: unknown): OperationalAppendResult {
    const snapshot = readStrictRecord(input, OPERATIONAL_INPUT_KEYS);
    if (snapshot === null) return { ok: false, error: "MALFORMED_INPUT" };
    const { sessionId, event, createdAt } = snapshot;
    if (
      !isNonEmptyString(sessionId) ||
      !isNonEmptyString(event) ||
      !isNonEmptyString(createdAt)
    ) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    const createdAtMs = parseSessionInstantMs(createdAt);
    if (createdAtMs === null) return { ok: false, error: "MALFORMED_INPUT" };

    let recordId: unknown;
    try {
      recordId = this.newRecordId();
    } catch {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    if (!isNonEmptyString(recordId)) {
      return { ok: false, error: "MALFORMED_INPUT" };
    }

    const expiresAt = new Date(
      createdAtMs + OPERATIONAL_RETENTION_TTL_MS,
    ).toISOString();
    const record: OperationalRecord = Object.freeze({
      schema_version: OPERATIONAL_SCHEMA_VERSION,
      recordId,
      sessionId,
      event,
      createdAt,
      expiresAt,
    });

    const existing = this.fileSystem.readFile(this.path);
    const prefix =
      existing === null || existing === ""
        ? ""
        : existing.endsWith("\n")
          ? existing
          : `${existing}\n`;
    try {
      this.fileSystem.writeFile(
        this.path,
        `${prefix}${JSON.stringify(record)}\n`,
      );
    } catch {
      return { ok: false, error: "MALFORMED_INPUT" };
    }
    return { ok: true, record };
  }

  /** Read every well-formed operational record; malformed lines are skipped. */
  list(): OperationalRecord[] {
    const text = this.fileSystem.readFile(this.path);
    if (text === null || text === "") return [];
    const records: OperationalRecord[] = [];
    for (const line of text.split("\n")) {
      const trimmed = line.trim();
      if (trimmed.length === 0) continue;
      let parsed: unknown;
      try {
        parsed = JSON.parse(trimmed);
      } catch {
        continue;
      }
      const record = readOperationalRecord(parsed);
      if (record !== null) records.push(record);
    }
    return records;
  }

  /**
   * Drop every operational record whose `expiresAt <= nowIso`, rewriting the
   * journal with the retained records. Idempotent: re-running at the same
   * instant removes nothing further.
   */
  compact(nowIso: string): OperationalCompactResult {
    const nowMs = parseSessionInstantMs(nowIso);
    if (nowMs === null) {
      throw new RangeError("compact requires a strict ISO-8601 instant");
    }
    const records = this.list();
    const retained = records.filter((record) => {
      const expiresAtMs = parseSessionInstantMs(record.expiresAt);
      return expiresAtMs !== null && expiresAtMs > nowMs;
    });
    const contents =
      retained.length === 0
        ? ""
        : `${retained.map((record) => JSON.stringify(record)).join("\n")}\n`;
    this.fileSystem.writeFile(this.path, contents);
    return { removed: records.length - retained.length, retained: retained.length };
  }
}

export type ReportRetrievalResult =
  | { readonly status: "available"; readonly report: Report }
  | { readonly status: "expired" }
  | { readonly status: "unavailable" };

export type EvidenceRetrievalResult =
  | { readonly status: "available"; readonly record: EvidenceRecord }
  | { readonly status: "expired" }
  | { readonly status: "unavailable" };

export type ExpirySweepResult = {
  readonly ranAt: string;
  readonly expiredReports: number;
  readonly expiredEvidence: number;
  readonly expiredOperationalRecords: number;
  readonly journalSweepFailed: boolean;
};

export type RetentionStoreOptions = {
  /** Injected server clock returning a strict ISO-8601 UTC instant. */
  readonly now?: () => string;
  /** Operational journal compacted by every sweep (optional). */
  readonly journal?: OperationalJournal;
  /** Retention expiry metric sink; defaults to a fresh C11 registry. */
  readonly metrics?: RetentionMetricsSink;
  readonly maxTombstonesPerSession?: number;
  readonly maxTombstoneSessions?: number;
};

type StoredReportRecord = {
  readonly report: Report;
  readonly expiresAtMs: number;
};

type StoredEvidenceRecord = {
  readonly record: EvidenceRecord;
  readonly expiresAtMs: number;
};

function evidenceKey(sessionId: string, evidenceId: string): string {
  return `${sessionId}\u0000${evidenceId}`;
}

/**
 * Process-local retention store for 24-hour reports and evidence plus the
 * bounded session-scoped expiry tombstones. All writes validate and freeze
 * allowlisted projections; all reads are side-effect free and never extend
 * `createdAt`/`expiresAt`.
 */
export class RetentionStore {
  private readonly reports = new Map<string, StoredReportRecord>();
  private readonly evidence = new Map<string, StoredEvidenceRecord>();
  private readonly tombstones: ExpiryTombstoneRegistry;
  private readonly now: () => string;
  private readonly journal: OperationalJournal | undefined;
  private readonly metrics: RetentionMetricsSink;

  constructor(options: RetentionStoreOptions = {}) {
    if (!isUnknownRecord(options)) {
      throw new TypeError("RetentionStore options must be an object");
    }
    const now = options.now ?? runtimeNowIso;
    if (typeof now !== "function") {
      throw new TypeError("RetentionStore option `now` must be a function");
    }
    const journal = options.journal;
    if (journal !== undefined && !(journal instanceof OperationalJournal)) {
      throw new TypeError(
        "RetentionStore option `journal` must be an OperationalJournal",
      );
    }
    let metrics = options.metrics;
    if (metrics === undefined) {
      const registry = createMetricsRegistry();
      metrics = Object.freeze({
        increment(
          name: "retention_expiries_total",
          labels: { readonly class: RetentionClass },
        ) {
          registry.increment(name, labels);
        },
      });
    } else if (typeof metrics.increment !== "function") {
      throw new TypeError(
        "RetentionStore option `metrics` must expose increment",
      );
    }

    this.now = now;
    this.journal = journal;
    this.metrics = metrics;
    this.tombstones = new ExpiryTombstoneRegistry({
      ...(options.maxTombstonesPerSession === undefined
        ? {}
        : { maxPerSession: options.maxTombstonesPerSession }),
      ...(options.maxTombstoneSessions === undefined
        ? {}
        : { maxSessions: options.maxTombstoneSessions }),
    });
  }

  private resolveNowMs(nowMs: number | undefined): number {
    if (nowMs !== undefined) {
      if (typeof nowMs !== "number" || !Number.isInteger(nowMs)) {
        throw new RangeError("retention retrieval requires a finite instant");
      }
      return nowMs;
    }
    let nowIso: unknown;
    try {
      nowIso = this.now();
    } catch {
      throw new RangeError("retention store clock failed");
    }
    const parsed = parseSessionInstantMs(nowIso);
    if (parsed === null) {
      throw new RangeError("retention store clock returned an invalid instant");
    }
    return parsed;
  }

  private incrementExpiry(retentionClass: RetentionClass): void {
    try {
      this.metrics.increment("retention_expiries_total", {
        class: retentionClass,
      });
    } catch {
      // A metric sink failure never blocks or extends retention expiry.
    }
  }

  /**
   * Store one report for its own session. The report is validated and
   * projected to the contract allowlist; `expiresAt` must be within 24 hours
   * of `createdAt` and, when `sessionExpiresAt` is supplied, no later than the
   * session ceiling. Returns `false` on any malformed or over-long input.
   */
  addReport(
    report: unknown,
    options: { readonly sessionExpiresAt?: string } = {},
  ): boolean {
    const projected = projectReport(report);
    if (projected === null) return false;
    if (options.sessionExpiresAt !== undefined) {
      const ceilingMs = parseSessionInstantMs(options.sessionExpiresAt);
      if (ceilingMs === null) return false;
      if (projected.expiresAtMs > ceilingMs) return false;
    }
    const { report: normalized, expiresAtMs } = projected;
    this.reports.set(normalized.sessionId, {
      report: normalized,
      expiresAtMs,
    });
    return true;
  }

  /**
   * Store one evidence record for its own session. The record is validated
   * and projected to the exact contract allowlist (no payload-bearing or
   * unknown fields); `expiresAt` must be within 24 hours of `createdAt`.
   */
  addEvidence(record: unknown): boolean {
    const normalized = projectEvidenceRecord(record);
    if (normalized === null) return false;
    const expiresAtMs = parseSessionInstantMs(normalized.expiresAt);
    if (expiresAtMs === null) return false;
    this.evidence.set(evidenceKey(normalized.sessionId, normalized.evidenceId), {
      record: normalized,
      expiresAtMs,
    });
    return true;
  }

  /**
   * Read-only report retrieval scoped to `sessionId`. Never mutates or
   * extends the stored record. An expired live record or an expiry tombstone
   * returns `expired`; a session with neither returns `unavailable`.
   */
  getReport(sessionId: string, nowMs?: number): ReportRetrievalResult {
    const resolvedNowMs = this.resolveNowMs(nowMs);
    if (!isNonEmptyString(sessionId)) return { status: "unavailable" };
    const stored = this.reports.get(sessionId);
    if (stored !== undefined && stored.report.sessionId === sessionId) {
      if (resolvedNowMs >= stored.expiresAtMs) return { status: "expired" };
      return { status: "available", report: stored.report };
    }
    if (this.tombstones.has(sessionId, "report", sessionId)) {
      return { status: "expired" };
    }
    return { status: "unavailable" };
  }

  /**
   * Read-only evidence retrieval scoped to both the path session and the
   * evidence id. An evidence record owned by another session is
   * indistinguishable from an unknown id (`unavailable`); an expired record
   * or tombstone for this session returns `expired`.
   */
  getEvidence(
    sessionId: string,
    evidenceId: string,
    nowMs?: number,
  ): EvidenceRetrievalResult {
    const resolvedNowMs = this.resolveNowMs(nowMs);
    if (!isNonEmptyString(sessionId) || !isNonEmptyString(evidenceId)) {
      return { status: "unavailable" };
    }
    const stored = this.evidence.get(evidenceKey(sessionId, evidenceId));
    if (stored !== undefined && stored.record.sessionId === sessionId) {
      if (resolvedNowMs >= stored.expiresAtMs) return { status: "expired" };
      return { status: "available", record: stored.record };
    }
    if (this.tombstones.has(sessionId, "evidence", evidenceId)) {
      return { status: "expired" };
    }
    return { status: "unavailable" };
  }

  /** Number of live (not yet swept) report and evidence records. */
  liveCounts(): { readonly reports: number; readonly evidence: number } {
    return { reports: this.reports.size, evidence: this.evidence.size };
  }

  /** Number of retained expiry tombstones. */
  tombstoneCount(): number {
    return this.tombstones.count();
  }

  /**
   * Deterministic, idempotent, retry-safe expiry sweep: re-scans every live
   * record by `expiresAt <= now`, removes expired records, records bounded
   * session-scoped tombstones, compacts the operational journal (when one is
   * configured), and increments `retention_expiries_total{class}` per expired
   * record. Never extends any expiry.
   */
  sweep(nowIso?: string): ExpirySweepResult {
    let instant = nowIso;
    if (instant === undefined) {
      let clockValue: unknown;
      try {
        clockValue = this.now();
      } catch {
        throw new RangeError("retention store clock failed");
      }
      if (typeof clockValue !== "string") {
        throw new RangeError("retention store clock returned a non-string");
      }
      instant = clockValue;
    }
    const nowMs = parseSessionInstantMs(instant);
    if (nowMs === null) {
      throw new RangeError("expiry sweep requires a strict ISO-8601 instant");
    }
    const ranAt = new Date(nowMs).toISOString();

    let expiredReports = 0;
    const expiredReportSessions: string[] = [];
    for (const [sessionId, stored] of this.reports) {
      if (stored.expiresAtMs <= nowMs) expiredReportSessions.push(sessionId);
    }
    for (const sessionId of expiredReportSessions) {
      this.reports.delete(sessionId);
      this.tombstones.record(sessionId, "report", sessionId, ranAt);
      expiredReports += 1;
      this.incrementExpiry("report");
    }

    let expiredEvidence = 0;
    const expiredEvidenceKeys: Array<{ key: string; sessionId: string; evidenceId: string }> = [];
    for (const [key, stored] of this.evidence) {
      if (stored.expiresAtMs <= nowMs) {
        expiredEvidenceKeys.push({
          key,
          sessionId: stored.record.sessionId,
          evidenceId: stored.record.evidenceId,
        });
      }
    }
    for (const entry of expiredEvidenceKeys) {
      this.evidence.delete(entry.key);
      this.tombstones.record(
        entry.sessionId,
        "evidence",
        entry.evidenceId,
        ranAt,
      );
      expiredEvidence += 1;
      this.incrementExpiry("evidence");
    }

    let expiredOperationalRecords = 0;
    let journalSweepFailed = false;
    if (this.journal !== undefined) {
      try {
        const compacted = this.journal.compact(ranAt);
        expiredOperationalRecords = compacted.removed;
        for (let index = 0; index < compacted.removed; index += 1) {
          this.incrementExpiry("operational");
        }
      } catch {
        journalSweepFailed = true;
      }
    }

    return {
      ranAt,
      expiredReports,
      expiredEvidence,
      expiredOperationalRecords,
      journalSweepFailed,
    };
  }
}

/** Process-local C14 retention store bound to the shared server clock. */
export const retentionStore = new RetentionStore({ now: runtimeNowIso });

/**
 * Run the expiry sweep against the process-local retention store (or an
 * explicitly supplied store). With no `nowIso`, the store's injected clock is
 * used.
 */
export function runExpirySweep(
  nowIso?: string,
  store: RetentionStore = retentionStore,
): ExpirySweepResult {
  return store.sweep(nowIso);
}

/** Process-wide `globalThis` slot holding the single armed expiry scheduler. */
const EXPIRY_SCHEDULER_GLOBAL_SLOT = "mambo-expiry";

type ExpirySchedulerState = {
  timer: unknown;
  lastSweepFailed: boolean;
};

function readSchedulerState(): ExpirySchedulerState | null {
  const candidate = (globalThis as UnknownRecord)[EXPIRY_SCHEDULER_GLOBAL_SLOT];
  if (!isUnknownRecord(candidate)) return null;
  if (candidate.timer === undefined) return null;
  return candidate as ExpirySchedulerState;
}

/**
 * Idempotently arm the process-wide expiry scheduler: one shared timer per
 * process (`EXPIRY_SWEEP_INTERVAL_MS`), sweeping the process-local retention
 * store on each tick. Calling it again while armed is a no-op returning
 * `false`. A sweep failure flips `lastSweepFailed` so it stays observable and
 * never silently extends retention; the next successful sweep clears it.
 */
export function ensureExpiryScheduler(): boolean {
  if (typeof setInterval !== "function") return false;
  if (readSchedulerState() !== null) return false;
  const state: ExpirySchedulerState = {
    timer: undefined,
    lastSweepFailed: false,
  };
  const timer = setInterval(() => {
    try {
      const result = runExpirySweep();
      state.lastSweepFailed = result.journalSweepFailed;
    } catch {
      state.lastSweepFailed = true;
    }
  }, EXPIRY_SWEEP_INTERVAL_MS);
  const maybeUnref = timer as unknown as { readonly unref?: () => void };
  if (typeof maybeUnref.unref === "function") maybeUnref.unref();
  state.timer = timer;
  (globalThis as UnknownRecord)[EXPIRY_SCHEDULER_GLOBAL_SLOT] = state;
  return true;
}

/** Observability view of the process-wide expiry scheduler. */
export function expirySchedulerState(): {
  readonly armed: boolean;
  readonly lastSweepFailed: boolean;
} {
  const state = readSchedulerState();
  return {
    armed: state !== null,
    lastSweepFailed: state?.lastSweepFailed ?? false,
  };
}

// Module-load idempotent arming is the safety net alongside an approved
// startup seam (no approved startup seam exists at this tree state).
ensureExpiryScheduler();
