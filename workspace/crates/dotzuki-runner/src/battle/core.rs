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

include!("runtime/mod.rs");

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
