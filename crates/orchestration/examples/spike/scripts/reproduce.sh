#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/../../../../.." && pwd)
WORK="$ROOT/.tmp/sf-1-02"
VERSION="1.8.1-hotfix.2"
ARCH=$(uname -m)
OS=$(uname -s)

if [[ "$OS" != "Darwin" || ( "$ARCH" != "arm64" && "$ARCH" != "x86_64" ) ]]; then
  echo "This reproduction script currently supports arm64/x86_64 macOS." >&2
  exit 1
fi

case "$ARCH" in
  arm64) ASSET_ARCH="aarch64" ;;
  x86_64) ASSET_ARCH="x86_64" ;;
esac

ASSET="restate-server-${ASSET_ARCH}-apple-darwin.tar.xz"
DOWNLOAD="$WORK/$ASSET"
SERVER_DIR="$WORK/restate-server-${ASSET_ARCH}-apple-darwin"
SERVER="$SERVER_DIR/restate-server"
DATA="$WORK/data"
EFFECTS="$WORK/effects.log"
SERVER_LOG="$WORK/server.log"
ENDPOINT_LOG="$WORK/endpoint.log"
SERVER_PID=""
ENDPOINT_PID=""

cleanup() {
  if [[ -n "$ENDPOINT_PID" ]] && kill -0 "$ENDPOINT_PID" 2>/dev/null; then
    kill "$ENDPOINT_PID"
    wait "$ENDPOINT_PID" 2>/dev/null || true
  fi
  if [[ -n "$SERVER_PID" ]] && kill -0 "$SERVER_PID" 2>/dev/null; then
    kill "$SERVER_PID"
    wait "$SERVER_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT

mkdir -p "$WORK"
rm -rf "$DATA"
rm -f "$EFFECTS" "$SERVER_LOG" "$ENDPOINT_LOG" "$WORK"/*.json

if [[ ! -x "$SERVER" ]]; then
  curl -fL "https://github.com/restatedev/restate/releases/download/v${VERSION}/${ASSET}" -o "$DOWNLOAD"
  curl -fsSL "https://github.com/restatedev/restate/releases/download/v${VERSION}/${ASSET}.sha256" -o "$DOWNLOAD.sha256"
  EXPECTED=$(awk '{print $1}' "$DOWNLOAD.sha256")
  ACTUAL=$(shasum -a 256 "$DOWNLOAD" | awk '{print $1}')
  [[ "$EXPECTED" == "$ACTUAL" ]] || { echo "Restate server checksum mismatch" >&2; exit 1; }
  tar -xJf "$DOWNLOAD" -C "$WORK"
fi

cd "$ROOT/crates"
cargo build -p orchestration --example spike

"$SERVER" \
  --base-dir "$DATA" \
  --node-name sf-1-02 \
  --auto-provision true \
  --bind-address 127.0.0.1:5122 \
  --advertised-address http://127.0.0.1:5122 \
  --no-logo >"$SERVER_LOG" 2>&1 &
SERVER_PID=$!

for _ in $(seq 1 60); do
  if curl --max-time 1 -fsS http://127.0.0.1:8080/restate/health >/dev/null 2>&1; then
    break
  fi
  sleep 1
done
curl --max-time 2 -fsS http://127.0.0.1:8080/restate/health >/dev/null

start_endpoint() {
  SPIKE_EFFECT_LOG="$EFFECTS" "$ROOT/crates/target/debug/examples/spike" >>"$ENDPOINT_LOG" 2>&1 &
  ENDPOINT_PID=$!
}

stop_endpoint() {
  kill "$ENDPOINT_PID"
  wait "$ENDPOINT_PID" 2>/dev/null || true
  ENDPOINT_PID=""
}

wait_for_effect() {
  local effect=$1
  local expected=$2
  for _ in $(seq 1 30); do
    local actual
    actual=$(grep -c "^${effect}$" "$EFFECTS" 2>/dev/null || true)
    if [[ "$actual" -ge "$expected" ]]; then
      return
    fi
    sleep 1
  done
  echo "Timed out waiting for effect: $effect" >&2
  exit 1
}

assert_effect_once() {
  local effect=$1
  local actual
  actual=$(grep -c "^${effect}$" "$EFFECTS" || true)
  [[ "$actual" == "1" ]] || { echo "Expected one '$effect' effect, got $actual" >&2; exit 1; }
}

invoke_async() {
  local key=$1
  local body=$2
  local output=$3
  curl -fsS -X POST "http://127.0.0.1:8080/SpikeWorkflow/${key}/run" \
    -H 'content-type: application/json' -d "$body" >"$output" &
  INVOCATION_PID=$!
}

start_endpoint
for _ in $(seq 1 30); do
  if curl -fsS -X POST http://127.0.0.1:9070/deployments \
    -H 'content-type: application/json' \
    -d '{"uri":"http://127.0.0.1:9080"}' >"$WORK/deployment.json" 2>/dev/null; then
    break
  fi
  sleep 1
done
grep -q 'restate-sdk-rust/0.13.0' "$WORK/deployment.json"

echo '[1/5] sequential journal replay'
invoke_async sequential-restart '{"scenario":"sequential","timer_seconds":0,"max_loops":0}' "$WORK/sequential.json"
SEQUENTIAL_PID=$INVOCATION_PID
wait_for_effect 'sequential:step-2' 1
stop_endpoint
start_endpoint
wait "$SEQUENTIAL_PID"
assert_effect_once 'sequential:step-1'
assert_effect_once 'sequential:step-2'
assert_effect_once 'sequential:step-3'
grep -q 'three journaled steps completed' "$WORK/sequential.json"

echo '[2/5] durable 60-second timer across endpoint restart'
TIMER_STARTED=$(date +%s)
invoke_async timer-restart '{"scenario":"timer","timer_seconds":60,"max_loops":0}' "$WORK/timer.json"
TIMER_PID=$INVOCATION_PID
sleep 3
stop_endpoint
start_endpoint
wait "$TIMER_PID"
TIMER_ELAPSED=$(( $(date +%s) - TIMER_STARTED ))
[[ "$TIMER_ELAPSED" -ge 60 ]] || { echo "Timer returned after only ${TIMER_ELAPSED}s" >&2; exit 1; }
assert_effect_once 'timer:completed'
grep -q 'durable timer completed after 60 seconds' "$WORK/timer.json"

echo '[3/5] bounded loop replay'
invoke_async loop-restart '{"scenario":"loop","timer_seconds":0,"max_loops":3}' "$WORK/loop.json"
LOOP_PID=$INVOCATION_PID
wait_for_effect 'loop:iteration-2' 1
stop_endpoint
start_endpoint
wait "$LOOP_PID"
assert_effect_once 'loop:iteration-1'
assert_effect_once 'loop:iteration-2'
assert_effect_once 'loop:iteration-3'
grep -q '3 bounded iterations completed' "$WORK/loop.json"

echo '[4/5] workflow-key idempotency'
invoke_async same-workflow-key '{"scenario":"idempotency","timer_seconds":0,"max_loops":0}' "$WORK/idempotency-1.json"
IDEMPOTENCY_PID=$INVOCATION_PID
wait_for_effect 'idempotency:executed' 1
IDEMPOTENCY_STATUS=$(curl -sS -o "$WORK/idempotency-2.json" -w '%{http_code}' \
  -X POST http://127.0.0.1:8080/SpikeWorkflow/same-workflow-key/run \
  -H 'content-type: application/json' \
  -d '{"scenario":"idempotency","timer_seconds":0,"max_loops":0}')
[[ "$IDEMPOTENCY_STATUS" == "409" ]] || {
  echo "Expected duplicate workflow key to return 409, got $IDEMPOTENCY_STATUS" >&2
  exit 1
}
wait "$IDEMPOTENCY_PID"
assert_effect_once 'idempotency:executed'

echo '[5/5] typed workflow-to-service call'
curl -fsS -X POST http://127.0.0.1:8080/SpikeWorkflow/typed-service-call/run \
  -H 'content-type: application/json' \
  -d '{"scenario":"service-call","timer_seconds":0,"max_loops":0}' >"$WORK/service-call.json"
grep -q 'plan:accepted:request-42' "$WORK/service-call.json"

printf 'PASS: all five capabilities reproduced (timer elapsed: %ss)\n' "$TIMER_ELAPSED"
cat "$EFFECTS"
