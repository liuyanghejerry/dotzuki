# Export a Game for iOS

> - **Audience**: game authors, engine contributors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0

Build the shared mobile runtime and package a
[zero-Rust project](../reference/glossary.md) into an Xcode project backed by
`dotzuki-runner-mobile` (SwiftUI + Metal + `AVAudioEngine`).

Before you start, read [Publishing & Upgrading](./publishing.md) and install
Xcode 15+ and [XcodeGen](https://github.com/yonaskolb/XcodeGen)
(`brew install xcodegen`) on macOS.

## 1. Build the Rust mobile runtime

Install the iOS Rust target and build `dotzuki-runner-mobile` from `workspace/`:

```bash
rustup target add aarch64-apple-ios
cd workspace
cargo build --release -p dotzuki-runner-mobile --target aarch64-apple-ios
```

The output is `target/aarch64-apple-ios/release/libdotzuki_runner_mobile.a`,
which targets physical arm64 iOS devices. To run on the iOS Simulator on Apple
Silicon instead, add and build `aarch64-apple-ios-sim`.

## 2. Export the Xcode project

```bash
dotzuki export --ios path/to/your-game
```

Or pass a prebuilt static library directly:

```bash
dotzuki export --ios path/to/your-game \
  --mobile-lib path/to/libdotzuki_runner_mobile.a
```

The command writes `<project>/dist/ios/` containing:

- `project.yml` — XcodeGen project specification.
- `Sources/DotzukiApp.swift` — SwiftUI app, `MTKView` renderer,
  `AVAudioEngine` PCM streaming, and `UserDefaults` save persistence.
- `Sources/PlayerLayout.swift` — touch controls, dialogue, and menu actions.
- `Sources/WindowHost.swift` — [responsive screens](../reference/dsl/gui.md#responsive-screens),
  pointer capture, external controllers, text input, and optional window services.
- `Sources/PlayerRegions.swift` — placement of the game and controls around
  safe-area insets, camera cutouts, and active
  [creases](../reference/glossary.md#foldable-displays).
- `Sources/Screen.metal` — vertex and fragment shaders for displaying the
  game texture with nearest-neighbor sampling.
- `Sources/DotzukiBridge.h` and `Include/dotzuki_runner_mobile.h` — C ABI
  bridge to `dotzuki-runner-mobile`.
- `Sources/Info.plist` — iOS app bundle metadata.
- `Resources/project.pack` — bundled game data, maps, compiled scenes, and
  audio.
- `Libs/libdotzuki_runner_mobile.a` — static runtime library (copied when
  provided via `--mobile-lib`, `DOTZUKI_IOS_MOBILE_LIB`, or found in
  `target/aarch64-apple-ios/release/`).
- `README.md` — quick reference for generating and building the Xcode project.

## 3. Generate and run in Xcode

```bash
cd path/to/your-game/dist/ios
xcodegen generate
open *.xcodeproj
```

Select a physical iOS device target (for `aarch64-apple-ios`, or an Apple
Silicon Simulator target if you built `aarch64-apple-ios-sim`) and press
**Run**.
