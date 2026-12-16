#!/usr/bin/env bash
# Extract both interfaces from the same host library. No mobile SDK required.
set -euo pipefail
cd "$(dirname "$0")/.."
case "$(uname -s)" in
  Darwin) ext=dylib ;;
  Linux) ext=so ;;
  *) echo "Use Linux or macOS" >&2; exit 1 ;;
esac

cargo build --locked -p agon_core_mobile --features cli
host="${CARGO_TARGET_DIR:-target}/debug"
generate() {
    "$host/uniffi-bindgen" generate --library "$host/libagon_core_mobile.$ext" \
        --config agon_core_mobile/uniffi.toml --no-format --language "$1" --out-dir "$2"
}
generate kotlin agon_android/generated/kotlin
generate swift agon_ios/generated
# Swift's Clang importer finds this standard name via SWIFT_INCLUDE_PATHS.
mv agon_ios/generated/AgonCoreFFI.modulemap agon_ios/generated/module.modulemap
