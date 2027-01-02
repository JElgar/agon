#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
agon_core_mobile/generate.sh
export IPHONEOS_DEPLOYMENT_TARGET=17.0
case "$(uname -m)" in
  arm64) simulator=aarch64-apple-ios-sim ;;
  x86_64) simulator=x86_64-apple-ios ;;
esac
build_library() {
    cargo build --locked --release --target "$1" -p agon_core_mobile --lib
    mkdir -p "agon_ios/generated/$2"
    cp "${CARGO_TARGET_DIR:-target}/$1/release/libagon_core_mobile.a" "agon_ios/generated/$2/"
}
build_library "$simulator" iphonesimulator
build_library aarch64-apple-ios iphoneos
cd agon_ios
xcodegen generate
