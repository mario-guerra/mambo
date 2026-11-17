#!/bin/sh
set -eu

cd "$(dirname "$0")"

retry() {
  description=$1
  shift
  attempts=0
  until "$@"; do
    attempts=$((attempts + 1))
    if [ "$attempts" -ge 30 ]; then
      echo "smoke check failed: $description" >&2
      return 1
    fi
    sleep 2
  done
}

retry "factory_migrate cannot connect" \
  docker compose exec -T postgres sh -ec \
  'PGPASSWORD="$FACTORY_MIGRATE_PASSWORD" psql -h 127.0.0.1 -U factory_migrate -d factory -Atqc "SELECT current_user" | grep -qx factory_migrate'

retry "factory_writer cannot connect" \
  docker compose exec -T postgres sh -ec \
  'PGPASSWORD="$FACTORY_WRITER_PASSWORD" psql -h 127.0.0.1 -U factory_writer -d factory -Atqc "SELECT current_user" | grep -qx factory_writer'

retry "Restate admin API did not answer" \
  docker compose exec -T postgres wget -qO /dev/null http://restate:9070/health

retry "OTLP collector did not accept a trace payload" \
  docker compose exec -T postgres wget -qO /dev/null \
  --header='Content-Type: application/json' \
  --post-data='{"resourceSpans":[]}' \
  http://otel-collector:4318/v1/traces

retry "Jaeger trace UI did not answer" \
  docker compose exec -T postgres wget -qO /dev/null http://jaeger:16686/

echo "control-plane smoke check passed"
