# Publishing and upgrading a game

> - **Audience**: game authors, rust developers
> - **Type**: how-to
> - **Status**: active
> - **Last verified**: v0.13.0
> - **Verified revision**: `290c3d89543e`

Distribute a zero-Rust project as an editable directory or export it with a player.
Before you start, check the [project manifest](../reference/project-manifest.md) and
run the examples from your project's root directory.

## Deliver the editable project

Copy `.dotzuki-editor.json` and the data, graphics, and scene directories it names.
Use the same version of the CLI or editor that you developed the game with.
In the copied directory, validate the files and boot the game.

```bash
dotzuki check .
dotzuki run .
```

The runner writes saves to `.dotzuki-save.json` in the project directory. For a read-only
installation, use `dotzuki run . --save-file <writable-path>`.

## Smoke-test the project

```bash
dotzuki run . --headless --frames 60
dotzuki run . --headless --frames 120 --screenshot boot.png
```

Both commands run without a window or audio device. The second writes the last frame to a PNG.
Add `--save` to exercise save writing when the game reaches a stable point.

## Test the phone controls

Re-export the game with a matching runtime. The Web player on touch devices and the
Android, HarmonyOS, and iOS templates place commands beside or below the game.
WeChat Mini Game and Xiaohongshu Mini Tool keep their in-frame controls.
Existing projects keep their scenes and saves.

1. Tap a [map tile](maps.md#click-to-move) to walk. Stand beside an NPC and tap the NPC's
   tile to face them and start a conversation.
2. Tap the dialogue box to advance one page. When choices appear, tap a row to
   confirm it. Tapping the question or the map behind the choices leaves them open.
3. Tap **Start** or **Menu**. Tap **Party** and **Equipment** to inspect
   a member's gear. Tap **Back** twice to return to the main menu. Open **Bag** and scroll
   through long lists. In-frame lists have **Prev** and **Next** buttons.
4. Tap a shop item to buy or sell one. Tap the result message to return to the list.
   In battle, tap a command or skill, then tap each narration box to continue.
5. Tap **Save**. When the player manages persistence, the menu explains where saves are
   handled. Runners using local files offer a slot picker and a **Switch to Load** button.

Rotate the device while a choice or the bag is open. Check that the selected row stays
the same. In [tabletop posture](../reference/glossary.md#foldable-displays),
use the lower controls to move and talk. Drag from a button across the horizontal
[crease](../reference/glossary.md#foldable-displays) and back. Lift your finger
and check that the button stays released. With a vertical crease, check that the
scene and controls appear on opposite sides. A browser without viewport segments
uses the whole safe window.

Check long labels in each language. The [in-frame choices](../assets/mobile-touch/web-choices.png)
and [battle commands](../assets/mobile-touch/web-battle.png) wrap up to eight lines per
option, then show an ellipsis. A separate panel scrolls to show the full text.

### Preview window layouts

Use an editor build that includes **Device preview** and its matching Web runner.
The [changelog](../release-notes/changelog.md#unreleased) lists a development revision
that supports this check.

1. Open **Play > Device preview** in the editor.
2. Under **Simulated device**, select a phone, tablet, or foldable. Choose **Rotate**
   and adjust **Extra safe inset**.
3. On a foldable, select **Tabletop** and adjust **Hinge position**. Verify that the
   read-only upper pane contains no required controls. On **Tri-fold**, select
   **Three panes** to test two bands that block input.
4. Enable **Touch targets**. Increase **UI scale**, then change **Pixel density**.
   Check the [responsive screen](../reference/dsl/gui.md#responsive-screens) for
   clipped text, small or overlapping targets, and controls behind a camera or crease.
5. If the project has responsive screens, select one under **Responsive screen** for
   a read-only preview. Choose **Follow game** to resume touch input. Switch back to
   the desktop view without restarting the game.

Presets model window geometry. They do not certify sensor or system behavior on a
particular device. Verify text entry, back navigation, audio interruption, and haptics
on the platforms you ship.

### Replay foldable layouts without a device

From `workspace/` in an engine checkout, run either check with the Rust toolchain.
The HarmonyOS check needs Linux, Node.js 24 with headers, and a C++17 compiler.
The iOS check needs Swift with Foundation on macOS or Linux.

```bash
bash scripts/test-foldables.sh harmony
bash scripts/test-foldables.sh ios
```

The HarmonyOS replay sends simulated display and touch events through the ArkTS
handlers and the C++ bridge. The Swift replay supplies asymmetric insets, camera
cutouts, and creases to the iOS layout code. Both call the native Rust runtime.
They check geometry and input handling. Use a simulator or device to check
system event delivery and rendering.

## Export for the web

```bash
dotzuki export --web . --out dist/web
python3 -m http.server --directory dist/web
```

Open `http://localhost:8000` to play. Upload the contents of `dist/web/` to a static host
to share the game. The directory contains `index.html`, the WebAssembly runner in `wasm/`,
and `game.dzpk`. The page handles keyboard input, WebAudio, and saves in `localStorage`.
In the desktop editor, **Play > Export Web** runs the same export with its bundled runner.
With a standalone CLI, pass the matching WebAssembly package using `--runner-pkg`.
The player uses the touch layout when the browser reports a coarse primary pointer.
The desktop layout keeps keyboard controls and click-to-move input.
For Web exports, `--lang zh` translates the player page, including the touch hints and
**Menu** button. In-game labels such as **Back** follow the game's language.

Every export target validates the project. Fix any diagnostics before shipping. The
`--force` option can write a pack with DSL errors, which the player reports at startup.
The pack includes the manifest and source files. For a valid project with DSL files, it also
includes [compiled scene assets](../reference/glossary.md#compiled-scene-assets). A matching
player loads native functions on demand. Older players can read the bundled sources.
The CLI limits collected inputs to 16 MiB per file and 64 MiB in total. It skips build
directories, hidden files other than the manifest, and `*.bak`. Generated scene assets add to
the pack size. See the [CLI reference](../reference/cli.md) for the full collection rules.

For a custom player page, use the generated `index.html` as a working example.

| `WasmRunner` method | Purpose |
|---|---|
| `WasmRunner.fromPack(bytes, saveJson?)` | Boot a `.dzpk` from a `Uint8Array` and optionally restore a save |
| `new WasmRunner(filesJson, saveJson?, language?)` | Boot from the editor's JSON string of base64-encoded files |
| `advance(inputBitmask)` | Advance the simulation and audio by one frame |
| `story_prompt()` | Read the visible dialogue as a JSON string with `text`, or a menu with `choices` and its zero-based `selected` index. Returns `undefined` when no prompt is open. |
| `present(ctx, full)` | Paint accumulated changes to a 2D canvas. Pass `true` after a resize or context restoration |
| `tick(inputBitmask)` | Advance one frame and return a complete RGBA snapshot |
| `take_audio()` | Drain interleaved stereo `f32` samples at 44.1 kHz |
| `width()` / `height()` | Read the framebuffer dimensions (320 × 240) |
| `export_save()` / `import_save(json)` | Export the current save when available or restore a saved game |

Custom player pages can also read prompts, select music, and direct the player on the map.

| `WasmRunner` method | Purpose |
|---|---|
| `map_id()` | Read the current map ID. A dialogue-only project returns `undefined`. |
| `set_touch_ui(true)` | Enable the phone layout before the first frame. Pass `false` to restore the desktop layout. |
| `enable_touch_panel()` | Move standard dialogue, choices, menus, shops, and battle commands to a host panel. |
| `touch_panel(after)` | Read a JSON snapshot with `revision` and `panel`. Start at zero. Pass the displayed revision to receive `undefined` until the next change. |
| `panel_action(revision, action)` | Select a zero-based row or send −1 to continue, −2 to go back, −3 for the extra action, or −4 for the map menu. |
| `touch_layout(input)` | Pass the [safe rectangle, flags, and creases](../explanation/mobile-architecture.md#shared-touch-controls) as a `Float32Array`. Receive three window rectangles in CSS pixels. |
| `tap(x, y)` | Send a single tap in framebuffer pixels. The next update processes an accepted UI action. |
| `can_open_menu()` | Check whether the player can open the pause menu with Start. |
| `cancel_navigation()` | Discard a pending tap and stop navigation on focus loss or resize. |
| `walk_to_tile(x, y)` | Plan a walk to an absolute tile on the current map. A return value of `true` means the request was accepted for planning. |
| `npc_at_pixel(x, y)` | Hit-test a pointer in framebuffer pixels. A hit returns an `Int32Array` with the NPC's tile coordinates. |
| `interact_at(x, y)` | Face and talk to an adjacent NPC. Returns `true` when the interaction starts. |
| `battle_prompt()` | Read the current battle as a JSON string containing `text`, `choices`, `selected`, `player` and `enemy`. Both combatants include their name, HP and maximum HP. Outside battle it returns `undefined`. |
| `set_music(id?)` | Select a track from `data/audio/music/` by ID. Omit the ID to stop playback. An unknown ID returns `false`. |

Call `advance` for each simulation tick, then call `present` once on the retained canvas.
For a host that needs a full pixel buffer, `tick` performs the simulation step itself.
The input mask uses bits 0–7 for A, B, Select, Start, Right, Left, Up, and Down.

## Build the CLI for WeChat and Xiaohongshu

The [desktop editor](https://github.com/liuyanghejerry/dotzuki/releases/latest) includes
both players. A CLI installed from crates.io can use the same files from the matching editor.
On macOS, the resource directory is `Dotzuki Editor.app/Contents/Resources/`. On Windows,
it is the `resources/` directory in the editor installation.

To build the players locally, check out the engine tag matching your CLI version.
Install the CLI from that checkout's `workspace/` directory.
Keep the checkout on disk so the CLI can build the players on the first export.

```bash
cargo install --locked --path crates/dotzuki-cli
```

## Export a WeChat Mini Game

Choose **Play > Export WeChat Mini Game** in the desktop editor.
With the [CLI built from source](#build-the-cli-for-wechat-and-xiaohongshu),
install the Rust target once and run the export from your game directory.

```bash
rustup target add wasm32-wasip1
dotzuki export --wechat-game .
```

1. Import `dist/wechat-game` in WeChat DevTools. Select the directory containing
   `project.config.json`. The default tourist AppID supports local development.
2. Tap the dialogue box or **A** to advance. Drag the stick to walk or tap a destination
   with one finger. The right thumb can hold **A** or **B** while moving and slide into the
   center of the other button to switch. On clients with Web Audio, the first touch enables sound.
   Reach a stable point, switch away, then reopen the game to check the saved position and progress.
3. For device preview, export again with `--appid <your-mini-game-appid>` and use
   **Preview** in DevTools. You can use a [WeChat Mini Game test account](https://developers.weixin.qq.com/miniprogram/dev/devtools/sandbox.html).
   Re-exporting into the same directory preserves the AppID and DevTools settings.
   On clients with Web Audio, switch away and return to check that playback resumes.
   Clients without Web Audio run the game silently.

On a HarmonyOS phone running WeChat, the tutorial accepted touch input for dialogue, movement,
and battle. Reopening the game restored the saved tile and victory flag. Audio resumed after
returning from the background. [Device test results](https://github.com/liuyanghejerry/dotzuki/pull/136)

For the crates.io CLI, pass `--wechat-runtime` with the path to
`mobile/wechat-game/dotzuki_runner_mobile.wasm` in the editor's resource directory.
The generated game ships its assets in a local code subpackage.
See the [CLI reference](../reference/cli.md#dotzuki-export---wechat-game-dir) for size limits.

## Export a Xiaohongshu Mini Tool

Choose **Play > Export Xiaohongshu Mini Tool** in the desktop editor to build an
[offline Mini Tool](../reference/glossary.md#xiaohongshu-mini-tool). The editor supplies the player.
With the [CLI built from source](#build-the-cli-for-wechat-and-xiaohongshu), install Node.js
and npm, then run the following from the game directory.
The first export downloads the pinned build tools and prepares a reusable JavaScript player.

```bash
rustup target add wasm32-wasip1
dotzuki export --xiaohongshu .
```

1. Find the upload package at `dist/xiaohongshu/game.zip`. Its root contains `index.html`.
2. To preview locally with Xiaohongshu's `redapp` CLI, extract the ZIP into an empty directory.
   Run `redapp dev --dir <extracted-directory>` and open the local preview URL.
3. Tap the dialogue box or **A** to continue. Move with the stick or tap a map tile.
   With Mini Tool Storage available, close and reopen the game at a stable point to resume
   the saved position.

In the official `redapp dev` simulator, the tutorial accepted touch input for dialogue and
battle. Restarting the Mini Tool restored the saved tile and victory flag.
[Simulator test results](https://github.com/liuyanghejerry/dotzuki/pull/139)

For the crates.io CLI, pass `--xiaohongshu-runtime` with the path to `mobile/xiaohongshu/`
in the editor's resource directory. For package limits, see the
[CLI reference](../reference/cli.md#dotzuki-export---xiaohongshu-dir).

## Export for native desktops or mobile

```bash
dotzuki export --native . --out dist/native
dist/native/game --headless --frames 120 --screenshot native.png
```

The CLI prints the executable path. With `.` as the project argument, it writes `game`
(`game.exe` on Windows). A named directory such as `my-game` produces `my-game`.
Distribute the executable together with `game.dzpk`. The player opens the adjacent pack and
writes saves next to it, so choose a writable installation directory. It can also load the
legacy `game.bundle.json` format.

Build on each desktop OS you ship for. A source checkout can build its host player with Cargo.
For a standalone CLI, pass a matching executable with `--player-bin`. **Play > Export Native**
in the desktop editor uses the bundled player. For mobile exports, follow the
[Android](export-android.md) or [HarmonyOS](export-harmonyos.md) guide for the target runtime.

## Upgrade an existing game

1. Back up `.dotzuki-save.json` and run `dotzuki check .` with the current toolchain.
2. Upgrade the CLI or editor. Check the project again, load the save, and play a scene and a
   battle. The runner accepts save formats 1–3. It rejects a newer format.
3. Re-export each target with the matching player or runtime to ship updated compiled assets.

For Rust games, update the `dotzuki-*` dependency versions or git tags together in
`Cargo.toml`, then run `cargo update` and `cargo build` in your game repository.
Consult the [migration guide](../release-notes/migration/v0.13.0.md) when upgrading a
custom runner or adopting a new export target.
