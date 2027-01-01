# Enterprise gap ledger

Every deliberate scope cut in the n=1 demonstrator, mapped to the enterprise
design it stands in for and the concrete scaling path. This ledger exists so
each cut reads as an engineering judgment, not an omission. Entries cite ADRs
and corpus IDs.

| # | Demonstrator (v1) | Enterprise design | Scaling path | Refs |
|---|---|---|---|---|
| 1 | Restate, single binary, single node | Temporal/managed durable execution, HA, multi-region | Stage logic is engine-agnostic by convention (plain functions over contracts); workflows are simple DAG handlers. Honest cost: engine migration is a real handler rewrite, not a config swap | ADR-0001, SF-DEC-003 |
| 2 | GitHub App installation tokens as a degenerate token broker | Explicit token-broker service computing requester × workload × workflow × resource permission intersection | The `authority` block of the request envelope already carries requested scopes + TTL; broker replaces the minting call site only | ADR-0004, SF-DEC-005 |
| 3 | Secrets in macOS Keychain + gitignored `.env` | Vault/KMS with rotation, audit, and envelope encryption | Secret access already flows through one config module; swap backend | ADR-0004 |
| 4 | macOS plane isolated by a dedicated worker OS user with its own Keychain (factory keys and signing identities inaccessible to agents); unsigned simulator-only builds by default | Dedicated macOS build fleet (MDM-managed or VM-isolated via Tart) with managed signing infrastructure | Plane capability registration is already explicit; swap worker host, contracts unchanged. The Tart path is a **scheduled replacement** with adoption triggers recorded in ADR-0005 (first of: dedicated/second macOS host; any plane-B conformance-gate failure in operation; plane B graduating beyond single-operator dogfooding) | ADR-0004, ADR-0005 |
| 5 | Policy engine as versioned Rust rules + data tables | OPA/Cedar-class policy service, org-wide policy distribution | Policy decisions are already recorded as versioned evidence entries; externalize evaluation behind the same decision record | docs/policies/risk-tiers.md, SF-Q-008 |
| 6 | Context = repo-local (checkout snapshot + conventions files) | Governed context fabric: indexes, registries, ACL-correct retrieval, freshness SLOs | Corpus itself warns against premature knowledge graphs; context acquisition is a stage input, so a retrieval service slots in as a new artifact producer | SF-DEC-007, SF-Q-011 |
| 7 | CLI-agent fine-grained cost enforcement by post-hoc reconciliation (preventive control for non-gateway agents = expected-case admission + turn/wall-time caps; the per-call input-exact check and output clamp require gateway routing) | All model traffic through gateway, per-call preventive enforcement | Vendor support for proxy configuration is improving; reconciliation code becomes verification | ADR-0006 |
| 8 | Single human = requester, approver, and sampler (separation enforced only between bot and human) | Role separation across requester/approver/security/steward with directory-backed identity | Roles are already distinct fields in envelopes and policy; n>1 means filling them with different principals | ADR-0004, §3.16 |
| 9 | Two execution planes, one operator's hardware | Landing-zone planes per cloud/region/data class with placement policy | Plane capability matching and "no silent fallback" are already the scheduling contract | ADR-0005, SF-DEC-001 |
| 10 | Evidence store = tamper-evident Postgres (insert-only role grants + factory-wide SHA-256 hash chain over a gapless serialized counter) + JSON artifacts | WORM/immutable evidence service with external anchoring, retention schedules, legal hold, region pinning | Evidence envelope schema is the stable contract; hash-chain heads can be externally anchored without storage redesign | ADR-0007, SF-DEC-008, SF-Q-017 |
| 11 | No cache in model gateway | Policy-aware caching with ACL/freshness keys | Deliberate: corpus flags poisoning/ACL risk; add only with measured win | ADR-0006, §3.6 |
| 12 | Eval datasets seeded from sampling floor only | Dedicated evaluation service, adversarial suites, drift detection | Sampling labels are already schema'd as evidence; an eval service is a consumer, not a redesign | §3.10, SF-CON-008 |
| 13 | Static per-stage tool allowlists | Learned tool router over a dynamic MCP catalog | Allowlist field already in stage contract; a router is a smarter producer of the same field | ADR-0008 |
| 14 | Repo-map context from tree-sitter symbol index | Governed retrieval with cross-encoder reranking, freshness SLOs, ACL-aware indexes | Context-snapshot artifact interface is the slot; reranker replaces/augments the map producer | ADR-0008, SF-DEC-007 |
| 15 | Strong models everywhere; distillation deferred | Teacher→student distilled task models for high-volume cheap stages (intake classifier first) | Sampling-floor labels accumulate the training set as a side effect of normal operation | ADR-0008, docs/policies/risk-tiers.md |
| 16 | 14-day trace retention, single-node Tempo/Prometheus | Centralized observability with region pinning, legal hold, retention schedules per data class | Evidence store already carries the audit burden, so telemetry retention is a tuning knob, not a redesign | ADR-0007, SF-Q-017 |
| 17 | No general network egress enforcement on the macOS plane (plane A has a forward-proxy allowlist; plane B default-denies `fab-worker` all loopback and host-local destinations with two enumerated allows — the scoped model-gateway port and a documented local-fixture port range for in-suite mock servers; internet egress stays open because Xcode stages fetch packages). Direct-provider and subscription-auth agents are forbidden on plane B | Per-host egress filtering (PF rules / network extension) or VM-isolated builders with a proxy-only route | Bounded in v1 by plane B's allowlisted stage types, per-stage model credentials, one-shot submission tokens held only by the worker UID, recurring PF conformance checks, and no standing secrets in agent context; Tart VM path (entry 4) adds the full egress control point | ADR-0005, ADR-0006 |
| 18 | Subscription-billed agent usage (e.g., Copilot CLI) carried as `subscription-imputed` cost with a recorded imputation method | Enterprise seats/committed-use contracts with provider-reported usage APIs reconciled to invoices | Accounting class is already a first-class envelope field; better provider reporting upgrades the label, not the schema | ADR-0006 |
| 19 | Plane-B agent isolation is **user-space, on a shared host**: worker (`fab-factory`) and agent (`fab-worker`) are separate UIDs; one-shot submission tokens never leave worker memory; an inter-stage janitor bounds processes with an Xcode-sized `maxproc`, stops before killing, clears cron/`at` before artifact collection (flagging planted entries as security events), resets launchd/home/workspace, and verifies every postcondition; agents spawn with `env -i` + direct exec; hostile artifact collection uses confined no-follow opens, ownership/type/link/count/size checks, bounded copy, and escaped labels. Canonical janitor/sudoers sources are T3-locked in-repo and host drift plus PF/credential/sudo/janitor/artifact behavior are recurring conformance gates (ADR-0005). Residual, stated adversarially: within a stage the agent controls its own output bytes (the designed trust boundary); across stages isolation remains **conditional** on these verified user-space controls, and any local privilege-escalation vulnerability defeats all of them at once | Hypervisor boundary: agent in an ephemeral VM (Tart) with a fresh image per stage and a proxy-only network route | The worker/agent contract (dispatch, artifact upload, token semantics) is unchanged by moving the agent into a VM; entry 4 is the structural fix — now a scheduled replacement with explicit adoption triggers (ADR-0005 Alternatives) — and this entry is its motivation | ADR-0005 |
| 20 | Evidence writes are factory-wide serialized through a single `chain_head` row lock (the gapless-counter design, ADR-0007) — a deliberate throughput ceiling of one evidence insert at a time | Sharded hash chains (per-repo or per-plane) with periodic cross-links, or a merkle-batched log (e.g., transparency-log style) sustaining high write rates | Chain metadata are store columns, not envelope fields, so resharding changes the storage layer only; `verify-chain` grows a shard-walk, contracts unchanged | ADR-0007 |
| 21 | GitHub cannot enforce per-tier review: branch protection/rulesets are per-branch and merge bypass is all-or-nothing per actor. v1 keeps required review on unconditionally (the App holds no bypass; GitHub enforces separation of duties for every tier). Activating T0 auto-merge grants the merge actor bypass and moves review enforcement for bypass merges to the factory policy engine, tripwired: a bypass merge with tier ≠ T0 or no policy-decision evidence is a security event — bypass revoked, merge reverted, ratchet frozen | Merge queue with a policy-gated bypass service, or a dedicated merge App whose bypass grant is governed by change management | The policy-decision evidence and the tripwire query already exist in the envelope; the bypass grant itself is one reversible ruleset edit made only when the ratchet earns it | ADR-0004 |
| 22 | "Page the operator" = fail-closed action + local notification to the sole operator; no alerting infrastructure exists or is claimed | On-call alerting (PagerDuty-class) with escalation policies, dedup, and delivery guarantees | Every paging site is fail-closed first, so alert delivery affects time-to-notice, never safety; OTel metrics (ADR-0007) are the standard integration point when a second operator exists | ADR-0007 |
| 23 | Plane A per-stage egress allowlists live in versioned plane configuration (`config/plane-a.toml`) keyed by stage name, because the frozen stage-contract.v0 schema carries no egress/domain-allowlist field (`tool_allowlist` is MCP tool mounting per ADR-0008, not network policy) | Contract-carried egress declaration: a future stage-contract version names each stage's permitted destinations, so network policy travels with the stage contract and is reviewed/approved as contract data | The enforcement mechanism is unchanged — the per-stage forward proxy already renders its policy from a per-stage-name lookup; a contract-carried field replaces the config-table lookup at the same call site (`sandbox::allowlist_for`), and the versioned config table remains as the operator override/floor | ADR-0005, SALSA-2-09 |
| 24 | Scoped two-tier repo map (`repomap.v2`): repo-wide file skeleton plus symbol detail only for the request's declared target paths, computed structurally from the checkout at snapshot time | Real code-index service at enterprise/monorepo scale: tree-sitter/SCIP symbol graphs or embedding retrieval behind ACL-aware, freshness-governed indexes | Any replacement must preserve the property this design relies on: what the planning model saw is a digest-addressed, reproducible artifact on the evidence chain. Nondeterministic retrieval that cannot be replayed is not an acceptable scaling path without an equivalent evidence mechanism | SALSA-2-16, ADR-0008, SF-DEC-007 |
| 25 | Static n=1 identity model (`config/identity.v1.toml`): a reviewed, versioned file declares every principal and its role grants; verbs enforce fail-closed grant checks and the consistency checker reconstructs each historical grant's action from evidence chronology. No cryptographic authentication — the CLI trusts the `--approver`/`--by` string after validating it against the declared set | Workload identity + human SSO: OIDC-federated principals (e.g. SPIFFE/SVID for services, IdP-backed operators), short-lived credentials, and signed approval actions so the actor is authenticated, not asserted | The enforcement seam is already a single `IdentityPolicy::require(principal, action)` call at every verb; swapping the static file for an IdP-backed token verifier changes the policy loader, not the verbs, the refusal semantics, or the evidence schema. The checker's chronology reconstruction (N4a) is authentication-agnostic and survives unchanged | SALSA-2-06, ADR-0004 |
| 26 | No PII/PHI scrubbing of intake inputs: tickets are operator-authored Markdown in the factory's own repo; no regulated data exists in the n=1 deployment | Intake scrub pipeline: PII/PHI detection and redaction on tickets/comments before prompt assembly, BAAs with model providers, data-residency enforcement per contract | Intake is a single seam (`intake-classify` consumes the request envelope); a scrub stage slots in front of prompt assembly without touching stage contracts. Until then the control is procedural: operator authors every ticket | Audit 2026-11-29 row 1.11 |
| 27 | No eval pipeline: prompt/skill/routing changes ship gated only by the critique gate and human review; no golden set, no adversarial evals, no deployment gates | Curated golden set of historical tickets with known outcomes plus adversarial cases (injection, delete-only diffs, secret-bearing diffs), run as a deployment gate on every prompt/routing/model change | Sampling-floor labels and the evidence chain have been accumulating labeled outcomes since Phase 2; they are the golden-set seed. Phase 4 precondition — consuming them requires only a harness, not new instrumentation | Audit row 2.8, ledger #12 |
| 28 | Single model provider per route, fail-closed on outage; vendor migrations are manual routing-table bumps | Automated fallback providers per route plus a written deprecation/migration playbook rehearsed per vendor | Routing is config-only (`config/routing.v2.toml`), so fallback is a routing-policy feature, not an architecture change; the attribution pipeline already stamps routing-table versions for auditability of swaps | Audit row 3.3, ADR-0006 |
| 29 | No per-team rate limits or scoped budgets, no local-AI-tool governance: one operator, one repo, one budget | Scoped internal keys per team/service with isolated budgets and rate limits at the gateway; seat telemetry and MDM policy for local agents | The gateway already meters per-request with admission control; per-principal scoping extends the existing budget module keyed by the identity registry (#25) once n>1 principals exist | Audit rows 3.4/3.8, ADR-0006 |
| 30 | Factory runs in a single local environment; changes to the factory are tested only by its own DoD and dogfood runs | Isolated dev/staging/prod for the factory itself, IaC-managed, with a promotion pipeline matching product-grade rigor | The compose stack is already fully declarative and secrets-externalized; a staging instance is a second compose project with its own stores. Deferred until the factory serves users other than its builder | Audit rows 3.9/3.10 |
| 31 | Model independence is a supported seam, not a certified configuration: the factory operates against any endpoint speaking the pinned OpenAI-compatible chat wire profile via config-only routing, but convergence quality is demonstrated only on the frontier-class models in the routing history | Certified model matrix: named self-hosted/local models (vLLM/Ollama-class) validated against the golden set with published convergence, escalation, and cost-per-accepted-outcome rates before being recommended for factory duty | Weak models degrade gracefully by construction (escalation and budget exhaustion, never bad merges — every gate is fail-closed), so certification is an economics question, not a safety question; it is sequenced behind the eval pipeline (#27), which provides the measurement harness | ADR-0010, ADR-0006, audit row 3.7 |
| 32 | Defect repair on the factory's own codebase has twice been performed by the supervising architect directly on main (E3-04 flaky test, E3-05 toolchain-skew lints) — a lane that exists only while the project has a supervising architect. Operator ruling 2026-11-29: that lane is closed; the architect is scaffolding, not a runtime component, and no design may assume its long-term involvement | Self-healing remediation loop: a red CI run on main (or any gate failure outside a pipeline run) is itself an intake source — an authenticated outbound poller files a remediation request, the factory plans, builds, and publishes the fix through the same gated pipeline, and the operator's only touchpoint is the ordinary review/merge of the resulting branch/PR | Every component already exists: CI status is observable by outbound polling (the same zero-inbound posture as W2 issue intake, ADR-0010 §6), the intake/plan/build/publish verbs are built, and the fix workload is ordinary ticket execution — the loop is a new intake producer, not a new pipeline. Until it is built, defect remediation is operator-submitted as a normal ticket and factory-authored; never architect-authored | ADR-0010, escalations ledger E3-04/E3-05 |
| 33 | Every merge is performed by the operator after manual review — correct while the review stages are scaffolding, but a human-per-diff bottleneck makes the factory a harness. Operator ruling 2026-11-29: the operator defines the criteria under which SALSA merges a change itself; the evidence bar scales with blast radius and reversibility | Policy-gated autonomous merge: a deterministic blast-radius × reversibility classifier assigns each publication a merge tier; per-tier evidence requirements (deterministic verify verdicts, adversarial review go, dry-run/rehearsal proof, migration presence raising the tier) are operator-authored policy; the factory merges when the bar is met and escalates when not, recording the decision and its evidence in the chain | Same policy engine generalizes to enterprise change management: CAB-by-exception, deployment rings, progressive delivery with automated rollback criteria; the classifier's inputs (paths, contracts, migrations, external surfaces) map to a service catalog's ownership and criticality metadata | Operator ruling 2026-11-29 (escalations ledger); scoped as W2 item 3 by SCOPE.md Amendment A4 (2026-11-30, auto-merge non-goal overridden); governing ADR owed before the ticket |
| 34 | Merging a change to a deployed service (intake, planning-endpoint) does not deploy it: service binaries are baked into Docker images at build time, and the post-merge operational step only restarted containers — both running images were two days and nine merges stale before E3-08 surfaced it. Merge and deploy are separate, manually correlated acts | Merge implies redeploy: the pipeline knows which crates a merge touched and which deployed services embed them; an ops verb (`salsa deploy` or a post-merge stage) rebuilds exactly the affected images, health-checks the new containers, and rolls back to the prior image on failure — recording build digest, deploy time, and health outcome as evidence | Standard enterprise shape: CD pipelines keyed on artifact provenance (which commits are inside which image), progressive rollout, automated rollback on health regression; the image digest in the evidence chain is the same provenance link an enterprise SBOM/attestation system provides | E3-08 (escalations ledger); gap #32 (self-healing ops loop) |
| 35 | The runs index (SALSA-3-17) made a structural truth visible: every converged plan sits in `awaiting-ratification` forever, because plan consumption — dispatching builders against a converged plan — happens outside the factory (architect-operated worktrees and background agents), leaving no grant/consumption evidence. The plan→build seam is the last un-evidenced handoff in the pipeline | In-factory execution loop: ratifying a converged plan creates a digest-bound grant; the build is dispatched, supervised, and evidenced by the factory itself (W2's execution loop + poller intake), so a plan transitions awaiting-ratification → in-flight/execution-dispatched → terminal in the index without any out-of-band act | The index already derives these states from evidence (the sub-statuses exist and are tested); only the producer is missing. This is W2 scope — the observation quantifies its value: as of 2026-11-30 every one of the ~40 historical converged plans shows the gap | SCOPE.md §W2 (item 2 per Amendment A4, 2026-11-30); SALSA-3-17 exit note; gap #32 |
| 36 | The factory's durable stores (evidence chain, CAS artifacts, intake/approvals/attribution, Restate state) lived in Docker named volumes inside one desktop VM with no backup of any kind; a VM disk reset on 2026-11-30 destroyed the entire live evidence chain (E3-09). Hash-chaining gives tamper-evidence, not permanence — the chain's durability claim was never true | Backup/DR as first-class factory scope: scheduled logical backups (pg_dump or WAL archiving) of the factory database shipped to storage outside the VM/host failure domain, restore drill proven by test, backup verification wired into the alerter (a check that fires when the latest backup is stale or unverifiable), and documented RPO/RTO. Enterprise shape: PITR, cross-region replicas, and periodic chain re-verification against the restored copy | The evidence chain is append-only and single-writer, making it the easiest possible database to back up consistently; the alerter (SALSA-3-20) already provides the staleness-alarm seam. The git repo already proves the complementary half: every human-readable report survived because it lives in version control — the DB needs the same off-host property | E3-09 (escalations ledger); audit rows 3.9/3.10; alerter exit note; scoped as W2 item 1 by SCOPE.md Amendment A4 (2026-11-30); **remediated for the deployed topology by SALSA-3-23 (2026-11-30)**: interval pg_dump to host bind mount outside the VM failure domain, per-dump restore-into-scratch + clean chain verification before counting, manifest + retention, alerter `backup_stale`/`backup_verification_failed` checks, restore drill with recorded RPO 6 h / RTO <1 min (exit note §7). PITR + cross-region remain the enterprise shape |
| 37 | The execution plane's target-repository checkout (`SALSA_CHECKOUT_ROOT/<owner>/<repo>` inside the `planning-checkouts` volume) was seeded by hand during SALSA-2-15 ops and never documented or automated; the planning-endpoint entrypoint re-seeds only the planning checkout. The E3-09 VM reset silently destroyed it, and the first in-factory member dispatch (SALSA-3-25-D1, 2026-12-01) escalated at provisioning with `git clone failed: repository does not exist`. Because an escalated member permanently parks its plan (3-24 fail-closed semantics), the undocumented ops dependency burned an entire converged plan ($0.59) | Workspace provisioning is declarative and self-healing: the execution checkout is created/refreshed by the same entrypoint (or on-demand fetch) that pins the planning checkout, so no manual seeding exists to forget, and environment loss degrades to a startup cost rather than a dispatch failure | One-line entrypoint extension (clone `SALSA_REPOSITORY_ROOT` into the `<owner>/<repo>` path when absent, mirroring the existing planning-checkout block); until it lands, the re-seed command is recorded in the 3-24 operator runbook | E3-09; SALSA-3-25-D1 escalation disposition (evidence seq 10, request 01a22f02-7d83-70e6-801b-47d50b7aeb18); SALSA-2-15 exit report |
| 38 | The execution plane accepts only commit-producing members: the acceptance contract requires a workload commit beyond the pinned base, but the planning pipeline reliably decomposes tickets discovery-first with explicit no-commit members. The first real in-loop execution (SALSA-3-25, request `01a22f13-e055-7294-835b-4c7967fbf85b`, 2026-12-01) deadlocked exactly there: the agent obeyed the plan's "no commit occurs in this member", the machinery correctly escalated ("workload produced no commit beyond the pinned base"), and $2.04 + a whole converged plan were burned on a structurally impossible member. Plan contract and execution contract disagree about what a member is | Evidence-only member support: a declared member kind whose accepted result is its evidence record (result tree = pinned base, publication skipped), so discovery/validation/read-only members execute first-class; planner and executor share one member-capability vocabulary enforced at convergence time, not at dispatch | Near-term mitigation is contractual: tickets rule that every member commits its deliverable (SALSA-3-25 §6 Amendment is the template). The capability itself is a sequencer + admission change scoped like a small W2 ticket | SALSA-3-25 §6 Amendment; 3-24 exit note capability boundary; escalation dispositions seq 10/16/21 + the structural one following |
| 39 | The repository's committed `AGENTS.md` still carries Phase 1-era instructions (one `SF-1-NN` ticket, reports only under `docs/reports/phase-1/`, `SF-1-NN:` commit subjects). The first sandboxed member to actually start work (SALSA-3-25-1, request `01a22f27-49fc-7546-8173-33c370aeba62`, 2026-12-01) read it, correctly ruled the factory-supplied Phase 3 stage ticket a violation of binding repo instructions, logged the conflict to the Phase 1 escalations file, and refused to commit — escalating in 19 s for $0.13. Repo-committed agent instructions and the factory's stage-input contract were never reconciled, and the stale file is itself T3-locked so no agent could fix it | `AGENTS.md` is phase-agnostic: it defines the permanent instruction hierarchy (stage-supplied ticket is authoritative for scope, deliverable paths, and commit subject; repo file holds only invariants like locked files, DoD commands, and trailer bans) and is regression-tested — the sandbox smoke or admission check verifies the committed instructions do not contradict the stage-input contract | Instruction files are config: enterprises version agent instructions alongside the pipeline contract and lint them against it in CI; an instruction/contract contradiction is a build-time failure, not a $-burning runtime escalation. The agent's refusal was correct fail-closed behavior — the system owed it consistent instructions | Escalation disposition seq 31 (request `01a22f27-49fc…`); workload transcript (escalation appended to `docs/reports/phase-1/escalations.md` by the sandboxed agent); `.lockedfiles` (AGENTS.md entry); T3 AGENTS.md replacement pending operator approval |
| 40 | The factory observes its evidence chain but not the ground it stands on: host disk reached 99 % (a 15 GB `.tmp` build worktree from a phase-2 ticket outlived its ticket by two phases; 12 GB cargo target) while the Docker VM independently filled its 32 GB cap with 16.7 GB of build cache from three uncapped sandbox-image rebuilds in one day (postgres add, E3-09 rebuild). Docker crashed failing to rotate its own logs, killing the in-flight SALSA-3-25-01 member's stage containers (2026-12-01). No alert fired at any point; discovery was the crash itself. **Correction (post-analysis, 2026-12-01):** both engine crashes were HOST-disk exhaustion (the failing writes were to Docker's host-side logs); the VM's raw file held only 6.9 GB of real allocation. The dominant transient consumer is the per-stage execution workspace — a host bind mount carrying a cold full-workspace Rust debug build (12–18 GB), destroyed at stage end. Remediated in the sandbox image: CARGO_INCREMENTAL=0 and CARGO_PROFILE_DEV_DEBUG=0 roughly halve the footprint | Resource headroom is an alerter check like any other: host free-space %, Docker VM utilization, and build-cache size emit yellow alerts days before exhaustion (the SALSA-3-20 alerter seam already exists — same lesson as E3-09/backup staleness: unobserved infrastructure fails silently). Mechanically, every producer bounds its own exhaust: `build.sh` prunes build cache to a cap after each build, and scratch worktrees are deleted in the ticket-closure pass that flips status | Standard enterprise shape: node-level disk pressure alarms, image GC policies, bounded CI caches; a platform that schedules work onto a disk it does not monitor will always discover exhaustion as an outage. 3-23 backups held: the crash risked availability only, not the evidence chain | Engine crash 2026-12-01; gap #36/E3-09 (same unobserved-infrastructure class); build.sh cache cap + runbook hygiene rules (ops commit); alerter disk-headroom check queued as builder ticket after 3-26 |
| 41 | Toolchain contract skew between repo and execution image: E3-05 pinned `crates/rust-toolchain.toml` to `channel = "1.100.0"` (2026-11-29) while the plane-a sandbox image still shipped rustc 1.95.0 with a stable-channel symlink designed for the older `channel = "stable"` pin. Agent stages masked the skew (the image profile exports RUSTUP_TOOLCHAIN in login shells), but the deterministic test stage execs cargo as direct argv — rustup honored the repo pin, attempted a static.rust-lang.org channel sync, the stage proxy correctly refused it, and every deterministic test stage failed in ~1.5 s. Discovered inside execution attempt #8 after $3.94 of fix-loop spend (request `01a22f40-e6c2…`, 2026-12-01) | The toolchain pin is part of the stage contract and is verified at image build time, not runtime: the image build probes the shell-free exec path against the repository's actual `rust-toolchain.toml` (done — build.sh stages it into the context; a skew now fails the build), and a repo change to the pin triggers an image rebuild in the same change set. Enterprise shape: toolchain provenance is an admission-checked input, and CI rejects a toolchain-pin change that does not update the execution-image pin | Same class as gap #39 (committed contract files diverging from factory-supplied context, discovered at runtime for money): environment contracts must be linted against each other at build/CI time. The masked/unmasked split (login-shell env vs direct argv) is the sharp edge — stages must see one consistent toolchain | E3-05 (toolchain pin commit `6af22e4`); escalation disposition seq 46 (attempt #8); Dockerfile.sandbox toolchain-probe comment; gap #39 |
| 42 | The factory-wide daily spend ceiling fired mid-execution on the heaviest dogfood day (2026-12-01 UTC: nine planning runs + two deep fix-loop executions): a fix-stage facade registration was refused at $48.60 of $50.00 and the member escalated one substantive fix short of completion. Contributing: terminally parked/escalated requests strand their unconsumed reservations until UTC day rollover — deliberate fail-closed v1 design (`crates/model-gateway/src/ledger.rs`), but ~$20 of the day's $34.65 standing reservation belonged to requests already permanently parked, so the ceiling bound was consumed by dead requests rather than live spend (escalation seq 51, 2026-12-01) | Terminal request states (parked plan, dispositioned escalation, completed execution) release their standing daily-ledger reservation at settlement, not only at UTC rollover; the ceiling then reflects live exposure. Operator ceiling adjustments remain the designed relief valve (policy version bump in routing.v2). **Operator ruling 2026-12-01: the stranding is a design defect, not acceptable fail-closed behavior — remediation ticketed as SALSA-3-28 (release at stage settlement) after a second same-day ceiling outage (seq 75)** | The ceiling worked exactly as designed — a runaway day was bounded to a known amount, fail-closed. The refinement is reservation hygiene, not the control itself: fail-closed accounting that never releases strands budget in dead requests and converts a safety ceiling into an availability cliff near end of day | SALSA-3-04 (daily ceiling); escalation disposition seq 51; `model_gateway_daily_spend` ledger row 2026-12-01 |
| 43 | Publish admission's removed-test-function guard (SALSA-3-05, `crates/gh/src/admission.rs`) counts raw `{`/`}` bytes across each modified `.rs` file — including braces inside string/char/byte literals and comments. `crates/salsa-cli/src/main.rs` on main legitimately counts 1608/1609, so the accepted SALSA-3-25 member was refused at publish ("Rust source has unbalanced braces") and every publication touching `main.rs` is blocked (2026-12-01). The guard never fired before because no prior publication modified a literal-brace-unbalanced `.rs` file | Lexical scans in deterministic guards operate on a literal/comment-stripped view of the source, with fixture-backed tests against the real files they will police; a guard's first validation target is the current repository itself (run the guard over every tracked `.rs` file at CI time so false positives surface at merge, not at publish). Fixed via SALSA-3-27 through the factory's own pipeline — `admission.rs` itself passes the current guard, so no direct-lane bypass was needed or taken | A deterministic guard that lexes a language naively converts valid inputs into fail-closed outages of the whole publish path; the blast radius is every future change to the affected files. Validating guards against the live corpus they govern is cheap and would have caught this at 3-05's merge | SALSA-3-05 (`7bc1b9a`); SALSA-3-25 publish refusal 2026-12-01; SALSA-3-27 |
| 44 | Second false-positive class in the same guard (`annotated_functions`): its test-attribute grammar accepts only the bare lines `#[test]`/`#[tokio::test]` and refuses any other `#[test…`-prefixed line with "unsupported test attribute form". Parameterized tokio attributes — `#[tokio::test(flavor = "multi_thread")]`, `#[tokio::test(flavor = "multi_thread", worker_threads = 2)]` — are legitimate and pre-existing on `main` (model-gateway `live_codex_conformance.rs`, `ledger_postgres.rs`). The accepted SALSA-3-28 member was refused at publish (2026-12-01) because the compiler-surfaced `revoke` call-site edit touched `live_codex_conformance.rs`, whose pre-existing attributes the guard cannot parse. The candidate introduced none of them | Same remediation principle as gap #43, same fix vehicle: SALSA-3-27's scope extended to accept parameterized `#[tokio::test(…)]` forms while continuing to refuse genuinely unknown attribute shapes. The validation lesson repeats verbatim — a guard's grammar must be validated against every tracked `.rs` file in the corpus it polices before it ships | Bounded grammars in deterministic guards accrete false-positive classes one outage at a time unless validated against the live corpus up front; each class blocks publication of every file containing the legitimate form, and the refusing party is the accepted, already-reviewed candidate that merely touched the file | SALSA-3-05; SALSA-3-28 publish refusal 2026-12-01; SALSA-3-27 (extended scope); gap #43 |
| 45 | Every execution provisions a fresh workspace and performs a fully cold Rust build: all ~400 third-party dependencies are recompiled from source before the one changed crate, up to three times per stage (`cargo fmt`/`clippy --all-targets`/`test --workspace`), then again in the deterministic test stage. Cost observed live: 10–15 min of the 20–40 min execution wall time is dependency compilation, and 12–18 GB of transient host disk per stage — the raw material of both 2026-12-01 Docker-engine crashes (gap #40). Nothing about the candidate under test requires it: dependencies are fixed by `crates/Cargo.lock`, which changes orders of magnitude less often than tickets ship | Hermetic dependency pre-bake: compile the full dependency graph into the pinned sandbox image as an immutable layer keyed by the `Cargo.lock` hash (cargo-chef pattern), staged by the existing `infra/plane-a/build.sh` flow and pinned by the same manifest digest already recorded in `config/plane-a.toml` and the evidence chain. Each container gets a copy-on-write view of the warm layer — per-run isolation is preserved because the shared object is immutable. Explicitly rejected: any *mutable* shared cache (bind-mounted `target/`, long-lived sccache volume) — a cache one run writes and the next run reads is a contamination channel into an evidence-chained test verdict | Cold-build cost scales as executions × dependency count and is pure waste past the first build per lockfile revision; at enterprise scale this is the difference between a 3-minute and a 15-minute feedback loop and between bounded and unbounded scratch-disk pressure. Content-addressed compiler caches (sccache with CAS-keyed storage) are the fleet-scale generalization | Dockerfile.sandbox (`infra/plane-a/`); gaps #40, #41; SALSA-3-29 (fix vehicle); operator ruling 2026-12-01 ("no need to rebuild the infrastructure layer for each ticket") |
| 46 | Corpus validation of deterministic guards exists only as operator practice and one ticket's acceptance criterion: across SALSA-3-27 takes 8–11 the AI review stage reliably flagged non-material rustc-invalid-input handling while missing the only material false positive (multiline-string refusal affecting four tracked files) — caught by a manual operator corpus probe. Nothing machine-enforced requires the next guard ticket to repeat that probe; the lesson lives in operator memory and prose | Guard-type tickets are lint-enforced: any ticket whose scope touches a declared guard path (e.g. `crates/gh/src/admission.rs`) must carry an acceptance criterion requiring a repo-resident corpus-acceptance unit test (walk `git ls-files` for the policed file class; assert zero refusals), so the requirement fires at intake, not in review. The corpus test itself then lives in the repo and re-validates every guard change forever via `cargo test` | AI review is a supplement, never the safety net: review verdicts across 11 takes were uncorrelated with the one real defect, while a 20-line deterministic corpus test caught it instantly. Enterprises encode every operator catch as a permanent machine check; a lesson that lives in a human's head is a regression waiting for their vacation | SALSA-3-27 takes 8–11 (escalation dispositions seq 107/112/117/122); gaps #43/#44; SALSA-3-30 (fix vehicle) |
| 47 | The factory is architecturally language-agnostic but instantiated Rust-only. Language-neutral already: the control plane (planning/review/test/publish workflows, evidence chain, CAS, budget ledger, escalations), stage contracts (`contracts/stages/*.json`), and the deterministic test command — declared in `config/test-commands.v1.toml` (`argv = ["cargo","test","--workspace"]`), not hardcoded. Rust-coupled today: the sandbox image (pinned rustc/clippy/rustfmt toolchain), publish-admission guards (`crates/gh/src/admission.rs` parses `.rs` sources and `#[test]` grammar only), dependency scanning (`cargo-deny`; gitleaks is language-neutral), ticket DoD conventions (`cargo fmt/clippy/test`), and the image-build toolchain-skew probe (`rust-toolchain.toml`) | Per-language execution profiles selected per repository/ticket: a profile = pinned sandbox image + declared deterministic test argv (the `test-commands` config already models this) + language guard pack + dependency/secret scanner set + DoD template. Guard packs should parse with real grammars (tree-sitter-class parsers) rather than hand-rolled lexers — the entire 3-27 saga (5 takes, ~$20) is the cost of hand-rolling language awareness for ONE language | The factory's correct scope claim is "anything deterministically testable", and the control plane honors it; language coupling is confined to the execution plane's leaves (image, test command, guards, scanners). The scaling trap is per-language guard code: every hand-rolled lexer re-pays the 3-27 false-positive tax, so profiles must budget for grammar-backed tooling from day one | `config/test-commands.v1.toml`; `infra/plane-a/Dockerfile.sandbox`; `crates/gh/src/admission.rs`; SALSA-3-27 takes 5–11; gaps #43/#44/#46 |
| 48 | The deterministic test gate — the factory's one supposedly argument-free verdict — failed probabilistically: pre-existing `scan.rs` tests that write-then-exec fake tool binaries began dying with ETXTBSY (`Text file busy`) once candidates started carrying SALSA-3-27's required corpus test, whose `git ls-files` subprocess forks can briefly hold the fake binary's write FD open at exec time. The latent race killed two otherwise-sound candidates (takes 11 and 15, 2026-12-01/02), in one case overturning a review GO — converting the strongest signal in the pipeline into a coin flip | Deterministic gates are audited for hidden concurrency (temp-file exec, port acquisition, shared mutable state) as part of shipping them, and subprocess-spawning test helpers retry on ETXTBSY as standard practice; a gate verdict that cannot be reproduced twice in a row is treated as a gate defect, never a candidate defect. Fix carried by SALSA-3-27 criterion 9 (the ticket whose required test introduced the interaction) | A flaky deterministic gate is strictly worse than no gate: it spends real money re-running sound candidates and teaches operators to distrust the only verdict designed to be trustworthy. Enterprises quarantine flaky tests out of merge-blocking suites automatically and track them as defects with owners | Test reports sha256:be8dbf72… (take 11), sha256:e600d897… (take 15); SALSA-3-27 criterion 9; field guide §4 |
| 49 | The public category claim ("MAMBO consumes coding harnesses like Claude Code or Codex CLI") exceeds the implementation: exactly one harness is consumable. The Codex path is real and fully governed (checksum-pinned runtime in the sandbox image, shell-free `codex exec` argv, frozen wire profile `codex-rust-v0.171.0-responses-sse-v1` served fail-closed by the facade), but Claude Code has no wire profile, no adapter, and no image pin — the facade would reject its first request as an unsupported shape. ADR-0003's "agent vendors are swappable per stage" is implemented for a population of one, and nothing machine-checked ties marketing claims to shipped capability | A second harness wired end-to-end under the identical governance envelope before launch: frozen Claude wire profile in the facade (SALSA-3-31), then image pin + `claude_exec_argv` adapter + per-stage harness selection recorded in evidence (SALSA-3-32), proven by a dogfood run whose code stage executes on Claude Code | An abstraction with one implementation is a claim, not an architecture — the second consumer is what proves the seam. Enterprises gate launch collateral on demonstrated capability (claims traceable to runs/evidence), because the first prospect who asks "show me" defines the product's credibility | Operator ruling 2026-12-02 (day-one requirement); ADR-0003; `crates/model-gateway/src/wire_profile.rs`; `crates/stage-runner/src/adapters.rs`; SALSA-3-31 / SALSA-3-32 (fix vehicles) |
| 50 | Pipeline observability is run-centric, not work-item-centric, and has a dispatch blindness window. Tracking "where is SALSA-3-27?" requires grepping `ticket_path` across `salsa runs` rows and mentally selecting the latest attempt; some rows carry `ticket_path=unknown` (escalation-created records), breaking even that. Worse, an execution run is invisible to the index and `runs show` until its FIRST evidence record lands — a freshly dispatched run can burn minutes of real model spend while `salsa runs show <id>` returns "request not found" (observed live on take 17, 2026-12-02); the operator's workaround is ad-hoc watcher shell scripts | A first-class work-item view: `salsa status <ticket>` rolling up every run for a ticket (current take, current stage, verdicts so far, cumulative spend, escalation state), index rows written at DISPATCH time with a pre-evidence sub_status, and `ticket_path` populated on every record that can know it. Dashboard gains the same ticket-keyed view. Fix vehicle: SALSA-3-33 | The first question any operator, demo audience, or enterprise buyer asks is "where is my work item?" — and the answer must not require knowing internal request ids or tolerating a blind window. Run-centric observability is how the system thinks; work-item-centric observability is how its users think. The gap was found because the operator himself could not answer the question | `salsa runs` index (SALSA-3-17), run timeline (SALSA-3-18), dashboard (SALSA-3-19/3-22); take-17 "request not found" observation 2026-12-02; SALSA-3-33 (fix vehicle) |
| 51 | A HumanVerdict accept of a review-stage escalation produces an accepted-but-unpublishable request: `request:result-tree:v1` is minted only by a PASSING test stage (`orchestration/src/execution/engine.rs::completion_claims`), and take 17 of SALSA-3-27 escalated at review-hold-exhaustion before its test stage ever ran. `salsa escalation resolve --decision accept` recorded the acceptance (seq 149) but `salsa publish` then fail-closed refused — correctly: no evidence-chained tested tree exists. No sanctioned path can run the test stage on an accepted candidate, so the fully operator-verified candidate (fmt/clippy, 53/53 crate tests incl. live corpus probe, full workspace suite, old-guard publish simulation — strictly stronger than the factory's own test stage) had to be merged out-of-band by the operator (cherry-pick `6f1c2f0` → `67bee9b`, 2026-12-02) | HumanVerdict accept of a pre-test escalation triggers a test-stage-only resume: the accepted candidate's bundle is checked out and the deterministic test stage (and nothing else) runs under the normal engine, minting the result-tree claim on pass so `publish` proceeds through the standard admission path. The operator's verdict replaces the REVIEW gate, never the TEST gate — the machine can and should still earn its own tested-tree evidence | Human override of one gate must not silently void the gates downstream of it: an escalation taxonomy needs a per-stage resume semantics, or every pre-test accept forces an out-of-band merge that breaks the evidence chain exactly where provenance matters most. The publish refusal itself was correct fail-closed behavior — the missing piece is the sanctioned road back into the pipeline | Escalation resolve (seq 149, request `01a23724-3df2…`); publish refusal 2026-12-02; `engine.rs::completion_claims`; operator merge `67bee9b`; disposition content CAS sha256:cb8c65b9…; SALSA-3-39 (fix vehicle) |
| 52 | The publish-admission declaration contract (SALSA-3-05: every modified/deleted test-path file must be declared in `.salsa/deletion-declarations.toml` inside the result tree) is invisible to the agents it governs: it appears in no stage input, not in `AGENTS.md`, and in no ticket template — only in the guard's own source and the 3-05 exit note. The first accepted candidate to legitimately modify files under `tests/` (SALSA-3-28: compiler-surfaced `revoke` call-site edits in `model-gateway/tests/facade.rs`, `live_codex_conformance.rs`, `live_gateway_reachability.rs`) was refused at publish ("guard declaration mismatch", 2026-12-02) for omitting a file it had never been told to produce. The declarations file must live inside the claim-locked result tree, so the omission is unfixable after the test stage: the accepted, tested candidate required an operator out-of-band merge (`1475d33`) | Every machine-enforced output contract is part of the stage input: the publication declaration requirement ships in the stage prompt/contract (and the AGENTS.md replacement already pending under gap #39), and the test stage pre-validates the declarations file against the diff so the mismatch fails CHEAPLY at test time — not at publish, after acceptance, when the tree is immutable | A guard whose required inputs are documented only in its own source converts every first legitimate trigger into a post-acceptance outage. Contracts agents must satisfy belong in the instructions agents read, and should be validated at the earliest stage that can see the violation — the cost of discovering an output contract rises by an order of magnitude at each later gate | Publish refusal 2026-12-02 (request `01a232a2-6154…`); SALSA-3-05 (`.salsa/deletion-declarations.toml`); gap #39 (instruction/contract reconciliation); operator merge `1475d33`; SALSA-3-40 (fix vehicle); gaps #43/#44 (same guard, earlier false-positive classes — this one is a TRUE positive with an invisible contract) |
| 53 | MAMBO is ticket-granular: the machine plans, executes, gates, and publishes ONE pre-authored ticket at a time, while everything above that — product definition, architectural decomposition, the ticket DAG, dependency-aware sequencing, cross-ticket learning, and program-level rollup — lives in the human architect loop. Asked to "build a system with a backend and a frontend," the factory has no front door: the operator must hand-decompose the epic into lint-conformant tickets and hand-sequence the dispatches. The solo-protocol workflows that solve exactly this (`pm.md` PRD authoring, `architect.md` arch spec, `tickets.md` TPM decomposition) exist in `.agent/` but are consumed only by humans, not by the machine | A program layer as the launch feature set (operator ruling 2026-12-02: without it "MAMBO is just an interesting toy"): epic intake → **PM stage** producing an evidence-chained PRD (personas, journeys, P0/P1/P2 requirements with binary acceptance criteria — the `pm.md` contract) → architecture stage → decomposition stage emitting a lint-conformant ticket DAG → DAG ratification (happy-gate + human approval, one gate for the whole program) → dependency-aware durable dispatch with the ready-set derived from evidence → program rollup and disposition feedback into unstarted tickets | Going straight from epic to architect risks building something product-shaped but not product-oriented; the PM stage is where "solve problems, not features" is enforced before any decomposition exists. At enterprise scale the program layer IS the product: ticket executors are commodity; the governed path from business intent to sequenced, evidenced, product-aligned work is what no org can buy off the shelf | Operator rulings 2026-12-02 (launch-blocking; PM stage required); `.agent/workflows/pm.md`, `architect.md`, `tickets.md`; ADR-0012 (design); SALSA-3-34…3-38 (fix vehicles) |
| 54 | Plan admission pins targets by `rev-parse` of the LOCAL `main` branch in the operator-seeded checkout-root clones (`intake::pin_targets`), while the operator's take-cycle refresh ran `git fetch origin` — which advances only `origin/main`, never local `main`. Result: SALSA-3-31 takes 6–8 were admitted against pin `e856858`, 32 commits stale, so the planner read pre-amendment ticket text while the operator iterated on the ticket twice (authorization amendment `0ec45c7`, clean TKT010 rewrite `63d144e`) believing each take tested the new text. Three takes (~$0.72) were dispositioned as ticket-authoring defects when the actual defect was that no ticket revision ever reached the machine. Nothing surfaced the skew: plan output shows request id and tier but not the pinned base, and no check compares the pinned ticket blob against the requester's version | Admission output and plan evidence must carry the pinned base commit and the SHA-256 of every declared ticket blob at that pin, and the CLI must warn (or fail closed under a flag) when the declared ticket's content at the pin differs from the same path at the requester's HEAD — staleness becomes visible at submission, not after failed takes. Checkout refresh is factory responsibility, not operator shell discipline: the seeding/re-seed procedure (gap #37 runbook) must advance the pinned ref itself, and the operator cycle script now does `fetch` + local-`main` advance with the resolved pin echoed into the take log | A pin that silently resolves a stale ref converts every work-order revision into a no-op: the author and the machine were judging different documents, and each failure was attributed to the document the machine never saw. Enterprises bind the work order's content digest into the request at admission so author/machine skew is a detectable submission error, not a forensic discovery three takes and three dispositions later | SALSA-3-31 takes 6–8 (dispositions seq 177/182, take-8 escalation `01a23850-ceba…`); stale pin `e856858` vs rewrite `63d144e`; `crates/intake/src/lib.rs::pin_targets`; gap #37 (checkout seeding); take-9 cycle script fix 2026-12-02 |
| 55 | The daily spend ceiling admits work against `attributed + reserved`, but reservations exist only as the aggregate `reserved_usd` column in `model_gateway_daily_spend`: there is no per-reservation record naming the holding request or stage. SALSA-3-28 releases reservations at settlement, so any stage that never settles — the take-9 sandbox killed by host disk exhaustion as `in-doubt-operation`, plus abandoned planning requests — leaks its reservation into the day permanently. On 2026-12-02 the ledger showed $27.37 attributed + $22.50 reserved = $49.87 against the $50 ceiling with zero factory work in flight; take 11 planned to convergence ($0.81, critique go + happy-gate go) and was then refused admission at the tickets stage (`budget-admission-refused`) and abandoned, discarding the converged plan. The ceiling enforced correctly; the number it enforced against was ghosts | Reservations must be first-class rows (request id, stage id, amount, expiry), not an aggregate: settlement deletes the row, a TTL or the kill/abandon path releases orphans, and an operator verb (`mambo runs spend --release <request-id>` or equivalent) reconciles in-doubt leftovers with an evidence record. Daily headroom then derives from live reservations only, and the admission refusal message can name the holders instead of an unattributable total | Every budget system that reserves before spending needs a reaper for orphaned reservations: crashed workers otherwise convert infrastructure failures into permanent quota loss until the window rolls over. Aggregate-only accounting makes the starvation undiagnosable — the operator cannot distinguish legitimate in-flight commitments from leaked ones, and the only remedies are waiting out the window or unaudited manual ledger edits | Take-11 abandon (request `01a23898-90c9…`, evidence seq 205, `factory-daily-ceiling` measure); `model_gateway_daily_spend` 2026-12-02 row; take-9 in-doubt crash (disk exhaustion, gap #54 adjacent); SALSA-3-04 (ceiling), SALSA-3-28 (release-at-settlement) |
| 56 | Rejected-escalation dispositions never reach the machine: the planning context is repo state only (repomap + declared-path source context + manifests + locked-file register, `crates/context-snapshot/src/lib.rs`), so operator guidance written into a rejection disposition is recorded in evidence and read by nobody. SALSA-3-31 takes 8, 10, and 13 each produced the same defective plan shape — a read-only discovery member whose acceptance criteria prohibit repository modification while the execution contract requires a commit — through a full ticket rewrite that forbids the shape verbatim ("a plan whose code-stage member cannot produce a commit is defective by construction") AND a binding seq-204 disposition quoting that rule. The planner cannot comply because it never sees the disposition, and the rule it does see (in the ticket) is enforced only by probabilistic critique/happy-gate stages, which held the shape in take 11 and passed it in takes 10 and 13 | Two fixes, one per defect: (1) close the loop — the context snapshot for take N+1 of a ticket must include the dispositions of takes 1..N (they are small, hash-chained, and already keyed by ticket), so operator rulings become machine-visible instructions rather than archival prose; (2) deterministic rules get deterministic gates — plan ratification must mechanically reject any plan whose member text prohibits producing a commit (or requires artifacts with no permitted path), the same way ticket lint mechanically enforces TKT rules, instead of hoping a critique model notices | An autonomy loop that records human corrections without feeding them back is not supervised, it is surveilled: the operator believes each ruling steers the machine while the machine replays the same defect at full price. And any plan-validity rule that can be stated as a predicate must be enforced by code, not by a second model reading prose — probabilistic enforcement of deterministic invariants converts policy into dice | SALSA-3-31 takes 8/10/13 (no-commit stage failures, ~$0.22 total), take-11 critique hold (the one catch, evidence seq 205), seq-204 disposition (unread guidance); `crates/context-snapshot/src/lib.rs` (context composition); ticket §1a planning requirement at `63d144e` |
| 57 | The control plane's service registry accepts deployment registration from any process that can reach it: a build-lane agent validating an unrelated ticket started a planning endpoint from its own worktree (stale code at `b78bbdb`, stale $50 ceiling) and registered it with the production Restate, which routes new invocations to the newest deployment. The next real operator plan request (MAMBO-10-01, evidence seq 217) was silently served by the rogue endpoint and refused admission against the superseded ceiling — a production-request hijack with zero authentication, zero environment separation, and no signal beyond a misleading budget defect | Deployment registration is an authenticated, change-controlled operation: registry admission requires a deployment credential bound to the release pipeline; endpoints carry a build provenance attestation (source ref + config digest) checked against the pinned expectation at registration; dev/test instances run against isolated control planes by default, with production ingress/admin ports network-segmented away from workstations and CI | A service mesh where anything that can open a TCP connection can become the production backend is not a control plane, it is a suggestion box: the registry is a privileged write surface and must be gated like one. Equally: the misrouted request FAILED SAFE (refused spend rather than spending against stale policy) only by luck of the ceiling's direction — a stale registration that loosened policy would have passed silently | Evidence seq 217 (refusal served by rogue deployment dp_15tqzI8mnPiG2GROHjA6QQF, registered 22:06Z, deleted 22:2xZ); ledger at refusal: $28.70 attributed + $26.25 reserved vs the rogue tree's $50 vs main's $75; Restate admin `/deployments` (unauthenticated on 127.0.0.1:9070) |
| 58 | Terminal failure reporting is written for the machine, not the operator: `mambo plan` ends with `status=abandoned gate=- evidence_seq=N` and no reason; retrieving the reason requires database credentials or the `evidence` verb plus knowledge of the envelope schema; and the reason itself can be a bare OS error (`No such file or directory (os error 2)`, evidence seq 218) with no failing operation, no path, and no remediation hint. The operator-legibility bar was set by ticket lint (TKT rules print the violated rule, the line, and the fix) and nothing downstream of intake meets it | Every terminal outcome carries an operator-readable reason inline: the CLI watcher prints the failing stage, its defect strings, and a remediation pointer on the final line; deterministic stages wrap I/O errors with operation + path + likely cause before they enter evidence; the dashboard run view renders the same defect text | A pipeline that records perfect evidence but reports `status=abandoned gate=-` to the submitting human has inverted its audiences: evidence is for auditors, terminal output is for operators, and each needs the failure stated in its own language. Diagnosis of seq 217/218 took database access, hex-decoding a bytea envelope, and source reading — a new user would simply conclude the product is broken | Evidence seq 217 (reason buried: budget refusal invisible in CLI output) and seq 218 (reason useless: bare ENOENT); `mambo ticket lint` as the in-house counterexample |
| 59 | The pin and the materialization read different stores that advance by different mechanisms: intake pins the repository root's current `main`, but context-snapshot materializes the pinned commit from separate checkout clones that only advance as a side effect of operator watch scripts. Any `mambo plan` submitted after a new commit on main fails deterministically with ENOENT (evidence seq 218) until someone out-of-band fetches the clones — the third stale-mirror failure in one day (dashboard image, intake image, checkout clones) | One source of truth per datum: the component that pins a ref is the component that guarantees its materializability — intake either pins from the clone it will materialize from, or the snapshot stage fetches the pinned commit on miss (it has the remote; the commit is immutable); mirror freshness is the platform's job, never a human runbook step | Every mirror in a system is a consistency contract someone must own; a mirror advanced by "whoever happens to run the script" is a time bomb with a human fuse. The deterministic-failure variant here is the kind that reads as "the product is broken" to exactly the audience (new users) least equipped to diagnose it | Evidence seq 218 (pin `7386c9e`, clones at `db3d16e`, ENOENT); gap #54 (prior stale-pin episode); stale dashboard and intake images (same day, same class) |
| 60 | Operational housekeeping lived outside the product: the daily disk sweep (Docker prune + cargo cache cleanup) existed only as a macOS LaunchAgent in one operator's home directory, invisible to the repository. A fresh clone received a factory with no disk hygiene and would rediscover disk exhaustion (which killed a sandbox image on 2026-12-02 and a DoD build the same day) from scratch; Windows, Linux, and cloud hosts had no equivalent at all | Operational jobs are product artifacts: a portable script in `infra/ops/` is the single source of behavior, documented per host class (launchd/cron/systemd/Task Scheduler), with host schedulers reduced to thin shims that call it; on managed runtimes the jobs that do not apply are explicit no-ops. Enterprise form: housekeeping runs as scheduled jobs inside the deployment (cron container, Kubernetes CronJob) shipped with the stack | If an operational job matters enough to run daily, it matters enough to version, review, and ship. Automation that lives in a home directory is tribal knowledge wearing a cron hat: it dies with the laptop and silently never existed for every other deployment | `infra/ops/disk-sweep.sh` + `infra/ops/README.md` (the fix); disk casualties of 2026-12-02 (pruned pinned sandbox image, ENOSPC-killed DoD build); predecessor LaunchAgent now a shim calling the repo script |
| 61 | Ecosystem-blind execution plane with human-gated egress: the plane-A per-stage allowlists (`config/plane-a.toml`) and the sandbox image (`infra/plane-a/Dockerfile.sandbox`) are hardwired to the Rust toolchain (crates.io hosts, rustc only). Any ticket in another ecosystem (npm, PyPI, Go modules) stalls twice: `npm install` hits a squid TCP_DENIED that surfaces as an operator egress disposition, and the container has no Node toolchain at all. Per-run human approval of routine package-registry traffic cannot scale and trains operators to rubber-stamp | Dependency access is declared, not dispositioned: the ticket or stage contract carries an ecosystem declaration; admission maps it to a curated per-tier registry allowlist maintained as reviewed policy-as-data, so approved registries need no human in the loop. Execution-plane images are ecosystem-matrixed (one pinned image per declared toolchain). Enterprise form: all dependency traffic flows through an internal artifact mirror (Artifactory/Nexus class) with scanning and quarantine, collapsing the network allowlist to one host; strongest form resolves lockfiles at plan time, prefetches into CAS, and builds hermetically offline. Human disposition is reserved for destinations outside the curated set | A security gate that fires on every normal build is not a gate, it is a toll booth: it adds latency without adding judgment, and the human behind it stops reading. Approval belongs at policy-authoring time (which registries, which tiers), not at run time | `config/plane-a.toml` `[stage_allowlists]` (Rust-only hosts); `infra/plane-a/Dockerfile.sandbox` (Rust-only toolchain); MAMBO-10-01 (first non-Rust customer ticket, blocked on both); ADR-0005; related: SALSA-2-09 N7 (egress declaration missing from frozen stage contract) |
| 62 | No member retry lineage: once a dispatched plan member's execution escalates, the plan is permanently parked. Accept dispositions only resume at the test stage (meaningless when no patch exists), reject dispositions mark the member dead, and the single-lineage closure model (SALSA-3-24) refuses to re-dispatch an escalated member. A transient infrastructure fault (a stale checkout clone) therefore killed a whole converged plan; the only recovery was resubmitting the ticket and paying for planning again | Escalation dispositions carry a retry verdict: an accountable reject-and-retry disposition opens a new execution take of the same member against the same plan digest, recorded as explicit lineage (take N, predecessor execution id, disposition digest), bounded by a per-member take ceiling. Platform faults then cost one retry, not one plan | A platform whose recovery path from its own transient faults is "start over and pay again" punishes users for infrastructure weather. Retry must be a recorded first-class transition, not a workaround | Execution `01a2393e-9c24` (code-gate escalation from a stale clone, evidence seq 222); `crates/orchestration/src/execution/closure.rs` (escalated member always parks); the accept-refusal message (nothing to test) |
| 63 | The escalation lister crashes on mixed evidence chains: `mambo escalation list` scans every request's latest envelope and fails the whole listing when it meets a schema it does not read (`program-evidence.v0`), so one program-layer chain in the store blinds the operator to all pending escalations | Readers are schema-tolerant by construction: evidence consumers skip or summarize envelopes with unknown-but-valid schema versions and report them as such, never aborting the aggregate view; listing is a per-row fold with per-row error isolation | An audit surface that dies on the first record it cannot parse fails exactly when it is needed most: the operator asking "what needs me?" must always get an answer | `mambo escalation list` failure on evidence seq 215; the program layer introduced `program-evidence.v0` while the lister assumed every chain is `evidence-envelope.v0` |
| 64 | Execution spend is attributed but invisible: the live watch surface counts only the attributions it can tie to the single request id it was asked about, so an execution run that spent real money through the gateway printed `0 completed model calls; $0.00 spent` while `model_gateway_attribution` held the true rows. The operator's only live cost readout under-reports exactly the most expensive phase of the pipeline | Cost surfaces read the attribution store by request lineage (a plan and the execution requests it spawned are one spend tree), and any surface that cannot resolve a lineage says "unattributed" instead of printing zero | Join watch and status queries on request lineage rather than a single request id; alarm when attribution rows exist for an id any surface reported as zero | exec request 01a23945 watch showed $0.00 while the gateway recorded three or more attribution rows (about $0.09) at 2026-12-03 00:19Z |
| 65 | Readers fail closed on vocabulary growth: the dashboard and run index decode evidence envelopes with a closed stage-name enum, so the first envelope containing the new `product` stage rendered as `unreadable-record` and froze the run's queue classification at its last readable state. The operator watched a failed run present as `in-flight / execution-dispatched` with no stop signal; the actual escalation lived on a separate execution request's row. Same family as gap #63 (lister aborts on unknown schema_version) | Evidence readers are tolerant by construction: unknown enum values decode to a tagged raw string and render as-is; per-record decode failure degrades that record, never the containing view or the run's status; dashboards surface terminal state and cross-request lineage (plan to execution) so a failure anywhere in the chain is visible from the submitting request | A factory that grows a new stage must not blind its own observability; write-side vocabulary is governed by frozen schemas, but read-side consumers version independently and must accept a superset. The enterprise pattern is reader-tolerance plus explicit lineage links, so the operator's one question, did my submission stop, has one answer on one screen | Evidence seq 241 (`unreadable-record` on `product`), seq 215 (gap #63); plan 01a23c7e vs execution 01a23c81 split-brain display 2026-12-03; dashboard-hardening lane |
| 66 | Operator-held assets with paid-run discovery: three local assets (planning checkout clone, execution source clone, pinned sandbox image) were deleted by a host disk cleanup, and each absence was discovered only by a failed pipeline run that had already spent planning money (seq 230, 236, 244). The image failure's remedy text was also wrong, advising a rebuild when the image was still present in the local registry and one digest pull restored it | Assets a stage depends on are verified (and where safe, restored) before spend: submit-time preflight names missing clones; sandbox launch pulls the pinned image by digest from the registry before failing; every remedy message names the cheapest sufficient recovery first. The deeper design is factory-owned asset inventory with existence/health checks decoupled from paid runs | An environment that can silently lose assets converts every housekeeping action into a latent paid failure; enterprises pin, inventory, and preflight their build-plane assets so cleanup is safe by default. Self-heal (fetch-on-miss, pull-on-miss) is the same contract gap #59 established for commits, extended to every pinned asset class | Seq 230/236/244 failures 2026-12-02/03; dispositions seq 237/245; gap #59 (fetch-on-miss); gap #60 (housekeeping outside the product); asset-selfheal lane |
| 67 | The dashboard is a read-only observer, not an operator workbench: every accountable action (submitting a ticket, approving a plan, dispositioning an escalation, killing a run, retrieving artifacts) lives only in the CLI, so the surface the operator actually watches cannot act on what it shows. The operator reads a stopped run on one screen and must reconstruct context in a terminal to respond to it; an `escalated` badge carries no reason, no statement of the decision required, and no accountable owner, so the status answers none of the operator's three questions (why did it stop, what must be decided, who must decide it) | The dashboard is the factory's primary operator product: every escalation renders as a decision card (gate, verbatim escalation reason, options with consequences, principal whose verdict is awaited, spend so far); operators submit and watch runs, disposition escalations with the same accountable-principal and evidence guarantees as the CLI (authenticated principal, disposition document, policy-decision record on the chain), download artifacts, kill runs; result trees render as a browsable code view (file tree, per-member diff against the pinned base, per-stage evolution) so reviewing generated code never requires CAS retrieval plus local git surgery. The CLI remains the scriptable/audit path; both are thin clients over one control-plane API so neither can bypass evidence | An operations surface that can show but not act splits one workflow across two tools and doubles the chance of acting on stale context; enterprises converge on a single pane of glass where observation and accountable action share state. Write actions through a UI need the same anti-replay, principal attribution, and evidence discipline as the CLI, which is why this lands as a designed phase, not a bolt-on form | Operator request 2026-12-03 (submit + monitor + disposition from the dashboard); dashboard-hardening lane (read-side artifact links as the first step); gaps #63/#65 (read-side tolerance prerequisites); concrete instance 2026-12-03: escalated run 01a23ccf (MAMBO-10-02 critique gate) rendered an artifact link that resolved to the risk-tier policy artifact (displaying only "T0") instead of the escalation reason, so the operator saw a stopped run with no stated cause until the evidence envelope was decoded by hand |
| 68 | Mid-stage agent work is all-or-nothing: durability points are verified stage terminals (result tree into CAS), so an execution agent that dies mid-stage loses its entire attempt — partial diff, reasoning transcript, and spend — with nothing salvageable and nothing to diagnose. The workspace is host-disk bind-mounted (safe from container loss) but is unverified scratch, and no in-flight signal leaves the sandbox until the stage terminal | Stages stream durable progress without weakening the verification contract: agent transcripts, tool-call logs, and periodic workspace snapshots flow to the evidence/artifact store during execution, marked unverified salvage, never consumable as stage output; a retry of a dead attempt can present the predecessor's salvage to the operator (and optionally the agent) for diagnosis. Heartbeats make a hung or dead stage distinguishable from a slow one on the dashboard | The unit of trust is the verified stage output, but the unit of observability must be smaller: losing the last 19 minutes of a 20-minute stage is acceptable only if you can see why it died and what it was doing. Salvage-not-state is the boundary that keeps checkpointing from corrupting the verification model | `crates/stage-runner/src/execution.rs` (CAS persistence only at stage terminal); `crates/sandbox/src/workspace.rs` (host bind-mount scratch); gap #62 (retry re-arms blind today); transcript-observability queue item |
| 69 | No salvage path for model-class execution failures: when the review gate exhausts its attempts and an accountable human rejects the escalation, the member's result tree (real, partially correct work with enumerated line-level findings) is stranded in CAS, and the only recovery is resubmitting the ticket for a full replan and from-scratch rebuild. Gap #62's re-arm deliberately refuses model-class defects, so quality-gate failures burn everything the gate did not reject | Reject dispositions over model-class failures carry a salvage verdict: land the held result tree as a labeled unverified baseline (never as accepted work), auto-derive a rework ticket scoped to the review findings and pinned to that baseline, and feed the findings forward as first-class input to the next take's code stage. The review gate on the rework run is what verifies the final state; lineage records baseline take, findings digest, and rework run | A factory that discards 95%-correct work because the last 5% failed review wastes exactly the artifact its own quality gate produced: a precise defect list against a concrete tree. Salvage must stay distinct from acceptance — the baseline lands quarantined and unverified, and only a later verified run blesses the result | Execution 01a23c99 (review gate, 3 holds, 7 findings, member 0 of MAMBO-10-01); gap #62 (environment-class-only re-arm); first exercised manually 2026-12-03 (operator-approved salvage of 01a23c99 into a rework ticket) |
| 70 | Product tickets carry no design language: the factory hands code models functional ACs with zero visual direction, so generated UIs converge on utilitarian default-styled markup (the 10-01 baseline shipped a one-line stylesheet) — structurally correct, aesthetically generic. Nothing in the ticket contract, stage skills, or review rubric speaks to visual quality, so review cannot hold on it and the model cannot aim at it | Design is a first-class ticket input and review dimension: product tickets carry a binding style section (palette and type tokens, spacing scale, layout structure, component states, tone words) or reference a versioned design system; the review rubric gains visual-conformance checks against that section; the platform ships a default house style so even unstyled tickets get deliberate, consistent output instead of model-default slop | A model given no style target produces the median of its training data, and the median is slop; aesthetics are a requirement like any other and must be specified, reviewed, and held to. Enterprises encode this as design systems and brand gates, not as hope | 10-01 baseline UI (one-line style.css, bare buttons; operator verdict 2026-12-03: "exactly the kind of AI slop I would expect from a model given no style guidance"); MAMBO-10-02 (first ticket to carry a binding style section); gap #67 (dashboard as product shares the same need) |
| 71 | Infrastructure-caused in-doubt escalations have no re-arm path: when a dispatched stage dies for environmental reasons (the Restate abort-timeout reset killed a fix agent mid-run), the engine correctly refuses to redispatch the in-doubt operation, but `mambo execute --retry` also refuses (its guard admits only `stage-failure (Tooling)` defect classes), accept-resume would skip the held fix and test stale code, and the only recovery is reject plus full ticket resubmission — burning a complete replan for a defect the product never caused | Re-arm admits operator-attested infrastructure defects: an in-doubt marker whose reject disposition attributes the loss to infrastructure (with the incident evidence cited) authorizes dispatching a fresh execution take from the same accepted plan, preserving the planning spend and the critique verdict | An orchestrator must distinguish "the work was wrong" from "the ground failed under the work"; charging a full replan for a platform fault is a cost-of-reliability bug that compounds at fleet scale | Run 01a23d04 (fix stage in-doubt after deployment re-registration reset service timeouts to defaults; reject disposition seq 259; full resubmit required); `crates/salsa-cli/src/execute.rs` re-arm guard; gap #62 (the Tooling-only re-arm this generalizes) |
| 72 | Runtime service configuration lived as mutable admin-API state: Restate inactivity/abort timeouts were patched imperatively at startup, so any deployment re-registration silently reset them to defaults (1m/10m) mid-flight, killing a 17-minute fix stage with zero recoverable output | All runtime service configuration declared in the deployment manifest (now done: `ServiceOptions` on every long-running binding, commit cd783c9), making config survive re-registration by construction; the entrypoint patch remains only as a fallback for pre-manifest engine versions | Configuration applied imperatively against a mutable control plane is state, and state drifts; declaring it at the artifact boundary makes the correct value a property of the deployment rather than of operational memory | Incident 2026-12-03: deployment re-registration at 16:26 bumped service revisions and reverted admin-patched timeouts; run 01a23d04 fix stage aborted at the 10m default; remediated by cd783c9 (manifest-declared 75m, verified surviving restarts) |
| 73 | The review loop budget is one global constant in a frozen stage contract (`contracts/stages/review.v0.json` max_loops=3) with no per-ticket or per-tier override, no operator grant of additional iterations to a visibly converging loop, and no execution re-arm after exhaustion — a loop that went 6 architectural findings → 4 narrow mechanics plateaued one iteration short, and the only recovery was ticket amendment plus full replan | Budget as policy, not constant: risk-tier-scoped loop budgets; an exhaustion escalation whose disposition grants N additional iterations resumes the same take at the fix stage with the granted budget on the evidence chain; re-arm from the same plan when only the ticket's unpinned edges (not its architecture) changed | Fixed iteration ceilings are a cost control, and cost controls need an authorized-exception path; the signal "each round strictly shrinks the finding set" is exactly when one more iteration is cheaper than a replan | Run 01a23d3e (review-hold-exhaustion at 3 holds; findings sha256:fd09f008...; reject seq 266; fifth ticket submission required); `crates/orchestration/src/execution/machine.rs` review_holds check; wiring.rs engine_config (budget read from frozen contract) |
| 74 | Plan-stage gates surface one clarification per exhaustion and offer no answer-in-place: the revise loop converges on all but the hardest residual defect, exhausts, reports only that one, and the operator's answer requires reject plus full resubmission — MAMBO-10-02 burned four planning runs (invented facts, greeting authorization, evaluation-invocation race, acceptance authority) to surface four questions serially at roughly a replan each | Batch and resume: at revise exhaustion the critique emits every residual open question, not only the blocking one; a clarification escalation accepts the operator's answer as a disposition artifact and resumes the same planning run against the amended ticket instead of forcing a replan | An interrogation that asks one question per deposition is billed per deposition; gates already know their full residual question set at exhaustion, and discarding it is pure waste. The same answer-in-place shape serves clarification gates that are working exactly as designed | MAMBO-10-02 runs 01a23ccf, 01a23d34, 01a23d57, 01a23d5f (four serial plan-gate questions, 2026-12-03); docs/reports/program-10/ticket-authoring-learnings.md §4; gap #73 (the execution-side sibling) |
| 75 | Policy auto-approval of converged plans is driven only by the CLI watch loop: risk-tiers.v0 says T0-T2 plan approval is Auto with no human in the loop, and autonomy.rs enforces exactly that — but drive_pending_plan is reachable solely from watch_plan, so a plan submitted with --no-watch (or whose watch process dies) parks at awaiting-ratification indefinitely and a human ends up rubber-stamping a decision the policy already made | Server-side policy driver: the planning workflow itself (or a reconciler inside the factory) applies the risk-tiers plan-approval decision at the pending terminal and chains execution dispatch, so autonomy holds regardless of any client process; the CLI watch loop becomes a pure observer | The enforcement point of an autonomy policy must not live in an optional client-side process; otherwise the system's stated autonomy depends on a terminal window staying open, and the operator experiences a mandatory ratification step the policy explicitly forbids | MAMBO-10-02 run 01a23d6e parked awaiting-ratification after converging (2026-12-03) because it was submitted --no-watch; operator escalated the friction ("I don't want to be in the ratification loop"); crates/salsa-cli/src/autonomy.rs, plan.rs watch_plan |
| 76 | Control-plane code deployment has no version-skew guard between the CLI and the registered service endpoints: the gap-#73 grant feature shipped in the repo and the CLI binary, but the registered ExecutionResumeWorkflow endpoint was a host process started before the feature landed, so the resume submission 400'd on an unknown field (`deny_unknown_fields` doing its job) — and the failure was invisible because ingress accepted the submit, the CLI printed success, and the invocation completed-as-failed in 30ms with the error visible only via Restate introspection | Deployment hygiene plus surfaced failure: (a) endpoint processes expose a build identifier (git SHA) at registration and the CLI refuses to submit request shapes newer than the serving build; (b) terminal invocation failures on factory workflows append a failure evidence record or alert instead of dying silently inside the invoker; (c) one documented restart procedure that rebuilds binaries and bounces every registered endpoint, not just the container one | A durable-execution platform makes failed invocations durable too — durably invisible if nothing reads them back; and a factory whose services and clients ship from the same repo must prove at submit time that both sides speak the same schema, or additive rollouts become silent outages | MAMBO-10-02 execution 01a23d79 fix-resume (2026-12-03): invocation inv_1lXAwDLjuOzu0XDrhfZCHzIuTTQO5EKQUC failed `[400] unknown field granted_review_loops`; rollup froze at resolution-accepted for 45+ min with zero operator-visible signal; recovered by binary rebuild, invocation purge, crash-window re-accept |
| 77 | Quality-rejected executions cannot be re-armed from their converged plan: `execute --retry` (gap #62) is correctly fail-closed to environment (Tooling-class) defects only, so when MAMBO-10-02 execution 01a23d79 exhausted its review-hold budget plus the one-time gap-#73 grant on genuine quality defects, the only path forward was rejecting the escalation and resubmitting the whole ticket through planning — re-running intake, planning, critique, and convergence for a plan that was already converged, approved, and unchanged. | A quality-class re-arm lane: after an accountable REJECT disposition on an execution whose defects are quality-class (not plan ambiguity), permit one fresh execution of the same member from the same converged plan under a new execution request carrying `execution.retry_of`, with a full (not extended) hold budget. The closure layer already models superseding a rejected escalation with one live retry; only the CLI gate restricts it to Tooling-class. | The distinction that matters for re-arm is not *what kind* of failure occurred but *what the failure impeaches*: tooling failures impeach the environment, quality failures impeach the code take, and neither impeaches the converged plan. Forcing a replan to get a fresh code take conflates plan validity with execution quality and taxes every retry with redundant planning spend and a new request lineage that breaks continuity of the program record. | MAMBO-10-02 (2026-12-03): review held 5 times (3 budget + 2 granted), each round on new bounded implementation defects; CLI refused further accepts by design and `--retry` refused the quality-class defect; ticket resubmitted as planning request 01a23def, repeating a planning phase whose output was already converged and approved. |
| 78 | The kill switch has a blind spot for pipeline-dispatched executions: `mambo kill <request>` resolves the target through its durable request envelope in the CAS, but executions dispatched by the `submit` pipeline (rather than `mambo execute`) write no such envelope until their terminal record, so a live, spending execution is refused with "no durable request envelope in the CAS". Operator fallback was a raw Restate invocation cancel plus manual `docker stop`, which leaves no kill evidence record and strands an orphaned `dispatched` operation row and a parent plan run pinned at `execution-dispatched`. | Dispatch writes the execution request envelope to the CAS before the first stage runs, for every dispatch path; `mambo kill` then covers all executions uniformly, and a kill of a child execution also closes the parent plan run's queue state. | The emergency stop is the control an operator reaches for precisely when the system is misbehaving; any dispatch path the kill switch cannot see converts "one command away" into archaeology under time pressure, and the evidence chain loses the one event it most needs to record — a human pulling the cord. | 2026-12-03: execution e8e02778 (MAMBO-10-02 resubmission) needed cancellation to land upgraded stage skills; `mambo kill` refused fail-closed; operator cancelled invocation inv_19weMrVb... via the Restate admin API and stopped sandbox containers by name; no kill evidence exists for it and plan run 01a23def shows in-flight/execution-dispatched indefinitely. |
| 79 | A review-loop grant is consumed by the resume submission, not by granted loops actually running: execution 0cff4ed9's accept carried `--grant-review-loops 2`, the resumed fix stage was refused at facade registration by the daily budget ceiling before any model call, the take escalated again, and the one-per-request grant was spent with zero granted loops executed. | Grants are consumed by use, not by arming: a granted loop that fails before its first probabilistic invocation (budget admission, sandbox provisioning, facade registration) returns to the grant balance, and the escalation record distinguishes "grant exhausted" from "grant never exercised". | Human review-capacity grants are the scarcest disposition in the loop; burning one on an environment refusal forces a full reject-and-resubmit cycle that discards converging fix work and re-rolls earlier stages, multiplying both cost and operator attention. | 2026-12-03: seq 297 accept with 2 granted loops; seq 299 escalated `stage-failure (BudgetDailyCeiling)` at gate=fix with the day's ledger at $73.49 of $75.00; grant unusable thereafter. |
| 80 | Out-of-band cancellation leaks gateway budget reservations: when the operator cancelled execution e8e02778 via the Restate admin API plus `docker stop` (gap #78 fallback), its in-flight stage reservations were never released at settlement, and the leaked balance (within the $34.90 reserved at the 12-03 close) starved same-day admission — the very next granted fix stage was refused at $73.49 of the $75 ceiling. | Reservation rows carry the owning request id and a liveness lease; a reaper releases reservations whose owning invocation is terminal or whose lease expired, and any kill path (including gap #78's unified one) settles reservations as part of teardown. | A stuck-open reservation is spend that exists only in the ledger: it blocks real work while costing nothing, and the failure compounds exactly when operators are already handling an incident, turning one cancelled run into a day-long admission outage. | 2026-12-03: `model_gateway_daily_spend` 12-03 row closed at $34.90 reserved / $38.58 attributed; granted resume refused with `stage-failure (BudgetDailyCeiling)` (seq 299) while real attributed spend was under the ceiling. |
| 81 | The review stage satisfices at sufficient-to-HOLD instead of auditing exhaustively: across six review rounds on MAMBO-10-02 executions 0cff4ed9 and a8897386 the reviewer reported a near-constant six blocking findings per round (8-6, then 6-6-6) while the ticket's own acceptance criteria were never swept one by one, so the recurring test-coverage criterion was re-sampled as a fresh finding in every round instead of being enumerated once with its complete missing list. | The review skill requires an acceptance-criteria coverage table (every criterion: met / unmet / not assessable, with one line of evidence each) and exhaustive enumeration of material defects in the changed surface per pass — never stopping because the verdict is already HOLD, and naming every instance of a defect class. | Each defect withheld from a review pass costs a full fix-and-review round (~10+ min wall clock and an order of magnitude more than the review itself); a reviewer that stops at the first few hold-justifying findings converts one review into a serial drip of rounds and burns the bounded hold budget on discovery rather than remediation. | MAMBO-10-02 (2026-12-03): execution a8897386 escalated review-hold-exhaustion (seq 304) with findings strictly deepening but count pinned at 6 per round; "tests omit most ticket-mandated coverage" appeared in all three rounds without ever enumerating the missing categories. |
| 82 | The code stage has audit discipline but no method discipline: the skill mandated a post-hoc acceptance-criteria self-audit yet prescribed no build order, so builders implemented straight from a prose read of a 640-line ticket — no requirement inventory, no requirement-to-test traceability, no test cases drafted before code — and round-1 reviews caught whole missing subsystems (WebRTC transport) and ticket-enumerated test categories absent wholesale. | The code skill prescribes a method: numbered requirement inventory extracted from the ticket, traceability map (each item names its implementing files and tests) before coding, test cases drafted from the inventory first, blast-radius search before changing any contract, then implementation; the self-audit sweeps the same inventory. | An audit without a method only detects under-delivery after the fact; deriving tests and traceability from a requirement inventory before coding prevents the two dominant defect classes observed in production runs — silently narrowed scope and missing mandated test categories — at the point where they are cheapest to prevent. | MAMBO-10-02 (2026-12-03): execution a8897386 round-1 review (97 s) found the browser entry point never minted a session or created WebRTC transport and only three of the ticket's many mandated test categories existed; the pattern repeated from execution 0cff4ed9 despite the executed-self-audit remediation. |
| 83 | Output contracts made visible to the builder (gap #52 / SALSA-3-40) are still invisible to the reviewer: in execution d319d597 (MAMBO-10-02-01, 2026-12-04) the builder correctly produced the mandated `.salsa/deletion-declarations.toml` for its `style.css` deletion, and the review stage flagged exactly that file as a blocking scope violation (round-2 F1 "Delivery violates product-only and one-commit scope") because the reviewer's inputs nowhere state that the declarations file is a factory-required output. A compliant take earns a false-positive blocking finding, consuming a review round and fix-stage attention; in this run the finding survived to the terminal escalation and had to be dispositioned by operator review | The reviewer's stage inputs carry the same machine-enforced output contracts the builder's do: the review skill/contract states that `.salsa/deletion-declarations.toml` (and any future declared-output carrier) is mandated, in-scope, and to be verified for correctness rather than flagged for existence | A contract made visible to only one side of an adversarial pair converts compliance into a finding: every stage that judges another stage's output must see every contract that output is required to satisfy | Execution d319d597 round-2 finding F1 (false positive); disposition sha256:f50c43d0… (seq 326); gap #52 and SALSA-3-40 (builder-side fix, production-proven same run) |
| 84 | The factory published working-by-its-own-gates software that does not work for a user: the accepted MAMBO-10-02 tree (publication d319d597, merge `fbe67b7`) shipped a landing screen where the consent checkbox cannot be checked and Start Session can never enable — `app/page.tsx` used `controller.phase` alone as the `useSyncExternalStore` snapshot, so every notified mutation that does not flip `phase` (consent, input readiness, spend, transcript) is rendered never. All 114 offline tests passed because they exercise the controller and routes directly; nothing renders the page and interacts with it. Worse, the deterministic test gate never ran even those: the test-command registry maps ONE command per repository (`cargo test --workspace` in `crates/`), so the product's `npm test`/`lint`/`build` were executed only by the builder inside the code stage and self-reported | The test stage runs an ordered multi-command registry including the product's own suite, and a user-boundary acceptance gate boots the built artifact and drives a real headless browser through the declared happy path with fake media devices (Continuous Delivery's acceptance-stage pattern); product tickets enumerate the happy path as browser-boundary acceptance criteria | A pipeline whose gates all stop below the user boundary will accept software that is correct at every tested seam and broken at the only seam that matters; "done" must include an execution of the artifact the way its user executes it | Operator acceptance test 2026-12-04 (frozen consent checkbox); root cause `app/page.tsx` snapshot; MAMBO-10-03 (defect fix through the line); SALSA-3-43 (gate machinery); MAMBO-10-04 (product E2E suite); Humble/Farley acceptance-stage pattern |
| 85 | Budget-admission refusals are environment-class faults with no machine path back to work: MAMBO-10-02's d319d597 (BudgetAdmissionRefused at review, $14.69 of honest work parked) could not use `--grant-review-loops` (wrong defect marker) or `execute --retry` (defect not literally `Tooling`), and MAMBO-10-03's e8e3f0bc (BudgetDailyCeiling at code, zero work done) hit the same `--retry` refusal after its REJECT disposition — the eligibility check (`environment_defect_class`, salsa-cli/src/execute.rs) matches only the `Tooling` taxonomy token, so every budget refusal forces either a bespoke resume (10-02: operator review substituted for the refused round) or a full resubmit with fresh planning spend (10-03) | `environment_defect_class` accepts the budget-admission taxonomy family (`BudgetAdmissionRefused`, `BudgetDailyCeiling`) as environment faults for re-arm: nothing about the plan or content is defective when admission refuses on economics, which is precisely the "environment faults need re-dispatch, not a new plan" rationale gap #62's retry was built on | A retry gate keyed to one taxonomy literal quietly excludes fault classes that satisfy its own design rationale; eligibility predicates should be written against the rationale (did any model produce defective content?) rather than a single enum token | d319d597 (BudgetAdmissionRefused, resolved via accept + test-stage resume + operator fix-2 review, seq 326/328); e8e3f0bc (BudgetDailyCeiling, REJECT disposition seq 333, retry refused, full resubmit); gap #62 (retry path); gap #80 (reservation leaks inflating the same ledger) |

## Gap #86 — Publication residue poisons the next run's deterministic gate (2026-12-04)

**Observed:** Execution dcae2242 (MAMBO-10-03 retry) died of
review-hold-exhaustion in an unwinnable bind. The 10-02 publication
merged `.salsa/deletion-declarations.toml` (base = 10-02's pin) into
main as residue. At 10-03's pin, the test stage's declaration
pre-check refused the candidate ("declarations base identity does not
match publication") before any test ran. The only cure was editing a
root file outside the ticket's product-only scope; the builder did so,
the reviewer correctly held the out-of-scope change (and a false
no-out-of-product-changes claim in the verified-facts doc), and the
loop exhausted. The same pin also carried a red ticket-lint baseline
(operator-authored ticket with a non-vocabulary status, fixed in
008ed23 after submission). Builder punished for environment, twice.

**Enterprise pattern:** merge queues verify the BASE is green before
admitting work (a red baseline makes every verdict noise), and
single-use publication metadata must not survive the merge it
describes.

**Remedy:** (a) operator removed the residue from main; (b) the
publish/merge path must strip or re-base single-use declaration files
so they cannot outlive their publication — candidate SALSA-3-44;
(c) admission should verify the pinned base passes the deterministic
gate (or the gate should compare against base results), else refuse
before spend — folded into SALSA-3-44.

## Gap #87 — No gate exercises live third-party contracts (2026-12-04)

**Observed:** Second defect escape in the same product, one seam
deeper than gap #84. The accepted MAMBO-10-03 tree cannot start a
session with a valid OpenAI key: the session route sends a pre-GA
Realtime mint payload (`session.voice` at top level) that the live API
rejects with 400 `unknown_parameter`. Every offline gate passed,
because every offline gate MUST fake the provider seam; the browser
E2E gate planned in SALSA-3-43 would not have caught it either (it
fakes the same edge). Compounding it, the route swallowed the provider
error and mapped a misconfiguration to a retryable "unavailable",
making live diagnosis needlessly hard.

**Enterprise pattern:** contract tests against live dependencies run
out-of-band from hermetic CI — a deploy-time or setup-time smoke probe
(one real credential mint, one real trivial call) plus honest error
taxonomy so real-environment failures self-diagnose. Hermetic gates
prove internal correctness; a thin live probe proves the treaty with
the outside world still holds.

**Remedy:** MAMBO-10-04 fixes the payload to the live-verified GA
shape, makes mint failures diagnosable (server-side provider
status/code logging, 4xx → non-retryable configuration), and ships
`npm run probe:openai` as the operator's post-deploy acceptance step.
Factory-side: fold "products must declare a live-probe command and the
ticket template must require operator live-probe acceptance" into
SALSA-3-44 alongside the base-green admission check.

## Gap #88 — Budget-dead review stages are unrecoverable and misreported (2026-12-04)

**Observed:** Run 5f27e7f3 (MAMBO-10-04) was converging: review-1 HOLD
with four minor findings, fix stage addressed them, then the second
review attempt died with taxonomy `BudgetTurnCap` and a defect message
quoting only a reviewer-internal crash (`codex_core::session: failed
to record rollout items: thread not found`). Code inspection shows the
label was mechanically faithful: the stage runner only assigns budget
taxonomies when the model gateway recorded a budget stop, so review-2
genuinely exhausted its turn cap; the gateway revoked mid-session and
the crash was downstream fallout of revocation. Two distinct failures
follow:

1. **Attribution:** the defect message led with the fallout stderr and
   never stated the actual cause (turn cap, turns served, tokens). The
   operator had to read stage-runner source to learn what happened.
   Evidence that requires source-diving to interpret is not evidence.
2. **Recovery:** no surgical path exists for a budget-dead review
   stage. `--grant-review-loops` requires the review-hold-exhaustion
   marker, `--retry` requires Tooling, and budget defects are never
   re-armable (gap #85 — a rule written for dispatch-time refusals,
   not for a review that ran out of turns over an already-built,
   already-fixed tree). The only honest disposition was full reject +
   resubmit, discarding a $3.62 run whose code was fine.

**Enterprise pattern:** budget exhaustion in a *verification* stage is
categorically different from budget exhaustion in a *production*
stage. The built tree is intact and content-addressed; only the
judgment is missing. Discarding the tree buys nothing except a second
build bill. The recovery policy should dispatch on stage role, not
just defect class.

**Second occurrence (same day):** resumed run 7f10111f died
identically at review attempt 4 — the reviewer exhausted its retry
limit against provider rate limiting (429 Too Many Requests), burned
its turn budget retrying, and was terminal-classified BudgetTurnCap
with the review-loop grant already consumed. Two different root causes
(harness crash, provider throttling), one shared failure: a
verification-stage infrastructure death forecloses every surgical
recovery and discards an intact tree.

**Remedy:** SALSA-3-45 — (a) budget-terminal defect messages lead with
the budget stop kind and consumption figures, stderr tail demoted to
secondary detail; (b) a bounded `--grant-review-budget` resume path:
accept + one-time turn-cap extension, resuming at the review stage
over the same pinned artifacts, one grant per request, evidence-
recorded like the gap #73 loop grant.

**Third occurrence (2026-12-06, execution 6a2374cb):** the from-scratch
MAMBO-10-01 rebuild succeeded through code ($8.11, 138 turns, 131
passing tests) and then died at review: the reviewer exhausted the
60-turn review contract cap at 109,515 tokens reviewing an entire
scaffolded product, not an incremental diff. Both re-arm levers refused
(non-Tooling defect; no review-hold marker) and the recorded REJECT
permanently parked the converged plan — the only path forward was a
full resubmit that re-bills planning and the build. Two lessons beyond
the SALSA-3-45 remedy: (a) verification budgets sized for incremental
diffs are structurally wrong for greenfield tickets whose review scope
is the whole product — the review contract budget was raised (turns
60→150, wall 1800s→2700s, cost $6→$10) to restore parity with the code
stage's scope; (b) a REJECT disposition on a stage-failure escalation
is irreversible and parks the entire converged plan, so dispositions on
budget-dead verification stages should default to holding for operator
analysis of the recovery matrix before any terminal record is written.

## Gap #89 — Turn caps are a workload-shape proxy that kills healthy stages (2026-12-06)

**Observed:** three MAMBO-10-01 takes died in one day at three
different stages' `max_agent_turns` caps while doing legitimate,
non-looping work: review at 60 turns (6a2374cb), code at exactly 150
turns mid-build (dfef497d, `error_max_turns` at $6.88 against a $15
budget), fix at 121 turns mid-edit (bc2498a4, $4.86 against a $12
budget). In every case the dollar budget — the metric that actually
measures spend — had ample headroom; the turn cap fired first because
turns scale with workload surface area (files touched), not with cost
or risk. Each death vaporized an intact workspace.

**Operator ruling (2026-12-06):** turns are telemetry, not a
threshold. Dollar cost and wall-clock are the enforcement budgets; a
runaway loop burns tokens and is caught by `cost_usd` regardless.
Turn counts remain tracked (transcript result events, billing
attribution) for observability and post-mortems.

**Remedy applied:** the frozen stage-contract schema requires
`max_agent_turns` on probabilistic stages, so the field is set to a
non-binding sentinel (10000) across all stage contracts rather than
removed. Enforcement now rests on `cost_usd` and `wall_time_seconds`.

## Gap #90 — Single-ticket greenfield products overload every stage (2026-12-06)

**Observed:** MAMBO-10-01 plans decompose into exactly one member that
builds an entire Next.js product (capture, realtime session, spend
accounting, evaluation, UI, tests) in a single code stage. Every
downstream stage inherits product-scale surface: the reviewer reads
the whole tree, the fix stage re-navigates the whole tree per hold.
This is what made the gap #89 turn caps bind and makes each
build-review-fix cycle maximally expensive to lose.

**Operator ruling (2026-12-06):** work of this size should be run as a
program — a team of member pipelines (scaffold/config, capture layer,
realtime session + spend accounting, evaluation pipeline, UI shell),
each with a bounded build-review-fix cycle — not as a single ticket.
The program machinery (ProgramWorkflow, ProgramDecompositionWorkflow)
already exists; the gap is guidance: nothing at intake or planning
steers an oversized ticket toward program decomposition.

**Remedy:** finish MAMBO-10-01 as-is (re-ticketing mid-flight costs
more than it saves); future greenfield product work enters as a
program. Candidate enforcement: a plan-time heuristic flagging
single-member decompositions above a size threshold for operator
confirmation.

**Remedy refinement (operator ruling, 2026-12-06):** an intake-time
ticket-shape classifier deciding single pipeline vs. program fleet,
built in two passes: (1) a deterministic heuristic first (greenfield
path + absent product directory + acceptance-criteria count is nearly
a regex and gets most of the value free); (2) a local classifier
(operator's token_opt work, /Users/mariog/Work/token_opt) replacing
the heuristic once labeled run history exists — MAMBO-10-01's takes
are the first labeled "should have been a fleet" example. The
classifier recommends; a deterministic threshold or the operator
decides; the decision is evidence-recorded like any gate verdict. A
sibling classification step may route stages to models by task
complexity, recorded through the contract's existing model_route
resolution, never applied ad hoc. Sequenced after MAMBO-10-01 lands
and the planning-transcript capture (gap #92) ships.

## Gap #92 — Planning plane is invisible at runtime; execution streams, planning doesn't (2026-12-06)

**Observed:** the dashboard shows step-by-step transcripts for
execution stages but nothing for planning stages. The asymmetry is
architectural: execution stages run as harness processes under the
stage-runner supervisor, which streams stdout into
`stage_transcripts`; planning stages run in-process via synchronous
gateway calls (`LandedGatewayInvoker`), so no stream exists and
nothing reaches the table. Planning's permanent record is its
artifacts (ADR-0002: transcripts are observability, not evidence) —
deliberate for evidence, accidental for observability. The operator
watched four planning runs die today with no live view of what any
stage was doing.

**Remedy (committed, first task after MAMBO-10-01 lands):** tee every
gateway request/response pair at the invoker boundary into
`stage_transcripts` keyed by (request_id, stage_id). The dashboard's
existing transcript UI, role badges, and pipeline strip then render
planning stages with zero template work. Transcript capture remains
observability; artifacts remain the evidence.

## Gap #91 — Budget exhaustion vaporizes intact work instead of checkpointing (2026-12-06)

**Observed:** every budget death this week discarded a healthy
workspace: dfef497d died mid-build with a near-complete tree,
bc2498a4's fix stage died mid-edit with review findings partially
addressed. The work existed on disk at death; nothing preserved it, so
each recovery re-billed a from-scratch rebuild of work the factory had
already paid for.

**Operator ruling (2026-12-06):** budget exhaustion should checkpoint,
not vaporize. A stage that hits a budget stop should leave a resumable
state rather than exit 1 with an empty workspace claim.

**Remedy (design, not yet built):** on budget stop the harness commits
work-in-progress to the take branch as an explicitly-marked checkpoint
commit (never the stage's attested output), and the escalation carries
the checkpoint ref so an accept-with-budget-grant disposition can
resume the stage over the checkpoint instead of restarting the take.
Complements the SALSA-3-45 verification-stage resume path.

**Gap #91 second occurrence (2026-12-06, take 040ac5d1):** with the fix
turn cap already raised to 250, the fix stage instead exhausted its
dollar budget — gateway-refused at $15.56 of $20
(`MidStageInputCostExceedsRemaining`, 233 turns) mid-way through a
whole-product review hold, discarding the intact tree again. The
enforcement metric was correct per the gap #89 ruling; the loss of the
workspace is the gap. Fix budget raised $20 → $40 to land MAMBO-10-01;
the checkpoint-on-budget-stop design remains the real remedy.

## Gap #93 — No budget-death re-arm: converged plans re-bill planning and builds (2026-12-06)

**Observed:** `mambo execute --retry` re-arms a converged plan after a
dead take with zero re-planning, but only for exclusively
Tooling-class defects (gap #62's environment-fault rule). Every one of
today's take deaths was budget-class (turn caps, then
`MidStageInputCostExceedsRemaining`), so each rejection parked its
converged plan and forced a full resubmit: ~$1/4min of redundant
planning plus an $8-10 rebuild of a tree that had already built and
reviewed. Four cycles of this in one day. The durable-workflow layer
(Restate) resumes runs across process restarts fine; the gap is purely
the disposition-time eligibility rule.

**Operator position (2026-12-06):** starting from planning on each
resubmit is inefficient and unacceptable as steady state.

**Remedy (queued; build immediately if the in-flight take dies on
budget again):** extend the re-arm eligibility so an accountable
REJECT whose defects are exclusively budget-class qualifies for
`--retry` after the operator raises the exhausted contract budget —
evidence-records the raise alongside `execution.retry_of`, mints the
fresh approval, dispatches a new take from the same converged plan.
With gap #91 checkpointing, the new take also skips the rebuild.
Post-10-01 queue order: gap #92 transcript capture, this, gap #90
classifier.

## Gap #94 — Dashboard states are chain jargon, not operator guidance (2026-12-06)

**Observed:** run 01a24cee sat in `awaiting-ratification` for ~20 minutes
because the label does not say the one thing that matters: this state is
WAITING ON A HUMAN. The operator could not tell from the dashboard
whether automation was in flight, the run was stopped, or an action was
owed, nor what that action would be. Queue names (`in-flight`,
`awaiting-ratification`, `escalated`, `terminal`) and sub-statuses
(`converged`, `resolution-accepted`) describe evidence-chain
classifications, which is correct for audit but useless for operations.

**Operator position (2026-12-06):** genuinely frustrating even for the
system's builder; unusable for anyone less familiar.

**Remedy (queued with gap #92 as one dashboard-observability pass):**
an action-oriented presentation layer over the existing queue
classification. Every run shows exactly one of three plain-language
banners: (a) "system working — no action needed" with the active stage;
(b) "waiting on operator" with the specific next step rendered inline
(awaiting-ratification: "plan converged; ratify and dispatch with
`mambo execute <request-id>`"; escalated: "review defects and resolve
with `mambo escalation resolve ...`"); (c) "ended" with outcome and
reason. No classification change, no evidence change — presentation
only, so the audit semantics stay frozen.

**Related defect fixed same day:** `mambo execute` and execution
admission both assumed the planning terminal is the request's FIRST
evidence record; an answer-clarifications resume (gap #74) appends the
converged terminal after the escalation and disposition records, so
ratification of a resumed run failed with "planning terminal has no
tickets stage". Both sites now select the latest record carrying a
tickets stage; regression test covers the resumed lineage.

## Gap #95 — Review-stage transcripts are empty: the tee captured stdout only (2026-12-06)

**Discovered:** operator asked "why can't I see transcripts from the
reviewer?" Every review stage across every take shows exactly one
zero-byte transcript row, while code and fix stages stream hundreds of
chunks.

**Mechanism:** the live transcript window (SALSA-3-42) tees the agent's
stdout pipe into `stage_transcripts`; stderr kept a plain drain
("out of scope"). Code and fix run on the Claude harness, which streams
turn-by-turn JSON on stdout. Review runs on the Codex harness (the
2026-12-03 different-model-independence ruling), and Codex CLI writes
its activity log to stderr with stdout essentially silent. Result: the
one stage whose independence matters most was the one stage with no
live visibility. The reviewer's conclusions were never lost — the full
prose persists post-stage as the `review.v1` artifact — but during the
stage the operator saw nothing.

**Enterprise lesson:** observability plumbing must be validated per
harness, not per pipeline. A capture path that works for one vendor's
CLI conventions silently drops another's; every harness admitted to the
registry needs a "produces visible transcript" check, or the operator
learns about the blind spot only when they go looking.

**Remedy (implemented same day):** both pipes now tee through one shared
transcript tail — cloned handles interleave stdout and stderr into a
single monotonic seq sequence under the same redaction and byte budget,
and one stream's EOF no longer latches the tail shut while the sibling
is still open. Benefits all harnesses. Deploys at the next safe endpoint
restart (never mid-take: the stage supervisor runs in-process, so a
restart kills the live agent pipe — gap #71).

## Gap #96 — Completed pipeline stages are not inspectable from the dashboard (2026-12-06)

**Discovered:** operator, watching a live fix stage: "I'd like to see
what the test and review stages documented so I can actually know what
is being fixed." The execution-pipeline chips (Builder → Tester →
Reviewer → Fixer) are presentation-only badges; the transcript page is
keyed to the newest live stage, and there is no navigation to a
completed stage's record.

**The data already exists, unrendered:** `stage_transcripts` keyed by
stage_id holds every completed probabilistic stage's live window;
`execution_operations` holds per-stage verdict, attempt, state, and the
output artifact digest set; `artifacts` holds the reviewer's full prose
(`review.v1`) and structured findings (`review-findings.v1`). The
operator had to be told the review verdict by the architect running SQL
by hand — the definition of a dashboard gap.

**Enterprise lesson:** a pipeline view that only renders "where the work
is now" answers the dispatcher's question but not the operator's. The
operator's question during a fix stage is always backward-looking: what
did the gates find? Every completed stage chip must be a link to that
stage's transcript, verdict, and artifacts, with honest per-stage
affordances (deterministic stages have no agent transcript by design;
reviewer transcripts are empty until the gap #95 tee deploys, but the
review artifacts carry the full findings).

**Remedy (queued with the #92/#94 dashboard-observability family):**
stage chips become links; a per-stage detail view renders (a) the stage
transcript window if one exists, (b) stage verdict + disposition from
`execution_operations`, (c) the stage's output artifacts rendered
inline (review.md as markdown, findings as a table). SELECT-only,
no classification changes.

## Gap #97 — First-pass yield is ~8%: the factory ships through rework (2026-12-06)

**Discovered:** operator, watching a 7-finding review HOLD: "there is a
lot of post-coding coding happening, which is not good."

**Measured (all execution history to date):** of 39 takes reaching
review, the first review verdict was `go` 3 times (~8%) and `hold` 33
times; 72 fix-stage attempts ran against 41 completed code stages
(1.75 rework passes per first pass). The budget structure endorses
this: fix ($40) is funded at double code ($20) — the factory plans for
rework instead of first-pass quality.

**Diagnosis (in causal order):**
1. **The coder never sees the grading rubric.** The reviewer applies a
   conformance standard (fail-closed posture, typed states, settlement
   identity, bounds) that the code stage's instructions never state.
   The coder is graded against criteria it was never given.
2. **No mandated self-audit.** The code stage yields when the agent
   believes it is done; nothing requires an AC-by-AC self-verification
   pass before handoff, so dropped spec clauses ride to review.
3. **Oversized tickets.** Findings scale with AC surface (rule 14);
   a ticket sized for a team was dispatched to one pipeline.
4. **Conformance lives in prose, not checks.** Most blocking findings
   are mechanically checkable clauses that could run in-stage.

**Enterprise lesson:** an adversarial independent review gate makes
rework *visible*; it does not make it *cheap*. Shift-left is the only
lever that reduces cost: the standard the gate applies must be in the
builder's hands before the first token, and first-pass yield (first
review verdict = go) must be a tracked KPI, or the pipeline silently
becomes a rework loop with good audit trails.

**Remedies (prioritized):**
1. Share the review rubric with the code stage and require a closing
   AC-by-AC self-audit before yield (instruction-level, no contract
   change).
2. Re-express acceptance criteria as machine-checkable assertions where
   possible; the coder runs them in-stage.
3. Right-size tickets at authoring (rule 14, enforced via the gap #90
   complexity classifier when built).
4. Rebalance budgets toward the first pass (fund self-verification
   turns in code; fix shrinks to genuinely residual work).
5. Surface first-pass yield on the dashboard as a standing KPI.

## Gap #98 — Green gates, dead product: every live seam failed on first contact (2026-12-06)

**Discovered:** operator, live-running the landed MAMBO-10-01 product
(video-call evaluation) ahead of a public demo. The pipeline's full
gate stack — 200+ offline tests, lint, build, adversarial review with
multiple fix loops — was green at landing. The first eight live
sessions each died on a different defect, every one at a seam the
offline suite stubs by design, fixed across ~a dozen human-directed
commits (see `products/video-call-evaluation` git history and its
README provenance section).

**The defect family (all gate-invisible by construction):**
1. Next.js module-graph isolation fractured the in-memory session
   store across API routes (each route bundles its own module
   instance; fixed with a `globalThis` singleton).
2. Remote agent audio was wired through WebRTC but never attached to
   an audio sink — the agent was silent, and no test can hear.
3. Provider contract drift from training data: beta-era event names
   (`response.audio_transcript.*` vs GA
   `response.output_audio_transcript.*`), beta content-part types
   (`audio` vs `output_audio`), and item ids over the provider's
   32-character cap. The models wrote confidently against an API
   that no longer exists; the stubs, written by the same models,
   agreed with them.
4. Live-timing defects: transcript turns completing out of
   registration order (async ASR), un-awaited periodic flushes
   racing under dev-server stalls — both poisoned the append-only
   evidence chain with conflicts no synchronous test provokes.
5. Live-data-shape defects: text-dense screen frames exceeding the
   byte cap at fixed JPEG quality; an internal field leaking through
   TypeScript structural typing into a strict Zod schema
   (`unrecognized_keys` rejecting whole cumulative flushes).
6. Environment reality: region-pinned API keys rejecting the global
   hostname.

**Enterprise lesson:** offline gates verify the product agrees with
itself, not with the world. Stub fidelity is bounded by the same
model knowledge that wrote the code, so stubbed-seam tests cannot
catch training-data drift — the stub and the bug share an author.
Worse, review sign-off on a green suite *launders* these defects:
everything looked verified. A product ticket's definition of done
must include scripted live-seam contact (one real provider
round-trip per seam, client/server contract round-trip tests, a
production-build smoke) before "landed" is claimed; fidelity of the
test environment is a first-class gate input, not an afterthought.

**Remedies (first two now standing practice in MAMBO-10 products):**
1. A live provider probe as a post-deploy acceptance step
   (`npm run probe:openai` precedent from MAMBO-10-04), extended per
   seam: mint, one realtime event round-trip, one evaluation call.
2. Contract round-trip regression tests: every payload crossing a
   strict schema boundary is round-tripped through the real schema in
   tests (the `captureIndex` class of leak dies here).
3. Ticket template gains a "live seams" section enumerating every
   stubbed boundary and the scripted live check that covers it; the
   exit report must cite each check's result.
4. Demo/production runs use production builds — dev-server stalls
   amplified the flush race (timing class above).

## Gap #99 — Derived requirements ship unratified: the planner invented a spend ceiling (2026-12-06)

**Discovered:** operator, mid-demo rehearsal, hitting a $4.50/$5.00
per-session spend cutoff he never asked for: "why is there a 5 dollar
ceiling? I didn't specify that." Planning had derived the per-session
ceiling from an operator remark about a $100/7-day API key constraint
and baked it into ticket AC9 as a hard, fail-closed number. The
pipeline then faithfully enforced an invented requirement through
every gate — correctly built, never ratified.

**Enterprise lesson:** agents must derive requirements to make
progress, but a derived number is a *proposal* until the requirement's
owner ratifies it. The failure wasn't the inference (reasonable) or
the enforcement (exactly as specified); it was that nothing marked the
number as inferred-not-stated, so no gate ever asked the one party who
could veto it. Gates verify conformance to the ticket; nothing
verifies the ticket's provenance.

**Remedy:** ticket-authoring skills mark every quantitative limit as
either operator-stated (with source) or planner-derived (with
derivation); planner-derived limits require explicit operator
ratification before the ticket freezes, and must land as
operator-overridable configuration rather than hard constants (the
`SPEND_CUTOFF_USD`/`RESERVATION_CEILING_USD` env-override pattern from
the 2026-12-06 operator ruling is the precedent).

## Gap #100 — Readiness probed process state, not service acceptance: the stage proxy race (2026-12-07)

**Discovered:** rerunning the live execution suite after the Plane A
image repin: `live_code_stage_reaches_facade_and_exports_a_verified_bundle`
failed 2/2 with `curl: (7) Failed to connect to proxy port 3128 after
8 ms`. The sandbox launcher polled `docker inspect {{.State.Running}}`
and declared the squid proxy ready the instant the process existed;
squid needs ~2-4 seconds after start before it accepts connections on
3128. The stage container launched immediately, its first proxied
request raced squid's initialization, and the whole stage died on a
connection refusal that a two-second wait would have avoided.

**Enterprise lesson:** this is gap #98's lesson turned on the factory
itself: "process is running" is not "service is ready", and any
readiness gate that checks the former while depending on the latter is
a live seam waiting to fail. The unit tests were all green because the
scripted Docker daemon answered `Running: true` and nothing modeled
the gap between a process existing and a socket accepting. Only the
live suite, the exact instrument gap #98 prescribes, caught it.

**Remedy:** readiness checks must verify the behavior the dependent
actually needs. The proxy readiness loop now requires an
accept()-verified probe (a `/dev/tcp` connect to 3128 from inside the
proxy container) after `Running`, within the same bounded,
deadline-supervised attempt budget; a proxy that runs but never
accepts fails the launch with a typed error. Unit tests now model the
refused-then-accepting window explicitly.

## Gap #101 — The rebrand sweep could not see its own CI harness: locked workflow kept stale env keys (2026-12-07)

**Discovered:** first CI run on pushed main after the MAMBO-7-01/7-02
rebrand: all five gated admission scanner tests (`gh --test scanners`)
failed in 0.00s. MAMBO-7-01 renamed the overrides `gh::scan` reads to
`MAMBO_GITLEAKS_BIN` / `MAMBO_CARGO_DENY_BIN`, but the CI job in
`.github/workflows/rust-ci.yml` still exported the `SALSA_*` names. The
pinned binaries live in `RUNNER_TEMP`, not on `PATH`, so
`ScannerConfig::resolve` found nothing and the shared test fixture
panicked before any scanner logic ran.

**Why the sweep missed it:** `.github/workflows/*` is a `.lockedfiles`
glob, deliberately outside the rebrand lane's write scope, and nothing
mechanically ties the env-var names the workflow exports to the names
the code consumes. The rename landed green locally because local runs
resolve the scanners from `PATH`, where the override names are never
exercised.

**Enterprise lesson:** renames that cross a privilege boundary (code an
agent may edit vs. CI config it may not) need an explicit contract
check, not a grep sweep. A consumer/producer pair split across that
boundary will pass every local gate and fail only in the environment
that exercises the override path.

**Fix:** operator T3 ruling 2026-12-07 approved the two-key rename in
the locked workflow; committed as `fix(ci)` with the ruling recorded in
the commit message. The gated scanner job is the regression guard: any
future env-name drift fails CI at setup, loudly.

## Gap #102 — Review narrows but cannot force closure: five holds, one finding, grant exhausted (2026-12-08)

**Discovered:** MAMBO-3-46 round-9 execution (request a300eecc…,
rejected seq 488). Five review attempts (3 contract + 2 granted) each
held; reviews 3, 4, and 5 all cited the same terminal-topology defect
in progressively narrower form, and review 5 held on it ALONE with an
explicit fix recipe — yet two fix stages ($6.7) converged on without
closing it. A second instance of the mutation-vulnerable-test class
rode along: the malformed case was tested for one outcome (`Pending`)
but not its sibling (`Escalated`), so the defective predicate stayed
green.

**Why the loop shape, not the loop count, is the problem:** review is
an enumerator, not an enforcer. Nothing in the loop compels a fix
stage to write the converse test the finding names; the finding is
prose, the fix verification is the same reviewer sampling again. Each
extra loop re-buys the same sampling at $0.5 review + $4-6 fix, with
no ratchet guaranteeing monotone progress toward closure.

**Enterprise lesson:** when the same finding survives N review-fix
round trips, the deficit is in the verification harness, not the
reviewer's attention. Granting more loops after a documented grant
boundary converts a bounded control into negotiation.

**Fix vehicle:** the harness-first series landed this date —
MAMBO-3-49 (deterministic verify stage), MAMBO-3-50 (test-integrity
guards; the unwritten-converse-test pattern becomes machine-visible),
MAMBO-3-51 (mutation testing: the surviving-predicate-with-green-test
class dies here) — plus ticket §0.10 binding the review-5 recipe for
round 10, and ADR-0013 (verification profiles). Secondary discovery
recorded in the same disposition: the round-9 pinned base (858bbf9)
had a RED workspace conformance guard (ticket prose restated routing
model identifiers), so even a perfect candidate would have failed the
test stage — deterministic base-green verification at submission time
(a MAMBO-3-49 admission concern) would have caught it before $37 of
spend.

## Gap #103 — Harness model switch mid-stage kills the agent on a provider API error (2026-12-08)

**Discovered:** MAMBO-3-46 round-11 execution take 1 (request
6db2ca3e…, rejected seq 495). Fix attempt 2 died 15 turns in with
`API Error: 400 unsupported message role "system"`, terminal_reason
`api_error`, agent exit 1 → stage-failure escalation. The usage
record attributes the crashed turns to claude-opus-5-5, a model
`routes.fix` does not pin (the route binds its configured model
through the Anthropic Messages relay; see `config/routing.v2.toml`):
the harness switched models mid-stage without a routing
decision, and the request it composed for the substitute model
carried a system-role message the Messages API rejects.

**Why it matters:** the model gateway is supposed to be the single
routing authority (ADR-0004); a harness that silently re-routes
inside the sandbox bypasses attribution, pricing, and the
different-model independence constraint between author and reviewer
stages. The crash was the benign symptom; an undetected silent switch
would be the malignant one.

**Enterprise lesson:** agent harnesses have their own model-selection
logic (fallbacks, compaction helpers, subagent defaults) that must be
explicitly pinned or disabled when the platform owns routing.
Attribution should alarm when observed canonical models diverge from
the routed model, not just when spend appears.

**Fix vehicle:** none yet; candidate remediations are (a) relay-side
enforcement — refuse any request whose model differs from the routed
model for the stage credential, (b) harness configuration audit to
pin every auxiliary model path, (c) an alerter check on
model_gateway_attribution canonical-model vs route divergence.

## Gap #104 — Rejected takes teach the factory nothing: no cross-take learning channel (2026-12-08)

**Discovered:** same round-11 re-arm. The re-armed take's code stage
receives the ticket, the converged plan member, and the pinned
context snapshot — and nothing else. Take 1's review findings (three
enumerated, actionable defects) exist on the evidence chain but are
not in take 2's context; the only cross-take link is the audit-only
`execution.retry_of` field. The builder cannot query the evidence
store either: Plane A is commit-only and network-isolated by design.
So the factory re-pays code + review to rediscover defects it has
already paid review to enumerate.

**Why the isolation is right and the gap is real:** hermetic context
is what makes the evidence chain meaningful — a builder free-reading
mutable operational state would break reproducibility and open a
prompt-injection surface from the factory's own history. The gap is
not the isolation; it is the absence of a *pinned, digest-addressed*
channel that carries prior-take findings forward through the re-arm
path the way ticket amendments carry them through replanning.

**Enterprise lesson:** retry mechanisms that discard failure context
convert every retry into a fresh gamble at full price. The learning
channel must be content-addressed and provenance-recorded, not a
side-channel peek.

**Fix vehicle:** proposed (not yet ticketed): `mambo execute --retry`
injects the rejected take's review-findings artifacts — already
content-addressed on the chain, already produced by a trusted stage —
into the new take's code-stage context by digest, recorded as stage
input, advisory not binding. Operator ruling 2026-12-08
(operator/mario-guerra): if the current MAMBO-3-46 take fails again,
pause the ticket and build this mechanism first; the rediscovery tax
is now the dominant cost of the pipeline.

---

## Operator ruling — 2026-12-08: pipeline freeze until gap remediation

Ruling (operator/mario-guerra): the factory pipeline is **frozen for
real work** until gaps #102, #103, and #104 are remediated. MAMBO-3-46
closed one M-sized ticket at a cost of roughly a full operator-day of
supervision across eleven planning rounds and two execution takes —
including a harness crash (gap #103), a verbatim cross-take finding
repeat (gap #104), and review-hold loops the builder should have
self-caught (gap #102). Interim delivery, including the gap
remediation itself, runs through direct operator-dispatched sub-agent
lanes with operator review before landing on main. The pipeline
resumes feature work only when the operator judges it can carry a
ticket to merge without continuous supervision.

**Enterprise lesson:** the go-to-market metric for an agent factory is
operator-minutes per merged ticket, not merge rate. A pipeline that
converts failures into operator attention is a demo, not a product.
Freezing the line to fix the machines that make the machines is the
correct factory response (and the factory's own gap ledger is what
makes the freeze decision legible).

**Fix vehicles:** MAMBO-3-52 (gap #104, cross-take findings
forwarding), MAMBO-3-53 (gap #103, gateway model-pin enforcement),
MAMBO-3-49/50/51 (gap #102, harness-first verify), MAMBO-6-01 (live
transcripts; supervision burden).

---

## Gap #103 addendum — root cause resolved (2026-12-08, MAMBO-3-53)

The forensic investigation (MAMBO-3-53, operator lane) overturned the
original hypothesis. **No request escaped the gateway's routing
authority.** Every provider-bound request in the incident stage was
spliced to the pinned route model, and the attribution rows for the
day contain zero foreign-model entries. The chain actually was:

1. The stage runner launches the vendor harness without telling it
   which model the route pins (no model flag, no env hint), so the
   harness assumed its built-in default — claude-opus-5-5, a premium
   model not present in the routing table.
2. Believing it was on that default, the harness self-accounted all
   usage under it at that model's list prices (the "opus" strings in
   the usage record came from the harness's own terminal accounting
   blocks, not from the gateway), and used that model family's
   compaction behavior, which emits a `system`-role message.
3. The frozen anthropic-messages wire profile correctly rejects
   `system` roles → provider 400 → the harness treated it as a fatal
   API error and the take burned.

The gateway's actual defect was **silence**: it swallowed the
client-asserted-model mismatch, so the operator could not distinguish
a harness lie from a gateway leak. MAMBO-3-53 closes that (structured
mismatch evidence, route-pin 403 on cross-surface addressing,
attribution strictly from the enforced route model).

**Enterprise lesson:** attribution you did not enforce is testimony,
not evidence. The client's claim about which model served it must
never reach billing or evidence paths; and every mismatch between
client belief and enforced reality must be surfaced, because the
*belief* drives client-side behavior that can still break the run.

**Residual follow-up:** the runner should pass the pinned model
identity to the harness at launch so client-side behavior (context
budgeting, compaction dialect) matches the enforced route. Tracked as
a small stage-runner change, not part of MAMBO-3-53's gateway scope.

---

## Operator ruling — 2026-12-09: pipeline unfrozen; dogfood run ordered

Ruling (operator/mario-guerra): the 2026-12-08 freeze is lifted. The
named fix vehicles are all landed and verified: harness-first verify
(MAMBO-3-49 `ab9c77c`, MAMBO-3-50 `2a4d8e6`, MAMBO-3-51 `c06f9ce` —
gap #102), gateway model-pin enforcement (MAMBO-3-53 `0dbc560` — gap
#103), cross-take findings forwarding (MAMBO-3-52 `363e8f9` — gap
#104), and planning-plane live transcripts (MAMBO-6-01 `071db26` —
supervision burden). Since the freeze the line also gained the formal
program the freeze paid for: Gate D model checking (MAMBO-3-54/3-60),
the Stateright implementation tripwire (MAMBO-3-61), named-invariant
stamping end to end (MAMBO-3-62/3-66), the design-verify gate
(MAMBO-3-63), skeleton-first code stages (MAMBO-3-58), the
merge-policy engine (SALSA-3-26), kill/settlement coverage
(MAMBO-5-07), version-skew guarding (MAMBO-5-05), and `mambo doctor`
(MAMBO-3-67).

**Resumption condition met by decree, verified by dogfood:** the
operator judges the line ready to carry a ticket to merge without
continuous supervision, and orders a dogfood run to prove it — the
next open ticket is submitted to the pipeline itself rather than an
operator-dispatched lane. Operator-minutes per merged ticket is the
number under test.

## Gap #105 — Member dispatch is strictly serial even where the ticket DAG permits parallelism (2026-12-14)

**Observed:** Program chain MAMBO-69249 (rehearsal v3, 9 members).
After member 01 merged (`bf3cb248`), members 03 and 04 both depend
only on 02 and could run concurrently once it lands; instead the
program dispatcher will run them one at a time. The dispatch queue
models at most one in-flight member
(`program_dispatch/driver.rs`: `in_flight: Option<(String, Uuid)>`),
so sibling eligibility in the decomposed DAG is never exploited. On
this chain the serial penalty is roughly four member-slots of wall
clock across the 03‖04 and 05–08 windows.

**Why serial was right for v1:** every member pins the delivery-trunk
head and merges back to the same trunk. Under serial dispatch each
member is planned, built, reviewed, and tested against the exact tree
it lands on — the evidence chain's result-tree attestation is airtight
and pin staleness cannot occur between siblings. The 2026-12-14
shakedown spent a full day exterminating one stale-pin class
(publication-branch topology); parallel merges would have multiplied
that class, not shrunk it.

**What batch parallelism actually requires (not git mechanics —
sandboxes already give every member an isolated checkout):**

1. **Batch eligibility proof.** The decomposition already declares
   deliverable paths per ticket; the scheduler batches siblings only
   when their declared path sets are disjoint (shared manifests such
   as a product `package-lock.json` force membership in the same
   batch slot or serialization).
2. **Barrier semantics.** All members of a batch pin the same trunk
   head; merges are held until every member of the batch reaches its
   terminal, then land in deterministic order.
3. **Batch integration-verify.** The combined tree after the last
   merge is a tree no sandbox built and no reviewer saw; per-member
   evidence binds to per-member trees only. A new deterministic stage
   must build and test the merged tree and append a batch-level
   evidence record before the batch counts as delivered — without it,
   the merge bar's result-tree attestation is silently voided by the
   first two-member batch.
4. **Partial-failure policy.** When one member of a batch exhausts
   retries, holding its siblings hostage forfeits the wall-clock win;
   the degenerate policy — merge finished members solo, re-pin
   stragglers on the advanced trunk — is exactly today's serial
   behavior, so the feature degrades gracefully to v1 semantics.

**Enterprise lesson:** parallel agent dispatch is a merge-attestation
problem, not a worktree problem. Isolation is free; what costs is
keeping "the tree that passed is the tree that landed" true when the
landed tree is a composition. Any multi-agent factory that merges
unverified compositions has traded its central guarantee for
throughput.

**Fix vehicle:** two-ticket feature, deliberately deferred until after
the rehearsal-v3 chain ships: (a) dispatcher — multi-slot queue,
path-disjoint batch formation, barrier hold, partial-failure re-pin;
(b) merge engine — batch integration-verify stage and batch evidence
record consumed by the merge bar. Not scheduled; revisit when a
program's DAG offers wider parallel windows than this chain's.

**Status update (2026-12-28):** *Resolved* — parallel DAG lane dispatch
with contract-first foundation fan-out (`MAMBO_PROGRAM_MAX_CONCURRENCY=3`)
and disjoint 3-way merge recovery shipped and was proven end-to-end on
Rehearsal v5 (`MAMBO-E-04`).

## Gap #106 — Member plans declare ticket-document paths, not deliverable paths, so `path-agreement` is structurally unmet (2026-12-14)

**Observed:** every product-member merge in the rehearsal-v3 chain held
for a human on the `path-agreement` predicate, even when all other
predicates passed. Member 01 and member 02 both raised T0→T2 at merge
time and tripped the predicate identically.

**Root cause:** declaration fidelity. The intake classifier
(`path_tier`) is shared between planning and merge, but it is fed
different inputs at each end. At intake, the plan's declared paths are
the ticket documents (`docs/…` → T0). At merge, the engine classifies
the actually-changed paths (product source → T2). The predicate
compares declared tier against actual tier, so for any member whose
deliverable is production source it is unmet by construction — it
measures a gap in how plans are *written*, not a dishonest change.

**Harm contained by:** the engine independently raises the effective
tier to match the actual changed paths and applies the stricter bar for
that tier, so the substantive protection (right bar for the paths that
really changed) survives without the predicate. The hold it forced was
pure operator latency, not added safety.

**Interim decision (operator, 2026-12-14):** `path-agreement` removed
from the T2 cell of `config/merge-bars.v1.toml` only. T0, T1, and T3
cells keep it. Rationale recorded in the bars file itself: tier-raise
already selects the stricter bar, and the n=1 honesty bound caps T2 at
`sampled` regardless.

**Proper fix:** member planning should declare the deliverable paths
the ticket names (product source trees), not the ticket document that
describes them. Once plans declare what will actually change,
`path-agreement` becomes meaningful at T2 and should be restored to the
cell. This is a planner prompt/contract change, not an engine change.

**Enterprise lesson:** a predicate that is false for every honest
change is not a control, it is a human-latency tax. Controls must be
measured against the population they gate; one that never passes
teaches operators to rubber-stamp, which is worse than removing it and
recording why.

## Gap #107 — A docker-exec guard wait on a vanished container wedges the entire engine main loop (2026-12-15)

**Observed:** after the factory's first autonomous merge (request
`e8b93188`, commit `7e54953`), the engine went silent for roughly an
hour: the next member's planning run sat `enqueued` with zero attempts
and the engine log stopped growing, while `launchctl` still reported the
service healthy. A thread sample showed the main resume loop blocked in
`stage_runner::execution::run_verify_guards` →
`DockerExecChild::wait_until` → `std::thread::sleep`, waiting on a
docker-exec child whose sandbox container no longer existed. `docker ps
-a` confirmed no matching container.

**Root cause:** the guard wait polls the exec child with a sleep loop
that has no liveness check against the container and no overall
deadline. When the container disappears out from under an in-flight
`docker exec` (daemon reap, crash, external cleanup), the wait can spin
forever. Because the stage driver runs under `block_in_place` on the
engine's main drive loop, one stuck guard starves every other run —
single-workload failure, whole-factory outage.

**Why existing defenses missed it:** the earlier kill-wedge fix
addressed terminating workloads on run cancellation; this is the inverse
direction (infrastructure vanishing under a healthy wait). The
auto-advance watchdog (gap #106 interim work) re-arms the dispatcher,
but the dispatcher was fine — the engine beneath it was frozen, which no
current monitor detects.

**Operator recovery (sanctioned, applied):** `launchctl kickstart -k`
the engine; durable runs resume from `run_state` and the planning run
was claimed within one poll cycle. No evidence was lost; the hash chain
was unaffected.

**Fix direction:** (a) bound every guard/exec wait with a deadline and a
container-existence probe, failing the stage honestly ("infrastructure
lost") so the run takes its normal retry/park path; (b) keep blocking
stage work off the single drive loop so one wedged workload cannot
freeze sibling runs; (c) add an engine-liveness heartbeat (log line or
DB row per poll cycle) that an external watchdog can alarm on.

**Enterprise lesson:** supervision that checks "process exists" is not
liveness. A factory's driver must prove forward progress per cycle, and
every wait on external infrastructure needs a deadline plus an honest
failure path — otherwise one lost container converts autonomous
operation back into silent downtime.

## Gap #108 — An engine restart between stage completion and its durable record converts finished work into an unrecoverable in-doubt operation (2026-12-15)

**Observed:** member 04's review stage (attempt 1, stage
`01a277e0-40f5-7019-af2c-e356cb39534e`, execution `24b8b21c`) ran to a
full clean verdict — the workload transcript closed with every review
criterion holding, ~35 minutes and $7.78 of model spend — but an
interactive `launchctl kickstart` SIGTERMed the engine at the exact
moment between the transcript closing and the engine writing
`complete_operation` to the database. On resume, replay found the
operation row still `dispatched`, declared it in-doubt
(`in-doubt-operation: review attempt 1 … was dispatched but never
completed; refusing to redispatch`), and escalated the execution.

**Root cause:** stage completion is not atomic with stage work. The
durable record is written by the engine *after* the sandbox workload
returns, so any engine death in that window — operator kickstart, crash,
host reboot — orphans a finished stage. The in-doubt ledger is
deliberately fail-closed (correct: the engine must never guess whether
unrecorded work happened), but there is **no reconcile path at all**:
the CLI's re-arm lane refuses in-doubt defects outright ("nothing may be
re-armed until the in-doubt operation is reconciled") while shipping no
reconcile verb, so the only sanctioned remedy is rejecting the
escalation and burning a full fresh take — code, review, everything —
even when the completed transcript sits in the engine log.

**Aggravating factor:** operators have no signal that a restart is
unsafe. `launchctl kickstart -k` is the documented recovery for a wedged
engine (gap #107), so a human restarting a silent-looking engine during
a long quiet review is behaving exactly as trained.

**Operator recovery (sanctioned, applied):** resolve the escalation
with `--decision reject`; a rejected disposition buys exactly one fresh
take for the member lineage, which the dispatch watchdog re-arms
automatically. Cost: the entire member take is redone.

**Fix direction:** (a) SIGTERM grace — trap the signal, finish any
in-flight `complete_operation` write, then exit (the window is
milliseconds; a 5-second grace closes nearly all of it); (b) an operator
`reconcile` verb for in-doubt operations that can attest a completed
transcript (digest-matched against the stage's recorded dispatch) or
void the operation explicitly, instead of forcing a whole-take retake;
(c) make stage work and its completion record converge faster — write a
completion-intent row before the workload starts tearing down.

**Enterprise lesson:** fail-closed in-doubt handling is necessary but
not sufficient. Every in-doubt state a system can enter needs a
corresponding operator reconciliation path with evidence requirements —
otherwise the safety mechanism silently converts routine operator
actions into the most expensive failure mode the system has.

**Remediation landed (2026-12-15, partial):** fix (a) is in. The engine
resume loop traps SIGTERM/SIGINT and honors the request strictly
*between* rows: the row being driven always finishes its drive and its
row update before the stop is observed, and unstarted rows wait for the
next boot's startup pass (`run_once_guarded_with` in
`orchestration/src/engine.rs`). The launchd template gained
`ExitTimeOut 5400` so `launchctl kickstart -k` or a reboot sends SIGTERM
and then *waits out the running stage* instead of SIGKILLing
mid-completion. A SIGKILL or power loss can still orphan a finished
stage, so fix (b) — the evidence-backed `reconcile` verb — remains open.

## Gap #109 — The epic budget envelope is frozen at ratification with no sanctioned raise path (2026-12-15)

**Observed:** program MAMBO-69249's spend crossed its $150 intake
envelope mid-member ($164.90 after an overage-finishing take), with
$70+ of ratified member allocations still undelivered. The envelope
constant lives in the ratified intake artifact; `mambo program` ships no
envelope verb, and a budget-envelope park granted nothing — the program
was permanently parked with no path forward short of hand-editing
hash-chained evidence (forbidden) or abandoning the remaining members.

**Root cause:** the envelope check treated the intake constant as the
invariant. The codebase's own retry protocol already embodies the right
principle ("the bound is the invariant, not the constant"): a
retry-exhausted park rejected by an accountable operator buys exactly
one more attempt. Budget had no equivalent.

**Remediation landed (2026-12-15):** operator budget grants, mirroring
retry grants. Each REJECTED disposition resolving a *budget-envelope*
park on the program chain extends the effective envelope by exactly the
named member's ratified allocation (`budget_grants` in
`program_dispatch`): tranche-sized raises, each an accountable recorded
human decision on the evidence chain, each bounded by the ratified DAG's
own allocations. The board reports the effective envelope so spend
arithmetic stays truthful.

**Enterprise lesson:** every hard limit a pipeline enforces needs a
bounded, recorded, human-accountable extension protocol designed in from
the start — otherwise the first real-world overrun forces a choice
between abandoning work and tampering with the audit trail.

## Gap #110 — Review acceptance basis is not pinned to the ratified ticket standards (2026-12-15)

**Observed:** the MAMBO-69249-03 retake was held to exhaustion partly
for "the prohibited in-memory authority" — yet ratified ticket
MAMBO-69249-04 explicitly permits "an in-memory repository" as the
production store, and the already-MERGED MAMBO-69249-04-01 delivered
exactly that (`src/sessions/productionSingletons.ts`). The reviewer
applied an external-durability standard the program never adopted,
converting sanctioned, merged architecture into a blocking defect and
burning a full take.

**Root cause:** the review stage's acceptance basis is the reviewer
model's judgment over ticket+spec+code, but nothing binds that judgment
to the ratified scope declarations (permitted dependencies, sanctioned
patterns, out-of-scope lists) of the ticket under review *and its
DAG-siblings whose deliverables it consumes*. A reviewer can therefore
invent a stricter standard than the program ratified, and the fix loop
cannot satisfy it without violating the ticket.

**Operator recovery (applied):** Operator Ruling #2
(`docs/operations/operator-rulings.md`) harmonizes the standard with the
ratified text, and the ticket was amended to cite it; review-hold
findings that conflict with ratified scope are overridden by recorded
operator ruling.

**Fix direction:** the review stage contract should classify a finding
that contradicts the ratified ticket's explicit permissions as advisory
(escalatable) rather than blocking, and review inputs should include the
scope/permission declarations of DAG-predecessor tickets whose
deliverables the change consumes.

## Gap #111 — The ratified DAG encodes narrative dependencies, not interface couplings, and has no post-ratification correction path (2026-12-15)

**Observed:** tickets MAMBO-69249-03 (consumes authoritative session
status) and MAMBO-69249-04 (owns session authority) were ratified with
no edge between them — both depend only on -02. The coupling surfaced
the expensive way: -03's take bound media-status to session state whose
owning member was only 1/3 delivered, and the review argued about what
"authoritative" meant (gap #110) instead of the DAG having said "-03
builds after -04's authority seam exists."

**Root cause:** program decomposition derives edges from the epic
narrative, not from a producer/consumer analysis of the seams each
ticket names (who OWNS `sessionService`, who BINDS to it). No validation
pass checks that every interface a ticket consumes is delivered by one
of its DAG ancestors. And once ratified, the DAG is frozen with no
operator verb to add a discovered edge — the park protocol then forces
members into build order even when the operator knows a better order.

**Fix direction:** (a) decomposition should emit, per ticket, the seams
it provides and the seams it consumes, and a deterministic check should
require every consumed seam to be provided by a DAG ancestor;
(b) an operator `program amend-edge` verb recording a discovered
dependency as an accountable evidence event, re-deriving dispatch order
without re-ratifying the whole program.

**Enterprise lesson:** dependency graphs produced by model judgment need
the same treatment as model-produced code — a structural validator and a
recorded human correction path — or the first missed edge costs multiple
member-takes of thrash disguised as quality failures.

## Gap #112 — Plane-A stages re-fetch dependencies on every sandbox build; no shared read-only cache layer (2026-12-15)

**Observed:** every plane-A stage container starts from the pinned image
and a fresh checkout, so each stage (and each take) re-runs full
dependency installation (`npm ci`, registry downloads, toolchain pulls).
For MAMBO-69249-03 takes this dominates wall-clock ahead of actual code
or review work.

**Constraint:** the per-stage ephemeral sandbox is load-bearing
(ADR-0005: a stage's compromise must not outlive the stage; review
verdicts must be a function of pinned inputs). Reusing mutable sandbox
state across stages is NOT an acceptable optimization.

**Fix direction:** share immutable artifacts, never mutable state:
(a) package-manager caches mounted as read-only volumes (content-addressed
by lockfile hash), (b) toolchain layers baked into the pinned stage
image, (c) copy-on-write checkout snapshots. Captures most of the waste
with no trust-boundary change; cache poisoning is excluded by mounting
read-only and keying strictly on lockfile digests.

**Enterprise lesson:** isolation and speed trade off only when state is
shared mutably; content-addressed read-only caches give both.

## Gap #113 — No autonomous merge-perform after an accepted verdict; publication push also blocked by a dirty operator working tree (2026-12-15)

**Observed:** take `0a8b75a9` (MAMBO-69249-03 sub-ticket 1) was review-
accepted and its merge verdict recorded (`sample-merge`, seq 802), but no
performed-merge event followed. The member sat wedged at `dispatch-await`
for ~7 hours: the progression probe correctly refuses to advance without
a performed-merge record, yet nothing in the loop performs merges — the
merge engine's only caller is the operator CLI verb (`mambo merge`).
When the operator ran the verb, the publication push into the local
publish repo (`receive.denyCurrentBranch=updateInstead`) was rejected
because the working tree held unstaged tracked changes unrelated to the
product.

**Held as designed:** the engine's ordering contract ("a crash after the
verdict append leaves a recorded decision with no merge — visible,
re-runnable") worked exactly as documented; re-running `mambo merge`
appended a fresh verdict (seq 805) and performed the merge (seq 806),
and the dispatcher submitted the next sub-ticket within 60 seconds.

**Fix direction:** (a) a merge-perform recovery lane in the watchdog or
engine: detect accepted-converged takes lacking a performed-merge record
and invoke the merge engine, gated on the same merge-bars autonomy policy
that produced the verdict — no new approval surface; (b) treat the local
publish repo as a factory surface: publication pushes must not depend on
the operator's working-tree hygiene (publish via a dedicated worktree or
bare mirror, or pre-flight-check and surface a named refusal instead of a
git transport error).

**Enterprise lesson:** every verdict that authorizes an action needs an
owner for performing the action; an accepted decision with no executor is
a stall indistinguishable from a failure. And publication targets shared
with humans inherit human mess — isolate them.

**Status update (2026-12-29):** *Resolved* — `MAMBO-4754-01` (`db73088`,
`7e70910`) moved the serialized auto-merge mutex, sweep recovery, and
escalation auto-re-arm natively into `mambo-engine`.

## Gap #114 — Operational commits to trunk mid-take cause base drift that parks the member's merge (2026-12-15)

**Observed:** while take `90c5aa4e` (MAMBO-69249-03 sub-ticket 2) was
executing, the operator landed an unrelated operational commit
(`498e78b`, watchdog + rulings) on `main`. The take built and was
accepted, but its publication was pinned to the pre-commit head, so the
merge engine correctly refused with base drift and downgraded to
hold-for-human ("republish against the current head"). The sanctioned
adopt-operator-merge lane recovered it (operator `git merge --no-ff` of
the publication branch, then `mambo merge` recorded the adoption,
seq 812-813), but the member lost ~40 minutes to a stall the factory
inflicted on itself.

**Fix direction:** (a) operator discipline, immediately: no commits to
the publish repo's target branch while a take is in flight — batch
operational commits into dispatch gaps; (b) structurally: an automatic
republish lane — on base drift where changed paths do not intersect the
drift, rebase the publication branch onto the current head and re-run
the merge decision, recording the republish as evidence. This is the
same primitive batch-parallel dispatch (gap #105) needs, so building it
pays twice.

**Enterprise lesson:** a factory whose trunk is also a human workspace
will stall on its own operators; either sequester the publish target or
make republish-on-drift a first-class recovery verb.

## Gap #115 — The dashboard classified chains by their NEWEST record, so operator dispositions made the live program vanish from the board (2026-12-15)

**Observed:** the runs read model derived `workflow_type` from the latest
evidence record's schema. Operator dispositions (escalation resolutions,
budget grants) land on a program chain in the generic envelope schema, so
each resolution silently reclassified the live program from "program" to
"plan". The program board's picker filters on `workflow_type == program`
— the active program disappeared, and the board defaulted to a long-
parked older program with a stale "needs your move" banner. The operator
could not self-serve pipeline status from the dashboard at all, while the
pipeline itself ran fine underneath.

**Fix (landed):** the chain's KIND is pinned by its FIRST record — the
intake record that declared what the chain is — while queue/sub-status
still read the newest record. The run-universe queries now carry the
first record's envelope alongside the latest.

**Residual:** the picker's status word still reads the newest record, so
a program whose latest event is a rejected disposition shows "(terminal)"
while its dispatcher is running; queue semantics for program chains with
dispositions deserve the same chain-aware treatment.

**Enterprise lesson:** read models that classify an aggregate by its most
recent event confuse "what happened last" with "what this is"; identity
facts must come from identity records.

## Gap #116 — Proprietary interactive coding CLIs (`claude` / `codex`) baked into headless Plane A sandboxes (2026-12-30)

**Status:** Open (tracked as `docs/epics/MAMBO-E-06-mambo-agent-harness.md` and Field Guide #24).

**Observed:** Plane A sandboxes bake SHA-256-pinned `claude` and `codex`
interactive CLIs (`infra/plane-a/Dockerfile.sandbox`) while MAMBO already
enforces real isolation externally (Linux container, egress proxy allowlist,
single-stage gateway lease tokens, deterministic verify/test guards). We
strip off permissions, persistence, telemetry, and model routing yet inherit
every upstream wire and telemetry quirk: pinned `codex` failed on
OpenRouter's `/v1/responses` (`additional_tools` HTTP 400), `claude` flooded
`stage_transcripts` to the 8 MiB cap with spinner-only `thinking_tokens`
ticks and logged `[claude-code:unrecognized_model]` warnings, and closed-source
third-party binaries cannot be legally redistributed in an external product
container.

**Fix direction:** Build a lightweight open-source Rust headless agent binary
(`crates/mambo-agent`) speaking plain OpenAI `/v1/chat/completions` and
emitting clean typed JSONL events, explicitly preserving byte-stable prompt
caching (>=90% hit rate), automatic mid-run context compaction, and bounded
tool output truncation. Wire as `Harness::MamboAgent` behind
`config/harness.mambo-agent.toml` and A/B benchmark against `claude` before
retiring external binaries.

**Enterprise lesson:** interactive coding assistants are a fast bootstrap,
not a redistributable factory runtime; once the factory owns the sandbox and
gateway, own the agent loop too.

## Gap #117 — Transient upstream provider 5xx/404 outages inside a stage classify as `Substantive` instead of `Tooling` (2026-12-30)

**Status:** Open.

**Observed:** On `MAMBO-8163-02` Slice 2 (`9ece3f2d`), `review`
(`z-ai/glm-5.3-flashx`) failed on call 0 (`0` input tokens, `duration_api_ms:
0`) with `API Error: 502 provider client error: HTTP 404` across 10 retries.
`stage-runner` classified the non-zero exit as `FailureTaxonomy::Substantive`,
which blocked `retry_execution` (`rearm_eligibility: none`) and parked the
program until an operator manually intervened.

**Fix direction:** Inspect zero-token / upstream HTTP 5xx/429/404 terminal
results in `stage-runner` and classify pure provider transport outages as
`FailureTaxonomy::Tooling` (eligible for bounded automatic re-arm) rather
than `Substantive` code defects.

**Enterprise lesson:** an upstream API blip that never generated a single
token is infrastructure noise, not a defective patch; misclassifying it as
substantive turns brief vendor hiccups into manual escalations.

## Gap #118 — Unbounded Postgres growth in `stage_transcripts` (no automated TTL retention pruner) (2026-12-30)

**Status:** Open (deferred maintenance ticket).

**Observed:** `0003_stage_transcripts.sql` designates `stage_transcripts` as
prunable observability data (not part of the hash-linked evidence chain) and
caps each stage at 8 MiB, but zero `DELETE FROM stage_transcripts` exists
anywhere in `crates/` (`factory_writer` intentionally has no `DELETE` grant).
Heavy factory runs steadily grow the `postgres-data` volume without bound.

**Fix direction:** Add a scheduled retention pass under a dedicated
maintenance/backup DB role: keep merged-run transcripts for 7 days and
failed/escalated transcripts for 30 days, while preserving permanent
stage summaries and evidence records forever.

**Enterprise lesson:** per-stage caps bound a single run, not fleet history;
every observability table needs a working TTL reaper before production volume
arrives.

## Gap #119 — Silent local disk cruft across Rust debug targets, Docker build cache, and stale execution workspaces (2026-12-30)

**Status:** Open (partial Docker prune only).

**Observed:** A single workspace audit reclaimed 25.6 GB of project cruft
(22.0 GB in `crates/target/debug`, 2.86 GB Docker build cache, 755 MB stale
checkouts under `~/.mambo/checkouts/.execution-workspaces`). Unreaped local
cruft creates severe developer friction and risks disk-exhaustion failures.

**Fix direction:** Reap terminal execution worktrees automatically after
publication/terminal settlement, add a `mambo gc` command, and report disk
headroom + stale workspace count in `alerter` / `control-plane-up.sh`.

**Enterprise lesson:** a factory that runs continuously on a developer laptop
must clean up after itself on the happy path; manual disk archaeology will
sink adoption on release.

## Gap #120 — Program DAG `envelope_budget_usd` silently defaults to `$2.00` instead of honoring or warning against the epic's stated budget (2026-12-30)

**Status:** Open.

**Observed:** `MAMBO-E-05-dashboard-v2.md` stated an `$8.00` epic budget,
but `submit_work` without an explicit `budget_usd` override admitted the
program at the routing table's `$2.00` planning default. That injected
`Budget envelope: $2.00 USD` at the top of the PRD and forced the decomposer
to squeeze 3 member tickets into `$0.70 + $0.70 + $0.60`.

**Fix direction:** Warn (or fail closed at intake) when an epic document
declares a budget that disagrees with the admitted `envelope_budget_usd`,
and cleanly separate program planning budget from member execution envelope.

**Enterprise lesson:** silent defaults that override explicit document bounds
produce contradictory artifacts downstream; surface mismatches at intake.

## Gap #121 — No browser-side operator action plane (read-only dashboard requires CLI copy-paste for writes) (2026-12-30)

**Status:** Open (scoped as Dashboard v2 follow-up `MAMBO-4756-02`).

**Observed:** `crates/dashboard` runs in a minimal read-only Alpine container
(`default_transaction_read_only = on`, no `git`, no repo checkout, no
`OPERATOR_TOKEN`). Operators can self-serve live status on `:8088` but must
still copy CLI commands into a host shell to resolve escalations or approve
holds.

**Fix direction:** Keep `crates/dashboard` strictly read-only and add an
opt-in host-side loopback HTTP bridge (`127.0.0.1:8089`, backed by
`mcp-operator` governance and `operator_action_records`), enforcing an exact
`Origin` allowlist (`http://127.0.0.1:8088` / `http://localhost:8088`),
`X-Mambo-Action: 1`, and explicit CORS preflight `OPTIONS`.

**Enterprise lesson:** preserve the read-only observability security boundary
by placing browser mutations on the host write plane rather than punching
holes in the dashboard container.

## Gap #122 — Rebuilt `mambo-engine` binaries do not warn or reload while a stale PID stays live (2026-12-30)

**Status:** Open.

**Observed:** After running `cargo build --release` for `mambo-engine`,
yesterday's PID (`58837`, started `Dec 29`) stayed running and silently
admitted new runs on the old binary without warning until checked via `ps`
versus binary `mtime`. No `launchd` supervision plist is installed by default.

**Fix direction:** Have `mambo status` and `submit_work` compare the active
engine's `MAMBO_BUILD_GIT_SHA` against `HEAD` (or binary `mtime` vs process
start time) and emit a loud stale-engine warning; add a one-command
`--restart-engine` mode to `scripts/control-plane-up.sh`.

**Enterprise lesson:** if a rebuild on disk looks identical to a live restart,
operators will inevitably run tests against yesterday's binary.

## Gap #123 — In-process E2E mocks and unwired entry points pass 100% of unit and Playwright tests while the live app fails on first click (2026-12-28)

**Status:** Closed (`9193cf1`, Field Guide #23).

**Observed:** In Rehearsal v5 (`MAMBO-57569-05`), 805/805 Vitest tests and
Playwright E2E passed while opening `http://localhost:3000` failed on first
click (`RehearsalApp.tsx` omitted `onEnableSource`, `startSession` stopped at
`created`, raw TLS replaced WebSocket, no `instrumentation.ts`). The E2E spec
masked all four bugs by importing server route handlers and a test harness
in-process and asserting button presence instead of clicking through.

**Fix (landed):** Baked black-box browser-only E2E rules, click-through state
transition ACs, real server bootstrap + wire-protocol loopback testing, and
`test:e2e` registration into `crates/orchestration/src/decomposition.rs` and
`crates/stage-runner/src/adapters.rs` (`CONFORMANCE_RUBRIC` #4).

**Enterprise lesson:** an E2E test that imports server handlers in-process or
never clicks real controls proves nothing about the running product.

## Gap #124 — Anti-fragmentation `1-2 slices` bias and greenfield-only `ticket_shape` let oversized cross-crate tickets choke `code` containers, while `thinking_tokens` spam filled the 8 MiB transcript cap (2026-12-30)

**Status:** Closed (`663cef6`).

**Observed:** Standalone ticket `MAMBO-4756-01` (`7aa7f0e6`, 12 ACs, 12
deliverable paths across 2 crates) passed `ticket_shape` as `single-pipeline`,
and `workflow.rs`'s `1-2 slices` prompt packed 9 large files (including
127 KB `api.rs` and 353 KB `lib.rs`) into Slice 1. It burned 244 model calls
over 47 minutes before exiting `1`, while Claude Code's `thinking_tokens`
ticks filled all 8 MiB (945 chunks) of `stage_transcripts` and stderr's
`[claude-code:unrecognized_model]` startup warning hid the stdout exit cause.

**Fix (landed):** Added per-slice (`workflow.rs`) and per-ticket
(`decomposition.rs`) blast-radius ceilings (`<= 1` crate and `<= 5`
substantial files), added `ShapeSignal::CrossCrateSpan` to
`crates/contracts/src/ticket_shape.rs`, dropped `thinking_tokens` ticks in
`crates/stage-runner/src/transcript.rs`, and appended stdout terminal
diagnostics in `crates/stage-runner/src/execution.rs`. Immediately validated
on `MAMBO-E-05`, which split cleanly into 3 tickets (`01` merged for `$0.21`).

**Enterprise lesson:** anti-fragmentation heuristics need an explicit upper
bound, and observability tails must filter high-frequency spinner ticks
before they evict real tool calls and errors.

## Gap #125 — Dashboard v1 data-trust drift: 27-day orphans in `running_now`, `0s` `workflow::record` stage timings, superseded bounces, missing daily spend, and no live cursor transcript tail (2026-12-30)

**Status:** In flight (`MAMBO-E-05`, `MAMBO-8163-01` and `MAMBO-8163-02-OVERVIEW` merged; sibling `$PWD` `mambo-publication-*.md` pollution closed in `30d0937`).

**Observed:** After `MAMBO-4755-01` (`86c02ba`), `build_live_stage` showed a
27-day-old dead `unknown` stage as executing, `workflow::record` stamped
`started_at == ended_at` (`0s`), counters contradicted each other (`15` vs
`2` vs `35`), superseded retries polluted `Needs your move`, daily spend vs
ceiling was absent, and transcripts had no incremental `?after_seq=N` tail.

**Fix direction:** `MAMBO-E-05` fixes upstream `workflow::record` timestamps
and `**Summary:**` generation, enforces a 90m (`5400s`) orphan threshold,
terminal-only supersession, 1:1 counters, UTC-safe daily spend + `[daily_ceiling]`,
CAS-only `ticket_summary`, `?after_seq=N` live container tailing, and the
calm Blue Note Cleanroom UI.

**Enterprise lesson:** an observability surface that contradicts itself or
displays month-old ghosts loses operator trust faster than having no UI at all.

## Gap #126 — SALSA-3-39 resumed-test path fails pre-check on stale `.mambo/deletion-declarations.toml` without a `fix` stage, and `mambo watch` misses transitions occurring seconds before attach (2026-12-30)

**Status:** Open.

**Observed:** After `MAMBO-8163-02` Slice 1 (`ac126b00`) merged a
`.mambo/deletion-declarations.toml` pinned to `c16f71d`, Slice 2 (`9ece3f2d`)
was accepted under SALSA-3-39 (after a transient OpenRouter 502 in `review`)
to advance to `test`. `test` failed pre-check before running any test because
`.mambo/deletion-declarations.toml` still had Slice 1's `base` SHA, and
SALSA-3-39's resumed-test path escalates immediately instead of entering
`fix`. Separately, `mambo watch --all` attached 5 seconds after `test` exited,
treated `queue=escalated` as its baseline, and sat silent.

**Fix direction:** (a) clear or ignore prior-commit `.mambo/deletion-declarations.toml`
entries unless the candidate commit itself deleted/weakened a policed path,
or allow a single declaration-repair `fix` pass on resumed-test pre-check;
(b) add a `--fail-if-escalated` / initial-snapshot check option to `mambo watch`
so attaching right after an escalation surfaces it immediately instead of
blocking forever.

**Enterprise lesson:** per-commit declaration files left on trunk become
landmines for the next slice unless scoped strictly to the candidate diff;
and edge-triggered watchers miss events that land during attach gaps.

## Gap #127 — Single-provider OpenRouter routes create hard pipeline outages when one upstream vendor 404s (2026-12-30)

**Status:** Mitigated in `config/routing.openrouter.toml` (switched evaluator routes to 49-provider `z-ai/glm-5.3-flash`); structural fallback route support still open.

**Observed:** `config/routing.openrouter.toml` pinned `critique`,
`happy-gate`, and `review` to `z-ai/glm-5.3-flashx`, which had only a single
OpenRouter upstream provider (`Z.AI`). When that endpoint began returning
HTTP 404, both `9ece3f2d`'s `review` and `18df18ec`'s `critique` failed hard
and exhausted `MAMBO-8163-02`'s retry budget.

**Fix direction:** (a) immediately prefer multi-provider OpenRouter models
(`z-ai/glm-5.3-flash`, 49 providers) in `config/routing.openrouter.toml`;
(b) support an optional ordered `fallback_models` list per stage route in
`model-gateway` (preserving vendor disjointness) so a single upstream model
outage fails over automatically without abandoning runs.

**Enterprise lesson:** an aggregator like OpenRouter only gives you high
availability if the pinned model ID actually has multiple upstream providers.

## Gap #128 — Monorepo `test-commands.v2.toml` bloat and `.mambo/`/`docs/`/`infra/` scope-bypass bug (2026-12-30)

**Status:** Mitigated in `crates/stage-runner/src/verify_guards.rs` and `config/test-commands.v2.toml`; multi-repo product separation still open.

**Observed:** `MAMBO-8163-02` Slice 1 (`d9880054`) touched only
`crates/dashboard/`, `docs/reports/MAMBO-8163-02-verified-facts.md`, and
`.mambo/deletion-declarations.toml`, yet `test` #2 ran all 20 sequential
commands in `config/test-commands.v2.toml` and failed on Command 14
(`pnpm run build` in the archived `products/video-call-evaluation-v4`), sending
`fix` #2 into a 10+ minute spin on an out-of-scope product it could not edit.
Two compounding bugs caused it:
1. `scope_commands_to_touched_products` in `crates/stage-runner/src/verify_guards.rs`
   checked `touched_paths.iter().all(|p| p.starts_with("crates/"))`, so any
   commit carrying `.mambo/deletion-declarations.toml`, `docs/reports/*`, or
   `infra/compose/*` bypassed path scoping and fell back to the full 20-command
   matrix.
2. `config/test-commands.v2.toml` accumulated append-only commands for five
   iterations of the rehearsal app (`v1`–`v5`) in the same repo with no
   retirement step.

**Fix direction:**
- **Landed now:** updated `scope_commands_to_touched_products` and
  `product_only_roots` to treat `.mambo/` and `docs/` as scope-neutral metadata
  and `crates/`/`infra/`/`scripts/` as factory-core paths (keeping gate-config
  edits and unregistered products fail-closed to the full matrix), and pruned
  archived `v1`–`v4` entries from `config/test-commands.v2.toml` (20 → 5
  commands).
- **Long-term:** target experimental and customer products in their own Git
  repositories instead of committing them under `products/` in the factory repo,
  and require a product-retirement checklist whenever a prototype is superseded.

**Enterprise lesson:** a monorepo test gate that silently falls back to every
archived subproject whenever a diff includes metadata files turns every old
lockfile into a fleet-wide outage trigger.

## Gap #129 — Provider outage resilience: ordered fallback chains, circuit breaker, and `paused-infra` checkpoints (2026-12-30)

**Status:** Open (complements Gap #127).

**Observed:** When an upstream LLM provider returns HTTP `404`/`502`/`503`
during `critique` or `review`, `model-gateway` has no automatic fallback model
and `mambo-engine` counts the transport outage against the run's quality/rework
retry budget — abandoning valid in-flight work (`retry-exhausted`) and throwing
away completed `code` stages.

**Fix direction (two-layer standard SRE/workflow pattern):**
1. **Gateway layer (`crates/model-gateway`):** support an ordered
   `models = [primary, fallback_1, ...]` list per stage route (preserving
   author-vs-evaluator vendor disjointness) with a 3-state in-memory circuit
   breaker (`Closed → Open → Half-Open`, e.g., trip open for 5m after 3
   consecutive `404`/`429`/`502`/`503` responses). Fail over only on definite
   pre-execution errors — never on ambiguous mid-stream timeouts where billing
   reconciliation is uncertain.
2. **Engine layer (`crates/orchestration`):** separate *domain/quality failures*
   (`hold`, test fail, lint fail → consume rework budget, invoke `fix`) from
   *transient infrastructure failures* (all fallback models unavailable →
   exponential backoff with jitter, then park in a resumable `paused-infra`
   state at the exact failed stage without consuming retry budget or discarding
   earlier stage artifacts).

**Enterprise lesson:** never spend quality-retry budgets on upstream transport
outages, and never throw away 15 minutes of verified code generation because a
single model endpoint returned 404.

## Gap #130 — Unbounded stage turn/cost caps and missing harness doom-loop breaker (2026-12-31)

**Status:** Mitigated in `contracts/stages/{review,code,fix}.v0.json`; structural doom-loop breaker scoped in `MAMBO-E-06`.

**Observed:** During `MAMBO-4757-01` Slice 2 (`611f0cb3`), `review` #1 on
`z-ai/glm-5.3-flash` hallucinated a `mcp_` prefix on a test filename, got empty
`grep` output, and repeated the same `cd /workspace; ls crates/mcp-operator/tests/`
command **184 times** — spinning for **399 turns**, **19m 33s**, and **$1.52**
(24× the cost of `code`, which took 96 calls / $0.064). Nothing stopped it
because `contracts/stages/review.v0.json` carried `max_agent_turns: 10000`,
`cost_usd: 10.0`, and `wall_time_seconds: 2700`, and black-box `claude` CLI has
no tool-repetition circuit breaker.

**Fix direction:**
- **Landed now:** tightened `contracts/stages/review.v0.json` (`max_agent_turns: 80`,
  `cost_usd: 0.75`, `wall_time_seconds: 900`), `code.v0.json` (`250` turns,
  `$3.0`, `2700s`), and `fix.v0.json` (`150` turns, `$2.0`, `1800s`), and
  synced `crates/stage-runner/tests/execution_runner.rs`.
- **Structural (`MAMBO-E-06`):** build a sliding-window doom-loop circuit
  breaker directly into `mambo-agent` (nudge at 5 repeats in 10 turns; abort
  with typed `doom_loop` event at 8 repeats).

**Enterprise lesson:** a 10,000-turn budget on a read-only review stage is not
generosity — it is an uncapped burn rate when an open-weight model enters a
tool-call loop.

## Gap #131 — Horizontal UI slicing and gitignored prototypes cause massive visual drift (2027-01-01)

**Status:** Resolved in `crates/orchestration/src/{workflow,decomposition}.rs` and `crates/stage-runner/src/adapters.rs`; rebuild scoped in `MAMBO-E-07`.

**Observed:** During `MAMBO-E-05` (`MAMBO-8163-03`), the operator-approved
prototype lived in gitignored `.tmp/dashboard-v2-prototype.html` (invisible to
planning/execution sandboxes), horizontal slicing put `workbench.css` in Slice 1
before JS modules existed (leaving **78 of 125** emitted JS classes with zero
CSS rules), legacy v1 tests froze dead v1 HTML mounts, and Slice 4 validated the
UI with substring `assert!(js.contains(...))` greps.

**Fix:**
- Committed the ratified prototype to `docs/design/dashboard-v2-prototype.html`.
- Added **UI vertical slicing & prototype fidelity** rules to
  `tickets_grammar_instruction` (`workflow.rs`) and `DECOMPOSITION OUTPUT CONTRACT`
  (`decomposition.rs`) so CSS is never sliced apart from the DOM/JS that consumes it.
- Upgraded `CONFORMANCE_RUBRIC` (`crates/stage-runner/src/adapters.rs`) so
  unstyled classes, inline `.style.*` workarounds, dead legacy mounts/CSS, and
  substring-grep-only UI tests are blocking review defects.

**Enterprise lesson:** never slice CSS horizontally away from DOM emitters, never
leave an approved UI reference in `.tmp/`, and never accept substring greps as
UI fidelity proof.

## Gap #132 — Concurrent `publish_execution` ref-lock race on program slices (2027-01-01)

**Status:** Resolved in `crates/orchestration/src/engine.rs` and `crates/orchestration/src/program_dispatch/driver.rs`.

**Observed:** After `MAMBO-4757-01` enabled standalone autonomous delivery in
`engine.rs`, program-owned execution slices converged and triggered BOTH
`auto_merge_after_execution` (`engine.rs:698`) AND the program dispatch sweep's
`deliver_publication` (`program_dispatch/driver.rs:623`) concurrently without
sharing `engine_merge_gate()`, causing `cannot lock ref 'refs/heads/mambo/<id>':
reference already exists` or `publication_records_pkey` collisions across
`6e94db7d`, `5983499b`, `9f501ac0`, and `bd3c3651`.

**Fix:** Acquired `engine_merge_gate().await` around `delivery::publish_execution`
in both `engine.rs` and `program_dispatch/driver.rs` so the second caller waits
and idempotently adopts the first caller's recorded publication (`reused: true`).

## Gap #133 — `merge-bars.v1.toml` `T1` `path-agreement` asymmetry parks every pure-test slice (2027-01-01)

**Status:** Resolved in `config/merge-bars.v1.toml`.

**Observed:** `[bars.execution-loop.T2]` omitted `"path-agreement"` because
tickets declare `T0` (from their `.md` intake path) while code lands in `T2`,
but `[bars.execution-loop.T1]` kept `"path-agreement"`. As a result, higher-risk
production-code slices (`T2`) auto-merged hands-off while lower-risk pure-test
slices (`26ba0af7`, `948fd4d0`) structurally tripped `T0 -> T1` and parked for
human approval.

**Fix:** Removed `"path-agreement"` from `[bars.execution-loop.T1]` to match
`T2`, keeping all test, budget, chain, and publication predicates enforced and
keeping `T3` hard-pinned mandatory in code.
