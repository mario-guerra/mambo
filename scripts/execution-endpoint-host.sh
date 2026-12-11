#!/usr/bin/env bash
# Host-process planning/execution endpoint (runbook: infra/compose/README.md
# §"Endpoint restart procedure", host-process deployments).
#
# WHY THIS EXISTS: the compose planning-endpoint container has no Docker CLI
# and no Docker socket, so ExecutionWorkflow cannot launch the Plane A
# sandbox from inside it. Running the same binary as a host process gives
# execution the host Docker daemon while serving the identical workflow
# surface. Registration makes this the latest deployment version; new
# invocations route here, in-flight ones drain on the container.
#
# CAVEATS:
#   - The pinned checkout is synced to repo HEAD at startup; restart after
#     landing commits that a run must see.
#   - A compose planning-endpoint restart re-registers the container as the
#     latest version (which cannot execute). Re-run this script after any
#     compose planning-endpoint restart.
#
# Contains NO secrets: credentials come from gitignored infra/compose/.env.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$REPO_ROOT/infra/compose/.env"
BIND_PORT="${MAMBO_HOST_ENDPOINT_PORT:-9082}"
CHECKOUT_ROOT="${MAMBO_HOST_CHECKOUT_ROOT:-$HOME/.mambo/checkouts}"

[[ -f "$ENV_FILE" ]] || { echo "missing $ENV_FILE" >&2; exit 1; }
set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a

BIN="$REPO_ROOT/crates/target/release/planning-endpoint"
[[ -x "$BIN" ]] || {
    echo "build first: cd crates && MAMBO_BUILD_GIT_SHA=\$(git -C .. rev-parse HEAD) cargo build --release -p orchestration --bin planning-endpoint" >&2
    exit 1
}

# Pinned checkout sync (mirrors planning-endpoint-entrypoint.sh).
checkout="$CHECKOUT_ROOT/mambo"
mkdir -p "$CHECKOUT_ROOT"
if [[ ! -d "$checkout/.git" ]]; then
    rm -rf "$checkout"
    git clone --no-local --quiet "$REPO_ROOT" "$checkout"
fi
head=$(git -C "$REPO_ROOT" rev-parse HEAD)
git -C "$checkout" fetch --quiet "$REPO_ROOT" "$head"
git -C "$checkout" checkout --detach --quiet "$head"
echo "checkout $checkout pinned to $head"

# Repository-keyed checkout: execution also resolves <owner>/<repo> under
# the checkout root (observed live on SALSA-3-36 execution 98c9f801).
repo_checkout="$CHECKOUT_ROOT/mario-guerra/mambo"
if [[ ! -d "$repo_checkout/.git" ]]; then
    mkdir -p "$(dirname "$repo_checkout")"
    rm -rf "$repo_checkout"
    git clone --no-local --quiet "$REPO_ROOT" "$repo_checkout"
fi
git -C "$repo_checkout" fetch --quiet "$REPO_ROOT" "$head"
git -C "$repo_checkout" checkout --detach --quiet "$head"
echo "checkout $repo_checkout pinned to $head"

export MAMBO_ATTRIBUTION_DATABASE_URL="postgresql://factory_writer:${FACTORY_WRITER_PASSWORD}@127.0.0.1:15432/factory"
export FACTORY_WRITER_DATABASE_URL="$MAMBO_ATTRIBUTION_DATABASE_URL"
export MAMBO_ARTIFACT_DATABASE_URL="$MAMBO_ATTRIBUTION_DATABASE_URL"
export MAMBO_OTLP_ENDPOINT="${MAMBO_OTLP_ENDPOINT:-http://127.0.0.1:4318/v1/traces}"
export MAMBO_CHECKOUT_ROOT="$CHECKOUT_ROOT"
export MAMBO_REPOSITORY_ROOT="$REPO_ROOT"
export MAMBO_STAGE_CONTRACT_ROOT="$REPO_ROOT/contracts/stages"
export MAMBO_PLANNING_ENDPOINT_BIND="127.0.0.1:${BIND_PORT}"

"$BIN" &
endpoint_pid=$!
trap 'kill "$endpoint_pid" 2>/dev/null || true' EXIT

# Register with the Restate admin API; from the Restate container the host
# is host.docker.internal (Docker Desktop).
ADMIN="http://127.0.0.1:9070"
URI="http://host.docker.internal:${BIND_PORT}"
registered=""
for _ in $(seq 1 60); do
    kill -0 "$endpoint_pid" 2>/dev/null || { echo "endpoint exited before registration" >&2; exit 1; }
    status=$(curl -s -o /tmp/host-endpoint-registration.json -w '%{http_code}' \
        -X POST "$ADMIN/deployments" -H 'Content-Type: application/json' \
        -d "{\"uri\":\"$URI\"}" || true)
    case "$status" in
        2??|409)
            echo "deployment $URI registered (HTTP $status)"
            for service in ExecutionWorkflow ExecutionResumeWorkflow \
                PlanningStageService PlanWorkflow PlanResumeWorkflow \
                ProgramWorkflow ProgramDecompositionWorkflow ProgramStageService \
                ProgramDispatchWorkflow EvidenceAppendService; do
                ts=$(curl -s -o /dev/null -w '%{http_code}' \
                    -X PATCH "$ADMIN/services/$service" \
                    -H 'Content-Type: application/json' \
                    -d '{"inactivity_timeout":"75m","abort_timeout":"75m"}' || true)
                echo "service $service timeouts raised (HTTP $ts)"
            done
            identity=$(curl -s -X POST "http://127.0.0.1:8080/EndpointIdentity/identity" || true)
            echo "serving build identity: ${identity:-unavailable}"
            registered=yes
            break
            ;;
    esac
    sleep 1
done
[[ -n "$registered" ]] || { echo "registration failed:" >&2; cat /tmp/host-endpoint-registration.json >&2 || true; exit 1; }

trap - EXIT
wait "$endpoint_pid"
