# Verified facts — MAMBO-4752-12-F1 (typed metrics registry)

Access date: 2026-12-27. Pinned base:
`7462dd005870f996b8069dcb865d2caa68dcaa47` (`git rev-parse HEAD`; working
tree clean apart from the stage-plumbing directory before any edit in this
take). Every `file:line` citation below was read directly from the pinned-base
tree before the deliverable source and test files were created.

## O1 — Deliverable target-path existence or absence

Ticket `Deliverable paths:` block and pinned-base state:

- `products/video-call-evaluation-v4/docs/reports/MAMBO-4752-12-verified-facts.md`
  (this report) — **absent at the pinned base**: `git ls-tree -r --name-only
  HEAD products/video-call-evaluation-v4/docs/reports` listed only
  `MAMBO-4752-05-verified-facts.md`,
  `MAMBO-4752-10-BROWSERSUITE-verified-facts.md`,
  `MAMBO-4752-10-verified-facts.md`, and `preflight-verified-facts.md`.
  Created in this take.
- `products/video-call-evaluation-v4/lib/observability/metrics.ts` —
  **absent at the pinned base**: `git ls-tree -r --name-only HEAD | grep
  observability` listed only repository-root documentation
  (`docs/architecture/adr/ADR-0007-observability.md`,
  `docs/epics/MAMBO-E-01-dashboard-observability-platform.md`,
  `docs/tickets/phase-2/SALSA-2-21-gateway-reachability-observability.md`)
  and no product `lib/observability/` path. The existing product `lib/`
  directories at the base were `capability`, `capture`, `contracts`,
  `provider`, `provider-facts`, `readiness`, `relay`, `session`, and `spend`
  (observed with `find products/video-call-evaluation-v4/lib -maxdepth 2
  -type f`); no `lib/observability` directory existed. Created in this take.
- `products/video-call-evaluation-v4/lib/observability/observability.test.ts`
  — **absent at the pinned base** (the directory did not exist; `git
  ls-tree` over `lib/observability` printed nothing). Created in this take.

Because all three deliverable paths are new, no prior product file content
was edited, replaced, or deleted. The test path is collected by the already
registered Vitest command without any harness edit:
`products/video-call-evaluation-v4/vitest.config.ts:24-29` includes
`lib/**/*.test.{ts,tsx}` (`:26`).

## O2 — Shared metric vocabulary symbols and workspace contracts

- Workspace contract module identity:
  `products/video-call-evaluation-v4/lib/contracts/index.ts:1-8` declares the
  shared compile-time contracts module ("Every contract is declared in one
  place … closed vocabularies"); `:6-7` states it contains no runtime domain
  behavior beyond `noopLog`.
- Metric names: `products/video-call-evaluation-v4/lib/contracts/index.ts:279-292`
  declares the closed `MetricName` union with exactly 13 literals.
- Metric units: `products/video-call-evaluation-v4/lib/contracts/index.ts:294`
  declares `MetricUnit = "count" | "seconds"`.
- Label allowlist: `products/video-call-evaluation-v4/lib/contracts/index.ts:296-303`
  declares `AllowlistedMetricLabels` with keys `reason` (`:297`), `trigger:
  "time" | "spend"` (`:298`), `cause` (`:299`), `outcome` (`:300`), `result`
  (`:301`), and `class` (`:302`).
- Kinds and per-metric label domains:
  `docs/tickets/01a2a98d-6aac-7612-868b-8798da0bc650/spec.md:526-542` is
  the spec observability metrics table ("Metrics (units and alert
  thresholds)") fixing every metric's kind and label domain.

Vocabulary-to-spec cross-check read from the pinned-base tree:

| # | `MetricName` contract line | Metric | Spec kind/unit line | Label domain |
|---|---|---|---|---|
| 1 | `lib/contracts/index.ts:280` | `readiness_blocks_total` | `spec.md:530` counter | `reason` |
| 2 | `lib/contracts/index.ts:281` | `capture_before_readiness_rejections_total` | `spec.md:531` counter | none |
| 3 | `lib/contracts/index.ts:282` | `active_sessions_gauge` | `spec.md:532` gauge (count) | none |
| 4 | `lib/contracts/index.ts:283` | `cutoffs_total` | `spec.md:533` counter | `trigger=time\|spend` |
| 5 | `lib/contracts/index.ts:284` | `stale_acquisition_disposals_total` | `spec.md:534` counter | `cause` |
| 6 | `lib/contracts/index.ts:285` | `stuck_reservations_total` | `spec.md:535` counter | none |
| 7 | `lib/contracts/index.ts:286` | `settlement_latency_seconds` | `spec.md:536` histogram (s) | none |
| 8 | `lib/contracts/index.ts:287` | `recovery_outcomes_total` | `spec.md:537` counter | `outcome` |
| 9 | `lib/contracts/index.ts:288` | `relay_terminations_total` | `spec.md:538` counter | `cause` |
| 10 | `lib/contracts/index.ts:289` | `evaluation_retries_total` | `spec.md:539` counter | `result` |
| 11 | `lib/contracts/index.ts:290` | `invalid_evidence_total` | `spec.md:540` counter | `reason` |
| 12 | `lib/contracts/index.ts:291` | `redaction_rejections_total` | `spec.md:541` counter | none |
| 13 | `lib/contracts/index.ts:292` | `retention_expiries_total` | `spec.md:542` counter | `class` |

Consistency findings:

- The 13 contract `MetricName` literals are the same 13 metrics in the spec
  table, in the same order; no name is invented or renamed.
- Spec counter/gauge units are counts and the contract unit for them is
  `"count"`; the spec histogram unit is seconds (`histogram (s)` at
  `spec.md:536`) and the contract unit is `"seconds"` (`:294`).
- Every spec label key is present in `AllowlistedMetricLabels` (`:297-302`),
  and the spec's `trigger=time|spend` domain (`spec.md:533`) is exactly the
  contract's `trigger?: "time" | "spend"` (`:298`).
- The contract does not declare a separate `MetricKind` type; the three kinds
  are stated directly by the spec table (`spec.md:530-542`). `metrics.ts:53`
  defines the local `MetricKind` union from that table and consumes
  `MetricName`, `MetricUnit`, and `AllowlistedMetricLabels` verbatim
  (`metrics.ts:46-50`); no shared name, unit, or label key is redefined.
- A workspace search for the vocabulary symbols (`MetricName`,
  `AllowlistedMetricLabels`, `settlement_latency_seconds`) found the
  authoritative definitions only in `lib/contracts/index.ts` and the spec
  table; no separate or contradictory vocabulary module exists in the tree.
- No committed contradiction was found between the shared vocabulary and the
  spec table.

## O3 — Registered product test command and runner configuration

- `config/test-commands.v2.toml:103-128` registers the four product commands
  for `products/video-call-evaluation-v4`, in order:
  install `pnpm install --frozen-lockfile --ignore-workspace` (`:114-116`),
  build `pnpm run build` (`:118-120`), test `pnpm run test` (`:122-124`),
  and lint `pnpm run lint` (`:126-128`), all with
  `cwd = "products/video-call-evaluation-v4"`. The comment at `:110-112`
  states the test command runs the committed Vitest suite only and never
  invokes Playwright or downloads a browser.
- Product scripts: `products/video-call-evaluation-v4/package.json:5`
  pins `"packageManager": "pnpm@10.34.10"`; `:9-16` defines `dev` (`:10`),
  `build` (`:11`), `start` (`:12`), `test = vitest run` (`:13`),
  `lint = eslint . --max-warnings=0 && tsc --noEmit` (`:14`), and
  `test:browser` (`:15`).
- Vitest configuration: `products/video-call-evaluation-v4/vitest.config.ts:12-31`
  runs in the `node` environment (`:13`) and includes
  `tests/**/*.test.{ts,tsx}` (`:25`), `lib/**/*.test.{ts,tsx}` (`:26`),
  `app/**/*.test.{ts,tsx}` (`:27`), and `components/**/*.test.{ts,tsx}`
  (`:28`), excluding only `tests/browser/**` (`:30`). The new
  `lib/observability/observability.test.ts` is therefore already collected;
  no harness file was edited.
- Lockfile of record: `products/video-call-evaluation-v4/pnpm-lock.yaml:1`
  (`lockfileVersion: '9.0'`). No dependency entry was added or changed in
  `package.json:17-40` or `pnpm-lock.yaml`; `pnpm install
  --frozen-lockfile --ignore-workspace` succeeded from the committed
  lockfile (§7).

## O4 — `.lockedfiles` intersection status

- `.lockedfiles:5-18` lists the complete protected glob set:
  `contracts/schemas/*` (`:5`), `contracts/tests/*` (`:6`),
  `docs/policies/*` (`:7`), `docs/architecture/adr/*` (`:8`),
  `docs/architecture/reference-architecture.md` (`:9`),
  `docs/critiques/*` (`:10`), `docs/tickets/phase-1/*` (`:11`),
  `.agent/workflows/*` (`:12`), `.github/workflows/*` (`:13`),
  `infra/plane-b/*` (`:14`), `infra/plane-b/sudoers.d/*` (`:15`),
  `.lockedfiles` (`:16`), `.gitignore` (`:17`), and `AGENTS.md` (`:18`).
- **Intersection: none.** The deliverable paths
  `products/video-call-evaluation-v4/docs/reports/MAMBO-4752-12-verified-facts.md`,
  `products/video-call-evaluation-v4/lib/observability/metrics.ts`, and
  `products/video-call-evaluation-v4/lib/observability/observability.test.ts`
  match none of the globs above (the protected `docs/critiques/*` and
  `docs/tickets/phase-1/*` globs are repository-root paths, not the product
  `docs/reports/` directory). No locked file was created, modified, or
  deleted in this take.

## O5 — Fail-closed vocabulary/lock determination and dependency surface

- Required shared vocabulary status: **present and consistent** — the 13
  `MetricName` literals (`lib/contracts/index.ts:279-292`), `MetricUnit`
  (`:294`), and `AllowlistedMetricLabels` (`:296-303`) match the spec table
  (`spec.md:526-542`) as recorded in O2. No symbol is absent or
  contradictory.
- Lock status: **no intersection** (O4), so no lock conflict exists.
- Fail-closed outcome: neither park condition (absent/contradictory
  vocabulary or lock intersection) applies, so the take proceeds and
  implements the registry against the verified vocabulary rather than
  inventing a parallel vocabulary.
- Dependency surface: `metrics.ts:46-50` has the module's only import, an
  `import type` of `AllowlistedMetricLabels`, `MetricName`, and `MetricUnit`
  from `../contracts`; there is no runtime import, no new package, no
  filesystem persistence, and no network/external telemetry call. The
  registry state is process-local `Map`/array memory inside the factory
  closure (`metrics.ts:527-536`); snapshots contain plain data only
  (`metrics.ts:167-169`, `:628-657`).

## 6 — Delivered module contract

- `MetricsRegistry` (`products/video-call-evaluation-v4/lib/observability/metrics.ts:176-192`):
  typed operations `increment` (counter names), `setGauge` (the gauge name
  with a numeric value), `observeSeconds` (the histogram name with seconds),
  and `snapshot`.
- `createMetricsRegistry` (`metrics.ts:527-661`): registers exactly the 13
  metrics from `METRIC_DEFINITIONS` (`metrics.ts:270-349`) using the verified
  vocabulary, with per-metric kinds, units, and label domains.
- `MetricsSnapshot` (`metrics.ts:116-169`): typed per-metric definition and
  series snapshot containing deep copies only.
- Runtime validation in `requireDefinition` (`metrics.ts:388-404`) and
  `normalizeLabels` (`metrics.ts:406-471`) rejects unknown names,
  wrong-kind operations, missing labels, extra labels (including symbol and
  non-allowlisted keys), invalid label values, malformed label containers,
  and invalid gauge/histogram values by throwing `MetricsRegistryError`
  (`metrics.ts:210-219`) before any registry state change. Gauge values
  require non-negative safe integers; histogram observations require finite
  non-negative numbers.
- Snapshot copying: definitions' label domains are cloned
  (`metrics.ts:473-482`), series are freshly built with copied labels and
  observation arrays (`metrics.ts:484-521`), and the metrics array is newly
  built per call (`metrics.ts:628-657`).

## 7 — Executed verification record

Executed from `products/video-call-evaluation-v4` after creating the module,
its colocated suite, and this report:

- `pnpm install --frozen-lockfile --ignore-workspace` — succeeded from the
  committed lockfile; no dependency added.
- `pnpm exec vitest run lib/observability/observability.test.ts` —
  `Test Files  1 passed (1)`, `Tests  21 passed (21)`.
- `pnpm run test` — `Test Files  19 passed (19)`, `Tests  1059 passed
  (1059)`.
- `pnpm run lint` — `eslint . --max-warnings=0 && tsc --noEmit` passed with
  no warnings or errors.
- `pnpm run build` — Next.js 16.5.3 production build compiled successfully,
  TypeScript check finished, and static pages were generated.

Acceptance/bar-intent notes for this member:

- Registration is asserted through `createMetricsRegistry().snapshot()`
  against the exact 13-name/kind/unit/label-domain oracle
  (`observability.test.ts:284-334`), not by reading a constant.
- Every required counter, the gauge, and the histogram is exercised through
  its public operation (`observability.test.ts:380-490`), with series
  isolation and aggregation asserted from snapshots.
- All rejection classes are exercised with a seeded registry and every
  rejection asserts an unchanged snapshot before/after
  (`observability.test.ts:514-810`): unknown names (`:515-538`), wrong-kind
  operations (`:540-579`), missing labels (`:581-596`), extra labels
  (`:598-667`), invalid label values and malformed containers (`:669-743`),
  invalid gauge values (`:745-767`), invalid histogram values (`:769-794`),
  and the typed error guard (`:796-810`).
- Snapshot isolation is proved by mutating every returned array/object
  (metrics list, definition label domains, series, series labels, histogram
  observations) and observing unchanged live state and unchanged subsequent
  snapshots (`observability.test.ts:813-912`); plain-data/no-reference and
  no-I/O/no-telemetry behavior are asserted at `:914-1027`.
- Static dependency scan over `metrics.ts` asserts the only import specifier
  is `../contracts`, that it is an `import type`, and that no filesystem,
  network, console, ambient-clock, storage, or telemetry API appears in code
  (`observability.test.ts:982-1027`).

## 8 — Scope, locked files, and dependency statement

- Created paths only: `lib/observability/metrics.ts`,
  `lib/observability/observability.test.ts`, and this report. No existing
  product source, test, config, harness, CI, or verification registry was
  edited; no test was deleted, renamed, skipped, ignored, or weakened; no
  lint-suppression attribute was added.
- No new dependency was declared or installed beyond the committed
  `pnpm-lock.yaml`.
- `.lockedfiles` intersection: none (O4). No locked file was created,
  modified, or deleted.
