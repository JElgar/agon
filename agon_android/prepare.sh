#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
agon_core_mobile/generate.sh
cargo ndk -P 29 -t arm64-v8a -t x86_64 -o agon_android/generated/jniLibs \
    build --locked --release -p agon_core_mobile --lib
