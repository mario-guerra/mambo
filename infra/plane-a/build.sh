#!/usr/bin/env bash
# Plane A sandbox image build via the loopback-only local OCI registry
# (SALSA-2-09). Produces/verifies the immutable, Docker-runnable
# `name@sha256:<manifest digest>` reference required by config/plane-a.toml.
#
# Workflow:
#   1. start the local registry (infra/plane-a/docker-compose.yml);
#   2. build Dockerfile.sandbox;
#   3. push to the local registry and capture the registry-reported
#      manifest digest (never a floating tag, never a bare image ID);
#   4. delete the transient build tag, then pull the image back BY DIGEST
#      so the daemon retains ONLY the `repo@sha256:...` reference (the
#      rmi must happen first: with the containerd image store, removing
#      the last tag also drops a coexisting digest reference);
#   5. stop the registry;
#   6. cap the daemon's build cache (gap #40: three uncapped rebuilds in
#      one day filled the Docker VM disk and crashed the engine mid-
#      execution — every build now prunes its own exhaust);
#   7. verify the digest against config/plane-a.toml (fail on mismatch).
set -euo pipefail

PIN_CONFIG=false
for arg in "$@"; do
    case "${arg}" in
        --pin) PIN_CONFIG=true ;;
        -h|--help)
            echo "Usage: $0 [--pin]"
            echo "  --pin  Update [sandbox_image].reference in config/plane-a.toml to the built digest."
            exit 0
            ;;
        *)
            echo "FATAL: unknown argument '${arg}' (expected --pin)" >&2
            exit 2
            ;;
    esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
COMPOSE="${SCRIPT_DIR}/docker-compose.yml"
CONFIG="${ROOT}/config/plane-a.toml"

extract_compose_value() {
    sed -n "s/^[[:space:]]*$1:[[:space:]]*\"\(.*\)\"[[:space:]]*$/\1/p" "${COMPOSE}" | head -n 1
}

REGISTRY_ENDPOINT="$(extract_compose_value registry_endpoint)"
SANDBOX_REPOSITORY="$(extract_compose_value sandbox_repository)"
[[ -n "${REGISTRY_ENDPOINT}" && -n "${SANDBOX_REPOSITORY}" ]] || {
    echo "FATAL: cannot read x-plane-a values from ${COMPOSE}" >&2
    exit 1
}

BUILD_TAG="${SANDBOX_REPOSITORY}:local-build"

echo "==> starting loopback-only local OCI registry (${REGISTRY_ENDPOINT})"
docker compose -f "${COMPOSE}" up -d registry

cleanup() { docker compose -f "${COMPOSE}" stop registry >/dev/null 2>&1 || true; }
trap cleanup EXIT

for _ in $(seq 1 30); do
    curl -fsS "http://${REGISTRY_ENDPOINT}/v2/" >/dev/null 2>&1 && break
    sleep 1
done
curl -fsS "http://${REGISTRY_ENDPOINT}/v2/" >/dev/null || {
    echo "FATAL: local registry did not become ready" >&2
    exit 1
}

echo "==> building ${BUILD_TAG} from Dockerfile.sandbox"
# Stage the workspace toolchain pin into the build context so the image
# build fails on a repo-pin/image toolchain skew (gap #41) instead of
# every runtime deterministic test stage.
cp "${ROOT}/crates/rust-toolchain.toml" "${SCRIPT_DIR}/rust-toolchain.toml"
trap 'rm -rf "${SCRIPT_DIR}/rust-toolchain.toml" "${SCRIPT_DIR}/dep-skeleton" "${SCRIPT_DIR}/mambo-agent-src"; cleanup' EXIT

# Stage the pre-baked dependency-layer inputs (SALSA-3-29, gap #45): the
# workspace lockfile plus a manifest skeleton — root crates/Cargo.toml and
# every member's Cargo.toml with stub lib.rs/main.rs sources — so the image
# can compile the third-party dependency graph once, at build time, keyed
# to the lockfile revision. workspace-members.txt carries each member's
# package name and declared [[bin]] names for the post-build stub-artifact
# cleanup inside the image (cargo-chef hygiene, done manually).
SKELETON_DIR="${SCRIPT_DIR}/dep-skeleton"
rm -rf "${SKELETON_DIR}"
mkdir -p "${SKELETON_DIR}"
cp "${ROOT}/crates/Cargo.toml" "${SKELETON_DIR}/Cargo.toml"
cp "${ROOT}/crates/Cargo.lock" "${SKELETON_DIR}/Cargo.lock"
cp "${ROOT}/crates/rust-toolchain.toml" "${SKELETON_DIR}/rust-toolchain.toml"
: > "${SKELETON_DIR}/workspace-members.txt"
while IFS= read -r member; do
    member_manifest="${ROOT}/crates/${member}/Cargo.toml"
    [[ -f "${member_manifest}" ]] || {
        echo "FATAL: workspace member '${member}' has no Cargo.toml" >&2
        exit 1
    }
    mkdir -p "${SKELETON_DIR}/${member}/src"
    cp "${member_manifest}" "${SKELETON_DIR}/${member}/Cargo.toml"
    : > "${SKELETON_DIR}/${member}/src/lib.rs"
    printf 'fn main() {}\n' > "${SKELETON_DIR}/${member}/src/main.rs"
    # Stub every explicit [[bin]]/[[example]] path target too (e.g. the
    # orchestration engine bin): cargo refuses to plan a build whose
    # declared target files are missing, and the generic src/main.rs stub
    # covers only the default bin.
    while IFS= read -r target_path; do
        [[ -n "${target_path}" ]] || continue
        mkdir -p "${SKELETON_DIR}/${member}/$(dirname "${target_path}")"
        printf 'fn main() {}\n' > "${SKELETON_DIR}/${member}/${target_path}"
    done < <(awk '/^\[\[(bin|example)\]\]/{intarget=1;next} /^\[/{intarget=0} intarget' "${member_manifest}" \
        | sed -n 's/^path = "\(.*\)"$/\1/p')
    # Copy convention-discovered build.rs verbatim (no member declares a
    # `build = ...` path override): these scripts shell out to `git` with
    # no [build-dependencies], so including them keeps the baked graph's
    # build-script units identical to a real build instead of silently
    # skipping them (member source stub artifacts are discarded after the
    # dep bake either way).
    if [[ -f "${ROOT}/crates/${member}/build.rs" ]]; then
        cp "${ROOT}/crates/${member}/build.rs" "${SKELETON_DIR}/${member}/build.rs"
    fi
    package_name="$(sed -n 's/^name = "\(.*\)"$/\1/p' "${member_manifest}" | head -n 1)"
    [[ -n "${package_name}" ]] || {
        echo "FATAL: cannot read package name from ${member_manifest}" >&2
        exit 1
    }
    {
        echo "${package_name}"
        awk '/^\[\[bin\]\]/{inbin=1;next} /^\[/{inbin=0} inbin' "${member_manifest}" \
            | sed -n 's/^name = "\(.*\)"$/\1/p'
    } >> "${SKELETON_DIR}/workspace-members.txt"
done < <(awk '/^members = \[/{flag=1;next} flag && /^\]/{exit} flag {gsub(/[",[:space:]]/,""); if ($0 != "") print}' "${ROOT}/crates/Cargo.toml")
sort -u -o "${SKELETON_DIR}/workspace-members.txt" "${SKELETON_DIR}/workspace-members.txt"

# Stage the Cargo workspace closure for mambo-agent (MAMBO-40175-04) into the
# build context so the multi-stage Dockerfile can build the binary offline.
# The committed crates/Cargo.lock pins every workspace member, so a --locked
# build needs the full workspace manifest skeleton (all member Cargo.tomls
# plus stub target files); only mambo-agent carries real sources. Reuse the
# skeleton staged above, replace mambo-agent's stub tree with its real crate
# sources, and drop the dep-bake bookkeeping file. target/, .git/, and
# credential files are never staged. Recreated from scratch on every run, so
# repeated builds are idempotent.
MAMBO_AGENT_SRC="${SCRIPT_DIR}/mambo-agent-src"
rm -rf "${MAMBO_AGENT_SRC}"
mkdir -p "${MAMBO_AGENT_SRC}/crates"
cp -a "${SKELETON_DIR}/." "${MAMBO_AGENT_SRC}/crates/"
rm -f "${MAMBO_AGENT_SRC}/crates/workspace-members.txt"
rm -rf "${MAMBO_AGENT_SRC}/crates/mambo-agent"
mkdir -p "${MAMBO_AGENT_SRC}/crates/mambo-agent"
tar -C "${ROOT}/crates/mambo-agent" \
    --exclude='target' --exclude='.git' \
    --exclude='.env' --exclude='.env.*' \
    --exclude='.netrc' --exclude='credentials' --exclude='credentials.*' \
    --exclude='*.pem' --exclude='*.key' \
    --exclude='id_rsa*' --exclude='id_ed25519*' \
    -cf - . | tar -C "${MAMBO_AGENT_SRC}/crates/mambo-agent" -xf -
[[ -f "${MAMBO_AGENT_SRC}/crates/mambo-agent/Cargo.toml" ]] || {
    echo "FATAL: failed to stage crates/mambo-agent into the build context" >&2
    exit 1
}
echo "==> staged mambo-agent workspace closure in ${MAMBO_AGENT_SRC}"

# Print the staged lockfile revision so the operator can audit which
# Cargo.lock a given image digest carries (SALSA-3-29 §2).
if command -v sha256sum >/dev/null 2>&1; then
    LOCKFILE_SHA="$(sha256sum "${SKELETON_DIR}/Cargo.lock" | awk '{print $1}')"
else
    LOCKFILE_SHA="$(shasum -a 256 "${SKELETON_DIR}/Cargo.lock" | awk '{print $1}')"
fi
echo "==> staged crates/Cargo.lock sha256: ${LOCKFILE_SHA}"

docker build --file "${SCRIPT_DIR}/Dockerfile.sandbox" --tag "${BUILD_TAG}" "${SCRIPT_DIR}"

echo "==> pushing to the local registry to obtain the manifest digest"
PUSH_OUTPUT="$(docker push "${BUILD_TAG}")"
echo "${PUSH_OUTPUT}"
DIGEST="$(printf '%s\n' "${PUSH_OUTPUT}" | grep -o 'sha256:[0-9a-f]\{64\}' | tail -n 1)"
[[ -n "${DIGEST}" ]] || {
    echo "FATAL: could not parse manifest digest from docker push output" >&2
    exit 1
}
PINNED_REFERENCE="${SANDBOX_REPOSITORY}@${DIGEST}"

echo "==> removing the transient build tag (no floating tags are kept)"
docker rmi "${BUILD_TAG}" >/dev/null

echo "==> pulling back by digest so the daemon retains ${PINNED_REFERENCE}"
docker pull "${PINNED_REFERENCE}"
docker image inspect "${PINNED_REFERENCE}" >/dev/null || {
    echo "FATAL: daemon did not retain the digest reference after pull" >&2
    exit 1
}

echo "==> verifying [toolchain] pins in config/plane-a.toml against built image"
read_toolchain_pin() {
    awk -v key="$1" '
        /^\[toolchain\]/ { in_tc = 1; next }
        /^\[/ { in_tc = 0 }
        in_tc && $0 ~ "^" key "[[:space:]]*=" {
            sub(/^[^"]*"/, ""); sub(/".*$/, ""); print; exit
        }
    ' "${CONFIG}"
}
TC_RUSTC="$(read_toolchain_pin rustc)"
TC_NODE="$(read_toolchain_pin node)"
TC_PNPM="$(read_toolchain_pin pnpm)"
TC_PLAYWRIGHT="$(read_toolchain_pin playwright)"
docker run --rm --entrypoint /bin/sh "${PINNED_REFERENCE}" -c "
    set -eu
    [ \"\$(rustc --version | awk '{print \$2}')\" = \"${TC_RUSTC}\" ] || { echo \"rustc mismatch: \$(rustc --version) vs ${TC_RUSTC}\" >&2; exit 1; }
    [ \"\$(node --version)\" = \"v${TC_NODE}\" ] || { echo \"node mismatch: \$(node --version) vs v${TC_NODE}\" >&2; exit 1; }
    [ \"\$(pnpm --version)\" = \"${TC_PNPM}\" ] || { echo \"pnpm mismatch: \$(pnpm --version) vs ${TC_PNPM}\" >&2; exit 1; }
    [ \"\$(playwright --version)\" = \"Version ${TC_PLAYWRIGHT}\" ] || { echo \"playwright mismatch: \$(playwright --version) vs Version ${TC_PLAYWRIGHT}\" >&2; exit 1; }
"
echo "    toolchain pins verified: rustc=${TC_RUSTC} node=${TC_NODE} pnpm=${TC_PNPM} playwright=${TC_PLAYWRIGHT}"

echo "==> capping build cache (gap #40: unbounded cache crashed the VM)"
docker builder prune --force --keep-storage "${PLANE_A_BUILD_CACHE_CAP:-4GB}" | tail -n 1

echo "==> pinned sandbox image reference:"
echo "    ${PINNED_REFERENCE}"

CONFIG_REFERENCE="$(sed -n 's/^reference = "\(.*\)"$/\1/p' "${CONFIG}" | head -n 1)"
if [[ "${CONFIG_REFERENCE}" == "${PINNED_REFERENCE}" ]]; then
    echo "==> digest agreement OK: config/plane-a.toml matches the local build"
elif [[ "${PIN_CONFIG}" == true ]]; then
    tmp_config="${CONFIG}.tmp.$$"
    awk -v new_ref="${PINNED_REFERENCE}" '
        /^\[sandbox_image\]/ { in_section = 1 }
        /^\[/ && !/^\[sandbox_image\]/ { in_section = 0 }
        in_section && !replaced && /^reference[[:space:]]*=/ {
            print "reference = \"" new_ref "\""
            replaced = 1
            next
        }
        { print }
        END { if (!replaced) exit 1 }
    ' "${CONFIG}" > "${tmp_config}"
    mv "${tmp_config}" "${CONFIG}"
    UPDATED_REFERENCE="$(sed -n 's/^reference = "\(.*\)"$/\1/p' "${CONFIG}" | head -n 1)"
    [[ "${UPDATED_REFERENCE}" == "${PINNED_REFERENCE}" ]] || {
        echo "FATAL: failed to update [sandbox_image].reference in ${CONFIG}" >&2
        exit 1
    }
    echo "==> updated [sandbox_image].reference in config/plane-a.toml:"
    echo "    old: ${CONFIG_REFERENCE}"
    echo "    new: ${PINNED_REFERENCE}"
else
    echo "==> DIGEST MISMATCH against config/plane-a.toml" >&2
    echo "    config:     ${CONFIG_REFERENCE}" >&2
    echo "    this build: ${PINNED_REFERENCE}" >&2
    echo "    Re-run with --pin (or update [sandbox_image].reference in" >&2
    echo "    config/plane-a.toml) to adopt this build as the pinned image." >&2
    exit 1
fi
