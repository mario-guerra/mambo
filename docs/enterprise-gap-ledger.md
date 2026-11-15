# Enterprise gap ledger

Every deliberate scope cut in the n=1 demonstrator, mapped to the enterprise
design it stands in for and the concrete scaling path. This ledger exists so
each cut reads as an engineering judgment, not an omission. Entries cite ADRs
and corpus IDs.

| # | Demonstrator (v1) | Enterprise design | Scaling path | Refs |
|---|---|---|---|---|
| 1 | Restate, single binary, single node | Temporal/managed durable execution, HA, multi-region | Orchestration port boundary (`crates/orchestration`) is engine-agnostic; workflows are simple DAG handlers; migration = adapter rewrite, not redesign | ADR-0001, SF-DEC-003 |
| 2 | GitHub App installation tokens as a degenerate token broker | Explicit token-broker service computing requester × workload × workflow × resource permission intersection | The `authority` block of the request envelope already carries requested scopes + TTL; broker replaces the minting call site only | ADR-0004, SF-DEC-005 |
| 3 | Secrets in macOS Keychain + gitignored `.env` | Vault/KMS with rotation, audit, and envelope encryption | Secret access already flows through one config module; swap backend | ADR-0004 |
| 4 | macOS plane isolated by OS user + workspace dir | Dedicated macOS build fleet (MDM-managed or VM-isolated via Tart) | Plane capability registration is already explicit; swap worker host, contracts unchanged | ADR-0005 |
| 5 | Policy engine as versioned Rust rules + data tables | OPA/Cedar-class policy service, org-wide policy distribution | Policy decisions are already recorded as versioned evidence entries; externalize evaluation behind the same decision record | docs/policies/risk-tiers.md, SF-Q-008 |
| 6 | Context = repo-local (checkout snapshot + conventions files) | Governed context fabric: indexes, registries, ACL-correct retrieval, freshness SLOs | Corpus itself warns against premature knowledge graphs; context acquisition is a stage input, so a retrieval service slots in as a new artifact producer | SF-DEC-007, SF-Q-011 |
| 7 | CLI-agent cost enforcement by post-hoc reconciliation (where no base-URL override) | All model traffic through gateway, preventive enforcement | Vendor support for proxy configuration is improving; reconciliation code becomes verification | ADR-0006 |
| 8 | Single human = requester, approver, and sampler (separation enforced only between bot and human) | Role separation across requester/approver/security/steward with directory-backed identity | Roles are already distinct fields in envelopes and policy; n>1 means filling them with different principals | ADR-0004, §3.16 |
| 9 | Two execution planes, one operator's hardware | Landing-zone planes per cloud/region/data class with placement policy | Plane capability matching and "no silent fallback" are already the scheduling contract | ADR-0005, SF-DEC-001 |
| 10 | Evidence store = Postgres tables + JSON artifacts | Immutable evidence service with retention schedules, legal hold, region pinning | Evidence envelope schema is the stable contract; storage backend swaps behind it | SF-DEC-008, SF-Q-017 |
| 11 | No cache in model gateway | Policy-aware caching with ACL/freshness keys | Deliberate: corpus flags poisoning/ACL risk; add only with measured win | ADR-0006, §3.6 |
| 12 | Eval datasets seeded from sampling floor only | Dedicated evaluation service, adversarial suites, drift detection | Sampling labels are already schema'd as evidence; an eval service is a consumer, not a redesign | §3.10, SF-CON-008 |
| 13 | Static per-stage tool allowlists | Learned tool router over a dynamic MCP catalog | Allowlist field already in stage contract; a router is a smarter producer of the same field | ADR-0008 |
| 14 | Repo-map context from tree-sitter symbol index | Governed retrieval with cross-encoder reranking, freshness SLOs, ACL-aware indexes | Context-snapshot artifact interface is the slot; reranker replaces/augments the map producer | ADR-0008, SF-DEC-007 |
| 15 | Strong models everywhere; distillation deferred | Teacher→student distilled task models for high-volume cheap stages (intake classifier first) | Sampling-floor labels accumulate the training set as a side effect of normal operation | ADR-0008, docs/policies/risk-tiers.md |
| 16 | 14-day trace retention, single-node Tempo/Prometheus | Centralized observability with region pinning, legal hold, retention schedules per data class | Evidence store already carries the audit burden, so telemetry retention is a tuning knob, not a redesign | ADR-0007, SF-Q-017 |
