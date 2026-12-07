#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../.." && pwd)
WORK="$ROOT/.tmp/sf-1-17"
VERSION="1.8.1-hotfix.2"
ARCH=$(uname -m)
[[ $(uname -s) == Darwin && ( "$ARCH" == arm64 || "$ARCH" == x86_64 ) ]] || {
  echo "live crash/resume test supports arm64/x86_64 macOS" >&2; exit 1;
}
[[ "$ARCH" == arm64 ]] && ASSET_ARCH=aarch64 || ASSET_ARCH=x86_64
ASSET="restate-server-${ASSET_ARCH}-apple-darwin.tar.xz"
SERVER="$WORK/restate-server-${ASSET_ARCH}-apple-darwin/restate-server"
DATA="$WORK/data"; EFFECTS="$WORK/effects.log"; POSTGRES_CONTAINER="mambo-sf-1-17-postgres"
SERVER_PID=""; ENDPOINT_PID=""; PROVIDER_PID=""; INVOCATION_PID=""
cleanup() {
  for pid in "$ENDPOINT_PID" "$PROVIDER_PID" "$SERVER_PID"; do
    if [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null; then kill "$pid"; wait "$pid" 2>/dev/null || true; fi
  done
  docker rm -f "$POSTGRES_CONTAINER" >/dev/null 2>&1 || true
}
trap cleanup EXIT
mkdir -p "$WORK/checkout-root/fixture/src"
rm -rf "$DATA" "$WORK/target"; rm -f "$EFFECTS" "$WORK"/*.log "$WORK"/*.json
printf 'pub fn live_fixture() {}\n' >"$WORK/checkout-root/fixture/src/lib.rs"
if [[ ! -x "$SERVER" ]]; then
  curl -fL "https://github.com/restatedev/restate/releases/download/v${VERSION}/${ASSET}" -o "$WORK/$ASSET"
  curl -fsSL "https://github.com/restatedev/restate/releases/download/v${VERSION}/${ASSET}.sha256" -o "$WORK/$ASSET.sha256"
  EXPECTED=$(awk '{print $1}' "$WORK/$ASSET.sha256"); ACTUAL=$(shasum -a 256 "$WORK/$ASSET" | awk '{print $1}')
  [[ "$EXPECTED" == "$ACTUAL" ]] || { echo "Restate checksum mismatch" >&2; exit 1; }
  tar -xJf "$WORK/$ASSET" -C "$WORK"
fi
docker rm -f "$POSTGRES_CONTAINER" >/dev/null 2>&1 || true
docker run -d --rm --name "$POSTGRES_CONTAINER" -p 127.0.0.1:25432:5432 \
  -e POSTGRES_DB=factory -e POSTGRES_USER=postgres -e POSTGRES_PASSWORD=super \
  -e FACTORY_MIGRATE_PASSWORD=migrate -e FACTORY_WRITER_PASSWORD=writer \
  -v "$ROOT/infra/compose/postgres-init:/docker-entrypoint-initdb.d:ro" postgres:16.6-alpine >/dev/null
MIGRATE_URL='postgresql://factory_migrate:migrate@127.0.0.1:25432/factory'
WRITER_URL='postgresql://factory_writer:writer@127.0.0.1:25432/factory'
for _ in $(seq 1 60); do PGPASSWORD=migrate psql "$MIGRATE_URL" -c 'SELECT 1' >/dev/null 2>&1 && break; sleep 1; done
PGPASSWORD=migrate psql "$MIGRATE_URL" -v ON_ERROR_STOP=1 -f "$ROOT/crates/evidence/migrations/0001_evidence_store.sql" >/dev/null
PGPASSWORD=migrate psql "$MIGRATE_URL" -v ON_ERROR_STOP=1 -f "$ROOT/crates/model-gateway/migrations/0001_model_attribution.sql" >/dev/null
PGPASSWORD=migrate psql "$MIGRATE_URL" -v ON_ERROR_STOP=1 -f "$ROOT/crates/artifact-store/migrations/0001_artifact_store.sql" >/dev/null
PGPASSWORD=migrate psql "$MIGRATE_URL" -v ON_ERROR_STOP=1 -c \
  'GRANT INSERT, SELECT ON model_gateway_attribution, model_gateway_input_artifact_attribution TO factory_writer; GRANT USAGE, SELECT ON SEQUENCE model_gateway_attribution_invocation_id_seq TO factory_writer;' >/dev/null
(cd "$ROOT/crates" && CARGO_TARGET_DIR="$WORK/target" cargo build -p orchestration --bin planning-endpoint)
python3 "$ROOT/crates/orchestration/scripts/fake-openai.py" >"$WORK/provider.log" 2>&1 & PROVIDER_PID=$!
"$SERVER" --base-dir "$DATA" --node-name sf-1-17 --auto-provision true \
  --bind-address 127.0.0.1:5123 --advertised-address http://127.0.0.1:5123 --no-logo >"$WORK/server.log" 2>&1 & SERVER_PID=$!
for _ in $(seq 1 60); do curl --max-time 1 -fsS http://127.0.0.1:8080/restate/health >/dev/null 2>&1 && break; sleep 1; done
start_endpoint() {
  local failpoint=${1:-}
  if [[ -n "$failpoint" ]]; then export MAMBO_EVIDENCE_COMMIT_FAILPOINT="$failpoint"; else unset MAMBO_EVIDENCE_COMMIT_FAILPOINT || true; fi
  MAMBO_MODEL_GATEWAY_BASE_URL=http://127.0.0.1:18080 MAMBO_MODEL_GATEWAY_API_KEY=fixture \
  MAMBO_ATTRIBUTION_DATABASE_URL="$WRITER_URL" FACTORY_WRITER_DATABASE_URL="$WRITER_URL" \
  MAMBO_PLANNING_EFFECT_LOG="$EFFECTS" MAMBO_CHECKOUT_ROOT="$WORK/checkout-root" \
  MAMBO_ARTIFACT_DATABASE_URL="$WRITER_URL" MAMBO_REPOSITORY_ROOT="$ROOT" \
  MAMBO_STAGE_CONTRACT_ROOT="$ROOT/contracts/stages" \
  "$WORK/target/debug/planning-endpoint" >>"$WORK/endpoint.log" 2>&1 & ENDPOINT_PID=$!
}
stop_endpoint() { kill "$ENDPOINT_PID"; wait "$ENDPOINT_PID" 2>/dev/null || true; ENDPOINT_PID=""; }
start_endpoint
for _ in $(seq 1 30); do
  curl -fsS -X POST http://127.0.0.1:9070/deployments -H 'content-type: application/json' \
    -d '{"uri":"http://127.0.0.1:9081"}' >"$WORK/deployment.json" 2>/dev/null && break
  sleep 1
done
grep -q 'restate-sdk-rust/0.13.0' "$WORK/deployment.json"
make_body() {
  local id=$1 output=$2
  printf '{"request":{"request":{"schema_version":"request-envelope.v0","id":"%s","created_at":"2026-11-17T12:00:00Z","type":"plan","requester":{"principal":"operator","kind":"human"},"purpose":"Live durable plan","targets":[{"repo":"fixture/repo","ref":"HEAD","paths":["src/lib.rs"]}],"outcome":"Planning package","risk":{"tier":"T0","reversibility":"reversible"},"authority":{"max_credential_ttl_seconds":300},"budgets":{"wall_time_seconds":3600,"cost_usd":20.0},"execution_profile":{"plane_requirements":["linux-container"]},"rollout_profile":"plan-only"},"target_refs":["fixture/repo@0123456789abcdef"],"checkout_ref":"fixture","context_budget_bytes":1000000}}' \
    "$id" >"$output"
}
BASE_ID=01900000-0000-7000-8000-000000000211; RESUME_ID=01900000-0000-7000-8000-000000000212
make_body "$BASE_ID" "$WORK/baseline-body.json"
curl -fsS -X POST "http://127.0.0.1:8080/PlanWorkflow/${BASE_ID}/plan" -H 'content-type: application/json' \
  --data-binary @"$WORK/baseline-body.json" >"$WORK/baseline-result.json"
stop_endpoint; rm -f "$EFFECTS" "$WORK/evidence-committed"; start_endpoint "$WORK/evidence-committed"
make_body "$RESUME_ID" "$WORK/resumed-body.json"
curl -fsS -X POST "http://127.0.0.1:8080/PlanWorkflow/${RESUME_ID}/plan" -H 'content-type: application/json' \
  --data-binary @"$WORK/resumed-body.json" >"$WORK/resumed-result.json" & INVOCATION_PID=$!
for _ in $(seq 1 600); do [[ -f "$WORK/evidence-committed" ]] && break; sleep 0.05; done
[[ -f "$WORK/evidence-committed" ]] || { echo 'terminal evidence commit failpoint was not reached' >&2; exit 1; }
stop_endpoint; start_endpoint; wait "$INVOCATION_PID"
for marker in intake-classify context-snapshot architect revise happy-gate tickets; do
  ACTUAL=$(grep -c "^${marker}$" "$EFFECTS" || true); [[ "$ACTUAL" -eq 1 ]] || { echo "$marker count $ACTUAL" >&2; exit 1; }
done
[[ $(grep -c '^critique$' "$EFFECTS" || true) -eq 2 ]] || { echo "critique repeated" >&2; exit 1; }
for id in "$BASE_ID" "$RESUME_ID"; do
  COUNT=$(PGPASSWORD=writer psql "$WRITER_URL" -Atc "SELECT count(*) FROM evidence_records WHERE request_id = '$id'")
  [[ "$COUNT" -eq 1 ]] || { echo "request $id evidence count $COUNT" >&2; exit 1; }
  ATTRIBUTIONS=$(PGPASSWORD=writer psql "$WRITER_URL" -Atc "SELECT count(*) FROM model_gateway_attribution WHERE request_id = '$id'")
  [[ "$ATTRIBUTIONS" -eq 6 ]] || { echo "request $id attribution count $ATTRIBUTIONS" >&2; exit 1; }
done
python3 "$ROOT/crates/orchestration/scripts/compare-live.py" "$WORK/baseline-result.json" "$WORK/resumed-result.json"
echo 'PASS: crash after evidence commit resumed with no repeated stages, one append, and identical envelope'
