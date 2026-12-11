#!/usr/bin/env bash
# Baut die Browser-Version als eine einzige HTML-Datei: dist/riddle-vault.html
# Braucht: rustup target wasm32-unknown-unknown, wasm-bindgen-cli (gleiche Version wie im Cargo.toml), node.
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release -p rv-web --target wasm32-unknown-unknown
rm -rf target-web && mkdir -p target-web dist
wasm-bindgen --target no-modules --no-typescript --out-dir target-web ../../target/wasm32-unknown-unknown/release/rv_web.wasm
node bundle.mjs
ls -la dist/
