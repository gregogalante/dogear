#!/bin/sh
# Builds target/release/bundle/macos/Dogear.app
set -eu
cd "$(dirname -- "$0")/.."
cargo tauri build --ci --bundles app -- --locked
codesign --verify --deep --strict target/release/bundle/macos/Dogear.app
