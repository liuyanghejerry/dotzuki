# Changelog

> - **Audience**: rust developers, game authors
> - **Type**: reference
> - **Status**: active
> - **Last verified**: v0.16.0

Engine version history. Version numbers follow the workspace version
(`workspace/Cargo.toml`, shared by every `dotzuki-*` crate); each release ships
with a migration guide under `migration/` (created per release).

## Format

- Each version lists **breaking changes** first (with a link to its migration
  guide), then notable additions and fixes.
- Doc bodies do not mention "since vX.Y" — this page is the single place for
  version history (doc-standard §10).

## v0.16.0

### Breaking Rust API changes

- **`dotzuki-runner`**: deletes `battle::hooks::PoolBaseline` and
  `battle::hooks::sync_from_mirror_delta`; use lossless 1:1 `u32`
  `sync_to_mirror` / `sync_from_mirror` instead. `dotzuki-runner` enables
  `dotzuki-engine/battle-u32` unconditionally (including `--no-default-features`).
- **Cargo feature unification note (`dotzuki-engine` / `dotzuki-rules`)**:
  both crates keep `BattleValue = u16` by default, so standalone GBA, `pokered`,
  and `wuxia` builds keep 16-bit structs and binary saves unchanged. Adding
  `dotzuki-runner` to the same Cargo build graph unifies `BattleValue` to
  `u32` across the graph; custom `BattleProvider` / `RuleBindings` impls built
  alongside `dotzuki-runner` should use `BattleValue` instead of hardcoded
  `u16`.

See the [migration guide](migration/v0.16.0.md) for update steps.

### Opt-in 32-bit battle values and rules macro parity

- Adds default-off `battle-u32` feature on `dotzuki-engine` (forwarded by
  `dotzuki-rules/battle-u32`) exporting `dotzuki_engine::battle::BattleValue`
  across `BattlerState`, `ResourcePool`, `DamageResult`, `EffectResult`,
  `BattleProvider::move_cost`, `TurnEvent`, `RelayVar::Damage`, `MoveContext`,
  and `dotzuki-rules` models/bindings. Resource IDs, durations, levels, and
  `party::monster` storage remain `u16`.
- Removes all `u16::MAX` battle clamps in `dotzuki-runner`, saturates
  `ron_moves` cost sums, clamps `sync_from_mirror` pools to `max_hp`/`max_mp`,
  widens `stage_multiplier` math to `u64`, and clamps `turn_order_rank` speed
  negation at `i32::MAX`.
- Fixes `ModifyDamage` composition: `Op::SetDamage` now also returns
  `Set(RelayVar::Damage(dmg))`, and `dotzuki-runner` restores unconditional
  `mv.damage = d` write-back so `SetDamage` and `ScaleRelay` compose in
  handler order.
- Updates `dotzuki-rules-macro` (`rules_ron!`) to parse `u32` fields, emit
  unsuffixed integer literals compatible with both `u16` and `u32`, add
  `#[serde(rename = "Cost")]` / `#[serde(rename = "TypeChartEntry")]` and
  `deny_unknown_fields`, default `SetDamage.of` to `Source`, and support
  `SetCounter`, `AddCounter`, `QueueTryBoost`, `CounterGE`, and `CounterEQ`.
- Expands CI to test default `u16`, `u16 + compile-time`, explicit
  `battle-u32` engine/rules/macro, and workspace `u32` modes separately.

## v0.15.0

### Breaking Rust API and WASM contract changes

- **`dotzuki-engine`**: `BattleCtx<'a, P>` adds public fields `host`, `observer`,
  and `pending_boosts`; construct it with `BattleCtx::new(...)` and the
  `with_host` / `with_observer` / `with_pending_boosts` builders. `EffectProvider`
  adds a defaulted `apply_queued_boost` method bounded by `Self: Sized`.
- **`dotzuki-rules`**: removes global `enable_trace`, `take_trace`,
  `queue_pending_boost`, and `drain_pending_boosts`; changes
  `RulesProvider::{compiled, bindings}` to return `Option<...>` with default
  implementations (`where Self: Sized`); aliases `PendingBoost` to
  `dotzuki_engine::battle::stack::QueuedBoost`; and enables unconditional
  `#![forbid(unsafe_code)]`.
- **`dotzuki-runner`**: removes `battle::hooks::install_compiled` (use
  `BattleRules::compile` + `HookState::new` + `Battle::with_hooks`); adds fields
  to `SpeciesData` and `HookState`; makes `GenericBindings` fields private
  (use `GenericBindings::from_compiled`).
- **`dotzuki-web`**: `parse_rules_ron` now returns a partial non-null `parsed`
  object with `unparsed_type_entries` / `unparsed_type_chart_entries` counts on
  schema errors when the top-level struct recovers (check `ok === true`, not
  `parsed !== null`). `update_type_chart_ron` rejects `den == 0` and values
  above `u32::MAX`.

See the [migration guide](migration/v0.15.0.md) for update steps.

### Architecture cleanup, SSOT, and editor tooling

- Removes `#![feature(prelude_import)]` from six core crates (`dotzuki-engine`,
  `dotzuki-rules`, `dotzuki-engine-dsl`, `dotzuki-engine-script`,
  `dotzuki-renderer`, `dotzuki-ui`) and expands bare-metal `thumbv4t-none-eabi`
  CI checks across five `no_std` crates (`dotzuki-rules` stays excluded while
  `ron 0.8.1` pulls `serde/std`).
- Drops `scoped-tls` from `dotzuki-runner` by routing rule hosts, trace sinks,
  and deferred `TryBoost` cascades through `BattleCtx`, and adds `HookScope::Direct`
  `TryBoost` cascade draining plus delta-based `u32` HP/MP write-back in the runner.
- Adds `CompiledRuleset::collect_handlers_for_record` for zero-`Box::leak` rule
  hook collection alongside `build_effects`.
- Consolidates RON chart patching (`dotzuki-rules::patch`), project scaffolding
  (`dotzuki-runner::scaffold`), VFS queries (`dotzuki-runner::project_query`),
  and UI panel palette resolution (`dotzuki-renderer::layout_engine::theme_tokens`
  + `dotzuki-web::preview_ui_theme_json`) into shared Rust/WASM sources of truth.
- Adds visual system `.gui` slot templates, a `.theme` palette editor with
  comment/string/escape-safe lexing, inline `.scene` `@theme` discovery and
  preview, `GET /api/gui/themes`, hardened `POST /api/project/game-theme`, and
  a Vite startup warning when `dotzuki-web/pkg-node` is missing.
- Splits monolithic modules (`compiler`, `parser`, `game/runtime`, `game/menu`,
  `battle`, `battle/runtime`, `sim`, `check`, `mcp`) into focused fragment
  manifests with updated DSL docs and `doc-standard` references.

## v0.14.0

### Breaking Rust API and mobile ABI changes

- `dotzuki_engine::battle::stack::Event` adds `OnMiss` and `HookScope` adds
  `Target`, `dotzuki_renderer::layout_engine::deserialize::parse_layout`
  validates built-in GUI element schemas by `type` tag during deserialization,
  and `dotzuki-web` gates project diagnostics behind the optional
  `project-tools` feature.
- Mobile ABI v1 adds `dotzuki_mobile_host_event`, `dotzuki_mobile_copy_host`,
  `dotzuki_mobile_copy_panel`, `dotzuki_mobile_panel_action`, and
  `dotzuki_mobile_touch_layout`; exported `.dzpk` packs use compiled scene index
  version 5 while keeping bundled sources.

See the [migration guide](migration/v0.14.0.md) for Rust consumer and mobile
shell updates.

### Mobile, theming, and zero-Rust studio

- [Responsive screens](../reference/dsl/gui.md#responsive-screens) add a
  window-space layer and gesture bindings to Web, Android, HarmonyOS, and iOS
  players, and the editor adds [**Device preview**](../how-to/publishing.md#preview-window-layouts)
  to **Play**.
- [Phone controls](../how-to/publishing.md#test-the-phone-controls) let players
  tap nearby NPCs, dialogue, story choices, pause menus, shops, and battle
  commands while avoiding reported [creases](../reference/glossary.md#foldable-displays)
  and unsafe edges.
- Global `.theme` palettes (`game.theme`) skin built-in runner widgets, and
  eight standard `.gui` files (`Title`, `DialogBox`, `ChoiceBox`, `PauseMenu`,
  `PartyMenu`, `BagMenu`, `ShopMenu`, `BattleHud`) override built-in visual
  layouts with retained-frame dirty tracking and `dotzuki run --watch` live
  reload (see [Themes & Styles](../how-to/themes.md) and [UI Layouts](../how-to/ui.md)).
- The zero-Rust runner adds overworld weather and ambient tints, dialogue
  portraits, animated tilemaps, multi-slot saves, a boot title screen,
  equipment slots, autonomous and line-of-sight NPCs, `OnMiss` battle hooks,
  and the `examples/vertical-slice` showcase project.
- `dotzuki check` runs over the shared `ProjectFiles` VFS across CLI and WASM,
  paired with `dotzuki simulate battle`, `dotzuki simulate playtest`,
  `dotzuki mcp`, and native map art layers.

## v0.13.0

Custom builds of `dotzuki-runner` and `dotzuki-runner-web` that disable default features
must enable `script-boa` to run scenes that require JavaScript.
See the [migration guide](migration/v0.13.0.md) for runner features and player resources.

- Export an offline [Xiaohongshu Mini Tool](../how-to/publishing.md#export-a-xiaohongshu-mini-tool)
  ZIP from the desktop editor or with `dotzuki export --xiaohongshu`.
- Export a project as a WeChat Mini Game from the desktop editor or with
  `dotzuki export --wechat-game`. See the [publishing guide](../how-to/publishing.md#export-a-wechat-mini-game).
- On iOS, Android, HarmonyOS, and WeChat Mini Game, the virtual stick follows the thumb,
  keeps movement active beyond the rim, and supports turns during an A/B hold.
  Slide into the other action button's center to switch without lifting.
- Custom web players can read dialogue and battle choices, select music, and walk to a map tile.
  The [homepage workshop](https://dotzuki.com/#playground) uses these controls to let visitors
  edit a village and play it in the browser.

## v0.12.0

### Breaking Rust API change

- Custom battle hosts now construct `HookState` with `HookState::new` and share
  immutable encounter definitions through `HookState::rules`. See the
  [migration guide](migration/v0.12.0.md) for field replacements and mobile host updates.

### Runtime and exports

- The zero-Rust runner executes structured scenes with its native interpreter.
  Scenes that require JavaScript use Boa. Both backends share a snapshot of the
  game's flags and commit changes when the scene ends. See [scene execution](../reference/dsl/scene.md).
- All export targets include [compiled scene assets](../reference/glossary.md#compiled-scene-assets)
  in `game.dzpk` for valid projects with DSL files. The runner decodes native
  functions on first call. Packs retain the original sources for older players.
- The runner caches decoded maps within a byte budget and shares battle definitions
  across encounters. See [maps](../how-to/maps.md) and [battle rules](../reference/battle-rules.md#rules-ownership-in-the-zero-rust-runner).
- Editor Play, Web exports, and mobile shells update the changed framebuffer region.
  Indexed text reuses glyph rows, and four-colour transitions can use packed
  snapshots. Web and mobile hosts reuse stereo PCM buffers. CI compares six
  workloads against their instruction-count baselines. See the [game shell reference](../reference/game-shell.md#runner-audio-and-performance-budgets).

## v0.11.0

### Breaking Rust API changes

- Input masks now use `u16`, and `GbButton::ALL` contains ten buttons. Q and E map to L and R.
- `NpcRuntimeState` stores the current step's direction. `HookRecord` and `CompiledHook`
  identify the hook holder, and `GameSave` can store a [heal point](../reference/glossary.md#battle-gameplay).
- `init_pitch_slide` returns the onset register value. `ChannelState` records timed rests.

See the [migration guide](migration/v0.11.0.md) for Rust adapters and mobile shell updates.

### Gameplay and authoring

- Zero-Rust battles use the shared turn driver. After a forced switch, the opponent takes any
  pending action against the replacement. Ability and held-item hooks can respond to incoming
  skills, and [volatiles](../reference/glossary.md#battle-stack) can expire after a specified
  number of the holder's skill actions. Multi-hit skills stop when the target faints, and
  `TwoToFive` uses the corrected random draw sequence. See [battle rules](../reference/battle-rules.md).
- A scene's `heal()` records the player's map, tile, facing, and elevation for respawn.
  Existing version 3 saves load with the entry spawn as their default heal point.
- The editor's **Scripts** activity lists global scenes and scenes from every configured script
  and story directory. It compiles unsaved drafts and opens the source location for a diagnostic.
  The browser welcome screen can open a project with a folder picker.

### Input, movement, and playback

- Pointer-enabled hosts support [click to move](../how-to/maps.md#click-to-move).
  `find_route_matching` finds the nearest reachable interaction position with the existing
  collision and search limits. Mobile ABI 1 adds pointer-click and cancellation callbacks.
- Native hosts buffer short taps. The browser shell runs fixed simulation ticks on animation
  frames, bounds catch-up, and counts rendered frames for FPS. Escape exits native windows only.
  See the [game shell reference](../reference/game-shell.md#runtime-behavior).
- NPCs keep their step direction when turning mid-step, including across JSON snapshots.
  Games can observe and customize individual NPC movement decisions.
- Audio playback can restore [sequencer](../reference/glossary.md#audio) and APU state, advance
  sound effects while music is paused, and advance logical frames without audio output.
  Pitch slides, noise width, and stereo routing now follow the track commands.
- The renderer shares tile palette conversion across consumers and fixes tile animation counters.

## v0.10.1

This patch release restores DSL compilation on bare-metal targets and includes the NPC hooks
used by consumers of `fix/gba-psg-audio`. See the [migration guide](migration/v0.10.1.md).
Existing APIs retain their behavior; there are no breaking changes.

- Replace the DSL integer check's unavailable `f64::fract()` call with a no_std-compatible
  check. Preserve accepted integer ranges and rejection of invalid arguments.
- Check both audio and DSL libraries on `thumbv4t-none-eabi` in CI.
- Add an opt-in callback for visible, idle stationary NPCs in the movement traversal.
  Existing entry points keep their stationary-NPC behavior.
- Collect NPC occupied tiles in one preallocated vector, preserving collision semantics.

## v0.10.0

This release integrates the GBA audio and gameplay fixes previously available only on the
`fix/gba-psg-audio` branch. See the [migration guide](migration/v0.10.0.md).

Breaking change:

- `NpcRuntimeState::delay_counter` changes from `u8` to `u16` to represent a 256-frame
  countdown. Update typed assignments and binary save adapters.

Runtime additions and fixes:

- Support default-feature-free bare-metal audio and optional register forwarding to physical PSG
  hardware. Preserve sparse music/SFX channel positions and release completed sound waiters.
- Correct pitch-slide initialization, fractional carry, and target termination.
- Add an opt-in classic NPC wander policy; the existing entry point retains its default policy.
- Add a callback before each acting battler and a defaulted resolved-move hook after the
  status gate. These support consumer-owned trainer actions and called moves.
- Terminate outward spiral transitions after their bounded traversal.

## v0.9.1

This patch release preserves Rust APIs and replaces the exported mobile control layout.
See the [migration guide](migration/v0.9.1.md) before regenerating custom shells.

- Android and HarmonyOS render safe-area-aware landscape controls over the game surface.
  Shared pointer ownership supports movement plus actions, retains short taps, and releases
  input on focus loss, cancellation, and resize.
- Persist control size, position, opacity, mirrored layout, floating direction pad, and
  optional haptics. Reserve space above bottom dialogue, including on taller HarmonyOS screens.
- Provide a reusable UIKit Swift package and integration guide for game-owned iOS shells.
- Add shared sanitizer tests, Android native instrumentation, and iOS simulator CI.
- Fix release automation to install supported Android SDK packages.

## v0.9.0

This release includes breaking UI API changes and requires Rust 1.88 or newer.
See the [migration guide](migration/v0.9.0.md) before updating consumers.

Breaking changes:

- Remove deprecated `DialogConfig`, `FlexMenuConfig`, `YesNoConfig`, their
  legacy drawing wrappers, and the legacy flex-menu `EdgeInsets`, `Justify`,
  and `SizeMode` types. Use `MenuConfig` and the current widget drawing functions.
- Static layout `Context::set` returns `Result<(), ContextCapacityError>`
  instead of panicking when the binding array is full. Handle the result.

Runtime additions and fixes:

- Configure actor walk/run speeds, override movement speed for vehicles or
  terrain, and offset actors during caller-driven scenes. Default speeds remain
  2/4 pixels per update.
- Buffer short button taps until the game shell's next update and discard held
  and pending input on focus loss. Multiple taps within a frame coalesce.
- Synchronize Android and Harmony runner lifetimes, reject out-of-range DSL
  numeric conversions, align native and Boa command behavior, and implement
  battle hook scopes and handler speed ordering.

Editor and verification:

- Author cardinal and 47-mask blob autotiles with visual mask assignment,
  continuous paint/erase strokes, previews, and atomic rule persistence.
- Arrange native-resolution scenery with alpha-aware selection, drag/nudge,
  undo/redo, collision/event overlays, pixel-editor round trips, and revision
  checks when saving `art.json`.
- Add editor language selection and lazy loading, GBA frame-budget checks,
  MSRV/dependency/mobile/browser CI gates, and supported Android SDK setup.

## v0.8.2

This patch release adds trait implementations only; there are no breaking
changes. See the [migration guide](migration/v0.8.2.md) for the consumer
update.

- Add: engine-owned runtime state is serializable — `Serialize` and
  `Deserialize` on the DSL interpreter (`Interpreter`, `InterpState`), the
  trigger manager, NPC runtime state, the cutscene manager, connection
  transitions, `CommandResult`, `Metatile`, and the overworld presentation
  states, plus `Debug` and `Clone` on the DSL `Interpreter`. A game with
  frame-level `save_state` / `restore_state` can snapshot and restore engine
  state directly, instead of pinning a private engine branch.

## v0.8.1

This patch release has no API changes. See the
[migration guide](migration/v0.8.1.md) for the consumer update.

- Fix: HarmonyOS hosts export with a layered launcher icon, which API 11 and
  later require, so the home screen shows the game's own icon instead of the
  system placeholder. Re-export a host to pick up the icon; the
  `dotzuki export --harmony` template and `scripts/export-mobile-host.py` both
  carry the layered bitmaps.
- Fix: Android hosts export with adaptive launcher icons. The manifest now
  points at `@mipmap/ic_launcher`, and the template ships the API 26 layers,
  the legacy icons, and one bitmap per screen density. Re-export a host to pick
  up the icons.

## v0.8.0

This release contains breaking API and feature-gate changes. See the
[migration guide](migration/v0.8.0.md) for consumer updates.

Breaking changes:

- `FrameBuffer::save_png` now requires the `dotzuki-engine/image` feature.
- Boa-backed exports in `dotzuki-engine-script` now require the `script-boa`
  feature. Default-feature consumers retain them; consumers that disable
  defaults must opt in.
- `dotzuki_renderer::mon_icon` now requires the renderer's `resource` feature.
- Engine and DSL public data structures now use their crate-local deterministic
  `HashMap` and `HashSet` aliases instead of `std::collections` types.
- `StoryStmt` gained the `Return` variant. Exhaustive matches must handle it.
- Seven `BattleEffects` rendering methods gained an inferred const storage
  parameter, and `Tile` now has four-byte alignment.

GBA and renderer additions:

- Engine, DSL, script protocol, renderer, UI, rules, app, and audio paths can
  compile with `no_std + alloc` on bare-metal ARM consumers.
- Indexed framebuffers expose explicit packed and word-aligned linear storage.
  The default remains packed on every target; `LinearIndexedFrameBuffer` and
  `LinearRgbaIndexedFrameBuffer` provide one byte per palette index for DMA.
- Indexed tile blits, clipped row-copy paths, framebuffer scrolling, rectangle
  copies, and overlap-safe internal moves reduce CPU and allocation pressure.
- Transient battle-animation state and in-place GBA screen effects let consumers
  reuse stable frames without cloning a 160×144 index buffer.

DSL and layout additions:

- The schema v2 [`static layout`](../reference/glossary.md) compiler lowers
  supported `.gui` screens into
  borrowed Rust layout data while keeping `.gui` as the authored source.
- The native AST core dispatcher and capability traversal centralize built-in
  command validation; bare `return` now has matching parser, native interpreter,
  and JavaScript semantics.

## v0.7.1

This patch release has no API changes.
See the [migration guide](migration/v0.7.1.md) for the consumer update.

- Fix: the published `dotzuki` CLI now includes the mobile ABI C header used
  by Android and HarmonyOS export templates. Crates.io installations can export
  those projects without requiring a source checkout.

## v0.7.0

This release has no breaking API changes. See the
[migration guide](migration/v0.7.0.md) for the consumer update.

- Android: `dotzuki export --android` writes an arm64 Android Studio project
  with a Kotlin Activity, `Choreographer` frame clock, `SurfaceView` renderer,
  `AudioTrack` output, touch controls, lifecycle handling, and
  `SharedPreferences` saves through mobile ABI version 1. The editor exposes
  the same export and release installers include the Android runtime library.
- Mobile hosts: `scripts/export-mobile-host.py --platform android|harmony`
  wraps a custom game's `dotzuki-mobile` static library in either engine-owned
  shell.
- CI cross-compiles the Android runtime and assembles the tutorial export.

- Fix: the debug server's response timeout rises from 5s to 300s, and the
  server drains stale responses before forwarding each command — a slow
  synchronous command (`step_frames` with a large frame budget) no longer
  skews the FIFO response stream. See
  [the debug server reference](../reference/debug-server.md).

## v0.5.4

The workspace version returns to the v0.5.x tag series (0.1.1 → 0.5.4); see
[the migration guide](migration/v0.5.4.md) for the version-line story. The
intermediate `v0.5.2` / `v0.5.3` tags failed the release workflows'
tag↔version assertion while the workspace still read 0.1.1, so they published
nothing — this tag aligns the two again.

Breaking changes (all in the overworld NPC API; details and steps in
[the migration guide](migration/v0.5.4.md)):

- `NpcDefinition` and `NpcRuntimeState` gained the
  `wander_axis: NpcWanderAxis` field — struct literals need the new field.
- `advance_step` no longer ticks `repel_steps`; call the new
  `tick_repel_step` helper from the game's encounter-check gate.
- Wander NPCs follow their axis and no longer have a radial leash; NPC walk
  cadence is 16 frames per tile (half the player's speed).

Game-agnostic systems sunk from the pokered game repo into the engine:

- `dotzuki-engine`: `items::mart` — interactive shop state machine
  (`MartState` + `MartBackend` + a ready-made `MartDriver`), see
  [shops](../reference/shops.md); `overworld::presentation` — frame-counted
  animation state machines (teleport spin, elevator rumble, water/flower
  tiles, fishing rod, boulder dust, ship departure), see
  [overworld presentation](../reference/overworld-presentation.md);
  `link::codec` — shared JSON-line framing codec + broadcast `Frame<M>`
  envelope, see [link play](../reference/link-play.md).
- `dotzuki-engine-dsl`: `disk_loader` — disk-backed scene providers with
  mtime hot reload, see [runtime loading](../reference/dsl/runtime-loading.md).
- `dotzuki-renderer`: `resource` module (feature) — PNG → 2bpp/1bpp/4bpp
  conversion, `AssetRoot` path resolution, the `ResourceManager` asset cache,
  and an embedded-asset seam for wasm/mobile, see
  [resource manager](../reference/resource-manager.md).
- `dotzuki-audio`: `manager` — `AudioManager` (music fades, NR50 master
  volume, cross-track resume states, post-frame hook); `output` — device
  output behind the `cpal` / `web-audio` features, see
  [audio runtime](../reference/audio-runtime.md).
- `dotzuki-app`: `debug_server` — generic TCP JSON-line debug server, see
  [debug server](../reference/debug-server.md); `link` — `TcpTransport` /
  `LinkServer` / the `LinkSession` router, see
  [link play](../reference/link-play.md).
- `dotzuki-web`: `game_shell` feature — pixels+winit game loop for wasm and
  native, see [game shell](../reference/game-shell.md); `link` feature —
  `BroadcastChannel` link transport.
- `dotzuki-ui`: games can inject custom GB tile glyphs into
  `FrameBufferPainter`.

Also in this release:

- Editor: native desktop-style shell with Lucide icons, Electron installers
  attached to GitHub Releases, and cloud hosting support (relative base, AI
  key fallback, graceful shutdown, health endpoints).

## v0.1.1

- Modern file audio (WAV/OGG/FLAC/MP3) behind the runner's `modern-audio`
  feature.
- `dotzuki new --template your-first-game`; the editor's Help panel renders
  reference pages in-app.
- `dotzuki check` fails on a missing `battle.rules`; runner logs surface in
  the CLI.
- Docs site: how-to guides for scenes, UI layouts, and assets (EN + zh-CN),
  plus a glossary backfill.

## v0.1.0

First published release (crates.io). The engine workspace's version line
resets from the v0.5.x pre-release tags (`v0.5.0`, `v0.5.1`) to `0.1.0`;
every `dotzuki-*` crate publishes at 0.1.0, and the tag-driven release
pipeline lands: `workspace/scripts/publish-crates.sh`, the release
workflow, and the package-check PR gate. The code at tag `v0.1.0` is one
commit past `v0.5.1` — no API changes in the jump. Pre-release consumers
switch their git tags from `v0.5.x` to `v0.1.0` (or to the registry form)
per [the migration guide](migration/v0.1.0.md).
