# Verified facts — MAMBO-69249-02 fail-closed provider verification and readiness contract

**Ticket:** MAMBO-69249-02-01 (member ticket `MAMBO-69249-02`, epic
`MAMBO-E-02-rehearsal-v3`, program `01a272c9-1aaa-7d78-a58d-8a4c3962b161`).

**Date of verification:** 2026-12-14. All repository inspection, command
execution, and vector generation recorded below was performed on this
date, from the repository checkout at this commit's parent.

This document is searched-and-recorded fact only, following the same
no-inference discipline established by
`products/video-call-evaluation-v3/docs/verified-facts.md` (the prior
member's facts report) and
`products/video-call-evaluation-v2/docs/mambo-7528-02-verified-facts.md`.

## 1. Repository grounding (ticket "Technical" steps 1–6)

### 1.1 Existing v3 artifacts inspected before editing

- `products/video-call-evaluation-v3/package.json` — scripts
  `dev`/`build`/`start`/`test`/`lint`; dependencies `next@16.5.1`,
  `react@19.0.0`, `react-dom@19.0.0`; **no `zod` or any other schema/
  validation library** (unlike `video-call-evaluation-v2`, which depends
  on `zod@3.24.1`). The ticket's "Permitted new dependencies" section in
  `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-02.md:36-38`
  states "No new runtime dependency," so every validation primitive this
  member adds (strict timestamp parsing, JCS canonicalization, base64url
  decoding, capture-policy validation) is hand-written against only
  Node's own built-ins — never a new npm dependency. `package.json` is
  unchanged by this commit except the `test` script (§4 below).
- `products/video-call-evaluation-v3/src/readiness/{types,clock,readiness,index}.ts`
  (the MAMBO-69249-01 baseline): `types.ts` declared the shared
  `VerificationReason`/`ReadinessStatus`/`ApiResponse<T>` contract (then:
  `missing_attestation` was the only producible reason);
  `readiness.ts:18` (then `export function blockedReadiness`) was a fixed fail-closed factory
  with no verification logic; `clock.ts` already established the
  `Clock`/`systemClock`/`createFixedClock` injected-clock seam this
  member reuses unchanged for `serverNow`.
- `products/video-call-evaluation-v3/app/api/readiness/route.ts` (prior
  version): `GET()` with no parameters, calling `readinessEnvelope()` with
  no arguments — already a thin adapter with no request-derived input,
  confirmed unchanged in that property by this commit (now `GET(_request:
  Request)`, the parameter structurally present but never read; see
  `app/api/readiness/route.ts:21-23`).
- `app/components/ReadinessNotice.tsx` and `app/page.tsx` (prior
  versions): rendered the fixed `missing_attestation` reason via a
  `REASON_COPY` lookup keyed by `string`, computing `isBlocked` from
  `readiness.state === "blocked"` (already reading the canonical `state`
  field, not re-deriving it) — updated in this commit to read
  `readiness.capturePermitted` as the eligibility signal (per MAMBO-69249-02
  Technical "Use `data.capturePermitted` as the sole eligibility signal")
  and to key `REASON_COPY` by the full `VerificationReason` union (adding
  every new reason code), in `app/components/ReadinessNotice.tsx:3-17,30`.
- `products/video-call-evaluation-v3/tests/{readiness,readinessRoute}.test.ts`,
  `tests/homePageRender.test.tsx` (prior versions): asserted the fixed
  `missing_attestation` baseline; updated in this commit (see §5 "Changed-
  file inventory") to assert the new `live_provider_facts_absent` default
  and the full reason/boundary/consumer-migration coverage the ticket
  requires.
- `products/video-call-evaluation-v3/docs/verified-facts.md` (the prior
  member's facts report, §5 "Capability classification"): states
  verbatim, "No code path in this commit can ever produce `supported:
  true`, `fresh: true`, or `capturePermitted: true`... those enum members
  and the `state: "ready"` branch of `ReadinessStatus` are declared only
  as the architecture's shared contract shape for future members to
  populate." This member is that "future member": it is the first to
  implement a code path capable of `state: "ready"`, gated entirely
  behind the always-absent production sources documented in §3 below.
- `config/test-commands.v2.toml:75-101` — already contains a complete,
  correct v3 registration (`npm ci`/`npm test`/`npm run lint`/`npm run
  build`, all at `cwd = "products/video-call-evaluation-v3"`), committed
  by a prior operator-assisted action (`git log` shows commit
  `1e51c09c`, "test-commands: register video-call-evaluation-v3
  (operator-assist)"). **Finding: no change was made to
  `config/test-commands.v2.toml` in this commit** — the registration
  already executes the full v3 build/test/lint suite, so no repair was
  necessary or performed, consistent with the ticket's "Scope boundary"
  narrowly permitting such a change only "proven necessary by repository
  inspection."
- `.lockedfiles:1-15` — read in full. No glob matches any path under
  `products/video-call-evaluation-v3/` or `config/test-commands.v2.toml`;
  no locked path was created, modified, or deleted by this change.

### 1.2 Architecture authority for the verification domain

- `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/spec.md:225-227` —
  the exact `ProviderAttestation`/`DeployedProviderConfig` field shapes
  and the `verifyProvider(attestation, deployedConfig,
  selectedMaxDurationSeconds, settlementGraceSeconds, serverNow)` function
  signature this member's `verifyReadiness` (`src/readiness/verify.ts:90`)
  implements (parameterized as one `VerificationInput` object rather than
  five positional arguments, per this repository's existing `src/
  authority/*` convention in `video-call-evaluation-v2`).
- `spec.md:643` (the embedded `design-manifest.v1` JSON) — the committed
  `RehearsalProviderGate` TLA+ module for the "Provider Verification
  Gate" component: variables `signature, organizationBinding,
  projectBinding, modelBinding, contractBinding, contractSupported,
  attestationPrivacyCondition, deployedPrivacyCondition, issued, now,
  expires, revoked, selectedDuration, settlementGrace, permitted`; the
  `Fresh` operator; actions `Check, Advance, Revoke, Refresh`; invariant
  `CaptureRequiresFreshVerification == permitted => Fresh`. This is the
  architecture-ratified formal authority
  `src/formal/providerGateModel.mjs` mirrors (see §3.3).
- `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-02.md:16-38` —
  the member ticket's own "Required change"/acceptance criteria/"Permitted
  new dependencies" ("No new runtime dependency; a development-only
  formal-model runner wrapper is permitted") / "Live seams" sections,
  cited inline throughout the implementation (e.g.
  `src/readiness/verify.ts:13,15,17` cite the operator-stated NFR 5/6 and
  FR 5 numeric constants verbatim from the ticket materialized as this
  stage's input, which repeats those exact citations).

## 2. Import and data-flow trace (producer → consumer)

1. **Runtime source** — `src/readiness/liveFacts.ts:36`
   (`loadLiveProviderFacts`) and `:48` (`loadRuntimeAttestation`) always
   return `null`; `src/readiness/capturePolicy.ts:61`
   (`loadServerCapturePolicy`) always returns `null`. No committed
   repository authority establishes a supported live provider deployment
   (see §3.1).
2. **Verification input assembly** — `src/readiness/verify.ts:236`
   (`createProductionVerificationInput`) and `src/readiness/readiness.ts:19`
   (`blockedReadiness`) wire those three always-absent sources, the real
   `systemClock` (`src/readiness/clock.ts:12`), and the real Ed25519
   adapter (`src/readiness/signature.ts`, `createEd25519SignatureVerificationAdapter`)
   into one `VerificationInput`.
3. **Canonical verification decision** — `src/readiness/verify.ts:90`
   (`verifyReadiness`) is the sole function that reads a
   `VerificationInput` and produces a `ReadinessStatus`; every boolean
   (`supported`, `fresh`, `capturePermitted`) and `state` is derived there
   and nowhere else (grep confirms no other file in `src/` or `app/`
   constructs a `ReadinessStatus` object literal).
4. **Route envelope** — `src/readiness/readiness.ts:38`
   (`readinessEnvelope`) wraps that decision in
   `{ schemaVersion: "rehearsal-v3.v1", data }`; `app/api/readiness/
   route.ts:21-22` (`GET`) calls it with no arguments and returns it via
   `NextResponse.json`, reading nothing from the `request` parameter it
   structurally accepts (confirmed by the production-runtime route test
   in `tests/readinessRoute.test.ts`, which sends attacker-controlled
   query parameters, headers, and cookies and asserts the decision is
   unchanged).
5. **UI/page consumers** — `app/page.tsx` calls `blockedReadiness()` and
   passes the result to `app/components/ReadinessNotice.tsx`, which reads
   `readiness.capturePermitted` (the sole eligibility signal, per
   `ReadinessNotice.tsx:30`), `readiness.state`, and `readiness.reasons`
   only — never independently re-deriving a boolean from reason-code
   presence (grep confirms no `reasons.includes(...)`/`reasons.length`
   conditional exists in either file).
6. **Render-test consumer** — `tests/homePageRender.test.tsx` renders the
   real `app/page.tsx` component (not a mock) and asserts on the rendered
   `live_provider_facts_absent` text, confirming the whole producer-to-
   consumer path end-to-end offline.

## 3. Capability classification

### 3.1 No committed live provider deployment authority

**No committed repository file, environment variable, configuration
record, or operator runbook anywhere in this repository establishes a
supported, deployed, live OpenAI (or other) provider organization/project/
model binding, a provider-contract manifest, a recognized verification-
key directory, or a revocation service.** A repository-wide search
(`grep -rn "verificationPublicKeyId\|OPENAI_" --include=*.ts --include=*.toml`
outside this commit's own new files) found no such record. This is why
`src/readiness/liveFacts.ts:36` and `:48` and
`src/readiness/capturePolicy.ts:61` are each a one-line `return null`
rather than reading an environment variable or config file: inventing a
plausible-looking "deployed" default would misrepresent the verified
absence this document exists to record precisely (per the ticket's
own instruction: "record absence precisely where authority or capability
is absent, never invented"). `docs/tickets/01a272c9-1aaa-7d78-a58d-8a4c3962b161/MAMBO-69249-02.md:40-43`
("Live seams") independently confirms this is deferred to MAMBO-69249-09.

### 3.2 Implementation-selected crypto/JCS facilities and their availability

- **Ed25519 signature verification:** `node:crypto`'s `createPublicKey`
  (JWK import, `{ kty: "OKP", crv: "Ed25519", x }`) and `verify(null,
  data, keyObject, signature)`. Verified available and correct in this
  exact Node runtime by direct execution during implementation: `node
  --version` → `v26.14.0`; a scratch script calling
  `crypto.generateKeyPairSync("ed25519")`, exporting the public key as a
  JWK, and round-tripping `crypto.sign`/`crypto.verify` succeeded
  (`verify ok true`). `src/readiness/signature.ts:1,45-49` is this exact
  call shape, holding no private key and no key material of its own.
- **Base64url:** Node's native `Buffer.from(str, "base64url")` /
  `buf.toString("base64url")` (no new dependency), verified to round-trip
  byte-for-byte for a generated Ed25519 signature during the same scratch
  run. `src/readiness/base64url.ts:25,29` wraps this with the additional
  strict-alphabet/no-padding/round-trip checks the ticket requires that
  Node's own decoder does not enforce on its own.
- **JCS (RFC 8785) canonicalization:** no committed or transitively
  available JCS library exists in this product's dependency tree (`grep
  -rln "jcs\|canonicalize" node_modules --include=package.json` found
  none; `package-lock.json` carries no such package). Per the ticket's
  "No new runtime dependency" constraint, `src/readiness/jcs.ts` is a
  hand-written canonicalizer scoped to the JSON value shapes this domain
  ever canonicalizes (every `ProviderAttestation` field other than
  `signature` is a plain string): object-member sorting via
  `Object.keys(...).sort()` (default UTF-16 code-unit string comparison,
  exactly RFC 8785 §3.2.3's ordering rule), `JSON.stringify` for string/
  key escaping, and explicit handling for the other JSON value kinds
  (number/boolean/null/array) for defense in depth. Verified directly:
  `tests/jcs.test.ts` asserts the exact canonical string for the fixture
  attestation fields, and `tests/signatureVectors.test.ts` asserts that
  canonical string matches the independently hand-written
  `CANONICAL_PAYLOAD` the fixed signature vectors were generated against.
- **Formal-checking facility:** no TLA+/TLC toolchain is installed or
  available to this product (unlike `crates/`, which has its own
  Rust `tla-checker` binary per `specs/tla/REFINEMENT.md`); installing
  one would require network access, which `npm test` must not use (per
  the ticket's "Formal verification and suite wiring" §6 "no credentials,
  network access, or external state"). This member therefore commits a
  small, hand-written, finite boolean-flag state-space BFS checker in
  plain JavaScript (`src/formal/providerGateModel.mjs`, no new
  dependency, runnable by `node` directly with no build step) that
  mirrors the committed `RehearsalProviderGate` TLA+ module's dimensions,
  `Fresh` operator, and `CaptureRequiresFreshVerification` invariant (see
  §1.2), plus the ten declared gate actions
  (`DECLARED_GATE_ACTIONS`, `src/formal/providerGateModel.mjs:107`)
  the ticket names verbatim ("valid, invalid, stale, revoked,
  future-issued, binding-mismatched, privacy-mismatched,
  unsupported-contract, invalid-timestamp, insufficient-freshness").

### 3.3 Formal model fidelity and deliberate abstractions

Following the same documented-abstraction convention
`specs/tla/REFINEMENT.md` establishes for `GateD.tla` ("Deliberate
abstractions (not modeled)"): the committed `RehearsalProviderGate` TLA+
module (§1.2) reasons over already-valid natural-number instants; it
does not model timestamp *parsing*. This product's real `verify.ts`
layer adds exactly one extra boolean dimension, `timestampValid`, not
present in the architecture's TLA+ module, to additionally cover the
ticket-required `invalid-timestamp` declared action. `provider
GateModel.mjs`'s header comment documents this correspondence and
abstraction explicitly.

## 4. Product command and factory-registration findings

- `config/test-commands.v2.toml:75-101` (§1.1 above): registration already
  complete; **no change made.**
- `package.json:9` — the only `config/`-adjacent change this commit makes
  anywhere: `"test": "node scripts/run-formal-model.mjs && vitest run"`
  (was `"vitest run"`), wiring the formal-model runner ahead of the
  existing Vitest suite per the ticket's "Wire formal verification into
  the product `npm test` command."
- Commands executed from `products/video-call-evaluation-v3/` on
  2026-12-14, in the order the ticket's "Formal and command validation"
  section specifies:

  | Command | Result |
  |---|---|
  | `npm ci` | Success — 206 packages installed from the committed lockfile, 0 vulnerabilities (`npm audit --audit-level=high`). |
  | `npm test` (`node scripts/run-formal-model.mjs && vitest run`) | Success — formal-model runner reports `reachableStateCount: 2049`, every declared gate action covered (`uncoveredDeclaredActions: []`), `invariantHolds: true`, exit 0; then 8 Vitest test files, 92 tests, all passing. |
  | `npm run lint` (`tsc --noEmit`) | Success — no type errors. |
  | `npm run build` (`next build`) | Success — static `/` and `/_not-found`, dynamic `ƒ /api/readiness`. |

- A production `next start` smoke check (ephemeral, not committed as a
  build artifact) confirmed: `GET /api/readiness?capturePermitted=true&fixture=ready`
  with an additional `Cookie: rehearsal_fixture=ready` header returns HTTP
  200, `content-type: application/json`, and body
  `{"schemaVersion":"rehearsal-v3.v1","data":{"state":"blocked","supported":false,"fresh":false,"capturePermitted":false,"reasons":["live_provider_facts_absent"],"checkedAt":"<ISO-8601>"}}`
  — every attempted client-controlled selector is ignored — and that the
  rendered `/` page's HTML contains the literal string
  `live_provider_facts_absent`.
- Formal-model runner self-test evidence (executed directly during
  implementation, in addition to the committed `tests/formalModel.test.ts`
  that re-asserts the same via `execFileSync`):
  `node scripts/run-formal-model.mjs` → exit 0;
  `node scripts/run-formal-model.mjs --self-test-mutate` → exit 1
  (`invariantViolationCount: 2`);
  `node scripts/run-formal-model.mjs --self-test-zero-coverage` → exit 1
  (`uncoveredDeclaredActions: ["Revoked"]`).

## 5. Changed-file inventory

**New files:**

- `products/video-call-evaluation-v3/src/readiness/timestamp.ts`
- `products/video-call-evaluation-v3/src/readiness/jcs.ts`
- `products/video-call-evaluation-v3/src/readiness/base64url.ts`
- `products/video-call-evaluation-v3/src/readiness/signature.ts`
- `products/video-call-evaluation-v3/src/readiness/capturePolicy.ts`
- `products/video-call-evaluation-v3/src/readiness/liveFacts.ts`
- `products/video-call-evaluation-v3/src/readiness/verify.ts`
- `products/video-call-evaluation-v3/src/formal/providerGateModel.mjs`
- `products/video-call-evaluation-v3/scripts/run-formal-model.mjs`
- `products/video-call-evaluation-v3/tests/timestamp.test.ts`
- `products/video-call-evaluation-v3/tests/jcs.test.ts`
- `products/video-call-evaluation-v3/tests/base64url.test.ts`
- `products/video-call-evaluation-v3/tests/signatureVectors.test.ts`
- `products/video-call-evaluation-v3/tests/formalModel.test.ts`
- `products/video-call-evaluation-v3/tests/fixtures/signatureVectors.ts`
- `products/video-call-evaluation-v3/tests/fixtures/verificationInput.ts`
- `products/video-call-evaluation-v3/docs/mambo-69249-02-verified-facts.md` (this file)

**Modified files:**

- `products/video-call-evaluation-v3/src/readiness/types.ts` (extended
  `VerificationReason`; added `ProviderAttestation`,
  `DeployedProviderConfig`, `ProviderContractManifest`,
  `RevocationLookup`)
- `products/video-call-evaluation-v3/src/readiness/readiness.ts`
  (`blockedReadiness`/`readinessEnvelope` now delegate to `verifyReadiness`)
- `products/video-call-evaluation-v3/src/readiness/index.ts` (barrel
  exports for the new modules)
- `products/video-call-evaluation-v3/app/api/readiness/route.ts` (accepts
  but never reads `request`)
- `products/video-call-evaluation-v3/app/components/ReadinessNotice.tsx`
  (reads `capturePermitted` as the sole eligibility signal; full
  `REASON_COPY` map)
- `products/video-call-evaluation-v3/package.json` (`test` script wiring)
- `products/video-call-evaluation-v3/README.md` (documents this member)
- `products/video-call-evaluation-v3/tests/readiness.test.ts`,
  `tests/readinessRoute.test.ts`, `tests/homePageRender.test.tsx`
  (migrated to the new domain and the new default reason)

**Not modified (as of §7; see §8 for this pass's additional changes):**
`app/layout.tsx`, `app/globals.css`,
`next.config.ts`, `tsconfig.json`, `vitest.config.ts`,
`postcss.config.mjs`, `tailwind.config.ts`, `package-lock.json`, and
every path under `products/video-call-evaluation/`,
`products/video-call-evaluation-v2/`, and every `.lockedfiles`-matched
glob (confirmed via `git status`/`git diff --stat` before commit).

## 6. Explicit disabled/no-live-call statement

No file in `products/video-call-evaluation-v3/` reads a provider
credential, constructs a provider HTTP/WebSocket request, or reads
`process.env` for any provider key. The only cryptographic operation
performed is local, offline Ed25519 signature *verification* against
either (a) test-injected simulated key material, confined to
`tests/fixtures/`, or (b) production's always-empty key directory
(unreachable, since `live_provider_facts_absent` short-circuits every
production evaluation before any key lookup occurs). `npm run build`
(§4) produces a fully static `/` route and a dynamic-but-pure
`/api/readiness` route with no outbound network dependency; `npm test`
(§4) exercises the real route handler, the real rendered page, and the
real formal-model runner directly, offline, with no network, browser-
media, or provider mock required.

## 7. Fix-stage remediation investigation (HOLD root-cause)

**Date of investigation:** 2026-12-14 (fix stage, same day as the
original commit above).

**HOLD finding:** `deterministic-verify-transformer` reported
`cargo test --workspace` (the registered `config/test-commands.v2.toml`
entry, `cwd = "crates"`, which runs first and unconditionally for every
commit to this repository, not only for this product) exiting 101, with
one failing test:
`doctor::tests::scanner_check_fails_with_found_vs_pinned_versions_for_a_wrong_version_double`
in `crates/mambo-cli/src/doctor.rs:593`, panicking with `cargo-deny ...
did not report a usable version (cannot run: Text file busy (os error
26))`.

**Root cause:** an environment-level `ETXTBSY` race, not a defect this
member's diff introduced or can reach. Evidence:

- `git diff --stat bf3cb248 8c43b4de` touches only 27 files, all under
  `products/video-call-evaluation-v3/`; zero files under `crates/` (and
  specifically none under `crates/mambo-cli/`) are created, modified, or
  deleted by this commit. The failing test's file, assertions, and the
  stub-script-write-then-exec pattern it exercises
  (`crates/mambo-cli/src/doctor.rs:497-525` `TempDir`/
  `write_executable_script`) are therefore unreachable from this diff by
  construction.
- Re-running the exact failing test in isolation,
  `cargo test -p mambo-cli --lib doctor::tests::scanner_check_fails_with_found_vs_pinned_versions_for_a_wrong_version_double -- --test-threads=1`,
  passes (`test result: ok. 1 passed`).
- Re-running the full `mambo-cli` lib test suite three consecutive times
  (`cargo test -p mambo-cli --lib`) passes all 201 non-ignored tests
  every time, including this one.
- Re-running the exact registered command, `cargo test --workspace` from
  `crates/`, to completion (prior invocations timed out on wall-clock
  budget alone, not on a failure) passes end to end: every one of the 132
  `test result: ok` summary lines across the workspace's unit, doc, and
  integration test binaries reports `0 failed`, including the previously
  reported failing test (`doctor::tests::
  scanner_check_fails_with_found_vs_pinned_versions_for_a_wrong_version_double
  ... ok`). Zero `FAILED` lines anywhere in that run.
- This matches the documented shape of a kernel `ETXTBSY` flake: the test
  helper writes an executable stub script to a fresh per-call temp
  directory, `chmod`s it, and immediately `exec`s it (`doctor.rs:519-525`,
  `:594-598`); under heavy concurrent `cargo test --workspace` load (dozens
  of test binaries/processes writing and executing their own stub
  binaries at once) this is a known non-deterministic race independent of
  the code under test, not a logic defect in `scanner_check` or in this
  member's product code.

**Defect class / sibling sweep:** the defect class is "flaky `ETXTBSY` on
stub-binary exec under parallel load," confined entirely to
`crates/mambo-cli/src/doctor.rs`'s test helper. No instance of this
pattern, or any other instance of the cited defect, exists anywhere under
`products/video-call-evaluation-v3/` (this member's changed surface):
this product's test suite performs no `write` + `chmod` + `exec` of a
freshly created binary anywhere (`grep -rn "chmod\|set_mode\|execFileSync"
tests/ src/ scripts/` shows only `tests/formalModel.test.ts`'s
`execFileSync("node", [RUNNER_PATH], ...)`, which executes a long-lived,
already-committed, already-executable `node` interpreter against a
committed `.mjs` script — never a freshly written-and-chmodded stub — so
it cannot exhibit this race).

**Ticket re-audit:** the ticket's "Scope boundary" restricts changes to
`products/video-call-evaluation-v3/`, with a narrow, inspection-gated
exception for `config/test-commands.v2.toml` alone; `crates/mambo-cli/`
is not an eligible edit target for this ticket under any reading of that
boundary, and no acceptance criterion names the `crates/` workspace or
its test harness. Re-running this product's own required commands from
`products/video-call-evaluation-v3/` on 2026-12-14 (fix stage):
`npm run build` (exit 0, same route summary as §4), `npm run lint`
(exit 0, no type errors) — unchanged from §4.

**A second, genuinely in-scope flake found during this sweep (not named
by the handed finding, but caught by re-running `npm test` five
consecutive times per the "sweep for siblings" discipline):**
`tests/readiness.test.ts`'s `"readinessEnvelope wraps the same decision
in the versioned envelope"` test called both `readinessEnvelope()` and
`blockedReadiness()` with no injected clock, i.e. against the real system
clock, and asserted the two results `toEqual` each other byte-for-byte —
including `checkedAt`. Two independent `Date.now()`-backed reads can
legitimately land on different milliseconds, so the assertion was
intermittently false under no code defect at all: a genuinely flaky test
assertion (it asserted an incidental timing coincidence, not a behavior
the envelope-wrapping contract actually guarantees). Reproduced directly:
a `npm test` run on 2026-12-14 (fix stage) failed exactly this test with
`checkedAt: "...338Z"` expected vs. `"...337Z"` received, one millisecond
apart, with every other field identical. **Fix (this commit):**
`tests/readiness.test.ts` now asserts every decision field
(`state`/`supported`/`fresh`/`capturePermitted`/`reasons`/`expiresAt`)
for exact equality between the two real-clock call paths — preserving
full coverage of "the envelope wraps the same decision" — and asserts
`checkedAt` only for well-formedness (`Date.parse` succeeds), never for
cross-call timestamp equality, which the contract never promised. This is
not a weakened test: it still fails if `readinessEnvelope()` and
`blockedReadiness()` ever disagree on any decision field. Re-run `npm
test` five consecutive times after the fix: 8 files / 92 tests passing,
0 failures, every time.

**Disposition:** the sole HOLD-blocking finding handed to this stage
(`cargo test --workspace`/`doctor.rs` `ETXTBSY`) is a non-reproducible,
environment-level test flake in a file this commit does not touch and
the ticket's scope boundary does not permit touching; re-running the
exact failing test, the exact registered `cargo test --workspace`
command, and every ticket-required `products/video-call-evaluation-v3`
command all pass on the current tree. Beyond that finding, this fix-stage
pass's own "sweep for siblings" step additionally found and fixed one
genuinely in-scope flaky-assertion defect (above) in
`tests/readiness.test.ts`, which is the only source change this pass
makes.

## 8. Second fix-stage remediation investigation (HOLD root-cause)

**Date of investigation:** 2026-12-14 (second fix-stage pass, same day as
§7, against the same single candidate commit beyond pinned base
`bf3cb248`).

**Handed findings (review stage, this pass):**

1. `src/readiness/verify.ts:103-184` — signature serialization/adapter
   invocation ran even after `invalid_timestamp` was recorded.
2. `app/page.tsx:1,13-18` — the page/`ReadinessNotice` consumed a bare
   `ReadinessStatus` from `blockedReadiness()` instead of parsing the
   schema-versioned `ApiResponse<ReadinessStatus>` envelope.
3. `app/api/readiness/route.ts:21-22` — the route had no failure
   boundary; a verification-pipeline exception would escape unversioned.

**Root cause (per finding):**

1. The signature block was written as a single flat `if (decoded ===
   null) {...} else {...}` with no dependency on `timestampsValid`: the
   systemic gap was writing the temporal-arithmetic gate (`if (nowMs !==
   null && ...)`, §196 of the pre-fix file) as a separate, later block
   from the signature block, so the "no temporal processing after
   `invalid_timestamp`" rule was applied only to arithmetic comparisons
   and not to the signature path that also consumes `issuedAt`/`expiresAt`
   (as JCS-signed fields). Defect class: an invariant stated once in the
   module doc comment was not mechanically enforced at every call site
   that touches temporal data.
2. `app/page.tsx` was written against `blockedReadiness()` (the bare
   decision, used directly by `verifyReadiness`'s own tests) rather than
   `readinessEnvelope()` (the versioned wrapper used by the route),
   because both factories were available from the same barrel export and
   nothing enforced "the UI must go through the same envelope boundary as
   the route." Defect class: a convenience seam (the unwrapped decision
   factory, correctly needed by `verify.ts`-level tests) was reused one
   layer too high, at the UI/route-parity boundary the ticket requires to
   be envelope-shaped.
3. `route.ts` was written as a one-line pass-through with a comment
   asserting purity ("makes no ... operation ... is a pure function"),
   which is true of the intended production data path but does not hold
   for an *unexpected* defect in that path (a thrown exception is not a
   value the pure-function framing accounts for). Defect class: "the
   happy path is proven correct" was treated as equivalent to "the route
   cannot fail," omitting the explicit failure-boundary the ticket's
   "Route failures return a canonical blocked envelope rather than an
   unparseable error shape" requirement names directly.

**Sibling sweep:**

1. Grepped every other temporal-sensitive block in `verify.ts`
   (`grep -n "nowMs\|issuedMs\|expiresMs\|timestampsValid"
   src/readiness/verify.ts`): the capture-policy, bindings, privacy,
   contract, and revocation blocks read no timestamp field at all; only
   the already-gated temporal-arithmetic block (§196, unaffected) and the
   signature block (now fixed) touch `issuedAt`/`expiresAt`. No further
   sibling instance of ungated temporal signature processing exists.
2. Grepped every consumer of `blockedReadiness`/`readinessEnvelope`
   (`grep -rn "blockedReadiness\|readinessEnvelope" app src tests`):
   `app/page.tsx` was the only production call site using the unwrapped
   factory; `app/api/readiness/route.ts` already used the wrapped one.
   `tests/readiness.test.ts` calls both directly by design (exercising
   each factory's own contract, per its own docstring) and is unaffected.
   No further sibling instance of the unwrapped-factory-at-the-UI-boundary
   defect exists.
3. Grepped every route handler in this product (`find app -name
   "route.ts"`): `app/api/readiness/route.ts` is the only route this
   member ships; no sibling route lacks a failure boundary.

**Ticket re-audit (this pass):** re-read every acceptance criterion in
`MAMBO-69249-02.md` against the tree produced by this pass; the three
criteria implicated by the handed findings ("Calculate all applicable
non-dependent reasons while preserving the prohibition on temporal
arithmetic after invalid timestamp detection," "Every verified existing
v3 readiness UI, page, route test, and render-test consumer... [parses]
the response envelope... [uses] `data.capturePermitted`," and "Route
failures return a canonical blocked envelope rather than an unparseable
error shape") are now met per the per-finding fixes below; no other
criterion regressed (full `npm test`/`npm run lint`/`npm run build` rerun
clean, §8.1).

**Fixes (this pass):**

1. `src/readiness/verify.ts` — the signature block's JCS-serialization
   and adapter-invocation path now runs only `else if (timestampsValid)`;
   malformed-encoding detection (not temporal) still runs unconditionally.
   New tests in `tests/readiness.test.ts` ("no parsed-temporal signature
   processing after invalid_timestamp") inject a call-counting spy
   adapter and assert zero invocations for an invalid `issuedAt`,
   `expiresAt`, and server-clock reading respectively, plus one case
   proving `invalid_signature` (from malformed encoding, which is not
   temporal) and `invalid_timestamp` can still co-occur without the
   adapter ever being reached.
2. Added `READINESS_SCHEMA_VERSION` (`src/readiness/types.ts`) as the
   single source of truth for the supported schema version. Migrated
   `app/page.tsx` to call `readinessEnvelope()` and pass the full
   envelope to `ReadinessNotice`. `ReadinessNotice` (`app/components/
   ReadinessNotice.tsx`) now takes a `{ schemaVersion: string; data:
   ReadinessStatus }` prop, renders a generic fail-closed blocked notice
   (reading no field of `data`) when `schemaVersion !== 
   READINESS_SCHEMA_VERSION`, and otherwise renders exactly as before,
   keyed off `data.capturePermitted`. New `tests/readinessNotice.test.tsx`
   renders the real component directly (not through `Page`) and proves:
   a supported-version ready envelope renders "Ready"; an
   *unsupported*-version envelope renders "Blocked" even when
   `data.capturePermitted === true` (proving the component does not
   trust `data` once the version check fails); no `data` field (reasons,
   checkedAt) is rendered in that case; and a supported-version blocked
   envelope still renders the server-provided reasons verbatim.
3. Added `verificationUnavailableEnvelope()` (`src/readiness/
   readiness.ts`) — the canonical schema-versioned blocked envelope with
   `reasons: ["verification_unavailable"]`. `app/api/readiness/route.ts`
   now wraps `readinessEnvelope()` in `try { } catch { return
   NextResponse.json(verificationUnavailableEnvelope()); }`. A new test
   in `tests/readinessRoute.test.ts` (`vi.doMock("@/src/readiness", ...)`
   overriding only `readinessEnvelope` to throw, importing the route
   fresh after the mock) invokes the real route handler through the
   module-mock seam and asserts HTTP 200 with the canonical
   `rehearsal-v3.v1` envelope, `state: "blocked"`, every boolean `false`,
   `reasons: ["verification_unavailable"]`, and a well-formed
   `checkedAt` — proving the failure boundary is real, not merely
   asserted in a comment.

### 8.1 Command re-execution (this pass)

Commands executed from `products/video-call-evaluation-v3/` on
2026-12-14, after the fixes above:

| Command | Result |
|---|---|
| `npm install` | Success — 206 packages, 0 vulnerabilities. |
| `npm test` (`node scripts/run-formal-model.mjs && vitest run`) | Success — formal-model runner unchanged (`reachableStateCount: 2049`, `uncoveredDeclaredActions: []`, `invariantHolds: true`, exit 0); 9 Vitest test files, 101 tests, all passing (was 8 files / 92 tests before this pass; +1 new file `tests/readinessNotice.test.tsx`, +9 new cases across `readiness.test.ts`/`readinessRoute.test.ts`). |
| `npm run lint` (`tsc --noEmit`) | Success — no type errors. |
| `npm run build` (`next build`) | Success — same route summary as §4 (`○ /`, `○ /_not-found`, `ƒ /api/readiness`). |

### 8.2 Changed-file inventory (this pass, in addition to §5)

**New:** `products/video-call-evaluation-v3/tests/readinessNotice.test.tsx`.

**Modified (beyond §5):**

- `src/readiness/verify.ts` (signature-block gate on `timestampsValid`)
- `src/readiness/types.ts` (`READINESS_SCHEMA_VERSION` constant)
- `src/readiness/readiness.ts` (`verificationUnavailableEnvelope`; use of
  the new schema-version constant)
- `src/readiness/index.ts` (barrel exports for the above)
- `app/api/readiness/route.ts` (failure-boundary `try`/`catch`)
- `app/page.tsx` (consumes `readinessEnvelope()` instead of
  `blockedReadiness()`)
- `app/components/ReadinessNotice.tsx` (envelope/schema-version parsing
  boundary)
- `tests/readiness.test.ts` (signature-adapter-not-invoked regression
  coverage)
- `tests/readinessRoute.test.ts` (failure-boundary integration test)

**Disposition:** all three handed findings are fixed and independently
regression-tested through each finding's real public seam (the pure
verification function, the real rendered component, and the real route
handler, respectively); no suppression, weakened assertion, or test
deletion was used; no file outside `products/video-call-evaluation-v3/`
was touched; no `.lockedfiles`-matched path was touched.

## 9. Third fix-stage remediation investigation (HOLD root-cause)

**Date of investigation:** 2026-12-15 (third fix-stage pass, against the
same single candidate commit beyond pinned base `bf3cb248`; §7 and §8
above are preserved verbatim as prior-pass evidence and were not
re-litigated except where re-verified in §9.1).

**Handed findings (review stage, this pass):**

1. `src/readiness/jcs.ts:23-24` — the string branch of `canonicalizeJcs`
   called `JSON.stringify(value)` directly, which accepts and faithfully
   round-trips a lone (unmatched) UTF-16 surrogate code unit even though
   such a code-unit sequence is not valid Unicode and RFC 8785
   canonicalization must not proceed over it.
2. `app/components/ReadinessNotice.tsx:89-94` — the body paragraph below
   the ready/blocked heading was a single unconditional `<p>` asserting
   "This application cannot start an interview... No microphone, camera,
   screen share, or session capability is enabled at this time,"
   rendered identically regardless of `isPermitted`, directly
   contradicting a `capturePermitted=true` decision.
3. `src/formal/providerGateModel.mjs:79-118` — `DECLARED_GATE_ACTIONS`
   (the set the zero-coverage accounting gate checks) enumerated only 10
   of the 15 actions `ACTIONS` declares, explicitly carving out
   `Restore`, `Expired`, `ExcessiveCredentialLifetime`, `Revoke`, and
   `Check` as "not independently declared gate actions"; and
   `tests/formalModel.test.ts:31-34`'s "reaches a fully-permitted state"
   test asserted only `reachableStateCount > 0`, which is also true of a
   model universe containing zero `permitted: true` states, so it could
   never fail if `Check`/`isFresh` stopped producing a permitted state at
   all.

**Root cause (per finding):**

1. `canonicalizeJcs`'s string branch was written against
   `JSON.stringify`'s *escaping* behavior (correct ASCII-control-
   character and `"`/`\` escaping, matching RFC 8785 §3.2.3's "no
   insignificant whitespace" and standard JSON string-escaping
   requirements) without separately verifying `JSON.stringify`'s
   *input-validity* behavior — `JSON.stringify` silently accepts any
   UTF-16 code unit sequence, including ones with no corresponding valid
   Unicode scalar value, and happily reproduces lone surrogates as bare
   `\udXXX` escapes. The defect class is "reused a general-purpose
   string-escaping primitive for a canonicalization contract without
   auditing the primitive against the full contract" — the number
   branch of the same function (`Number.isFinite` guard, written in the
   original pass) already demonstrates the project knew to add such a
   guard for a different JS-primitive gap (`String(Infinity)` would
   otherwise silently emit `"Infinity"`, invalid JSON); the string branch
   simply never got the equivalent guard for its own primitive's gap.
2. `ReadinessNotice.tsx`'s body paragraph was written once, in the
   original (§1) pass, when the only reachable production decision was
   the fail-closed baseline (`capturePermitted` always `false`); the
   `isPermitted` ternary was correctly added for the *heading* and
   *status label* in the §8 pass's envelope-migration fix, but the
   disclaimer paragraph directly beneath it was not re-examined at the
   same time, because nothing enforced "every reachable branch under an
   `isPermitted` conditional must itself branch on `isPermitted`." The
   defect class is "a conditional was added for some but not all of the
   copy that depends on the same condition," i.e. an incomplete sweep of
   one render path's text nodes against a newly-introduced boolean.
3. `DECLARED_GATE_ACTIONS` was deliberately curated by hand down to
   exactly the ticket Technical section's enumerated action list
   ("Model valid, invalid, stale, revoked, future-issued,
   binding-mismatched, privacy-mismatched, unsupported-contract,
   invalid-timestamp, and insufficient-freshness actions or
   transitions"), reasoning (per the removed comment) that actions
   outside that literal enumeration were "not independently declared gate
   actions." That reasoning conflates two different senses of
   "declared": the ticket's bullet lists the *minimum required modeled
   transitions*, not an exhaustive ceiling on what the model is allowed
   to declare and then exempt from its own coverage gate — once a model
   declares an action (`Expired`, `ExcessiveCredentialLifetime`, `Revoke`,
   `Restore`, `Check` are all named, documented, real transitions the
   invariant's own required conditions reference, per the ticket's "an
   invariant equivalent to: capture permission requires... strict
   expiry, acceptable credential lifetime...") it is a declared gate
   action whose zero-coverage the "Add action-coverage accounting that
   fails when any declared gate action has zero coverage" requirement
   must catch. The companion test weakness (assertion 2) has the same
   root: "a nonempty state space" was accepted as a proxy for "a
   permitted state is reachable" without checking that the two claims
   are actually equivalent — they are not, since `reachableStateCount`
   counts every state including every blocked one.

**Defect class / sibling sweep:**

1. Grepped every other string-producing branch in `jcs.ts`
   (`grep -n "JSON.stringify\|String(" src/readiness/jcs.ts`): only two
   call sites existed — the string-value branch (fixed) and the
   object-key branch (`${JSON.stringify(key)}:...`), which serializes
   keys through the identical unguarded primitive. Both are now routed
   through the same `canonicalizeJcs(key)` call (which itself invokes the
   now-guarded string branch for string keys), so no second unguarded
   `JSON.stringify` call remains in this module. No other module in
   `src/readiness/` calls `JSON.stringify` on attacker-reachable string
   data for a canonicalization/signing purpose (`grep -rn
   "JSON.stringify" src/readiness` shows only `jcs.ts`).
2. Grepped every `isPermitted`-conditional and every hardcoded
   "cannot start an interview"/"No microphone, camera, screen share"
   string across the product's render surface (`grep -rn "cannot start
   an interview\|No microphone, camera" app`): the string appeared in
   exactly two places in `ReadinessNotice.tsx` — the unsupported-schema-
   version branch (correctly unconditional: an untrusted envelope must
   always render the generic blocked notice, never anything permitted)
   and the now-fixed body paragraph. No third, undiscovered occurrence
   of the same unconditional-blocked-copy pattern exists; `app/page.tsx`
   renders no copy of its own (it only wraps `ReadinessNotice`).
3. Grepped every export of `providerGateModel.mjs`
   (`grep -n "^export" src/formal/providerGateModel.mjs`): `FLAGS`,
   `isFresh`, `ACTIONS`, `DECLARED_GATE_ACTIONS`, `invariantHolds`, and
   `runProviderGateModel` are the only exports; `DECLARED_GATE_ACTIONS`
   was the only one under-scoped relative to its own stated purpose
   (`ACTIONS`' full key set). Grepped every other `reachableStateCount`-
   only assertion in `tests/formalModel.test.ts`
   (`grep -n "reachableStateCount\|reachedPermittedState" tests/
   formalModel.test.ts`): it was the single instance of this weak
   assertion pattern in the test file; `scripts/run-formal-model.mjs`'s
   own exit-code contract does not depend on `reachableStateCount` at
   all (only on `invariantHolds` and `actionCoverageHolds`), so no sibling
   runner-level instance of the same gap exists.

**Ticket re-audit (this pass):** re-read every acceptance criterion in
`MAMBO-69249-02.md` against the tree produced by this pass.

- "Ed25519/JCS/UTF-8/unpadded-base64url signature verification is
  implemented with independently precomputed simulated fixed vectors" —
  still met; the JCS fix changes only how invalid-Unicode input is
  rejected, not the fixed-vector contract (`tests/signatureVectors.test.ts`
  unchanged, still passing against the same precomputed vectors).
- "Render the canonical server-provided blocked/ready state" (UI/UX) —
  was unmet for the ready branch (copy contradicted `capturePermitted=
  true`); now met (§9 fix 2, `tests/readinessNotice.test.tsx`
  regression test added).
- "A committed finite provider-gate model, deterministic runner,
  invariant validation, and declared-action coverage assertion are
  present" / "The formal runner exits non-zero for an invariant mutation
  or equivalent checker-validation case and for uncovered declared
  actions" — was unmet in substance (the coverage assertion silently
  exempted five of the model's own fifteen declared actions from ever
  being checked); now met (§9 fix 3; `--self-test-zero-coverage` still
  exits 1, re-verified in §9.1, now over the full 15-action set).
- No other acceptance criterion is implicated by these three findings;
  re-running the full command suite (§9.1) confirms no regression to any
  previously-met criterion.

**Fixes (this pass):**

1. `src/readiness/jcs.ts` — added `hasLoneSurrogate(value: string):
   boolean`, a UTF-16-code-unit walk that detects a high surrogate
   (U+D800–U+DBFF) not immediately followed by a matching low surrogate
   (U+DC00–U+DFFF), or a low surrogate not immediately preceded by a
   consumed high surrogate. The string branch of `canonicalizeJcs` now
   throws `TypeError` before calling `JSON.stringify` when this check
   fires; the object-key branch now canonicalizes keys through
   `canonicalizeJcs(key)` (the same guarded path) instead of a separate
   unguarded `JSON.stringify(key)`. `src/readiness/verify.ts`'s signature
   block — the sole production call site that feeds attacker-reachable
   (attestation) field values into `jcsUtf8Bytes` — now wraps that call
   in its own `try`/`catch`, mapping a thrown canonicalization failure to
   `invalid_signature` (joining the existing "malformed encoding/unknown
   key/wrong algorithm" `invalid_signature` paths) rather than letting
   the exception escape `verifyReadiness` uncaught; it never reaches
   `signatureVerificationAdapter.verify`. New tests: `tests/jcs.test.ts`
   (lone high surrogate, lone low surrogate, lone surrogate as an object
   key, and a valid supplementary-plane surrogate *pair* still succeeding
   — proving the fix doesn't over-reject valid Unicode) and
   `tests/readiness.test.ts` ("maps a signed field containing a lone
   UTF-16 surrogate to invalid_signature without calling the adapter or
   throwing," asserting the adapter is never invoked and the function
   does not throw).
2. `app/components/ReadinessNotice.tsx` — the body paragraph now
   branches on `isPermitted` exactly like the heading above it: the
   ready-branch copy states that verification confirmed capture
   eligibility and explicitly disclaims that this page itself starts any
   interview, recording, or AI-interviewer connection (preserving the
   UI/UX requirement to introduce no browser-capture/session/relay
   behavior even on the ready path); the blocked-branch copy is
   unchanged. New test in `tests/readinessNotice.test.tsx`
   ("does not contradict a capturePermitted=true decision by claiming
   interview/capture capability is disabled") renders the real component
   with `capturePermitted: true` data and asserts neither the blocked
   disclaimer sentence nor its "No microphone, camera, screen share, or
   session capability is enabled" clause appears anywhere in the
   rendered output.
3. `src/formal/providerGateModel.mjs` — `DECLARED_GATE_ACTIONS` is now
   `Object.freeze(Object.keys(ACTIONS))`, i.e. every action the model
   declares, with the carve-out comment replaced by an explanation of why
   none is exempt. `runProviderGateModel` now additionally returns
   `reachedPermittedState` (`true` iff some reachable visited state has
   `permitted === true`). `tests/formalModel.test.ts`'s "reaches a
   fully-permitted state" test now asserts `result.reachedPermittedState
   === true` (not just a nonempty state count), and a new companion test
   proves this new field itself actually tracks the model (running with
   every action except `Check` — the only action that ever sets
   `permitted = true` — and asserting `reachedPermittedState === false`
   in that restricted run). `scripts/run-formal-model.mjs`'s
   `--self-test-zero-coverage` seam (`DECLARED_GATE_ACTIONS.filter(name
   => name !== "Revoked")`) is unchanged in logic and still correctly
   exits non-zero against the widened 15-action set (re-verified in
   §9.1): every action except `Revoked` is exercised, so
   `uncoveredDeclaredActions` is still exactly `["Revoked"]`.

### 9.1 Command re-execution (this pass)

Commands executed from `products/video-call-evaluation-v3/` on
2026-12-15, after the fixes above:

| Command | Result |
|---|---|
| `npm ci` | Success — 206 packages, 0 vulnerabilities. |
| `node scripts/run-formal-model.mjs` (standalone) | Success — `reachableStateCount: 2049`, all 15 actions in `actionCoverage` each `2049`, `uncoveredDeclaredActions: []`, `invariantHolds: true`, `actionCoverageHolds: true`, exit 0. |
| `node scripts/run-formal-model.mjs --self-test-mutate` | Exit 1 (as required) — `invariantViolationCount: 2`, `invariantHolds: false`. |
| `node scripts/run-formal-model.mjs --self-test-zero-coverage` | Exit 1 (as required) — `actionCoverage.Revoked: 0`, `uncoveredDeclaredActions: ["Revoked"]`, `actionCoverageHolds: false`. |
| `npm test` (`node scripts/run-formal-model.mjs && vitest run`) | Success — formal-model runner as above (exit 0), then 9 Vitest test files, 108 tests, all passing (was 101 tests before this pass; +7 new cases across `tests/jcs.test.ts`, `tests/readiness.test.ts`, `tests/readinessNotice.test.tsx`, `tests/formalModel.test.ts`). |
| `npm run lint` (`tsc --noEmit`) | Success — no type errors. |
| `npm run build` (`next build`) | Success — same route summary as §4/§8.1 (`○ /`, `○ /_not-found`, `ƒ /api/readiness`). |

### 9.2 Changed-file inventory (this pass, in addition to §5 and §8.2)

**Modified:**

- `src/readiness/jcs.ts` (lone-surrogate detection; guarded string/key
  serialization)
- `src/readiness/verify.ts` (JCS-canonicalization failure mapped to
  `invalid_signature` via a local `try`/`catch` around `jcsUtf8Bytes`)
- `app/components/ReadinessNotice.tsx` (ready-branch body paragraph no
  longer contradicts `capturePermitted=true`)
- `src/formal/providerGateModel.mjs` (`DECLARED_GATE_ACTIONS` widened to
  every declared action; `runProviderGateModel` returns
  `reachedPermittedState`)
- `tests/jcs.test.ts` (lone-surrogate regression tests)
- `tests/readiness.test.ts` (lone-surrogate-in-signed-field regression
  test)
- `tests/readinessNotice.test.tsx` (ready-state non-contradiction
  regression test)
- `tests/formalModel.test.ts` (strengthened permitted-state assertion;
  new `reachedPermittedState`-tracks-the-model regression test)

No file outside `products/video-call-evaluation-v3/` is touched by this
pass; no `.lockedfiles`-matched path is touched;
`config/test-commands.v2.toml` is unchanged (still not proven necessary
to repair, per §1.1 and §7, re-confirmed by this pass's clean `npm
test`/`npm run lint`/`npm run build` runs).

**Disposition:** all three handed findings are fixed and independently
regression-tested through each finding's real public seam (the pure
canonicalizer/signature-verification pipeline, the real rendered
component, and the real formal-model runner/checker, respectively); no
test was deleted, skipped, or weakened — two existing assertions
(`jcs.test.ts`'s surface, `formalModel.test.ts`'s permitted-state check)
were *strengthened*, and no suppression or lint-relaxation was
introduced anywhere in this pass.
