//! The generic, data-driven battle system for `dotzuki run` (parties + items).
//!
//! A project opts in with a top-level `battle` section in its
//! `.dotzuki-editor.json` (see [`crate::manifest::BattleSection`] and
//! `docs/reference/project-manifest.md`). Combatants are plain data-table records
//! (`<dataRoot>/<tableDir>/<id>.json`); skills are records of the skills
//! table; the optional rules file (dotzuki-rules `Ruleset` RON) contributes the
//! type chart and — when it declares `effects` — **RON effect hooks** (v2-a):
//! `kind: Move` records take over the matching skills and `kind: Status`
//! records define statuses, all executed through the engine's effect-stack
//! interpreter (see [`hooks`]). This module owns everything battle-side:
//! config resolution, record loading, the damage formula, the turn loop, and
//! the placeholder battle screen.
//!
//! # The standard formula (v1)
//!
//! Per damaging hit, all integer math:
//!
//! 1. `eff = raw × stage_mult` per stat — stage ∈ −4..=+4, ×(4+stage)/4 for
//!    positive stages, ×4/(4−stage) for negative (+1 = ×1.25, −1 = ×0.8).
//! 2. `base = power × eff_atk / max(1, eff_def)`.
//! 3. variance: `× (85 + rng%16) / 100` (one rng byte).
//! 4. crit: one rng byte; `rng % 16 == 0` (1/16) ⇒ ×3/2.
//! 5. effectiveness: ×`num`/`den` from the type chart (skill `element` vs the
//!    defender's `element` field; no edge ⇒ 1×).
//! 6. `damage = max(1, …)`.
//!
//! Accuracy: one rng byte; the hit lands iff `rng % 100 < accuracy`. Every
//! skill use consumes the accuracy byte first; damaging skills then consume
//! the variance and crit bytes (heal/buff/debuff consume only accuracy).
//!
//! # Parties (v2-b)
//!
//! The player's party is EVERY record of the party table (sorted by record
//! id; a 1-record party behaves like v1). The runner owns the persistent
//! party state — each member's current HP/MP/status survives between
//! battles (a member at 0 HP stays fainted until healed) — while base stats
//! are rebuilt from the records at every battle start. The first LIVING
//! member leads. The root menu offers **Fight** (the skill menu), **Party**
//! (switch to a living non-active member — consumes the player's turn), and
//! **Item** (when the manifest has an `items` block). When the active member
//! faints the player is FORCED to pick a replacement (a free action; the
//! enemy's deferred action then resolves against the new member); with no
//! living member left, the battle is lost. Stat stages reset on switch-in;
//! statuses persist with the member (the RON mirror is re-built from the
//! member's current state on switch).
//!
//! # Items (v2-b)
//!
//! With a manifest `items` block (`{ table, healField, starting }`), records
//! of the items table with a positive `healField` number are battle-usable:
//! the Item menu lists them while the inventory count is positive, and using
//! one heals the active member (capped at max), decrements the count, and
//! consumes the player's turn. The runner owns the inventory between battles
//! (initialized from `starting`). Free-text `effect` fields are display-only.
//!
//! # Turn loop
//!
//! The runner owns menu selection and narration. [`StackDriver::drive_turn`]
//! orders actions and residuals, interrupts a round on a faint, and returns
//! an unspent enemy action for forced replacement. Fight resolves by effective
//! speed with player-first ties. Switch and Item resolve before the enemy
//! chooses its highest-power affordable skill. Run ends a wild battle.
//!
//! # RON effect hooks (v2-a)
//!
//! When the rules file declares `effects`, a `kind: Move` record whose `id`
//! matches a skill id **takes over that skill**: its `power`/`type`/
//! `accuracy`/`cost` fields override the table record (absent fields fall
//! back), and the action runs through the stack interpreter instead of the
//! built-in category behavior — MP gate → accuracy → `BeforeMove`
//! gate (if subscribed) → damage precompute (the v1 formula → `ctx.mv.damage`) →
//! `ModifyDamage` → `Effectiveness` → `Damage` → `DamagingHit` → `AfterMove`
//! (the minimon/wuxia fire order). When the record subscribes to
//! `Effectiveness`, the hooks own the scaling (author `ApplyTypeChart` for
//! the chart); otherwise the v1 direct chart application applies in the
//! precompute. A `kind: Status` record defines a status for
//! `InflictStatus{status}` ops; its `Residual` hooks run after the afflicted
//! combatant's action. Skills with NO matching RON record keep the v1
//! built-in category behavior byte-for-byte (full backwards compat). The
//! engine mirrors track the ACTIVE member — re-built on switch-in (stages
//! reset, status carried, the old battler's volatiles dropped).
//!
//! # EXP & levels (v2-c)
//!
//! With an optional `battle.levels` manifest block (all keys optional:
//! `{ expField: "exp", levelField: "level", curve: { base: 8, exponent: 3 },
//! growth: 0.05, maxLevel: 100 }`), a combatant's effective stat is
//! `floor(raw × (1 + growth × (level − 1)))` — applied wherever raw record
//! stats are read (battle build, the RON mirror rides the same values, the
//! menu Party view), with the level coming from the record's `levelField`
//! (default 1 ⇒ ×1, numerically identical to v1). On a win each NON-fainted
//! party member gains the enemy's `expField` value (0 when absent), then
//! levels up while `exp >= exp_to_next(level)` and `level < maxLevel`
//! (`exp_to_next(L) = curve.base × L^curve.exponent`); a level-up recomputes
//! the member's stats and heals the max-HP/MP DELTAS into the current pools.
//! Per-member `level` + `exp` ride the persistent party state and the save.
//! Without the block nothing changes: no EXP narration, no growth.
//!
//! # Encounters, trainer battles & Run (v2-d)
//!
//! An optional `battle.encounters` block (`{ "table": "encounters" }`) names
//! an ENCOUNTER table whose records describe enemy parties:
//! `{ "id", "name", "enemies": ["slime", "bat"], "trainer": true, "money": 80 }`.
//! `startBattle("x")` resolves in this order: an encounter record `x` (when
//! the block is set) → a single enemy record `x` (implicitly wild, v1
//! behavior) → the first enemy record + a warning. Unknown enemy ids INSIDE
//! an encounter record are a clear error at battle start (and a `dotzuki check`
//! schema diagnostic covers the block itself). In an encounter battle the
//! enemy side is a QUEUE: the active enemy faints → the next is sent out
//! (narrated `"Foe sent out Bat!"`, a fresh combatant with its own stats and
//! no status; the RON mirror is rebuilt and its volatiles dropped) — the
//! round then ends. The battle is won when the queue empties; the EXP award
//! is the SUM of every defeated enemy's `expField`. A trainer encounter
//! (`trainer: true`, default false) pays its `money` (default 0) on a win
//! (narrated `"Got 80 G for winning!"`) and BLOCKS the Run action.
//!
//! The root menu's **Run** entry (Fight/Party/Item/Run) ends a WILD battle
//! on the spot — narration `"Got away safely!"`, outcome `"run"` (no
//! EXP/money; the party state carries over as after any battle) — and is
//! blocked in trainer battles (`"Can't escape from a trainer battle!"`, the
//! turn NOT consumed). Scenes branching on `result == "win"` treat `"run"`
//! as not-won (the third outcome string).
//!
//! # Abilities, held items & weather (v2-e)
//!
//! The remaining RON kinds are live. A combatant record's optional `ability`
//! field names a `kind: Ability` record; its `SwitchIn` hooks fire at battle
//! start and on every switch-in of the ACTIVE combatant (benched members'
//! abilities are inert), narrated with an intro line (`"Aria's
//! Intimidate!"`). Move hooks default to the attacker's ability and held
//! item. A hook with `holder: Defender` participates in incoming moves.
//! A combatant's `heldItem` names a `kind: Item` record whose `Residual`
//! hooks run after the holder's skill actions. Held items are
//! persistent flags — nothing consumes them (berries are out of scope). A
//! `kind: Weather` record's `FieldResidual` hooks fire on each combatant's
//! residual while the weather is active; a scene arms the weather with
//! `setWeather("sandstorm")` / clears it with `clearWeather()` before
//! `startBattle` — the weather is battle-local (narrated at battle start,
//! dropped at battle end, never saved).
//!
//! # Remaining limits (documented in the spec)
//!
//! RON actions clamp HP and MP to the engine's `u16` pools. Inventory items
//! heal living members. Scenes arm battle-local weather. A lost battle returns
//! `"lose"` to the scene and triggers the whiteout after its dialogue finishes.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::ControlFlow;
use std::sync::Arc;

use crate::game::list::{draw_list_themed, ListCursor, Placement};
use crate::game::system_ui::UiTheme;
use anyhow::{Context, Result};
use dotzuki_engine::battle::stack::{
    run_event, BattleCtx, CollectedHandler, EffectId, Event, FirstMover, RelayVar, StackDriver,
    TurnPhase,
};
use dotzuki_engine::battle::BattlerRef;
use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_renderer::embedded_font;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_renderer::layout_engine::types::{DataContext, DataValue};
use dotzuki_rules::{HookHolder, ResolverKind};

use crate::game::draw_textbox_themed;
use crate::manifest::{BattleLevels, BattleStats, DEFAULT_RULES_FILE};
use crate::project::LoadedProject;
use crate::vfs::join_path;

use dotzuki_rules::CompiledHook;
use hooks::{BattleRules, HookState};

pub mod hooks;

/// The built-in fallback skill every combatant can use (no cost).
pub const BASIC_ATTACK_NAME: &str = "Attack";
/// Built-in Attack power.
pub const BASIC_ATTACK_POWER: u32 = 40;
/// Built-in Attack accuracy.
pub const BASIC_ATTACK_ACCURACY: u32 = 100;
/// Stat stages clamp to −4..=+4.
const MAX_STAGE: i8 = 4;

// ── rng ─────────────────────────────────────────────────────────────────────

/// The battle's entropy source: a byte stream. Accuracy, variance and crit
/// all fold bytes, so a scripted stream replays a battle exactly (tests).
pub trait BattleRng {
    /// Draw the next byte.
    fn byte(&mut self) -> u8;
}

/// Production rng: a xorshift64\* PRNG seeded per battle.
pub struct XorshiftRng(u64);

impl XorshiftRng {
    /// Seed a generator (a zero seed is remapped — xorshift sticks at 0).
    pub fn seed(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }
}

impl BattleRng for XorshiftRng {
    fn byte(&mut self) -> u8 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 56) as u8
    }
}

/// Deterministic byte-scripted rng (tests / `RunnerOptions::rng_script`).
/// Bytes are consumed in order, cycling back to the start on exhaustion, so a
/// short script can drive an arbitrarily long battle. An empty script yields
/// zeros (always hits, min variance, always crits).
pub struct ScriptedRng {
    bytes: Vec<u8>,
    idx: usize,
}

impl ScriptedRng {
    /// A scripted stream cycling over `bytes`.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self { bytes, idx: 0 }
    }
}

impl BattleRng for ScriptedRng {
    fn byte(&mut self) -> u8 {
        if self.bytes.is_empty() {
            return 0;
        }
        let b = self.bytes[self.idx];
        self.idx = (self.idx + 1) % self.bytes.len();
        b
    }
}

// ── type chart ──────────────────────────────────────────────────────────────

/// The `(attacking element, defending element) → [num, den]` relation parsed
/// from the rules file's `type_chart`. Element names match case-insensitively;
/// missing pairs are neutral (1×).
#[derive(Debug, Default, Clone)]
pub struct TypeChart {
    edges: Arc<HashMap<(String, String), (u32, u32)>>,
}

impl TypeChart {
    /// Build a chart from a parsed dotzuki-rules [`dotzuki_rules::Ruleset`].
    pub fn from_ruleset(ruleset: &dotzuki_rules::Ruleset) -> Self {
        let mut edges = HashMap::new();
        for entry in &ruleset.type_chart {
            edges.insert(
                (entry.atk.to_lowercase(), entry.def.to_lowercase()),
                (entry.mult.num, entry.mult.den.max(1)),
            );
        }
        Self {
            edges: Arc::new(edges),
        }
    }

    /// The `[num, den]` multiplier for an attack of element `atk` against a
    /// defender of element `def`; `(1, 1)` when either side is untyped or the
    /// pair has no edge.
    pub fn mult(&self, atk: Option<&str>, def: Option<&str>) -> (u32, u32) {
        let (Some(atk), Some(def)) = (atk, def) else {
            return (1, 1);
        };
        self.edges
            .get(&(atk.to_lowercase(), def.to_lowercase()))
            .copied()
            .unwrap_or((1, 1))
    }
}

// ── skills ──────────────────────────────────────────────────────────────────

/// What a skill does when it connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillCategory {
    /// Deal `power`-based damage to the target.
    Damage,
    /// Restore the user's HP by `power` (capped at max).
    Heal,
    /// Raise one of the user's stat stages by 1.
    Buff,
    /// Lower one of the target's stat stages by 1.
    Debuff,
}

/// Procedural elemental / action VFX archetype rendered during battle turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VfxKind {
    Slash,
    Fire,
    Water,
    Lightning,
    Grass,
    Shadow,
    Heal,
    Buff,
    Debuff,
}

impl VfxKind {
    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag.trim().to_ascii_lowercase().as_str() {
            "slash" | "strike" | "physical" | "normal" | "cut" => Some(Self::Slash),
            "fire" | "flame" | "ember" | "burn" => Some(Self::Fire),
            "water" | "aqua" | "bubble" | "ice" | "frost" => Some(Self::Water),
            "lightning" | "electric" | "thunder" | "spark" | "bolt" => Some(Self::Lightning),
            "grass" | "leaf" | "nature" | "wind" | "earth" => Some(Self::Grass),
            "shadow" | "dark" | "void" | "poison" | "venom" | "ghost" => Some(Self::Shadow),
            "heal" | "cure" | "recover" | "light" | "holy" => Some(Self::Heal),
            "buff" | "aura" | "guard" | "boost" => Some(Self::Buff),
            "debuff" | "curse" | "weaken" => Some(Self::Debuff),
            _ => None,
        }
    }

    pub fn for_skill(skill: &Skill) -> Self {
        if let Some(tag) = skill.vfx.as_deref().and_then(Self::from_tag) {
            return tag;
        }
        match skill.category {
            SkillCategory::Heal => return Self::Heal,
            SkillCategory::Buff => return Self::Buff,
            SkillCategory::Debuff => return Self::Debuff,
            SkillCategory::Damage => {}
        }
        if let Some(elem) = skill.element.as_deref().and_then(Self::from_tag) {
            return elem;
        }
        Self::Slash
    }
}

/// Decoded RGBA battle sprite (single-frame PNG or horizontal multi-frame strip).
#[derive(Debug, Clone)]
pub struct BattleSprite {
    pub frame_w: u32,
    pub frame_h: u32,
    pub frame_count: u32,
    pub sheet_w: u32,
    /// Row-major RGBA8 pixels (`sheet_w * frame_h * 4`).
    pub pixels: Arc<Vec<u8>>,
}

impl BattleSprite {
    /// Decode a PNG buffer into a single-frame or horizontal-strip [`BattleSprite`].
    pub fn from_png_bytes(bytes: &[u8], explicit_frames: Option<u32>) -> Result<Self> {
        let rgba = image::load_from_memory(bytes)
            .context("failed to decode battle sprite PNG")?
            .to_rgba8();
        let (sheet_w, sheet_h) = rgba.dimensions();
        anyhow::ensure!(sheet_w > 0 && sheet_h > 0, "empty battle sprite PNG");
        let frame_count = match explicit_frames.filter(|&n| n >= 1 && sheet_w >= n) {
            Some(n) => n,
            None if sheet_w > sheet_h
                && sheet_w.is_multiple_of(sheet_h)
                && sheet_w / sheet_h <= 8 =>
            {
                sheet_w / sheet_h
            }
            None => 1,
        };
        let frame_w = (sheet_w / frame_count).max(1);
        Ok(Self {
            frame_w,
            frame_h: sheet_h,
            frame_count,
            sheet_w,
            pixels: Arc::new(rgba.into_raw()),
        })
    }

    /// Blit `frame_idx` centered inside `(slot_x, slot_y, slot_w, slot_h)` with
    /// integer pixel-art upscaling for small sprites, alpha blending, and an
    /// optional hit-flash white tint.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        fb: &mut FrameBuffer,
        frame_idx: u32,
        slot_x: i32,
        slot_y: i32,
        slot_w: i32,
        slot_h: i32,
        flash_white: bool,
    ) {
        let frame = frame_idx % self.frame_count.max(1);
        let scale = if self.frame_w <= 28 && self.frame_h <= 28 {
            2i32
        } else {
            1i32
        };
        let draw_w = self.frame_w as i32 * scale;
        let draw_h = self.frame_h as i32 * scale;
        let dst_x0 = slot_x + (slot_w - draw_w) / 2;
        // Anchor near bottom of combatant slot so feet rest on the shadow.
        let dst_y0 = slot_y + slot_h - draw_h;
        let fb_w = fb.width() as i32;
        let fb_h = fb.height() as i32;

        // Subtle ground shadow ellipse beneath sprite.
        let shadow_rx = (draw_w * 2 / 5).max(10);
        let shadow_ry = (shadow_rx / 4).max(3);
        let shadow_cx = slot_x + slot_w / 2;
        let shadow_cy = slot_y + slot_h - 2;
        draw_shadow_ellipse(fb, shadow_cx, shadow_cy, shadow_rx, shadow_ry);

        let src_x_base = frame * self.frame_w;
        for sy in 0..self.frame_h {
            for sx in 0..self.frame_w {
                let idx = ((sy * self.sheet_w + (src_x_base + sx)) * 4) as usize;
                let Some(px) = self.pixels.get(idx..idx + 4) else {
                    continue;
                };
                let sa = px[3];
                if sa == 0 {
                    continue;
                }
                let (sr, sg, sb) = if flash_white {
                    (
                        px[0].saturating_add(180),
                        px[1].saturating_add(180),
                        px[2].saturating_add(180),
                    )
                } else {
                    (px[0], px[1], px[2])
                };
                for oy in 0..scale {
                    let py = dst_y0 + sy as i32 * scale + oy;
                    if py < 0 || py >= fb_h {
                        continue;
                    }
                    for ox in 0..scale {
                        let px_x = dst_x0 + sx as i32 * scale + ox;
                        if px_x < 0 || px_x >= fb_w {
                            continue;
                        }
                        blend_pixel(fb, px_x as u32, py as u32, Rgba::new(sr, sg, sb, sa));
                    }
                }
            }
        }
    }
}

/// Alpha-blend `src` onto `fb` at `(x, y)`.
pub(crate) fn blend_pixel(fb: &mut FrameBuffer, x: u32, y: u32, src: Rgba) {
    if src.a == 0 {
        return;
    }
    if src.a == 255 {
        fb.set_pixel(x, y, src);
        return;
    }
    if let Some(dst) = fb.get_pixel(x, y) {
        let a = u16::from(src.a);
        let inv = 255 - a;
        let r = ((u16::from(src.r) * a + u16::from(dst.r) * inv + 127) / 255) as u8;
        let g = ((u16::from(src.g) * a + u16::from(dst.g) * inv + 127) / 255) as u8;
        let b = ((u16::from(src.b) * a + u16::from(dst.b) * inv + 127) / 255) as u8;
        fb.set_pixel(x, y, Rgba::new(r, g, b, 255));
    }
}

fn draw_shadow_ellipse(fb: &mut FrameBuffer, cx: i32, cy: i32, rx: i32, ry: i32) {
    if rx <= 0 || ry <= 0 {
        return;
    }
    let fb_w = fb.width() as i32;
    let fb_h = fb.height() as i32;
    let rx2 = i64::from(rx) * i64::from(rx);
    let ry2 = i64::from(ry) * i64::from(ry);
    let rhs = rx2 * ry2;
    for dy in -ry..=ry {
        let py = cy + dy;
        if py < 0 || py >= fb_h {
            continue;
        }
        for dx in -rx..=rx {
            let px = cx + dx;
            if px < 0 || px >= fb_w {
                continue;
            }
            let lhs = i64::from(dx) * i64::from(dx) * ry2 + i64::from(dy) * i64::from(dy) * rx2;
            if lhs <= rhs {
                blend_pixel(fb, px as u32, py as u32, Rgba::new(0x08, 0x0A, 0x10, 110));
            }
        }
    }
}

/// A usable skill (a record of the skills table, or the built-in Attack).
#[derive(Debug, Clone)]
pub struct Skill {
    /// Record id (`"basic"` for the built-in Attack).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Base power (damage, or heal amount); 0 for pure stage skills.
    pub power: u32,
    /// Accuracy percent (hit iff `rng % 100 < accuracy`).
    pub accuracy: u32,
    /// Optional attacking element (type-chart lookups).
    pub element: Option<String>,
    /// Optional explicit visual effect tag (`"slash"`, `"fire"`, `"water"`,
    /// `"lightning"`, `"heal"`, `"buff"`, `"debuff"`).
    pub vfx: Option<String>,
    /// What the skill does (v1 built-in behavior; unused when `ron` is set).
    pub category: SkillCategory,
    /// Stat key (`"attack"` / `"defense"` / `"speed"` / `"hp"`) a buff/debuff
    /// moves; default `"attack"`.
    pub stat: String,
    /// Resource (MP) cost.
    pub cost: u32,
    /// Whether a `kind: Move` RON record took this skill over (its hooks run
    /// through the stack interpreter instead of the built-in category).
    pub ron: bool,
}

/// The built-in basic Attack every combatant falls back to.
pub fn basic_attack() -> Skill {
    Skill {
        id: "basic".to_string(),
        name: BASIC_ATTACK_NAME.to_string(),
        power: BASIC_ATTACK_POWER,
        accuracy: BASIC_ATTACK_ACCURACY,
        element: None,
        vfx: None,
        category: SkillCategory::Damage,
        stat: "attack".to_string(),
        cost: 0,
        ron: false,
    }
}

/// Parse a skill record. `category` comes from the configured category field
/// (case-insensitive): `attack`/`damage` → Damage, `heal` → Heal, `buff` →
/// Buff, `debuff` → Debuff; anything unrecognized → Damage. A matching
/// `kind: Move` RON record then overrides `power`/`accuracy`/`element`/`cost`
/// and marks the skill RON-driven.
fn skill_from_record(id: &str, record: &serde_json::Value, setup: &BattleSetup) -> Skill {
    let category = match get_str(record, &setup.category_field)
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "heal" => SkillCategory::Heal,
        "buff" => SkillCategory::Buff,
        "debuff" => SkillCategory::Debuff,
        // "attack" | "damage" | unrecognized → damage.
        _ => SkillCategory::Damage,
    };
    let stat = normalize_stat_key(get_str(record, "stat").unwrap_or("attack"));
    let mut skill = Skill {
        id: id.to_string(),
        name: get_str(record, "name").unwrap_or(id).to_string(),
        power: get_num(record, "power").unwrap_or(0),
        accuracy: get_num(record, "accuracy").unwrap_or(100),
        element: get_str(record, "element").map(str::to_string),
        vfx: get_str(record, "vfx").map(str::to_string),
        category,
        stat,
        cost: get_num(record, &setup.cost_field).unwrap_or(0),
        ron: false,
    };
    if let Some(ron_move) = setup.ron_move(id) {
        skill.ron = true;
        if let Some(power) = ron_move.power {
            skill.power = power;
        }
        if let Some(accuracy) = ron_move.accuracy {
            skill.accuracy = accuracy;
        }
        if let Some(mtype) = &ron_move.mtype {
            skill.element = Some(mtype.clone());
        }
        if let Some(cost) = ron_move.cost {
            skill.cost = cost;
        }
    }
    skill
}

/// Map an arbitrary `stat` field value onto a known stat key.
fn normalize_stat_key(stat: &str) -> String {
    match stat.to_lowercase().as_str() {
        "hp" => "hp",
        "defense" | "def" => "defense",
        "speed" | "spd" => "speed",
        // "attack" | "atk" | unknown → attack.
        _ => "attack",
    }
    .to_string()
}

/// Display label for a stat key ("Aria's Attack rose!").
fn stat_label(stat: &str) -> &str {
    match stat {
        "hp" => "HP",
        "defense" => "Defense",
        "speed" => "Speed",
        _ => "Attack",
    }
}

// ── combatants ──────────────────────────────────────────────────────────────

/// Stat stages (−4..=+4) for the four stat roles. `hp` is tracked for
/// completeness but unused by the v1 formula.
#[derive(Debug, Clone, Default)]
pub struct Stages {
    /// HP stage (unused by the v1 formula).
    pub hp: i8,
    /// Attack stage.
    pub attack: i8,
    /// Defense stage.
    pub defense: i8,
    /// Speed stage (affects turn order).
    pub speed: i8,
}

impl Stages {
    fn bump(&mut self, stat: &str, delta: i8) {
        let stage = match stat {
            "hp" => &mut self.hp,
            "defense" => &mut self.defense,
            "speed" => &mut self.speed,
            _ => &mut self.attack,
        };
        *stage = (*stage + delta).clamp(-MAX_STAGE, MAX_STAGE);
    }

    /// The stage of a stat (RON stat names accepted — aliases normalize).
    pub fn get(&self, stat: &str) -> i8 {
        match normalize_stat_key(stat).as_str() {
            "hp" => self.hp,
            "defense" => self.defense,
            "speed" => self.speed,
            _ => self.attack,
        }
    }

    /// Set a stat's stage absolutely (clamped to ±4; the mirror sync-back).
    pub fn set(&mut self, stat: &str, value: i8) {
        let value = value.clamp(-MAX_STAGE, MAX_STAGE);
        match normalize_stat_key(stat).as_str() {
            "hp" => self.hp = value,
            "defense" => self.defense = value,
            "speed" => self.speed = value,
            _ => self.attack = value,
        }
    }
}

/// The stage multiplier: ×(4+stage)/4 above 0, ×4/(4−stage) below (+1 =
/// ×1.25, −1 = ×0.8). Stages clamp to ±4.
pub fn stage_multiplier(raw: u32, stage: i8) -> u32 {
    match stage.clamp(-MAX_STAGE, MAX_STAGE) {
        s if s >= 0 => raw * (4 + s as u32) / 4,
        s => raw * 4 / (4 - s) as u32,
    }
}

/// A combatant's raw record stats, before the level-growth multiplier
/// (v2-c). Equal to the effective stats when levels are off or the level is
/// 1; the level-up recompute reads these.
#[derive(Debug, Clone, Copy)]
pub struct BaseStats {
    /// Raw max HP.
    pub max_hp: u32,
    /// Raw max resource.
    pub max_mp: u32,
    /// Raw attack.
    pub attack: u32,
    /// Raw defense.
    pub defense: u32,
    /// Raw speed.
    pub speed: u32,
}

/// The level-growth multiplier (v2-c): `floor(raw × (1 + growth × (level −
/// 1)))`. Level 1 (or 0) is always ×1 — records without a level field are
/// numerically identical to v1.
pub fn growth_stat(raw: u32, level: u8, growth: f64) -> u32 {
    let mult = 1.0 + growth * f64::from(level.saturating_sub(1));
    // The tiny epsilon keeps exact products (e.g. ×1.05 of 100) from
    // flooring one short on float representation error.
    ((raw as f64 * mult) + 1e-9).floor().max(0.0) as u32
}

/// The exp curve (v2-c): `exp_to_next(L) = base × L^exponent` (integer,
/// saturating).
pub fn exp_to_next(base: u32, exponent: u32, level: u8) -> u32 {
    u64::from(base)
        .saturating_mul(u64::from(level).saturating_pow(exponent))
        .min(u64::from(u32::MAX)) as u32
}

/// A live combatant: one data-table record plus per-battle state (HP/MP
/// pools, stat stages). Rebuilt from its record for every battle (base stats
/// always fresh); the runner re-applies the persistent party state (current
/// HP/MP/status, v2-b; level/exp, v2-c) on top.
#[derive(Debug, Clone)]
pub struct Combatant {
    /// Record id (filename stem).
    pub id: String,
    /// Display name (`name` field, else the id).
    pub name: String,
    /// Optional element (`element` field) — the defending side of chart lookups.
    pub element: Option<String>,
    /// HP pool.
    pub hp: u32,
    /// Max HP (growth-applied when the levels block is present).
    pub max_hp: u32,
    /// Attack (growth-applied when the levels block is present).
    pub attack: u32,
    /// Defense (growth-applied when the levels block is present).
    pub defense: u32,
    /// Speed (growth-applied when the levels block is present).
    pub speed: u32,
    /// The record's level field (default 1; read by level-based RON ops
    /// and the `LevelGE` predicate). With a `levels` block it also drives
    /// the stat-growth multiplier and level-ups; the v1 formula ignores it.
    pub level: u8,
    /// Whether `level` was explicitly assigned/persisted (preserving e.g.
    /// `joinParty(id, 1)` across battles even without a `battle.levels` block).
    pub level_explicit: bool,
    /// Raw record stats (pre-growth), for the level-up recompute.
    pub base: BaseStats,
    /// EXP progress toward the next level (v2-c; persists on party members).
    pub exp: u32,
    /// The EXP this combatant awards when defeated (its `expField`; 0 when
    /// the levels block is absent or the field missing).
    pub exp_reward: u32,
    /// Stat stages (reset when the combatant switches in, v2-b).
    pub stages: Stages,
    /// Resource pool (0 when the manifest maps no `resource` field).
    pub mp: u32,
    /// Max resource.
    pub max_mp: u32,
    /// Move list (never empty: falls back to the built-in Attack).
    pub skills: Vec<Skill>,
    /// Explicitly authored base skills from the combatant's record (empty when
    /// no starting skills were authored and `basic_attack()` was synthesized),
    /// used to rebuild `skills` on downward level overrides and to preserve
    /// explicitly authored `"basic"` skills when unlocking `learnset` moves.
    pub base_skills: Vec<Skill>,
    /// True while `skills` holds only the synthesized `basic_attack()` fallback.
    pub synthetic_basic: bool,
    /// Equipped item ids keyed by slot id (carried through battle into save).
    pub equipment: HashMap<String, String>,
    /// The persistent non-volatile status (a `kind: Status` RON record id),
    /// carried between battles by the party state (v2-b).
    pub status: Option<String>,
    /// The combatant's ability: a `kind: Ability` RON record id (the record's
    /// `ability` field; v2-e). Fires at battle start / switch-in (`SwitchIn`)
    /// and joins the ACTIVE combatant's per-action event sequence. Benched
    /// members' abilities are inert.
    pub ability: Option<String>,
    /// The combatant's held item: a `kind: Item` RON record id (the record's
    /// `heldItem` field; v2-e). Fires like an ability — its `Residual` hooks
    /// run after each of the holder's actions (Leftovers-style). Items are
    /// persistent flags: nothing consumes them (no berries).
    pub held_item: Option<String>,
    /// Passive `rules.ron` effect ids granted by equipped items (filtered to
    /// verified RON effect ids so free-text `"effect": "ATK +6"` descriptions
    /// never pollute hook execution; supports multiple equipped passives).
    pub passive_effects: Vec<String>,
    /// Level-gated skills `[(required_level, skill), ...]` learned upon
    /// reaching `required_level`.
    pub learnset: Vec<(u8, Skill)>,
    /// Optional decoded PNG sprite (single-frame or horizontal multi-frame
    /// strip); `None` falls back to `draw_blob`.
    pub sprite: Option<BattleSprite>,
}

impl Combatant {
    /// Effective attack (stat × stage multiplier).
    pub fn eff_attack(&self) -> u32 {
        stage_multiplier(self.attack, self.stages.attack)
    }
    /// Effective defense.
    pub fn eff_defense(&self) -> u32 {
        stage_multiplier(self.defense, self.stages.defense)
    }
    /// Effective speed (turn order).
    pub fn eff_speed(&self) -> u32 {
        stage_multiplier(self.speed, self.stages.speed)
    }

    /// Recompute every effective stat from the raw record stats at the
    /// current level (v2-c level-up): max HP/MP move with the growth
    /// multiplier and the DELTAS heal into the current pools.
    pub fn recompute_stats(&mut self, levels: &LevelsSetup) {
        let grown = |raw: u32| growth_stat(raw, self.level, levels.growth);
        let (old_hp, old_mp) = (self.max_hp, self.max_mp);
        self.max_hp = grown(self.base.max_hp);
        self.max_mp = grown(self.base.max_mp);
        self.attack = grown(self.base.attack);
        self.defense = grown(self.base.defense);
        self.speed = grown(self.base.speed);
        self.hp = (self.hp + self.max_hp.saturating_sub(old_hp)).min(self.max_hp);
        self.mp = (self.mp + self.max_mp.saturating_sub(old_mp)).min(self.max_mp);
    }

    /// Ensure any `learnset` skills with `req_level <= self.level` are present
    /// in `self.skills` (returning the newly unlocked skills in order).
    /// Only replaces `"basic"` when it was synthesized as an empty-list fallback
    /// (`self.synthetic_basic == true`); an explicitly authored `"basic"` skill
    /// is always preserved.
    pub fn unlock_skills_up_to_level(&mut self) -> Vec<Skill> {
        let mut unlocked = Vec::new();
        for (req_lv, skill) in &self.learnset {
            if *req_lv <= self.level
                && (self.synthetic_basic || !self.skills.iter().any(|s| s.id == skill.id))
            {
                if self.synthetic_basic {
                    self.skills.clear();
                    self.synthetic_basic = false;
                }
                self.skills.push(skill.clone());
                unlocked.push(skill.clone());
            }
        }
        unlocked
    }

    /// Rebuild `self.skills` from `self.base_skills` (or the synthesized
    /// `basic_attack()` fallback when `base_skills` is empty) and unlock all
    /// `learnset` skills up to `self.level`. Used when `override_enemy_level`
    /// lowers a combatant's level below its initial construction level.
    pub fn rebuild_skills_for_level(&mut self) {
        if self.base_skills.is_empty() {
            self.skills = vec![basic_attack()];
            self.synthetic_basic = true;
        } else {
            self.skills = self.base_skills.clone();
            self.synthetic_basic = false;
        }
        let _ = self.unlock_skills_up_to_level();
    }
}

// ── persistent party state + items (v2-b) ───────────────────────────────────

/// A party member's persistent state, owned by the runner between battles:
/// current HP/MP, status, and (v2-c) level/exp. Base stats are rebuilt from
/// the record at every battle start; these pools carry over (a member at 0
/// HP stays fainted until healed).
#[derive(Debug, Clone)]
pub struct PartyMemberState {
    /// Party record id.
    pub id: String,
    /// Current HP (0 = fainted).
    pub hp: u32,
    /// Current MP (resource pool).
    pub mp: u32,
    /// The persistent status (a `kind: Status` RON record id), if any.
    pub status: Option<String>,
    /// Current level (v2-c; 1 when levels are off or the save predates them).
    pub level: u8,
    /// `true` when `level` came from an explicit assignment (`joinParty(id, lv)`,
    /// battle progression, or a save carrying `"level"`), distinguishing an
    /// explicit level-1 override from a legacy save that omitted `"level"`.
    pub level_explicit: bool,
    /// EXP progress toward the next level (v2-c).
    pub exp: u32,
    /// Equipped item ids keyed by slot id (`slot` → `item_id`).
    pub equipment: HashMap<String, String>,
}

impl PartyMemberState {
    /// Effective saved level to pass to [`resolve_combatant_level`], or `None`
    /// when `level == 1` came from a legacy save without an explicit `"level"`
    /// field on a project that has no `battle.levels` growth block.
    #[inline]
    pub fn effective_saved_level(&self, has_levels_block: bool) -> Option<u8> {
        (has_levels_block || self.level_explicit || self.level > 1).then_some(self.level)
    }
}

/// Stat deltas and optional passive `rules.ron` effect granted by an equippable item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EquipBonuses {
    pub hp: i32,
    pub mp: i32,
    pub attack: i32,
    pub defense: i32,
    pub speed: i32,
    pub effect: Option<String>,
    pub effects: Vec<String>,
}

impl EquipBonuses {
    /// Accumulate another item's bonuses into `self`.
    pub fn add(&mut self, other: &Self) {
        self.hp = self.hp.saturating_add(other.hp);
        self.mp = self.mp.saturating_add(other.mp);
        self.attack = self.attack.saturating_add(other.attack);
        self.defense = self.defense.saturating_add(other.defense);
        self.speed = self.speed.saturating_add(other.speed);
        if self.effect.is_none() {
            self.effect = other.effect.clone();
        }
        for eff in &other.effects {
            if !self.effects.contains(eff) {
                self.effects.push(eff.clone());
            }
        }
        if let Some(eff) = &other.effect {
            if !self.effects.contains(eff) {
                self.effects.push(eff.clone());
            }
        }
    }
}

fn signed_stat(val: &serde_json::Value, keys: &[&str]) -> i32 {
    for &k in keys {
        if let Some(v) = val.get(k) {
            if let Some(i) = v.as_i64() {
                return i.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
            }
            if let Some(f) = v.as_f64() {
                return f.round().clamp(i32::MIN as f64, i32::MAX as f64) as i32;
            }
        }
    }
    0
}

/// Parse equipment slot + stat bonuses from an item record (`None` if not equippable).
pub fn parse_equip_item(
    record: &serde_json::Value,
    slot_field: &str,
    effect_field: &str,
) -> Option<(String, EquipBonuses)> {
    let slot = record
        .get(slot_field)
        .or_else(|| record.get("slot"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_ascii_lowercase();
    let nested = record.get("bonuses");
    let read = |top: &[&str], sub: &[&str]| -> i32 {
        let direct = signed_stat(record, top);
        if direct != 0 {
            direct
        } else {
            nested.map_or(0, |b| signed_stat(b, sub))
        }
    };
    let effect = record
        .get(effect_field)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((
        slot,
        EquipBonuses {
            hp: read(&["hpBonus", "bonusHp"], &["hp", "maxHp"]),
            mp: read(&["mpBonus", "bonusMp"], &["mp", "maxMp"]),
            attack: read(&["atkBonus", "attackBonus", "bonusAtk"], &["atk", "attack"]),
            defense: read(
                &["defBonus", "defenseBonus", "bonusDef"],
                &["def", "defense"],
            ),
            speed: read(&["spdBonus", "speedBonus", "bonusSpd"], &["spd", "speed"]),
            effects: effect.iter().cloned().collect(),
            effect,
        },
    ))
}

/// Resolve a combatant's effective level (`1..=255`), shared by battle setup,
/// Party menu inspection, and `joinParty` initialization so `learnset` skills
/// unlock identically across battle and menu views.
///
/// - Explicit `level_override` (`> 0`, e.g. `joinParty(id, lv)` or simulation
///   overrides) always wins.
/// - When `levels_level_field` is `Some(field)` (`battle.levels` configured),
///   persistent `saved_level` wins over `record[field]` (defaulting to 1).
/// - When `levels_level_field` is `None` (no `battle.levels` block),
///   `record["level"]` is used (defaulting to 1), unless `saved_level` carries
///   an explicit non-default (`> 1`) override.
pub fn resolve_combatant_level(
    record: &serde_json::Value,
    levels_level_field: Option<&str>,
    saved_level: Option<u8>,
    level_override: Option<u8>,
) -> u8 {
    if let Some(ovr) = level_override.filter(|&lv| lv > 0) {
        return ovr;
    }
    let field = levels_level_field.unwrap_or("level");
    let record_level = get_num(record, field).unwrap_or(1).clamp(1, 255) as u8;
    saved_level
        .filter(|&lv| lv > 0)
        .unwrap_or(record_level)
        .max(1)
}

/// Parse a combatant record's `learnset` field into ordered `(level, skill_id)`
/// pairs. Accepts both `[{"level": 2, "skill": "fire-bolt"}]` (or `"skills": [...]`)
/// and `{"2": ["fire-bolt"]}` / `{"2": "fire-bolt"}`.
pub fn parse_learnset_entries(record: &serde_json::Value) -> Vec<(u8, String)> {
    let Some(val) = record.get("learnset") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match val {
        serde_json::Value::Array(arr) => {
            for entry in arr {
                let Some(lv) = get_num(entry, "level").map(|n| n.clamp(1, 255) as u8) else {
                    continue;
                };
                if let Some(id) = get_str(entry, "skill")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    out.push((lv, id.to_string()));
                }
                if let Some(list) = entry.get("skills").and_then(|v| v.as_array()) {
                    for s in list.iter().filter_map(|v| v.as_str()) {
                        let trimmed = s.trim();
                        if !trimmed.is_empty() {
                            out.push((lv, trimmed.to_string()));
                        }
                    }
                }
            }
        }
        serde_json::Value::Object(map) => {
            let mut pairs: Vec<(u8, Vec<String>)> = Vec::new();
            for (k, v) in map {
                let Ok(lv) = k.trim().parse::<u32>() else {
                    continue;
                };
                let lv = lv.clamp(1, 255) as u8;
                let mut ids = Vec::new();
                if let Some(s) = v.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        ids.push(trimmed.to_string());
                    }
                } else if let Some(arr) = v.as_array() {
                    for item in arr.iter().filter_map(|x| x.as_str()) {
                        let trimmed = item.trim();
                        if !trimmed.is_empty() {
                            ids.push(trimmed.to_string());
                        }
                    }
                }
                if !ids.is_empty() {
                    pairs.push((lv, ids));
                }
            }
            pairs.sort_by_key(|(lv, _)| *lv);
            for (lv, ids) in pairs {
                for id in ids {
                    out.push((lv, id));
                }
            }
        }
        _ => {}
    }
    out.sort_by_key(|(lv, _)| *lv);
    out
}

/// Apply signed equipment bonus to a positive base stat (clamped to >= `floor`).
pub fn apply_stat_bonus(base: u32, delta: i32, floor: u32) -> u32 {
    if delta >= 0 {
        base.saturating_add(delta as u32).max(floor)
    } else {
        base.saturating_sub(delta.unsigned_abs()).max(floor)
    }
}

/// Which non-volatile status(es) an item cures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CureTarget {
    /// Cures any persistent status (`"all"`, `"*"`, or `true`).
    All,
    /// Cures any status whose record id matches (case-insensitively).
    Statuses(Vec<String>),
}

impl CureTarget {
    /// Whether this cure removes `status` (`None` is never matched).
    pub fn matches(&self, status: Option<&str>) -> bool {
        let Some(status) = status else {
            return false;
        };
        match self {
            Self::All => true,
            Self::Statuses(list) => list.iter().any(|s| s.eq_ignore_ascii_case(status)),
        }
    }
}

/// Parse an item record's status-cure field (`true` / `"all"` / `"*"` / status
/// id / array of status ids).
pub fn parse_cure_target(record: &serde_json::Value, field: &str) -> Option<CureTarget> {
    match record.get(field)? {
        serde_json::Value::Bool(true) => Some(CureTarget::All),
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else if trimmed.eq_ignore_ascii_case("all") || trimmed == "*" {
                Some(CureTarget::All)
            } else {
                Some(CureTarget::Statuses(vec![trimmed.to_string()]))
            }
        }
        serde_json::Value::Array(arr) => {
            let list: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if list.is_empty() {
                None
            } else if list
                .iter()
                .any(|s| s.eq_ignore_ascii_case("all") || s == "*")
            {
                Some(CureTarget::All)
            } else {
                Some(CureTarget::Statuses(list))
            }
        }
        _ => None,
    }
}

/// Parse an item record's revive field: `true` revives with `heal` (or 50% max
/// HP when `heal == 0`, encoded as `revive_hp = 0`); a positive integer revives
/// with that exact HP cap.
pub fn parse_revive(record: &serde_json::Value, field: &str, heal: u32) -> (bool, u32) {
    match record.get(field) {
        Some(serde_json::Value::Bool(true)) => (true, heal),
        Some(serde_json::Value::Number(n)) => {
            let hp = n
                .as_u64()
                .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
                .unwrap_or(0)
                .min(u32::MAX as u64) as u32;
            if hp > 0 {
                (true, hp)
            } else {
                (false, 0)
            }
        }
        _ => (false, 0),
    }
}

/// A battle-usable item: a record of the items table with a positive HP heal,
/// MP restore, revive flag, or status cure. Free-text `effect` fields are
/// display-only.
#[derive(Debug, Clone)]
pub struct BattleItem {
    /// Record id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// HP restored on use (capped at max).
    pub heal: u32,
    /// MP/resource restored on use (capped at max).
    pub heal_mp: u32,
    /// Whether this item revives a fainted ally (`hp == 0`).
    pub revive: bool,
    /// HP restored when reviving (`0` = `max(1, max_hp / 2)`).
    pub revive_hp: u32,
    /// Status(es) cured on use, if any.
    pub cure_status: Option<CureTarget>,
}

impl BattleItem {
    /// Whether this item has at least one mechanical effect.
    pub fn is_usable(&self) -> bool {
        self.heal > 0 || self.heal_mp > 0 || self.revive || self.cure_status.is_some()
    }
}

// ── setup (manifest + rules resolution) ─────────────────────────────────────

/// The resolved battle configuration: record directories, field mapping and
/// the type chart. Built lazily on the first `startBattle` (projects without
/// a `battle` section never pay for it, and projects that never battle never
/// fail on a broken section).
pub struct BattleSetup {
    /// The project file backend every record read goes through.
    records: std::rc::Rc<crate::records::Records>,
    /// VFS access for loading combatant battle sprites from `gfx/`.
    files: Arc<dyn crate::vfs::ProjectFiles>,
    /// Project-relative graphics root (default `"gfx"`).
    gfx_root: String,
    /// Record dirs are project-relative POSIX paths (VFS key prefixes).
    party_dir: String,
    enemies_dir: String,
    /// The encounters table's record dir (v2-d): `None` when the manifest
    /// has no `encounters` block (every battle is a single wild enemy).
    encounters_dir: Option<String>,
    skills_dir: Option<String>,
    skills_field: String,
    category_field: String,
    cost_field: String,
    equip_slot_field: String,
    equip_effect_field: String,
    stats: BattleStats,
    resource: Option<String>,
    chart: TypeChart,
    ron: Option<Arc<BattleRules>>,
    /// Effect ids actually defined in `rules.ron` (`ruleset.effects`), used to
    /// distinguish passive RON effect ids on equipment from human-readable
    /// `"effect": "ATK +6"` descriptions.
    known_effect_ids: Arc<HashSet<String>>,
    /// Battle-usable items (v2-b): `None` when the manifest has no `items`
    /// block (no Item menu).
    items: Option<ItemsSetup>,
    /// EXP/level growth (v2-c): `None` when the manifest has no `levels`
    /// block (v1 behavior — no EXP, stats never grow).
    levels: Option<LevelsSetup>,
    /// When `true` (headless Monte Carlo simulation), skip combatant sprite PNG
    /// file reads and decoding entirely.
    skip_sprites: bool,
    /// Per-(dir, id, is_party) decoded sprite cache across multiple battles on
    /// the same [`BattleSetup`].
    sprite_cache: std::sync::Mutex<HashMap<(String, String, bool), Option<BattleSprite>>>,
}

/// The resolved levels half of a [`BattleSetup`] (v2-c).
#[derive(Debug, Clone)]
pub struct LevelsSetup {
    /// Enemy record field holding the EXP reward.
    pub exp_field: String,
    /// Combatant record field holding its starting level.
    pub level_field: String,
    /// Curve base (`exp_to_next(L) = base × L^exponent`).
    pub curve_base: u32,
    /// Curve exponent.
    pub curve_exponent: u32,
    /// Stat growth per level above 1 (0.05 ⇒ +5% per level).
    pub growth: f64,
    /// Level cap.
    pub max_level: u8,
}

impl LevelsSetup {
    /// Resolve the manifest `levels` block.
    fn from_manifest(levels: &BattleLevels) -> Self {
        Self {
            exp_field: levels.exp_field.clone(),
            level_field: levels.level_field.clone(),
            curve_base: levels.curve.base,
            curve_exponent: levels.curve.exponent,
            growth: levels.growth,
            max_level: levels.max_level.clamp(1, 255) as u8,
        }
    }

    /// EXP needed to advance from `level` (`base × level^exponent`).
    pub fn exp_to_next(&self, level: u8) -> u32 {
        exp_to_next(self.curve_base, self.curve_exponent, level)
    }

    /// The growth multiplier applied to a raw stat at `level`.
    pub fn growth(&self, raw: u32, level: u8) -> u32 {
        growth_stat(raw, level, self.growth)
    }
}

/// The resolved items half of a [`BattleSetup`] (v2-b).
struct ItemsSetup {
    /// Records directory of the items table (project-relative POSIX path).
    dir: String,
    /// The record field holding the heal amount.
    heal_field: String,
    /// The record field holding the MP restore amount.
    mp_field: String,
    /// The record field marking revive items.
    revive_field: String,
    /// The record field naming cured statuses.
    cure_field: String,
    /// The starting inventory (record id → count).
    starting: HashMap<String, u32>,
}

/// A parsed encounter record (v2-d): an ordered enemy party plus the
/// trainer flag and money reward.
struct Encounter {
    /// Display name (log/diagnostics only — battles narrate the enemies).
    name: String,
    /// Ordered enemy-table record ids (validated non-empty and known).
    enemy_ids: Vec<String>,
    /// Whether this is a trainer battle (blocks Run; pays `money` on a win).
    trainer: bool,
    /// The money reward on a win (0 default; paid only when `trainer`).
    money: u32,
    /// Optional per-encounter BGM override (`"music"` field).
    music: Option<String>,
}

/// Content comparison also detects disk edits made without a file watcher.
pub(crate) struct CachedRules {
    bytes: Vec<u8>,
    chart: TypeChart,
    ron: Option<Arc<BattleRules>>,
    effect_ids: Arc<HashSet<String>>,
}

impl BattleSetup {
    /// Resolve the manifest's `battle` section against the project's data
    /// tables and rules file.
    ///
    /// # Errors
    ///
    /// Fails when the section is absent, a referenced table id names no
    /// declared data table, or the rules file exists but does not parse.
    pub fn from_project(project: &LoadedProject) -> Result<Self> {
        let section = project
            .manifest()
            .battle
            .as_ref()
            .context("manifest has no battle section")?;

        let table_dir =
            |reference: Option<&crate::manifest::BattleTableRef>, what: &str| -> Result<String> {
                let id = reference.map(|r| r.table.as_str()).with_context(|| {
                    format!("battle.{what}.table is required when a battle starts")
                })?;
                project.table_dir_rel(id).with_context(|| {
                    format!("battle.{what}.table '{id}' is not a declared data table")
                })
            };
        let party_dir = table_dir(section.party.as_ref(), "party")?;
        let enemies_dir = table_dir(section.enemies.as_ref(), "enemies")?;
        let encounters_dir = match &section.encounters {
            Some(encounters) => {
                Some(project.table_dir_rel(&encounters.table).with_context(|| {
                    format!(
                        "battle.encounters.table '{}' is not a declared data table",
                        encounters.table
                    )
                })?)
            }
            None => None,
        };
        let skills_dir = match &section.skills {
            Some(skills) => Some(project.table_dir_rel(&skills.table).with_context(|| {
                format!(
                    "battle.skills.table '{}' is not a declared data table",
                    skills.table
                )
            })?),
            None => None,
        };
        let items = match &section.items {
            Some(items) => Some(ItemsSetup {
                dir: project.table_dir_rel(&items.table).with_context(|| {
                    format!(
                        "battle.items.table '{}' is not a declared data table",
                        items.table
                    )
                })?,
                heal_field: items.heal_field.clone(),
                mp_field: items
                    .mp_field
                    .clone()
                    .unwrap_or_else(|| crate::manifest::DEFAULT_MP_FIELD.to_string()),
                revive_field: items
                    .revive_field
                    .clone()
                    .unwrap_or_else(|| crate::manifest::DEFAULT_REVIVE_FIELD.to_string()),
                cure_field: items
                    .cure_field
                    .clone()
                    .unwrap_or_else(|| crate::manifest::DEFAULT_CURE_FIELD.to_string()),
                starting: items.starting.clone(),
            }),
            None => None,
        };

        let (skills_field, category_field, cost_field) = match &section.skills {
            Some(s) => (
                s.field.clone(),
                s.category_field.clone(),
                s.cost_field.clone(),
            ),
            None => (
                crate::manifest::DEFAULT_SKILLS_FIELD.to_string(),
                crate::manifest::DEFAULT_CATEGORY_FIELD.to_string(),
                crate::manifest::DEFAULT_COST_FIELD.to_string(),
            ),
        };

        // The rules file contributes the type chart and — when it declares
        // `effects` — the compiled RON hook registry (v2-a). It is parsed
        // only when it exists; a malformed registry is a boot-time
        // error at battle start (and a `dotzuki check` diagnostic).
        let rules_rel = section.rules.as_deref().unwrap_or(DEFAULT_RULES_FILE);
        let rules_rel = join_path("", rules_rel);
        let (chart, ron, known_effect_ids) = match project.files().read_bytes(&rules_rel) {
            Ok(bytes) => {
                let mut cache = project
                    .battle_rules
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !cache
                    .as_ref()
                    .is_some_and(|old| old.bytes.as_slice() == bytes.as_ref())
                {
                    let text = std::str::from_utf8(&bytes)
                        .with_context(|| format!("{rules_rel} is not UTF-8"))?;
                    let ruleset = dotzuki_rules::Ruleset::from_ron(text)
                        .map_err(|e| anyhow::anyhow!("failed to parse {rules_rel}: {e}"))?;
                    let effect_ids: HashSet<String> =
                        ruleset.effects.iter().map(|e| e.id.clone()).collect();
                    let ron = if ruleset.effects.is_empty() {
                        None
                    } else {
                        Some(Arc::new(
                            BattleRules::compile(&ruleset, section.resource.as_deref()).map_err(
                                |e| anyhow::anyhow!("failed to compile {rules_rel}: {e}"),
                            )?,
                        ))
                    };
                    *cache = Some(CachedRules {
                        bytes: bytes.into_owned(),
                        chart: TypeChart::from_ruleset(&ruleset),
                        ron,
                        effect_ids: Arc::new(effect_ids),
                    });
                }
                let cached = cache.as_ref().expect("initialized rule cache");
                (
                    cached.chart.clone(),
                    cached.ron.clone(),
                    Arc::clone(&cached.effect_ids),
                )
            }
            Err(e) => {
                // An absent default file (battle.rules unset) is a legal
                // project — no type chart. A manifest-named file that can't
                // be read is a configuration slip: warn loudly so the chart's
                // silent absence is visible (`dotzuki check` errors on it).
                project
                    .battle_rules
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                if section.rules.is_some() {
                    log::warn!(
                        "battle.rules '{rules_rel}' could not be read ({e:#}); battles run with an empty type chart"
                    );
                }
                (TypeChart::default(), None, Arc::new(HashSet::new()))
            }
        };

        let gfx_root = join_path("", project.manifest().gfx_root.as_deref().unwrap_or("gfx"));
        let (equip_slot_field, equip_effect_field) = match &section.equipment {
            Some(eq) => (eq.slot_field.clone(), eq.effect_field.clone()),
            None => (
                crate::manifest::DEFAULT_EQUIP_SLOT_FIELD.to_string(),
                crate::manifest::DEFAULT_EQUIP_EFFECT_FIELD.to_string(),
            ),
        };

        Ok(Self {
            records: project.records.clone(),
            files: Arc::clone(project.files()),
            gfx_root,
            party_dir,
            enemies_dir,
            encounters_dir,
            skills_dir,
            skills_field,
            category_field,
            cost_field,
            equip_slot_field,
            equip_effect_field,
            stats: section.stats.clone().unwrap_or_default(),
            resource: section.resource.clone(),
            chart,
            ron,
            known_effect_ids,
            items,
            levels: section.levels.as_ref().map(LevelsSetup::from_manifest),
            skip_sprites: false,
            sprite_cache: std::sync::Mutex::new(HashMap::new()),
        })
    }

    /// Resolve the manifest's `battle` section in headless simulation mode,
    /// skipping presentation-only combatant sprite PNG reads and decoding.
    pub fn from_project_headless(project: &LoadedProject) -> Result<Self> {
        let mut setup = Self::from_project(project)?;
        setup.skip_sprites = true;
        Ok(setup)
    }

    /// Build a battle with a FRESH party state (every member at full HP/MP,
    /// no status) and the manifest's starting inventory. Convenience for
    /// tests and tools; the runner calls [`start_with`](Self::start_with).
    ///
    /// # Errors
    ///
    /// Fails when the party table holds no readable record.
    pub fn start(&self, enemy_id: &str, rng: Box<dyn BattleRng>) -> Result<Battle> {
        self.start_with(enemy_id, rng, None, None)
    }

    /// Build a battle: the WHOLE party table (sorted by record id) against
    /// `enemy_id`. Resolution order (v2-d): when the manifest has an
    /// `encounters` block AND `enemy_id` names an encounter record, the
    /// enemy side is that record's ordered enemy party (a queue) with its
    /// trainer flag and money reward; otherwise `enemy_id` names an enemy
    /// record (a single implicitly-wild enemy); an id in NEITHER table falls
    /// back to the first enemy record with a warning. `party_state`
    /// (runner-owned, from the previous battle or a save) re-applies current
    /// HP/MP/status per member id — base stats always come fresh from the
    /// records; `inventory` overrides the manifest's `items.starting`
    /// counts. The first LIVING member leads; a party with no living member
    /// arms an immediate loss.
    ///
    /// # Errors
    ///
    /// Fails when the party table holds no readable record, or when the
    /// encounter record is malformed (no `enemies` list, or an enemy id in
    /// it that names no enemy record).
    pub fn start_with(
        &self,
        enemy_id: &str,
        rng: Box<dyn BattleRng>,
        party_state: Option<&[PartyMemberState]>,
        inventory: Option<&HashMap<String, u32>>,
    ) -> Result<Battle> {
        self.start_with_roster(enemy_id, rng, party_state, inventory, None)
    }

    /// Build a battle using `roster` when `Some` (ordered active party member
    /// ids), or all records of the party table when `None`.
    pub fn start_with_roster(
        &self,
        enemy_id: &str,
        rng: Box<dyn BattleRng>,
        party_state: Option<&[PartyMemberState]>,
        inventory: Option<&HashMap<String, u32>>,
        roster: Option<&[String]>,
    ) -> Result<Battle> {
        self.start_with_roster_and_levels(enemy_id, rng, party_state, inventory, roster, None, None)
    }

    /// Build a battle using optional `roster`, explicit per-member level
    /// overrides (`party_level_overrides`, resolved before `learnset` skill
    /// unlocking even when lowering below a record's authored level), and an
    /// optional wild-enemy level override (`enemy_level_override`).
    #[allow(clippy::too_many_arguments)]
    pub fn start_with_roster_and_levels(
        &self,
        enemy_id: &str,
        rng: Box<dyn BattleRng>,
        party_state: Option<&[PartyMemberState]>,
        inventory: Option<&HashMap<String, u32>>,
        roster: Option<&[String]>,
        party_level_overrides: Option<&HashMap<String, u8>>,
        enemy_level_override: Option<u8>,
    ) -> Result<Battle> {
        let table_ids;
        let ids: &[String] = match roster {
            Some(custom) => custom,
            None => {
                table_ids = self.records.ids(&self.party_dir);
                &table_ids
            }
        };
        if ids.is_empty() {
            anyhow::bail!("party table {} has no active members", self.party_dir);
        }
        let mut party = Vec::with_capacity(ids.len());
        for id in ids.iter() {
            let state = party_state.and_then(|states| states.iter().find(|s| &s.id == id));
            let level_override = party_level_overrides.and_then(|m| m.get(id).copied());
            let saved_level = state.and_then(|s| s.effective_saved_level(self.levels.is_some()));
            let mut c = self.load_combatant_with_side_and_level(
                &self.party_dir,
                id,
                true,
                saved_level,
                level_override,
            )?;
            c.level_explicit = self.levels.is_some()
                || state.is_some_and(|s| s.level_explicit)
                || level_override.is_some_and(|lv| lv > 0);
            if let Some(state) = state {
                // v2-c: effective level + grown stats + learnset skills were
                // already resolved above before unlocking; sync persistent EXP.
                if self.levels.is_some() {
                    c.exp = state.exp;
                }
                if !state.equipment.is_empty() {
                    c.equipment = state.equipment.clone();
                    let bonuses = self.equipment_bonuses(&c.equipment);
                    c.max_hp = apply_stat_bonus(c.max_hp, bonuses.hp, 1);
                    c.max_mp = apply_stat_bonus(c.max_mp, bonuses.mp, 0);
                    c.attack = apply_stat_bonus(c.attack, bonuses.attack, 1);
                    c.defense = apply_stat_bonus(c.defense, bonuses.defense, 1);
                    c.speed = apply_stat_bonus(c.speed, bonuses.speed, 1);
                    for eff in bonuses.effects {
                        if !c.passive_effects.contains(&eff) {
                            c.passive_effects.push(eff);
                        }
                    }
                }
                c.hp = state.hp.min(c.max_hp);
                c.mp = state.mp.min(c.max_mp);
                c.status = state.status.clone();
            }
            party.push(c);
        }
        let active = party.iter().position(|c| c.hp > 0).unwrap_or(0);

        // v2-d: an encounter record takes precedence over a single-enemy
        // lookup; both miss ⇒ the v1 first-record fallback.
        let (enemy, rest, trainer, money, encounter_music) = match self.load_encounter(enemy_id)? {
            Some(encounter) => {
                let mut enemies = Vec::with_capacity(encounter.enemy_ids.len());
                for (idx, id) in encounter.enemy_ids.iter().enumerate() {
                    let lv_ovr = if idx == 0 { enemy_level_override } else { None };
                    enemies.push(self.load_combatant_with_side_and_level(
                        &self.enemies_dir,
                        id,
                        false,
                        None,
                        lv_ovr,
                    )?);
                }
                let mut enemies = enemies.into_iter();
                let first = enemies.next().expect("encounter enemies non-empty");
                let money = if encounter.trainer {
                    encounter.money
                } else {
                    0
                };
                log::info!(
                    "encounter '{}' ({}): {} enemies, trainer {}",
                    enemy_id,
                    encounter.name,
                    encounter.enemy_ids.len(),
                    encounter.trainer
                );
                (
                    first,
                    enemies.collect(),
                    encounter.trainer,
                    money,
                    encounter.music,
                )
            }
            None => {
                let enemy_id = if self.records.contains(&self.enemies_dir, enemy_id) {
                    enemy_id.to_string()
                } else {
                    let fallback = self
                        .records
                        .ids(&self.enemies_dir)
                        .first()
                        .cloned()
                        .with_context(|| {
                            format!("enemies table {} has no records", self.enemies_dir)
                        })?;
                    log::warn!(
                        "unknown enemy id '{enemy_id}' — using first enemy record '{fallback}'"
                    );
                    fallback
                };
                (
                    self.load_combatant_with_side_and_level(
                        &self.enemies_dir,
                        &enemy_id,
                        false,
                        None,
                        enemy_level_override,
                    )?,
                    Vec::new(),
                    false,
                    0,
                    None,
                )
            }
        };

        let items = self.load_items();
        let inventory = inventory.cloned().unwrap_or_else(|| {
            self.items
                .as_ref()
                .map(|i| i.starting.clone())
                .unwrap_or_default()
        });

        log::info!(
            "battle: {} (hp {}, party of {}) vs {} (hp {})",
            party[active].name,
            party[active].max_hp,
            party.len(),
            enemy.name,
            enemy.max_hp
        );
        let hook_state = self
            .ron
            .as_ref()
            .map(|rules| HookState::new(Arc::clone(rules), &party[active], &enemy));
        let mut battle = Battle::full(
            party,
            active,
            enemy,
            items,
            inventory,
            self.chart.clone(),
            rng,
            hook_state,
        );
        battle.set_levels(self.levels.clone());
        battle.set_enemy_party(rest, trainer, money);
        battle.set_encounter_music(encounter_music);
        if battle.has_custom_sprites() {
            battle.start_entry_transition();
        }
        if battle.party.iter().all(|c| c.hp == 0) {
            battle.arm_loss();
        }
        Ok(battle)
    }

    /// Parse the encounter record `id` (v2-d): `None` when the manifest has
    /// no encounters table or the id names no record in it. An `enemies`
    /// list that is missing/empty or references an unknown enemy record is a
    /// hard error (a clear battle-start failure, never a silent fallback).
    fn load_encounter(&self, id: &str) -> Result<Option<Encounter>> {
        let Some(dir) = &self.encounters_dir else {
            return Ok(None);
        };
        if !self.records.contains(dir, id) {
            return Ok(None);
        }
        let record = self.records.read(dir, id)?;
        let enemy_ids: Vec<String> = record
            .get("enemies")
            .and_then(|v| v.as_array())
            .map(|ids| {
                ids.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if enemy_ids.is_empty() {
            anyhow::bail!("encounter '{id}' has no 'enemies' list (or it is empty)");
        }
        for enemy_id in &enemy_ids {
            if !self.records.contains(&self.enemies_dir, enemy_id) {
                anyhow::bail!(
                    "encounter '{id}' references unknown enemy id '{enemy_id}' \
                     (no record in the enemies table)"
                );
            }
        }
        Ok(Some(Encounter {
            name: get_str(&record, "name").unwrap_or(id).to_string(),
            enemy_ids,
            trainer: record
                .get("trainer")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            money: get_num(&record, "money").unwrap_or(0),
            music: get_str(&record, "music")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
        }))
    }

    /// The battle-usable items: every record of the items table with a
    /// positive heal, MP restore, revive flag, or status cure (sorted by id).
    /// Empty when the manifest has no `items` block.
    fn load_items(&self) -> Vec<BattleItem> {
        let Some(items) = &self.items else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for id in self.records.ids(&items.dir).iter() {
            let record = match self.records.read(&items.dir, id) {
                Ok(record) => record,
                Err(e) => {
                    log::warn!("item record '{id}' skipped: {e:#}");
                    continue;
                }
            };
            let heal = get_num(&record, &items.heal_field).unwrap_or(0);
            let heal_mp = get_num(&record, &items.mp_field).unwrap_or(0);
            let (revive, revive_hp) = parse_revive(&record, &items.revive_field, heal);
            let cure_status = parse_cure_target(&record, &items.cure_field);
            let item = BattleItem {
                name: get_str(&record, "name").unwrap_or(&id).to_string(),
                id: id.clone(),
                heal,
                heal_mp,
                revive,
                revive_hp,
                cure_status,
            };
            if item.is_usable() {
                out.push(item);
            }
        }
        out
    }

    /// The `kind: Move` RON record overriding skill `id`, if any.
    fn ron_move(&self, id: &str) -> Option<&hooks::RonMove> {
        self.ron.as_ref()?.move_records.get(id)
    }

    /// Load one combatant record from `dir` (stats via the field mapping,
    /// skills via the skills table; full HP/MP). With a `levels` block the
    /// stats carry the level-growth multiplier (the record's `levelField`,
    /// default 1 ⇒ ×1) and the enemy side reads its `expField` reward.
    #[allow(dead_code)]
    fn load_combatant(&self, dir: &str, id: &str) -> Result<Combatant> {
        self.load_combatant_with_side(dir, id, false)
    }

    fn load_combatant_with_side(&self, dir: &str, id: &str, is_party: bool) -> Result<Combatant> {
        self.load_combatant_with_side_and_level(dir, id, is_party, None, None)
    }

    fn load_combatant_with_side_and_level(
        &self,
        dir: &str,
        id: &str,
        is_party: bool,
        saved_level: Option<u8>,
        level_override: Option<u8>,
    ) -> Result<Combatant> {
        let record = self.records.read(dir, id)?;
        let level = resolve_combatant_level(
            &record,
            self.levels.as_ref().map(|l| l.level_field.as_str()),
            saved_level,
            level_override,
        );
        let stat = |field: &str| get_num(&record, field).unwrap_or(1);
        let base = BaseStats {
            max_hp: stat(&self.stats.hp),
            max_mp: self
                .resource
                .as_deref()
                .map(|f| get_num(&record, f).unwrap_or(0))
                .unwrap_or(0),
            attack: stat(&self.stats.attack),
            defense: stat(&self.stats.defense),
            speed: stat(&self.stats.speed),
        };
        let grown = |raw: u32| match &self.levels {
            Some(levels) => levels.growth(raw, level),
            None => raw,
        };
        let (max_hp, mp) = (grown(base.max_hp), grown(base.max_mp));
        let exp_reward = self
            .levels
            .as_ref()
            .and_then(|l| get_num(&record, &l.exp_field))
            .unwrap_or(0);
        let learnset = self.load_learnset(&record);
        let sprite = self.load_battle_sprite(dir, id, &record, is_party);
        let base_skills = self.load_authored_skills(&record);
        let synthetic_basic = base_skills.is_empty();
        let skills = if synthetic_basic {
            vec![basic_attack()]
        } else {
            base_skills.clone()
        };
        let mut combatant = Combatant {
            id: id.to_string(),
            name: get_str(&record, "name").unwrap_or(id).to_string(),
            element: get_str(&record, "element").map(str::to_string),
            hp: max_hp,
            max_hp,
            attack: grown(base.attack),
            defense: grown(base.defense),
            speed: grown(base.speed),
            level,
            level_explicit: false,
            base,
            exp: 0,
            exp_reward,
            stages: Stages::default(),
            mp,
            max_mp: mp,
            skills,
            base_skills,
            synthetic_basic,
            equipment: HashMap::new(),
            status: None,
            ability: get_str(&record, "ability").map(str::to_string),
            held_item: get_str(&record, "heldItem").map(str::to_string),
            passive_effects: Vec::new(),
            learnset,
            sprite,
        };
        let _ = combatant.unlock_skills_up_to_level();
        Ok(combatant)
    }

    fn load_learnset(&self, record: &serde_json::Value) -> Vec<(u8, Skill)> {
        let Some(skills_dir) = &self.skills_dir else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (lv, skill_id) in parse_learnset_entries(record) {
            match self.records.read(skills_dir, &skill_id) {
                Ok(rec) => out.push((lv, skill_from_record(&skill_id, &rec, self))),
                Err(e) => log::warn!("unknown learnset skill id '{skill_id}' skipped: {e:#}"),
            }
        }
        out
    }

    fn load_battle_sprite(
        &self,
        dir: &str,
        id: &str,
        record: &serde_json::Value,
        is_party: bool,
    ) -> Option<BattleSprite> {
        if self.skip_sprites {
            return None;
        }
        let cache_key = (dir.to_string(), id.to_string(), is_party);
        if let Some(cached) = self
            .sprite_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&cache_key)
            .cloned()
        {
            return cached;
        }
        let explicit_frames = get_num(record, "battleFrames").filter(|&n| n >= 1);
        let slug = id.replace('-', "_");
        let mut candidates: Vec<String> = Vec::new();
        let field_keys: &[&str] = if is_party {
            &["backSprite", "battleSprite", "sprite", "portrait"]
        } else {
            &["battleSprite", "frontSprite", "sprite", "portrait"]
        };
        for &key in field_keys {
            if let Some(val) = get_str(record, key)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                self.push_sprite_candidates(&mut candidates, val, key == "portrait");
            }
        }
        if is_party {
            for stem in [id, slug.as_str()] {
                candidates.push(join_path(
                    &self.gfx_root,
                    &format!("battle/{stem}_back.png"),
                ));
                candidates.push(join_path(
                    &self.gfx_root,
                    &format!("heroes/{stem}_back.png"),
                ));
                candidates.push(join_path(&self.gfx_root, &format!("battle/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("heroes/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("monsters/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("portraits/{stem}.png")));
            }
        } else {
            for stem in [id, slug.as_str()] {
                candidates.push(join_path(&self.gfx_root, &format!("battle/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("monsters/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("heroes/{stem}.png")));
                candidates.push(join_path(&self.gfx_root, &format!("portraits/{stem}.png")));
            }
        }
        let mut seen = HashSet::new();
        let mut decoded = None;
        for path in candidates {
            if !seen.insert(path.clone()) {
                continue;
            }
            if let Ok(bytes) = self.files.read_bytes(&path) {
                match BattleSprite::from_png_bytes(&bytes, explicit_frames) {
                    Ok(sprite) => {
                        decoded = Some(sprite);
                        break;
                    }
                    Err(e) => log::warn!("invalid battle sprite '{path}': {e:#}"),
                }
            }
        }
        self.sprite_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(cache_key, decoded.clone());
        decoded
    }

    fn push_sprite_candidates(&self, out: &mut Vec<String>, raw: &str, is_portrait_field: bool) {
        let clean = raw.trim_start_matches("./").trim_start_matches('/');
        let has_png = clean.to_ascii_lowercase().ends_with(".png");
        if has_png {
            out.push(clean.to_string());
            out.push(join_path(&self.gfx_root, clean));
        } else {
            out.push(format!("{clean}.png"));
            out.push(join_path(&self.gfx_root, &format!("{clean}.png")));
            if is_portrait_field {
                out.push(join_path(&self.gfx_root, &format!("portraits/{clean}.png")));
            }
            out.push(join_path(&self.gfx_root, &format!("battle/{clean}.png")));
            out.push(join_path(&self.gfx_root, &format!("monsters/{clean}.png")));
            out.push(join_path(&self.gfx_root, &format!("heroes/{clean}.png")));
            out.push(join_path(&self.gfx_root, &format!("{clean}/sheet.png")));
        }
    }

    /// Sum stat bonuses and verified passive RON effects from a member's equipped items.
    fn equipment_bonuses(&self, equipment: &HashMap<String, String>) -> EquipBonuses {
        let mut total = EquipBonuses::default();
        let Some(items) = &self.items else {
            return total;
        };
        let slot_field = &self.equip_slot_field;
        let effect_field = &self.equip_effect_field;
        let mut slots: Vec<&String> = equipment.keys().collect();
        slots.sort();
        for slot in slots {
            if let Some(item_id) = equipment.get(slot) {
                if let Ok(rec) = self.records.read(&items.dir, item_id) {
                    if let Some((_, mut bonuses)) = parse_equip_item(&rec, slot_field, effect_field)
                    {
                        // Only treat `effect` as a passive RON effect if that ID
                        // actually exists in `ruleset.effects`; human-readable
                        // strings like `"ATK +6"` stay UI-only.
                        bonuses
                            .effects
                            .retain(|id| self.known_effect_ids.contains(id));
                        if bonuses
                            .effect
                            .as_ref()
                            .is_some_and(|id| !self.known_effect_ids.contains(id))
                        {
                            bonuses.effect = None;
                        }
                        total.add(&bonuses);
                    }
                }
            }
        }
        total
    }

    /// Explicitly authored starting skills from the configured `skills` field
    /// (empty when no skills table is configured or no valid skill IDs are listed,
    /// allowing `Combatant` to distinguish synthesized `basic_attack()` fallbacks
    /// from an explicitly authored `"basic"` skill record).
    fn load_authored_skills(&self, record: &serde_json::Value) -> Vec<Skill> {
        let Some(skills_dir) = &self.skills_dir else {
            return Vec::new();
        };
        let mut skills = Vec::new();
        if let Some(ids) = record.get(&self.skills_field).and_then(|v| v.as_array()) {
            for id in ids {
                let Some(id) = id.as_str() else {
                    continue;
                };
                match self.records.read(skills_dir, id) {
                    Ok(rec) => skills.push(skill_from_record(id, &rec, self)),
                    Err(e) => log::warn!("unknown skill id '{id}' skipped: {e:#}"),
                }
            }
        }
        skills
    }
}

/// A record's numeric field (accepts ints and floats); `None` when missing
/// or not a number.
pub(crate) fn get_num(record: &serde_json::Value, field: &str) -> Option<u32> {
    match record.get(field)? {
        serde_json::Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().map(|f| f.max(0.0) as u64))
            .map(|v| v.min(u32::MAX as u64) as u32),
        _ => None,
    }
}

/// A record's string field; `None` when missing or not a string.
pub(crate) fn get_str<'a>(record: &'a serde_json::Value, field: &str) -> Option<&'a str> {
    record.get(field).and_then(|v| v.as_str())
}

// ── the formula ─────────────────────────────────────────────────────────────

/// Accuracy roll: the hit lands iff `rng % 100 < accuracy`.
pub fn accuracy_roll(accuracy: u32, rng: &mut dyn BattleRng) -> bool {
    u32::from(rng.byte() % 100) < accuracy
}

/// The outcome of one damaging hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DamageRoll {
    /// Final damage (≥ 1).
    pub damage: u32,
    /// Whether the hit was critical (×1.5).
    pub crit: bool,
    /// Effectiveness numerator.
    pub mult_num: u32,
    /// Effectiveness denominator.
    pub mult_den: u32,
}

/// The standard damage roll: `power × eff_atk / max(1, eff_def)`, then
/// variance ×(85+rng%16)/100, crit (rng%16==0) ×3/2, then the type-chart
/// multiplier; floored at 1. Consumes exactly two rng bytes (variance, crit)
/// — accuracy is rolled separately by the caller.
pub fn damage_roll(
    power: u32,
    eff_atk: u32,
    eff_def: u32,
    mult: (u32, u32),
    rng: &mut dyn BattleRng,
) -> DamageRoll {
    let base = power as u64 * eff_atk as u64 / eff_def.max(1) as u64;
    let varied = base * (85 + (rng.byte() % 16) as u64) / 100;
    let crit = rng.byte().is_multiple_of(16);
    let after_crit = if crit { varied * 3 / 2 } else { varied };
    let damage = (after_crit * mult.0 as u64 / mult.1.max(1) as u64)
        .max(1)
        .min(u32::MAX as u64) as u32;
    DamageRoll {
        damage,
        crit,
        mult_num: mult.0,
        mult_den: mult.1,
    }
}

// ── the battle (turn loop + screen) ─────────────────────────────────────────

/// The battle's result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BattleOutcome {
    /// The enemy fainted.
    Win,
    /// The player fainted.
    Lose,
    /// The player ran from a wild battle (v2-d): no EXP/money, the party
    /// state carries over. Reaches the scene as the `"run"` string — scenes
    /// branching on `== "win"` treat it as not-won.
    Run,
}

/// Which combatant is acting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Player,
    Enemy,
}

enum RoundAction {
    Skill(Skill),
    /// Choose after the player has switched or used an item.
    EnemyChoice,
    Switch(usize),
    Item(BattleItem),
    TargetedItem(BattleItem, usize),
    Run,
}

/// What follows the current narration queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    /// Back to the root menu.
    Menu,
    /// The active member fainted and a replacement must be picked (a free
    /// action); the enemy's deferred action then resolves against the new
    /// member.
    ForcedSwitch,
    End(BattleOutcome),
}

/// The turn-loop phase.
#[derive(Debug)]
enum Phase {
    /// The root menu: Fight / Party (/ Item when items are configured).
    Root,
    /// The skill menu (Fight).
    Skills,
    /// The party list from the root menu (B backs out; a legal pick consumes
    /// the player's turn).
    Party,
    /// The item list (B backs out; using one consumes the player's turn).
    Items,
    /// Picking a fainted party member for a revive item.
    ItemTarget { item_idx: usize },
    /// Forced replacement after a faint (no backing out; the pick is free).
    ForcedSwitch,
    /// Narration lines are showing; A advances, `after` runs when drained.
    Narrate {
        lines: VecDeque<String>,
        after: After,
    },
}

/// The outcome of a faint check after an action or residual.
enum FaintFlow {
    /// Both sides stand.
    Continue,
    /// The active enemy fainted and the encounter queue sent out the next
    /// one (v2-d): the round ends, back to the root menu.
    SentOut,
    /// The active member fainted but other members live: a replacement must
    /// be picked before play resumes.
    Switch,
    /// The battle ended.
    End(BattleOutcome),
}

#[derive(Debug, Clone)]
struct HitFx {
    side: Side,
    timer: u8,
}

#[derive(Debug, Clone)]
struct LungeFx {
    side: Side,
    timer: u8,
}

#[derive(Debug, Clone)]
struct ElementVfx {
    kind: VfxKind,
    target: Side,
    timer: u8,
    duration: u8,
}

#[derive(Debug, Clone)]
struct PopupFx {
    side: Side,
    text: String,
    color: Rgba,
    timer: u8,
    duration: u8,
    y_bias: i32,
}

#[derive(Debug, Clone)]
enum QueuedBattleFx {
    Attack {
        attacker: Side,
        target: Side,
        vfx_kind: VfxKind,
        damage: Option<u32>,
        crit: bool,
        effectiveness: i8,
    },
    Heal {
        target: Side,
        amount: u32,
        is_mp: bool,
    },
}

/// Non-blocking visual presentation state for battle juice (entry transition,
/// smooth HP/MP bar tweening + damage trail, hit shake/flash, attacker lunge,
/// elemental VFX, floating damage/heal/crit callouts, and per-action queued FX
/// synchronized with narration lines).
#[derive(Debug, Clone, Default)]
struct BattleAnimState {
    tick: u32,
    entry_frames: u8,
    shown_player_id: String,
    shown_enemy_id: String,
    player_disp_hp: f32,
    player_trail_hp: f32,
    player_trail_hold: u8,
    player_disp_mp: f32,
    enemy_disp_hp: f32,
    enemy_trail_hp: f32,
    enemy_trail_hold: u8,
    hit_fx: Option<HitFx>,
    lunge_fx: Option<LungeFx>,
    vfx: Option<ElementVfx>,
    popups: Vec<PopupFx>,
    action_line_anchor: usize,
    narrate_line_idx: usize,
    queued_fx: VecDeque<(usize, QueuedBattleFx)>,
}

#[derive(Debug, Clone, Default)]
struct BattleSfxQueue {
    buf: [&'static str; 8],
    len: u8,
}

impl BattleSfxQueue {
    #[inline]
    fn push(&mut self, cue: &'static str) {
        let idx = self.len as usize;
        if idx < self.buf.len() {
            self.buf[idx] = cue;
            self.len += 1;
        }
    }

    #[inline]
    fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    fn clear(&mut self) {
        self.len = 0;
    }

    #[inline]
    fn take_vec(&mut self) -> Vec<&'static str> {
        let n = self.len as usize;
        self.len = 0;
        self.buf[..n].to_vec()
    }
}

/// A live battle: the player's party (the active member fights) against one
/// enemy, the item inventory, the type chart, and the phase machine. Drive
/// with [`update`](Self::update) + [`draw`](Self::draw);
/// [`outcome`](Self::outcome) reports the end (the runner then resumes the
/// suspended scene with `"win"`/`"lose"` and harvests the party state).
pub struct Battle {
    /// The whole party table (sorted by record id); `active` fights.
    party: Vec<Combatant>,
    /// Index of the active (fighting) member.
    active: usize,
    enemy: Combatant,
    /// The enemies waiting behind the active one (v2-d encounters); empty
    /// for a single-enemy (wild) battle.
    enemies: VecDeque<Combatant>,
    /// Whether this is a trainer battle (v2-d): blocks Run.
    trainer: bool,
    /// The money the runner pays the player on a win (0 for wild battles).
    trainer_money: u32,
    /// Optional per-encounter BGM track id.
    encounter_music: Option<String>,
    /// The SUM of every defeated enemy's EXP reward (v2-d; equals the single
    /// enemy's `expField` in a wild battle — identical to v1).
    exp_pool: u32,
    /// The currency label for the trainer-money narration (runner's
    /// `shop.currency`, default "G").
    currency: String,
    /// Every battle-usable item record (heal field > 0); the counts live in
    /// `inventory`.
    items: Vec<BattleItem>,
    /// The battle inventory (record id → count), written back to the runner.
    inventory: HashMap<String, u32>,
    chart: TypeChart,
    rng: Box<dyn BattleRng>,
    /// The RON hook machinery (v2-a): `Some` when the project's rules file
    /// compiled a non-empty `effects` registry. The player mirror tracks the
    /// ACTIVE member (re-built on switch).
    hooks: Option<HookState>,
    /// EXP/level growth (v2-c): `None` without a manifest `levels` block —
    /// the win then awards nothing (v1 behavior).
    levels: Option<LevelsSetup>,
    /// Narration language (`"en"`/`"zh"`) for the EXP/level-up lines.
    lang: String,
    phase: Phase,
    cursor: usize,
    outcome: Option<BattleOutcome>,
    /// The active weather: a `kind: Weather` RON record id (v2-e), armed by a
    /// scene's `setWeather` before the battle started. Battle-local: dropped
    /// with the battle, never saved. Its `FieldResidual` hooks fire on each
    /// combatant's residual while set.
    weather: Option<String>,
    /// The enemy's skill when its action was deferred by a forced switch.
    pending_enemy: Option<RoundAction>,
    /// Every narration line produced so far (acceptance log, tests).
    log: Vec<String>,
    /// Non-blocking visual animation & VFX state.
    anim: BattleAnimState,
    /// Queued one-shot SFX cues (`"cursor"`, `"confirm"`, `"cancel"`, `"hit"`,
    /// `"heal"`, `"level_up"`), drained per frame by `RunnerGame` without heap allocation.
    sfx_queue: BattleSfxQueue,
}

include!("battle/runtime/mod.rs");

/// The enemy AI's skill pick: highest-power affordable (ties → earliest in
/// the list); with no affordable skill, the built-in Attack.
/// Tactical enemy skill selection: heals below 40% HP when an affordable
/// `Heal` skill exists; otherwise maximizes type-chart-weighted power against
/// `target` (preserving exact highest-power order for untyped skills).
fn ai_pick(combatant: &Combatant, target: &Combatant, chart: &TypeChart) -> Skill {
    let low_hp =
        combatant.max_hp > 0 && u64::from(combatant.hp) * 100 < u64::from(combatant.max_hp) * 40;
    if low_hp {
        if let Some(heal) = combatant
            .skills
            .iter()
            .filter(|s| s.cost <= combatant.mp && s.category == SkillCategory::Heal)
            .max_by_key(|s| s.power)
        {
            return heal.clone();
        }
    }
    combatant
        .skills
        .iter()
        .filter(|s| s.cost <= combatant.mp)
        .max_by_key(|s| match s.category {
            SkillCategory::Damage => {
                let (num, den) = chart.mult(s.element.as_deref(), target.element.as_deref());
                (u64::from(s.power) * u64::from(num)) / u64::from(den.max(1))
            }
            SkillCategory::Heal => 0,
            SkillCategory::Buff | SkillCategory::Debuff => u64::from(s.power),
        })
        .cloned()
        .unwrap_or_else(basic_attack)
}

/// Push a narration line onto the queue and the battle's running log.
fn narrate(log: &mut Vec<String>, lines: &mut VecDeque<String>, line: String) {
    log.push(line.clone());
    lines.push_back(line);
}

/// "<name> gained <n> EXP!" (interpolated, so it can't sit in a label table).
fn gained_exp_line(lang: &str, name: &str, n: u32) -> String {
    if lang == "zh" {
        format!("{name} 获得了 {n} 点经验！")
    } else {
        format!("{name} gained {n} EXP!")
    }
}

/// "<name> grew to level <n>!" (interpolated).
fn level_up_line(lang: &str, name: &str, level: u8) -> String {
    if lang == "zh" {
        format!("{name} 升到了 {level} 级！")
    } else {
        format!("{name} grew to level {level}!")
    }
}

/// "<name> learned <skill>!" (interpolated).
fn learned_skill_line(lang: &str, name: &str, skill_name: &str) -> String {
    if lang == "zh" {
        format!("{name} 学会了 {skill_name}！")
    } else {
        format!("{name} learned {skill_name}!")
    }
}

/// "Foe sent out <name>!" (v2-d encounter queue; interpolated).
fn sent_out_line(lang: &str, name: &str) -> String {
    if lang == "zh" {
        format!("对方派出了 {name}！")
    } else {
        format!("Foe sent out {name}!")
    }
}

/// "Got away safely!" — a successful Run from a wild battle.
fn run_safe_line(lang: &str) -> String {
    if lang == "zh" {
        "顺利逃走了！".to_string()
    } else {
        "Got away safely!".to_string()
    }
}

/// "Can't escape from a trainer battle!" — Run blocked (turn not consumed).
fn run_blocked_line(lang: &str) -> String {
    if lang == "zh" {
        "无法从训练家的战斗中逃走！".to_string()
    } else {
        "Can't escape from a trainer battle!".to_string()
    }
}

/// "Got <n> <currency> for winning!" — the trainer-money award.
fn trainer_money_line(lang: &str, money: u32, currency: &str) -> String {
    if lang == "zh" {
        format!("赢得了 {money} {currency}！")
    } else {
        format!("Got {money} {currency} for winning!")
    }
}

/// "<name>'s <Ability>!" — the switch-in intro when an ability fires (v2-e).
/// The RON record has no display name, so the id is prettified
/// (`swift-swim` → `Swift Swim`).
fn ability_intro_line(lang: &str, name: &str, ability: &str) -> String {
    let label = prettify_id(ability);
    if lang == "zh" {
        format!("{name} 的 {label}！")
    } else {
        format!("{name}'s {label}!")
    }
}

/// "A <weather> rages!" — the battle-start weather intro (v2-e; the id
/// stays as authored).
fn weather_start_line(lang: &str, weather: &str) -> String {
    if lang == "zh" {
        format!("{weather} 开始了！")
    } else {
        format!("A {weather} rages!")
    }
}

/// Prettify a record id for narration: `kebab-case`/`snake_case` → `Title Case`.
fn prettify_id(id: &str) -> String {
    id.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ── hook-fire narration (v2-a) ──────────────────────────────────────────────

/// A snapshot of one mirrored battler's narratable state (diffed across a
/// stack fire).
#[derive(Clone)]
struct MirrorSnap {
    hp: u16,
    status: Option<hooks::StatusId>,
    stages: Vec<i8>,
}

/// Snapshot both engine mirrors (index 0 = player, 1 = enemy).
fn snap_mirrors(hooks: &HookState) -> [MirrorSnap; 2] {
    [Side::Player, Side::Enemy].map(|side| {
        let b = hooks.battler(side);
        MirrorSnap {
            hp: b.hp,
            status: b.status.clone(),
            stages: (0..hooks.rules.compiled().stats.len())
                .map(|i| {
                    b.stat_stages
                        .get(hooks::StatId(i as u16))
                        .copied()
                        .unwrap_or(0)
                })
                .collect(),
        }
    })
}

/// The narration lines for the difference between `before` and the mirrors'
/// current state: status inflicted/cured, stat stages, HP movement. With
/// `residual`, HP loss on a statused combatant reads as the status chip.
fn diff_lines(
    hooks: &HookState,
    before: &[MirrorSnap; 2],
    names: [&str; 2],
    residual: bool,
) -> Vec<String> {
    let after = snap_mirrors(hooks);
    let mut out = Vec::new();
    for i in 0..2 {
        let (b, a, name) = (&before[i], &after[i], names[i]);
        let status_name = |id: &hooks::StatusId| {
            hooks
                .rules
                .status_names
                .get(id.0 as usize)
                .map(String::as_str)
                .unwrap_or("?")
        };
        match (&b.status, &a.status) {
            (None, Some(id)) => out.push(format!("{name} was afflicted with {}!", status_name(id))),
            (Some(id), None) => out.push(format!("{name} is no longer {}!", status_name(id))),
            _ => {}
        }
        for (s, stat) in hooks.rules.compiled().stats.iter().enumerate() {
            let (bv, av) = (b.stages[s], a.stages[s]);
            if av > bv {
                out.push(format!(
                    "{name}'s {} rose!",
                    stat_label(&normalize_stat_key(stat))
                ));
            } else if av < bv {
                out.push(format!(
                    "{name}'s {} fell!",
                    stat_label(&normalize_stat_key(stat))
                ));
            }
        }
        if a.hp < b.hp {
            match (&a.status, &b.status, residual) {
                (Some(id), _, true) | (_, Some(id), true) => {
                    out.push(format!("{name} is hurt by {}!", status_name(id)));
                }
                _ => out.push(format!("{name} lost {} HP!", b.hp - a.hp)),
            }
        } else if a.hp > b.hp {
            out.push(format!("{name} recovered {} HP!", a.hp - b.hp));
        }
    }
    out
}

// ── drawing helpers ─────────────────────────────────────────────────────────

/// Text via the embedded font.
pub(crate) fn text(fb: &mut FrameBuffer, s: &str, x: u32, y: u32, color: Rgba) {
    embedded_font::draw_text(s, x, y, color, fb);
}

/// A bordered info panel (classic palette).
#[allow(dead_code)]
pub(crate) fn draw_panel(fb: &mut FrameBuffer, x: u32, y: u32, w: u32, h: u32) {
    fb.fill_rect(x, y, w, h, Rgba::rgb(0xC8, 0xC8, 0xD0));
    fb.fill_rect(x + 1, y + 1, w - 2, h - 2, Rgba::rgb(0x28, 0x28, 0x38));
}

/// A bordered info panel styled with `theme`.
pub(crate) fn draw_panel_themed(
    fb: &mut FrameBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    theme: &UiTheme,
) {
    fb.fill_rect(x, y, w, h, theme.panel_border);
    fb.fill_rect(
        x + 1,
        y + 1,
        w.saturating_sub(2),
        h.saturating_sub(2),
        theme.panel_bg,
    );
}

/// A proportional HP bar with smooth tweening and a damage-trail highlight.
#[allow(clippy::too_many_arguments)]
fn draw_bar_animated(
    fb: &mut FrameBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    disp_hp: f32,
    trail_hp: f32,
    max_hp: u32,
) {
    let max_f = (max_hp.max(1)) as f32;
    let frac = if max_hp == 0 {
        0.0
    } else {
        (disp_hp / max_f).clamp(0.0, 1.0)
    };
    let trail_frac = if max_hp == 0 {
        0.0
    } else {
        (trail_hp / max_f).clamp(frac, 1.0)
    };
    fb.fill_rect(x, y, w, h, Rgba::rgb(0x10, 0x10, 0x18));
    let trail_w = ((w.saturating_sub(2)) as f32 * trail_frac).round() as u32;
    let inner = ((w.saturating_sub(2)) as f32 * frac).round() as u32;
    if trail_w > inner {
        fb.fill_rect(
            x + 1 + inner,
            y + 1,
            trail_w - inner,
            h.saturating_sub(2),
            Rgba::rgb(0xF0, 0x98, 0x38),
        );
    }
    let fill = if frac < 0.25 {
        Rgba::rgb(0xD0, 0x40, 0x38)
    } else if frac < 0.50 {
        Rgba::rgb(0xE0, 0xB8, 0x38)
    } else {
        Rgba::rgb(0x40, 0xC0, 0x58)
    };
    if inner > 0 {
        fb.fill_rect(x + 1, y + 1, inner, h.saturating_sub(2), fill);
    }
}

/// A proportional MP / resource bar.
fn draw_mp_bar(fb: &mut FrameBuffer, x: u32, y: u32, w: u32, h: u32, disp_mp: f32, max_mp: u32) {
    fb.fill_rect(x, y, w, h, Rgba::rgb(0x10, 0x10, 0x18));
    if max_mp == 0 {
        return;
    }
    let frac = (disp_mp / max_mp as f32).clamp(0.0, 1.0);
    let inner = ((w.saturating_sub(2)) as f32 * frac).round() as u32;
    if inner > 0 {
        fb.fill_rect(
            x + 1,
            y + 1,
            inner,
            h.saturating_sub(2),
            Rgba::rgb(0x48, 0x90, 0xE8),
        );
    }
}

/// A blob color derived from a record id (distinct ids read as distinct monsters).
fn blob_color(id: &str) -> Rgba {
    let hash = id.bytes().fold(0x811C_9DC5_u32, |h, b| {
        h.wrapping_mul(16_777_619) ^ b as u32
    });
    let hue = (hash >> 8) as u8;
    Rgba::rgb(
        0x60 + hue % 0x70,
        0x60 + (hue / 3) % 0x70,
        0x60 + (hue / 7) % 0x70,
    )
}

/// A round-ish solid placeholder combatant blob.
fn draw_blob(fb: &mut FrameBuffer, x: i32, y: i32, size: i32, color: Rgba) {
    let fb_w = fb.width() as i32;
    let fb_h = fb.height() as i32;
    let r = (size / 7).max(2);
    for dy in 0..size {
        for dx in 0..size {
            let (px, py) = (x + dx, y + dy);
            if px < 0 || py < 0 || px >= fb_w || py >= fb_h {
                continue;
            }
            if (dx < r || dx >= size - r) && (dy < r || dy >= size - r) {
                continue;
            }
            fb.set_pixel(px as u32, py as u32, color);
        }
    }
}

fn draw_line_blended(fb: &mut FrameBuffer, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba) {
    let fb_w = fb.width() as i32;
    let fb_h = fb.height() as i32;
    let mut x = x0;
    let mut y = y0;
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        if x >= 0 && x < fb_w && y >= 0 && y < fb_h {
            blend_pixel(fb, x as u32, y as u32, color);
        }
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn draw_circle_ring(fb: &mut FrameBuffer, cx: i32, cy: i32, radius: i32, color: Rgba) {
    if radius <= 0 {
        return;
    }
    let fb_w = fb.width() as i32;
    let fb_h = fb.height() as i32;
    let r_in = (radius - 2).max(0);
    let r_out2 = radius * radius;
    let r_in2 = r_in * r_in;
    for dy in -radius..=radius {
        let py = cy + dy;
        if py < 0 || py >= fb_h {
            continue;
        }
        for dx in -radius..=radius {
            let d2 = dx * dx + dy * dy;
            if d2 >= r_in2 && d2 <= r_out2 {
                let px = cx + dx;
                if px >= 0 && px < fb_w {
                    blend_pixel(fb, px as u32, py as u32, color);
                }
            }
        }
    }
}

fn draw_element_vfx(fb: &mut FrameBuffer, vfx: &ElementVfx, cx: i32, cy: i32, box_size: i32) {
    let elapsed = vfx.duration.saturating_sub(vfx.timer) as i32;
    let dur = vfx.duration.max(1) as i32;
    let half = box_size / 2;
    let alpha = ((vfx.timer as u16 * 235) / vfx.duration.max(1) as u16).clamp(40, 235) as u8;
    match vfx.kind {
        VfxKind::Slash => {
            let span = (half * 2 * (elapsed + 2) / dur).clamp(8, box_size + 8);
            let x0 = cx - half + 4;
            let y0 = cy - half + 4;
            let x1 = (x0 + span).min(cx + half - 2);
            let y1 = (y0 + span).min(cy + half - 2);
            for off in -2..=2i32 {
                let c = if off == 0 {
                    Rgba::new(0xFF, 0xFF, 0xFF, alpha)
                } else {
                    Rgba::new(0x78, 0xE4, 0xFF, alpha / 2)
                };
                draw_line_blended(fb, x0 + off, y0, x1 + off, y1, c);
            }
        }
        VfxKind::Fire => {
            for i in 0..7i32 {
                let phase = elapsed + i * 3;
                let ox = ((i * 11 - 33) + ((phase * 5) % 9 - 4)).clamp(-half, half);
                let oy = half - ((phase * 3) % (box_size.max(16)));
                let col = if i % 2 == 0 {
                    Rgba::new(0xFF, 0x64, 0x20, alpha)
                } else {
                    Rgba::new(0xFF, 0xCC, 0x38, alpha)
                };
                for dy in -2..=2 {
                    for dx in -2..=2 {
                        if dx * dx + dy * dy <= 4 {
                            let (px, py) = (cx + ox + dx, cy + oy + dy);
                            if px >= 0
                                && py >= 0
                                && px < fb.width() as i32
                                && py < fb.height() as i32
                            {
                                blend_pixel(fb, px as u32, py as u32, col);
                            }
                        }
                    }
                }
            }
        }
        VfxKind::Water => {
            let r1 = 6 + (elapsed * half) / dur;
            let r2 = (r1 - 8).max(3);
            draw_circle_ring(fb, cx, cy, r1, Rgba::new(0x50, 0xC8, 0xFF, alpha));
            draw_circle_ring(
                fb,
                cx - 6,
                cy - 4,
                r2 / 2,
                Rgba::new(0xB8, 0xF0, 0xFF, alpha),
            );
            draw_circle_ring(
                fb,
                cx + 8,
                cy + 5,
                r2 / 2,
                Rgba::new(0x68, 0xD8, 0xFF, alpha),
            );
        }
        VfxKind::Lightning => {
            let top_y = (cy - half - 14).max(2);
            let segs = [
                (cx + 4, top_y),
                (cx - 6, top_y + 14),
                (cx + 7, top_y + 26),
                (cx - 4, cy),
                (cx + 2, cy + half / 2),
            ];
            for w in segs.windows(2) {
                let (x0, y0) = w[0];
                let (x1, y1) = w[1];
                draw_line_blended(
                    fb,
                    x0 - 1,
                    y0,
                    x1 - 1,
                    y1,
                    Rgba::new(0xFF, 0xE8, 0x48, alpha),
                );
                draw_line_blended(fb, x0, y0, x1, y1, Rgba::new(0xFF, 0xFF, 0xFF, alpha));
                draw_line_blended(
                    fb,
                    x0 + 1,
                    y0,
                    x1 + 1,
                    y1,
                    Rgba::new(0x88, 0xE0, 0xFF, alpha),
                );
            }
        }
        VfxKind::Grass => {
            for i in 0..5i32 {
                let ox = -half + ((elapsed * 3 + i * 13) % (box_size.max(12)));
                let oy = -half / 2 + ((i * 9 + elapsed * 2) % (half.max(8) + 8));
                let col = Rgba::new(0x58, 0xE0, 0x68, alpha);
                draw_line_blended(fb, cx + ox - 3, cy + oy - 2, cx + ox + 3, cy + oy + 2, col);
                draw_line_blended(fb, cx + ox - 2, cy + oy - 2, cx + ox + 2, cy + oy + 2, col);
            }
        }
        VfxKind::Shadow => {
            let r = 8 + ((elapsed * (half - 4).max(6)) / dur);
            draw_circle_ring(fb, cx, cy, r, Rgba::new(0xA8, 0x48, 0xE8, alpha));
            draw_circle_ring(fb, cx, cy, r / 2, Rgba::new(0x38, 0x10, 0x58, alpha));
        }
        VfxKind::Heal => {
            for i in 0..5i32 {
                let ox = (i - 2) * 10;
                let oy = half / 2 - ((elapsed * 2 + i * 5) % (box_size.max(16)));
                let col = if i % 2 == 0 {
                    Rgba::new(0x60, 0xF8, 0x98, alpha)
                } else {
                    Rgba::new(0xFF, 0xF4, 0x88, alpha)
                };
                draw_line_blended(fb, cx + ox - 3, cy + oy, cx + ox + 3, cy + oy, col);
                draw_line_blended(fb, cx + ox, cy + oy - 3, cx + ox, cy + oy + 3, col);
            }
        }
        VfxKind::Buff => {
            let rise = (elapsed * 2) % 18;
            for ox in [-16i32, -6, 6, 16] {
                let y1 = cy + half - rise;
                let y0 = y1 - 14;
                draw_line_blended(
                    fb,
                    cx + ox,
                    y0,
                    cx + ox,
                    y1,
                    Rgba::new(0xFF, 0xDC, 0x58, alpha),
                );
            }
        }
        VfxKind::Debuff => {
            let drop = (elapsed * 2) % 16;
            let y = cy - half / 2 + drop;
            let col = Rgba::new(0xD8, 0x58, 0xB8, alpha);
            draw_line_blended(fb, cx - 10, y - 4, cx, y + 4, col);
            draw_line_blended(fb, cx + 10, y - 4, cx, y + 4, col);
        }
    }
}

#[cfg(test)]
mod tests;
