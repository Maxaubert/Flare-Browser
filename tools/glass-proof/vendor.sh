#!/usr/bin/env bash
# Makes vendor/i-slint-backend-winit: the registry's 1.18.1 plus chrome-sink.patch. The folder is not committed.
set -euo pipefail
cd "$(dirname "$0")"
src=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/i-slint-backend-winit-1.18.1 | head -1)
rm -rf vendor/i-slint-backend-winit
mkdir -p vendor
cp -r "$src" vendor/i-slint-backend-winit
patch -p1 -d vendor/i-slint-backend-winit < chrome-sink.patch
