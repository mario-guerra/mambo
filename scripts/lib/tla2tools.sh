#!/usr/bin/env bash
# The pinned TLA+ toolchain, shared by every headless model check the
# factory runs:
#
#   - scripts/tla-check.sh     MAMBO-3-54, the Gate-D design model check
#   - scripts/design-verify.sh MAMBO-3-63, one architecture component's
#                              design spec
#
# Host/CI tool posture (the MAMBO-3-51 convention): NEVER a crate
# dependency and NEVER on `cargo test`'s execution path. Needs (a) a Java
# runtime on PATH and (b) either a cached/pre-provisioned tla2tools.jar or
# network access for the one-time pinned download.
#
# Pinned toolchain: tla2tools.jar from the upstream TLA+ release v1.7.4
# (stable release, immutable asset), verified by SHA-256 before EVERY use.
# Override the jar location with TLA2TOOLS_JAR (the digest is still
# verified, so only the genuine pinned artifact is ever executed). This
# file is the single source of that pin: no caller restates the digest.
#
# shellcheck shell=bash

TLA2TOOLS_VERSION="1.7.4"
TLA2TOOLS_URL="https://github.com/tlaplus/tlaplus/releases/download/v${TLA2TOOLS_VERSION}/tla2tools.jar"
TLA2TOOLS_SHA256="936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"

tla2tools_sha256_of() {
    if command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        sha256sum "$1" | awk '{print $1}'
    fi
}

# tla2tools_resolve <cache-dir>
#
# Resolves the pinned jar into TLA2TOOLS_JAR, fetching it once when absent
# and verifying its SHA-256 before it is ever executed. Non-zero exit means
# the toolchain is unusable; the caller must treat that as "could not
# check", never as "the properties hold".
tla2tools_resolve() {
    local cache_dir="$1"
    command -v java >/dev/null 2>&1 || {
        echo "tla2tools: java runtime not found on PATH (host/CI tool prerequisite)" >&2
        return 1
    }
    TLA2TOOLS_JAR="${TLA2TOOLS_JAR:-${cache_dir}/tla2tools-${TLA2TOOLS_VERSION}.jar}"
    if [[ ! -f "${TLA2TOOLS_JAR}" ]]; then
        echo "tla2tools: fetching pinned tla2tools v${TLA2TOOLS_VERSION}" >&2
        mkdir -p "$(dirname "${TLA2TOOLS_JAR}")"
        curl -fsSL -o "${TLA2TOOLS_JAR}.download" "${TLA2TOOLS_URL}" || return 1
        mv "${TLA2TOOLS_JAR}.download" "${TLA2TOOLS_JAR}"
    fi
    local actual_sha
    actual_sha="$(tla2tools_sha256_of "${TLA2TOOLS_JAR}")"
    if [[ "${actual_sha}" != "${TLA2TOOLS_SHA256}" ]]; then
        echo "tla2tools: ${TLA2TOOLS_JAR} SHA-256 mismatch" >&2
        echo "  expected ${TLA2TOOLS_SHA256}" >&2
        echo "  actual   ${actual_sha}" >&2
        return 1
    fi
    return 0
}

# tla2tools_run_tlc <spec-dir> <metadir> <config> <spec>
#
# One headless TLC run of the pinned jar. Stdout/stderr are the caller's
# transcript; the exit status is TLC's own. `-coverage 1` makes TLC print
# per-action coverage statistics: an action reported with zero occurrences
# never fired in the checked state space, which is how design-verify
# detects a vacuous model whose required failure paths are unreachable
# (the defect class behind evidence seq 652, 659, and 661 — invariants
# that "hold" only because the violating transition can never execute).
tla2tools_run_tlc() {
    local spec_dir="$1" metadir="$2" config="$3" spec="$4"
    (cd "${spec_dir}" && java -XX:+UseParallelGC -cp "${TLA2TOOLS_JAR}" \
        tlc2.TLC -workers auto -metadir "${metadir}" -nowarning \
        -coverage 1 -config "${config}" "${spec}")
}
