#!/bin/sh
# EAS Build hook (the eas-build-pre-install script in package.json). On an
# iOS build it installs the Rust toolchain pinned in rust-toolchain.toml and
# runs build-rust-ios.sh, so the static XCFramework and Swift bindings exist
# before EAS installs the pods that vendor them. Android builds skip it.
set -eu
[ "${EAS_BUILD_PLATFORM:-}" = ios ] || exit 0
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --no-modify-path --profile minimal --default-toolchain none
fi
cd "$root"
rustup toolchain install
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
rustc --version
sh "$here/build-rust-ios.sh"
