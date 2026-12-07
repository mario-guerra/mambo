#!/bin/sh
# Composed planning-endpoint entrypoint (SALSA-2-12 N3): prepare the pinned
# checkout, start the endpoint, then register the deployment with the Restate
# admin API — automatically and idempotently (2xx and 409 both mean the
# deployment is registered; an unchanged re-registration never fails the
# service across restarts).
set -eu

: "${SALSA_CHECKOUT_ROOT:?SALSA_CHECKOUT_ROOT must be set}"
: "${SALSA_REPOSITORY_ROOT:?SALSA_REPOSITORY_ROOT must be set}"
RESTATE_ADMIN_URL=${SALSA_RESTATE_ADMIN_URL:-http://restate:9070}
DEPLOYMENT_URI=${SALSA_DEPLOYMENT_URI:-http://planning-endpoint:9081}

# Sync the named checkout to the repository HEAD. The workflow reads the
# pinned checkout as-is (it never fetches), so restart this service to pick
# up commits made after startup.
checkout="$SALSA_CHECKOUT_ROOT/${SALSA_CHECKOUT_REF:-salsa}"
if [ ! -d "$checkout/.git" ]; then
  rm -rf "$checkout"
  git clone --no-local --quiet "$SALSA_REPOSITORY_ROOT" "$checkout"
fi
head=$(git -C "$SALSA_REPOSITORY_ROOT" rev-parse HEAD)
git -C "$checkout" fetch --quiet "$SALSA_REPOSITORY_ROOT" "$head"
git -C "$checkout" checkout --detach --quiet "$head"
echo "checkout $checkout pinned to $head"

/usr/local/bin/planning-endpoint &
endpoint_pid=$!

registered=""
attempt=0
while [ "$attempt" -lt 60 ]; do
  attempt=$((attempt + 1))
  if ! kill -0 "$endpoint_pid" 2>/dev/null; then
    echo "planning-endpoint exited before deployment registration" >&2
    exit 1
  fi
  status=$(curl -s -o /tmp/registration.json -w '%{http_code}' \
    -X POST "$RESTATE_ADMIN_URL/deployments" \
    -H 'Content-Type: application/json' \
    -d "{\"uri\":\"$DEPLOYMENT_URI\"}" || true)
  case "$status" in
    2??|409)
      echo "deployment $DEPLOYMENT_URI registered (HTTP $status)"
      # Stage handlers block for the full stage wall budget (up to 1h), far
      # beyond Restate's default 1m inactivity / 10m abort timeouts, which
      # would sever the invocation mid-stage and strand the sandbox. The
      # timeouts are declared in the endpoint manifest (orchestration
      # `long_running`), so they survive re-registration; this patch is the
      # belt-and-braces fallback for older deployed binaries and must name
      # every long-running service.
      for service in ExecutionWorkflow ExecutionResumeWorkflow \
        PlanningStageService PlanWorkflow \
        ProgramWorkflow ProgramDecompositionWorkflow ProgramStageService; do
        timeout_status=$(curl -s -o /dev/null -w '%{http_code}' \
          -X PATCH "$RESTATE_ADMIN_URL/services/$service" \
          -H 'Content-Type: application/json' \
          -d '{"inactivity_timeout":"75m","abort_timeout":"75m"}' || true)
        echo "service $service timeouts raised (HTTP $timeout_status)"
      done
      # MAMBO-5-05: log the serving build identity so operators can verify
      # which binary is actually registered (best-effort; the identity
      # handler is read-only and keyless).
      identity=$(curl -s -X POST \
        "${SALSA_RESTATE_INGRESS_URL:-http://restate:8080}/EndpointIdentity/identity" \
        -H 'Content-Type: application/json' || true)
      echo "serving build identity: ${identity:-unavailable}"
      # Healthcheck marker: the service is healthy only once registered.
      touch /tmp/deployment-registered
      registered=yes
      break
      ;;
  esac
  sleep 1
done
if [ -z "$registered" ]; then
  echo "deployment registration failed; last response:" >&2
  cat /tmp/registration.json >&2 || true
  kill "$endpoint_pid"
  exit 1
fi

wait "$endpoint_pid"
