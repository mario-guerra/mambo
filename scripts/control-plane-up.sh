#!/usr/bin/env bash
# One-command golden-path bootstrap and restart (operator runbook:
# infra/compose/README.md §"Engine restart procedure").
#
# Safe to run on a fresh checkout or repeatedly after editing
# infra/compose/.env or landing commits. Performs every prerequisite in
# order and verifies the full stack at the end:
#
#   1. Ensure pinned host publish scanners (gitleaks, cargo-deny) are
#      installed and on PATH (runs scripts/setup-scanners.sh if absent).
#   2. Rebuild the host engine binary and mambo CLI at HEAD.
#   3. Rebuild every code-serving compose image (intake, verify-chain,
#      alerter, backup, dashboard).
#   4. Bring up / recreate compose containers (reloads .env and exposes
#      Postgres on 127.0.0.1:15432).
#   5. Apply pending Postgres migrations (idempotent via mambo migrate).
#   6. Ensure pinned Plane A execution images (Squid proxy + sandbox
#      image from config/plane-a.toml) exist locally; pull or build via
#      infra/plane-a/build.sh when absent.
#   7. Restart THE host workflow engine (ADR-0014 S1+S2) so it runs the
#      rebuilt binary. Uses launchd when com.mambo.engine is installed,
#      nohup otherwise.
#   8. Verify host and engine liveness (mambo doctor).
#   9. Smoke-check the control-plane stack.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"
COMPOSE=(docker compose -f "$REPO_ROOT/infra/compose/docker-compose.yml")
PLANE_A_CONFIG="$REPO_ROOT/config/plane-a.toml"

[[ -f infra/compose/.env ]] || {
    echo "ERROR: infra/compose/.env is missing." >&2
    echo "  cp infra/compose/.env.example infra/compose/.env  # then fill in every value" >&2
    exit 1
}

HEAD_SHA=$(git rev-parse HEAD)

add_scanners_to_path() {
    for scanner_dir in "$HOME/.mambo-scanners"/*/; do
        [[ -d "$scanner_dir" ]] && export PATH="${scanner_dir%/}:$PATH"
    done
}

echo "==> [1/9] Ensuring pinned publish scanners (gitleaks, cargo-deny) are installed"
add_scanners_to_path
if ! command -v gitleaks >/dev/null 2>&1 || ! command -v cargo-deny >/dev/null 2>&1; then
    echo "    installing pinned scanners via scripts/setup-scanners.sh"
    "$REPO_ROOT/scripts/setup-scanners.sh"
    add_scanners_to_path
else
    echo "    scanners present ($(command -v gitleaks), $(command -v cargo-deny))"
fi

echo "==> [2/9] Building engine binary and mambo CLI at ${HEAD_SHA}"
(cd crates && MAMBO_BUILD_GIT_SHA="$HEAD_SHA" \
    cargo build --release -p orchestration -p mambo-cli --bin mambo-engine --bin mambo)

echo "==> [3/9] Building compose images (intake, verify-chain, alerter, backup, dashboard)"
MAMBO_BUILD_GIT_SHA="$HEAD_SHA" "${COMPOSE[@]}" build intake verify-chain alerter backup dashboard

echo "==> [4/9] Recreating containers (loads current .env)"
(
    set -a
    # shellcheck disable=SC1091
    . "$REPO_ROOT/infra/compose/.env"
    set +a
    [[ -n "${MAMBO_BACKUP_HOST_DIR:-}" ]] && mkdir -p "$MAMBO_BACKUP_HOST_DIR"
)
"${COMPOSE[@]}" --profile dev up -d

echo "==> [5/9] Applying database migrations (idempotent)"
(
    cd infra/compose
    set -a
    # shellcheck disable=SC1091
    . ./.env
    set +a
    # Wait briefly for postgres-dev (127.0.0.1:15432) to accept connections.
    for _ in $(seq 1 30); do
        if "${COMPOSE[@]}" exec -T postgres pg_isready -U postgres -d factory >/dev/null 2>&1; then
            break
        fi
        sleep 1
    done
    FACTORY_MIGRATE_DATABASE_URL="postgres://factory_migrate:${FACTORY_MIGRATE_PASSWORD}@127.0.0.1:15432/factory" \
        "$REPO_ROOT/crates/target/release/mambo" migrate
)

echo "==> [6/9] Ensuring pinned Plane A execution images are present"
extract_plane_a_value() {
    awk -v section="[$1]" -v key="$2" '
        $0 == section { in_section = 1; next }
        /^\[/ { in_section = 0 }
        in_section && $0 ~ ("^" key "[[:space:]]*=") {
            sub(/^[^"]*"/, "")
            sub(/".*$/, "")
            print
            exit
        }
    ' "$PLANE_A_CONFIG"
}
PROXY_IMAGE="$(extract_plane_a_value proxy image)"
SANDBOX_IMAGE="$(extract_plane_a_value sandbox_image reference)"
[[ -n "$PROXY_IMAGE" && -n "$SANDBOX_IMAGE" ]] || {
    echo "ERROR: cannot read pinned Plane A image references from $PLANE_A_CONFIG" >&2
    exit 1
}
if docker image inspect "$PROXY_IMAGE" >/dev/null 2>&1; then
    echo "    proxy image present ($PROXY_IMAGE)"
else
    echo "    pulling pinned proxy image ($PROXY_IMAGE)"
    docker pull "$PROXY_IMAGE"
fi
if docker image inspect "$SANDBOX_IMAGE" >/dev/null 2>&1; then
    echo "    sandbox image present ($SANDBOX_IMAGE)"
else
    echo "    pinned sandbox image missing; building and pinning via infra/plane-a/build.sh --pin"
    "$REPO_ROOT/infra/plane-a/build.sh" --pin
fi

echo "==> [7/9] Restarting host workflow engine"
mkdir -p .tmp
log=".tmp/host-engine.log"
launchd_target="gui/$(id -u)/com.mambo.engine"
if launchctl print "$launchd_target" >/dev/null 2>&1; then
    # Supervised deployment (infra/host/com.mambo.engine.plist): launchd
    # owns the process; kickstart -k replaces it with the rebuilt binary
    # and keeps restart-on-crash in force.
    echo "    supervised by launchd ($launchd_target); kickstarting"
    : > "$log"
    launchctl kickstart -k "$launchd_target"
else
    old_pid=$(pgrep -f "target/release/mambo-engine" || true)
    if [[ -n "$old_pid" ]]; then
        echo "    stopping previous engine (pid $old_pid)"
        kill $old_pid
        for _ in $(seq 1 10); do
            kill -0 $old_pid 2>/dev/null || break
            sleep 1
        done
    fi
    : > "$log"
    echo "    NOTE: no launchd job installed; starting unsupervised (see"
    echo "    infra/compose/README.md §'Host engine supervision (launchd)')"
    nohup ./scripts/engine-host.sh > "$log" 2>&1 &
fi
up=""
for _ in $(seq 1 90); do
    if grep -q "engine: resume loop up" "$log" 2>/dev/null; then
        up=yes
        break
    fi
    sleep 1
done
[[ -n "$up" ]] || {
    echo "ERROR: engine resume loop did not come up; last log lines:" >&2
    tail -20 "$log" >&2 || true
    exit 1
}
echo "    resume loop up (log: $log)"

echo "==> [8/9] Verifying engine liveness (doctor)"
(cd infra/compose && set -a && . ./.env && set +a && \
    FACTORY_WRITER_DATABASE_URL="postgres://factory_writer:${FACTORY_WRITER_PASSWORD}@127.0.0.1:15432/factory" \
    "$REPO_ROOT/crates/target/release/mambo" doctor)

echo "==> [9/9] Smoke check"
(cd infra/compose && ./smoke.sh)

echo "OK: control plane is serving $HEAD_SHA"

# A child process cannot alter the parent shell's PATH; remind instead.
if ! command -v mambo >/dev/null 2>&1; then
    echo
    echo "NOTE: the mambo CLI is built but not on your PATH. Run:"
    echo "  export PATH=\"\$PWD/crates/target/release:\$PATH\""
    echo "or add that line to your shell profile."
fi
