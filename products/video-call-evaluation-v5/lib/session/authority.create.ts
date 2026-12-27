/**
 * Rehearsal v5 — session creation authority (MAMBO-57569-03-F1).
 *
 * Validates the frozen session-creation request shape, re-verifies fresh
 * server readiness for the selected duration plus the 300-second settlement
 * grace, reserves exactly the selected spend cap in integer cents, and
 * establishes the hash-only session, recovery-cookie, and capability records.
 */

import { randomBytes } from "node:crypto";

import {
  CENTS_PER_DOLLAR,
  DEFAULT_DURATION_MINUTES,
  DEFAULT_SPEND_CAP_DOLLARS,
  READINESS_FUTURE_SKEW_LIMIT_SECONDS,
  SETTLEMENT_GRACE_SECONDS,
  SUPPORTED_DURATION_MINUTES,
  SUPPORTED_SPEND_CAP_DOLLARS,
} from "../contracts";
import type {
  ApiFailure,
  Clock,
  DurationMinutes,
  NextAction,
  ReadinessVerifier,
  SessionCreationResponse,
  SessionId,
  SessionRecord,
  SourceSelections,
  SpendCapDollars,
} from "../contracts";
import { CapabilityKernel } from "../capability";
import { CookieAuthority, type MintedCookie } from "./cookies";
import { SessionRepository } from "./repository";

const SESSION_ID_BYTES = 32;
const INITIAL_AUTHORIZATION_GENERATION = 0;
const ALLOWED_REQUEST_KEYS = new Set([
  "topic",
  "preset",
  "durationMinutes",
  "spendCapDollars",
  "cameraSelected",
  "screenSelected",
]);

export interface SessionCreateOptions {
  repository: SessionRepository;
  cookieAuthority: CookieAuthority;
  readinessVerifier: ReadinessVerifier;
  clock: Clock;
  capabilityKernel?: CapabilityKernel;
  generateSessionId?: () => SessionId;
}

export interface SessionCreateSuccess {
  response: SessionCreationResponse;
  record: SessionRecord;
  sessionCookie: MintedCookie;
  recoveryCookie: MintedCookie;
}

export type SessionCreateResult =
  | { ok: true; data: SessionCreateSuccess }
  | ApiFailure;

interface NormalizedSessionCreateInput {
  durationMinutes: DurationMinutes;
  spendCapDollars: SpendCapDollars;
  cameraSelected: boolean;
  screenSelected: boolean;
}

type ValidationResult =
  | { ok: true; value: NormalizedSessionCreateInput }
  | { ok: false; message: string };

function failure(
  code: ApiFailure["error"]["code"],
  retryable: boolean,
  nextActions: NextAction[],
  message: string,
): ApiFailure {
  return { ok: false, error: { code, retryable, nextActions, message } };
}

function malformedRequest(message: string): ApiFailure {
  return failure("malformed_request", false, ["return_to_setup"], message);
}

function readinessBlocked(): ApiFailure {
  return failure(
    "readiness_blocked",
    false,
    ["recheck_readiness"],
    "Readiness did not permit session creation.",
  );
}

function internalError(): ApiFailure {
  return failure(
    "internal_error",
    true,
    ["recheck_readiness"],
    "Session creation failed internally.",
  );
}

function isSupportedDuration(value: unknown): value is DurationMinutes {
  return (
    typeof value === "number" &&
    (SUPPORTED_DURATION_MINUTES as readonly number[]).includes(value)
  );
}

function isSupportedSpendCap(value: unknown): value is SpendCapDollars {
  return (
    typeof value === "number" &&
    (SUPPORTED_SPEND_CAP_DOLLARS as readonly number[]).includes(value)
  );
}

function validateSessionCreateInput(input: unknown): ValidationResult {
  if (
    typeof input !== "object" ||
    input === null ||
    Array.isArray(input)
  ) {
    return { ok: false, message: "Session creation request must be an object." };
  }
  const record = input as Record<string, unknown>;
  for (const key of Object.keys(record)) {
    if (!ALLOWED_REQUEST_KEYS.has(key)) {
      return {
        ok: false,
        message: `Session creation request has an unexpected field: ${key}.`,
      };
    }
  }

  const { topic, preset, durationMinutes, spendCapDollars } = record;
  if (typeof topic !== "string" || topic.trim().length === 0) {
    return {
      ok: false,
      message: "Session creation request `topic` must be a non-empty string.",
    };
  }
  if (
    preset !== undefined &&
    (typeof preset !== "string" || preset.trim().length === 0)
  ) {
    return {
      ok: false,
      message:
        "Session creation request `preset` must be a non-empty string when provided.",
    };
  }

  const resolvedDuration =
    durationMinutes === undefined
      ? DEFAULT_DURATION_MINUTES
      : durationMinutes;
  if (!isSupportedDuration(resolvedDuration)) {
    return {
      ok: false,
      message:
        "Session creation request `durationMinutes` must be one of 5, 10, or 15.",
    };
  }

  const resolvedSpendCap =
    spendCapDollars === undefined
      ? DEFAULT_SPEND_CAP_DOLLARS
      : spendCapDollars;
  if (!isSupportedSpendCap(resolvedSpendCap)) {
    return {
      ok: false,
      message:
        "Session creation request `spendCapDollars` must be a whole dollar from 1 through 5.",
    };
  }

  if (typeof record.cameraSelected !== "boolean") {
    return {
      ok: false,
      message: "Session creation request `cameraSelected` must be a boolean.",
    };
  }
  if (typeof record.screenSelected !== "boolean") {
    return {
      ok: false,
      message: "Session creation request `screenSelected` must be a boolean.",
    };
  }

  return {
    ok: true,
    value: {
      durationMinutes: resolvedDuration,
      spendCapDollars: resolvedSpendCap,
      cameraSelected: record.cameraSelected,
      screenSelected: record.screenSelected,
    },
  };
}

export class SessionCreate {
  private readonly repository: SessionRepository;
  private readonly cookieAuthority: CookieAuthority;
  private readonly readinessVerifier: ReadinessVerifier;
  private readonly clock: Clock;
  private readonly capabilityKernel: CapabilityKernel;
  private readonly generateSessionId: () => SessionId;

  constructor(options: SessionCreateOptions) {
    if (!options || typeof options !== "object") {
      throw new TypeError("SessionCreate options must be an object");
    }
    if (
      !options.repository ||
      typeof options.repository.createSession !== "function"
    ) {
      throw new TypeError("SessionCreate requires a SessionRepository");
    }
    if (
      !options.cookieAuthority ||
      typeof options.cookieAuthority.mintSessionCookie !== "function"
    ) {
      throw new TypeError("SessionCreate requires a CookieAuthority");
    }
    if (
      !options.readinessVerifier ||
      typeof options.readinessVerifier.verify !== "function"
    ) {
      throw new TypeError("SessionCreate requires a ReadinessVerifier");
    }
    if (!options.clock || typeof options.clock.nowServer !== "function") {
      throw new TypeError("SessionCreate requires a Clock");
    }
    if (
      options.cookieAuthority.processEpoch !== options.repository.processEpoch
    ) {
      throw new RangeError(
        "CookieAuthority process epoch must match the session repository",
      );
    }
    this.repository = options.repository;
    this.cookieAuthority = options.cookieAuthority;
    this.readinessVerifier = options.readinessVerifier;
    this.clock = options.clock;
    this.capabilityKernel =
      options.capabilityKernel ?? options.repository.capabilityKernel;
    this.generateSessionId =
      options.generateSessionId ??
      (() => randomBytes(SESSION_ID_BYTES).toString("base64url"));
  }

  /**
   * Validates the request, re-verifies readiness, and creates the session
   * record, cookies, and initial capability. Every failure path returns a
   * closed `ApiFailure` and creates no session or capability record.
   */
  async create(input: unknown): Promise<SessionCreateResult> {
    const validated = validateSessionCreateInput(input);
    if (!validated.ok) {
      return malformedRequest(validated.message);
    }
    const { durationMinutes, spendCapDollars, cameraSelected, screenSelected } =
      validated.value;

    const serverNow = this.clock.nowServer();
    if (!(serverNow instanceof Date) || Number.isNaN(serverNow.getTime())) {
      return internalError();
    }

    let readiness;
    try {
      readiness = this.readinessVerifier.verify({
        durationMinutes,
        serverNow,
      });
    } catch {
      return internalError();
    }
    if (!this.isFreshSupportedReadiness(readiness, durationMinutes, serverNow)) {
      return readinessBlocked();
    }

    const spendCapCents = spendCapDollars * CENTS_PER_DOLLAR;
    const bounds = {
      durationMinutes,
      spendCapCents,
      reservationCents: spendCapCents,
    };
    const sourceSelections: SourceSelections = {
      microphone: true,
      camera: cameraSelected,
      screen: screenSelected,
    };

    const sessionId = this.generateSessionId();
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      return internalError();
    }

    const createdAtServer = serverNow;
    const expiresAtServer = new Date(
      createdAtServer.getTime() + this.repository.maxSessionTtlMs,
    );
    const phase = "active" as const;

    let sessionCookie: MintedCookie;
    let recoveryCookie: MintedCookie;
    let issued: ReturnType<CapabilityKernel["issue"]>;
    try {
      sessionCookie = this.cookieAuthority.mintSessionCookie(
        expiresAtServer,
        createdAtServer,
      );
      recoveryCookie = this.cookieAuthority.mintRecoveryCookie(
        expiresAtServer,
        createdAtServer,
      );
      issued = this.capabilityKernel.issue({
        sessionId,
        issuedAtServer: createdAtServer,
        expiresAtServer,
      });
    } catch {
      return internalError();
    }
    if (sessionCookie.value === recoveryCookie.value) {
      return internalError();
    }

    const record: SessionRecord = {
      sessionId,
      recoveryCookieHash: recoveryCookie.hash,
      capabilityChainHeadHash: issued.record.capabilityHash,
      capabilityChainHeadIssuedAtServer: issued.record.issuedAtServer,
      phase,
      bounds,
      sourceSelections,
      authorizationGeneration: INITIAL_AUTHORIZATION_GENERATION,
      warningReason: "none",
      limitState: "none",
      reservationState: "reserved",
      settlementState: "not_started",
      ledgerEntryIds: [],
      retryCount: 0,
      reportId: null,
      createdAtServer: createdAtServer.toISOString(),
      expiresAtServer: expiresAtServer.toISOString(),
    };

    let sessionCreated = false;
    let capabilityStored = false;
    try {
      this.repository.createSession({
        record,
        sessionCookieHash: sessionCookie.hash,
      });
      sessionCreated = true;
      this.repository.storeCapability(issued.record);
      capabilityStored = true;
    } catch {
      if (capabilityStored) {
        this.repository.deleteCapability(issued.record.capabilityHash);
      }
      if (sessionCreated) {
        this.repository.deleteSession(sessionId);
      }
      return internalError();
    }

    const response: SessionCreationResponse = {
      sessionId,
      bounds,
      phase,
      spendCapDollars,
      sourceSelections,
      capability: issued.capability,
      authorizationGeneration: INITIAL_AUTHORIZATION_GENERATION,
    };

    return {
      ok: true,
      data: {
        response,
        record,
        sessionCookie,
        recoveryCookie,
      },
    };
  }

  /**
   * A readiness decision is fresh and sufficient only when it is supported,
   * valid at server time, and its remaining freshness covers the selected
   * duration plus the 300-second settlement grace.
   */
  private isFreshSupportedReadiness(
    decision: unknown,
    durationMinutes: DurationMinutes,
    serverNow: Date,
  ): boolean {
    if (typeof decision !== "object" || decision === null) {
      return false;
    }
    const value = decision as {
      capturePermitted?: unknown;
      reason?: unknown;
      checkedAtServer?: unknown;
      validUntilServer?: unknown;
      operatingWindowSeconds?: unknown;
    };
    if (
      value.capturePermitted !== true ||
      value.reason !== "supported" ||
      typeof value.checkedAtServer !== "string" ||
      typeof value.validUntilServer !== "string" ||
      typeof value.operatingWindowSeconds !== "number" ||
      !Number.isFinite(value.operatingWindowSeconds)
    ) {
      return false;
    }

    const requiredWindowSeconds =
      durationMinutes * 60 + SETTLEMENT_GRACE_SECONDS;
    if (value.operatingWindowSeconds < requiredWindowSeconds) {
      return false;
    }

    const checkedAtMs = Date.parse(value.checkedAtServer);
    const validUntilMs = Date.parse(value.validUntilServer);
    if (!Number.isFinite(checkedAtMs) || !Number.isFinite(validUntilMs)) {
      return false;
    }
    const nowMs = serverNow.getTime();
    if (checkedAtMs > nowMs + READINESS_FUTURE_SKEW_LIMIT_SECONDS * 1000) {
      return false;
    }
    if (validUntilMs - checkedAtMs < requiredWindowSeconds * 1000) {
      return false;
    }
    if (validUntilMs - nowMs < requiredWindowSeconds * 1000) {
      return false;
    }
    return true;
  }
}
