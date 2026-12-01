#!/usr/bin/env bash
# Install the wasm32-unknown-unknown target and a wasm-bindgen CLI matching Cargo.lock.
# WASM_BINDGEN can point to that binary when another version is on PATH.
set -euo pipefail
site_dir="$(cd "$(dirname "$0")" && pwd)"
workspace_dir="$site_dir/../workspace"
out_dir="$site_dir/dist/play/engine"
stage_dir="$(mktemp -d)"
trap 'rm -rf "$stage_dir"' EXIT
cd "$workspace_dir"
CARGO_PROFILE_RELEASE_OPT_LEVEL=s CARGO_PROFILE_RELEASE_LTO=thin \
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=debuginfo \
  cargo build --locked --release --target wasm32-unknown-unknown -p dotzuki-runner-web
target_dir="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
"${WASM_BINDGEN:-wasm-bindgen}" --target web --no-typescript --out-dir "$stage_dir" --out-name dotzuki \
  "$target_dir/wasm32-unknown-unknown/release/dotzuki_runner_web.wasm"
gzip -n -9 "$stage_dir/dotzuki_bg.wasm"
mkdir -p "$out_dir"
cp "$stage_dir/dotzuki.js" "$stage_dir/dotzuki_bg.wasm.gz" "$out_dir/"
