import type { Clock } from "../readiness/clock";
import { createProductionAdmissionSources, evaluateSessionAdmission, type AdmissionSources } from "./admission";
import {
  BROWSER_ADMISSION_COOKIE_NAME,
  createInMemoryBrowserAdmissionRepository,
  validateBrowserAdmissionSubject,
  type BrowserAdmissionRepository,
} from "./browserAdmission";
import { createCredentialAuthority, createProductionDerivationKeyProvider, type DerivationKeyProvider } from "./credentialAuthority";
import { InMemorySessionRepository } from "./repository";
import { SESSIONS_SCHEMA_VERSION, validateCreateSessionRequest } from "./requestValidation";
import type { LifecycleAuditEvent, SessionSnapshot } from "./types";

/** Recovery cookie naming/scoping (MAMBO-69249-04-01 Technical step 7). Path-scoped to the one endpoint it authorizes, name-scoped per session so multiple sessions in one browser never collide. */
export function recoveryCookieName(sessionId: string): string {
  return `rehearsal_recovery_${sessionId}`;
}
export function recoveryCookiePath(sessionId: string): string {
  return `/api/sessions/${sessionId}/recovery`;
}

export type ApiErrorBody = { schemaVersion: string; error: { code: string; message: string } };
export type ApiSuccessBody<T> = { schemaVersion: string; data: T };

export type CreateSessionDependencies = {
  repository: InMemorySessionRepository;
  browserAdmissionRepository: BrowserAdmissionRepository;
  admissionSources: AdmissionSources;
};

/** Production wiring: one process-lifetime in-memory repository/admission-subject store (this ticket's permitted "in-memory repository"), the real admission sources, and the production (currently key-absent) derivation-key provider. */
export function createProductionDependencies(clock?: Clock): CreateSessionDependencies {
  const keyProvider: DerivationKeyProvider = createProductionDerivationKeyProvider();
  return {
    repository: new InMemorySessionRepository(createCredentialAuthority(keyProvider)),
    browserAdmissionRepository: createInMemoryBrowserAdmissionRepository(),
    admissionSources: createProductionAdmissionSources(clock),
  };
}

export type CreateSessionResult =
  | {
      ok: true;
      status: 201;
      body: ApiSuccessBody<SessionSnapshot>;
      recoveryCookie: { name: string; value: string; path: string; expiresAt: string };
    }
  | { ok: false; status: number; body: ApiErrorBody };

function errorBody(code: string, message: string): ApiErrorBody {
  return { schemaVersion: SESSIONS_SCHEMA_VERSION, error: { code, message } };
}

/**
 * `POST /api/sessions` orchestration (MAMBO-69249-04-01 Technical steps
 * 5, 8, 9), directly unit-testable without an HTTP transport. Order of
 * operations matters: browser-session admission authority is validated
 * (never minted) *before* request-body validation, which runs *before*
 * provider-verification admission, which runs *before* any reservation,
 * capability issuance, cookie issuance, or session mutation — "reject
 * admission before reservation, capability issuance, cookie issuance, or
 * session mutation if verification cannot remain valid" (step 5)
 * generalizes to every earlier-stage rejection as well.
 */
export function createSession(
  rawBody: unknown,
  presentedAdmissionCookieValue: string | undefined,
  deps: CreateSessionDependencies,
): CreateSessionResult {
  const now = deps.admissionSources.clock.nowIso();

  const admissionSubject = validateBrowserAdmissionSubject(presentedAdmissionCookieValue, deps.browserAdmissionRepository, now);
  if (!admissionSubject.ok) {
    deps.repository.appendAuditEvent({
      sessionId: null,
      action: "session_admission_rejected",
      result: "rejected",
      reasons: [`browser_admission_${admissionSubject.reason}`],
      occurredAt: now,
    });
    return { ok: false, status: 401, body: errorBody("unauthenticated_admission", "A valid browser-session admission subject is required") };
  }

  const requestValidation = validateCreateSessionRequest(rawBody);
  if (!requestValidation.ok) {
    const reasons = requestValidation.reason === "unsupported_schema_version" ? ["unsupported_schema_version"] : requestValidation.details;
    deps.repository.appendAuditEvent({
      sessionId: null,
      action: "session_admission_rejected",
      result: "rejected",
      reasons,
      occurredAt: now,
    });
    if (requestValidation.reason === "unsupported_schema_version") {
      return { ok: false, status: 400, body: errorBody("unsupported_schema_version", "Unsupported request schemaVersion") };
    }
    return { ok: false, status: 400, body: errorBody("invalid_request", requestValidation.details.join("; ")) };
  }
  const request = requestValidation.value;

  // Exactly one server-clock reading backs both this evaluation and the
  // session's persisted timestamps (see `admission.ts` docs).
  const fixedNowClock: Clock = { nowIso: () => now };
  const readiness = evaluateSessionAdmission(request.maxDurationSeconds, { ...deps.admissionSources, clock: fixedNowClock });

  if (!readiness.capturePermitted || readiness.expiresAt === undefined) {
    const event: LifecycleAuditEvent = {
      sessionId: null,
      action: "session_admission_rejected",
      result: "rejected",
      reasons: readiness.reasons,
      occurredAt: now,
    };
    deps.repository.appendAuditEvent(event);
    return { ok: false, status: 403, body: errorBody("verification_rejected", "Provider verification does not cover the requested session") };
  }

  const created = deps.repository.createSession({
    topic: request.topic,
    preset: request.preset,
    maxDurationSeconds: request.maxDurationSeconds,
    maxSpendCents: request.maxSpendCents,
    mediaSelection: request.mediaSelection,
    supportingVerificationExpiresAt: readiness.expiresAt,
    now,
  });

  if (!created.ok) {
    deps.repository.appendAuditEvent({
      sessionId: null,
      action: "session_admission_rejected",
      result: "rejected",
      reasons: [created.reason],
      occurredAt: now,
    });
    return { ok: false, status: 503, body: errorBody("configuration_unavailable", "Lifecycle credential issuance is not currently configured") };
  }

  deps.repository.appendAuditEvent({
    sessionId: created.snapshot.sessionId,
    action: "session_created",
    result: "accepted",
    reasons: [],
    occurredAt: now,
  });

  return {
    ok: true,
    status: 201,
    body: { schemaVersion: SESSIONS_SCHEMA_VERSION, data: created.snapshot },
    recoveryCookie: {
      name: recoveryCookieName(created.snapshot.sessionId),
      value: created.recoveryCookie,
      path: recoveryCookiePath(created.snapshot.sessionId),
      expiresAt: created.recoveryExpiresAt,
    },
  };
}

export type RecoverSessionResult =
  | { ok: true; status: 200; body: ApiSuccessBody<{ snapshot: SessionSnapshot; currentCapability: string | null }> }
  | { ok: false; status: number; body: ApiErrorBody };

/**
 * `GET /api/sessions/{id}/recovery` orchestration (MAMBO-69249-04-01
 * Technical step 7): read-only, never mutates lifecycle state. Every
 * rejection path returns the same generic `recovery_rejected` error
 * shape so a cross-session, absent, malformed, expired, or revoked cookie
 * can never be distinguished from one another by the response body — no
 * variant ever discloses whether the targeted session exists.
 */
export function recoverSession(
  sessionId: string,
  presentedRecoveryCookieValue: string | undefined,
  deps: { repository: InMemorySessionRepository; clock: Clock },
): RecoverSessionResult {
  const now = deps.clock.nowIso();
  if (presentedRecoveryCookieValue === undefined || presentedRecoveryCookieValue.length === 0) {
    deps.repository.appendAuditEvent({
      sessionId: null,
      action: "session_recovery",
      result: "rejected",
      reasons: ["missing"],
      occurredAt: now,
    });
    return { ok: false, status: 401, body: errorBody("recovery_rejected", "A valid recovery credential is required") };
  }

  const outcome = deps.repository.recoverCurrentHead({ sessionId, cookieValue: presentedRecoveryCookieValue, now });
  if (!outcome.ok) {
    deps.repository.appendAuditEvent({
      sessionId: null,
      action: "session_recovery",
      result: "rejected",
      reasons: [outcome.reason],
      occurredAt: now,
    });
    return { ok: false, status: 401, body: errorBody("recovery_rejected", "A valid recovery credential is required") };
  }

  deps.repository.appendAuditEvent({
    sessionId,
    action: "session_recovery",
    result: "accepted",
    reasons: [],
    occurredAt: now,
  });

  return {
    ok: true,
    status: 200,
    body: {
      schemaVersion: SESSIONS_SCHEMA_VERSION,
      data: { snapshot: outcome.snapshot, currentCapability: outcome.capability },
    },
  };
}

export { BROWSER_ADMISSION_COOKIE_NAME };
