#!/usr/bin/env bash
# One-command control-plane bring-up / restart (operator runbook:
# infra/compose/README.md §"Endpoint restart procedure").
#
# Run from anywhere after editing infra/compose/.env or landing commits.
# It performs the full procedure in the required order and verifies the
# serving identity at the end. Safe to run repeatedly.
#
#   1. Rebuild the host endpoint binary at HEAD.
#   2. Rebuild the compose images that serve code (dashboard) with the
#      HEAD sha baked in.
#   3. Recreate the containers ("docker compose restart" does NOT reload
#      .env — recreation does).
#   4. Restart THE host workflow endpoint (ADR-0014 S1: the sole
#      deployment) so it serves the rebuilt binary. Uses launchd when the
#      com.mambo.endpoint job is installed, nohup otherwise.
#   5. Verify the serving build identity equals HEAD.
#   6. Smoke-check the stack.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"
COMPOSE=(docker compose -f "$REPO_ROOT/infra/compose/docker-compose.yml")

[[ -f infra/compose/.env ]] || {
    echo "ERROR: infra/compose/.env is missing." >&2
    echo "  cp infra/compose/.env.example infra/compose/.env  # then fill in every value" >&2
    exit 1
}

HEAD_SHA=$(git rev-parse HEAD)

echo "==> [1/6] Building host endpoint binary and mambo CLI at ${HEAD_SHA}"
(cd crates && MAMBO_BUILD_GIT_SHA="$HEAD_SHA" \
    cargo build --release -p orchestration -p mambo-cli --bin planning-endpoint --bin mambo)

echo "==> [2/6] Building compose images"
MAMBO_BUILD_GIT_SHA="$HEAD_SHA" "${COMPOSE[@]}" build dashboard

echo "==> [3/6] Recreating containers (loads current .env)"
"${COMPOSE[@]}" --profile dev up -d

echo "==> [4/6] Restarting host workflow endpoint"
mkdir -p .tmp
log=".tmp/host-endpoint.log"
launchd_target="gui/$(id -u)/com.mambo.endpoint"
if launchctl print "$launchd_target" >/dev/null 2>&1; then
    # Supervised deployment (infra/host/com.mambo.endpoint.plist): launchd
    # owns the process; kickstart -k replaces it with the rebuilt binary
    # and keeps restart-on-crash in force.
    echo "    supervised by launchd ($launchd_target); kickstarting"
    : > "$log"
    launchctl kickstart -k "$launchd_target"
else
    port="${MAMBO_HOST_ENDPOINT_PORT:-9082}"
    old_pid=$(lsof -nP -tiTCP:"$port" -sTCP:LISTEN || true)
    if [[ -n "$old_pid" ]]; then
        echo "    stopping previous endpoint (pid $old_pid)"
        kill "$old_pid"
        for _ in $(seq 1 10); do
            kill -0 "$old_pid" 2>/dev/null || break
            sleep 1
        done
    fi
    : > "$log"
    echo "    NOTE: no launchd job installed; starting unsupervised (see"
    echo "    infra/compose/README.md §'Host endpoint supervision (launchd)')"
    nohup ./scripts/execution-endpoint-host.sh > "$log" 2>&1 &
fi
registered=""
for _ in $(seq 1 90); do
    if grep -q "deployment .* registered" "$log" 2>/dev/null; then
        registered=yes
        break
    fi
    sleep 1
done
[[ -n "$registered" ]] || {
    echo "ERROR: host endpoint did not register; last log lines:" >&2
    tail -20 "$log" >&2 || true
    exit 1
}
echo "    registered (log: $log)"

echo "==> [5/6] Verifying serving identity"
identity=$(curl -s -X POST http://127.0.0.1:8080/EndpointIdentity/identity)
echo "    $identity"
build_sha=$(printf '%s' "$identity" | python3 -c \
    'import json,sys; print(json.load(sys.stdin).get("build_sha",""))' 2>/dev/null || true)
if [[ "$build_sha" != "$HEAD_SHA" ]]; then
    echo "ERROR: serving build_sha (${build_sha:-unknown}) != HEAD ($HEAD_SHA)" >&2
    exit 1
fi

echo "==> [6/6] Smoke check"
(cd infra/compose && ./smoke.sh)

echo "OK: control plane is serving $HEAD_SHA"

# A child process cannot alter the parent shell's PATH; remind instead.
if ! command -v mambo >/dev/null 2>&1; then
    echo
    echo "NOTE: the mambo CLI is built but not on your PATH. Run:"
    echo "  export PATH=\"\$PWD/crates/target/release:\$PATH\""
    echo "or add that line to your shell profile."
fi
