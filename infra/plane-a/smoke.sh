#!/usr/bin/env bash
# Plane A isolation smoke test (SALSA-2-09 N6). Operator-run, against the
# local Docker daemon, using the SAME pinned images, policy template, and
# per-stage topology that crates/sandbox launches:
#
#   check 0  pinned-image/config/compose agreement + runtime non-root user
#   check 1  stage container on the internal network, no proxy env,
#            CANNOT reach an external host
#   check 2  allowlisted domain through the stage proxy returns HTTP 200
#   check 3  non-allowlisted domain is DENIED by the proxy and the denial
#            (with exact request/stage attribution) appears in the proxy's
#            structured log
#   check 4  after destroy, the stage container, proxy container, stage
#            network, proxy state, and workspace are gone
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
CONFIG="${ROOT}/config/plane-a.toml"
COMPOSE="${SCRIPT_DIR}/docker-compose.yml"
TEMPLATE="${SCRIPT_DIR}/squid-policy.conf.tmpl"

toml_value() { sed -n "s/^$1 = \"\(.*\)\"$/\1/p" "${CONFIG}" | head -n 1; }
compose_value() { sed -n "s/^[[:space:]]*$1:[[:space:]]*\"\(.*\)\"[[:space:]]*$/\1/p" "${COMPOSE}" | head -n 1; }

SANDBOX_IMAGE="$(toml_value reference)"
PROXY_IMAGE="$(toml_value image)"
EGRESS_NETWORK="$(toml_value egress_network)"
NETWORK_PREFIX="$(toml_value internal_network_prefix)"
PROXY_HOST="$(toml_value host)"
PROXY_PORT="$(sed -n 's/^port = \([0-9]*\)$/\1/p' "${CONFIG}" | head -n 1)"
LOG_ROOT_REL="$(toml_value denial_log_root)"
LOG_ROOT="${ROOT}/${LOG_ROOT_REL}"

REQUEST_ID="smoke-$(date +%s)"
STAGE_ID="stage-a"
STAGE_NAME="code"
SUFFIX="${REQUEST_ID}-${STAGE_ID}"
STAGE_NET="${NETWORK_PREFIX}-${SUFFIX}"
PROXY_CONTAINER="salsa-plane-a-proxy-${SUFFIX}"
STAGE_CONTAINER="salsa-plane-a-${SUFFIX}"
STATE_DIR="${LOG_ROOT}/${SUFFIX}"
WORKSPACE_ROOT="${LOG_ROOT}/smoke-workspaces"
WORKSPACE="${WORKSPACE_ROOT}/${SUFFIX}"
SOURCE_REPO="${LOG_ROOT}/smoke-source-repo-${REQUEST_ID}"

ALLOWED_URL="https://github.com"
BLOCKED_HOST="example.com"

PASS=0
fail() { echo "SMOKE FAIL: $*" >&2; exit 1; }

cleanup_all() {
    docker rm -f "${STAGE_CONTAINER}" >/dev/null 2>&1 || true
    docker rm -f "${PROXY_CONTAINER}" >/dev/null 2>&1 || true
    docker network rm "${STAGE_NET}" >/dev/null 2>&1 || true
    rm -rf "${STATE_DIR}" "${WORKSPACE}" "${SOURCE_REPO}"
}
trap 'if [[ ${PASS} -ne 1 ]]; then cleanup_all; fi' EXIT

echo "=== check 0: config/compose/image agreement + non-root user ==="
[[ "${SANDBOX_IMAGE}" == *"@sha256:"* ]] || fail "sandbox image reference is not digest-pinned"
[[ "${PROXY_IMAGE}" == *"@sha256:"* ]] || fail "proxy image reference is not digest-pinned"
[[ "${SANDBOX_IMAGE%@*}" == "$(compose_value sandbox_repository)" ]] \
    || fail "sandbox repository disagrees between config and compose"
[[ "${PROXY_IMAGE}" == "$(compose_value proxy_image)" ]] \
    || fail "proxy image disagrees between config and compose"
[[ "${EGRESS_NETWORK}" == "$(compose_value egress_network)" ]] \
    || fail "egress network disagrees between config and compose"
docker image inspect "${SANDBOX_IMAGE}" >/dev/null 2>&1 \
    || fail "pinned sandbox image not present locally — run infra/plane-a/build.sh first"
IMAGE_USER="$(docker image inspect --format '{{.Config.User}}' "${SANDBOX_IMAGE}")"
[[ -n "${IMAGE_USER}" && "${IMAGE_USER}" != "root" && "${IMAGE_USER}" != "0" ]] \
    || fail "sandbox image user is root/unset"
docker image inspect "${PROXY_IMAGE}" >/dev/null 2>&1 || docker pull "${PROXY_IMAGE}"
docker network inspect "${EGRESS_NETWORK}" >/dev/null 2>&1 \
    || docker network create "${EGRESS_NETWORK}" >/dev/null
echo "OK: digest agreement verified; image user=${IMAGE_USER}"

echo "=== provisioning stage resources (${SUFFIX}) ==="
mkdir -p "${STATE_DIR}/log" "${WORKSPACE_ROOT}"
chmod 0777 "${STATE_DIR}/log"

# Workspace: clean checkout of a pinned ref, destroyed in check 4.
git init -q "${SOURCE_REPO}"
git -C "${SOURCE_REPO}" -c user.email=smoke@localhost -c user.name=smoke \
    commit -q --allow-empty -m "smoke pinned commit"
PINNED_REF="$(git -C "${SOURCE_REPO}" rev-parse HEAD)"
git clone -q --no-hardlinks "${SOURCE_REPO}" "${WORKSPACE}"
git -C "${WORKSPACE}" checkout -q --detach "${PINNED_REF}"

# Render the stage proxy policy from the committed template (same
# placeholders the sandbox crate substitutes) and validate it natively.
ALLOWLIST_LINES="$(sed -n 's/^code = \[\(.*\)\]$/\1/p' "${CONFIG}" | head -n 1 \
    | tr ',' '\n' | sed 's/[" ]//g' | sed '/^$/d' \
    | sed 's/^/acl salsa_allowed_dst dstdomain /')"
python3 - "$TEMPLATE" "${STATE_DIR}/squid.conf" <<EOF
import sys
template = open(sys.argv[1]).read()
rendered = (template
    .replace("{{request_id}}", "${REQUEST_ID}")
    .replace("{{stage_id}}", "${STAGE_ID}")
    .replace("{{stage_name}}", "${STAGE_NAME}")
    .replace("{{proxy_port}}", "${PROXY_PORT}")
    .replace("{{allowlist_lines}}", """${ALLOWLIST_LINES}""")
    # No facade lease in the smoke topology: drop the gateway token line,
    # exactly as crates/sandbox renders the no-lease case.
    .replace("{{gateway_access_lines}}\n", ""))
assert "{{" not in rendered, "unsubstituted template token"
open(sys.argv[2], "w").write(rendered)
EOF
docker run --rm --entrypoint squid \
    -v "${STATE_DIR}/squid.conf:/etc/squid/squid.conf:ro" \
    "${PROXY_IMAGE}" -k parse -f /etc/squid/squid.conf >/dev/null 2>&1 \
    || fail "rendered proxy policy failed native validation (squid -k parse)"
echo "OK: stage policy rendered and natively validated"

docker network create --internal \
    --label "salsa.request_id=${REQUEST_ID}" --label "salsa.stage_id=${STAGE_ID}" \
    --label "salsa.stage_name=${STAGE_NAME}" --label "salsa.plane=linux-container" \
    "${STAGE_NET}" >/dev/null

docker create --name "${PROXY_CONTAINER}" \
    --network "${STAGE_NET}" --network-alias "${PROXY_HOST}" \
    -v "${STATE_DIR}/squid.conf:/etc/squid/squid.conf:ro" \
    -v "${STATE_DIR}/log:/var/log/squid" \
    --label "salsa.request_id=${REQUEST_ID}" --label "salsa.stage_id=${STAGE_ID}" \
    --label "salsa.stage_name=${STAGE_NAME}" --label "salsa.plane=linux-container" \
    "${PROXY_IMAGE}" >/dev/null
docker network connect "${EGRESS_NETWORK}" "${PROXY_CONTAINER}"
docker start "${PROXY_CONTAINER}" >/dev/null
sleep 2

docker run -d --name "${STAGE_CONTAINER}" \
    --network "${STAGE_NET}" \
    -v "${WORKSPACE}:/workspace" -w /workspace \
    -e "HTTP_PROXY=http://${PROXY_HOST}:${PROXY_PORT}" \
    -e "HTTPS_PROXY=http://${PROXY_HOST}:${PROXY_PORT}" \
    -e "http_proxy=http://${PROXY_HOST}:${PROXY_PORT}" \
    -e "https_proxy=http://${PROXY_HOST}:${PROXY_PORT}" \
    -e "NO_PROXY=localhost,127.0.0.1" -e "no_proxy=localhost,127.0.0.1" \
    --label "salsa.request_id=${REQUEST_ID}" --label "salsa.stage_id=${STAGE_ID}" \
    --label "salsa.stage_name=${STAGE_NAME}" --label "salsa.plane=linux-container" \
    "${SANDBOX_IMAGE}" >/dev/null

RUNTIME_UID="$(docker exec "${STAGE_CONTAINER}" id -u)"
[[ "${RUNTIME_UID}" != "0" ]] || fail "stage container runs as root"
echo "OK: stage container up, effective uid=${RUNTIME_UID} (non-root)"

echo "=== check 1: direct egress (no proxy env) must FAIL ==="
if docker run --rm --network "${STAGE_NET}" "${SANDBOX_IMAGE}" \
    curl -sS --max-time 10 -o /dev/null "${ALLOWED_URL}" 2>/dev/null; then
    fail "container on the internal network reached the internet directly"
fi
echo "OK: direct connection failed as required"

echo "=== check 2: allowlisted domain through the proxy must return 200 ==="
HTTP_CODE="$(docker exec "${STAGE_CONTAINER}" \
    curl -sS --max-time 30 --retry 3 --retry-connrefused --retry-delay 2 \
    -o /dev/null -w '%{http_code}' "${ALLOWED_URL}")"
[[ "${HTTP_CODE}" == "200" ]] || fail "expected 200 via proxy, got ${HTTP_CODE}"
echo "OK: ${ALLOWED_URL} returned 200 through the stage proxy"

echo "=== check 3: non-allowlisted domain must be DENIED and logged ==="
if docker exec "${STAGE_CONTAINER}" \
    curl -sS --max-time 20 -o /dev/null "https://${BLOCKED_HOST}" 2>/dev/null; then
    fail "blocked domain was reachable through the proxy"
fi
sleep 1
DENIAL_LINE="$(grep "verdict=TCP_DENIED" "${STATE_DIR}/log/salsa-access.log" \
    | grep "dst=${BLOCKED_HOST}" | head -n 1)"
[[ -n "${DENIAL_LINE}" ]] || fail "no structured denial line for ${BLOCKED_HOST}"
echo "${DENIAL_LINE}" | grep -q "request_id=${REQUEST_ID}" || fail "denial line missing request_id"
echo "${DENIAL_LINE}" | grep -q "stage_id=${STAGE_ID}" || fail "denial line missing stage_id"
echo "${DENIAL_LINE}" | grep -q "stage_name=${STAGE_NAME}" || fail "denial line missing stage_name"
echo "OK: denial observed with exact stage attribution:"
echo "    ${DENIAL_LINE}"

echo "=== check 4: destroy removes every stage resource ==="
docker rm -f "${STAGE_CONTAINER}" >/dev/null
docker rm -f "${PROXY_CONTAINER}" >/dev/null
docker network rm "${STAGE_NET}" >/dev/null
rm -rf "${STATE_DIR}" "${WORKSPACE}" "${SOURCE_REPO}"
docker container inspect "${STAGE_CONTAINER}" >/dev/null 2>&1 && fail "stage container still present"
docker container inspect "${PROXY_CONTAINER}" >/dev/null 2>&1 && fail "proxy container still present"
docker network inspect "${STAGE_NET}" >/dev/null 2>&1 && fail "stage network still present"
[[ ! -e "${STATE_DIR}" ]] || fail "proxy state dir still present"
[[ ! -e "${WORKSPACE}" ]] || fail "workspace still present"
echo "OK: container, proxy, network, proxy state, and workspace are gone"

PASS=1
echo ""
echo "SMOKE PASS: all Plane A isolation checks succeeded (${SUFFIX})"
