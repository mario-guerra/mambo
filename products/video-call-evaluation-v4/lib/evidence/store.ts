/**
 * Session-scoped in-memory evidence store — component C12 (MAMBO-4752-13).
 *
 * `EvidenceStore` owns only process-local evidence records. It reads no
 * ambient clock (the server clock is injected), performs no network,
 * filesystem or browser access, and exposes no raw-media or unredacted
 * persistence path. `add` builds a candidate record with server-stamped
 * `createdAt`/`expiresAt`, delegates classification, allowlist enforcement
 * and source-specific validity to `validateEvidence`, checks evidence-id
 * uniqueness only after validation succeeds, and never persists rejected
 * input. `get` revalidates the stored record against the current session
 * fixture and clock and never extends `expiresAt`.
 *
 * Contract basis:
 * - `products/video-call-evaluation-v4/lib/contracts/index.ts:207-222`
 *   (`EvidenceKind`, `EvidenceRecord`).
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:421-430`,
 *   `:472`, `:558` (session-scoped 24-hour evidence records).
 * - `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/MAMBO-4752-13.md`
 *   (INV-09, INV-10; typed invalid-class rejection).
 *
 * Rejection precedence in `add`: malformed non-object/accessor candidate ->
 * validation failure (allowlist, classification, ownership, expiry, fairness,
 * source validity) -> duplicate evidence id (`malformed`). Rejected input is
 * never stored, and every failure exposes only `{ code, reason }`.
 */

import { randomUUID } from "node:crypto";

import { parseSessionInstantMs } from "../session/lifecycle";
import {
  EVIDENCE_MAX_LIFETIME_MS,
  EVIDENCE_SCHEMA_VERSION,
  validateEvidence,
} from "./validity";
import type {
  EvidenceError,
  EvidenceInvalidReason,
  EvidenceKind,
  EvidenceRecord,
  EvidenceResult,
  EvidenceSessionFixture,
} from "./validity";

/** Injected clock and optional opaque evidence-id generator. */
export type EvidenceStoreOptions = {
  readonly now: () => string;
  readonly newEvidenceId?: () => string;
};

/**
 * Candidate supplied to `EvidenceStore.add`. `evidenceId` may be omitted and
 * is then generated; `createdAt` is always server-stamped from the injected
 * clock; `expiresAt` may be omitted (defaulting to `createdAt + 24h`) or
 * supplied earlier (and validated against the 24-hour ceiling).
 */
export type EvidenceCandidate = {
  readonly schema_version?: typeof EVIDENCE_SCHEMA_VERSION;
  readonly evidenceId?: string;
  readonly sessionId: string;
  readonly kind: EvidenceKind;
  readonly sourceEventRef: string;
  readonly sourceAuthorizationRef?: string;
  readonly transmissionProofRef?: string;
  readonly redactedSummary: string;
  readonly expiresAt?: string;
};

type UnknownRecord = Record<string, unknown>;

function isPlainRecord(value: unknown): value is UnknownRecord {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    return false;
  }
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
}

function reject(reason: EvidenceInvalidReason): EvidenceResult<never> {
  const error: EvidenceError = { code: "EVIDENCE_INVALID", reason };
  return { ok: false, error };
}

/**
 * Copy every own property (string and symbol) by data descriptor so the
 * validator sees prohibited payload fields instead of silently dropping them.
 * Accessor properties are rejected fail-closed.
 */
function copyOwnProperties(source: UnknownRecord): UnknownRecord | null {
  const copy: UnknownRecord = {};
  for (const key of Reflect.ownKeys(source)) {
    const descriptor = Object.getOwnPropertyDescriptor(source, key);
    if (descriptor === undefined || !("value" in descriptor)) {
      return null;
    }
    Reflect.set(copy, key, descriptor.value);
  }
  return copy;
}

function assertStoreOptions(
  value: unknown,
): asserts value is EvidenceStoreOptions {
  if (typeof value !== "object" || value === null) {
    throw new TypeError("EvidenceStore options must be an object");
  }
  const options = value as { now?: unknown; newEvidenceId?: unknown };
  if (typeof options.now !== "function") {
    throw new TypeError("EvidenceStore option `now` must be a function");
  }
  if (
    options.newEvidenceId !== undefined &&
    typeof options.newEvidenceId !== "function"
  ) {
    throw new TypeError(
      "EvidenceStore option `newEvidenceId` must be a function",
    );
  }
}

/** Session-scoped in-memory evidence store with injected server clock. */
export class EvidenceStore {
  private readonly records = new Map<string, EvidenceRecord>();
  private readonly now: () => string;
  private readonly newEvidenceId: () => string;

  constructor(options: EvidenceStoreOptions) {
    assertStoreOptions(options);
    this.now = options.now;
    this.newEvidenceId = options.newEvidenceId ?? (() => randomUUID());
  }

  /**
   * Validate and store one evidence candidate for `session`.
   *
   * `createdAt` is stamped from the injected clock, `expiresAt` defaults to
   * exactly `createdAt + 24h`, and omitted evidence ids are generated. A
   * duplicate evidence id is rejected with `malformed` only after validation
   * succeeds. Rejected input is never stored.
   */
  add(
    session: EvidenceSessionFixture,
    candidate: EvidenceCandidate,
  ): EvidenceResult<EvidenceRecord> {
    if (!isPlainRecord(candidate)) return reject("malformed");

    let nowIso: string;
    try {
      nowIso = this.now();
    } catch {
      return reject("malformed");
    }
    if (typeof nowIso !== "string") return reject("malformed");

    const staged = copyOwnProperties(candidate);
    if (staged === null) return reject("malformed");

    if (staged.schema_version === undefined) {
      staged.schema_version = EVIDENCE_SCHEMA_VERSION;
    }
    if (staged.evidenceId === undefined) {
      try {
        staged.evidenceId = this.newEvidenceId();
      } catch {
        return reject("malformed");
      }
    }
    staged.createdAt = nowIso;
    if (staged.expiresAt === undefined) {
      const nowMs = parseSessionInstantMs(nowIso);
      staged.expiresAt =
        nowMs === null
          ? undefined
          : new Date(nowMs + EVIDENCE_MAX_LIFETIME_MS).toISOString();
    }

    const validated = validateEvidence(staged, session, nowIso);
    if (!validated.ok) return validated;

    if (this.records.has(validated.value.evidenceId)) {
      return reject("malformed");
    }
    this.records.set(validated.value.evidenceId, validated.value);
    return validated;
  }

  /**
   * Retrieve one evidence record for `session`, revalidating it against the
   * current session fixture and injected clock. Expiry is never extended.
   */
  get(
    session: EvidenceSessionFixture,
    evidenceId: string,
  ): EvidenceResult<EvidenceRecord> {
    if (typeof evidenceId !== "string" || evidenceId.trim().length === 0) {
      return reject("malformed");
    }

    let nowIso: string;
    try {
      nowIso = this.now();
    } catch {
      return reject("malformed");
    }
    if (typeof nowIso !== "string") return reject("malformed");

    const record = this.records.get(evidenceId);
    if (record === undefined) return reject("unavailable");

    return validateEvidence(record, session, nowIso);
  }
}
