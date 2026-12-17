#!/usr/bin/env bash
set -euo pipefail

version=2.14.0
sha256=8ec4d45b57d8fe1cabac5063fba93fe8badd1b0768a01918be2c192b28b96500
cd "${1:?Pass a temporary directory for the Maestro installation}"
curl -fsSL --retry 3 "https://github.com/mobile-dev-inc/Maestro/releases/download/cli-$version/maestro.zip" -o maestro.zip
echo "$sha256  maestro.zip" | shasum -a 256 -c -
unzip -q maestro.zip
