#!/usr/bin/env bash
# MAMBO-3-63: headless TLC check of ONE architecture component's design
# spec, for the deterministic design-verify step that sits between
# architecture acceptance and decomposition dispatch.
#
#   usage: scripts/design-verify.sh <spec-dir> <module>
#
# <spec-dir> holds <module>.tla and <module>.cfg, written by the step from
# the architecture stage's `design-manifest.v1` declaration. The checker is
# the already-pinned MAMBO-3-54 toolchain (scripts/lib/tla2tools.sh): same
# jar, same SHA-256 verification before every use, no new tool.
#
# Host/CI tool posture (MAMBO-3-51): never a crate dependency, never run by
# `cargo test` — the design-verify tests script this script's outcomes
# through a fake checker instead.
#
# Exit status, which the caller binds on:
#   0  every checked property holds ("No error has been found") AND every
#      action in the module fired at least once in the checked state space
#   2  a design finding; stdout carries the remedy input — either the
#      verbatim counterexample trace of a violated property, or the list
#      of unreachable (zero-coverage) actions. An action that never fires
#      is a vacuity finding: any invariant "protected" by that action
#      holds only because the violating path cannot execute (the defect
#      class behind evidence seq 652, 659, and 661).
#   1  the checker could not run to a verdict (no Java, digest mismatch,
#      missing spec, TLC parse error) — never read as "the properties hold"
set -uo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=lib/tla2tools.sh
. "${REPO_ROOT}/scripts/lib/tla2tools.sh"

SPEC_DIR="${1:-}"
MODULE="${2:-}"
if [[ -z "${SPEC_DIR}" || -z "${MODULE}" ]]; then
    echo "design-verify: usage: design-verify.sh <spec-dir> <module>" >&2
    exit 1
fi
if [[ ! -f "${SPEC_DIR}/${MODULE}.tla" || ! -f "${SPEC_DIR}/${MODULE}.cfg" ]]; then
    echo "design-verify: ${SPEC_DIR} does not hold both ${MODULE}.tla and ${MODULE}.cfg" >&2
    exit 1
fi

tla2tools_resolve "${REPO_ROOT}/.tmp" || exit 1

out="$(tla2tools_run_tlc "${SPEC_DIR}" "${SPEC_DIR}/tlc-states" "${MODULE}.cfg" "${MODULE}.tla" 2>&1)"
status=$?
echo "${out}"

if [[ ${status} -eq 0 ]]; then
    echo "${out}" | grep -q "No error has been found" || {
        echo "design-verify: TLC exited zero without confirming a clean run" >&2
        exit 1
    }
    # A clean property verdict is not a clean design when part of the
    # model never executed. TLC's coverage block reports each action as
    # `<Name line .. of module M>: distinct:total`; zero occurrences mean
    # the action is unreachable, so every property it could violate was
    # checked against a state space that excludes it.
    unreachable="$(echo "${out}" \
        | grep -E '^<[A-Za-z0-9_]+ line .+>: 0(:0)?[[:space:]]*$' \
        | sed -E 's/^<([A-Za-z0-9_]+) line.*/  \1/' \
        | sort -u)"
    if [[ -n "${unreachable}" ]]; then
        echo "design-verify: unreachable actions — zero coverage in the checked state space:"
        echo "${unreachable}"
        echo "design-verify: a required failure path that cannot execute verifies nothing; add the transitions (or inputs) that make each listed action reachable"
        exit 2
    fi
    exit 0
fi

# TLC distinguishes a refuted design — it prints the violated
# invariant/property (or the deadlock) and the behavior that reaches it —
# from a run it could not complete. Only the former is a design finding;
# a deadlocked design is one, and its behavior is the remedy input.
if echo "${out}" | grep -qE "is violated|Temporal properties were violated|Deadlock reached"; then
    exit 2
fi
echo "design-verify: TLC failed without a property verdict" >&2
exit 1
