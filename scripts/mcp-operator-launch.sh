#!/usr/bin/env bash
# Launches the operator MCP server (crates/mcp-operator) against the live
# compose stack. Contains NO secrets: credentials are read at launch time
# from the gitignored infra/compose/.env. Intended as the `command` of an
# MCP host entry (VS Code .vscode/mcp.json, Claude-style mcpServers, etc.).
#
# Requirements:
#   - compose stack up with the `dev` profile postgres-dev proxy on 15432
#   - `cargo build --release -p mcp-operator` run from crates/
#   - FACTORY_READER_PASSWORD / FACTORY_WRITER_PASSWORD in infra/compose/.env
#
# Optional overrides via environment:
#   MAMBO_OPERATOR_PRINCIPAL  (default operator/mario-guerra — must be
#   declared in config/identity.v1.toml or resolve/kill verbs refuse)
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$REPO_ROOT/infra/compose/.env"

if [[ ! -f "$ENV_FILE" ]]; then
    echo "mcp-operator-launch: $ENV_FILE not found" >&2
    exit 1
fi

set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a

if [[ -z "${FACTORY_READER_PASSWORD:-}" ]]; then
    echo "mcp-operator-launch: FACTORY_READER_PASSWORD missing from .env" >&2
    echo "(create the factory_reader role per crates/mcp-operator/README.md)" >&2
    exit 1
fi

BIN="$REPO_ROOT/crates/target/release/mcp-operator"
if [[ ! -x "$BIN" ]]; then
    echo "mcp-operator-launch: $BIN not built (cargo build --release -p mcp-operator)" >&2
    exit 1
fi

export FACTORY_READER_DATABASE_URL="postgres://factory_reader:${FACTORY_READER_PASSWORD}@127.0.0.1:15432/factory"
export FACTORY_WRITER_DATABASE_URL="postgres://factory_writer:${FACTORY_WRITER_PASSWORD}@127.0.0.1:15432/factory"
# Principal must match a declared id in config/identity.v1.toml.
export MAMBO_OPERATOR_PRINCIPAL="${MAMBO_OPERATOR_PRINCIPAL:-operator/mario-guerra}"
export MAMBO_ROUTING_TABLE_PATH="${MAMBO_ROUTING_TABLE_PATH:-$REPO_ROOT/config/routing.v2.toml}"
export MAMBO_LOCAL_PUBLISH_REPO="${MAMBO_LOCAL_PUBLISH_REPO:-$REPO_ROOT}"
for scanner_dir in "$HOME/.mambo-scanners"/*/; do
    [[ -d "$scanner_dir" ]] && export PATH="${scanner_dir%/}:$PATH"
done
# Write verbs (retry_execution etc.) enqueue run_state rows directly via
# the writer database URL above (ADR-0014 S2); no ingress URL is needed.

# config/ and checkout-root resolution derive from the server's cwd.
cd "$REPO_ROOT"
exec "$BIN"
