# mcp-operator — read-only operator MCP server (MAMBO-5-08)

An MCP (Model Context Protocol) server over **stdio** that gives an
operator's agent read-only, bounded access to the factory's durable
state: runs, escalations (with the computed re-arm decision tree),
evidence, artifacts, stage transcripts, and costs.

One brain: every tool is presentation over the `runs` / `dashboard` /
`evidence` read libraries, or a SELECT mirroring a query they already
run. The server can take **no action** on the factory — dispositions,
ratification, and re-arming remain human CLI acts. Protocol frames own
stdout; diagnostics go to stderr.

## Tools

| Tool | What it answers |
| --- | --- |
| `list_runs` | Recent runs: queue, sub-status, current stage, timestamps |
| `get_run` | One run's progress model (attempts vs contract budgets, liveness tier per the MAMBO-5-04 thresholds) and spend vs budgets |
| `list_escalations` | Open (or all) escalations: gate, defects, taxonomy, disposition state |
| `get_escalation` | Full diagnosis plus computed `rearm_eligibility`: `retry` (Tooling-only, gap #62), `resubmit-only` (budget refusals, gap #85), `accept-resume` (pre-test gate with a completed patch, SALSA-3-39), or `none` — each with a one-line reason |
| `get_evidence` | Hash-chained envelope summaries in seq order |
| `get_evidence_record` | One full envelope by seq (byte-capped) |
| `get_artifact` | Artifact text by digest (byte-capped; refuses binary with a typed error) |
| `get_transcript` | The newest stage-transcript tail, byte-for-byte through the shared dashboard read path (SALSA-3-42), redaction included |
| `get_costs` | Attribution rollups and the UTC-day ledger position vs the daily ceiling |

Every result is bounded (hard row/byte ceilings) and carries an
explicit `truncated: true` marker whenever anything was cut. Unknown
identifiers come back as typed not-found errors — never empty
successes. Connection strings never appear in any output or error.

## Read-only role setup

The server is configured by `FACTORY_READER_DATABASE_URL`, which must
name a **reader** role carrying SELECT grants only — never any other
credential. The pool additionally pins
`default_transaction_read_only = on` as defence in depth, so even a
mis-granted role cannot mutate state through this server.

Create the role once (as the database superuser, e.g. against the
compose stack at `127.0.0.1:15432`):

```sql
CREATE ROLE factory_reader LOGIN PASSWORD 'CHANGEME';
GRANT CONNECT ON DATABASE factory TO factory_reader;
GRANT USAGE ON SCHEMA public TO factory_reader;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO factory_reader;
ALTER DEFAULT PRIVILEGES FOR ROLE factory_migrate IN SCHEMA public
    GRANT SELECT ON TABLES TO factory_reader;
```

## Launching

One-line stdio invocation (what an agent host runs):

```sh
FACTORY_READER_DATABASE_URL='postgres://factory_reader:CHANGEME@127.0.0.1:15432/factory' cargo run --quiet -p mcp-operator
```

For host configuration, build once (`cargo build --release -p
mcp-operator`) and point the host at the binary — a VS Code /
Claude-style `mcpServers` entry:

```json
{
  "mcpServers": {
    "mambo-operator": {
      "command": "/path/to/target/release/mcp-operator",
      "env": {
        "FACTORY_READER_DATABASE_URL": "postgres://factory_reader:CHANGEME@127.0.0.1:15432/factory"
      }
    }
  }
}
```

Optional: set `MAMBO_ROUTING_TABLE_PATH` (e.g.
`config/routing.v2.toml`) so `get_run`/`get_costs` can report the
configured per-request budgets and the daily ceiling; without it those
fields are `null`. The table is read for its budget numbers only.

There is no `mambo mcp-operator` subcommand: CLI changes are out of
scope for MAMBO-5-08 (ticket §4), and §2.6 accepts this documented
one-line invocation in its place.

## Testing

- `cargo test -p mcp-operator` — unit tests (re-arm decision tree,
  bounds helpers, tool catalog contract) plus the read-only source
  guard (no write-verb substrings anywhere in `src/`, comments
  included; no model routing names).
- `cargo test -p mcp-operator -- --ignored` — the disposable-Postgres
  suite (`MAMBO_TEST_*_DATABASE_URL` convention, see
  `crates/README.md`): the full tool surface against real rows, the
  three re-arm paths, the byte-for-byte shared-transcript proof, the
  bounds/binary refusals, and the PostgreSQL-enforced read-only
  session.
