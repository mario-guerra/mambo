#!/usr/bin/env bash
# MAMBO-3-54: headless model check of the Gate-D decomposition machine spec
# (specs/tla/GateD.tla). Run via `make tla` from crates/, or directly from
# the repository root: scripts/tla-check.sh
#
# MAMBO-3-60: the differential evaluation in
# docs/reports/phase-3/MAMBO-3-60-verified-facts.md found full parity
# between TLC and the pure-Rust `tla-checker` crate (fabracht/tla-rs) on
# this spec — same 80 distinct reachable states at depth 12 on GateD.cfg,
# same round-11 witness trace, same invariant-violation verdict and exit
# behavior on an injected terminal-table mutation. `tla-checker` is
# therefore now the DEFAULT runner (no Java required); TLC remains
# available as an explicit cross-check (TLA_CHECK_RUNNER=tlc), per the
# ticket's "never remove the TLC path" non-goal.
#
# Host/CI tool posture (mirrors the MAMBO-3-51 cargo-mutants convention):
# NEITHER runner is ever a crate dependency, and NEITHER is run during
# `cargo test`. The DoD stays green without network access; this script
# needs network access only for the one-time pinned install/download below
# (cached thereafter under .tmp/, git-ignored).
#
# Runner selection: TLA_CHECK_RUNNER=tla-checker (default) or
# TLA_CHECK_RUNNER=tlc.
#
#   tla-checker (default): pinned via
#     `cargo install --locked tla-checker@<version>` into a private
#     .tmp/ prefix (never touches the ambient cargo install root), so only
#     the pinned version is ever executed regardless of what else is on
#     PATH. Override the binary location with TLA_CHECKER_BIN. Requires
#     cargo on PATH; no Java.
#
#   tlc: tla2tools.jar from the upstream TLA+ release v1.7.4 (stable
#     release, immutable asset), verified by SHA-256 before every use.
#     Override the jar location with TLA2TOOLS_JAR (the digest is still
#     verified, so only the genuine pinned artifact is ever executed).
#     Requires a Java runtime on PATH.
#
# Exit status: 0 iff BOTH checks succeed —
#   1. GateD.cfg: all safety invariants and the liveness property hold
#      (the runner reports zero violations).
#   2. GateD_round11.cfg: the round-11 near-miss path
#      (fail -> retry-pass -> Pending) IS reachable. The config asserts
#      the path is unreachable, so the runner MUST report the
#      RoundElevenPathUnreachable invariant violated; this script inverts
#      that expected violation into success (the trace the runner prints
#      is the positive witness).
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SPEC_DIR="${REPO_ROOT}/specs/tla"
TMP_DIR="${REPO_ROOT}/.tmp"

TLA_CHECK_RUNNER="${TLA_CHECK_RUNNER:-tla-checker}"

sha256_of() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        sha256sum "$1" | awk '{print $1}'
    fi
}

# ---------------------------------------------------------------------
# Runner: tla-checker (pure Rust, default — MAMBO-3-60)
# ---------------------------------------------------------------------

TLA_CHECKER_VERSION="0.24.11"
TLA_CHECKER_ROOT="${TMP_DIR}/tla-checker-${TLA_CHECKER_VERSION}"
TLA_CHECKER_BIN="${TLA_CHECKER_BIN:-${TLA_CHECKER_ROOT}/bin/tla}"

ensure_tla_checker() {
    command -v cargo >/dev/null 2>&1 || {
        echo "tla-check: cargo not found on PATH (host/CI tool prerequisite for the default tla-checker runner; set TLA_CHECK_RUNNER=tlc to use TLC instead)" >&2
        exit 1
    }
    if [[ ! -x "${TLA_CHECKER_BIN}" ]]; then
        echo "tla-check: installing pinned tla-checker v${TLA_CHECKER_VERSION} (host tool, cargo install --locked)" >&2
        mkdir -p "${TLA_CHECKER_ROOT}"
        cargo install --locked --root "${TLA_CHECKER_ROOT}" "tla-checker@${TLA_CHECKER_VERSION}" >&2
    fi
}

run_tla_checker() {
    (cd "${SPEC_DIR}" && "${TLA_CHECKER_BIN}" GateD.tla --config "$1" --check-liveness --json)
}

tla_checker_json_line() {
    # The runner interleaves human-readable progress with a single
    # trailing JSON summary line; take the last line starting with '{'.
    grep -o '^{.*}$' <<<"$1" | tail -n1
}

# ---------------------------------------------------------------------
# Runner: tlc (Java, cross-check — TLA_CHECK_RUNNER=tlc)
# ---------------------------------------------------------------------

TLA2TOOLS_VERSION="1.7.4"
TLA2TOOLS_URL="https://github.com/tlaplus/tlaplus/releases/download/v${TLA2TOOLS_VERSION}/tla2tools.jar"
TLA2TOOLS_SHA256="936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"
TLA2TOOLS_JAR="${TLA2TOOLS_JAR:-${TMP_DIR}/tla2tools-${TLA2TOOLS_VERSION}.jar}"
METADIR="${TMP_DIR}/tlc-states"

ensure_tlc() {
    command -v java >/dev/null 2>&1 || {
        echo "tla-check: java runtime not found on PATH (host/CI tool prerequisite for TLA_CHECK_RUNNER=tlc)" >&2
        exit 1
    }
    if [[ ! -f "${TLA2TOOLS_JAR}" ]]; then
        echo "tla-check: fetching pinned tla2tools v${TLA2TOOLS_VERSION}" >&2
        mkdir -p "$(dirname "${TLA2TOOLS_JAR}")"
        curl -fsSL -o "${TLA2TOOLS_JAR}.download" "${TLA2TOOLS_URL}"
        mv "${TLA2TOOLS_JAR}.download" "${TLA2TOOLS_JAR}"
    fi
    local actual_sha
    actual_sha="$(sha256_of "${TLA2TOOLS_JAR}")"
    if [[ "${actual_sha}" != "${TLA2TOOLS_SHA256}" ]]; then
        echo "tla-check: ${TLA2TOOLS_JAR} SHA-256 mismatch" >&2
        echo "  expected ${TLA2TOOLS_SHA256}" >&2
        echo "  actual   ${actual_sha}" >&2
        exit 1
    fi
}

run_tlc() {
    # shellcheck disable=SC2068 # word-split the extra args deliberately
    (cd "${SPEC_DIR}" && java -XX:+UseParallelGC -cp "${TLA2TOOLS_JAR}" \
        tlc2.TLC -workers auto -metadir "${METADIR}" -nowarning \
        -config "$1" GateD.tla)
}

# ---------------------------------------------------------------------
# Driver
# ---------------------------------------------------------------------

case "${TLA_CHECK_RUNNER}" in
tla-checker)
    ensure_tla_checker

    echo "== tla-check 1/2 [tla-checker v${TLA_CHECKER_VERSION}]: GateD.cfg (safety + liveness; expect zero violations) =="
    main_out="$(run_tla_checker GateD.cfg 2>&1)" || {
        echo "${main_out}"
        echo "tla-check: FAIL — tla-checker reported an error on GateD.cfg" >&2
        exit 1
    }
    main_json="$(tla_checker_json_line "${main_out}")"
    grep -q '"status": "ok"' <<<"${main_json}" || {
        echo "${main_out}"
        echo "tla-check: FAIL — tla-checker did not confirm a clean run on GateD.cfg" >&2
        exit 1
    }
    echo "${main_json}"

    echo "== tla-check 2/2 [tla-checker v${TLA_CHECKER_VERSION}]: GateD_round11.cfg (AC3 positive reachability; expect the asserted-unreachable invariant to be violated) =="
    set +e
    r11_out="$(run_tla_checker GateD_round11.cfg 2>&1)"
    r11_status=$?
    set -e
    if [[ "${r11_status}" -eq 0 ]]; then
        echo "${r11_out}"
        echo "tla-check: FAIL — the round-11 path (fail -> retry-pass -> Pending) was NOT reachable: the spec over-rejects it" >&2
        exit 1
    fi
    r11_json="$(tla_checker_json_line "${r11_out}")"
    grep -q '"status": "invariant_violation"' <<<"${r11_json}" || {
        echo "${r11_out}"
        echo "tla-check: FAIL — tla-checker failed for a reason other than an invariant violation" >&2
        exit 1
    }
    grep -q '"invariant_name": "RoundElevenPathUnreachable"' <<<"${r11_json}" || {
        echo "${r11_out}"
        echo "tla-check: FAIL — tla-checker failed for a reason other than the expected round-11 reachability witness" >&2
        exit 1
    }
    echo "${r11_json}"
    echo "tla-check: round-11 witness trace confirmed (fail -> retry-pass -> Pending is reachable and accepted)"
    ;;
tlc)
    ensure_tlc

    echo "== tla-check 1/2 [TLC v${TLA2TOOLS_VERSION}]: GateD.cfg (safety + liveness; expect zero violations) =="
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

    echo "== tla-check 2/2 [TLC v${TLA2TOOLS_VERSION}]: GateD_round11.cfg (AC3 positive reachability; expect the asserted-unreachable invariant to be violated) =="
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
    ;;
*)
    echo "tla-check: unknown TLA_CHECK_RUNNER '${TLA_CHECK_RUNNER}' (expected 'tla-checker' or 'tlc')" >&2
    exit 1
    ;;
esac

echo "tla-check: PASS"
