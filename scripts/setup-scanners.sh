#!/usr/bin/env bash
# scripts/setup-scanners.sh — MAMBO-3-67: installs the SALSA-3-02
# publish-admission scanners (gitleaks, cargo-deny) end to end, exactly
# per the pinned install procedure in crates/README.md: download the
# release artifact, verify its SHA-256 against the digest recorded
# there, extract to ~/.mambo-scanners/, then print the PATH/export
# instructions `mambo publish` and `mambo doctor` need.
#
# A checksum mismatch on either artifact aborts before anything is
# extracted — a corrupted download never leaves a partial install behind.
#
# Supported hosts: macOS arm64, Linux x86_64 (Windows is out of scope,
# per the ticket). The versions and digests below are copied verbatim
# from crates/README.md, the source of truth; the same version pins are
# enforced in code (crates/gh/src/scan.rs). Changing a pin means changing
# all three — code, this script, and crates/README.md — in one commit.
#
# Install root defaults to ~/.mambo-scanners/; override only to exercise
# a clean install in a scratch directory (never point this at a mounted
# path you don't want written to):
#   MAMBO_SCANNERS_DIR=/tmp/scratch ./scripts/setup-scanners.sh

set -euo pipefail

GITLEAKS_VERSION="8.30.1"
CARGO_DENY_VERSION="0.18.9"

scanners_dir="${MAMBO_SCANNERS_DIR:-$HOME/.mambo-scanners}"

os="$(uname -s)"
arch="$(uname -m)"

case "${os}-${arch}" in
  Darwin-arm64)
    gitleaks_artifact="gitleaks_${GITLEAKS_VERSION}_darwin_arm64.tar.gz"
    gitleaks_sha256="b40ab0ae55c505963e365f271a8d3846efbc170aa17f2607f13df610a9aeb6a5"
    cargo_deny_artifact="cargo-deny-${CARGO_DENY_VERSION}-aarch64-apple-darwin.tar.gz"
    cargo_deny_sha256="a06e6cbab3d51f51997c5bb986580e4127b65ac323d2f354535bcca0a5d9b67f"
    cargo_deny_dirname="cargo-deny-${CARGO_DENY_VERSION}-aarch64-apple-darwin"
    ;;
  Linux-x86_64)
    gitleaks_artifact="gitleaks_${GITLEAKS_VERSION}_linux_x64.tar.gz"
    gitleaks_sha256="551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb"
    cargo_deny_artifact="cargo-deny-${CARGO_DENY_VERSION}-x86_64-unknown-linux-musl.tar.gz"
    cargo_deny_sha256="491d04e4c05d7c92582e3d40ec94126c52472a546326a6d29473a5a4e73babd2"
    cargo_deny_dirname="cargo-deny-${CARGO_DENY_VERSION}-x86_64-unknown-linux-musl"
    ;;
  *)
    echo "setup-scanners: unsupported host (${os} ${arch}); macOS arm64 and Linux x86_64 only (see crates/README.md)" >&2
    exit 1
    ;;
esac

gitleaks_url="https://github.com/gitleaks/gitleaks/releases/download/v${GITLEAKS_VERSION}/${gitleaks_artifact}"
cargo_deny_url="https://github.com/EmbarkStudios/cargo-deny/releases/download/${CARGO_DENY_VERSION}/${cargo_deny_artifact}"

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT

# Downloads `url` to `out` and verifies its SHA-256 against
# `expected_sha256`. A mismatch (or a download failure) aborts the whole
# script immediately — nothing is extracted until both artifacts below
# are downloaded and verified, so a checksum failure on either one, in
# either order, leaves the install directory completely untouched.
fetch_and_verify() {
  local url="$1" expected_sha256="$2" out="$3" label="$4"
  echo "setup-scanners: downloading ${label}..."
  curl -fsSL -o "$out" "$url"
  local actual_sha256
  actual_sha256="$(sha256_of "$out")"
  if [ "$actual_sha256" != "$expected_sha256" ]; then
    echo "setup-scanners: FAIL — ${label} checksum mismatch: expected ${expected_sha256}, got ${actual_sha256}; aborting without installing anything" >&2
    exit 1
  fi
  echo "setup-scanners: ${label} checksum verified (${actual_sha256})"
}

gitleaks_archive="${work_dir}/gitleaks.tar.gz"
cargo_deny_archive="${work_dir}/cargo-deny.tar.gz"

fetch_and_verify "$gitleaks_url" "$gitleaks_sha256" "$gitleaks_archive" "gitleaks ${GITLEAKS_VERSION}"
fetch_and_verify "$cargo_deny_url" "$cargo_deny_sha256" "$cargo_deny_archive" "cargo-deny ${CARGO_DENY_VERSION}"

# Both artifacts verified: install. gitleaks' archive ships the binary at
# its top level alongside LICENSE/README.md, so only the `gitleaks`
# member is extracted, into a version-named directory; cargo-deny's
# archive already nests everything under a version-named directory, so
# the whole archive is extracted straight into ~/.mambo-scanners/ — both
# exactly as crates/README.md documents.
gitleaks_install_dir="${scanners_dir}/gitleaks-${GITLEAKS_VERSION}"
mkdir -p "$gitleaks_install_dir"
tar -xzf "$gitleaks_archive" -C "$gitleaks_install_dir" gitleaks
chmod +x "${gitleaks_install_dir}/gitleaks"

mkdir -p "$scanners_dir"
tar -xzf "$cargo_deny_archive" -C "$scanners_dir"
chmod +x "${scanners_dir}/${cargo_deny_dirname}/cargo-deny"

gitleaks_bin="${gitleaks_install_dir}/gitleaks"
cargo_deny_bin="${scanners_dir}/${cargo_deny_dirname}/cargo-deny"

# A sourceable PATH snippet (the rustup/cargo-env convention) so the
# golden path can pick up both binaries in the same shell with one
# `source` line, instead of a human having to retype a printed path.
env_file="${scanners_dir}/env.sh"
cat > "$env_file" <<EOF
# Generated by scripts/setup-scanners.sh — adds the pinned gitleaks and
# cargo-deny binaries to PATH. Source this file, or add the line below
# to your shell profile.
export PATH="${gitleaks_install_dir}:${scanners_dir}/${cargo_deny_dirname}:\$PATH"
EOF

echo
echo "setup-scanners: installed gitleaks ${GITLEAKS_VERSION} at ${gitleaks_bin}"
echo "setup-scanners: installed cargo-deny ${CARGO_DENY_VERSION} at ${cargo_deny_bin}"
echo
echo "Put both on PATH for this shell:"
echo "  source ${env_file}"
echo "(or add that file's export line to your shell profile to keep it)"
echo
echo "...or point mambo at them directly without changing PATH:"
echo "  export MAMBO_GITLEAKS_BIN=\"${gitleaks_bin}\""
echo "  export MAMBO_CARGO_DENY_BIN=\"${cargo_deny_bin}\""
echo
echo "Then confirm every host prerequisite: mambo doctor"
