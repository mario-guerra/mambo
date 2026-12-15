/**
 * A committed, finite, deterministic model of the Provider Verification
 * Gate (MAMBO-69249-02 "Formal verification and suite wiring"). It is a
 * deliberately small boolean-flag refinement of the architecture's
 * committed `RehearsalProviderGate` TLA+ module (embedded in
 * `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md`'s
 * design-manifest JSON, "Provider Verification Gate" component): every
 * dimension that module reasons about (signature, organization/project/
 * model/contract binding, contract support, privacy condition,
 * revocation, future-issuance skew, staleness, expiry, and remaining
 * freshness) is represented here as one boolean flag, plus an additional
 * `timestampValid` flag this product's real `verify.ts` layer adds (the
 * TLA+ module deliberately abstracts timestamp *parsing* away, reasoning
 * only over already-valid naturals — the same kind of deliberate
 * abstraction `specs/tla/REFINEMENT.md` documents for `GateD.tla`).
 *
 * Plain ESM/CommonJS-free JavaScript (no TypeScript, no build step, no
 * new dependency): `scripts/run-formal-model.mjs` runs it directly with
 * `node`, and `tests/formalModel.test.ts` imports the same module, so
 * there is exactly one implementation, never a duplicate.
 */

/** Every boolean dimension of the gate state, in a fixed, documented order. */
export const FLAGS = Object.freeze([
  "timestampValid",
  "signatureValid",
  "bindingsMatch",
  "privacyMatch",
  "contractSupported",
  "notRevoked",
  "withinFutureSkew",
  "notStale",
  "notExpired",
  "withinCredentialLifetime",
  "sufficientRemainingFreshness",
]);

/** The fully-valid baseline state: every flag true, `permitted` not yet computed (false until `Check`). */
function validBaselineState() {
  const state = { permitted: false };
  for (const flag of FLAGS) {
    state[flag] = true;
  }
  return state;
}

/** `Fresh`: the TLA+ module's `Fresh` operator, mirrored flag-for-flag. */
export function isFresh(state) {
  return FLAGS.every((flag) => state[flag] === true);
}

function withFlag(state, flag, value, options) {
  const next = { ...state, [flag]: value };
  // Every real state-changing action resets `permitted` to false — the
  // caller must re-run `Check` to observe a decision. `options.skipReset`
  // is the deliberate mutation seam the negative self-test uses to prove
  // the checker catches a regression that forgets this reset.
  if (!options || !options.skipReset) {
    next.permitted = false;
  }
  return next;
}

/**
 * The declared gate actions this model commits to exercising
 * (MAMBO-69249-02 Technical "Model valid, invalid, stale, revoked,
 * future-issued, binding-mismatched, privacy-mismatched,
 * unsupported-contract, invalid-timestamp, and insufficient-freshness
 * actions or transitions"), plus `Expired` and `ExcessiveCredentialLifetime`
 * so every condition named in the required invariant ("strict expiry",
 * "acceptable credential lifetime") is independently reachable and
 * covered too, plus the `Revoked`/`Refresh`-style lifecycle actions
 * `Revoke` and `Restore` and the `Check` action that recomputes
 * `permitted` from `Fresh`.
 *
 * Each entry is `(state, options) => nextState`, a pure function over
 * the finite boolean state above.
 */
export const ACTIONS = Object.freeze({
  Valid: (state, options) => withFlag({ ...validBaselineState(), permitted: state.permitted }, "timestampValid", true, options),
  Restore: (state, options) => withFlag({ ...validBaselineState(), permitted: state.permitted }, "timestampValid", true, options),
  InvalidTimestamp: (state, options) => withFlag(state, "timestampValid", false, options),
  Invalid: (state, options) => withFlag(state, "signatureValid", false, options),
  BindingMismatched: (state, options) => withFlag(state, "bindingsMatch", false, options),
  PrivacyMismatched: (state, options) => withFlag(state, "privacyMatch", false, options),
  UnsupportedContract: (state, options) => withFlag(state, "contractSupported", false, options),
  Revoked: (state, options) => withFlag(state, "notRevoked", false, options),
  FutureIssued: (state, options) => withFlag(state, "withinFutureSkew", false, options),
  Stale: (state, options) => withFlag(state, "notStale", false, options),
  Expired: (state, options) => withFlag(state, "notExpired", false, options),
  ExcessiveCredentialLifetime: (state, options) => withFlag(state, "withinCredentialLifetime", false, options),
  InsufficientFreshness: (state, options) => withFlag(state, "sufficientRemainingFreshness", false, options),
  Revoke: (state, options) => withFlag(state, "notRevoked", false, options),
  Check: (state) => ({ ...state, permitted: isFresh(state) }),
});

/**
 * The declared-gate-action coverage set the ticket requires zero-coverage
 * accounting over (MAMBO-69249-02 Technical "Add action-coverage
 * accounting that fails when any declared gate action has zero
 * coverage"). Every action the model declares in `ACTIONS` — including
 * `Restore` and `Revoke` (aliases kept for TLA-naming fidelity),
 * `Expired`/`ExcessiveCredentialLifetime` (independently reachable
 * conditions the required invariant names), and `Check` (the action that
 * recomputes `permitted`) — is itself a "declared gate action": a model
 * action the runner never exercises is exactly the uncovered-action
 * defect this accounting exists to catch, so none of them is carved out
 * of the coverage-failure gate.
 */
export const DECLARED_GATE_ACTIONS = Object.freeze(Object.keys(ACTIONS));

/** `CaptureRequiresFreshVerification == permitted => Fresh`, mirrored verbatim. */
export function invariantHolds(state, options) {
  if (options && options.mutateInvariant) {
    // The negative self-test's deliberate mutation: always report the
    // invariant as holding, so the checker's own ability to detect a
    // genuine violation elsewhere is what the self-test proves.
    return true;
  }
  if (!state.permitted) {
    return true;
  }
  return isFresh(state);
}

function stateKey(state) {
  return FLAGS.map((flag) => (state[flag] ? "1" : "0")).join("") + (state.permitted ? "1" : "0");
}

/**
 * Explores every state reachable from the valid baseline by applying
 * every action in `ACTIONS` (or, when `options.actions` is supplied, only
 * that subset — the coverage-failure self-test's seam), breadth-first,
 * to a closed fixpoint over the finite (2^12-state) universe. Returns the
 * reachable-state count, per-action application counts (coverage), and
 * every invariant violation found (empty when the invariant holds
 * everywhere reachable).
 */
export function runProviderGateModel(options = {}) {
  const enabledActionNames = options.actions ?? Object.keys(ACTIONS);
  const mutateOptions = { skipReset: options.skipPermittedReset === true };

  const initial = { ...validBaselineState(), permitted: false };
  const visited = new Map([[stateKey(initial), initial]]);
  const queue = [initial];
  const actionCoverage = Object.fromEntries(Object.keys(ACTIONS).map((name) => [name, 0]));
  const violations = [];

  function checkInvariant(state) {
    if (!invariantHolds(state, { mutateInvariant: options.mutateInvariant === true })) {
      violations.push({ state: { ...state } });
    }
  }

  checkInvariant(initial);

  while (queue.length > 0) {
    const current = queue.shift();
    for (const name of enabledActionNames) {
      const action = ACTIONS[name];
      if (!action) {
        continue;
      }
      const transitionOptions = name === options.mutatedAction ? mutateOptions : undefined;
      const next = action(current, transitionOptions);
      actionCoverage[name] += 1;
      checkInvariant(next);
      const key = stateKey(next);
      if (!visited.has(key)) {
        visited.set(key, next);
        queue.push(next);
      }
    }
  }

  const uncoveredDeclaredActions = DECLARED_GATE_ACTIONS.filter(
    (name) => (actionCoverage[name] ?? 0) === 0,
  );

  const reachedPermittedState = Array.from(visited.values()).some((state) => state.permitted === true);

  return {
    reachableStateCount: visited.size,
    actionCoverage,
    uncoveredDeclaredActions,
    violations,
    invariantHolds: violations.length === 0,
    actionCoverageHolds: uncoveredDeclaredActions.length === 0,
    reachedPermittedState,
  };
}
