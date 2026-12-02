#!/bin/sh
# MAMBO host disk sweep: Docker build debris + stale cargo lane caches.
#
# Portable POSIX sh; safe to run at any time, intended daily. Schedule it
# with whatever your host provides (see infra/ops/README.md): launchd on
# macOS, a systemd timer or cron on Linux, Task Scheduler on Windows (via
# Git Bash or WSL). On a containerized deployment, Docker pruning belongs
# to the engine host and the cargo sweep is irrelevant (no host lane
# builds), so this script is a no-op there by construction.
#
# Configuration (environment, all optional):
#   MAMBO_SHARED_TARGET_ROOT  directory whose top-level entries are
#                             per-lane cargo caches; entries not modified
#                             in MAMBO_CACHE_MAX_AGE_DAYS days are deleted.
#                             Unset = cargo sweep skipped.
#   MAMBO_CACHE_MAX_AGE_DAYS  stale threshold in days (default 2).
set -u

echo "== mambo disk sweep $(date -u +%Y-%m-%dT%H:%M:%SZ) =="

# Docker debris (skipped silently when no daemon is reachable).
if docker info >/dev/null 2>&1; then
  docker container prune -f
  docker image prune -f
  docker builder prune -f --filter until=48h
  docker volume prune -f
else
  echo "docker daemon unreachable: docker prune skipped"
fi

# Cargo lane caches: a lane's cache should die with its lane (lifecycle
# ownership); this sweep is the safety net for leaked ones. The product
# repository's own crates/target is deliberately out of scope: it holds
# the operator CLI binary.
MAX_AGE_DAYS="${MAMBO_CACHE_MAX_AGE_DAYS:-2}"
if [ -n "${MAMBO_SHARED_TARGET_ROOT:-}" ] && [ -d "$MAMBO_SHARED_TARGET_ROOT" ]; then
  find "$MAMBO_SHARED_TARGET_ROOT" -mindepth 1 -maxdepth 1 -type d \
    -mtime "+$MAX_AGE_DAYS" | while read -r dir; do
    echo "removing stale cargo cache: $dir"
    rm -rf "$dir"
  done
else
  echo "MAMBO_SHARED_TARGET_ROOT unset or missing: cargo sweep skipped"
fi

df -h / | tail -1
