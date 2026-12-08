#!/usr/bin/env bash
# MAMBO-3-54: headless TLC model check of the Gate-D decomposition machine
# spec (specs/tla/GateD.tla). Run via `make tla` from crates/, or directly
# from the repository root: scripts/tla-check.sh
#
# Host/CI tool posture (mirrors the MAMBO-3-51 cargo-mutants convention):
# this is NEVER a crate dependency and is NOT run during `cargo test`. The
# DoD stays green without network access; this script needs (a) a Java
# runtime on PATH and (b) either a cached/pre-provisioned tla2tools.jar or
# network access for the one-time pinned download below.
#
# Pinned toolchain: tla2tools.jar from the upstream TLA+ release v1.7.4
# (stable release, immutable asset), verified by SHA-256 before every use.
# Override the jar location with TLA2TOOLS_JAR (the digest is still
# verified, so only the genuine pinned artifact is ever executed).
#
# Exit status: 0 iff BOTH checks succeed —
#   1. GateD.cfg: all safety invariants and the liveness property hold
#      (TLC exit 0, "No error has been found").
#   2. GateD_round11.cfg: the round-11 near-miss path
#      (fail -> retry-pass -> Pending) IS reachable. The config asserts
#      the path is unreachable, so TLC MUST report
#      "Invariant RoundElevenPathUnreachable is violated"; this script
#      inverts that expected violation into success (the trace TLC prints
#      is the positive witness).
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SPEC_DIR="${REPO_ROOT}/specs/tla"
TMP_DIR="${REPO_ROOT}/.tmp"
METADIR="${TMP_DIR}/tlc-states"

TLA2TOOLS_VERSION="1.7.4"
TLA2TOOLS_URL="https://github.com/tlaplus/tlaplus/releases/download/v${TLA2TOOLS_VERSION}/tla2tools.jar"
TLA2TOOLS_SHA256="936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"
TLA2TOOLS_JAR="${TLA2TOOLS_JAR:-${TMP_DIR}/tla2tools-${TLA2TOOLS_VERSION}.jar}"

command -v java >/dev/null 2>&1 || {
    echo "tla-check: java runtime not found on PATH (host/CI tool prerequisite)" >&2
    exit 1
}

sha256_of() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        sha256sum "$1" | awk '{print $1}'
    fi
}

if [[ ! -f "${TLA2TOOLS_JAR}" ]]; then
    echo "tla-check: fetching pinned tla2tools v${TLA2TOOLS_VERSION}" >&2
    mkdir -p "$(dirname "${TLA2TOOLS_JAR}")"
    curl -fsSL -o "${TLA2TOOLS_JAR}.download" "${TLA2TOOLS_URL}"
    mv "${TLA2TOOLS_JAR}.download" "${TLA2TOOLS_JAR}"
fi

actual_sha="$(sha256_of "${TLA2TOOLS_JAR}")"
if [[ "${actual_sha}" != "${TLA2TOOLS_SHA256}" ]]; then
    echo "tla-check: ${TLA2TOOLS_JAR} SHA-256 mismatch" >&2
    echo "  expected ${TLA2TOOLS_SHA256}" >&2
    echo "  actual   ${actual_sha}" >&2
    exit 1
fi

run_tlc() {
    # shellcheck disable=SC2068 # word-split the extra args deliberately
    (cd "${SPEC_DIR}" && java -XX:+UseParallelGC -cp "${TLA2TOOLS_JAR}" \
        tlc2.TLC -workers auto -metadir "${METADIR}" -nowarning \
        -config "$1" GateD.tla)
}

echo "== tla-check 1/2: GateD.cfg (safety + liveness; expect zero violations) =="
main_out="$(run_tlc GateD.cfg 2>&1)" || {
    echo "${main_out}"
    echo "tla-check: FAIL — TLC reported a violation on GateD.cfg" >&2
    exit 1
}
echo "${main_out}" | grep -q "No error has been found" || {
    echo "${main_out}"
    echo "tla-check: FAIL — TLC did not confirm a clean run on GateD.cfg" >&2
    exit 1
}
echo "${main_out}" | grep -E "states generated|No error has been found|depth of the complete state graph"

echo "== tla-check 2/2: GateD_round11.cfg (AC3 positive reachability; expect the asserted-unreachable invariant to be violated) =="
r11_out="$(run_tlc GateD_round11.cfg 2>&1)" && {
    echo "${r11_out}"
    echo "tla-check: FAIL — the round-11 path (fail -> retry-pass -> Pending) was NOT reachable: the spec over-rejects it" >&2
    exit 1
}
echo "${r11_out}" | grep -q "Invariant RoundElevenPathUnreachable is violated" || {
    echo "${r11_out}"
    echo "tla-check: FAIL — TLC failed for a reason other than the expected round-11 reachability witness" >&2
    exit 1
}
echo "${r11_out}" | grep -E "Invariant RoundElevenPathUnreachable is violated|states generated"
echo "tla-check: round-11 witness trace confirmed (fail -> retry-pass -> Pending is reachable and accepted)"

echo "tla-check: PASS"
