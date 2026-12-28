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
    let raw = u64::from(raw);
    let scaled = match stage.clamp(-MAX_STAGE, MAX_STAGE) {
        s if s >= 0 => raw * (4 + s as u64) / 4,
        s => raw * 4 / (4 - s) as u64,
    };
    scaled.min(u64::from(u32::MAX)) as u32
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

