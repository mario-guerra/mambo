# Phase 1 exit report — dogfood planning and verification checklist

## Exit decision

**Phase 1 exit: GREEN.** The accepted dogfood request is
`01a1f0d1-e1cb-76c3-b8b6-1f8a9a2bbb3b`. It planned the bounded Phase 2 entry
ticket SALSA-2-00 against repository target
`mario-guerra/software-fab@23693bc7fcd43455e20aca402d14ffe65a97639d`.
The live workflow exhausted its three critique loops honestly; an accountable
architect dispositioned the four residual defects, and operator
`mario-guerra` ratified the four binding execution conditions. The original
escalated envelope remains at evidence sequence 15. The explicit escalation
resolution appended an accepted, `human-verdict` successor at sequence 16.

The exit commit is anchored as:

- Subject: `SF-1-19: P1 exit — dogfood run + exit checklist`
- Tree: `f1a918f84bada0db690f617a12d8c195b84eb16f` (staged exit tree written immediately before inserting this anchor)

The factory has reached the planning-bootstrap milestone: it now plans its own
Phase 2 work with verified evidence.

## Dogfood run and supervised-autonomy arc

The dogfood began with the required intake handoff. `POST /requests` admitted,
classified, and pinned the request; the Phase 1 `workflow-stub` does not start
the workflow. The run therefore invoked Restate separately at
`POST /PlanWorkflow/<request_id>/plan`.

The chain records the complete learning arc:

1. **Context starvation → governed amendment.** Early runs correctly refused
   to approve plans they could not verify from a symbol-only repository map.
   The escalation was upheld. Operator-approved Amendment A2, commit
   `23693bc`, added deterministic `source-context.v1` while leaving skill files
   and hashes untouched. This is evidence that the strong evaluator did not
   rubber-stamp an unverifiable plan.
2. **Overscoped execution-plane request → true negative.** With source context
   present, the whole-execution-plane request exposed valid gaps involving
   isolation, approval binding, durable artifacts, identity, and authorization.
   The architect ruled the request overscoped and retained its defects as Phase
   2 design seed rather than retrying until randomness produced GO.
3. **Bounded SALSA-2-00 request → accountable resolution.** The materially
   rescoped request exhausted critique on four fail-loud validation/runbook
   findings. The architect dispositioned each in plain language; the operator
   accepted the package with four binding conditions: use the ticket's rename
   gate verbatim, verify the preservation comment in YAML source, use
   `--profile dev` for the database smoke, and carry discovered Compose
   overrides/profiles into restart commands. The gates refused automatic
   approval three times; every red remains chained; a named human accepted the
   documented residual risk.

Phase 2 process finding: escalation resolution requires a plain-language
verdict from an accountable reviewer before approval. An approver unable to
judge raw defects must reject; the system owes the approver a judgeable
position.

## P1 exit checklist

### 1. Evidence chain and scheduled verifier — PASS

Live chain after approval:

```text
$ fab verify-chain --json
{"status":"clean","records_checked":16,"last_seq":16,"chain_head":"d08f80e98bc4edec2c18c80b8efc3f7a68387980a31fd388dc481626bc710133"}
```

The Compose timer completed scheduled iterations; the retained verifier log
contains a clean scheduled result:

```text
$ docker compose exec verify-chain tail -n 1 /var/log/fab/verify-chain.log
2026-11-18T01:42:26Z {"status":"clean","records_checked":1,"last_seq":1,"chain_head":"7151fcf4a84a06c0f6ecb65a658a76c968cf839bf39be9007ddb0baa23242591"}
```

### 2. Insert-only evidence store — PASS

The destructive conformance test ran before any dogfood evidence was created:

```text
$ cargo test -p evidence --test grants -- --ignored --test-threads=1
running 1 test
test writer_grants_match_adr_0007 ... ok

test result: ok. 1 passed; 0 failed; 0 ignored
```

After dogfood evidence existed, non-destructive live probes as
`factory_writer` proved mutation remains denied:

```text
$ psql "$FACTORY_WRITER_DATABASE_URL" -c 'UPDATE evidence_records SET envelope = envelope'
ERROR:  permission denied for table evidence_records
$ psql "$FACTORY_WRITER_DATABASE_URL" -c 'DELETE FROM evidence_records'
ERROR:  permission denied for table evidence_records
```

No destructive ignored database test was run after dogfood evidence existed.

### 3. Contract, span, and attribution consistency — PASS

```text
$ fab check consistency 01a1f0d1-e1cb-76c3-b8b6-1f8a9a2bbb3b --json
{"request_id":"01a1f0d1-e1cb-76c3-b8b6-1f8a9a2bbb3b","status":"clean","stages_checked":8,"invocations_checked":6,"issues":[]}
```

The planning endpoint exported workflow/stage spans through
`FAB_OTLP_ENDPOINT=http://127.0.0.1:4318/v1/traces`; consistency covered the
request and stage IDs against Jaeger and attribution rows.

### 4. Evidence retrieval and verification — PASS

```text
$ fab evidence 01a1f0d1-e1cb-76c3-b8b6-1f8a9a2bbb3b --verify
evidence chain verification: clean (16 records, head seq 16)
...
"outcome": { "status": "escalated", ... }
...
"approver": "mario-guerra",
"surface": "plan-approval",
...
"outcome": {
  "status": "accepted",
  "acceptance_basis": ["human-verdict"]
}
```

The command returned both append-only records: the diagnosis at sequence 15
and its accepted successor at sequence 16.

### 5. Terminal envelope schema — PASS

```text
$ cargo run -q -p contracts --example validate-evidence -- \
    ../.tmp/sf-1-19/terminal-approved-envelope.json \
    01a1f0d1-e1cb-76c3-b8b6-1f8a9a2bbb3b
PASS: evidence-envelope.v0 valid for request 01a1f0d1-e1cb-76c3-b8b6-1f8a9a2bbb3b
```

The successor removed the escalation object, as required for an accepted
outcome, while the predecessor permanently retains the diagnosis.

### 6. Economics — PASS

The envelope records total metered model cost **$1.707604** and budget
utilization **0.0853802**, which is ≤ 1.0 against the $20 request budget.
Per-invocation attribution follows:

```text
invocation | model           | input | cached | output | cost_usd | cache_hit_rate
102        | gpt-5.6-terra   | 66314 | 0      | 6313   | 0.366264 | 0.000000
103        | gpt-5.6-sol     | 71683 | 0      | 3052   | 0.167782 | 0.000000
104        | gpt-5.6-terra   | 73771 | 0      | 6814   | 0.404108 | 0.000000
105        | gpt-5.6-sol     | 71959 | 0      | 3981   | 0.175766 | 0.000000
106        | gpt-5.6-terra   | 75126 | 0      | 7497   | 0.420456 | 0.000000
107        | gpt-5.6-sol     | 72542 | 0      | 3518   | 0.173228 | 0.000000
TOTAL      | 6 invocations   |431395 | 0      |        | 1.707604 | 0.000000
```

### 7. Workspace hygiene — PASS

```text
$ cd crates && cargo fmt --check
# exit 0

$ cargo clippy --workspace --all-targets -- -D warnings
Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.35s

$ cargo test --workspace
# all non-ignored workspace unit, integration, and doc tests passed; 0 failed

$ cd ../contracts/tests && npm test
71 passed, 0 failed
5 passed, 0 failed
```

The ticket's historical text says 64/64. That was the authoring-time count
before the additive `evidence-envelope.v0` amendment; the authoritative full
AJV suite is now **76 PASS, 0 failed**.

### 8. Runtime database roles — PASS

Runtime wiring review:

| Runtime process | Database use | Role |
|---|---|---|
| Intake HTTP server | None (in-memory P1 intake + Git pinning) | N/A |
| Restate server | Internal Restate state; no factory PostgreSQL URL | N/A |
| Planning endpoint / stage services | Attribution and evidence | `factory_writer` via `FAB_ATTRIBUTION_DATABASE_URL` and `FACTORY_WRITER_DATABASE_URL` |
| `verify-chain` timer | Evidence reads | `factory_writer` |
| `fab` evidence/check/approval commands | Evidence append/read and attribution read | `factory_writer` |
| OTel collector and Jaeger | Trace pipeline; no factory PostgreSQL URL | N/A |

`factory_migrate` appeared only in pre-run migrations and destructive
conformance-test setup. It appears in no runtime service configuration.

## Escalation history

All Phase 1 escalations are resolved and retained for audit:

- SF-1-11 ×1: routing-table admission fields.
- SF-1-12 ×2: validator dependency clarification; additive request target
  paths amendment and fail-closed classification.
- SF-1-14 ×1: stage-runner conformance-test dependency clarification.
- SF-1-17 ×1: additive `evidence-envelope.v0` escalation status/diagnosis
  amendment.
- SF-1-19: Amendment A2 context-starvation resolution, overscope true-negative
  ruling, and bounded-package human escalation resolution.

The SF-1-17 history established a required process improvement: before the
next phase freeze, every reference-architecture amendment must be audited and
back-propagated against already-frozen schemas and stage contracts. Amendment
A2 demonstrates that process in operation.

## Known limitations carried into Phase 2

- Intake admits/classifies but does not initiate Restate; `workflow-stub`
  remains the default and the operational handoff is two-step.
- Model-call spans are not emitted by the landed gateway (`NoopSpanSink`);
  workflow/stage spans and attribution are available.
- A defect-less happy-gate exhaustion still returns `PlanningError` without an
  envelope; this requires a Phase 2 contract/runtime remedy.
- Per-stage routing changes require a future routing-version bump rather than
  an in-place split.
- The strong tier is served by `gpt-5.6-sol` pending availability of a
  `gpt-5.6-luna` deployment; routing remains anchored to commit `5fc1524`.
- Human escalation resolution must carry an accountable, plain-language
  defect disposition; unjudgeable residual risk defaults to rejection.
