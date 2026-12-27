# Architecture Overview

> - **Audience**: rust developers, engine contributors
> - **Type**: explanation
> - **Status**: active
> - **Last verified**: v0.13.0

How the engine crates, the runner, the CLI and the editor fit together, and
how a zero-Rust project flows from DSL files to a running game.

This page replaces the legacy `archive/developer-guide-legacy.md` as the
current-architecture walkthrough.

## Layering

```
game project (zero-Rust)          editor (Vue/Vite + Play via WASM runner)
  manifest + data/ + gfx/ + assets/        │
        │                                  │
        ▼                                  ▼
 dotzuki-runner ◄───────────── dotzuki-runner-web (WASM)
        │  loads manifest/DSL/maps/collision/tilesets
        ▼
 dotzuki-engine ── dotzuki-rules ── dotzuki-engine-dsl ── dotzuki-engine-script
        │            (RON → stacks)  (.scene/.gui/.theme/.style)  (Boa JS)
        ├── dotzuki-engine-tiled (Tiled .tmx → engine types)
        ├── dotzuki-renderer (GB-style tiles/text, CJK fonts) + dotzuki-ui (Painter trait)
        ├── dotzuki-audio (GB-APU emulation + sequencer + fade/volume manager + device output)
        └── dotzuki-app (window/loop) / dotzuki-tui (terminal) / dotzuki-web
```

- Games are **zero-Rust**: the engine never probes a game's data directory.
  Rust games embed compiled artifacts via `compiler::compile_dirs` /
  `loader::register_compiled`; the runner loads zero-Rust projects.
- Game repositories consume the engine as crates.io deps or tag-pinned git
  deps (see the repo `README.md`).

## Dual-kernel model

Two runtime kernels coexist in the workspace on one shared foundation:

- **`dotzuki-engine` (compile-time Rust SDK)** — serves standalone Rust games
  and bare-metal `no_std` targets (such as GBA) through
  [`GameData`](../reference/glossary.md#engine) generic associated types,
  static identifiers, and zero platform I/O.
- **`dotzuki-runner` (dynamic zero-Rust runtime)** — boots
  [zero-Rust projects](../reference/glossary.md#project--authoring) from a
  [manifest](../reference/glossary.md#project--authoring), JSON
  [data tables](../reference/glossary.md#project--authoring), and `.dzpk`
  packs across desktop, web, mobile, and mini-program shells without
  compile-time game enums.

Both kernels share the mechanism crates rather than duplicating domain rules:
the battle [effect stack](../reference/glossary.md#engine)
(`dotzuki_engine::battle::stack`), [`rules.ron`](../reference/glossary.md#engine)
compilation (`dotzuki-rules`), the
[Game DSL](../reference/glossary.md#project--authoring) compiler and native
AST interpreter (`dotzuki-engine-dsl`), overworld actor and navigation
primitives, rendering (`dotzuki-renderer`, `dotzuki-ui`), and audio
(`dotzuki-audio`).

## From DSL to a running game

`.scene` / `.gui` / `.theme` / `.style` files compile through
`dotzuki-engine-dsl`:

- The zero-Rust runner executes eligible `.scene` files with the native AST interpreter.
  When a scene needs JavaScript, for example in a raw `@run` block, Boa executes the
  generated script for the whole scene. See the [scene reference](../reference/dsl/scene.md).
- `.gui` → JSON the renderer layout engine consumes.
- `.theme` / `.style` → JSON token/stylesheet files (see
  [the theme & style reference](../reference/dsl/theme-style.md)).

`dotzuki check` compiles project DSL in memory. `dotzuki run` loads the project directory.
Exports also retain the source files and, for valid projects with DSL files, package
[compiled scene assets](../reference/glossary.md#compiled-scene-assets) in `game.dzpk`.

## Battle = effect stack

Live battle turns run through `dotzuki_engine::battle::stack::StackDriver`:
events, effects and handlers form a stack, and `dotzuki-rules` compiles
declarative `rules.ron` into those runtime stacks. The model and its RNG
determinism rationale live in [the effect stack page](effect-stack.md);
the [battle rules guide](../how-to/battles.md) covers authoring.

## Provider pattern

Game data reaches the engine through the `GameData` trait. All identifier
types (Map, Item, Species, ...) are generic associated types on that trait, so
the engine crates contain no concrete game data and no platform calls
(no I/O, GPU or windowing in `dotzuki-engine`).

## Concern map

| Concern | Crate | Doc page |
|---|---|---|
| Battle stack + core types | `dotzuki-engine` | [effect stack](effect-stack.md) |
| Battle rules authoring | `dotzuki-rules` | [battle rules](../reference/battle-rules.md) |
| Tiled map import | `dotzuki-engine-tiled` | [maps guide](../how-to/maps.md) |
| Scripting | `dotzuki-engine-script` | [i18n guide](../how-to/i18n.md) |
| DSL compile | `dotzuki-engine-dsl` | [codegen contract](../reference/dsl/codegen.md) |
| Rendering | `dotzuki-renderer` / `dotzuki-ui` | [GUI reference](../reference/dsl/gui.md) |
| Audio | `dotzuki-audio` | [audio guide](../how-to/audio.md) |
| Zero-Rust runtime | `dotzuki-runner` | [project manifest](../reference/project-manifest.md) |
| CLI | `dotzuki-cli` | [CLI reference](../reference/cli.md) |
| Editor | `tools/dotzuki-editor` | [editor README](https://github.com/liuyanghejerry/dotzuki/blob/master/workspace/tools/dotzuki-editor/README.md) |

## Related pages

- [GameData provider design](game-data.md)
- [Save compatibility](save-compatibility.md)
- [Glossary](../reference/glossary.md)
