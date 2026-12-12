# Native Touch Controls

> - **Audience**: rust developers, engine contributors
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0 and subsequent development builds

Add the shared mobile touch overlay to an iOS game, or change the controller
used by the Android and HarmonyOS exporters.

Before you start, read [Mobile Architecture](../../../docs/explanation/mobile-architecture.md).
The controller emits the [engine](../../../docs/reference/glossary.md#engine)'s eight input bits
without depending on a game, renderer, or Rust runtime instance.

## iOS integration

Add this directory as a local Swift package in Xcode and link the **DotzukiTouch** product.
The package requires iOS 15 or later and builds its Objective-C++ source with C++17.
Import `DotzukiTouch` in Swift, or `DotzukiTouchOverlay.h` in Objective-C.

1. Create a `DTZTouchOverlay` and add it above the game's rendering view.
   Constrain it to the host view's full bounds. The overlay applies `safeAreaInsets` internally;
   constraining it to the safe area again would apply the inset twice.
2. Assign `onInputChanged`. The callback provides the current touch bitmask:
   A, B, Select, Start, Right, Left, Up, Down occupy bits 0–7.
   For game ticks, read `consumeInput()` once per tick and merge its result with hardware input.
   This retains quick taps between frames; the callback alone reports held state.
3. Assign `onSettingsVisibilityChanged`. Pause game updates while the settings editor is visible.
   Resume only when both the editor is closed and the application's scene is active.
4. Call `releaseAll()` when host menus take input, when the scene resigns active,
   or before detaching the game. The overlay also releases on app inactivity,
   window focus loss, layout changes, canceled touches, and removal from its window.
5. Set `controlsEnabled = false` while a host modal owns input or a physical controller is active.
   Re-enable it when touch control becomes available again. This releases held buttons and
   hides the overlay; it does not change hardware input.
6. Enable both landscape orientations in the host's supported orientations. Keep the game's
   aspect ratio; draw backgrounds under the safe area while keeping controls inside it.

The overlay's gear opens a native editor. Settings persist in the app's `UserDefaults`
under `dotzuki-touch-v1`. The editor offers size, inward/vertical offsets, opacity, side swapping,
a floating direction pad, optional haptics, and reset. Haptics default to off.
The host retains ownership of status bars, Home indicator preferences, and system gestures.
The overlay does not disable system navigation.

The package supplies controls, not a game loop, audio, save storage, or an iOS exporter.
For SwiftUI hosts, embed the view through `UIViewRepresentable` and forward its callbacks
into the host's input and pause state. Ensure a host view controller can present the editor.

## Android and HarmonyOS

The exporters install `include/dotzuki_touch.hpp` alongside the mobile C ABI header.
Android calls the controller through JNI; HarmonyOS calls it through Node-API.
The controls render above the full-size game surface, with four-direction movement at the
lower left, A/B at the lower right, Start/Select at the upper right, and settings at the upper left.
Side swapping mirrors the entire arrangement. The game framebuffer keeps its aspect ratio.

The shared controller operates in logical pt/dp/vp coordinates. Native hosts convert device
insets and pointer coordinates before calling it. The first finger on the stick owns movement
until release. The thumb cap follows the finger to the rim. Dragging farther within the
controls area keeps the character moving. Movement engages at 18% of the pad radius and stops below 12%. Near a diagonal, the
other axis takes over once its displacement exceeds the current axis by a factor of 1.22.

Hold an action with a second finger, or slide from A into the center of B to switch buttons.
The transfer works in either direction and requires entering the inner 72% of the other button's
radius. Menu buttons need a separate touch. Two fingers on one button hold it until both leave.
The frame sampler retains short presses and the latest turn between ticks. Resizing the window
or canceling a gesture releases the buttons and centers the thumb cap.

A/B contract on press inside their larger hit rectangles. Menu targets measure 64×48 logical
units. The compact layout fits areas down to 220×160. The controller turns off below
either minimum. A finger that leaves the area must lift before it can press again. A floating
stick starts neutral at touchdown anywhere in its movement-side thumb region, including near
safe-area edges.

With the default vertical offset, fixed thumb controls leave 22% of the viewport
height below them for the runner's bottom dialogue, including on unfolded phones
and tablets. This reserve includes the bottom system inset once. Compact windows
reduce the reserve when needed to keep the thumb controls below the top buttons.
Moving controls downward or using a floating pad can place them in this band;
custom games with larger dialogue panels should check their own layout.

## Verification

Verification includes the shared sanitizer suite, Android emulator instrumentation,
HarmonyOS emulator interaction, and UIKit simulator tests. Physical HarmonyOS and
iOS device behavior still needs device testing.

The dialogue-clearance regression was checked on a HarmonyOS 6.1.1 API 24 arm64
emulator at 2584×1828, with the default layout and mirrored controls at scale 1.2:
[before](../../../docs/assets/harmony-touch/harmony-dialogue-before.png),
[after](../../../docs/assets/harmony-touch/harmony-dialogue-after.png), and
[mirrored](../../../docs/assets/harmony-touch/harmony-dialogue-mirrored.png).
These captures show the earlier in-frame dialogue. The current mobile templates use
a separate panel for zero-Rust games. Check both orientations, verify that controls
stay inside their pane, and slide a held direction into the crease to test cancellation.

Run the shared controller tests from the repository root:

```bash
workspace/crates/dotzuki-mobile/controls/tests/run.sh
```

The path above is relative to the repository root. The test runner uses C++17 and address/undefined
behavior sanitizers. Tests cover multi-touch ownership, continuous turns, dead zones, diagonal
hysteresis, cancellation, layout changes, settings activation, safe areas, and mirrored/floating
layouts. The repository's Linux CI runs this suite.

Native acceptance checks remain separate from the geometry tests: build the exported hosts,
exercise the editor, hold movement plus A/B, rotate in both landscape directions, interrupt the
app with system UI, and verify that return to play starts with every button released. Verify on
16:9 and ultrawide phones, a cutout device, and a resized tablet/foldable window. iOS integration
must also verify the host's scene-pause handling and controller handoff.

The Android native-view harness is `tests/android/TouchInstrumentation.java`.
`scripts/test-android-touch.py --help` describes how to run it against an exported project
and an adb device. The script builds an isolated copy with application ID
`com.dotzuki.touchregression`; the input project remains unchanged. It checks full-window
layout, pointer IDs after one finger releases, focus cancellation, and resize cancellation.
The installed regression app uses its own save and settings storage.

The iOS package contains XCTest integration tests under `tests/ios`; the
**iOS touch controls** workflow builds and tests the package on a macOS runner's iPhone simulator.
The UIKit tests validate Swift API import, layout hit testing, mirrored preferences, and
release callbacks, and attach a rendered overlay to the test result.

## Forward taps to the game

The Android and HarmonyOS export templates map single-finger taps outside controls to game
framebuffer pixels, reject letterboxing, and call `dotzuki_mobile_pointer_click`. `GameTap`
rejects movement beyond 8 logical units, canceled gestures, and multiple fingers. Virtual
controls retain priority.

The zero-Rust mobile runner uses [phone controls](../../../docs/how-to/publishing.md#test-the-phone-controls).
It accepts destinations in the overworld and dispatches UI taps to the visible screen.
Only one UI tap can wait for the next tick. A new button press takes priority on that tick.
Call `dotzuki_mobile_cancel_pointer_input` on focus loss to discard a pending tap and stop
navigation. Custom games choose how to handle pointer input.

For an iOS host, configure `gameViewport` (the game content rectangle in overlay coordinates,
excluding letterboxing) and `gameFramebufferSize`; refresh geometry after layout changes.
Forward `onGameTap`'s pixel coordinates to `dotzuki_mobile_pointer_click` and wire
`onGameTapCancelled` to `dotzuki_mobile_cancel_pointer_input`. Both callbacks run on the main
thread. If the game uses another thread, queue callbacks onto that thread and serialize them
with ticks and saves. Call `releaseAll()` before changing geometry. Without `onGameTap`, blank
areas still pass through to the underlying view.

These C functions are additive ABI v1 symbols. Older libraries lack them, so update the host
and Rust library together. `MobileGame` ignores pointers by default; button-only games remain
source-compatible. This change does not supply an iOS game host. Shared C++ sanitizer tests
cover the new gesture path; verify iOS callbacks in the integrating host.
