#!/usr/bin/env bash
# Auto-advance watchdog: keeps a program's dispatch run armed so stage
# transitions do not wait on an operator (gap ledger #106 context), and
# performs merges for accepted, converged takes that lack a performed-
# merge record (gap ledger #113). Merge AUTONOMY is still governed by
# config/merge-bars.v1.toml — `mambo merge` computes the verdict from the
# bars; a hold-for-human verdict stays held and is never retried here.
# This script approves nothing; it only re-arms derivation and gives the
# already-authorized merge decision an executor.
#
# It also executes the operator's PRE-APPROVED budget grants (operator
# ruling #3, 2026-12-15): budget-envelope parks are rejected (one grant
# per park, the parked member's ratified allocation) while the effective
# envelope stays under MAMBO_BUDGET_CEILING (default $250). Parks at or
# over the ceiling are left for the human, as is every other park kind.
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
for scanner_dir in "$HOME/.mambo-scanners"/*/; do
  [[ -d "$scanner_dir" ]] && export PATH="${scanner_dir%/}:$PATH"
done

log() { echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ') $*" >> "$LOG"; }

run_status() {
  PGPASSWORD="$FACTORY_WRITER_PASSWORD" psql -h 127.0.0.1 -p 15432 \
    -U factory_writer -d factory -tAc \
    "SELECT status FROM run_state WHERE run_key = '${PROGRAM_ID}--dispatch-1';"
}

# Accepted, converged executions with no performed-merge record and no
# hold-for-human verdict: takes whose merge is authorized but unexecuted.
unmerged_accepted() {
  PGPASSWORD="$FACTORY_WRITER_PASSWORD" psql -h 127.0.0.1 -p 15432 \
    -U factory_writer -d factory -tAc "
    WITH chains AS (
      SELECT request_id,
        bool_or(convert_from(envelope,'UTF8')::jsonb->'outcome'->>'status' = 'accepted') AS accepted,
        bool_or(COALESCE(convert_from(envelope,'UTF8')::jsonb->'outcome'->'measures' ? 'merge.event=performed', false)) AS merged,
        bool_or(COALESCE(convert_from(envelope,'UTF8')::jsonb->'outcome'->'measures' ? 'merge.decision=hold-for-human', false)) AS held
      FROM evidence_records GROUP BY request_id)
    SELECT c.request_id FROM chains c
    JOIN run_state r ON r.run_key = c.request_id::text
    WHERE r.status = 'terminal' AND r.step = 'execution-converged'
      AND c.accepted AND NOT c.merged AND NOT c.held
      AND EXISTS (SELECT 1 FROM publication_records p WHERE p.request_id = c.request_id);"
}

# The publication push lands in this checkout (receive.denyCurrentBranch=
# updateInstead), which git refuses when tracked files have unstaged
# changes. A doomed attempt still appends a verdict record first, so the
# pre-flight guard is what keeps retries from polluting the evidence
# chain (gap #113).
tree_clean_enough() {
  [[ -z "$(git -C "$REPO_ROOT" status --porcelain --untracked-files=no \
            --ignore-submodules 2>/dev/null)" ]]
}

BASE_ENVELOPE="${MAMBO_BASE_ENVELOPE:-150}"
CEILING="${MAMBO_BUDGET_CEILING:-250}"
PSQL=(psql -h 127.0.0.1 -p 15432 -U factory_writer -d factory -tA)

# Member allocations from the ratified DAG, loaded once at startup as
# "MAMBO-xxxxx-yy <dollars>" lines (macOS bash 3.2: no associative arrays).
ALLOCATIONS=""
load_allocations() {
  local line
  ALLOCATIONS="$(
    "$CLI" program show "$PROGRAM_ID" 2>/dev/null | while read -r line; do
      if [[ "$line" =~ ^[[:space:]]*([A-Z0-9-]+)[[:space:]]+tier[[:space:]]+T[0-9]+[[:space:]]+budget[[:space:]]+\$([0-9.]+) ]]; then
        echo "${BASH_REMATCH[1]} ${BASH_REMATCH[2]}"
      fi
    done
  )"
}

alloc_for() {
  echo "$ALLOCATIONS" | awk -v m="$1" '$1 == m { print $2; exit }'
}

# The newest unresolved budget-envelope park on the program chain:
# prints "<seq> <member>" or nothing.
unresolved_budget_park() {
  PGPASSWORD="$FACTORY_WRITER_PASSWORD" "${PSQL[@]}" -F ' ' -c "
    WITH parks AS (
      SELECT e.seq, (regexp_match(m.measure, 'parked budget-envelope (\S+)'))[1] AS member
      FROM evidence_records e,
        LATERAL jsonb_array_elements_text(convert_from(e.envelope,'UTF8')::jsonb->'outcome'->'measures') m(measure)
      WHERE e.request_id = '${PROGRAM_ID}'
        AND convert_from(e.envelope,'UTF8')::jsonb->'outcome'->>'status' = 'escalated'
        AND m.measure LIKE 'program-dispatch parked budget-envelope %')
    SELECT p.seq, p.member FROM parks p
    WHERE NOT EXISTS (
      SELECT 1 FROM evidence_records r
      WHERE r.request_id = '${PROGRAM_ID}'
        AND convert_from(r.envelope,'UTF8')::jsonb->'outcome'->>'status' IN ('rejected','accepted')
        AND (convert_from(r.envelope,'UTF8')::jsonb->'outcome'->'disposition'->>'resolves_evidence_seq')::bigint = p.seq)
    ORDER BY p.seq DESC LIMIT 1;"
}

# Effective envelope = ratified base + every executed grant (park/reject
# pair) times the parked member's allocation — the same derivation the
# dispatch engine uses.
effective_envelope() {
  local pairs member count total="$BASE_ENVELOPE"
  pairs="$(PGPASSWORD="$FACTORY_WRITER_PASSWORD" "${PSQL[@]}" -F ' ' -c "
    WITH parks AS (
      SELECT e.seq, (regexp_match(m.measure, 'parked budget-envelope (\S+)'))[1] AS member
      FROM evidence_records e,
        LATERAL jsonb_array_elements_text(convert_from(e.envelope,'UTF8')::jsonb->'outcome'->'measures') m(measure)
      WHERE e.request_id = '${PROGRAM_ID}'
        AND convert_from(e.envelope,'UTF8')::jsonb->'outcome'->>'status' = 'escalated'
        AND m.measure LIKE 'program-dispatch parked budget-envelope %'),
    rejects AS (
      SELECT (convert_from(envelope,'UTF8')::jsonb->'outcome'->'disposition'->>'resolves_evidence_seq')::bigint AS rseq
      FROM evidence_records
      WHERE request_id = '${PROGRAM_ID}'
        AND convert_from(envelope,'UTF8')::jsonb->'outcome'->>'status' = 'rejected')
    SELECT p.member, count(*) FROM parks p JOIN rejects r ON r.rseq = p.seq GROUP BY p.member;")"
  while read -r member count; do
    [[ -n "$member" ]] || continue
    local a
    a="$(alloc_for "$member")"
    [[ -n "$a" ]] && total="$(echo "$total + $count * $a" | bc)"
  done <<< "$pairs"
  echo "$total"
}

auto_grant_pass() {
  local park seq member envelope alloc after dispo
  park="$(unresolved_budget_park || true)"
  [[ -n "$park" ]] || return 0
  read -r seq member <<< "$park"
  alloc="$(alloc_for "$member")"
  if [[ -z "$alloc" ]]; then
    log "auto-grant: park seq=$seq member=$member has no known allocation; leaving for human"
    return 0
  fi
  envelope="$(effective_envelope)"
  if (( $(echo "$envelope >= $CEILING" | bc) )); then
    log "auto-grant: park seq=$seq member=$member but envelope \$$envelope >= ceiling \$$CEILING; leaving for human"
    return 0
  fi
  after="$(echo "$envelope + $alloc" | bc)"
  dispo="$LOG_DIR/disposition-auto-grant-seq${seq}.md"
  cat > "$dispo" <<EOD
# Budget grant — pre-approved (operator ruling #3)

Park: budget-envelope, member ${member}, evidence seq ${seq}.
The operator pre-approved raising the program budget ceiling to
\$${CEILING} on 2026-12-15 ("keep the pipeline running"). This rejection
executes one grant of the member's ratified allocation
(\$${alloc}), taking the effective envelope \$${envelope} -> \$${after},
within the pre-approved ceiling. Recorded by the auto-advance watchdog
acting under that standing instruction.
EOD
  log "auto-grant: rejecting budget park seq=$seq member=$member (envelope \$$envelope -> \$$after, ceiling \$$CEILING)"
  if "$CLI" escalation resolve "$PROGRAM_ID" \
      --decision reject \
      --approver "$MAMBO_OPERATOR_PRINCIPAL" \
      --disposition-file "$dispo" \
      --summary "Pre-approved budget grant (ruling #3, ceiling \$${CEILING}): ${member} +\$${alloc}, envelope \$${envelope}->\$${after}" \
      >> "$LOG" 2>&1; then
    log "auto-grant: grant recorded for $member"
  else
    log "auto-grant: resolve FAILED for seq=$seq (see above)"
  fi
}

auto_merge_pass() {
  local ids id
  ids="$(unmerged_accepted || true)"
  [[ -n "$ids" ]] || return 0
  if ! tree_clean_enough; then
    log "auto-merge: candidates pending ($(echo "$ids" | tr '\n' ' ')) but publish repo has unstaged tracked changes; holding"
    return 0
  fi
  for id in $ids; do
    log "auto-merge: performing merge for accepted take $id"
    if "$CLI" merge "$id" >> "$LOG" 2>&1; then
      log "auto-merge: merge performed for $id"
    else
      log "auto-merge: merge FAILED for $id (see above)"
    fi
  done
}

log "watchdog started: program=$PROGRAM_ID poll=${POLL_SECONDS}s pid=$$ base-envelope=\$$BASE_ENVELOPE ceiling=\$$CEILING"
load_allocations
log "allocations loaded: $(echo "$ALLOCATIONS" | grep -c .) members"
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
  auto_merge_pass
  auto_grant_pass
  sleep "$POLL_SECONDS"
done
