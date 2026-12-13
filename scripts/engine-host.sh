#!/usr/bin/env bash
# THE workflow engine runner (ADR-0014 S1+S2; runbook: infra/compose/README.md
# §"Host engine supervision" and §"Engine restart procedure").
#
# The factory's sole workflow driver is this host process: the mambo-engine
# resume loop polls the Postgres run_state table and drives every run kind
# in-process with the host Docker daemon available, so execution can launch
# the Plane A sandbox. There is no registration step — the engine claims a
# Postgres advisory lock for liveness and simply polls. Supervise this
# script with launchd (infra/host/com.mambo.engine.plist) so it survives
# crashes and reboots.
#
# NOTE: the pinned checkout is synced to repo HEAD at startup; restart after
# landing commits that a run must see.
#
# Contains NO secrets: credentials come from gitignored infra/compose/.env.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ENV_FILE="$REPO_ROOT/infra/compose/.env"
CHECKOUT_ROOT="${MAMBO_HOST_CHECKOUT_ROOT:-$HOME/.mambo/checkouts}"

[[ -f "$ENV_FILE" ]] || { echo "missing $ENV_FILE" >&2; exit 1; }
set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a

BIN="$REPO_ROOT/crates/target/release/mambo-engine"
[[ -x "$BIN" ]] || {
    echo "build first: cd crates && MAMBO_BUILD_GIT_SHA=\$(git -C .. rev-parse HEAD) cargo build --release -p orchestration --bin mambo-engine" >&2
    exit 1
}

# Pinned checkout sync: the workflow reads the checkout as-is (it never
# fetches), so a restart is what picks up new commits.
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
# MAMBO_OTLP_ENDPOINT is optional — diagnostics trace plane deferred per
# ADR-0014 S3. Leave it unset for no tracing; set it (e.g. in .env) to an
# OTLP/HTTP traces URL to re-enable export with zero code changes.
export MAMBO_CHECKOUT_ROOT="$CHECKOUT_ROOT"
export MAMBO_REPOSITORY_ROOT="$REPO_ROOT"
export MAMBO_STAGE_CONTRACT_ROOT="$REPO_ROOT/contracts/stages"

# Delivery autonomy: autonomous publish targets the local repository and
# runs the pinned scanners (gitleaks pre-publication scan, cargo-deny).
export MAMBO_LOCAL_PUBLISH_REPO="${MAMBO_LOCAL_PUBLISH_REPO:-$REPO_ROOT}"
for scanner_dir in "$HOME/.mambo-scanners"/*/; do
    [[ -d "$scanner_dir" ]] && export PATH="${scanner_dir%/}:$PATH"
done

exec "$BIN"
