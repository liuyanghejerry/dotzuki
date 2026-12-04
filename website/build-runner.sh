#!/usr/bin/env bash
# Install the wasm32-unknown-unknown target and a wasm-bindgen CLI matching Cargo.lock.
# WASM_BINDGEN can point to that binary when another version is on PATH.
set -euo pipefail
site_dir="$(cd "$(dirname "$0")" && pwd)"
workspace_dir="$site_dir/../workspace"
out_dir="$site_dir/dist/play/engine"
check_download_size() {
  local bytes
  bytes="$(wc -c < "$1")"
  echo "Playground WASM download: $bytes bytes gzipped"
  if (( bytes > 820 * 1024 )); then
    echo "Playground WASM exceeds its 820 KiB download budget" >&2
    return 1
  fi
}
if [[ ${1:-} == --check-size ]]; then
  check_download_size "$out_dir/dotzuki_bg.wasm.gz"
  exit
fi

stage_dir="$(mktemp -d)"
trap 'rm -rf "$stage_dir"' EXIT
cd "$workspace_dir"
# Moonvale's editable .scene and encounter both use the native DSL interpreter.
CARGO_PROFILE_RELEASE_OPT_LEVEL=z CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_PANIC=abort \
  CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 CARGO_PROFILE_RELEASE_STRIP=debuginfo \
  cargo build --locked --release --target wasm32-unknown-unknown -p dotzuki-runner-web --no-default-features
target_dir="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
"${WASM_BINDGEN:-wasm-bindgen}" --target web --no-typescript --remove-name-section --remove-producers-section \
  --out-dir "$stage_dir" --out-name dotzuki \
  "$target_dir/wasm32-unknown-unknown/release/dotzuki_runner_web.wasm"
gzip -n -9 "$stage_dir/dotzuki_bg.wasm"
check_download_size "$stage_dir/dotzuki_bg.wasm.gz"
mkdir -p "$out_dir"
cp "$stage_dir/dotzuki.js" "$stage_dir/dotzuki_bg.wasm.gz" "$out_dir/"
