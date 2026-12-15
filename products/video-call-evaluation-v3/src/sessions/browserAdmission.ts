import { generateOpaqueRandomValue, hashOpaqueCredential, isWellFormedOpaqueValue } from "./credentialAuthority";
import type { Clock } from "../readiness/clock";

/**
 * Browser-session admission authority
 * (MAMBO-69249-04-01 Technical step 8). An opaque authenticated
 * browser-session subject, bootstrapped only through the existing
 * `GET /api/readiness` route — the sole public, unauthenticated boundary
 * this product exposes before session creation (per
 * `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md`'s "Readiness
 * and Capture Flow": step 2, "Browser requests `GET /api/readiness`",
 * precedes step 1 of "Active Interview Flow", "Browser creates a bounded
 * session"). `POST /api/sessions` only validates a subject minted there;
 * it never mints one itself (see `sessionService.ts`).
 *
 * The cookie name carries the `__Host-` prefix (requires `Secure`,
 * `Path=/`, and no `Domain` attribute — enforced by every browaser that
 * recognizes the prefix) so this cookie cannot be set or overridden by a
 * network attacker or a sibling subdomain.
 */
export const BROWSER_ADMISSION_COOKIE_NAME = "__Host-rehearsal_admission";

/** Admission subjects are bootstrapped fresh on every `GET /api/readiness` call that lacks a currently valid one; 24 hours bounds how long a browser may reuse one without a fresh readiness bootstrap. */
export const BROWSER_ADMISSION_SUBJECT_TTL_MS = 24 * 60 * 60 * 1000;

export type BrowserAdmissionSubjectRecord = {
  hash: string;
  issuedAt: string;
  expiresAt: string;
  revoked: boolean;
};

/** The atomic, hash-only persistence boundary for browser-session admission subjects. Never stores a raw cookie value. */
export interface BrowserAdmissionRepository {
  mint(hash: string, issuedAt: string, expiresAt: string): void;
  findByHash(hash: string): BrowserAdmissionSubjectRecord | undefined;
}

export function createInMemoryBrowserAdmissionRepository(): BrowserAdmissionRepository {
  const byHash = new Map<string, BrowserAdmissionSubjectRecord>();
  return {
    mint(hash, issuedAt, expiresAt) {
      byHash.set(hash, { hash, issuedAt, expiresAt, revoked: false });
    },
    findByHash(hash) {
      return byHash.get(hash);
    },
  };
}

export type BrowserAdmissionValidation =
  | { ok: true }
  | { ok: false; reason: "missing" | "malformed" | "unknown" | "expired" | "revoked" };

/**
 * Validates a presented admission-subject cookie value without ever
 * mutating or minting. Used by `POST /api/sessions` (which must reject
 * rather than mint — MAMBO-69249-04-01 Technical step 8: "reuse a valid
 * admission subject and reject create-session requests with missing,
 * malformed, expired, or unauthenticated admission authority ... do not
 * mint an admission subject within `POST /api/sessions`").
 */
export function validateBrowserAdmissionSubject(
  cookieValue: string | undefined,
  repository: BrowserAdmissionRepository,
  nowIso: string,
): BrowserAdmissionValidation {
  if (cookieValue === undefined || cookieValue.length === 0) {
    return { ok: false, reason: "missing" };
  }
  if (!isWellFormedOpaqueValue(cookieValue)) {
    return { ok: false, reason: "malformed" };
  }
  const record = repository.findByHash(hashOpaqueCredential(cookieValue));
  if (!record) {
    return { ok: false, reason: "unknown" };
  }
  if (record.revoked) {
    return { ok: false, reason: "revoked" };
  }
  const nowMs = Date.parse(nowIso);
  const expiresMs = Date.parse(record.expiresAt);
  if (!(nowMs < expiresMs)) {
    return { ok: false, reason: "expired" };
  }
  return { ok: true };
}

export type BootstrapResult =
  | { minted: true; cookieValue: string; expiresAt: string }
  | { minted: false };

/**
 * The bootstrap boundary itself: reuses a currently valid presented
 * subject unchanged (no re-mint, no cookie re-set), or mints a fresh
 * opaque subject, persisting only its hash, when none is presented or the
 * presented one does not validate. Called only from `GET /api/readiness`
 * (see `app/api/readiness/route.ts`).
 */
export function bootstrapBrowserAdmissionSubject(
  presentedCookieValue: string | undefined,
  repository: BrowserAdmissionRepository,
  clock: Clock,
): BootstrapResult {
  const now = clock.nowIso();
  if (validateBrowserAdmissionSubject(presentedCookieValue, repository, now).ok) {
    return { minted: false };
  }
  const cookieValue = generateOpaqueRandomValue();
  const expiresAt = new Date(Date.parse(now) + BROWSER_ADMISSION_SUBJECT_TTL_MS).toISOString();
  repository.mint(hashOpaqueCredential(cookieValue), now, expiresAt);
  return { minted: true, cookieValue, expiresAt };
}
