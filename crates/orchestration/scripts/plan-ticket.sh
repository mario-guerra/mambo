#!/usr/bin/env bash
# Generalized factory-first planning harness, derived from live-dogfood.sh
# (SF-1-19). Submits one Phase 2 ticket to the live planning pipeline.
#
# usage: plan-ticket.sh preflight-models
#        plan-ticket.sh run <ticket-file> [extra target paths...]
#
# Operator-exported env: SALSA_MODEL_GATEWAY_API_KEY,
# FACTORY_WRITER_DATABASE_URL. Optional: PLAN_PURPOSE (overrides the
# generated purpose), PLAN_BUDGET_USD (default 5.0, per ratified D1),
# PLAN_PINNED_COMMIT (default: current HEAD of this repo).
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
BASE_URL="https://mguer-mioprqk0-eastus2.cognitiveservices.azure.com/openai"
MODE=${1:-}

# Operator secrets live in the untracked compose env file; source it so the
# harness can run without per-shell exports.
if [[ -f "$ROOT/infra/compose/.env" ]]; then
  set -a
  # shellcheck disable=SC1091
  source "$ROOT/infra/compose/.env"
  set +a
fi

usage() {
  echo "usage: $0 preflight-models|run <ticket-file> [extra target paths...]" >&2
  exit 2
}

require_api_key() {
  if [[ -z "${SALSA_MODEL_GATEWAY_API_KEY:-}" ]]; then
    echo "SALSA_MODEL_GATEWAY_API_KEY must be exported by the operator" >&2
    exit 1
  fi
}

preflight_model() {
  local model=$1 response status
  response=$(mktemp)
  status=$(curl -sS -o "$response" -w '%{http_code}' \
    -X POST "$BASE_URL/v1/chat/completions" \
    -H "Authorization: Bearer $SALSA_MODEL_GATEWAY_API_KEY" \
    -H 'Content-Type: application/json' \
    -d "{\"model\":\"$model\",\"messages\":[{\"role\":\"user\",\"content\":\"Reply with OK.\"}],\"max_completion_tokens\":16}")
  if [[ "$status" != 200 ]]; then
    echo "FAIL: $model preflight returned HTTP $status" >&2
    head -c 500 "$response" >&2
    rm -f "$response"
    exit 1
  fi
  rm -f "$response"
  echo "PASS: $model deployment returned HTTP 200"
}

if [[ "$MODE" == preflight-models ]]; then
  require_api_key
  preflight_model gpt-5.6-sol
  preflight_model gpt-5.6-terra
  exit 0
fi
[[ "$MODE" == run ]] || usage
TICKET_FILE=${2:-}
[[ -n "$TICKET_FILE" && -f "$ROOT/$TICKET_FILE" ]] || {
  echo "ticket file '$TICKET_FILE' not found relative to repo root" >&2
  exit 1
}
shift 2
EXTRA_PATHS=("$@")
require_api_key
if [[ -z "${FACTORY_WRITER_DATABASE_URL:-}" && -n "${FACTORY_WRITER_PASSWORD:-}" ]]; then
  FACTORY_WRITER_DATABASE_URL="postgresql://factory_writer:${FACTORY_WRITER_PASSWORD}@127.0.0.1:15432/factory"
fi
WRITER_URL=${FACTORY_WRITER_DATABASE_URL:?FACTORY_WRITER_DATABASE_URL must identify factory_writer}

TICKET_ID=$(basename "$TICKET_FILE" .md | grep -oE '^SALSA-2-[0-9]+' || true)
[[ -n "$TICKET_ID" ]] || { echo "cannot derive SALSA-2-NN id from '$TICKET_FILE'" >&2; exit 1; }
TICKET_TITLE=$(head -1 "$ROOT/$TICKET_FILE" | sed 's/^# //')
PINNED_COMMIT=${PLAN_PINNED_COMMIT:-$(git -C "$ROOT" rev-parse HEAD)}
BUDGET_USD=${PLAN_BUDGET_USD:-5.0}
PURPOSE=${PLAN_PURPOSE:-"Produce an implementation plan for ticket $TICKET_TITLE, exactly as scoped by the ticket file included in the declared targets. The plan must decompose the ticket into ordered implementation steps for a single builder commit, honoring the ticket's acceptance criteria, Out-of-scope section, and permitted-dependency list. Flag any conflict with frozen contracts as an escalation rather than planning around it."}

WORK="$ROOT/.tmp/plan-$(echo "$TICKET_ID" | tr '[:upper:]' '[:lower:]')"
mkdir -p "$WORK"
CHECKOUT="$WORK/checkout-root/salsa"
if [[ ! -d "$CHECKOUT/.git" ]]; then
  rm -rf "$CHECKOUT"
  git clone --no-local --quiet "$ROOT" "$CHECKOUT"
fi
git -C "$CHECKOUT" fetch --quiet "$ROOT" "$PINNED_COMMIT"
git -C "$CHECKOUT" checkout --detach --quiet "$PINNED_COMMIT"
[[ -z "$(git -C "$CHECKOUT" status --porcelain)" ]]
[[ "$(git -C "$CHECKOUT" rev-parse HEAD)" == "$PINNED_COMMIT" ]]

REQUEST_ID=$(python3 - <<'PY'
import os, time, uuid
now_ms = int(time.time() * 1000)
random = os.urandom(10)
value = bytearray(16)
value[:6] = now_ms.to_bytes(6, "big")
value[6] = 0x70 | (random[0] & 0x0f)
value[7] = random[1]
value[8] = 0x80 | (random[2] & 0x3f)
value[9:] = random[3:]
print(uuid.UUID(bytes=bytes(value)))
PY
)
ATTEMPT="$WORK/attempt-$REQUEST_ID"
mkdir -p "$ATTEMPT"
printf '%s\n' "$REQUEST_ID" >"$WORK/latest-request-id"
CREATED_AT=$(date -u '+%Y-%m-%dT%H:%M:%SZ')

python3 - "$ATTEMPT/request.json" <<PY
import json, os, sys
paths = ["$TICKET_FILE"] + [p for p in """${EXTRA_PATHS[@]:-}""".split() if p]
request = {
    "schema_version": "request-envelope.v0",
    "id": "$REQUEST_ID",
    "created_at": "$CREATED_AT",
    "type": "plan",
    "requester": {"principal": "mario-guerra", "kind": "human"},
    "purpose": """$PURPOSE""",
    "targets": [{"repo": "mario-guerra/salsa", "ref": "$PINNED_COMMIT", "paths": paths}],
    "outcome": "A reviewed implementation plan for ticket $TICKET_ID",
    "risk": {"tier": "T0", "reversibility": "reversible"},
    "authority": {"max_credential_ttl_seconds": 300},
    "budgets": {"wall_time_seconds": 3600, "cost_usd": float("$BUDGET_USD")},
    "execution_profile": {"plane_requirements": ["linux-container"]},
    "rollout_profile": "plan-only",
}
with open(sys.argv[1], "w") as f:
    json.dump(request, f, separators=(",", ":"))
PY

psql "$WRITER_URL" -v ON_ERROR_STOP=1 -Atc \
  "SELECT current_user, to_regclass('public.evidence_records'), to_regclass('public.model_gateway_attribution')" \
  | tee "$ATTEMPT/database-preflight.txt"

(cd "$ROOT/crates" && cargo build -p intake --bin intake-server -p orchestration --bin planning-endpoint)
TOKEN=$(python3 -c 'import secrets; print(secrets.token_urlsafe(32))')
INTAKE_PID=""
ENDPOINT_PID=""
cleanup() {
  for pid in "$INTAKE_PID" "$ENDPOINT_PID"; do
    if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then
      kill "$pid"
      wait "$pid" 2>/dev/null || true
    fi
  done
}
trap cleanup EXIT

# SALSA-2-12 N1/N6: intake initiates the workflow at admission, so the
# planning-endpoint deployment must be registered before the intake POST.
SALSA_MODEL_GATEWAY_BASE_URL="$BASE_URL" \
SALSA_ATTRIBUTION_DATABASE_URL="$WRITER_URL" FACTORY_WRITER_DATABASE_URL="$WRITER_URL" \
SALSA_ARTIFACT_DATABASE_URL="$WRITER_URL" \
SALSA_OTLP_ENDPOINT=http://127.0.0.1:4318/v1/traces \
SALSA_CHECKOUT_ROOT="$WORK/checkout-root" \
SALSA_REPOSITORY_ROOT="$ROOT" SALSA_STAGE_CONTRACT_ROOT="$ROOT/contracts/stages" \
  "$ROOT/crates/target/debug/planning-endpoint" >"$ATTEMPT/planning-endpoint.log" 2>&1 &
ENDPOINT_PID=$!
for _ in $(seq 1 60); do
  curl --fail-with-body -sS -o "$ATTEMPT/deployment.json" \
    -X POST http://127.0.0.1:9070/deployments \
    -H 'Content-Type: application/json' \
    -d '{"uri":"http://host.docker.internal:9081"}' && break
  sleep 1
done
grep -q 'restate-sdk-rust/0.13.0' "$ATTEMPT/deployment.json"

# Context budget (operator knob): the repo-wide map grew past 256 KiB after
# the sprint-2 merges (283 KiB at 6b8e539); the map fail-closes rather than
# truncates, so this must track repo growth. Source context stays capped at
# SOURCE_CONTEXT_LIMIT_BYTES (256 KiB) independently of this value.
SALSA_OPERATOR_TOKEN="$TOKEN" SALSA_REPOSITORY_SLUG=mario-guerra/salsa \
SALSA_REPOSITORY_PATH="$CHECKOUT" SALSA_INTAKE_PORT=3000 \
SALSA_RESTATE_INGRESS_URL=http://127.0.0.1:8080 \
SALSA_CHECKOUT_REF=salsa SALSA_CONTEXT_BUDGET_BYTES=524288 \
  "$ROOT/crates/target/debug/intake-server" >"$ATTEMPT/intake.log" 2>&1 &
INTAKE_PID=$!
for _ in $(seq 1 60); do
  [[ "$(curl -sS -o /dev/null -w '%{http_code}' http://127.0.0.1:3000/requests/not-ready || true)" == 401 ]] && break
  sleep 1
done

HTTP_STATUS=$(curl -sS -o "$ATTEMPT/intake-response.json" -w '%{http_code}' \
  -X POST http://127.0.0.1:3000/requests \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  --data-binary @"$ATTEMPT/request.json")
[[ "$HTTP_STATUS" == 202 ]] || {
  echo "intake returned HTTP $HTTP_STATUS" >&2
  cat "$ATTEMPT/intake-response.json" >&2
  exit 1
}
echo "Intake HTTP 202 for request $REQUEST_ID (workflow initiated by intake)"
python3 -m json.tool "$ATTEMPT/intake-response.json"

# Monitor only (SALSA-2-12 N6): the same observation path as `salsa plan` —
# attribution progress until the terminal evidence record lands.
DEADLINE=$(( $(date +%s) + 3660 ))
TERMINAL=""
while [[ $(date +%s) -lt $DEADLINE ]]; do
  TERMINAL=$(psql "$WRITER_URL" -Atc \
    "SELECT seq || ' ' || (convert_from(envelope, 'UTF8')::json->'outcome'->>'status') || ' ' || coalesce(convert_from(envelope, 'UTF8')::json->'outcome'->'escalation'->>'gate', '-') FROM evidence_records WHERE request_id = '$REQUEST_ID' ORDER BY seq DESC LIMIT 1")
  [[ -n "$TERMINAL" ]] && break
  PROGRESS=$(psql "$WRITER_URL" -Atc \
    "SELECT count(*) || ' completed model calls; last recorded at ' || coalesce(max(recorded_at)::text, 'not yet') FROM model_gateway_attribution WHERE request_id = '$REQUEST_ID'")
  echo "$(date -u '+%Y-%m-%dT%H:%M:%SZ') request $REQUEST_ID: $PROGRESS"
  sleep 30
done
[[ -n "$TERMINAL" ]] || {
  echo "no terminal evidence record within the wall-time budget" >&2
  exit 1
}
read -r EVIDENCE_SEQ OUTCOME_STATUS OUTCOME_GATE <<<"$TERMINAL"
echo "terminal outcome: status=$OUTCOME_STATUS gate=$OUTCOME_GATE evidence_seq=$EVIDENCE_SEQ"
case "$OUTCOME_STATUS" in
  pending|accepted) ;;
  *)
    echo "planning run did not converge (status=$OUTCOME_STATUS)" >&2
    exit 1
    ;;
esac
echo "Planning run complete: ticket $TICKET_ID, request $REQUEST_ID"
echo "Artifacts: $ATTEMPT"
