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
#   2. Rebuild the host engine binary, mambo CLI, and mcp-operator at HEAD.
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

NO_BUILD=false
for arg in "$@"; do
    case "$arg" in
        --no-build) NO_BUILD=true ;;
        -h|--help)
            echo "Usage: $0 [--no-build]"
            echo "  --no-build  Skip host binary and compose image rebuilds (fast .env/config restart)."
            exit 0
            ;;
        *)
            echo "ERROR: unknown argument '$arg' (expected --no-build)" >&2
            exit 2
            ;;
    esac
done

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

if [[ "$NO_BUILD" == true ]]; then
    echo "==> [2/9] Skipping host binary build (--no-build)"
    [[ -x "$REPO_ROOT/crates/target/release/mambo-engine" \
        && -x "$REPO_ROOT/crates/target/release/mambo" \
        && -x "$REPO_ROOT/crates/target/release/mcp-operator" ]] || {
        echo "ERROR: --no-build requires existing release binaries; re-run without --no-build first." >&2
        exit 1
    }
    echo "==> [3/9] Skipping compose image builds (--no-build)"
else
    echo "==> [2/9] Building mambo-engine, mambo CLI, and mcp-operator at ${HEAD_SHA}"
    (cd crates && MAMBO_BUILD_GIT_SHA="$HEAD_SHA" \
        cargo build --release -p orchestration -p mambo-cli -p mcp-operator \
            --bin mambo-engine --bin mambo --bin mcp-operator)

    echo "==> [3/9] Building compose images (intake, verify-chain, alerter, backup, dashboard)"
    # Cap concurrent Rust release builds inside the Docker VM so 5 simultaneous
    # rustc invocations don't starve VM CPU/RAM or trip Docker Desktop's fs watchdog.
    COMPOSE_PARALLEL_LIMIT="${MAMBO_COMPOSE_PARALLEL_LIMIT:-2}" \
        MAMBO_BUILD_GIT_SHA="$HEAD_SHA" \
        "${COMPOSE[@]}" build intake verify-chain alerter backup dashboard
fi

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
# Keep the loopback Plane A registry and egress network running so digest-pinned
# pulls survive Docker Desktop restarts without connection-refused errors.
docker compose -f "$REPO_ROOT/infra/plane-a/docker-compose.yml" up -d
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

active_routing=$(
    set -a
    # shellcheck disable=SC1091
    . "$REPO_ROOT/infra/compose/.env"
    set +a
    echo "${MAMBO_ROUTING_TABLE_PATH:-config/routing.v2.toml}"
)
active_harness=$(
    set -a
    # shellcheck disable=SC1091
    . "$REPO_ROOT/infra/compose/.env"
    set +a
    echo "${MAMBO_HARNESS_PATH:-config/harness.v1.toml}"
)
short_sha="${HEAD_SHA:0:12}"

if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
    # Blue Note Cleanroom — Off-Kilter Edition (site/app/globals.css):
    # Amber = brand, Emerald = verified states ONLY, Cream/Muted/Steel = cleanroom UI.
    c_amber_hi=$'\033[1;38;2;255;194;36m'   # #FFC224
    c_amber=$'\033[1;38;2;245;158;11m'      # #F59E0B
    c_amber_mid=$'\033[1;38;2;217;119;6m'   # #D97706
    c_emerald=$'\033[1;38;2;16;185;129m'    # #10B981
    c_cream=$'\033[38;2;244;241;234m'       # #F4F1EA
    c_muted=$'\033[38;2;139;148;158m'       # #8B949E
    c_steel=$'\033[38;2;72;82;98m'          # lifted #262C36 for dark terminals
    c_reset=$'\033[0m'
else
    c_amber_hi=""
    c_amber=""
    c_amber_mid=""
    c_emerald=""
    c_cream=""
    c_muted=""
    c_steel=""
    c_reset=""
fi

printf '\n'
printf '        %s///%s  %sMOSTLY AUTONOMOUS MANAGED BUILD ORCHESTRATION%s  %s///%s\n' \
    "${c_amber_mid}" "${c_reset}" "${c_muted}" "${c_reset}" "${c_amber_mid}" "${c_reset}"
printf '%s         __  ___   ___      __  ___   ____    ____%s\n' "${c_amber_hi}" "${c_reset}"
printf '%s        /  |/  /  /   |    /  |/  /  / __ )  / __ \\%s\n' "${c_amber_hi}" "${c_reset}"
printf '%s       / /|_/ /  / /| |   / /|_/ /  / __  | / / / /%s    %s╱‾‾‾‾‾‾‾‾‾‾‾‾‾‾‾‾‾‾‾‾‾╱%s\n' \
    "${c_amber}" "${c_reset}" "${c_emerald}" "${c_reset}"
printf '%s      / /  / /  / ___ |  / /  / /  / /_/ / / /_/ /%s    %s╱  ● LIVE · VERIFIED  ╱%s\n' \
    "${c_amber}" "${c_reset}" "${c_emerald}" "${c_reset}"
printf '%s     /_/  /_/  /_/  |_| /_/  /_/  /_____/  \\____/%s    %s╱_____________________╱%s\n' \
    "${c_amber_mid}" "${c_reset}" "${c_emerald}" "${c_reset}"
printf '   %s///%s%s───────────────────────────────────────────────────────────────────%s%s///%s\n' \
    "${c_amber_mid}" "${c_reset}" "${c_steel}" "${c_reset}" "${c_amber_mid}" "${c_reset}"
printf '\n'
printf '   %scommit   %s  %s%s%s %s(%s)%s\n' \
    "${c_muted}" "${c_reset}" "${c_cream}" "${short_sha}" "${c_reset}" "${c_muted}" "${HEAD_SHA}" "${c_reset}"
printf '   %srouting  %s  %s%s%s\n' "${c_muted}" "${c_reset}" "${c_cream}" "${active_routing}" "${c_reset}"
printf '   %sharness  %s  %s%s%s\n' "${c_muted}" "${c_reset}" "${c_cream}" "${active_harness}" "${c_reset}"
printf '   %sdashboard%s  %shttp://127.0.0.1:8088%s\n' "${c_muted}" "${c_reset}" "${c_amber}" "${c_reset}"
printf '   %sintake   %s  %shttp://127.0.0.1:3000%s\n' "${c_muted}" "${c_reset}" "${c_cream}" "${c_reset}"
printf '   %sengine   %s  %s%s%s\n' "${c_muted}" "${c_reset}" "${c_cream}" "${log}" "${c_reset}"
printf '   %s─────────────────────────────────────────────────────────────────────────%s\n' \
    "${c_steel}" "${c_reset}"
printf '\n'
scanner_path_prefix=""
for bin in gitleaks cargo-deny; do
    bin_dir="$(dirname "$(command -v "$bin")")"
    case ":$scanner_path_prefix:" in
        *":$bin_dir:"*) ;;
        *) scanner_path_prefix="${scanner_path_prefix:+${scanner_path_prefix}:}${bin_dir}" ;;
    esac
done
printf '   %sNEXT MOVES (one-time host setup)%s\n' "${c_amber_hi}" "${c_reset}"
printf '   %s1. Add `mambo` + scanners to PATH and export required host env vars%s\n' "${c_cream}" "${c_reset}"
printf '      %s(add to ~/.zshrc or ~/.bashrc, or paste into your current shell):%s\n' "${c_muted}" "${c_reset}"
printf '      %sexport PATH="%s/crates/target/release:%s:$PATH"%s\n' \
    "${c_amber}" "${REPO_ROOT}" "${scanner_path_prefix}" "${c_reset}"
printf '      %sexport MAMBO_LOCAL_PUBLISH_REPO="%s"%s\n' \
    "${c_amber}" "${REPO_ROOT}" "${c_reset}"
printf '      %sexport FACTORY_WRITER_DATABASE_URL="postgres://factory_writer:$(. "%s/infra/compose/.env" && printf %%s "$FACTORY_WRITER_PASSWORD")@127.0.0.1:15432/factory"%s\n' \
    "${c_amber}" "${REPO_ROOT}" "${c_reset}"
printf '   %s2. Connect your coding agent as Foreman (MCP server):%s\n' "${c_cream}" "${c_reset}"
printf '      %sSet this script as the stdio MCP server command in your agent (do NOT%s\n' "${c_muted}" "${c_reset}"
printf '      %srun it directly; reconnect your agent after rebuilds):%s\n' "${c_muted}" "${c_reset}"
printf '      %s%s/scripts/mcp-operator-launch.sh%s\n' "${c_amber}" "${REPO_ROOT}" "${c_reset}"
printf '   %s3. Submit work:%s\n' "${c_cream}" "${c_reset}"
printf '      %sTell your agent to run a ticket or epic through MAMBO, or run:%s\n' "${c_muted}" "${c_reset}"
printf '      %smambo plan <ticket.md>%s  %s(watch progress at http://127.0.0.1:8088)%s\n' \
    "${c_cream}" "${c_reset}" "${c_muted}" "${c_reset}"
