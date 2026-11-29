#!/bin/sh
# Builds keyshoal-ffi for Android (arm64-v8a for phones, x86_64 for the
# emulator) with cargo-ndk, and generates its Kotlin bindings. The outputs go
# into the Expo module's ignored folders, where its Gradle build finds them.
# Needs ANDROID_NDK_HOME (or ANDROID_HOME with the NDK installed), the two Rust
# targets and cargo-ndk.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
module="$root/mobile/modules/keyshoal-native/android"
profile=${KEYSHOAL_RUST_PROFILE:-release}
abis=${KEYSHOAL_ANDROID_ABIS:-arm64-v8a x86_64}

if [ -z "${ANDROID_NDK_HOME:-}" ] && [ -n "${ANDROID_HOME:-}" ]; then
  ndk_version=$(sed -n 's/^ndkVersion = "\(.*\)"/\1/p' "$root/node_modules/react-native/gradle/libs.versions.toml")
  ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$ndk_version"
  export ANDROID_NDK_HOME
fi

cd "$root"
targets=""
for abi in $abis; do targets="$targets -t $abi"; done
# 16 KB pages: required for apps targeting Android 15+ on Google Play.
RUSTFLAGS="${RUSTFLAGS:-} -C link-arg=-Wl,-z,max-page-size=16384" \
  cargo ndk $targets -P 24 -o "$module/src/main/jniLibs" build --locked --profile "$profile" -p keyshoal-ffi

# The bindings depend only on the exported API, so any built copy of the
# library will do; use the first ABI's.
first=$(echo "$abis" | cut -d' ' -f1)
rm -rf "$module/src/main/java/uniffi"
cargo run --locked -q -p keyshoal-bindgen -- generate --no-format \
  --library "$module/src/main/jniLibs/$first/libkeyshoal_ffi.so" \
  --language kotlin --out-dir "$module/src/main/java"
echo "Built keyshoal-ffi for Android ($abis) and its Kotlin bindings."
