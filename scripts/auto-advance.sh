#!/usr/bin/env bash
# Auto-advance watchdog: keeps a program's dispatch run armed so stage
# transitions do not wait on an operator (gap ledger #106 context; merge
# autonomy itself is governed by config/merge-bars.v1.toml — this script
# never approves anything, it only re-arms derivation).
#
# The dispatch driver is a durable run (`<program-id>--dispatch-1` in
# run_state) that polls while a member is in flight and ENDS when it parks
# (escalation, budget, merge hold) or finishes a derivation. Re-arming is
# idempotent: `derive` returns exactly one action, an in-flight member
# yields Await, and identical parks are deduplicated on the evidence chain,
# so re-dispatching a parked program is a cheap no-op that leaves the park
# for the human. Nothing here spends model tokens.
#
# Usage: scripts/auto-advance.sh <program-id> [poll-seconds]
# Logs to .tmp/auto-advance.log. Stop with: kill $(cat .tmp/auto-advance.pid)
#
# Contains NO secrets: credentials come from gitignored infra/compose/.env.
set -euo pipefail

PROGRAM_ID="${1:?usage: auto-advance.sh <program-id> [poll-seconds]}"
POLL_SECONDS="${2:-150}"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$REPO_ROOT/infra/compose/.env"
[[ -f "$ENV_FILE" ]] || { echo "missing $ENV_FILE" >&2; exit 1; }
set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a

CLI="$REPO_ROOT/crates/target/release/mambo"
[[ -x "$CLI" ]] || { echo "missing $CLI (cargo build --release -p mambo-cli)" >&2; exit 1; }

LOG_DIR="$REPO_ROOT/.tmp"
mkdir -p "$LOG_DIR"
LOG="$LOG_DIR/auto-advance.log"
echo $$ > "$LOG_DIR/auto-advance.pid"

export FACTORY_WRITER_DATABASE_URL="postgres://factory_writer:${FACTORY_WRITER_PASSWORD}@127.0.0.1:15432/factory"
export MAMBO_OPERATOR_PRINCIPAL="${MAMBO_OPERATOR_PRINCIPAL:-operator/mario-guerra}"
export MAMBO_LOCAL_PUBLISH_REPO="${MAMBO_LOCAL_PUBLISH_REPO:-$REPO_ROOT}"

log() { echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ') $*" >> "$LOG"; }

run_status() {
  PGPASSWORD="$FACTORY_WRITER_PASSWORD" psql -h 127.0.0.1 -p 15432 \
    -U factory_writer -d factory -tAc \
    "SELECT status FROM run_state WHERE run_key = '${PROGRAM_ID}--dispatch-1';"
}

log "watchdog started: program=$PROGRAM_ID poll=${POLL_SECONDS}s pid=$$"
LAST="startup"
while true; do
  STATUS="$(run_status || echo 'db-error')"
  if [[ "$STATUS" == "db-error" ]]; then
    log "run_state query failed; retrying next cycle"
  elif [[ "$STATUS" != "in_flight" ]]; then
    log "dispatch run status='$STATUS' -> re-arming"
    if "$CLI" program dispatch "$PROGRAM_ID" >> "$LOG" 2>&1; then
      log "re-arm submitted"
    else
      log "re-arm FAILED (see above); retrying next cycle"
    fi
  elif [[ "$LAST" != "in_flight" ]]; then
    log "dispatch run in_flight; watching"
  fi
  LAST="$STATUS"
  sleep "$POLL_SECONDS"
done
