//! The `dotzuki run` game runtime: [`RunnerGame`].
//!
//! [`RunnerGame`] boots a [`LoadedProject`] into a playable game with **zero
//! game-specific code**: an overworld driven by the generic
//! [`OverworldActor`], storyline dispatch from the DSL routing table
//! (`@trigger` declarations), a fresh native or Boa VM per activation,
//! textbox/choice UI from `dotzuki-ui`, and procedurally drawn placeholder sprites.
//!
//! # State machine
//!
//! ```text
//! Overworld ──A on NPC──▶ Text ──last page + A──▶ (pump) ──▶ Overworld
//!    │                     ▲   │ ShowChoice        │ next command
//!    │step onto warp       │   ▼                   ▼
//!    │                     └── Choice ──A──▶ signal_done(Number) ──▶ (pump)
//!    │Start
//!    ▼
//! Menu (party / bag / save) ──B/Start──▶ Overworld
//! WarpTransition (fade out → load map → fade in → opening dispatch)
//! ```
//!
//! A [`Mode::Delay`] suspends the scene for N frames. `Mode::Idle` is the
//! resting state of a map-less (dialogue-only) project once its entry scene
//! has finished.
//!
//! # Scene dispatch rules
//!
//! On entering a map (boot or warp), after any fade-in:
//!
//! 1. every `on_enter` route for the map fires, sequentially;
//! 2. else the map scene's `<SceneName>OnLoad` (from `@load`) runs;
//! 3. else the map scene's storyline `main` plays once, guarded by the
//!    `__played_main_<map>` flag.
//!
//! Talking to an NPC tries, in order: the NPC's `talk` field as a storyline
//! name, a route whose `npc` matches the NPC's name/id, the map scene's
//! `main`, and finally the `talk` field shown as a raw one-off line.
//!
//! # Command handling
//!
//! v1 handles `ShowText`, `ShowChoice`, `Delay`, `WarpTo`, `FadeScreen`,
//! `SetFlag`/`ResetFlag`/`CheckFlag` and the audio commands (played through
//! [`RunnerAudio`] when the project ships `data/audio/` tracks and a device
//! is available; silent no-ops otherwise). `StartBattle`/`StartWildBattle`
//! suspend the scene and arm the generic battle system ([`crate::battle`])
//! when the manifest has a `battle` section — otherwise they auto-complete
//! with `"win"` like any unimplemented command; a lost battle arms the
//! game-over whiteout (see [`menu`]). `OpenShop` suspends the scene and
//! opens the buy-only shop UI. Any other command logs a loud warning and is
//! auto-completed with `Void` — an unimplemented command must never deadlock
//! the scene VM.
//!
//! # Menus, shops, game-over
//!
//! Start in the overworld opens the pause menu (party view / bag / save);
//! the scene `openShop` command opens a buy-only shop; losing a battle
//! triggers a whiteout (heal and return to the last heal point or entry spawn). All three live
//! in the [`menu`] child module; money is runner-owned, seeded from the
//! manifest's `shop` section and carried in the v3 save.
//!
//! # Random encounters
//!
//! A map's objects sidecar may carry an `encounters` block (`{rate, zones}`
//! — pokered `wild_data`-shaped, `rate` in /256 per-step units). A completed
//! walk step onto a zoned tile rolls once; a hit picks a weighted id from
//! the zone's table and arms a **sceneless** battle (no scene suspended —
//! win/run returns to the overworld in place, a loss goes straight to the
//! whiteout). Warp tiles take priority over the roll on the same tile.

use std::cell::OnceCell;
#[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
use std::collections::HashSet;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::scene::{SceneQueryState, SceneVm};
use anyhow::{Context, Result};
use dotzuki_engine::camera::{Camera, Rect, Vec2};
use dotzuki_engine::menu::MenuConfig;
use dotzuki_engine::overworld::actor::{frame_col, OverworldActor, OverworldCollision};
use dotzuki_engine::overworld::navigation::{NavNode, NavigationWorld, Navigator};
use dotzuki_engine::overworld::types::Direction;
use dotzuki_engine::render::{FrameBuffer, Rgba, TileRect};
use dotzuki_engine_script::command::{CommandResult, ScriptCommand};
use dotzuki_renderer::embedded_font;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_renderer::walk_sprite::WalkSprite;
use dotzuki_ui::widgets::{draw_dialog, draw_dialog_styled, wrap_lines};
use dotzuki_ui::FrameBufferPainter;

use crate::audio::RunnerAudio;
use crate::battle::{
    Battle, BattleOutcome, BattleRng, BattleSetup, BattleSprite, PartyMemberState, ScriptedRng,
    XorshiftRng,
};
use crate::manifest::DEFAULT_START_MONEY;
use crate::map::RuntimeMap;
use crate::project::LoadedProject;
use crate::save::{
    GameSave, HealPoint, PartyMemberSave, PlayerSave, SaveSlotMeta, SaveVar, DEFAULT_SAVE_FILE,
    SAVE_SLOTS, SAVE_VERSION,
};
use crate::vfs::join_path;
#[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
use crate::watch::ProjectWatcher;

mod cutscene;
mod host;
pub(crate) mod list;
mod menu;
mod retained;
pub mod system_ui;
mod title;
mod touch;
mod ui_overlay;
use cutscene::{
    direction_toward, relative_delta_steps, waypoint_steps, ApproachState, CutsceneKind,
    CutsceneState, NpcLiveState, EMOTION_FRAMES,
};
use menu::{MenuState, ShopState, WhiteoutState};
use retained::RetainedDraw;
use title::{
    normalize_overworld_weather, parse_ambient_tint_args, parse_ambient_tint_str, TitleState,
};
use ui_overlay::MountedUiScreen;

/// Logical framebuffer width (window mode and headless rendering).
pub const SCREEN_W: i32 = 320;
/// Logical framebuffer height.
pub const SCREEN_H: i32 = 240;

/// Fade frames per warp-transition phase (out / in).
const FADE_FRAMES: u32 = 10;
/// Cosmetic blackout frames for a `FadeScreen` command.
const FLASH_FRAMES: u32 = 10;
/// Frames to wait after applying a hot-reload batch before the next one —
/// coalesces editor save bursts into a single reload.
#[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
const WATCH_DEBOUNCE_FRAMES: u32 = 10;

/// Tile-grid geometry of the bottom dialogue box (8px tiles, 40×30 grid).
pub(crate) const DIALOG_AREA: TileRect = TileRect::new(0, 24, 40, 6);
/// Text lines per dialogue page (`content.th / line_height`, as in draw_dialog).
const DIALOG_LINES_PER_PAGE: usize = 2;
/// Wrap budget for a dialogue line: the box interior width in pixels
/// (Fusion Pixel font: Latin 5px, CJK 10px advance — see
/// `dotzuki_renderer::embedded_font::char_advance`).
#[allow(dead_code)]
const DIALOG_WIDTH_PX: usize = (DIALOG_AREA.tw as usize - 2) * 8;

/// Options for booting a [`RunnerGame`].
#[derive(Debug, Clone, Default)]
pub struct RunnerOptions {
    /// Map to spawn on, overriding the manifest's `game.entryMap`.
    pub map: Option<String>,
    /// UI/script language (`"en"` / `"zh"`); drives `@t` bilingual text.
    pub lang: String,
    /// Watch the project's data/gfx/scene dirs and hot-reload changed
    /// content (windowed mode; the CLI ignores this for headless runs).
    pub watch: bool,
    /// Headless run: never opens an audio device — audio commands resolve
    /// silently (CI/smoke tests).
    pub headless: bool,
    /// PCM pull-render audio (WASM shell): play commands create the audio
    /// engine without an output device, and the host pulls samples via
    /// [`RunnerGame::render_audio`]. Independent of `headless` — cpal is
    /// never touched either way.
    pub pcm_audio: bool,
    /// Ignore an existing save file on boot (`--fresh`).
    pub fresh: bool,
    /// Save file location override (`--save-file`); the default is
    /// `<project>/.dotzuki-save.json`.
    pub save_file: Option<PathBuf>,
    /// Deterministic battle rng: when set, every battle draws from this byte
    /// script (cycling) instead of a seeded PRNG. Test/CI hook.
    pub rng_script: Option<Vec<u8>>,
    /// Optional deterministic 64-bit PRNG seed for reproducible runs/playtests:
    /// seeds a persistent `XorshiftRng` for overworld encounter rolls and
    /// derives distinct uncorrelated per-battle `XorshiftRng` seeds (ignored
    /// when `rng_script` is `Some`).
    pub rng_seed: Option<u64>,
    /// Write saves at stable points (warp/scene completion). The CLI sets
    /// this for windowed runs; headless runs only with an explicit opt-in
    /// (`--save`), keeping CI side-effect-free. Loading is independent — a
    /// valid save always resumes unless `fresh`/`map` say otherwise.
    pub write_saves: bool,
    /// Delegate all persistence to the embedding host. This disables disk
    /// loading and both automatic and menu-triggered disk writes; the host
    /// uses [`RunnerGame::import_save`] and [`RunnerGame::export_save`].
    pub external_saves: bool,
}

/// Optional initial state installed prior to map opening-scene dispatch
/// (used by headless playtest / automated verification harnesses).
#[derive(Debug, Clone, Default)]
pub struct RunnerSeed {
    /// Persistent flags active before the entry map's `on_enter` storylines run.
    pub flags: HashMap<String, bool>,
    /// Persistent cross-scene variables active before `on_enter` storylines run.
    pub vars: HashMap<String, SaveVar>,
    /// Optional starting tile `(x, y)` placed before `on_enter` storylines run.
    pub player_pos: Option<(i32, i32)>,
    /// Completed storyline names active before `on_enter` storylines run.
    pub completed_storylines: std::collections::BTreeSet<String>,
}

/// Live textbox state: pages waiting on A presses. `engine` is `Some` for a
/// scene-driven text (A on the last page resolves the `showText` promise);
/// `None` for a one-off line (raw NPC `talk` text), which just closes.
struct TextState {
    engine: Option<SceneVm>,
    pages: VecDeque<String>,
    portrait: Option<String>,
}

/// Live choice state: the scene is paused on `await game.showChoice([...])`;
/// A resumes it with `signal_done(Number(cursor))`.
struct ChoiceState {
    engine: SceneVm,
    options: Vec<String>,
    cursor: usize,
    /// The text page that preceded the choice (redrawn beneath the menu).
    context_text: String,
}

/// Live delay state: the scene resumes after `frames_left` frames.
struct DelayState {
    engine: SceneVm,
    frames_left: u16,
    service: Option<ServiceWait>,
}

enum ServiceWait {
    Request(String),
    Editing(String),
}

/// Live battle state: the battle itself plus the scene engine suspended on
/// `await startBattle(...)` — `None` for a sceneless battle (a random
/// encounter armed by walking; nothing to resume). When a scene battle
/// resolves, the engine resumes with `signal_done(Text("win"|"lose"|"run"))`
/// so the scene's own JS branches on the result (the wuxia pattern); a
/// sceneless battle returns straight to the overworld (or the whiteout).
struct BattleState {
    engine: Option<SceneVm>,
    battle: Battle,
    battle_bgm_pushed: bool,
    victory_music_played: bool,
}

/// Runtime mode — what currently owns input.
enum Mode {
    /// Optional boot Title Screen (`game.titleScreen: true`).
    Title(Box<TitleState>),
    /// Free overworld movement.
    Overworld,
    /// A textbox is on screen.
    Text(TextState),
    /// A choice menu is on screen.
    Choice(ChoiceState),
    /// A scene-imposed delay is counting down.
    Delay(DelayState),
    /// A scripted walk or overhead emotion bubble is playing out.
    Cutscene(Box<CutsceneState>),
    /// An autonomous trainer spotted the player (`sightRange`), showing `"!"`
    /// and walking up before running their storyline.
    Approach(ApproachState),
    /// A battle is running (the scene is suspended). Boxed: the battle is
    /// by far the largest mode payload.
    Battle(Box<BattleState>),
    /// The overworld Start menu (party view / bag / save) is open; the
    /// overworld is frozen underneath.
    Menu(MenuState),
    /// A scene-opened shop (`openShop`) is open; the scene is suspended.
    Shop(Box<ShopState>),
    /// The game-over whiteout after a lost battle: blackout + message, then
    /// the party heals and the player returns to the last heal point or entry spawn.
    Whiteout(WhiteoutState),
    /// Map-less project whose entry scene has finished; nothing to do.
    Idle,
}

/// Fade phase of an overworld warp transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FadePhase {
    Out,
    In,
}

/// An in-progress overworld warp: fade out, switch maps, fade in.
struct WarpTransition {
    dest_map: String,
    dest_x: i32,
    dest_y: i32,
    phase: FadePhase,
    frames: u32,
}

impl WarpTransition {
    fn new(dest_map: String, dest_x: i32, dest_y: i32) -> Self {
        Self {
            dest_map,
            dest_x,
            dest_y,
            phase: FadePhase::Out,
            frames: FADE_FRAMES,
        }
    }
}

/// Walkability view the [`OverworldActor`] queries: map collision unioned
/// with the current visible NPC tiles (the player stops in front of NPCs).
struct CollisionView<'a> {
    map: &'a RuntimeMap,
    npc_states: &'a [NpcLiveState],
    object_states: &'a HashMap<String, bool>,
}

impl CollisionView<'_> {
    /// Any visible NPC standing on `(x, y)`?
    fn npc_blocks(&self, x: i32, y: i32) -> bool {
        self.map.objects().npcs.iter().enumerate().any(|(i, n)| {
            if !RunnerGame::npc_visible_in(self.map.id(), n, self.object_states) {
                return false;
            }
            let pos = self
                .npc_states
                .get(i)
                .map_or((n.x, n.y), |s| s.actor.tile());
            pos == (x, y)
        })
    }
}

impl OverworldCollision for CollisionView<'_> {
    fn is_blocked(&self, x: i32, y: i32) -> bool {
        self.map.is_blocked(x, y) || self.npc_blocks(x, y)
    }

    fn is_blocked_at(&self, level: u8, x: i32, y: i32) -> bool {
        // NPCs block their tile at every elevation level (simplest rule: a
        // person is in the way regardless of the player's height).
        self.map.is_blocked_at(level, x, y) || self.npc_blocks(x, y)
    }
}

/// Navigation uses the same destination collision and post-step stairs as walking.
struct NavigationView<'a> {
    map: &'a RuntimeMap,
    npc_states: &'a [NpcLiveState],
    object_states: &'a HashMap<String, bool>,
    start: NavNode,
}

impl NavigationWorld for NavigationView<'_> {
    fn transition(&self, from: NavNode, direction: Direction) -> Option<NavNode> {
        // A warp is an endpoint, never a shortcut through another map.
        if from != self.start
            && self
                .map
                .objects()
                .warps
                .iter()
                .any(|w| (w.x, w.y) == (from.x, from.y) && !w.dest_map.is_empty())
        {
            return None;
        }
        let (dx, dy) = direction_delta(direction);
        let (x, y) = (from.x.checked_add(dx)?, from.y.checked_add(dy)?);
        let collision = CollisionView {
            map: self.map,
            npc_states: self.npc_states,
            object_states: self.object_states,
        };
        if collision.is_blocked_at(from.level, x, y) {
            return None;
        }
        Some(NavNode {
            x,
            y,
            level: stair_level(self.map, from.level, x, y),
        })
    }
}

fn stair_level(map: &RuntimeMap, level: u8, x: i32, y: i32) -> u8 {
    match map.stair_at(x, y) {
        Some(1) => (level as usize + 1).min(map.level_count() - 1) as u8,
        Some(2) => level.saturating_sub(1),
        _ => level,
    }
}

/// An `on_enter` route queued during map entry, sorted by
/// `(priority DESC, depth DESC, order ASC)` and evaluated dynamically against
/// live storyline/flag prerequisites as earlier queued scenes complete.
pub(crate) struct PendingOnEnter {
    pub order: usize,
    pub priority: i32,
    pub depth: usize,
    pub after: Option<String>,
    pub scene: String,
    pub storyline: String,
}

/// A booted zero-Rust game: overworld + scene VM + dialogue/choice UI.
///
/// Owns the [`LoadedProject`], the current [`RuntimeMap`], the player
/// [`OverworldActor`], the persistent flag store (seeded into / harvested
/// from each short-lived scene engine) and the mode state machine. Drive it
/// with [`update`](Self::update) + [`draw`](Self::draw) — directly (headless)
/// or via the `dotzuki_app::GameLoop` impl (windowed).
pub struct RunnerGame {
    host: host::Host,
    project: LoadedProject,
    /// Logical viewport dimensions (`game.screenWidth` × `game.screenHeight`, default `320×240`).
    screen_w: u32,
    screen_h: u32,
    /// The current map; `None` in dialogue-only mode (project without maps).
    map: Option<RuntimeMap>,
    retained: RetainedDraw,
    camera: Camera,
    actor: OverworldActor,
    navigation: Navigator,
    pending_destination: Option<(i32, i32)>,
    touch_ui: bool,
    panel: Option<touch::PanelState>,
    pending_tap: Option<touch::Tap>,
    /// Rejected destination and remaining feedback frames.
    navigation_failure: Option<(i32, i32, u8)>,
    /// `gfx/overworld/player/sheet.png` when the project ships one.
    player_sprite: Option<WalkSprite>,
    /// Idle sheets referenced by the NPCs on the current map.
    npc_sprites: HashMap<String, WalkSprite>,
    /// Live runtime actors, walk paths, and emotion bubbles for current-map NPCs.
    npc_states: Vec<NpcLiveState>,
    /// Persistent map-object visibility overrides (`showObject` / `hideObject`).
    object_states: HashMap<String, bool>,
    /// Optional overhead emotion bubble on the player (`showEmotionBubble("player", ...)`).
    player_emotion: Option<(String, u16)>,
    /// Fast-path guard: `true` only while any NPC is walking or an emotion bubble is active.
    has_active_npc_fx: bool,
    /// Fast-path guard: `true` iff the current map defines any `"wander"`/`"patrol"` NPCs.
    has_autonomous_npcs: bool,
    /// Fast-path guard: `true` iff the current map defines any `sightRange > 0` NPCs.
    has_sight_npcs: bool,
    /// Fast-path guard: `true` iff the current map defines any animated Tiled tiles.
    has_tile_animations: bool,
    /// Mounted custom `.gui` overlay screens (`showScene` / `hideScene` / `updateUI`).
    mounted_ui: Vec<MountedUiScreen>,
    /// Lazily decoded `gfx/**/*.png` images for `.gui` `image(...)` elements.
    ui_images: OnceCell<dotzuki_renderer::layout_engine::types::ImageRegistry>,
    /// Cached dialogue portrait lookups (`gfx/portraits/<id>.png`), including negative misses (`None`).
    portraits: HashMap<String, Option<BattleSprite>>,
    /// Cached speaker-prefix (`"Guide"` in `"Guide: Hello!"`) → inferred portrait candidate id.
    speaker_portraits: HashMap<String, Option<String>>,
    /// Pending portrait id armed by `setPortrait(...)` for the next `ShowText`.
    pending_portrait: Option<String>,
    /// Active visual overworld weather (`"rain"`, `"snow"`, `"sandstorm"`).
    overworld_weather: Option<String>,
    /// Script-imposed overworld weather (`setWeather`), retained across maps
    /// unless overridden by a destination map's explicit weather or `clearWeather`.
    scripted_weather: Option<String>,
    /// Active visual overworld ambient tint (`"night"`, `"sunset"`, `#RRGGBBAA`).
    ambient_tint: Option<Rgba>,
    /// Script-imposed ambient tint (`setAmbientTint`), retained across maps
    /// unless overridden by a destination map's explicit tint or `clearAmbientTint`.
    scripted_ambient_tint: Option<Rgba>,
    /// Active declarative Link Play room id (`openLinkRoom` / `closeLinkRoom`).
    link_room: Option<String>,
    /// Optional host-attached Link Play transport session.
    link_session: Option<crate::link::RunnerLinkSession>,
    /// Persistent story flags (cross-scene truth).
    flags: Rc<HashMap<String, bool>>,
    /// Persistent typed cross-scene variables (`Number` or `Text`).
    vars: HashMap<String, SaveVar>,
    /// Cached shared snapshots for O(1) scene activation without disk I/O or clones.
    default_party_ids: Rc<Vec<String>>,
    default_inventory: Rc<HashMap<String, u32>>,
    empty_vars: Rc<HashMap<String, SaveVar>>,
    /// Accumulated play time in seconds from any loaded save.
    play_time_base_secs: u32,
    /// Currently selected save slot (`0..SAVE_SLOTS`, 0 = primary `save_path`).
    active_save_slot: usize,
    lang: String,
    mode: Mode,
    /// In-progress overworld warp fade (owns input while active).
    transition: Option<WarpTransition>,
    /// `on_enter` storylines queued to fire one after another.
    pending_scenes: Vec<PendingOnEnter>,
    /// A scene-triggered `WarpTo` defers the destination's opening dispatch
    /// until the scene completes (post-warp text must play out first).
    opening_dispatch_pending: bool,
    /// Name of the scene currently being pumped (for diagnostics).
    active_scene: Option<String>,
    /// Name of the storyline currently being pumped (recorded into
    /// `completed_storylines` when the storyline finishes without error).
    active_storyline: Option<String>,
    /// Set when the currently pumped storyline aborted due to a script/VM
    /// execution error, preventing `finish_scene` from marking it completed.
    active_storyline_failed: bool,
    /// Storylines that have completed execution in this playthrough (persisted
    /// in [`GameSave::completed_storylines`] to unlock `@trigger(after = ...)`).
    completed_storylines: std::collections::BTreeSet<String>,
    /// The text page most recently shown (context under a choice menu).
    last_text: String,
    /// Cosmetic blackout counter for `FadeScreen` commands.
    flash: u32,
    /// Total frames updated (animation pacing / diagnostics).
    frame_count: u64,
    /// File watcher for `--watch` (`None` when watching is off or the
    /// watcher failed to start — the game runs fine either way).
    #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
    watcher: Option<ProjectWatcher>,
    /// Changed paths accumulated since the last applied reload batch.
    #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
    watch_pending: HashSet<PathBuf>,
    /// Frames until the next reload batch may apply (burst coalescing).
    #[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
    watch_cooldown: u32,
    /// Music/SFX playback for scene audio commands; silent when the project
    /// ships no `data/audio/` tracks or no output device is available.
    audio: RunnerAudio,
    /// Where the save file lives (`<project>/.dotzuki-save.json` by default).
    save_path: PathBuf,
    /// Whether stable-state saves are written (see [`RunnerOptions::write_saves`]).
    write_saves: bool,
    /// Whether the embedding host owns save persistence.
    external_saves: bool,
    /// Validated external host save (WASM `localStorage` / mobile host) staged
    /// for Title Screen `Continue` and single-slot metadata queries.
    external_save: Option<GameSave>,
    /// True whenever the external host passed a non-empty persisted save payload
    /// (even if incompatible/corrupt), so Title Screen `New Game` still prompts
    /// overwrite confirmation before wiping host storage.
    external_save_present: bool,
    /// Deterministic battle rng byte script (see [`RunnerOptions::rng_script`]).
    rng_script: Option<Vec<u8>>,
    /// Optional base 64-bit PRNG seed (see [`RunnerOptions::rng_seed`]).
    rng_seed: Option<u64>,
    /// Monotonic counter of battles constructed in this session, used with
    /// `rng_seed` to derive distinct deterministic per-battle PRNG streams.
    battle_count: u64,
    /// The persistent party state (v2-b): every party member's current
    /// HP/MP/status, harvested at the end of each battle (win AND lose) and
    /// restored from a save. `None` until the first battle (or a save
    /// carrying it) — the next battle then starts from the records.
    party_state: Option<Vec<PartyMemberState>>,
    /// Ordered active party member ids when customized via `joinParty`/`leaveParty`.
    party_roster: Option<Vec<String>>,
    /// The persistent battle inventory (v2-b), same lifecycle as
    /// `party_state`; `None` ⇒ the manifest's `items.starting` counts.
    inventory: Option<HashMap<String, u32>>,
    /// The player's money (v3): initialized from the manifest's
    /// `shop.startMoney` (default 100) on a fresh boot, carried in the save.
    money: u32,
    /// Button bitmask ignored in overworld input (`setJoyIgnore` / `clearJoyIgnore`).
    joy_ignore: u8,
    /// A lost battle arms the game-over whiteout, triggered when the scene
    /// that received `"lose"` finishes into the overworld/idle (its post-lose
    /// text plays first). Cleared when a battle is won instead.
    pending_whiteout: bool,
    heal_point: Option<HealPoint>,
    /// The weather a scene armed with `setWeather` (v2-e): a `kind: Weather`
    /// RON record id handed to the NEXT battle (battle-local — cleared when
    /// that battle ends, never saved). `clearWeather` resets it to `None`.
    pending_weather: Option<String>,
    /// The overworld's own entropy source for random-encounter rolls,
    /// seeded lazily on the first roll (a scripted stream when
    /// [`RunnerOptions::rng_script`] is set). Separate from the per-battle
    /// rng so step rolls can't perturb battle determinism.
    overworld_rng: Option<Box<dyn BattleRng>>,
    /// Completed walk steps since boot; mixed into the wasm32 rng seed (the
    /// frame counter alone is 0 at boot there).
    steps_taken: u64,
}

include!("game/runtime/mod.rs");

#[cfg(all(feature = "gpu", not(target_arch = "wasm32")))]
impl dotzuki_app::GameLoop for RunnerGame {
    type Fb = FrameBuffer;

    fn update(&mut self, input: &InputState) {
        RunnerGame::update(self, input);
    }

    fn pointer_click(&mut self, x: f32, y: f32) {
        self.tap(x, y);
    }

    fn cancel_pointer_input(&mut self) {
        RunnerGame::cancel_pointer_input(self);
    }

    fn draw(&mut self, frame_buffer: &mut FrameBuffer) {
        RunnerGame::draw(self, frame_buffer);
    }

    fn draw_retained(&mut self, fb: &mut FrameBuffer) -> bool {
        RunnerGame::draw_retained(self, fb).present
    }
}

// ── helpers ─────────────────────────────────────────────────────────────────

/// Candidate project-relative POSIX paths probed for an overworld walk sheet
/// reference `name` under `gfx_root` (shared with `dotzuki check` so static
/// sprite validation matches runtime resolution 1:1).
pub fn walk_sheet_candidates(gfx_root: &str, name: &str) -> Vec<String> {
    use std::path::Component;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let path = Path::new(trimmed);
    if !path
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Vec::new();
    }
    let has_png = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    let mut candidates = Vec::new();
    if has_png {
        candidates.push(join_path(gfx_root, trimmed));
        if trimmed.starts_with("gfx/") {
            candidates.push(trimmed.to_string());
        }
    } else {
        candidates.push(join_path(gfx_root, &format!("{trimmed}.png")));
        candidates.push(join_path(gfx_root, &format!("overworld/{trimmed}.png")));
        candidates.push(join_path(
            gfx_root,
            &format!("overworld/{trimmed}/sheet.png"),
        ));
        candidates.push(join_path(gfx_root, &format!("{trimmed}/sheet.png")));
    }
    candidates
}

/// Load an optional walk sheet named relative to the project's gfx root,
/// auto-detecting frame dimensions (`16×16`, `24×32`, `32×32`, `48×48`, 3..5
/// cols, or optional `<sheet>.json` metadata).
fn load_walk_sheet(project: &LoadedProject, name: &str) -> Option<WalkSprite> {
    let gfx_root = project.gfx_root_rel();
    let candidates = walk_sheet_candidates(&gfx_root, name);
    if candidates.is_empty() {
        return None;
    }

    for rel in candidates {
        let Ok(bytes) = project.files().read_bytes(&rel) else {
            continue;
        };
        let meta = load_walk_sheet_meta(project, &rel);
        match decode_walk_sheet_auto(&bytes, &rel, meta) {
            Ok(sheet) => return Some(sheet),
            Err(error) => log::warn!("walk sheet {rel}: {error}"),
        }
    }
    None
}

#[derive(Default, Clone, Copy)]
pub(crate) struct WalkSheetMeta {
    frame_w: Option<u32>,
    frame_h: Option<u32>,
    cols: Option<u32>,
    rows: Option<u32>,
}

fn load_walk_sheet_meta(project: &LoadedProject, png_rel: &str) -> WalkSheetMeta {
    let mut meta_paths = Vec::new();
    if let Some(stem) = png_rel
        .strip_suffix(".png")
        .or_else(|| png_rel.strip_suffix(".PNG"))
    {
        meta_paths.push(format!("{stem}.json"));
    }
    if let Some((dir, _)) = png_rel.rsplit_once('/') {
        meta_paths.push(format!("{dir}/sheet.json"));
    }
    for path in meta_paths {
        let Ok(bytes) = project.files().read_bytes(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let u = |k1: &str, k2: &str| -> Option<u32> {
            val.get(k1)
                .or_else(|| val.get(k2))
                .and_then(|v| v.as_u64())
                .map(|n| n as u32)
                .filter(|&n| n > 0)
        };
        return WalkSheetMeta {
            frame_w: u("frameWidth", "frame_w"),
            frame_h: u("frameHeight", "frame_h"),
            cols: u("cols", "columns"),
            rows: u("rows", "directions"),
        };
    }
    WalkSheetMeta::default()
}

/// Auto-detect `(frame_w, frame_h)` for a 4-direction RPG walk sheet when no
/// explicit `<sheet>.json` metadata is provided.
pub(crate) fn detect_walk_frame_size(w: u32, h: u32, meta: WalkSheetMeta) -> (u32, u32) {
    if let (Some(fw), Some(fh)) = (meta.frame_w, meta.frame_h) {
        if fw <= w && fh <= h {
            return (fw, fh);
        }
    }
    if let (Some(cols), Some(rows)) = (meta.cols, meta.rows) {
        return ((w / cols.max(1)).max(1), (h / rows.max(1)).max(1));
    }
    if h >= 4 && h.is_multiple_of(4) {
        let fh = h / 4;
        if let Some(cols) = meta.cols.filter(|&c| c > 0 && w >= c) {
            return (w / cols, fh);
        }
        // Canonical 24×32 overworld walk sheets (128px tall, 1..=8 cols of 24px:
        // 72×128 3-col, 96×128 4-col, 120×128 5-col walk+run, 24×128 1-col idle).
        // Checked before generic square/3-col heuristics so 96×128 and 120×128
        // sheets retain exact 24×32 frame boundaries unless overridden by metadata.
        if fh == 32 && w >= 24 && w.is_multiple_of(24) && w <= 24 * 8 {
            return (24, 32);
        }
        // Square frames: 3-col (48×64, 144×192), 4-col (64×64, 128×128, 192×192),
        // or 5-col walk+run (80×64, 120×96, 160×128, 240×192).
        if w == 3 * fh || w == 4 * fh || w == 5 * fh {
            return (fh, fh);
        }
        // Tall 3:4 frames across 3, 4, or 5 columns (e.g. 36×64, 48×64, 60×64).
        for cols in [3u32, 4, 5] {
            if w.is_multiple_of(cols) && (w / cols) * 4 == fh * 3 {
                return (w / cols, fh);
            }
        }
        if w.is_multiple_of(3) {
            return (w / 3, fh);
        }
        if w.is_multiple_of(4) {
            return (w / 4, fh);
        }
        if w.is_multiple_of(5) {
            return (w / 5, fh);
        }
        return (w, fh);
    }
    (w.max(1), h.max(1))
}

/// Decode a PNG walk sheet from in-memory bytes (the VFS counterpart of
/// `WalkSprite::load`, which is disk-only).
fn decode_walk_sheet_auto(
    bytes: &[u8],
    path: &str,
    meta: WalkSheetMeta,
) -> Result<WalkSprite, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("decode {path}: {e}"))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let (frame_w, frame_h) = detect_walk_frame_size(w, h, meta);
    let pixels = img
        .pixels()
        .map(|p| Rgba::new(p.0[0], p.0[1], p.0[2], p.0[3]))
        .collect();
    WalkSprite::from_rgba(pixels, w, h, frame_w, frame_h)
}

/// Resolve native exports directly. For Boa scenes, probe the generated source
/// before the VM resolves the export during activation.
fn scene_has_fn(project: &LoadedProject, scene: &str, fn_name: &str) -> bool {
    if let Some(native) = project.native_scenes.get(scene) {
        return native.function(fn_name).is_some();
    }
    #[cfg(feature = "script-boa")]
    if let Some(js) = project.scene_js(scene) {
        return js.contains(&format!("storyline_{fn_name}"))
            || js.contains(&format!("function {fn_name}"))
            || js.contains(&format!("as {fn_name} }}"));
    }
    false
}

/// True only when `scene` genuinely defines an `@on_load` handler (`<Scene>OnLoad`),
/// never aliasing a `@storyline("<Scene>OnLoad")` export (`storyline_<Scene>OnLoad`).
fn scene_has_onload(project: &LoadedProject, scene: &str) -> bool {
    let onload = format!("{scene}OnLoad");
    if let Some(native) = project.native_scenes.get(scene) {
        return native.has_exact_function(&onload);
    }
    #[cfg(feature = "script-boa")]
    if let Some(js) = project.scene_js(scene) {
        return js.contains(&format!("function {onload}("))
            || js.contains(&format!("as {onload} }}"));
    }
    false
}

/// True when `scene` exports an authored `@storyline("<authored>")` handler
/// (`storyline_<authored>`), distinguishing `@storyline("help")` from an
/// explicitly named `@storyline("storyline_help")`.
fn scene_has_authored_storyline(project: &LoadedProject, scene: &str, authored: &str) -> bool {
    let prefixed = format!("storyline_{authored}");
    if let Some(native) = project.native_scenes.get(scene) {
        return native.has_exact_function(&prefixed);
    }
    #[cfg(feature = "script-boa")]
    if let Some(js) = project.scene_js(scene) {
        return js.contains(&format!("function {prefixed}("))
            || js.contains(&format!("as {prefixed} }}"));
    }
    false
}

/// Directories `--watch` monitors: every DSL dir, the data root and the
/// gfx root (deduplicated; missing dirs are skipped by the watcher).
#[cfg(all(feature = "watch", not(target_arch = "wasm32")))]
fn watch_dirs(project: &LoadedProject) -> Vec<PathBuf> {
    let mut dirs = project.manifest().dsl_dirs(project.root());
    dirs.push(project.data_root().to_path_buf());
    if let Some(gfx) = project.gfx_root() {
        dirs.push(gfx.to_path_buf());
    }
    let mut seen = HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

/// First free tile scanning outward (Chebyshev rings) from the map centre.
/// "Free" = not map-solid and not occupied by an NPC.
fn find_spawn(map: &RuntimeMap) -> (i32, i32) {
    find_spawn_with_states(map, &HashMap::new())
}

/// First free tile scanning outward (Chebyshev rings) from the map centre.
/// "Free" = not map-solid and not occupied by a visible NPC.
fn find_spawn_with_states(map: &RuntimeMap, object_states: &HashMap<String, bool>) -> (i32, i32) {
    let (cx, cy) = (map.width() as i32 / 2, map.height() as i32 / 2);
    let free = |x: i32, y: i32| {
        !map.is_blocked(x, y)
            && !map.objects().npcs.iter().any(|n| {
                RunnerGame::npc_visible_in(map.id(), n, object_states) && (n.x, n.y) == (x, y)
            })
    };
    let max_r = (map.width().max(map.height()) as i32) + 1;
    for r in 0..max_r {
        for dy in -r..=r {
            for dx in -r..=r {
                if dx.abs().max(dy.abs()) != r {
                    continue; // ring perimeter only
                }
                let (x, y) = (cx + dx, cy + dy);
                if free(x, y) {
                    return (x, y);
                }
            }
        }
    }
    (cx, cy)
}

/// Held D-pad direction (Up > Down > Left > Right priority, as wuxia).
fn held_direction(input: &InputState) -> Option<Direction> {
    if input.is_held(GbButton::Up) {
        Some(Direction::Up)
    } else if input.is_held(GbButton::Down) {
        Some(Direction::Down)
    } else if input.is_held(GbButton::Left) {
        Some(Direction::Left)
    } else if input.is_held(GbButton::Right) {
        Some(Direction::Right)
    } else {
        None
    }
}

/// Unit step delta for a cardinal direction.
fn direction_delta(dir: Direction) -> (i32, i32) {
    match dir {
        Direction::Down => (0, 1),
        Direction::Up => (0, -1),
        Direction::Left => (-1, 0),
        Direction::Right => (1, 0),
    }
}

/// `"down"`/`"up"`/`"left"`/`"right"` sidecar string → [`Direction`].
fn parse_facing(facing: &str) -> Direction {
    match facing {
        "up" => Direction::Up,
        "left" => Direction::Left,
        "right" => Direction::Right,
        _ => Direction::Down,
    }
}

/// [`Direction`] → the sidecar/save string form (inverse of [`parse_facing`]).
fn facing_name(dir: Direction) -> &'static str {
    match dir {
        Direction::Down => "down",
        Direction::Up => "up",
        Direction::Left => "left",
        Direction::Right => "right",
    }
}

/// Wrap `text` into pages of at most [`DIALOG_LINES_PER_PAGE`] lines each
/// for a viewport of width `screen_w` pixels (always at least one page).
pub(crate) fn paginate_for(text: &str, screen_w: u32, with_portrait: bool) -> VecDeque<String> {
    let cols = (screen_w / 8).max(16) as usize;
    let full_budget = (cols.saturating_sub(2)) * 8;
    let width_px = if with_portrait {
        full_budget.saturating_sub(48).max(64)
    } else {
        full_budget
    };
    let lines = wrap_lines(text, width_px, 4096);
    let mut pages: VecDeque<String> = lines
        .chunks(DIALOG_LINES_PER_PAGE)
        .map(|chunk| chunk.join("\n"))
        .collect();
    if pages.is_empty() {
        pages.push_back(String::new());
    }
    pages
}

pub(crate) fn dialog_area_for(screen_w: u32, screen_h: u32) -> TileRect {
    let cols = (screen_w / 8).max(16);
    let rows = (screen_h / 8).max(12);
    TileRect::new(0, rows.saturating_sub(6), cols, 6)
}

/// The shared dialogue [`MenuConfig`] for `(screen_w, screen_h)`.
fn dialog_config_for(screen_w: u32, screen_h: u32) -> MenuConfig {
    let area = dialog_area_for(screen_w, screen_h);
    MenuConfig::new(
        area,
        None,
        TileRect::new(area.tx + 1, area.ty + 1, area.tw - 2, area.th - 2),
        Default::default(),
    )
}

/// Draw the bottom dialogue textbox with one page of text (classic palette).
#[allow(dead_code)]
pub(crate) fn draw_textbox(fb: &mut FrameBuffer, text: &str) {
    let cfg = dialog_config_for(fb.width, fb.height);
    let mut painter = FrameBufferPainter::new(fb);
    draw_dialog(text, &[cfg], &mut painter);
}

/// Draw the bottom dialogue textbox styled with `theme`.
pub(crate) fn draw_textbox_themed(fb: &mut FrameBuffer, text: &str, theme: &system_ui::UiTheme) {
    let cfg = dialog_config_for(fb.width, fb.height);
    let mut painter = FrameBufferPainter::new(fb).with_box_bg(theme.box_bg);
    draw_dialog_styled(
        text,
        &[cfg],
        theme.box_border,
        theme.box_ink,
        theme.box_cursor,
        &mut painter,
    );
}

/// Centered end card for dialogue-only projects whose entry scene finished:
/// the game name plus a localized "fin." so the screen isn't a void.
fn draw_end_card(fb: &mut FrameBuffer, game_name: &str, lang: &str) {
    let fin = if lang == "zh" { "完" } else { "fin." };
    let cx = fb.width / 2;
    let cy = fb.height / 2;
    let name_w = embedded_font::measure_text(game_name);
    embedded_font::draw_text(
        game_name,
        cx.saturating_sub(name_w / 2),
        cy.saturating_sub(20),
        Rgba::rgb(0xf0, 0xf0, 0xf0),
        fb,
    );
    let fin_w = embedded_font::measure_text(fin);
    embedded_font::draw_text(
        fin,
        cx.saturating_sub(fin_w / 2),
        cy,
        Rgba::rgb(0x90, 0x90, 0xa8),
        fb,
    );
}

/// Multiply every framebuffer pixel by `factor` (1.0 = unchanged, 0.0 = black).
fn darken(fb: &mut FrameBuffer, factor: f32) {
    for px in fb.data.chunks_exact_mut(4) {
        px[0] = (px[0] as f32 * factor) as u8;
        px[1] = (px[1] as f32 * factor) as u8;
        px[2] = (px[2] as f32 * factor) as u8;
    }
}

// ── placeholder people ──────────────────────────────────────────────────────

/// Palette of a procedurally drawn placeholder person.
struct PersonColors {
    outline: Rgba,
    skin: Rgba,
    body: Rgba,
}

/// The player's palette (red jacket, the classic protagonist read).
const PLAYER_COLORS: PersonColors = PersonColors {
    outline: Rgba::rgb(0x30, 0x18, 0x18),
    skin: Rgba::rgb(0xF0, 0xC8, 0xA0),
    body: Rgba::rgb(0xC8, 0x30, 0x30),
};

/// NPC body colours; the NPC id hashes into this palette.
const NPC_BODIES: [(u8, u8, u8); 6] = [
    (0x30, 0x58, 0xC8), // blue
    (0x38, 0x90, 0x40), // green
    (0x88, 0x48, 0xA8), // purple
    (0xC8, 0x78, 0x28), // orange
    (0x28, 0x98, 0x98), // teal
    (0x80, 0x58, 0x38), // brown
];

/// Per-NPC palette: body colour derived from the id hash.
fn npc_palette(id: u32) -> PersonColors {
    let (r, g, b) = NPC_BODIES[(id.wrapping_mul(2_654_435_761) >> 16) as usize % NPC_BODIES.len()];
    PersonColors {
        outline: Rgba::rgb(r / 3, g / 3, b / 3),
        skin: Rgba::rgb(0xF0, 0xC8, 0xA0),
        body: Rgba::rgb(r, g, b),
    }
}

/// Draw a ~12×14 two-tone placeholder person, centred on and bottom-aligned
/// to the `tile`-px tile whose top-left is `(sx, sy)` in screen pixels. Pure
/// code — no embedded assets. Eyes (or the back of the head when facing up)
/// give a 1-px facing indicator.
fn draw_person(
    fb: &mut FrameBuffer,
    sx: i32,
    sy: i32,
    tile: i32,
    facing: Direction,
    colors: &PersonColors,
) {
    const W: i32 = 12;
    const H: i32 = 14;
    let ox = sx + (tile - W) / 2;
    let oy = sy + tile - H;
    let (w, h) = (fb.width() as i32, fb.height() as i32);
    let mut put = |x: i32, y: i32, c: Rgba| {
        let (px, py) = (ox + x, oy + y);
        if px >= 0 && py >= 0 && px < w && py < h {
            fb.set_pixel(px as u32, py as u32, c);
        }
    };
    let fill = |x: i32, y: i32, fw: i32, fh: i32, c: Rgba, put: &mut dyn FnMut(i32, i32, Rgba)| {
        for dy in 0..fh {
            for dx in 0..fw {
                put(x + dx, y + dy, c);
            }
        }
    };

    // Head (6×5) and torso (8×7), 1-px outline.
    fill(3, 0, 6, 5, colors.outline, &mut put);
    fill(4, 1, 4, 3, colors.skin, &mut put);
    fill(2, 5, 8, 7, colors.outline, &mut put);
    fill(3, 6, 6, 5, colors.body, &mut put);
    // Legs.
    fill(3, 12, 2, 2, colors.outline, &mut put);
    fill(7, 12, 2, 2, colors.outline, &mut put);

    // Facing indicator on the face rows (skin spans x 4..8, y 1..4).
    match facing {
        Direction::Down => {
            put(4, 2, colors.outline);
            put(7, 2, colors.outline);
        }
        Direction::Left => put(4, 2, colors.outline),
        Direction::Right => put(7, 2, colors.outline),
        Direction::Up => fill(4, 1, 4, 3, colors.outline, &mut put), // back of the head
    }
}
