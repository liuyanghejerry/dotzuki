# Export a Game for iOS

> - **Audience**: game authors, engine contributors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0

Package a zero-Rust dotzuki project into an Xcode project backed by
`dotzuki-runner-mobile` (SwiftUI + Metal + AVAudioEngine).

Before you start, read [Publishing & Upgrading](./publishing.md) and install
Xcode 15+ and [XcodeGen](https://github.com/yonaskolb/XcodeGen)
(`brew install xcodegen`) on macOS. If building `libdotzuki_runner_mobile.a`
from source, also install the Rust `aarch64-apple-ios` target
(`rustup target add aarch64-apple-ios`).

## 1. Export the Xcode project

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
- `Sources/DotzukiApp.swift` — SwiftUI + `MTKView` Metal renderer,
  `AVAudioEngine` PCM streaming, touch controls, and `UserDefaults` save
  persistence.
- `Sources/DotzukiBridge.h` and `Include/dotzuki_runner_mobile.h` — C ABI
  bridge to `dotzuki-runner-mobile`.
- `Resources/project.pack` — bundled game data, maps, compiled scenes, and
  audio.
- `Libs/libdotzuki_runner_mobile.a` — static runtime library (copied when
  provided via `--mobile-lib`, `DOTZUKI_IOS_MOBILE_LIB`, or found in
  `target/aarch64-apple-ios/release/`).

## 2. Generate and run in Xcode

```bash
cd path/to/your-game/dist/ios
xcodegen generate
open *.xcodeproj
```

Select your iPhone or Simulator target and press **Run**.
