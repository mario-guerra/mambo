/**
 * Rehearsal v5 — session API route handlers (MAMBO-57569-03-F4).
 *
 * Implements the five B1 route handlers: `POST /api/sessions`,
 * `POST /api/sessions/{id}/commands`, `GET /api/sessions/{id}/recovery`,
 * `GET /api/sessions/{id}/snapshot`, and `POST /api/sessions/{id}/relay`.
 * Each handler accepts an injected runtime resolver so tests compose isolated
 * runtimes while the Next.js route entry points resolve the process-scoped
 * global singleton.
 *
 * Every response is a frozen `ApiSuccess`/`ApiFailure` envelope mapped by the
 * single `envelope.ts` helper and carries `Cache-Control: no-store`. Session
 * cookies are emitted only by the create route; process-loss responses clear
 * both stale cookies with `Max-Age=0`. Bodies are bounded before parsing and
 * no rejected request mutates session, capability, or provider state.
 */

import type {
  AuthorizationGeneration,
  RelayEnvelope,
  SessionCommandRequest,
  SessionCreationRequest,
} from "../../../../lib/contracts";
import { apiFailure } from "../../../../lib/session/errors";
import {
  authenticateSessionCookie,
  detectExistingSession,
  type SessionAuthenticationFailure,
} from "./auth";
import {
  MAX_CONTROL_BODY_BYTES,
  MAX_RELAY_BODY_BYTES,
  isPlainObject,
  readJsonBody,
} from "./body";
import {
  failureResponse,
  failureResponseFromError,
  internalErrorResponse,
  successResponse,
} from "./envelope";
import type { SessionRuntime } from "./runtime";

/** Injection point for the runtime each handler operates on. */
export interface SessionHandlerDependencies {
  readonly resolveRuntime: () => SessionRuntime;
}

export type CreateSessionPostHandler = (request: Request) => Promise<Response>;
export type SessionCommandPostHandler = (
  request: Request,
  sessionId: string,
) => Promise<Response>;
export type SessionRecoveryGetHandler = (
  request: Request,
  sessionId: string,
) => Promise<Response>;
export type SessionSnapshotGetHandler = (
  request: Request,
  sessionId: string,
) => Promise<Response>;
export type SessionRelayPostHandler = (
  request: Request,
  sessionId: string,
) => Promise<Response>;

function malformedBodyResponse(): Response {
  return failureResponse(
    apiFailure(
      "malformed_request",
      false,
      ["return_to_setup"],
      "Request body is malformed or exceeds the allowed size.",
    ),
  );
}

function authFailureResponse(
  runtime: SessionRuntime,
  failure: SessionAuthenticationFailure,
): Response {
  if (!failure.clearCookies) {
    return failureResponse(failure.failure);
  }
  const expired = runtime.cookieAuthority.expireAll();
  return failureResponse(failure.failure, {
    setCookies: [expired.session, expired.recovery],
  });
}

function processLossResponse(runtime: SessionRuntime): Response {
  const expired = runtime.cookieAuthority.expireAll();
  return failureResponse(
    apiFailure(
      "process_loss",
      false,
      ["return_to_setup"],
      "Session is not recoverable after process loss.",
    ),
    { setCookies: [expired.session, expired.recovery] },
  );
}

function resolveRuntime(
  deps: SessionHandlerDependencies,
): SessionRuntime | null {
  try {
    const runtime: unknown = deps.resolveRuntime();
    if (typeof runtime !== "object" || runtime === null) {
      return null;
    }
    return runtime as SessionRuntime;
  } catch {
    return null;
  }
}

/** Builds the `POST /api/sessions` handler. */
export function createCreateSessionHandler(
  deps: SessionHandlerDependencies,
): CreateSessionPostHandler {
  return async (request: Request): Promise<Response> => {
    const runtime = resolveRuntime(deps);
    if (runtime === null) {
      return internalErrorResponse();
    }

    const existing = detectExistingSession(runtime, request);
    if (existing.kind === "exists") {
      return failureResponse(
        apiFailure(
          "session_exists",
          false,
          ["recover_session"],
          "A live session already exists for this browser.",
        ),
      );
    }
    if (existing.kind === "process_loss") {
      return processLossResponse(runtime);
    }

    const body = await readJsonBody(request, MAX_CONTROL_BODY_BYTES);
    if (!body.ok) {
      return malformedBodyResponse();
    }

    try {
      const outcome = await runtime.authority.createSession(
        body.value as SessionCreationRequest,
      );
      return successResponse(outcome.response, {
        setCookies: [
          outcome.sessionCookie.setCookieHeader,
          outcome.recoveryCookie.setCookieHeader,
        ],
      });
    } catch (error) {
      return failureResponseFromError(error);
    }
  };
}

/** Builds the `POST /api/sessions/{id}/commands` handler. */
export function createSessionCommandHandler(
  deps: SessionHandlerDependencies,
): SessionCommandPostHandler {
  return async (request: Request, sessionId: string): Promise<Response> => {
    const runtime = resolveRuntime(deps);
    if (runtime === null) {
      return internalErrorResponse();
    }

    const authenticated = authenticateSessionCookie(
      runtime,
      request,
      sessionId,
      "session",
    );
    if (!authenticated.ok) {
      return authFailureResponse(runtime, authenticated);
    }

    const body = await readJsonBody(request, MAX_CONTROL_BODY_BYTES);
    if (!body.ok) {
      return malformedBodyResponse();
    }

    try {
      const result = await runtime.authority.command(
        sessionId,
        body.value as SessionCommandRequest,
      );
      return successResponse(result);
    } catch (error) {
      return failureResponseFromError(error);
    }
  };
}

/** Builds the `GET /api/sessions/{id}/recovery` handler. */
export function createSessionRecoveryHandler(
  deps: SessionHandlerDependencies,
): SessionRecoveryGetHandler {
  return async (request: Request, sessionId: string): Promise<Response> => {
    const runtime = resolveRuntime(deps);
    if (runtime === null) {
      return internalErrorResponse();
    }

    const authenticated = authenticateSessionCookie(
      runtime,
      request,
      sessionId,
      "recovery",
    );
    if (!authenticated.ok) {
      return authFailureResponse(runtime, authenticated);
    }

    try {
      const result = await runtime.authority.recover(
        sessionId,
        authenticated.parsed.value,
      );
      return successResponse(result);
    } catch (error) {
      return failureResponseFromError(error);
    }
  };
}

/** Builds the `GET /api/sessions/{id}/snapshot` handler. */
export function createSessionSnapshotHandler(
  deps: SessionHandlerDependencies,
): SessionSnapshotGetHandler {
  return async (request: Request, sessionId: string): Promise<Response> => {
    const runtime = resolveRuntime(deps);
    if (runtime === null) {
      return internalErrorResponse();
    }

    const authenticated = authenticateSessionCookie(
      runtime,
      request,
      sessionId,
      "session",
    );
    if (!authenticated.ok) {
      return authFailureResponse(runtime, authenticated);
    }

    try {
      const result = await runtime.authority.snapshot(
        sessionId,
        authenticated.parsed.value,
      );
      return successResponse(result);
    } catch (error) {
      return failureResponseFromError(error);
    }
  };
}

/** Builds the `POST /api/sessions/{id}/relay` handler. */
export function createSessionRelayHandler(
  deps: SessionHandlerDependencies,
): SessionRelayPostHandler {
  return async (request: Request, sessionId: string): Promise<Response> => {
    const runtime = resolveRuntime(deps);
    if (runtime === null) {
      return internalErrorResponse();
    }

    const authenticated = authenticateSessionCookie(
      runtime,
      request,
      sessionId,
      "session",
    );
    if (!authenticated.ok) {
      return authFailureResponse(runtime, authenticated);
    }

    const body = await readJsonBody(request, MAX_RELAY_BODY_BYTES);
    if (!body.ok || !isPlainObject(body.value)) {
      return malformedBodyResponse();
    }

    const envelope = body.value;
    const authorizationGeneration =
      envelope.authorizationGeneration as AuthorizationGeneration;

    try {
      const accepted = await runtime.withSessionAuthentication(sessionId, () =>
        runtime.relayGateway.accept(
          sessionId,
          authorizationGeneration,
          envelope as unknown as RelayEnvelope,
        ),
      );
      return successResponse(accepted);
    } catch (error) {
      return failureResponseFromError(error);
    }
  };
}

/** All five route handlers composed over one injected runtime resolver. */
export interface SessionRouteHandlers {
  readonly createSession: CreateSessionPostHandler;
  readonly command: SessionCommandPostHandler;
  readonly recovery: SessionRecoveryGetHandler;
  readonly snapshot: SessionSnapshotGetHandler;
  readonly relay: SessionRelayPostHandler;
}

/** Convenience composition of all five handlers for one dependency resolver. */
export function createSessionRouteHandlers(
  deps: SessionHandlerDependencies,
): SessionRouteHandlers {
  return {
    createSession: createCreateSessionHandler(deps),
    command: createSessionCommandHandler(deps),
    recovery: createSessionRecoveryHandler(deps),
    snapshot: createSessionSnapshotHandler(deps),
    relay: createSessionRelayHandler(deps),
  };
}
