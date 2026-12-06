# dotzuki CLI Reference

> - **Audience**: game authors, CI
> - **Type**: reference
> - **Status**: active
> - **Last verified**: v0.13.0

Every `dotzuki` subcommand, flag and exit code for scaffolding, validating,
running and exporting zero-Rust game projects.

The `dotzuki` binary (`crates/dotzuki-cli`) scaffolds, validates and runs
**zero-Rust game projects** — plain directories of DSL, data and assets plus a
`.dotzuki-editor.json` manifest (see [the project manifest](project-manifest.md)).

Build it from the workspace root:

```bash
cd workspace
cargo build --release --bin dotzuki
```

The binary is `target/release/dotzuki`. All commands take a project path; the
manifest, not the CLI, defines the project layout.

## Subcommands

| Command | Purpose |
|---|---|
| `dotzuki new <name>` | Scaffold a new game project (layout identical to the editor's empty template) |
| `dotzuki check <dir>` | Compile every DSL file in the project and report diagnostics; exit 1 on errors. Also validates the `battle` section when present |
| `dotzuki run <dir>` | Boot the project and play it in a window (or headless for CI/screenshots) |
| `dotzuki export --web <dir>` | Export the project as a static web site (player page + game pack + WASM runner) |
| `dotzuki export --wechat-game <dir>` | Export a WeChat DevTools Mini Game project with a touch player |
| `dotzuki export --xiaohongshu <dir>` | Write an offline [Xiaohongshu Mini Tool](./glossary.md#xiaohongshu-mini-tool) ZIP |
| `dotzuki export --native <dir>` | Export the project as a native app directory (dotzuki-player binary + game pack) |
| `dotzuki export --android <dir>` | Export an Android Studio project (mobile runtime + game pack) |
| `dotzuki export --harmony <dir>` | Export a HarmonyOS DevEco Studio project (mobile runtime + game pack) |
| `dotzuki export --ios <dir>` | Export an iOS Xcode / XcodeGen project (Swift + Metal + mobile runtime + game pack) |
| `dotzuki import-midi <input>` | Convert a Standard MIDI (`.mid`) file into a [GB-APU](./glossary.md) [`TrackDef`](./glossary.md) JSON track |

## `dotzuki new <name>`

Scaffolds a new project. `name` must be a slug: `[a-z0-9][a-z0-9-]*`.

| Flag | Default | Meaning |
|---|---|---|
| `--dir <parent>` | current directory | Parent directory the new project is created in |
| `--title <name>` | the slug | Display name stored in the manifest root `name` field |
| `--template <name>` | `empty` | Project template: `empty` (the editor's empty layout) or `your-first-game` (the tutorial project from [the tutorial](../tutorials/your-first-game.md), embedded in the CLI) |

Generated layout: `.dotzuki-editor.json` + `data/` (maps, tiles,
stories/characters/quests/arcs), `gfx/`, `assets/scenes/main.scene`, README —
the seven editor activities (maps / scripts / play / data / story / assets /
tiles). `--template your-first-game` writes the full tutorial project
instead — town, clearing, scripted battle, random encounters and save —
with the project name substituted into its manifest.

```bash
dotzuki new my-game --dir ~/projects --title "My Game"
dotzuki new my-game --dir ~/projects --template your-first-game
cd ~/projects/my-game
```

## `dotzuki check <dir>`

Compiles all discovered DSL files (`.scene` / `.gui` / `.theme` / `.style`) in
memory and reports diagnostics; exits non-zero if any file fails. When the
manifest has a `battle` section it additionally validates:

- referenced table ids exist in the `data` activities;
- `stats` / `skills` / `items` / `encounters` field names exist in the table
  schemas;
- the `rules` file parses and passes `validate_ruleset` (unknown events, ops,
  stats, types and resources are load-time errors).

```bash
dotzuki check .
```

## `dotzuki run <dir>`

Boots the project. Defaults to a windowed 320×240 (scalable) game loop.

| Flag | Default | Meaning |
|---|---|---|
| `--map <id>` | manifest `game.entryMap` | Map to spawn on (overrides the manifest) |
| `--lang <en\|zh>` | `en` | UI / script language (`@t` bilingual text selects on this) |
| `--headless` | off | Run without a window — for smoke tests and screenshots |
| `--frames <n>` | `120` | Headless: number of frames to simulate |
| `--screenshot <file.png>` | — | Headless: dump the final frame to a PNG |
| `--save` | off | Headless: also write the save file (windowed runs always save) |
| `--save-file <path>` | `<project>/.dotzuki-save.json` | Save file location |
| `--fresh` | off | Ignore an existing save file and start from scratch |
| `--watch` | off | Hot-reload scenes and the current map on file change. **Windowed only** — ignored with `--headless` |
| `--scale <n>` | `3` | Window scale factor |

Examples:

```bash
# Play a project
dotzuki run .

# CI smoke test: boot 60 frames headless, no window, no save
dotzuki run . --headless --frames 60

# Headless screenshot for previews
dotzuki run . --headless --map TownSquare --screenshot shot.png

# Iterate with hot reload
dotzuki run . --watch
```

## `dotzuki export --web <dir>`

Packs the project into a **static web site** that plays in any modern browser
— the same `WasmRunner` (dotzuki-runner-web) boot path as the editor's Play
activity, so an exported game plays identically to the in-editor playtest.

| Flag | Default | Meaning |
|---|---|---|
| `--out <dir>` | `<project>/dist/web` | Output directory (`dist` is excluded from packs, so re-exporting never packs a previous export) |
| `--runner-pkg <dir>` | workspace pkg | Use this prebuilt dotzuki-runner-web wasm package directory (no wasm-pack needed) |
| `--rebuild-runner` | off | Rebuild the runner wasm package with wasm-pack even when a prebuilt one exists |
| `--save-key <key>` | `dotzuki-save:<title>` | localStorage key the player page persists saves under — hosts embedding the export (e.g. dotzuki-cloud) pin their own key so existing players keep their saves |
| `--lang <en\|zh>` | `en` | Player page UI language (loading/status/hint strings) |
| `--force` | off | Export even when validation reports diagnostics |

The export first runs the same diagnostics as `dotzuki check`; any diagnostic
aborts the export unless `--force` is given. The output directory contains:

```
dist/web/
├── index.html                      # player page: canvas, keyboard, WebAudio, localStorage saves
├── game.dzpk                       # binary game pack: header + JSON index + raw file bytes
└── wasm/
    ├── dotzuki_runner_web.js       # wasm-pack glue
    └── dotzuki_runner_web_bg.wasm  # the runner itself
```

`game.dzpk` is the binary pack every export target ships (`dotzuki-runner`'s
`pack` module defines it): a 12-byte header (magic `DZPK`, `u32` format
version, `u32` index length), a JSON index
`{ dotzuki: {tool, version, exportedAt}, files: { <path>: {offset, size} } }`,
then every file's raw bytes concatenated. Raw bytes avoid base64's ~33% size
inflation and its boot-time decode — worthwhile once a project ships real
tilesets and audio. (Exports from older CLIs shipped a base64
`game.bundle.json` instead; current players still boot it.)

When the CLI includes [compiled scene assets](./glossary.md#compiled-scene-assets)
in a pack, it sets the optional `compiled_scenes` index field to `1`.
The pack retains the original sources and stores the compile report, routes and
native function offsets under `.dotzuki/compiled-scenes/`. The player inflates
a native scene on first use and decodes each requested function once. Scenes
containing `@run` execute their generated JavaScript in Boa. Players reading
a pack with no compatible artifact version compile the bundled sources.
When the CLI exports a project with DSL errors using `--force`, the player
reports those errors at startup.

The CLI collects project inputs with the editor's play-bundle rules. It skips
`node_modules`, `.git`, `target`, `dist`, hidden files and directories, and
`*.bak`. It includes `.dotzuki-editor.json`. The 16 MiB per-file and 64 MiB
total limits apply to the collected inputs. Generated scene artifacts add to
the pack size. The `dotzuki.version` field identifies the exporting CLI.

The runner wasm package is resolved in this order: `--runner-pkg` → the
prebuilt `workspace/crates/dotzuki-runner-web/pkg` → build it with
`wasm-pack build --target web --release --features modern-audio`. The last two
require a dotzuki source checkout; a `cargo install`ed CLI outside the repo
must pass `--runner-pkg`.

```bash
dotzuki export --web . --out dist/web
python3 -m http.server --directory dist/web   # play at http://localhost:8000
```

## `dotzuki export --wechat-game <dir>`

The output directory contains `project.config.json`. Its `minigame/` directory holds a
portrait player and a `content/` subpackage with the Brotli-compressed runner and
the game pack (`game.bin`).
The player supports dialogue, battles, touch controls, and local saves. Clients with
Web Audio play stereo sound.

| Flag | Default | Meaning |
|---|---|---|
| `--out <dir>` | `<project>/dist/wechat-game` | Directory to import in WeChat DevTools |
| `--appid <id>` | Existing AppID or `touristappid` | Set the Mini Game AppID in the DevTools project |
| `--wechat-runtime <file>` | `DOTZUKI_WECHAT_RUNTIME` or source build | Uncompressed `dotzuki_runner_mobile.wasm` built for `wasm32-wasip1` |
| `--lang en\|zh` | WeChat language | Set the starting language for a new game |
| `--save-key <key>` | `dotzuki-save:<project name>` | WeChat local storage key for this game's progress |
| `--force` | off | Export despite project validation diagnostics |

The CLI in a source checkout builds the runtime using Cargo. Install the target with
`rustup target add wasm32-wasip1`. A standalone CLI can use the matching runtime from
a source build or an editor installation. The exporter checks the generated main
package against 4 MiB and the main package plus subpackages against 30 MiB.
See the [publishing guide](../how-to/publishing.md#export-a-wechat-mini-game) and
[WeChat subpackage limits](https://developers.weixin.qq.com/minigame/dev/guide/base-ability/subPackage/useSubPackage.html).

## `dotzuki export --xiaohongshu <dir>`

Writes `game.zip` with a root `index.html`, a classic JavaScript player, and local PNG files
that carry the project's game pack and the player's initial data. The game uses Canvas 2D
and enables audio on the first touch when the client provides Web Audio.

| Flag | Default | Meaning |
|---|---|---|
| `--out <dir>` | `<project>/dist/xiaohongshu` | Directory for `game.zip` |
| `--xiaohongshu-runtime <dir>` | `DOTZUKI_XIAOHONGSHU_RUNTIME` or source build | Prebuilt `player.js` and `memory.bin` from the same player build |
| `--save-key <key>` | `dotzuki-save:<project name>` | Mini Tool Storage key |
| `--lang en\|zh` | Client language (Chinese or English) | Starting language |
| `--force` | off | Export despite project validation diagnostics |

A source build uses Rust's `wasm32-wasip1` target, Node.js, and npm. The build translates the
mobile player to JavaScript and caches it for later exports. With a standalone CLI, supply
the two prebuilt files from the desktop editor's `Resources/mobile/xiaohongshu` directory.
The exporter checks the 15 MiB script, 30 MiB expanded package, and 10 MiB ZIP limits
before replacing an existing ZIP.

Saves use Mini Tool Storage on clients 9.46.0 and later. When storage is unavailable or
the initial read fails, the player displays a notice and allows play for the session.
See the [publishing guide](../how-to/publishing.md#export-a-xiaohongshu-mini-tool) and
[Xiaohongshu's container documentation](https://miniapp-sandbox.xiaohongshu.com/minitool/doc).

## `dotzuki export --native <dir>`

Packs the project into a **native app directory**: the game-agnostic
`dotzuki-player` binary (the bin target of `dotzuki-runner`) plus the same
`game.dzpk` pack the web export writes. The player boots the pack next to
its executable through the same `RunnerGame` + window loop as `dotzuki run`,
and writes its save next to the pack as `.dotzuki-save.json`.

| Flag | Default | Meaning |
|---|---|---|
| `--out <dir>` | `<project>/dist/native` | Output directory (`dist` is excluded from packs, so re-exporting never packs a previous export) |
| `--player-bin <path>` | cargo build | Use this prebuilt `dotzuki-player` binary instead of building it |
| `--force` | off | Export even when validation reports diagnostics |

The diagnostic gate and pack rules match `--web`. When the project argument is `.`,
the executable is named `game` (`game.exe` on Windows). A directory argument such as
`my-game` gives the executable that name. The CLI prints the path after export.

```
dist/native/
├── game[.exe]                 # player exported from the current directory (.)
└── game.dzpk                  # binary game pack (same file the web export writes)
```

The player binary is resolved in this order: `--player-bin` →
`cargo build --release -p dotzuki-runner --bin dotzuki-player` in the source
workspace (incremental, so repeat exports are cheap). The build requires a
dotzuki source checkout; a `cargo install`ed CLI outside the repo must pass
`--player-bin`. The build targets the **host platform only** — to ship other
OSes, run the export on that OS (or on a per-OS CI runner).

```bash
dotzuki export --native . --out dist/native
dist/native/game               # game.exe on Windows
```

The shipped binary also accepts an optional pack path argument (a `.dzpk`
pack, or a legacy `game.bundle.json` from an older export) plus
`--lang en|zh`, `--scale <n>`, `--fresh`, and `--headless` (with `--frames` /
`--screenshot`) for CI smoke tests of the exported artifact:

```bash
dist/native/game --headless --frames 120 --screenshot boot.png
```

## `dotzuki export --android <dir>`

Packs the project into an Android Studio application. The app uses
`dotzuki-runner-mobile` through ABI version 1 and supports arm64 Android 8.0
(API 26) and later.

| Flag | Default | Meaning |
|---|---|---|
| `--out <dir>` | `<project>/dist/android` | Android Studio project output directory |
| `--mobile-lib <path>` | workspace target or `DOTZUKI_ANDROID_MOBILE_LIB` | Prebuilt arm64 Android `libdotzuki_runner_mobile.a` |
| `--force` | off | Export even when validation reports diagnostics |

The output includes a Kotlin activity and controls, `Choreographer` frame
timing, `SurfaceView` RGBA presentation, `AudioTrack` output,
`SharedPreferences` save storage, the JNI bridge, C ABI header, static library,
and `game.dzpk`. See the [Android export guide](../how-to/export-android.md).

## `dotzuki export --harmony <dir>`

Packs the project into a HarmonyOS DevEco Studio application. The application
uses `dotzuki-runner-mobile` through ABI version 1 and ships the same
`game.dzpk` as the other export targets.

| Flag | Default | Meaning |
|---|---|---|
| `--out <dir>` | `<project>/dist/harmony` | DevEco Studio project output directory |
| `--mobile-lib <path>` | workspace target or `DOTZUKI_HARMONY_MOBILE_LIB` | Prebuilt arm64 HarmonyOS `libdotzuki_runner_mobile.a` |
| `--force` | off | Export even when validation reports diagnostics |

The exporter does not invoke the HarmonyOS Rust toolchain. Build the static
library first, then pass its path:

```bash
dotzuki export --harmony . \
  --mobile-lib target/aarch64-unknown-linux-ohos/release/libdotzuki_runner_mobile.a
```

The output includes ArkTS lifecycle and controls, an XComponent GLES3
renderer, OHAudio output, Preferences save storage, the C ABI header, the
static library, and `game.dzpk`. See the
[HarmonyOS export guide](../how-to/export-harmonyos.md).

## `dotzuki export --ios <dir>`

Packs the project into an iOS XcodeGen application backed by
`dotzuki-runner-mobile` (SwiftUI + Metal + `AVAudioEngine`).

| Flag | Default | Meaning |
|---|---|---|
| `--out <dir>` | `<project>/dist/ios` | Xcode project output directory |
| `--mobile-lib <path>` | workspace target or `DOTZUKI_IOS_MOBILE_LIB` | Prebuilt iOS `libdotzuki_runner_mobile.a` |
| `--force` | off | Export even when validation reports diagnostics |

```bash
dotzuki export --ios . \
  --mobile-lib target/aarch64-apple-ios/release/libdotzuki_runner_mobile.a
```

The output includes `project.yml`, `Sources/DotzukiApp.swift`,
`Sources/DotzukiBridge.h`, `Sources/Info.plist`,
`Include/dotzuki_runner_mobile.h`, `Resources/project.pack`, `README.md`, and
(when provided or detected) `Libs/libdotzuki_runner_mobile.a`. See the
[iOS export guide](../how-to/export-ios.md).

## `dotzuki import-midi <input>`

Converts a Standard MIDI File (`.mid`, Type 0 or Type 1) into a dotzuki
`TrackDef` JSON file ready for `<dataRoot>/audio/`.

| Flag | Default | Meaning |
|---|---|---|
| `--out <file>` | `<input>.json` | Output `TrackDef` JSON path |
| `--id <id>` | file stem | Track id referenced by `playMusic` / `playSound` |
| `--name <name>` | file stem | Human-readable track display name |

```bash
dotzuki import-midi town.mid --out data/audio/music/town.json --id town
```

## Exit codes

- `dotzuki export --xiaohongshu` returns `0` after writing the ZIP and `1` on an export error.
- `dotzuki export --wechat-game` returns `0` after writing the project and `1` for a validation, runtime, size or output error.
- `dotzuki check`: `0` = all DSL compiles (and battle section validates); `1` = diagnostics found.
- `dotzuki run`: `0` = clean exit.
- `dotzuki export --web`: `0` = site written; `1` = validation failed
  (without `--force`), project over the pack caps, or no runner wasm package
  available.
- `dotzuki export --native`: `0` = app directory written; `1` = validation
  failed (without `--force`), project over the pack caps, or no player binary
  available.
- `dotzuki export --android`: `0` = Android Studio project written; `1` =
  validation failed, project over the pack caps, or no Android runtime library
  available.
- `dotzuki export --harmony`: `0` = DevEco Studio project written; `1` =
  validation failed, project over the pack caps, or no mobile runtime library
  available.
- `dotzuki export --ios`: `0` = Xcode project written; `1` = validation failed
  (without `--force`), project over the pack caps, or an I/O error.
- `dotzuki import-midi`: `0` = `TrackDef` JSON written; `1` = invalid MIDI
  input or an I/O error.

## Notes

- Save files are versioned (`.dotzuki-save.json`); `--fresh` starts over without
  touching the file.
- Headless runs simulate the full frame loop including scene / battle
  dispatch, so `--screenshot` output reflects real rendered state.
- The editor's Play activity uses the same runner via WASM
  (`dotzuki-runner-web`), not this CLI.
