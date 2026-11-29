#!/bin/sh
# Builds keyshoal-ffi as a static XCFramework for iOS devices
# (aarch64-apple-ios) and the Apple-silicon Simulator (aarch64-apple-ios-sim),
# and generates its Swift bindings, into the Expo module's ignored
# ios/Generated folder that its podspec reads. Runs on macOS with Xcode.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/mobile/modules/keyshoal-native/ios/Generated"
profile=${KEYSHOAL_RUST_PROFILE:-release}
target_dir=${CARGO_TARGET_DIR:-$root/target}
export IPHONEOS_DEPLOYMENT_TARGET=${IPHONEOS_DEPLOYMENT_TARGET:-16.4}

cd "$root"
for target in aarch64-apple-ios aarch64-apple-ios-sim; do
  cargo build --locked --profile "$profile" -p keyshoal-ffi --target "$target"
done
# Bindings come from a host build of the same API.
cargo build --locked --profile "$profile" -p keyshoal-ffi
dir=$profile; [ "$profile" = dev ] && dir=debug
host_lib="$target_dir/$dir/libkeyshoal_ffi.dylib"
[ -f "$host_lib" ] || host_lib="$target_dir/$dir/libkeyshoal_ffi.so"

rm -rf "$out"
mkdir -p "$out/include"
cargo run --locked -q -p keyshoal-bindgen -- generate --no-format \
  --library "$host_lib" --language swift --out-dir "$out/swift"
mv "$out/swift/keyshoal_ffi.swift" "$out/keyshoal_ffi.swift"
mv "$out/swift/keyshoal_ffiFFI.h" "$out/include/keyshoal_ffiFFI.h"
mv "$out/swift/keyshoal_ffiFFI.modulemap" "$out/include/module.modulemap"
rm -rf "$out/swift"

xcodebuild -create-xcframework \
  -library "$target_dir/aarch64-apple-ios/$dir/libkeyshoal_ffi.a" \
  -library "$target_dir/aarch64-apple-ios-sim/$dir/libkeyshoal_ffi.a" \
  -output "$out/KeyshoalFFI.xcframework"
echo "Built KeyshoalFFI.xcframework and its Swift bindings."
