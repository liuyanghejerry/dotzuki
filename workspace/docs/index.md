# dotzuki Engine — Documentation Index

This directory is the **entry point for dotzuki's developer documentation**. The
engine is game-agnostic and consumed by game repositories as Cargo git
dependencies; most game authors never touch Rust. Pick your path below.

Chinese translations (`-zh-CN` siblings) are listed in `SUMMARY.md` under
the 「中文（zh-CN）」 group; the English source is authoritative (doc-standard
§6).

## Reader guide

| You are… | Start here |
|---|---|
| Game author, zero Rust, want to build a game **without code** | [`tutorials/quickstart.md`](./tutorials/quickstart.md) — the 5-minute CLI path (`dotzuki new` → edit `.scene` → `dotzuki run`). Then [`reference/project-manifest.md`](./reference/project-manifest.md) for the full manifest/contract. |
| Game author using the **dotzuki-editor** (Vue-based editor) | [`tutorials/editor-first-game.md`](./tutorials/editor-first-game.md) and [`../tools/dotzuki-editor/README.md`](../tools/dotzuki-editor/README.md) |
| Authoring **battle rules** (effect-stack, `rules.ron`) | [`how-to/battles.md`](./how-to/battles.md) for authoring; [`reference/battle-rules.md`](./reference/battle-rules.md) for the rule formats; [`explanation/effect-stack.md`](./explanation/effect-stack.md) for the model |
| Authoring **DSL** (`.scene` / `.gui` / `.theme` / `.style`) | [`reference/dsl/scene.md`](./reference/dsl/scene.md), [`reference/dsl/gui.md`](./reference/dsl/gui.md), [`reference/dsl/theme-style.md`](./reference/dsl/theme-style.md), [`reference/dsl/codegen.md`](./reference/dsl/codegen.md) |
| Authoring **maps** (Tiled `.tmx` + tilesets + entities) | [`how-to/maps.md`](./how-to/maps.md); the map entity sidecar `objects.json` is documented there |
| Authoring **audio** (`data/audio/*.json` tracks) | [`how-to/audio.md`](./how-to/audio.md) for the format, [`reference/audio-commands.md`](./reference/audio-commands.md) for the 22 commands |
| Writing **bilingual text** | [`how-to/i18n.md`](./how-to/i18n.md) — `game.lang()` / `game.t()` / `@t` |
| Running / automating projects from the terminal | [`reference/cli.md`](./reference/cli.md) — `dotzuki new` / `check` / `run` and every flag |
| Taking a game to WeChat or Xiaohongshu | [Export a WeChat Mini Game](./how-to/publishing.md#export-a-wechat-mini-game) for WeChat DevTools or [export a Xiaohongshu Mini Tool](./how-to/publishing.md#export-a-xiaohongshu-mini-tool) as an offline ZIP |
| Shipping / deploying / upgrading | [`how-to/publishing.md`](./how-to/publishing.md) — project delivery, headless CI, WASM web play, engine upgrades, save compatibility |
| **Rust developer** extending the engine | [`explanation/architecture.md`](./explanation/architecture.md) for the current architecture, [`reference/rustdoc.md`](./reference/rustdoc.md) for the crate map + docs.rs links, [`explanation/game-data.md`](./explanation/game-data.md) for the `GameData` trait; engine systems (shops, link play, debug server, audio runtime, resource manager, game shell) have their own pages under `reference/` |
| Looking up a term | [`reference/glossary.md`](./reference/glossary.md) — the authoritative term list |

## Tutorials

| Document | Covers |
|---|---|
| [`tutorials/quickstart.md`](./tutorials/quickstart.md) | 5-minute zero-code tour: `dotzuki new` → edit `.scene` → `check` → `run` |
| [`tutorials/your-first-game.md`](./tutorials/your-first-game.md) | Build the `examples/your-first-game/` project step by step: town, scripted battle, random encounters, save |
| [`tutorials/editor-first-game.md`](./tutorials/editor-first-game.md) | 15-minute guided tour of the dotzuki-editor, from an empty machine to a playable project with a battle |

## How-to guides

| Document | Covers |
|---|---|
| [`how-to/maps.md`](./how-to/maps.md) | Tiled `.tmx` (JSON) maps, tilesets, elevation, entities and the `objects.json` sidecar |
| [`how-to/map-components.md`](./how-to/map-components.md) | Linked buildings, source updates, imported atlas preservation, and cardinal/blob auto-tiles |
| [`how-to/native-map-art.md`](./how-to/native-map-art.md) | Native-resolution scenery, logical coordinates, collision overlays, and source pixel editing |
| [`how-to/scenes.md`](./how-to/scenes.md) | Authoring `.scene` stories: NPC dialogue, map-entry cutscenes, choices, flags, scene battles |
| [`how-to/ui.md`](./how-to/ui.md) | Authoring `.gui` layouts: the 20×18 grid, panels/text, template bindings, `@t` labels, custom components |
| [`how-to/battles.md`](./how-to/battles.md) | Authoring `rules.ron`: the minimon tutorial, type effectiveness, resources & move costs, cookbook, determinism |
| [`how-to/themes.md`](./how-to/themes.md) | Declaring `.theme` / `.style` files and applying them to UI |
| [`how-to/audio.md`](./how-to/audio.md) | `TrackDef` JSON tracks, channels, scene playback, authoring notes |
| [`how-to/assets.md`](./how-to/assets.md) | Asset pipeline: tilesets, the shared tile library, 2bpp conversion, fonts |
| [`how-to/i18n.md`](./how-to/i18n.md) | Bilingual text: the `game` i18n API and `@t` syntax |
| [`how-to/publishing.md`](./how-to/publishing.md) | Project delivery, headless smoke tests, web and native exports, WeChat Mini Games, Xiaohongshu Mini Tools, and engine upgrades |
| [`how-to/export-android.md`](./how-to/export-android.md) | Building the mobile runtime and exporting an Android Studio project |
| [`how-to/export-harmonyos.md`](./how-to/export-harmonyos.md) | Building the mobile runtime and exporting a DevEco Studio project |
| [`how-to/export-ios.md`](./how-to/export-ios.md) | Building the mobile runtime and exporting an Xcode project for iOS |

## Reference

| Document | Covers |
|---|---|
| [`reference/project-manifest.md`](./reference/project-manifest.md) | Zero-Rust project manifest (`.dotzuki-editor.json`), directory layout, `dotzuki run`/`check` behavior contract, editor playtest |
| [`reference/battle-rules.md`](./reference/battle-rules.md) | The `battle` manifest section, `rules.ron` hooks, validation contract |
| [`reference/data-tables/`](./reference/data-tables/combatants.md) | Record schemas: [combatants](./reference/data-tables/combatants.md), [encounters](./reference/data-tables/encounters.md), [skills](./reference/data-tables/skills.md), [items](./reference/data-tables/items.md), [levels](./reference/data-tables/levels.md) |
| [`reference/dsl/scene.md`](./reference/dsl/scene.md) | `.scene` syntax — verified against the parser/interpreter, every construct cited to its code location |
| [`reference/dsl/gui.md`](./reference/dsl/gui.md) | Implemented `.gui` / `ui {}` syntax, component schema v2, `@t` |
| [`reference/dsl/theme-style.md`](./reference/dsl/theme-style.md) | `@theme` / `@style` syntax and codegen output |
| [`reference/dsl/codegen.md`](./reference/dsl/codegen.md) | DSL → JS/JSON compilation contract, reconciled against the code |
| [`reference/dsl/runtime-loading.md`](./reference/dsl/runtime-loading.md) | Disk-backed scene providers with mtime hot reload (AST + JS paths) |
| [`reference/audio-commands.md`](./reference/audio-commands.md) | The 22 `AudioCommand` variants with fields |
| [`reference/audio-runtime.md`](./reference/audio-runtime.md) | The `AudioManager` runtime API (fades, volume, resume states) + the `cpal` / `web-audio` device-output layer |
| [`reference/shops.md`](./reference/shops.md) | The `items::mart` shop state machine: `MartState`, `MartBackend`, `MartDriver` |
| [`reference/overworld-presentation.md`](./reference/overworld-presentation.md) | Frame-counted overworld animation state machines (spin, rumble, tiles, fishing, dust, ship) |
| [`reference/link-play.md`](./reference/link-play.md) | The `NetworkTransport` seam, the JSON-line codec, TCP + BroadcastChannel transports, the session router |
| [`reference/debug-server.md`](./reference/debug-server.md) | The TCP JSON-line debug server: core commands, wire protocol, game-command extension |
| [`reference/resource-manager.md`](./reference/resource-manager.md) | PNG → 2bpp/1bpp/4bpp pipeline, `AssetRoot`, the `ResourceManager` cache, the embedded-asset seam |
| [`reference/game-shell.md`](./reference/game-shell.md) | The pixels+winit `game-shell` for a browser canvas or a native window |
| [`reference/cli.md`](./reference/cli.md) | Every `dotzuki` subcommand and flag, exit codes |
| [`reference/glossary.md`](./reference/glossary.md) | Canonical term definitions |
| [`reference/rustdoc.md`](./reference/rustdoc.md) | Crate map + docs.rs links for Rust developers |

## Explanation

| Document | Covers |
|---|---|
| [`explanation/architecture.md`](./explanation/architecture.md) | Current architecture: engine crates, runner, CLI, editor, and the DSL-to-game flow |
| [`explanation/mobile-architecture.md`](./explanation/mobile-architecture.md) | One C ABI with native iOS, Android, and HarmonyOS shells |
| [`explanation/effect-stack.md`](./explanation/effect-stack.md) | The battle effect-stack model, event/handler architecture, RNG determinism, honest limits |
| [`explanation/game-data.md`](./explanation/game-data.md) | The `GameData` provider trait and its generic associated types |
| [`explanation/save-compatibility.md`](./explanation/save-compatibility.md) | Save versioning and forward/backward compatibility rules |

## Release notes

- [Changelog](./release-notes/changelog.md) and [v0.16.0 migration guide](./release-notes/migration/v0.16.0.md).
  Earlier migration guides cover [v0.1.0](./release-notes/migration/v0.1.0.md),
  [v0.5.4](./release-notes/migration/v0.5.4.md),
  [v0.7.0](./release-notes/migration/v0.7.0.md),
  [v0.7.1](./release-notes/migration/v0.7.1.md),
  [v0.8.0](./release-notes/migration/v0.8.0.md),
  [v0.8.1](./release-notes/migration/v0.8.1.md),
  [v0.8.2](./release-notes/migration/v0.8.2.md),
  [v0.9.0](./release-notes/migration/v0.9.0.md),
  [v0.9.1](./release-notes/migration/v0.9.1.md),
  [v0.10.0](./release-notes/migration/v0.10.0.md),
  [v0.10.1](./release-notes/migration/v0.10.1.md),
  [v0.11.0](./release-notes/migration/v0.11.0.md),
  [v0.12.0](./release-notes/migration/v0.12.0.md),
  [v0.13.0](./release-notes/migration/v0.13.0.md),
  [v0.14.0](./release-notes/migration/v0.14.0.md), and
  [v0.15.0](./release-notes/migration/v0.15.0.md).

## Archive

Historical documents, kept for context. Their links are not maintained; read
the active pages above instead.

| Document | What it is |
|---|---|
| [`archive/developer-guide-legacy.md`](./archive/developer-guide-legacy.md) | Pre-split engine guide built around the legacy `Provider` API path; superseded by `explanation/architecture.md` |
| [`archive/full-dsl.md`](./archive/full-dsl.md) | Full-vision DSL overview with implemented/proposed status; superseded by `reference/dsl/*` |
| [`archive/dsl-unified-design.md`](./archive/dsl-unified-design.md) | Internal design doc from the DSL migration branches; reconciled into `reference/dsl/codegen.md` |
| [`archive/game-ui-dsl.md`](./archive/game-ui-dsl.md) | Legacy GUI DSL document mixing implemented syntax with proposals; the implemented surface lives in `reference/dsl/gui.md` |

## Documentation system

- [`doc-standard.md`](./doc-standard.md) — the writing & structure standard this
  site follows (four-layer model, meta headers, freshness states, language
  policy, style rules, example verification, code-sync workflow).
- [`doc-outline.md`](./doc-outline.md) — the target site outline and the
  migration map that produced this layout.
- Every page carries a meta header (`Audience` / `Type` / `Status` /
  `Last verified`); a Clausura AI gate (`.github/workflows/docs-review.yml`)
  reviews docs changes against `doc-standard.md` on every PR.

## Related documentation elsewhere in the repo

- [`/README.md`](../../README.md) — repo landing page: what the engine is, crate list, git-dependency usage, build
- [`/AGENTS.md`](../../AGENTS.md) — orientation for AI agents working on the engine
- [`tools/dotzuki-editor/README.md`](../tools/dotzuki-editor/README.md) — full editor guide; [`AI_AGENT_FRAMEWORK.md`](../tools/dotzuki-editor/docs/AI_AGENT_FRAMEWORK.md) — the editor's AI Story Designer framework
- [`tools/asset-converter/README.md`](../tools/asset-converter/README.md) — 2bpp → RGBA tileset + Tiled `.tsx` converter
- [`dotzuki-template/README.md`](../dotzuki-template/README.md) — cargo-generate Rust template (legacy `main.rs` path; the zero-Rust path is `dotzuki new` + project manifest)
