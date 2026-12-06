<!--
  Layer: How-to
  Last verified: v0.12.0
-->

# Exporting to iOS

Package a zero-Rust dotzuki project into an Xcode project backed by `dotzuki-runner-mobile` (SwiftUI + Metal + AVAudioEngine).

## Prerequisites

- macOS with Xcode 15+ and [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`)
- Rust `aarch64-apple-ios` target (`rustup target add aarch64-apple-ios`) if building `libdotzuki_runner_mobile.a` from source

## 1. Export the Xcode Project

```bash
dotzuki export --ios path/to/your-game
```

Or pass a prebuilt static library directly:

```bash
dotzuki export --ios path/to/your-game --mobile-lib path/to/libdotzuki_runner_mobile.a
```

The command writes `<project>/dist/ios/` containing:

- `project.yml` — XcodeGen specification
- `Sources/DotzukiApp.swift` — SwiftUI + `MTKView` Metal framebuffer renderer, `AVAudioEngine` PCM streaming, touch controls, and `UserDefaults` save persistence
- `Sources/DotzukiBridge.h` & `Include/dotzuki_runner_mobile.h` — C ABI bridge to `dotzuki-runner-mobile`
- `Resources/project.pack` — bundled game data, maps, compiled scenes, and audio
- `Libs/libdotzuki_runner_mobile.a` — static runtime library (when provided or found in `target/aarch64-apple-ios/release/`)

## 2. Generate and Run in Xcode

```bash
cd path/to/your-game/dist/ios
xcodegen generate
open *.xcodeproj
```

Select your iPhone or Simulator target and press **Run**.
