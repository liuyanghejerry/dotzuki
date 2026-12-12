#!/usr/bin/env bash
# Replay the exported players' layout code against the native Rust ABI.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
    ios|harmony) ;;
    *) echo "usage: $0 ios|harmony" >&2; exit 2 ;;
esac

cargo build --locked -p dotzuki-runner-mobile
lib=$(cd "${CARGO_TARGET_DIR:-target}/debug" && pwd)
templates=crates/dotzuki-cli/templates
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

if [[ $1 == ios ]]; then
    swiftc -import-objc-header "$templates/mobile/dotzuki_runner_mobile.h" \
        "$templates/ios/Sources/PlayerRegions.swift" scripts/foldables/ios.swift \
        -L "$lib" -ldotzuki_runner_mobile -Xlinker -rpath -Xlinker "$lib" -o "$tmp/replay"
    "$tmp/replay"
else
    # ArkUI and Node expose the same N-API calls used by the touch bridge.
    node_include=$(node -p "require('node:path').resolve(process.execPath, '../../include/node')")
    mkdir "$tmp/napi"
    echo '#include <node_api.h>' > "$tmp/napi/native_api.h"
    cat > "$tmp/module.cpp" <<'CPP'
#include <node_api.h>
void ExportTouchFunctions(napi_env env, napi_value exports);
NAPI_MODULE_INIT() {
    ExportTouchFunctions(env, exports);
    return exports;
}
CPP
    "${CXX:-c++}" -std=c++17 -fPIC -shared -I"$tmp" -I"$node_include" \
        -Icrates/dotzuki-mobile/controls/include -I"$templates/mobile" \
        "$templates/harmony/entry/src/main/cpp/touch_bridge.cpp" "$tmp/module.cpp" \
        -L"$lib" -ldotzuki_runner_mobile -Wl,-rpath,"$lib" -o "$tmp/touch.node"
    node scripts/foldables/harmony.cjs "$tmp/touch.node"
fi
