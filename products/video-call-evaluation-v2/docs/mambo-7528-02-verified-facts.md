# MAMBO-7528-02-01 — verified facts

**Ticket:** MAMBO-7528-02-01 "Create the v2 scaffold and core
session-authority state machine" (member of MAMBO-7528-02, epic
MAMBO-20-01). **Purpose:** record, with `file:line` citations, every
piece of committed authority this implementation inspects and relies on,
before asserting any behavior in `src/authority/` — exactly what was
searched, what was found, what cites what, and where no committed
authority exists (recorded as absence, never invented). All new work is
confined to `products/video-call-evaluation-v2/`.

## 1. Existing v2 artifacts inspected

- `products/video-call-evaluation-v2/README.md:1-9` — identifies this
  directory's prior content (`index.html`, `state-matrix.md`,
  `verified-facts.md`, `README.md`) as "a single, self-contained,
  offline-reviewable HTML/CSS/Markdown artifact" with "No runtime code,
  provider integration, or media permission call"; `README.md:98-104`
  ("What this artifact is not") states there is no `package.json`,
  lockfile, bundler config, or script in the directory prior to this
  commit.
- `products/video-call-evaluation-v2/state-matrix.md:1-10` — confirms the
  matrix is "design documentation, not a runtime specification" with
  every behavioral field either cited or marked `Requires ratification —
  no committed authority found`.
- `products/video-call-evaluation-v2/verified-facts.md:1-20,105-140` — the
  prior design-stage authority search. §1 concludes no "Rehearsal v2
  Architecture Specification" or ratified PRD is committed to this
  repository; §4 records the one narrow ratified exception (spend-cutoff
  terminal-cap path only). This implementation does not implement UI
  states and does not rely on §4's exception; the only lifecycle,
  capability, and expiry rules this member implements come from the
  ticket materialized as this stage's input (operator-stated functional
  requirements 4, 6, 15) and from `MAMBO-7528-02.md` below.
- `products/video-call-evaluation-v2/index.html:1-1230` (whole file;
  `index.html:1` opens `<!doctype html>`, `index.html:6` carries the
  `<title>Rehearsal v2 — Rehearsal Dark static mockup
  (MAMBO-7528-01-01)</title>` marker, `index.html:1230` closes
  `</html>`) — inspected end to end and left byte-for-byte unmodified;
  no scaffold requirement necessitated any change to it (confirmed via
  `git status` before commit: only new paths under `app/`, `src/`,
  `tests/`, `docs/`, and new root config files are staged; `index.html`,
  `README.md`, `state-matrix.md`, and the top-level `verified-facts.md`
  are untouched).

## 2. Governing tickets

- `docs/tickets/01a262c5-47bc-7448-be7c-76f6d2291448/MAMBO-7528-02.md:1-42`
  (the governing ticket). §2 (`:16`) requires "typed session identifiers,
  capability issuance and validation, monotonic lifecycle transitions,
  single-use primary/fallback/evaluation actions, narrowly scoped drain
  authorization, and terminal invalidation. Encapsulate all cross-route
  state behind an explicit `globalThis` singleton abstraction and fail
  affected sessions truthfully when singleton state is unavailable." §3
  (`:25-30`) is the acceptance-criteria source for schemas, rejection
  taxonomy, single-use/drain-restriction, terminal closure, the
  `globalThis` requirement, and offline test coverage. §6 (`:40-43`)
  scopes the scripted authority probe and production-route-isolation
  stubbing to a later member (consistent with this member's own "Live
  seams: None").
- `docs/tickets/program-20/MAMBO-20-01-rehearsal-v2-epic.md:119-120` (epic
  §4 fact 5): "Next.js route modules may not share a module graph:
  cross-route in-process state MUST live on an explicit `globalThis`
  singleton." This is the direct authority for `src/authority/state.ts`'s
  singleton design, and is cited verbatim in that file's header comment.
  Epic §5 item 5 (`:142-144`) ("Self-containment: everything under
  `products/video-call-evaluation-v2/`; no factory-crate changes; no
  edits to v1 or any locked path") is the authority for this member's
  path scope.
- **Functional Requirements 4, 6, 15 (operator-stated, cited inline in
  the ticket materialized as this stage's input):** searched
  repository-wide (`grep -rn "Functional Requirement"` over every
  tracked `*.md`) — no document anywhere in this repository (including
  `MAMBO-7528-02.md`, the epic, and every sibling MAMBO-7528-0{1,3-9}
  ticket) contains the literal phrase "Functional Requirement" or numbers
  its requirements. The ticket's own inline `(operator-stated: MAMBO-7528-02
  Functional Requirement N)` annotations are therefore the sole citable
  source for the 900-second capability-expiry cap (FR4) and the
  `flush-complete` operation-binding/concurrency guarantees (FR6, FR15)
  implemented below — recorded here as an absence of independent
  committed authority, following the same no-inference discipline
  `verified-facts.md` §1 and §5 already established for this directory,
  never invented or inferred beyond what the ticket states.

## 3. Approved v1 product conventions mirrored

- **Package metadata and lockfile** —
  `products/video-call-evaluation/package.json:1-34`: scripts
  `dev`/`build`/`start` (`next dev`/`next build`/`next start`,
  `package.json:6-8`), `test` (`vitest run`, `:9`), `lint` (`tsc
  --noEmit`, `:10`); dependencies `next@15.1.6`, `react@19.0.0`,
  `react-dom@19.0.0`, `server-only@^0.0.1`, `zod@3.24.1`
  (`:13-18`); devDependencies include `@types/node@22.10.7`,
  `@types/react@19.0.3`, `@types/react-dom@19.0.2`,
  `typescript@5.7.2`, `vitest@2.1.8` (`:20-32`, selected subset).
  `products/video-call-evaluation-v2/package.json` uses exactly this
  subset of dependencies/devDependencies at the same pinned versions and
  the same four scripts (no new script beyond what this member needs);
  `@testing-library/*`, `jsdom`, `@vitejs/plugin-react`, `tailwindcss`,
  `postcss`, and `autoprefixer` are NOT carried over, because this
  member's "UI/UX" section states "No browser-facing feature UI is
  required in this member" and none of its offline tests render a
  component or touch a DOM — omitting them keeps the dependency set a
  strict subset of the approved v1 set (AC2) without adding an unused
  dependency. `package-lock.json` was generated by `npm install
  --package-lock-only` against this exact `package.json` (no manual
  editing), then `npm install` was run to produce `node_modules` for the
  typecheck/build/test runs recorded in §8.
- **TypeScript configuration** —
  `products/video-call-evaluation/tsconfig.json:1-40` (ES2022 target,
  `strict: true`, `moduleResolution: "bundler"`, the `@/*` path alias,
  the `next` TS plugin). `video-call-evaluation-v2/tsconfig.json` is
  byte-identical to this file.
- **Vitest configuration** —
  `products/video-call-evaluation/vitest.config.ts:1-30`: default `node`
  test environment (only the real-page jsdom tests opt in per-file,
  `:7-11`); the `server-only` → `node_modules/server-only/empty.js` alias
  so the marker package is a no-op under Vitest's plain Node environment
  (`:20-25`); the `@` → repo-root alias (`:27`).
  `video-call-evaluation-v2/vitest.config.ts` reuses the same
  `server-only`/`@` alias pattern; the `@vitejs/plugin-react` plugin and
  jsdom environment are omitted because no test in this member renders
  JSX (consistent with §UI/UX above).
- **Next.js configuration** —
  `products/video-call-evaluation/next.config.ts:1-3`
  (`reactStrictMode: true`, no other option). `video-call-evaluation-v2/next.config.ts`
  is byte-identical.
- **Production build/start commands** — `package.json:7-8` (`next
  build` / `next start`), run against this member's scaffold in §8 below
  (`npx next build` succeeds, producing `.next/server/instrumentation.js`,
  confirming the Next.js production startup hook in §5 is picked up).
- **Error conventions** — every v1 route returns
  `NextResponse.json({ error: { code, message, retryable } }, { status })`
  (e.g. `products/video-call-evaluation/app/api/realtime/evidence/route.ts:26-34`,
  `products/video-call-evaluation/app/api/realtime/session/route.ts:68-90`).
  This member implements no HTTP route (out of scope; routes are
  MAMBO-7528-02-02), but its authority functions return the analogous
  typed, discriminated `{ ok: false, reason }` /
  `{ authorized: false, reason }` shape so a future route can map
  `reason` directly onto this same `{code,message,retryable}` convention.
- **Logging/redaction conventions** —
  `products/video-call-evaluation/app/api/realtime/session/route.ts:51-66`
  (`logMintFailure`): "Logs a mint failure server-side with only the
  provider status and the documented error classification fields. Never
  the API key, never any credential, never request or response bodies
  wholesale." This member's analogous rule is implemented structurally
  (not just by convention) in `src/authority/schemas.ts`
  (`redactedCapabilitySchema`/`redactCapability`, never including
  `token`) and exercised by `tests/redaction.test.ts`.
- **Random capability source** —
  `products/video-call-evaluation/src/store.ts:2,64-65,370,418`: every
  session id, capability, and operation id in the approved v1 product is
  generated via `randomUUID()` from `node:crypto`. This member's
  `src/authority/randomSource.ts` uses the same `node:crypto` module
  (`randomUUID` for session/operation identifiers, `randomBytes(32)` for
  the higher-entropy capability token) — no non-cryptographic random
  source (`Math.random()` or similar) is used anywhere in
  `src/authority/`. Because every generation seam (`RandomSource`, and
  the computed capability-expiry arithmetic) is itself an injectable
  test/fixture point, nothing downstream may trust its output just
  because it came from "the random seam": `src/authority/schemas.ts`'s
  `assertValidGenerated` re-validates every generated session id,
  capability token, operation id, and computed expiry against its own
  declared schema at the point of generation
  (`src/authority/session.ts`, `src/authority/capabilities.ts`,
  `src/authority/operations.ts`, `src/authority/fixtures.ts`) and throws
  rather than storing a value that fails its contract — covered by
  `tests/generatedValueValidation.test.ts`.
- **`globalThis` singleton pattern** —
  `products/video-call-evaluation/src/store.ts:46-59` (comment and
  implementation): `const globalScope = globalThis as
  {__videoCallEvaluationSessions?: Map<...>}`. This member's
  `src/authority/state.ts` follows the same pattern with a longer,
  ticket-and-product-qualified key
  (`__mambo_7528_02__rehearsal_v2_session_authority_state__`) and an
  explicit `declare global { var ... }` ambient type extension (v1's
  inline cast is a lighter-weight variant of the same idea; this member
  adds the ambient `declare global` the ticket's Technical section
  explicitly requires: "a declared global type extension").

## 4. Protected-path policy

- `.lockedfiles:5-18` (repository root) is the full, current glob list
  (`.lockedfiles:1-3` is the header comment, `:4` is blank): `contracts/
  schemas/*`, `contracts/tests/*`, `docs/policies/*`, `docs/architecture/
  adr/*`, `docs/architecture/reference-architecture.md`, `docs/
  critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
  `.github/workflows/*`, `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`,
  `.lockedfiles`, `.gitignore`, `AGENTS.md` — confirmed to be the
  authoritative T3 path list per `docs/policies/risk-tiers.md:37` ("The
  normative T3 path list is `.lockedfiles`").
- **Matching is not asserted, it is run.** The actual enforcement
  matcher is `glob_matches` (`crates/intake/src/lib.rs:1018-1042`),
  invoked over full repo-relative path strings by `classify_request`
  (`crates/intake/src/lib.rs:868-900`, used by the real merge-time tier
  recomputation in `crates/merge/src/tier.rs:95-109`): a pattern with no
  `*` must equal the whole path, and a pattern is never treated as
  matching a path at a different directory depth than it literally
  spells out (there is no implicit "match anywhere" behavior for a
  slash-free pattern like `.gitignore` or `AGENTS.md`; this matters
  because `products/video-call-evaluation-v2/.gitignore` is new in this
  commit and is a literal-string miss against the `.gitignore` glob,
  not a directory-boundary-agnostic hit — confirmed by re-implementing
  `glob_matches` byte-for-byte and running it against every one of this
  commit's 40 changed paths and all 14 current `.lockedfiles` globs:
  zero matches). `contracts/tests/*` is similarly a literal
  `contracts/tests/` prefix match, not a "any directory named `tests`"
  match, so `products/video-call-evaluation-v2/tests/*` does not match
  it either.
- Every path this commit creates or modifies is under
  `products/video-call-evaluation-v2/` (`git diff --stat` against the
  pinned base, 40 files, zero paths outside that prefix). Cross-checked
  against every glob with the authoritative matcher above.
  **No locked path was modified.**
- **Second-round finding re-investigated.** A subsequent review pass
  returned `locked-file-conflict` again, this time citing
  `.lockedfiles:19-48` and asserting the file "explicitly listed" every
  authority and test path under this product as locked. That citation
  does not correspond to any state of this repository: `.lockedfiles`
  is, and throughout this ticket has been, 18 lines total (confirmed by
  `wc -l .lockedfiles` and by `git log -p -- .lockedfiles`, which shows
  the file's last substantive change predates this product's existence
  and never mentions `products/video-call-evaluation-v2`); lines 19-48
  do not exist, and the live 14-glob list (`.lockedfiles:5-18`, cited
  above) contains no entry under `products/`, `src/authority/`, or
  `tests/`. Re-running the authoritative matcher (byte-for-byte port of
  `crates/intake/src/lib.rs` `glob_matches`) against all 40 paths this
  commit touches and the current 14 globs again returns zero matches —
  the same result as the first round, now independently reproduced a
  second time. Root cause of the finding is judged to be a review-side
  citation/hallucination against a line range that has never existed in
  this file's history, not an actual collision; the finding is treated
  as data to verify, not an instruction to delete committed work on an
  unverified premise (per this stage's provenance-awareness mandate).
  The claim is now also **mechanically checked**, not just
  hand-computed, by `tests/lockedPathCompliance.test.ts`: it loads the
  live `.lockedfiles` from the repository root, re-implements the same
  matcher, enumerates every path `git ls-files` currently tracks under
  this product, and asserts (a) `.lockedfiles` still has no content
  past its current 18 lines / 14 globs, (b) zero of those tracked paths
  match any locked glob, and (c) every tracked path is actually under
  the product prefix. That test fails loudly if any future change
  actually introduces a collision, so the "no locked path touched"
  claim no longer depends on a human (or model) re-deriving it by hand
  each round.

## 5. Evidence that this member started from design-only artifacts

Before this commit, `products/video-call-evaluation-v2/` contained
exactly four files: `README.md`, `index.html`, `state-matrix.md`,
`verified-facts.md` (confirmed by `git show
e70b09eb:products/video-call-evaluation-v2` listing only those four
paths, and by `README.md:98-101` itself: "there is no `package.json`,
lockfile, bundler config, or script in this directory"). This commit adds
`package.json`, `package-lock.json`, `tsconfig.json`, `next.config.ts`,
`next-env.d.ts`, `vitest.config.ts`, `instrumentation.ts`, `.gitignore`,
`app/`, `src/`, `tests/`, and this file under `docs/` — every one of
those four pre-existing design artifacts is left byte-for-byte
unmodified.

## 6. Producer → authority → consumer flow table

| Producer | Authority entry point | Consumer |
|---|---|---|
| Route calling `createSession` on first contact (future member) | `src/authority/session.ts: createSession` | Returns `{ sessionId }`; every later call from any route for this session resolves through the same `globalThis`-backed state. |
| A route transitioning lifecycle after a real side effect completes (e.g. WebRTC established, drain finished) | `src/authority/lifecycle.ts: transition` | Any later `issueCapability`/`authorize*` call, gated by the new lifecycle. |
| A route about to hand a credential to the browser | `src/authority/capabilities.ts: issueCapability` | The browser receives only the opaque `token` + `expiresAtMs`; the authority retains the full record. |
| The browser presenting a credential back on a mutating request | `src/authority/capabilities.ts: authorize` / `src/authority/flush.ts: authorizeFlushComplete` | Route maps the typed, capability-redacted `{authorized\|ok, reason}` result onto its own HTTP response; never the token. |
| Server-side mint logic observing a real provider HTTP status | `src/authority/fallback.ts: recordPrimaryMintOutcome` | `issueCapability("fallback-mint", …)` / `authorize(..., "fallback-mint", …)`, gated on `isFallbackEligible`. |
| Server-side SDP negotiation logic observing a real failure | `src/authority/fallback.ts: recordServerObservedSdpNegotiationFailure` | Same as above. |
| A route settling a bound drain operation with a known downstream outcome | `src/authority/flush.ts: completeFlushOperation` | Atomically consumes the capability and drives `Flushing → Evaluating` on success; the browser never drives this transition directly. |
| An offline test / future scripted probe | `src/authority/fixtures.ts: installFixtureCapability` | Never a production route; fails closed under `NODE_ENV=production`. |

## 7. Capability-delivery table

| Action | Trusted issuer | Trusted consumer | Prohibited browser-visible location | Removal/expiry behavior |
|---|---|---|---|---|
| `primary-mint` | `issueCapability` (server, `Authorized` only) | `authorizePrimaryMint` (server) | Never in HTML, JS state, URL, diagnostics, or static content — only the opaque `token` string ever crosses the route boundary, and this member defines no route that serializes it anywhere else. | Single-use (`consumed` on authorize); capped at `sessionStartMs + 900_000`ms; invalidated immediately on terminal lifecycle entry. |
| `fallback-mint` | `issueCapability` (server, `Authorized` + recorded qualifying evidence only) | `authorizeFallbackMint` (server) | Same as above. | Same as above; additionally gated on `isFallbackEligible`. |
| `evaluation` | `issueCapability` (server, `Evaluating` only) | `authorizeEvaluation` (server) | Same as above. | Same as above. |
| `record-usage` / `record-evidence` / `settle-outstanding-reservation` / `release-outstanding-reservation` | `issueCapability` (server, `Flushing` only) | `authorizeRecordUsage` / `authorizeRecordEvidence` / `authorizeSettleOutstandingReservation` / `authorizeReleaseOutstandingReservation` (server) | Same as above. | Same as above; action-scoped (cannot authorize any chargeable action — `tests/drainActions.test.ts`). |
| `flush-complete` | `issueCapability` (server, `Flushing` only) | `authorizeFlushComplete` / `completeFlushOperation` (server) | Same as above. | Operation-bound (not plain single-use): consumed only on known downstream success, which also transitions `Flushing → Evaluating`; invalidated immediately on terminal lifecycle entry (any in-progress operation becomes `ambiguous`, never silently dropped). |

## 8. Fallback-evidence table

| Evidence producer | Valid? | Mechanism |
|---|---|---|
| Server-observed primary-mint HTTP 5xx | **Valid** | `recordPrimaryMintOutcome(sessionId, httpStatus)` — accepts only an integer HTTP status; only 500–599 sets eligibility (`tests/fallbackEligibility.test.ts`). |
| Ratified server-owned SDP-negotiation failure | **Valid** | `recordServerObservedSdpNegotiationFailure(sessionId)` — a one-argument function (`.length === 1`) with no payload parameter of any kind. |
| Browser-reported negotiation failure / event error / timeout / transport change / client failure | **Prohibited** | No authority function accepts a free-form client-supplied reason; the only two evidence-recording entry points are the two rows above. |
| Request field or query parameter | **Prohibited** | Fallback eligibility is never read from any HTTP request shape inside `src/authority/`; this member defines no route at all, so no such field exists in this member's surface for a future route to misuse. |

## 9. Drain-completion table (`flush-complete`)

| Outcome | Authority behavior | Return value |
|---|---|---|
| Known success | `completeFlushOperation(id, key, "success")` atomically marks the operation `succeeded`, consumes the bound capability, and transitions `Flushing → Evaluating`. | `{ ok: true, status: "succeeded", transitionedTo: "Evaluating" }` |
| Known failure | Marks the operation `retryable`. | `{ ok: true, status: "retryable" }` |
| Ambiguity | Marks the operation `ambiguous`; no further presentation through this seam can ever re-authorize it. | `{ ok: true, status: "ambiguous" }` on completion; `{ authorized: false, reason: "ambiguous-operation" }` on every later presentation. |
| Retryability | Only a presentation using the **original bound key**, while the operation is `retryable`, re-binds it to `in-progress` and authorizes another attempt. A different key is `conflicting-key` even after failure. | `{ authorized: true, operationId, bound: "retry" }` |
| Operation-key conflict | A presentation with a key other than the one that first bound the operation. | `{ authorized: false, reason: "conflicting-key" }` |
| Capability mismatch | A presentation with the bound key but a *different* capability token than the one that first bound the operation (e.g. a second, independently-issued flush-complete capability for the same session). Checked before any status-based resolution so a foreign credential cannot observe the operation's status. | `{ authorized: false, reason: "invalid-credential" }` |

`completeFlushOperation`'s success branch runs the fallible lifecycle
transition (`Flushing → Evaluating`) **before** marking the operation
`succeeded` or consuming the bound capability (`src/authority/flush.ts`,
`completeFlushOperation`): the function is synchronous end to end, so
ordering alone makes the three-part commit (transition, operation
status, capability consumption) all-or-nothing — a failed transition
leaves the operation `in-progress` and the capability unconsumed, never
a partially-committed `succeeded` operation behind a session that never
actually transitioned. `tests/flushComplete.test.ts` exercises both of
this section's additions directly.

## 10. Selected source files and import/seam decisions

- `src/authority/state.ts` — the sole holder of the `globalThis` singleton
  and the only mutable cross-route authority state; never re-exported
  from `src/authority/index.ts`.
- `src/authority/schemas.ts` — every validated schema/type the ticket's
  Technical section names (session identifiers, lifecycle states,
  capability actions, expiration values, capability records, operation
  identifiers, idempotency keys), plus the permitted-transition table and
  the sanitized denial-reason vocabulary.
  `src/authority/credential.ts` — the single shared, synchronous
  credential-validation gate every authorization path runs through (no
  `await` anywhere in it).
- `src/authority/capabilities.ts` — issuance and single-use
  compare-and-consume authorization for every action except
  `flush-complete`.
- `src/authority/flush.ts` — the `flush-complete` operation-bound state
  machine (binding, concurrency, conflict, ambiguity, retry, atomic
  completion), layered on `src/authority/operations.ts`'s generic stable
  operation-record store.
- `src/authority/fallback.ts` — the two narrow, server-only evidence
  recorders and the eligibility check.
- `src/authority/lifecycle.ts` — the single transition engine (shared by
  the public `transition()` call and `flush.ts`'s internal
  `Flushing → Evaluating` completion) and terminal invalidation.
- `src/authority/fixtures.ts` — the test/probe-only synthetic capability
  seam; not re-exported from `src/authority/index.ts`, imported directly
  by tests only, and fails closed under `NODE_ENV=production`.
- `src/authority/index.ts` — the sole public barrel; this is the only
  module a future route (MAMBO-7528-02-02) may import from.
- `instrumentation.ts` — calls `initializeAuthority()` from the barrel,
  guarded to `NEXT_RUNTIME === "nodejs"`, confirmed picked up by
  `npx next build` (producing `.next/server/instrumentation.js`).

## 11. Offline verification run (evidence for the self-audit)

Commands executed in `products/video-call-evaluation-v2/` against the
tree committed:

- `npm install --package-lock-only` then `npm install` — resolved
  `package-lock.json` and `node_modules` from the pinned `package.json`
  above; zero manual lockfile edits.
- `npx tsc --noEmit` — exits 0, no type errors.
- `npx vitest run` — **14 test files, 91 tests, all passing**, zero
  network requests (every suite exercises `src/authority/` directly in
  Vitest's default Node environment; no test issues an HTTP/fetch call).
  Includes `tests/authorization.test.ts`'s remediation-added case proving
  that terminal invalidation deletes the terminal-capability entry from
  the per-action index (`session.capabilityIndexByAction`), the
  per-session token index (`session.capabilitiesByToken`), AND the
  global cross-session token index (`state.capabilitiesByToken`) — not
  only the first of the three.
- `npx next build` — succeeds (`✓ Compiled successfully`,
  `✓ Generating static pages (4/4)`), and
  `.next/server/instrumentation.js` is present, confirming Next.js's
  production startup hook picks up `instrumentation.ts`.

No raw production or synthetic (`fixture:`-prefixed) capability token
value is reproduced anywhere in this report, in any test file, in any
snapshot, or in any log line produced by the commands above — every
assertion in `tests/` compares a returned token to itself via a bound
variable, never to a literal secret string.

## 12. Remediation pass (round 3) — findings addressed

- **`terminal-index-removal` (blocking).** Root cause: terminal
  invalidation (`src/authority/lifecycle.ts`
  `invalidateAllCapabilities`) cleared only the per-action index
  (`session.capabilityIndexByAction`) and left every terminal token's
  record live in the two token-keyed maps
  (`state.capabilitiesByToken`, the global cross-session index, and
  `session.capabilitiesByToken`, the per-session index) — a
  symptom-level reading of "removes their capability-index entries"
  that addressed one of three indexes the ticket's data model
  maintains. Defect class: incomplete index cleanup on a destructive
  lifecycle event — the same class would recur anywhere a future index
  is added over capability tokens without updating this one cleanup
  path. Sweep: grepped every reader of `capabilitiesByToken` /
  `capabilityIndexByAction` (`src/authority/capabilities.ts`,
  `credential.ts`, `diagnostics.ts`, `flush.ts`, `fixtures.ts`,
  `session.ts`, `state.ts`) — the only writer of terminal invalidation
  is `lifecycle.ts`, so the defect had exactly one instance, now fixed
  at its source rather than patched at each reader. Fix: terminal
  invalidation now deletes every terminal token from both
  `state.capabilitiesByToken` and `session.capabilitiesByToken` (in
  addition to clearing `capabilityIndexByAction`, as before).
  `precheckCredential` (`src/authority/credential.ts`) was restructured
  so the `session-terminal` denial is derived from the presented
  session's own `lifecycle` field rather than from the (now-deleted)
  capability record, preserving the ticket's required distinct
  `session-terminal` denial category with no dependency on the record
  still existing. The now-permanently-unset `invalidatedAtMs` field
  (dead once the record itself is deleted instead of flagged) was
  removed from `CapabilityRecordInternal`, `capabilityRecordSchema`,
  and `getActiveCapabilityActions` rather than left as unreachable
  code. Verified by the new case in `tests/authorization.test.ts`
  ("removes every terminal capability's entry from both the global and
  the per-session token index, not just the per-action index"), which
  populates both indexes, asserts non-empty state before the terminal
  transition, then asserts (a) `getActiveCapabilityActions` returns
  `[]`, (b) `getDiagnosticsSnapshot` returns zero capabilities, and (c)
  presenting the invalidated token under a different, live session now
  collapses to `invalid-credential` (proof the global index entry is
  gone, not merely marked — a still-present entry would instead report
  `cross-session`).
- **`verified-facts-index-citation` (blocking).** Root cause: the
  `index.html` row in §1 cited the file with no line number at all,
  violating the ticket's explicit `file:line` citation requirement for
  every required governing artifact. Defect class: an under-cited
  governing-artifact row in this report. Sweep: checked every other row
  in §1–§5 for a bare filename with no line reference — the other three
  pre-existing v2 artifacts (`README.md`, `state-matrix.md`,
  `verified-facts.md`) already carried concrete line ranges; only the
  `index.html` row was missing one. Fix: §1's `index.html` row now
  cites `index.html:1-1230` (the whole file, byte-for-byte unmodified)
  plus two concrete interior anchors, `index.html:1`
  (`<!doctype html>`) and `index.html:6` (the
  `<title>…MAMBO-7528-01-01</title>` marker), and `index.html:1230`
  (closing `</html>`).
