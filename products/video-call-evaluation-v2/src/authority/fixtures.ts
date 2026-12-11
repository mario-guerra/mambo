import type { Clock } from "./clock";
import { systemClock } from "./clock";
import type { RandomSource } from "./randomSource";
import { systemRandomSource } from "./randomSource";
import { getAuthorityState } from "./state";
import type { CapabilityRecordInternal } from "./state";
import { assertValidGenerated, capabilityTokenSchema, expiresAtMsSchema, sessionIdSchema, type CapabilityAction, type CapabilityToken, type DenialReason, type SessionId } from "./schemas";

/**
 * Test/probe-only synthetic capability seam (MAMBO-7528-02-01 "Permit
 * clearly marked synthetic capability inputs only through test/probe
 * fixture seams"). This module is never imported by `instrumentation.ts`,
 * any route, or any other production entry point in this product --
 * offline tests and a future scripted authority probe are its only
 * callers. As defense in depth beyond that import discipline, every
 * fixture call also fails closed outside a non-production `NODE_ENV`, and
 * every synthetic token is prefixed `fixture:` so it can never be mistaken
 * for (or collide with) a production-minted token (production tokens are
 * raw, unprefixed base64url and never contain a `:`).
 *
 * Unlike `issueCapability`, this seam deliberately bypasses the normal
 * lifecycle-gating and fallback-eligibility preconditions so tests can set
 * up arbitrary preconditions directly (an expired capability, a capability
 * bound to one session but presented against another, an
 * already-consumed capability, …) without re-deriving them through a full
 * real flow. Fixture values are never asserted against their literal
 * string contents anywhere in this product's committed tests, snapshots,
 * reports, or logs -- only their *behavior* (authorized/denied) is
 * asserted.
 */
export interface FixtureCapabilityInput {
  sessionId: SessionId;
  action: CapabilityAction;
  expiresAtMs?: number;
  consumed?: boolean;
}

export type InstallFixtureCapabilityResult = { ok: true; token: CapabilityToken } | { ok: false; reason: DenialReason };

export function installFixtureCapability(
  input: FixtureCapabilityInput,
  opts?: { clock?: Clock; random?: RandomSource },
): InstallFixtureCapabilityResult {
  if (process.env.NODE_ENV === "production") {
    throw new Error("the fixture capability seam is unavailable outside test/probe environments");
  }
  const state = getAuthorityState();
  if (!state) return { ok: false, reason: "singleton-unavailable" };
  const sessionParsed = sessionIdSchema.safeParse(input.sessionId);
  if (!sessionParsed.success) return { ok: false, reason: "unknown-session" };
  const session = state.sessions.get(sessionParsed.data);
  if (!session) return { ok: false, reason: "unknown-session" };

  const clock = opts?.clock ?? systemClock;
  const random = opts?.random ?? systemRandomSource;
  const now = clock.nowMs();
  const token: CapabilityToken = assertValidGenerated(
    capabilityTokenSchema,
    `fixture:${random.capabilityToken()}`,
    "generated synthetic fixture capability token",
  );
  const expiresAtMs = assertValidGenerated(expiresAtMsSchema, input.expiresAtMs ?? now + 60_000, "fixture capability expiry");
  const record: CapabilityRecordInternal = {
    token,
    sessionId: session.sessionId,
    action: input.action,
    issuedAtMs: now,
    expiresAtMs,
    consumed: input.consumed ?? false,
    source: "fixture",
  };
  state.capabilitiesByToken.set(token, record);
  session.capabilitiesByToken.set(token, record);
  const indexSet = session.capabilityIndexByAction.get(input.action) ?? new Set<CapabilityToken>();
  indexSet.add(token);
  session.capabilityIndexByAction.set(input.action, indexSet);

  return { ok: true, token };
}
