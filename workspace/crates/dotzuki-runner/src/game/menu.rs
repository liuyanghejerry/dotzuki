//! The overworld Start menu (party view / bag / save), the scene-opened
//! shop (`openShop`), and the game-over whiteout.
//!
//! These live in a child module of [`super`] so the `impl RunnerGame` blocks
//! below can drive the runner's private state directly (the battle module's
//! pattern of a self-contained screen doesn't fit: the menu owns the
//! runner's party/inventory/money between battles).
//!
//! # Start menu
//!
//! Start in the overworld opens a pause menu (B/Start closes; the overworld
//! is frozen underneath): **Party** (read-only member details from the
//! party-table records plus the persistent HP/MP/status), **Bag** (the
//! inventory; records with a positive heal field can be used on a living,
//! not-full member — capped at max HP, count decremented; fainted members
//! are NOT revived), **Save** (writes the save file immediately, always
//! allowed from the menu), **Close**.
//!
//! # Shops
//!
//! `ScriptCommand::OpenShop { items }` (from `game.openShop([...])`) suspends
//! the scene and opens a shop whose root offers **Buy / Sell / Exit** (B on a
//! list returns to the root; B/Exit on the root resumes the scene with
//! `Void`). Buy: the given items with their record `price` (default 0) and
//! the player's money; A buys (money −= price, inventory += 1, unaffordable
//! entries are marked and rejected). Sell: the player's inventory entries
//! with a positive count, each at `floor(price / 2)` (items priced 0 sell
//! for 0 — allowed); A sells one (money += , count −= 1).
//!
//! # Money
//!
//! The runner owns a `u32`, initialized from the manifest's `shop.startMoney`
//! (default 100) and persisted in the v3 save. The currency label
//! (`shop.currency`, default "G") shows in the shop UI and the Bag.
//!
//! # Whiteout
//!
//! A lost battle arms the whiteout ([`RunnerGame::start_whiteout`]), which
//! fires when the scene that received `"lose"` finishes: a brief blackout, a
//! "<Name> collapsed…" line, then the whole party is healed to full (status
//! cleared). The last on-map `heal` sets the respawn point, with the entry
//! map's spawn as the fallback. Flags, inventory and money carry over.

use std::collections::VecDeque;

use super::list::{draw_list_themed, ListCursor, Placement};
use super::system_ui::SystemScreenSlot;
use crate::scene::SceneVm;
use dotzuki_engine::overworld::types::Direction;
use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_engine_script::command::CommandResult;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_renderer::layout_engine::types::{DataContext, DataValue};

use super::{find_spawn, paginate_for, parse_facing, Mode, RunnerGame};
use crate::battle::{
    apply_stat_bonus, draw_panel_themed, exp_to_next, get_num, get_str, growth_stat,
    parse_cure_target, parse_equip_item, parse_learnset_entries, parse_revive,
    resolve_combatant_level, text, CureTarget, EquipBonuses, PartyMemberState, BASIC_ATTACK_NAME,
};
use crate::manifest::{
    DEFAULT_CURE_FIELD, DEFAULT_CURRENCY, DEFAULT_EQUIP_EFFECT_FIELD, DEFAULT_EQUIP_SLOTS,
    DEFAULT_EQUIP_SLOT_FIELD, DEFAULT_MP_FIELD, DEFAULT_REVIVE_FIELD, DEFAULT_SKILLS_FIELD,
};
use crate::project::LoadedProject;

/// Blackout frames before the whiteout message shows.
const WHITEOUT_BLACKOUT_FRAMES: u32 = 30;

// ── mode payloads ─────────────────────────────────────────────────────────────

/// Whether the save-slot picker is saving or loading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveSlotMode {
    Save,
    Load,
}

/// Which Start-menu view is showing.
pub enum MenuView {
    /// The root entries: Party / Bag / Save / Close.
    Root,
    /// The read-only party detail list.
    Party,
    /// The inventory list.
    Bag,
    /// Picking the party member a bag item is used on.
    BagTarget { item: String },
    /// Picking one of the 3 save slots (Left/Right toggles Save/Load).
    SaveSlots { mode: SaveSlotMode },
    /// Explicit confirmation before overwriting an incompatible save file from
    /// [`MenuView::SaveSlots`] (cursor defaults to `0` = `Cancel`).
    ConfirmOverwriteSave { slot: usize },
    /// Viewing and unequipping one party member's equipment slots.
    Equip { member_idx: usize },
    /// A one-line message ("Game saved.", "It won't have any effect.", …);
    /// any button dismisses back to `back`.
    Note { text: String, back: NoteBack },
}

/// Where a dismissed [`MenuView::Note`] returns to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteBack {
    Root,
    Bag,
    SaveSlots(SaveSlotMode),
}

/// Cached formatted rows and per-member line ranges for [`MenuView::Party`]
/// so idle frames never rebuild records or allocate strings.
#[derive(Debug, Clone)]
pub struct PartyDetailLayout {
    pub width: u32,
    pub lines: Vec<String>,
    /// `(start_line_idx, end_line_idx_exclusive)` for each active party member.
    pub member_spans: Vec<(usize, usize)>,
}

/// Live Start-menu state.
pub struct MenuState {
    pub view: MenuView,
    pub cursor: usize,
    pub scroll: usize,
    pub party_member: usize,
    pub party_cache: Option<PartyDetailLayout>,
    pub save_slots_cache: Option<Vec<crate::save::SaveSlotMeta>>,
}

impl MenuState {
    pub fn new() -> Self {
        Self {
            view: MenuView::Root,
            cursor: 0,
            scroll: 0,
            party_member: 0,
            party_cache: None,
            save_slots_cache: None,
        }
    }
}

/// One shop shelf entry (resolved from the item records at open time).
#[derive(Debug, Clone)]
pub struct ShopItem {
    /// Item record id.
    pub id: String,
    /// Display name (record `name`, else the id).
    pub name: String,
    /// Record `price` (default 0).
    pub price: u32,
}

/// Which shop view is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShopView {
    /// The root entries: Buy / Sell / Exit.
    Root,
    /// The shelf (buy).
    Buy,
    /// The player's sellable inventory.
    Sell,
}

/// Live shop state: the suspended scene engine plus the shelf.
pub struct ShopState {
    pub engine: SceneVm,
    pub items: Vec<ShopItem>,
    pub cursor: usize,
    /// Transient message line ("Bought a Potion!" / "Not enough money…").
    pub note: Option<String>,
    /// The current view (root / buy / sell).
    pub view: ShopView,
}

impl ShopState {
    pub fn new(engine: SceneVm, items: Vec<ShopItem>) -> Self {
        Self {
            engine,
            items,
            cursor: 0,
            note: None,
            view: ShopView::Root,
        }
    }
}

/// The game-over whiteout phase machine: blackout first, then the message.
pub struct WhiteoutState {
    /// Blackout frames left before the message shows.
    pub blackout: u32,
    /// The message pages (A advances; draining them lands the whiteout).
    pub pages: VecDeque<String>,
}

// ── bilingual labels ──────────────────────────────────────────────────────────

/// The small en/zh label table for the menu/shop/whiteout UI.
#[derive(Debug, Clone, Copy)]
struct Labels {
    party: &'static str,
    bag: &'static str,
    save: &'static str,
    load: &'static str,
    close: &'static str,
    saved: &'static str,
    save_failed: &'static str,
    empty_slot: &'static str,
    incompatible_save: &'static str,
    incompatible_slot: &'static str,
    overwrite_prompt: &'static str,
    save_slot_prompt: &'static str,
    load_slot_prompt: &'static str,
    no_effect: &'static str,
    empty: &'static str,
    no_party: &'static str,
    use_on_whom: &'static str,
    skills: &'static str,
    money: &'static str,
    buy: &'static str,
    sell: &'static str,
    exit: &'static str,
    buy_prompt: &'static str,
    sell_prompt: &'static str,
    bought: &'static str,
    sold: &'static str,
    no_money: &'static str,
    nothing_for_sale: &'static str,
    nothing_to_sell: &'static str,
}

const LABELS_EN: Labels = Labels {
    party: "Party",
    bag: "Bag",
    save: "Save",
    load: "Load",
    close: "Close",
    saved: "Game saved.",
    save_failed: "Save failed.",
    empty_slot: "That slot is empty.",
    incompatible_save: "(incompatible save)",
    incompatible_slot: "That save is incompatible.",
    overwrite_prompt: "Overwrite incompatible save?",
    save_slot_prompt: "Save slot (L/R: Load)",
    load_slot_prompt: "Load slot (L/R: Save)",
    no_effect: "It won't have any effect.",
    empty: "(empty)",
    no_party: "No party members.",
    use_on_whom: "Use on whom?",
    skills: "Skills",
    money: "Money",
    buy: "Buy",
    sell: "Sell",
    exit: "Exit",
    buy_prompt: "What would you like?",
    sell_prompt: "What will you sell?",
    bought: "Bought",
    sold: "Sold",
    no_money: "Not enough money…",
    nothing_for_sale: "Nothing for sale.",
    nothing_to_sell: "Nothing to sell.",
};

const LABELS_ZH: Labels = Labels {
    party: "队伍",
    bag: "背包",
    save: "存档",
    load: "读档",
    close: "关闭",
    saved: "已保存。",
    save_failed: "保存失败。",
    empty_slot: "该槽位为空。",
    incompatible_save: "（不兼容存档）",
    incompatible_slot: "该存档不兼容。",
    overwrite_prompt: "覆盖不兼容存档？",
    save_slot_prompt: "选择存档位（左右切换读档）",
    load_slot_prompt: "选择读档位（左右切换存档）",
    no_effect: "没有任何效果。",
    empty: "（空）",
    no_party: "还没有伙伴。",
    use_on_whom: "给谁使用？",
    skills: "技能",
    money: "金钱",
    buy: "购买",
    sell: "出售",
    exit: "离开",
    buy_prompt: "要点什么？",
    sell_prompt: "要卖什么？",
    bought: "买到了",
    sold: "卖出了",
    no_money: "金钱不足……",
    nothing_for_sale: "没有商品。",
    nothing_to_sell: "没有可出售的物品。",
};

fn labels(lang: &str) -> Labels {
    if lang == "zh" {
        LABELS_ZH
    } else {
        LABELS_EN
    }
}

/// "<name> recovered <n> HP!" (interpolated, so it can't sit in `Labels`).
fn recovered_line(lang: &str, name: &str, n: u32) -> String {
    if lang == "zh" {
        format!("{name} 恢复了 {n} 点 HP！")
    } else {
        format!("{name} recovered {n} HP!")
    }
}

/// "<name> recovered <n> MP!"
fn recovered_mp_line(lang: &str, name: &str, n: u32) -> String {
    if lang == "zh" {
        format!("{name} 恢复了 {n} 点 MP！")
    } else {
        format!("{name} recovered {n} MP!")
    }
}

/// "<name> was revived!"
fn revived_line(lang: &str, name: &str, hp: u32) -> String {
    if lang == "zh" {
        format!("{name} 复苏了（{hp} HP）！")
    } else {
        format!("{name} was revived ({hp} HP)!")
    }
}

/// "<name> was cured of <status>!"
fn cured_line(lang: &str, name: &str, status: &str) -> String {
    if lang == "zh" {
        format!("{name} 的 {status} 状态解除了！")
    } else {
        format!("{name} was cured of {status}!")
    }
}

/// "Bought a <name>!" shop note.
fn bought_line(lang: &str, name: &str) -> String {
    if lang == "zh" {
        format!("{}{name}！", labels(lang).bought)
    } else {
        format!("{} a {name}!", labels(lang).bought)
    }
}

/// "Sold a <name>!" shop note.
fn sold_line(lang: &str, name: &str) -> String {
    if lang == "zh" {
        format!("{}{name}！", labels(lang).sold)
    } else {
        format!("{} a {name}!", labels(lang).sold)
    }
}

/// "<name> collapsed…" whiteout line.
fn collapsed_line(lang: &str, name: &str) -> String {
    if lang == "zh" {
        format!("{name} 倒下了……")
    } else {
        format!("{name} collapsed…")
    }
}

// ── record-derived info (items / party) ───────────────────────────────────────

/// The menu/shop view of one item record: display name, recovery/revive/cure
/// fields, and price. Without a `battle.items` block every item is an unusable,
/// priceless id.
#[derive(Debug, Clone)]
pub struct ItemInfo {
    pub name: String,
    pub heal: u32,
    pub heal_mp: u32,
    pub revive: bool,
    pub revive_hp: u32,
    pub cure_status: Option<CureTarget>,
    pub equip_slot: Option<String>,
    pub equip_bonuses: EquipBonuses,
    pub price: u32,
}

impl ItemInfo {
    /// Whether this item has at least one usable effect in the Bag.
    pub fn is_usable(&self) -> bool {
        self.heal > 0 || self.heal_mp > 0 || self.revive || self.cure_status.is_some()
    }

    /// Whether this item can be equipped into an equipment slot.
    pub fn is_equippable(&self) -> bool {
        self.equip_slot.is_some()
    }

    /// Whether applying this item to `member` would change any state.
    pub fn can_apply_to(&self, member: &MemberInfo) -> bool {
        if self.revive {
            return member.hp == 0;
        }
        if member.hp == 0 {
            return false;
        }
        let can_hp = self.heal > 0 && member.hp < member.max_hp;
        let can_mp = self.heal_mp > 0 && member.mp < member.max_mp;
        let can_cure = self
            .cure_status
            .as_ref()
            .is_some_and(|c| c.matches(member.status.as_deref()));
        can_hp || can_mp || can_cure
    }
}

/// Resolve an item id against the manifest's `battle.items` table.
pub fn item_info(project: &LoadedProject, id: &str) -> ItemInfo {
    let fallback = || ItemInfo {
        name: id.to_string(),
        heal: 0,
        heal_mp: 0,
        revive: false,
        revive_hp: 0,
        cure_status: None,
        equip_slot: None,
        equip_bonuses: EquipBonuses::default(),
        price: 0,
    };
    let Some(items) = project
        .manifest()
        .battle
        .as_ref()
        .and_then(|b| b.items.as_ref())
    else {
        return fallback();
    };
    let Some(dir) = project.table_dir_rel(&items.table) else {
        return fallback();
    };
    let mp_field = items.mp_field.as_deref().unwrap_or(DEFAULT_MP_FIELD);
    let revive_field = items
        .revive_field
        .as_deref()
        .unwrap_or(DEFAULT_REVIVE_FIELD);
    let cure_field = items.cure_field.as_deref().unwrap_or(DEFAULT_CURE_FIELD);
    let equip_cfg = project
        .manifest()
        .battle
        .as_ref()
        .and_then(|b| b.equipment.as_ref());
    let slot_field = equip_cfg
        .map(|e| e.slot_field.as_str())
        .unwrap_or(DEFAULT_EQUIP_SLOT_FIELD);
    let effect_field = equip_cfg
        .map(|e| e.effect_field.as_str())
        .unwrap_or(DEFAULT_EQUIP_EFFECT_FIELD);
    match project.records.read(&dir, id) {
        Ok(rec) => {
            let heal = get_num(&rec, &items.heal_field).unwrap_or(0);
            let (revive, revive_hp) = parse_revive(&rec, revive_field, heal);
            let (equip_slot, equip_bonuses) = match parse_equip_item(&rec, slot_field, effect_field)
            {
                Some((slot, bonuses)) => (Some(slot), bonuses),
                None => (None, EquipBonuses::default()),
            };
            ItemInfo {
                name: get_str(&rec, "name").unwrap_or(id).to_string(),
                heal,
                heal_mp: get_num(&rec, mp_field).unwrap_or(0),
                revive,
                revive_hp,
                cure_status: parse_cure_target(&rec, cure_field),
                equip_slot,
                equip_bonuses,
                price: get_num(&rec, "price").unwrap_or(0),
            }
        }
        Err(e) => {
            log::warn!("item record '{id}': {e:#}");
            fallback()
        }
    }
}

/// One party member as the menu displays it: base stats from the record
/// (growth-applied when the manifest has a `battle.levels` block), current
/// HP/MP/status from the runner's persistent state.
#[derive(Debug, Clone)]
pub struct MemberInfo {
    pub id: String,
    pub name: String,
    pub hp: u32,
    pub max_hp: u32,
    pub mp: u32,
    pub max_mp: u32,
    pub status: Option<String>,
    /// Current level (1 when levels are off).
    pub level: u8,
    /// EXP progress toward the next level (0 when levels are off).
    pub exp: u32,
    /// EXP needed for the next level (`Some` only with a `levels` block).
    pub exp_to_next: Option<u32>,
    pub attack: u32,
    pub defense: u32,
    pub speed: u32,
    pub element: Option<String>,
    /// Skill display names (record ids resolved through the skills table).
    pub skills: Vec<String>,
    /// Currently equipped items (`slot` → `item_id`).
    pub equipment: std::collections::HashMap<String, String>,
}

/// The party as the menu displays it: every record of the party table
/// (sorted by id), stats via the manifest's `battle` field mapping — with
/// the level-growth multiplier when a `levels` block is present (level from
/// the persistent state, else the record's `levelField`, default 1) — and
/// current HP/MP/status from `state` (full when no battle/save produced one
/// yet). Empty when the project has no battle section / party table.
/// Roster-aware party member details: when `roster` is `Some`, lists
/// only those member ids in that exact order; when `None`, falls back to the
/// manifest's `battle.party.starting` list or all records of the party table.
pub fn party_info_with_roster(
    project: &LoadedProject,
    state: Option<&[PartyMemberState]>,
    roster: Option<&[String]>,
) -> Vec<MemberInfo> {
    let Some(battle) = project.manifest().battle.as_ref() else {
        return Vec::new();
    };
    let Some(party_ref) = battle.party.as_ref() else {
        return Vec::new();
    };
    let Some(dir) = project.table_dir_rel(&party_ref.table) else {
        return Vec::new();
    };
    let stats = battle.stats.clone().unwrap_or_default();
    let skills_field = battle
        .skills
        .as_ref()
        .map(|s| s.field.clone())
        .unwrap_or_else(|| DEFAULT_SKILLS_FIELD.to_string());
    let skills_dir = battle
        .skills
        .as_ref()
        .and_then(|s| project.table_dir_rel(&s.table));
    let table_ids;
    let ids: &[String] = match roster.or(party_ref.starting.as_deref()) {
        Some(custom) => custom,
        None => {
            table_ids = project.records.ids(&dir);
            &table_ids
        }
    };
    let mut out = Vec::new();
    for id in ids.iter() {
        let Ok(rec) = project.records.read(&dir, id) else {
            continue;
        };
        let cur = state.and_then(|s| s.iter().find(|m| &m.id == id));
        // Share effective-level resolution with `BattleSetup` so `learnset`
        // skills unlock identically in `MenuView::Party` even when the
        // project omits a `battle.levels` growth block.
        let level = resolve_combatant_level(
            &rec,
            battle.levels.as_ref().map(|l| l.level_field.as_str()),
            cur.and_then(|m| m.effective_saved_level(battle.levels.is_some())),
            None,
        );
        let (exp, exp_to_next) = match &battle.levels {
            Some(levels) => (
                cur.map(|m| m.exp).unwrap_or(0),
                Some(exp_to_next(levels.curve.base, levels.curve.exponent, level)),
            ),
            None => (0, None),
        };
        let grown = |raw: u32| match &battle.levels {
            Some(levels) => growth_stat(raw, level, levels.growth),
            None => raw,
        };
        let equipment = cur.map(|m| m.equipment.clone()).unwrap_or_default();
        let mut eq_bonuses = EquipBonuses::default();
        if !equipment.is_empty() {
            let mut keys: Vec<&String> = equipment.keys().collect();
            keys.sort();
            for k in keys {
                if let Some(item_id) = equipment.get(k) {
                    let info = item_info(project, item_id);
                    eq_bonuses.add(&info.equip_bonuses);
                }
            }
        }
        let max_hp = apply_stat_bonus(
            grown(get_num(&rec, &stats.hp).unwrap_or(1)),
            eq_bonuses.hp,
            1,
        );
        let max_mp = apply_stat_bonus(
            grown(
                battle
                    .resource
                    .as_deref()
                    .and_then(|f| get_num(&rec, f))
                    .unwrap_or(0),
            ),
            eq_bonuses.mp,
            0,
        );
        out.push(MemberInfo {
            name: get_str(&rec, "name").unwrap_or(&id).to_string(),
            hp: cur.map(|m| m.hp.min(max_hp)).unwrap_or(max_hp),
            max_hp,
            mp: cur.map(|m| m.mp.min(max_mp)).unwrap_or(max_mp),
            max_mp,
            status: cur.and_then(|m| m.status.clone()),
            level,
            exp,
            exp_to_next,
            attack: apply_stat_bonus(
                grown(get_num(&rec, &stats.attack).unwrap_or(1)),
                eq_bonuses.attack,
                1,
            ),
            defense: apply_stat_bonus(
                grown(get_num(&rec, &stats.defense).unwrap_or(1)),
                eq_bonuses.defense,
                1,
            ),
            speed: apply_stat_bonus(
                grown(get_num(&rec, &stats.speed).unwrap_or(1)),
                eq_bonuses.speed,
                1,
            ),
            element: get_str(&rec, "element").map(str::to_string),
            skills: skill_names(
                &rec,
                &skills_field,
                level,
                &project.records,
                skills_dir.as_deref(),
            ),
            equipment,
            id: id.clone(),
        });
    }
    out
}

/// A record's skill display names: the configured skills field's ids plus any
/// `learnset` skills unlocked up to `level`, resolved through the skills table
/// using the same acceptance rules as [`BattleSetup`] (skipping entries when
/// the skills table or skill record is missing); the built-in Attack when empty.
fn skill_names(
    rec: &serde_json::Value,
    field: &str,
    level: u8,
    records: &crate::records::Records,
    skills_dir: Option<&str>,
) -> Vec<String> {
    let mut ids_seen = Vec::new();
    let mut names = Vec::new();
    if let Some(dir) = skills_dir {
        let mut push_id = |id: &str| {
            if ids_seen.iter().any(|s| s == id) {
                return;
            }
            let Ok(skill_rec) = records.read(dir, id) else {
                return;
            };
            ids_seen.push(id.to_string());
            let name = get_str(&skill_rec, "name")
                .map(str::to_string)
                .unwrap_or_else(|| id.to_string());
            names.push(name);
        };
        if let Some(ids) = rec.get(field).and_then(|v| v.as_array()) {
            for id in ids.iter().filter_map(|v| v.as_str()) {
                push_id(id);
            }
        }
        for (req_lv, skill_id) in parse_learnset_entries(rec) {
            if req_lv <= level {
                push_id(&skill_id);
            }
        }
    }
    if names.is_empty() {
        names.push(BASIC_ATTACK_NAME.to_string());
    }
    names
}

// ── RunnerGame: shared bits ───────────────────────────────────────────────────

impl RunnerGame {
    /// The currency label (manifest `shop.currency`, default "G").
    pub(crate) fn currency(&self) -> &str {
        self.project
            .manifest()
            .shop
            .as_ref()
            .map(|s| s.currency.as_str())
            .unwrap_or(DEFAULT_CURRENCY)
    }

    /// Resolve the item ids an `openShop` command names into shelf entries
    /// (unknown ids open as name=id, price 0 — never a scene deadlock).
    pub(crate) fn build_shop_items(&self, ids: &[String]) -> Vec<ShopItem> {
        ids.iter()
            .map(|id| {
                let info = item_info(&self.project, id);
                ShopItem {
                    id: id.clone(),
                    name: info.name,
                    price: info.price,
                }
            })
            .collect()
    }

    /// Materialize the persistent inventory from the manifest's starting
    /// counts the first time menu/shop code needs it.
    pub(crate) fn ensure_inventory(&mut self) {
        if self.inventory.is_none() {
            self.inventory = Some(
                self.project
                    .manifest()
                    .battle
                    .as_ref()
                    .and_then(|b| b.items.as_ref())
                    .map(|i| i.starting.clone())
                    .unwrap_or_default(),
            );
        }
    }

    /// The active party roster: explicit `party_roster` if customized, else
    /// `battle.party.starting` from the manifest (`None` ⇒ all party records).
    pub(crate) fn active_party_roster(&self) -> Option<&[String]> {
        self.party_roster.as_deref().or_else(|| {
            self.project
                .manifest()
                .battle
                .as_ref()
                .and_then(|b| b.party.as_ref())
                .and_then(|p| p.starting.as_deref())
        })
    }

    /// Active party member ids in display/battle order (without parsing record JSON).
    pub(crate) fn active_party_ids(&self) -> Vec<String> {
        if let Some(roster) = self.active_party_roster() {
            return roster.to_vec();
        }
        self.project
            .manifest()
            .battle
            .as_ref()
            .and_then(|b| b.party.as_ref())
            .and_then(|p| self.project.table_dir_rel(&p.table))
            .map(|dir| self.project.records.ids(&dir).to_vec())
            .unwrap_or_default()
    }

    /// Materialize the persistent party state (full HP/MP, no status) the
    /// first time menu/party code needs it (e.g. a Bag heal before any battle).
    /// Level/exp seed from the records (the `levelField`, default 1 / 0).
    pub(crate) fn ensure_party_state(&mut self) {
        if self.party_state.is_none() {
            let has_levels = self
                .project
                .manifest()
                .battle
                .as_ref()
                .is_some_and(|b| b.levels.is_some());
            let members = party_info_with_roster(&self.project, None, self.active_party_roster());
            if !members.is_empty() {
                self.party_state = Some(
                    members
                        .into_iter()
                        .map(|m| PartyMemberState {
                            id: m.id,
                            hp: m.max_hp,
                            mp: m.max_mp,
                            status: None,
                            level: m.level,
                            level_explicit: has_levels,
                            exp: m.exp,
                            equipment: m.equipment,
                        })
                        .collect(),
                );
            }
        }
    }

    /// Recruit `id` into the active party (at `level_override` when `> 0`),
    /// returning `true` if newly added to the active roster.
    pub(crate) fn join_party(&mut self, id: &str, level_override: u8) -> bool {
        let (stats, levels, resource, rec) = {
            let Some(battle) = self.project.manifest().battle.as_ref() else {
                return false;
            };
            let Some(party_ref) = battle.party.as_ref() else {
                return false;
            };
            let Some(dir) = self.project.table_dir_rel(&party_ref.table) else {
                return false;
            };
            let Ok(rec) = self.project.records.read(&dir, id) else {
                log::warn!("joinParty('{id}'): no such record in party table");
                return false;
            };
            (
                battle.stats.clone().unwrap_or_default(),
                battle.levels.clone(),
                battle.resource.clone(),
                rec,
            )
        };
        self.ensure_party_state();
        let mut roster = self.active_party_ids();
        if roster.iter().any(|m| m == id) {
            return false;
        }
        roster.push(id.to_string());
        self.party_roster = Some(roster);

        let party = self.party_state.get_or_insert_with(Vec::new);
        if let Some(existing) = party.iter_mut().find(|m| m.id == id) {
            if level_override > 0 {
                existing.level = level_override;
                existing.level_explicit = true;
            }
            return true;
        }
        let level = resolve_combatant_level(
            &rec,
            levels.as_ref().map(|l| l.level_field.as_str()),
            None,
            Some(level_override),
        );
        let grown = |raw: u32| match &levels {
            Some(levels) => growth_stat(raw, level.max(1), levels.growth),
            None => raw,
        };
        let max_hp = grown(get_num(&rec, &stats.hp).unwrap_or(1));
        let max_mp = grown(
            resource
                .as_deref()
                .and_then(|f| get_num(&rec, f))
                .unwrap_or(0),
        );
        party.push(PartyMemberState {
            id: id.to_string(),
            hp: max_hp,
            mp: max_mp,
            status: None,
            level: level.max(1),
            level_explicit: level_override > 0 || levels.is_some(),
            exp: 0,
            equipment: std::collections::HashMap::new(),
        });
        true
    }

    /// Remove `id` from the active party roster while preserving its persistent
    /// state in `party_state` so rejoining retains level/EXP.
    pub(crate) fn leave_party(&mut self, id: &str) -> bool {
        self.ensure_party_state();
        let mut roster = self.active_party_ids();
        let before = roster.len();
        roster.retain(|m| m != id);
        if roster.len() == before {
            return false;
        }
        self.party_roster = Some(roster);
        true
    }

    /// Configured equipment slot ids (from `battle.equipment.slots` or defaults).
    pub(crate) fn equip_slots(&self) -> Vec<String> {
        self.project
            .manifest()
            .battle
            .as_ref()
            .and_then(|b| b.equipment.as_ref())
            .map(|e| e.slots.clone())
            .unwrap_or_else(|| {
                DEFAULT_EQUIP_SLOTS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect()
            })
    }

    /// Equip `item_id` onto party member `member_id`, decrementing the bag by 1
    /// and returning any previously equipped item in that slot to the bag.
    pub fn equip_item(&mut self, member_id: &str, item_id: &str) -> bool {
        let info = item_info(&self.project, item_id);
        let Some(slot) = info.equip_slot else {
            return false;
        };
        self.ensure_party_state();
        self.ensure_inventory();
        let inv = self
            .inventory
            .get_or_insert_with(std::collections::HashMap::new);
        let count = inv.get(item_id).copied().unwrap_or(0);
        if count == 0 {
            return false;
        }
        let Some(party) = &mut self.party_state else {
            return false;
        };
        let Some(member) = party.iter_mut().find(|m| m.id == member_id) else {
            return false;
        };
        if count == 1 {
            inv.remove(item_id);
        } else {
            inv.insert(item_id.to_string(), count - 1);
        }
        if let Some(prev) = member.equipment.insert(slot, item_id.to_string()) {
            *inv.entry(prev).or_insert(0) += 1;
        }
        true
    }

    /// Unequip `slot` from `member_id`, returning the removed item id to the bag.
    pub fn unequip_slot(&mut self, member_id: &str, slot: &str) -> Option<String> {
        self.ensure_party_state();
        self.ensure_inventory();
        let party = self.party_state.as_mut()?;
        let member = party.iter_mut().find(|m| m.id == member_id)?;
        let removed = member.equipment.remove(slot)?;
        let inv = self
            .inventory
            .get_or_insert_with(std::collections::HashMap::new);
        *inv.entry(removed.clone()).or_insert(0) += 1;
        Some(removed)
    }

    /// Inventory entries with a positive count, sorted by item id.
    fn bag_entries(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .inventory
            .as_ref()
            .map(|inv| {
                inv.iter()
                    .filter(|(_, count)| **count > 0)
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default();
        ids.sort();
        ids
    }
}

// ── RunnerGame: the Start menu ────────────────────────────────────────────────

impl RunnerGame {
    /// Clear/refresh cached menu layouts (such as `MenuState::party_cache`) and
    /// retained framebuffer pixels when underlying data records hot-reload.
    pub(crate) fn invalidate_menu_record_caches(&mut self) {
        self.speaker_portraits.clear();
        let rebuilt = if matches!(
            &self.mode,
            Mode::Menu(MenuState {
                view: MenuView::Party,
                ..
            })
        ) {
            Some((
                self.build_party_detail_layout(),
                self.party_panel_max_rows(),
            ))
        } else {
            None
        };
        if let Mode::Menu(s) = &mut self.mode {
            if let Some((layout, max_rows)) = rebuilt {
                if layout.member_spans.is_empty() {
                    s.party_member = 0;
                    s.scroll = 0;
                    s.cursor = 0;
                } else {
                    s.party_member = s.party_member.min(layout.member_spans.len() - 1);
                    let max_scroll = layout.lines.len().saturating_sub(max_rows);
                    s.scroll = s.scroll.min(max_scroll);
                    s.cursor = layout.member_spans[s.party_member].0;
                }
                s.party_cache = Some(layout);
            } else {
                s.party_cache = None;
            }
        }
        self.retained.invalidate();
        if self.panel.is_some() {
            self.refresh_panel(false);
        }
    }

    /// Refresh cached save-slot metadata when the in-game slot picker or
    /// Title Screen slot picker is currently open.
    pub(crate) fn refresh_open_save_slots_cache(&mut self) {
        if matches!(
            &self.mode,
            Mode::Menu(MenuState {
                view: MenuView::SaveSlots { .. } | MenuView::ConfirmOverwriteSave { .. },
                ..
            })
        ) {
            let fresh = self.save_slots();
            if let Mode::Menu(s) = &mut self.mode {
                s.save_slots_cache = Some(fresh);
            }
            self.retained.invalidate();
            if self.panel.is_some() {
                self.refresh_panel(false);
            }
        } else if matches!(&self.mode, Mode::Title(_)) {
            self.refresh_title_slots();
        }
    }

    /// One frame of the Start menu.
    pub(crate) fn update_menu(&mut self, mut state: MenuState, input: &InputState) {
        let l = labels(&self.lang);
        let cancelled =
            input.is_just_pressed(GbButton::B) || input.is_just_pressed(GbButton::Start);
        let confirmed = input.is_just_pressed(GbButton::A);
        let view = std::mem::replace(&mut state.view, MenuView::Root);
        state.view = match view {
            MenuView::Root => {
                move_cursor(input, &mut state.cursor, 4);
                if cancelled {
                    self.mode = Mode::Overworld;
                    return;
                }
                if !confirmed {
                    MenuView::Root
                } else {
                    let cursor = state.cursor;
                    state.cursor = 0;
                    match self.pick_root(cursor) {
                        Some(view) => {
                            if matches!(view, MenuView::SaveSlots { .. }) {
                                state.cursor = self.active_save_slot % crate::save::SAVE_SLOTS;
                                state.save_slots_cache = Some(self.save_slots());
                            } else if matches!(view, MenuView::Party) {
                                state.scroll = 0;
                                state.party_member = 0;
                                state.party_cache = Some(self.build_party_detail_layout());
                            }
                            view
                        }
                        None => {
                            self.mode = Mode::Overworld;
                            return;
                        }
                    }
                }
            }
            MenuView::Party => {
                let down = input.is_just_pressed(GbButton::Down);
                let up = input.is_just_pressed(GbButton::Up);
                let right = input.is_just_pressed(GbButton::Right);
                if !down && !up && !right && !confirmed && !cancelled {
                    MenuView::Party
                } else if confirmed || cancelled {
                    state.cursor = 0;
                    state.scroll = 0;
                    state.party_member = 0;
                    state.party_cache = None;
                    self.play_sfx_cue("cancel");
                    MenuView::Root
                } else {
                    let layout = state
                        .party_cache
                        .get_or_insert_with(|| self.build_party_detail_layout());
                    let count = layout.member_spans.len();
                    let max_rows = self.party_panel_max_rows();
                    let max_scroll = layout.lines.len().saturating_sub(max_rows);
                    if down {
                        let cur_end = if count > 0 {
                            layout.member_spans[state.party_member.min(count - 1)].1
                        } else {
                            0
                        };
                        if count > 0
                            && state.scroll + max_rows < cur_end
                            && state.scroll < max_scroll
                        {
                            // Oversized member detail span: scroll within the currently
                            // selected member first so every detail row can be viewed
                            // before advancing selection to the next member.
                            state.scroll = (state.scroll + 1).min(max_scroll);
                            self.play_sfx_cue("cursor");
                            self.retained.invalidate();
                        } else if count > 0 && state.party_member + 1 < count {
                            state.party_member += 1;
                            let (start, end) = layout.member_spans[state.party_member];
                            if end.saturating_sub(start) > max_rows {
                                state.scroll = start.min(max_scroll);
                            } else {
                                if end > state.scroll + max_rows {
                                    state.scroll =
                                        end.saturating_sub(max_rows).min(start).min(max_scroll);
                                }
                                if start < state.scroll {
                                    state.scroll = start.min(max_scroll);
                                }
                            }
                            state.cursor = start;
                            self.play_sfx_cue("cursor");
                            self.retained.invalidate();
                        } else if state.scroll < max_scroll {
                            state.scroll = (state.scroll + 1).min(max_scroll);
                            self.play_sfx_cue("cursor");
                            self.retained.invalidate();
                        }
                        MenuView::Party
                    } else if up {
                        let cur_start = if count > 0 {
                            layout.member_spans[state.party_member.min(count - 1)].0
                        } else {
                            0
                        };
                        if count > 0 && state.scroll > cur_start {
                            state.scroll -= 1;
                            self.play_sfx_cue("cursor");
                            self.retained.invalidate();
                        } else if count > 0 && state.party_member > 0 {
                            state.party_member -= 1;
                            let (start, end) = layout.member_spans[state.party_member];
                            if end.saturating_sub(start) > max_rows {
                                state.scroll = end.saturating_sub(max_rows).min(max_scroll);
                            } else if start < state.scroll {
                                state.scroll = start.min(max_scroll);
                            } else if end > state.scroll + max_rows {
                                state.scroll =
                                    end.saturating_sub(max_rows).min(start).min(max_scroll);
                            }
                            state.cursor = start;
                            self.play_sfx_cue("cursor");
                            self.retained.invalidate();
                        } else if state.scroll > 0 {
                            state.scroll -= 1;
                            self.play_sfx_cue("cursor");
                            self.retained.invalidate();
                        }
                        MenuView::Party
                    } else if count > 0 {
                        let pick_member = state.party_member.min(count - 1);
                        state.cursor = 0;
                        state.party_cache = None;
                        self.play_sfx_cue("confirm");
                        MenuView::Equip {
                            member_idx: pick_member,
                        }
                    } else {
                        MenuView::Party
                    }
                }
            }
            MenuView::Equip { mut member_idx } => {
                let members = party_info_with_roster(
                    &self.project,
                    self.party_state.as_deref(),
                    self.active_party_roster(),
                );
                let slots = self.equip_slots();
                if cancelled || members.is_empty() || slots.is_empty() {
                    let layout = self.build_party_detail_layout();
                    let count = layout.member_spans.len();
                    if count > 0 {
                        let sel = member_idx.min(count - 1);
                        let (start, end) = layout.member_spans[sel];
                        let max_rows = self.party_panel_max_rows();
                        let max_scroll = layout.lines.len().saturating_sub(max_rows);
                        if end > state.scroll + max_rows {
                            state.scroll = end.saturating_sub(max_rows).min(start).min(max_scroll);
                        }
                        if start < state.scroll {
                            state.scroll = start.min(max_scroll);
                        }
                        state.party_member = sel;
                        state.cursor = start;
                    } else {
                        state.party_member = 0;
                        state.cursor = 0;
                    }
                    state.party_cache = Some(layout);
                    MenuView::Party
                } else {
                    if input.is_just_pressed(GbButton::Left) {
                        member_idx = (member_idx + members.len() - 1) % members.len();
                        state.cursor = 0;
                    } else if input.is_just_pressed(GbButton::Right) {
                        member_idx = (member_idx + 1) % members.len();
                        state.cursor = 0;
                    }
                    if input.is_just_pressed(GbButton::Left)
                        || input.is_just_pressed(GbButton::Right)
                    {
                        self.retained.invalidate();
                    }
                    move_cursor(input, &mut state.cursor, slots.len());
                    if confirmed {
                        let m = &members[member_idx % members.len()];
                        let slot = &slots[state.cursor % slots.len()];
                        if let Some(removed_id) = self.unequip_slot(&m.id, slot) {
                            let item_name = item_info(&self.project, &removed_id).name;
                            let text = if self.lang == "zh" {
                                format!("{} 卸下了 {}。", m.name, item_name)
                            } else {
                                format!("{} unequipped {}.", m.name, item_name)
                            };
                            MenuView::Note {
                                text,
                                back: NoteBack::Root,
                            }
                        } else {
                            MenuView::Equip { member_idx }
                        }
                    } else {
                        MenuView::Equip { member_idx }
                    }
                }
            }
            MenuView::Bag => {
                if cancelled {
                    state.cursor = 0;
                    MenuView::Root
                } else {
                    let up_down = input.is_just_pressed(GbButton::Up)
                        || input.is_just_pressed(GbButton::Down);
                    if !up_down && !confirmed {
                        MenuView::Bag
                    } else if !confirmed {
                        let len = self
                            .inventory
                            .as_ref()
                            .map_or(0, |inv| inv.values().filter(|&&c| c > 0).count());
                        if len > 0 {
                            move_cursor(input, &mut state.cursor, len);
                        }
                        MenuView::Bag
                    } else {
                        let entries = self.bag_entries();
                        if entries.is_empty() {
                            MenuView::Bag
                        } else {
                            move_cursor(input, &mut state.cursor, entries.len());
                            let id = entries[state.cursor % entries.len()].clone();
                            let info = item_info(&self.project, &id);
                            if info.is_usable() || info.is_equippable() {
                                self.ensure_party_state();
                                state.cursor = 0;
                                MenuView::BagTarget { item: id }
                            } else {
                                MenuView::Note {
                                    text: l.no_effect.to_string(),
                                    back: NoteBack::Bag,
                                }
                            }
                        }
                    }
                }
            }
            MenuView::BagTarget { item } => {
                if cancelled {
                    MenuView::Bag
                } else {
                    let members = party_info_with_roster(
                        &self.project,
                        self.party_state.as_deref(),
                        self.active_party_roster(),
                    );
                    if members.is_empty() {
                        MenuView::Bag
                    } else {
                        move_cursor(input, &mut state.cursor, members.len());
                        if confirmed {
                            let member = members[state.cursor % members.len()].clone();
                            self.use_bag_item(&item, &member)
                        } else {
                            MenuView::BagTarget { item }
                        }
                    }
                }
            }
            MenuView::SaveSlots { mut mode } => {
                if cancelled {
                    state.cursor = 2;
                    state.save_slots_cache = None;
                    MenuView::Root
                } else {
                    if input.is_just_pressed(GbButton::Left)
                        || input.is_just_pressed(GbButton::Right)
                    {
                        mode = match mode {
                            SaveSlotMode::Save => SaveSlotMode::Load,
                            SaveSlotMode::Load => SaveSlotMode::Save,
                        };
                        self.retained.invalidate();
                    }
                    move_cursor(input, &mut state.cursor, crate::save::SAVE_SLOTS);
                    if confirmed {
                        let slot = state.cursor % crate::save::SAVE_SLOTS;
                        let slots = self.save_slots();
                        let is_incompatible = slots
                            .get(slot)
                            .is_some_and(|s| !s.occupied && s.file_exists);
                        match mode {
                            SaveSlotMode::Save => {
                                if is_incompatible {
                                    // Default cursor to `Cancel` (0) so double-tapping never
                                    // silently destroys an incompatible save file.
                                    state.cursor = 0;
                                    state.save_slots_cache = Some(slots);
                                    self.retained.invalidate();
                                    MenuView::ConfirmOverwriteSave { slot }
                                } else if self.save_to_slot(slot) {
                                    state.save_slots_cache = None;
                                    MenuView::Note {
                                        text: l.saved.to_string(),
                                        back: NoteBack::Root,
                                    }
                                } else {
                                    state.save_slots_cache = Some(self.save_slots());
                                    self.play_sfx_cue("cancel");
                                    MenuView::Note {
                                        text: l.save_failed.to_string(),
                                        back: NoteBack::SaveSlots(SaveSlotMode::Save),
                                    }
                                }
                            }
                            SaveSlotMode::Load => {
                                if self.load_from_slot(slot) {
                                    self.mode = Mode::Overworld;
                                    return;
                                }
                                state.save_slots_cache = Some(slots);
                                let msg = if is_incompatible {
                                    l.incompatible_slot
                                } else {
                                    l.empty_slot
                                };
                                MenuView::Note {
                                    text: msg.to_string(),
                                    back: NoteBack::SaveSlots(mode),
                                }
                            }
                        }
                    } else {
                        MenuView::SaveSlots { mode }
                    }
                }
            }
            MenuView::ConfirmOverwriteSave { slot } => {
                move_cursor(input, &mut state.cursor, 2);
                if cancelled {
                    state.cursor = slot % crate::save::SAVE_SLOTS;
                    if state.save_slots_cache.is_none() {
                        state.save_slots_cache = Some(self.save_slots());
                    }
                    self.retained.invalidate();
                    MenuView::SaveSlots {
                        mode: SaveSlotMode::Save,
                    }
                } else if confirmed {
                    if state.cursor % 2 == 1 {
                        state.cursor = 0;
                        self.retained.invalidate();
                        if self.save_to_slot(slot) {
                            state.save_slots_cache = None;
                            MenuView::Note {
                                text: l.saved.to_string(),
                                back: NoteBack::Root,
                            }
                        } else {
                            state.save_slots_cache = Some(self.save_slots());
                            self.play_sfx_cue("cancel");
                            MenuView::Note {
                                text: l.save_failed.to_string(),
                                back: NoteBack::SaveSlots(SaveSlotMode::Save),
                            }
                        }
                    } else {
                        state.cursor = slot % crate::save::SAVE_SLOTS;
                        if state.save_slots_cache.is_none() {
                            state.save_slots_cache = Some(self.save_slots());
                        }
                        self.retained.invalidate();
                        MenuView::SaveSlots {
                            mode: SaveSlotMode::Save,
                        }
                    }
                } else {
                    MenuView::ConfirmOverwriteSave { slot }
                }
            }
            MenuView::Note { text, back } => {
                if confirmed || cancelled {
                    state.cursor = 0;
                    match back {
                        NoteBack::Root => {
                            state.save_slots_cache = None;
                            MenuView::Root
                        }
                        NoteBack::Bag => MenuView::Bag,
                        NoteBack::SaveSlots(mode) => {
                            state.cursor = self.active_save_slot % crate::save::SAVE_SLOTS;
                            if state.save_slots_cache.is_none() {
                                state.save_slots_cache = Some(self.save_slots());
                            }
                            MenuView::SaveSlots { mode }
                        }
                    }
                } else {
                    MenuView::Note { text, back }
                }
            }
        };
        self.mode = Mode::Menu(state);
    }

    /// The root-entry pick: `None` = Close.
    fn pick_root(&mut self, cursor: usize) -> Option<MenuView> {
        match cursor {
            0 => Some(MenuView::Party),
            1 => {
                self.ensure_inventory();
                Some(MenuView::Bag)
            }
            // Externally managed hosts (WASM web, mobile, mini-game shells)
            // store one save themselves and have no disk slots, so never
            // present a 3-slot picker that cannot write or load.
            2 if self.external_saves => Some(MenuView::Note {
                text: if self.lang == "zh" {
                    "存档由播放器管理。"
                } else {
                    "The player manages your save."
                }
                .to_string(),
                back: NoteBack::Root,
            }),
            2 => Some(MenuView::SaveSlots {
                mode: SaveSlotMode::Save,
            }),
            _ => None,
        }
    }

    /// Apply a bag item to a party member: HP heal, MP restore, revive, or
    /// status cure; decrement count when at least one effect applies.
    fn use_bag_item(&mut self, item: &str, member: &MemberInfo) -> MenuView {
        let l = labels(&self.lang);
        let info = item_info(&self.project, item);
        if info.is_equippable() {
            if self.equip_item(&member.id, item) {
                let text = if self.lang == "zh" {
                    format!("{} 装备了 {}！", member.name, info.name)
                } else {
                    format!("{} equipped {}!", member.name, info.name)
                };
                return MenuView::Note {
                    text,
                    back: NoteBack::Bag,
                };
            }
            return MenuView::Note {
                text: l.no_effect.to_string(),
                back: NoteBack::Bag,
            };
        }
        if !info.can_apply_to(member) {
            return MenuView::Note {
                text: l.no_effect.to_string(),
                back: NoteBack::Bag,
            };
        }

        let mut notes = Vec::new();
        if info.revive {
            let target_hp = if info.revive_hp > 0 {
                info.revive_hp.min(member.max_hp)
            } else {
                (member.max_hp / 2).max(1)
            };
            if let Some(party) = &mut self.party_state {
                if let Some(p) = party.iter_mut().find(|p| p.id == member.id) {
                    p.hp = target_hp;
                    p.status = None;
                }
            }
            notes.push(revived_line(&self.lang, &member.name, target_hp));
        } else {
            if info.heal > 0 && member.hp < member.max_hp {
                let healed = info.heal.min(member.max_hp - member.hp);
                if let Some(party) = &mut self.party_state {
                    if let Some(p) = party.iter_mut().find(|p| p.id == member.id) {
                        p.hp += healed;
                    }
                }
                notes.push(recovered_line(&self.lang, &member.name, healed));
            }
            if info.heal_mp > 0 && member.mp < member.max_mp {
                let healed_mp = info.heal_mp.min(member.max_mp - member.mp);
                if let Some(party) = &mut self.party_state {
                    if let Some(p) = party.iter_mut().find(|p| p.id == member.id) {
                        p.mp += healed_mp;
                    }
                }
                notes.push(recovered_mp_line(&self.lang, &member.name, healed_mp));
            }
            if let Some(cure) = &info.cure_status {
                if cure.matches(member.status.as_deref()) {
                    let cured_status = member.status.clone().unwrap_or_default();
                    if let Some(party) = &mut self.party_state {
                        if let Some(p) = party.iter_mut().find(|p| p.id == member.id) {
                            p.status = None;
                        }
                    }
                    notes.push(cured_line(&self.lang, &member.name, &cured_status));
                }
            }
        }

        self.ensure_inventory();
        if let Some(inv) = &mut self.inventory {
            let count = inv.entry(item.to_string()).or_insert(0);
            *count = count.saturating_sub(1);
        }
        MenuView::Note {
            text: notes.join(" "),
            back: NoteBack::Bag,
        }
    }

    /// The rows the menu currently displays (see [`RunnerGame::menu_lines`]).
    pub(crate) fn menu_lines_for(&self, state: &MenuState) -> Vec<String> {
        let l = labels(&self.lang);
        match &state.view {
            MenuView::Root => [
                l.party.to_string(),
                l.bag.to_string(),
                l.save.to_string(),
                l.close.to_string(),
            ]
            .to_vec(),
            MenuView::Party => state
                .party_cache
                .as_ref()
                .map_or_else(|| self.party_detail_lines(), |c| c.lines.clone()),
            MenuView::Bag => {
                let entries = self.bag_entries();
                if entries.is_empty() {
                    return vec![l.empty.to_string()];
                }
                entries
                    .iter()
                    .map(|id| {
                        let count = self
                            .inventory
                            .as_ref()
                            .and_then(|inv| inv.get(id))
                            .copied()
                            .unwrap_or(0);
                        format!("{} ×{count}", item_info(&self.project, id).name)
                    })
                    .collect()
            }
            MenuView::BagTarget { item } => {
                let members = party_info_with_roster(
                    &self.project,
                    self.party_state.as_deref(),
                    self.active_party_roster(),
                );
                if members.is_empty() {
                    return vec![l.no_party.to_string()];
                }
                let info = item_info(&self.project, item);
                if info.is_equippable() {
                    let b = &info.equip_bonuses;
                    let slot = info.equip_slot.as_deref().unwrap_or("");
                    return members
                        .iter()
                        .map(|m| {
                            let cur = m
                                .equipment
                                .get(slot)
                                .map(|prev_id| item_info(&self.project, prev_id).equip_bonuses)
                                .unwrap_or_default();
                            let d_atk = b.attack - cur.attack;
                            let d_def = b.defense - cur.defense;
                            let d_spd = b.speed - cur.speed;
                            let d_hp = b.hp - cur.hp;
                            let d_mp = b.mp - cur.mp;
                            let mut diff = Vec::new();
                            if d_atk != 0 {
                                diff.push(format!("ATK{d_atk:+}"));
                            }
                            if d_def != 0 {
                                diff.push(format!("DEF{d_def:+}"));
                            }
                            if d_spd != 0 {
                                diff.push(format!("SPD{d_spd:+}"));
                            }
                            if d_hp != 0 {
                                diff.push(format!("HP{d_hp:+}"));
                            }
                            if d_mp != 0 {
                                diff.push(format!("MP{d_mp:+}"));
                            }
                            if diff.is_empty() && m.equipment.contains_key(slot) {
                                format!("{} (=)", m.name)
                            } else if diff.is_empty() {
                                m.name.clone()
                            } else {
                                format!("{} {}", m.name, diff.join(" "))
                            }
                        })
                        .collect();
                }
                members
                    .iter()
                    .map(|m| {
                        let mut row = format!("{} HP {}/{}", m.name, m.hp, m.max_hp);
                        if info.heal_mp > 0 {
                            row.push_str(&format!(" MP {}/{}", m.mp, m.max_mp));
                        }
                        if let Some(status) = &m.status {
                            row.push_str(&format!(" ({status})"));
                        }
                        if !info.can_apply_to(m) {
                            format!("× {row}")
                        } else {
                            row
                        }
                    })
                    .collect()
            }
            MenuView::Equip { member_idx } => {
                let members = party_info_with_roster(
                    &self.project,
                    self.party_state.as_deref(),
                    self.active_party_roster(),
                );
                let Some(m) = members.get(*member_idx % members.len().max(1)) else {
                    return vec![l.no_party.to_string()];
                };
                self.equip_slots()
                    .into_iter()
                    .map(|slot| {
                        let equipped = m
                            .equipment
                            .get(&slot)
                            .map(|id| item_info(&self.project, id).name)
                            .unwrap_or_else(|| l.empty.to_string());
                        format!("{slot}: {equipped}")
                    })
                    .collect()
            }
            MenuView::SaveSlots { .. } => {
                let owned;
                let slots: &[crate::save::SaveSlotMeta] = match &state.save_slots_cache {
                    Some(cached) => cached.as_slice(),
                    None => {
                        owned = self.save_slots();
                        owned.as_slice()
                    }
                };
                slots
                    .iter()
                    .map(|meta| {
                        let n = meta.slot + 1;
                        if !meta.occupied {
                            return if meta.file_exists {
                                format!("{n}: {}", l.incompatible_save)
                            } else {
                                format!("{n}: {}", l.empty)
                            };
                        }
                        let map = meta.map.as_deref().unwrap_or("-");
                        let time = crate::save::format_play_time(meta.play_time_secs);
                        match meta.lead_level {
                            Some(lv) => format!("{n}: {map} Lv{lv} {time}"),
                            None => format!("{n}: {map} {time}"),
                        }
                    })
                    .collect()
            }
            MenuView::ConfirmOverwriteSave { slot } => {
                let n = slot + 1;
                if self.lang == "zh" {
                    vec!["取消".to_string(), format!("覆盖槽位 {n}")]
                } else {
                    vec!["Cancel".to_string(), format!("Overwrite Slot {n}")]
                }
            }
            MenuView::Note { text, .. } => vec![text.clone()],
        }
    }

    pub(super) fn panel_prompt(&self) -> String {
        let l = labels(&self.lang);
        match &self.mode {
            Mode::Menu(s) => match &s.view {
                MenuView::Note { text, .. } => text.clone(),
                MenuView::Bag => self.money_label(),
                MenuView::BagTarget { .. } => format!("{} · {}", self.money_label(), l.use_on_whom),
                MenuView::Party => l.party.to_owned(),
                MenuView::SaveSlots {
                    mode: SaveSlotMode::Save,
                } => l.save_slot_prompt.into(),
                MenuView::SaveSlots { .. } => l.load_slot_prompt.into(),
                MenuView::ConfirmOverwriteSave { .. } => l.overwrite_prompt.into(),
                MenuView::Equip { member_idx } => party_info_with_roster(
                    &self.project,
                    self.party_state.as_deref(),
                    self.active_party_roster(),
                )
                .get(*member_idx)
                .map(|p| p.name.clone())
                .unwrap_or_default(),
                MenuView::Root => String::new(),
            },
            Mode::Shop(s) => s.note.clone().unwrap_or_else(|| {
                let prompt = if matches!(s.view, ShopView::Sell) {
                    l.sell_prompt
                } else {
                    l.buy_prompt
                };
                format!("{} · {}", self.money_label(), prompt)
            }),
            _ => String::new(),
        }
    }

    fn money_label(&self) -> String {
        format!(
            "{}: {} {}",
            labels(&self.lang).money,
            self.money,
            self.currency()
        )
    }

    fn draw_money(&self, fb: &mut FrameBuffer) {
        let label = self.money_label();
        if self.touch_ui {
            super::touch::draw_header(fb, &label);
        } else {
            text(fb, &label, 16, 12, self.project.ui_theme().panel_ink);
        }
    }

    fn menu_gui_context(&self, state: &MenuState) -> DataContext {
        let l = labels(&self.lang);
        let mut ctx = self.ui_context(&serde_json::Map::new());
        let detail_or_menu_rows = self.menu_lines_for(state);
        ctx.set("scroll", DataValue::Int(state.scroll as i64));
        ctx.set("detail_scroll", DataValue::Int(state.scroll as i64));
        ctx.set("money_label", DataValue::Str(self.money_label()));
        ctx.set("currency", DataValue::Str(self.currency().to_string()));
        ctx.set(
            "map_name",
            DataValue::Str(self.current_map_id().unwrap_or("").to_string()),
        );

        let (view_name, header, prompt, cursor_idx) = match &state.view {
            MenuView::Root => ("root", "", "", state.cursor),
            MenuView::Party => ("party", l.party, "", state.party_member),
            MenuView::Bag => ("bag", l.bag, "", state.cursor),
            MenuView::BagTarget { .. } => ("bag_target", l.bag, l.use_on_whom, state.cursor),
            MenuView::Equip { .. } => ("equip", l.party, "", state.cursor),
            MenuView::SaveSlots {
                mode: SaveSlotMode::Save,
            } => ("save_slots", l.save, l.save_slot_prompt, state.cursor),
            MenuView::SaveSlots {
                mode: SaveSlotMode::Load,
            } => ("save_slots", l.load, l.load_slot_prompt, state.cursor),
            MenuView::ConfirmOverwriteSave { .. } => (
                "confirm_overwrite",
                l.save,
                l.overwrite_prompt,
                state.cursor,
            ),
            MenuView::Note { text, .. } => ("note", "", text.as_str(), 0),
        };
        ctx.set("view", DataValue::Str(view_name.to_string()));
        ctx.set("header", DataValue::Str(header.to_string()));
        ctx.set("prompt", DataValue::Str(prompt.to_string()));
        ctx.set("text", DataValue::Str(prompt.to_string()));
        ctx.set("has_prompt", DataValue::Bool(!prompt.is_empty()));
        ctx.set("cursor", DataValue::Int(cursor_idx as i64));

        if matches!(state.view, MenuView::Bag) {
            let entries = self.bag_entries();
            let bag_table: Vec<DataValue> = entries
                .iter()
                .map(|id| {
                    let count = self
                        .inventory
                        .as_ref()
                        .and_then(|inv| inv.get(id))
                        .copied()
                        .unwrap_or(0);
                    DataValue::List(vec![
                        DataValue::Str(item_info(&self.project, id).name),
                        DataValue::Str(format!("×{count}")),
                    ])
                })
                .collect();
            ctx.set("bag_table", DataValue::List(bag_table));
        }

        if matches!(
            state.view,
            MenuView::Party | MenuView::BagTarget { .. } | MenuView::Equip { .. }
        ) {
            let members = party_info_with_roster(
                &self.project,
                self.party_state.as_deref(),
                self.active_party_roster(),
            );
            ctx.set("party_count", DataValue::Int(members.len() as i64));
            let member_rows: Vec<DataValue> = members
                .iter()
                .map(|m| {
                    DataValue::List(vec![
                        DataValue::Str(m.name.clone()),
                        DataValue::Str(format!("Lv{}", m.level)),
                        DataValue::Str(format!("HP {}/{}", m.hp, m.max_hp)),
                        DataValue::Str(format!("MP {}/{}", m.mp, m.max_mp)),
                        DataValue::Str(m.status.clone().unwrap_or_default()),
                    ])
                })
                .collect();
            ctx.set("members", DataValue::List(member_rows));

            let party_summary: Vec<DataValue> = if members.is_empty() {
                vec![DataValue::Str(l.no_party.to_string())]
            } else {
                members
                    .iter()
                    .map(|m| {
                        let mut s = match m.exp_to_next {
                            Some(_) => format!(
                                "{} Lv{} HP {}/{} MP {}/{}",
                                m.name, m.level, m.hp, m.max_hp, m.mp, m.max_mp
                            ),
                            None => {
                                format!(
                                    "{} HP {}/{} MP {}/{}",
                                    m.name, m.hp, m.max_hp, m.mp, m.max_mp
                                )
                            }
                        };
                        if let Some(st) = &m.status {
                            s.push_str(&format!(" ({st})"));
                        }
                        DataValue::Str(s)
                    })
                    .collect()
            };
            ctx.set("party_rows", DataValue::List(party_summary.clone()));
            let sel_idx = match state.view {
                MenuView::Equip { member_idx } => member_idx,
                MenuView::BagTarget { .. } => state.cursor,
                _ => state.party_member,
            }
            .min(members.len().saturating_sub(1));

            let all_detail_vals: Vec<DataValue> = detail_or_menu_rows
                .iter()
                .cloned()
                .map(DataValue::Str)
                .collect();
            ctx.set("all_detail_lines", DataValue::List(all_detail_vals.clone()));

            // In `MenuView::Party`, `{cursor}` is `state.party_member` (one index per
            // party member), so `{items}` / `{rows}` bind 1-row-per-member summaries
            // aligned 1:1 with `{cursor}` while `{detail_lines}` slices the selected
            // member's wrapped stat/equipment/skills breakdown.
            if matches!(state.view, MenuView::Party) {
                let selected_detail_vals: Vec<DataValue> = state
                    .party_cache
                    .as_ref()
                    .cloned()
                    .unwrap_or_else(|| self.build_party_detail_layout())
                    .member_spans
                    .get(sel_idx)
                    .and_then(|&(start, end)| detail_or_menu_rows.get(start..end))
                    .map(|slice| slice.iter().cloned().map(DataValue::Str).collect())
                    .unwrap_or_else(|| all_detail_vals.clone());
                ctx.set("detail_lines", DataValue::List(selected_detail_vals));
                ctx.set("items", DataValue::List(party_summary.clone()));
                ctx.set("rows", DataValue::List(party_summary));
            } else {
                ctx.set("detail_lines", DataValue::List(all_detail_vals.clone()));
                ctx.set("items", DataValue::List(all_detail_vals.clone()));
                ctx.set("rows", DataValue::List(all_detail_vals));
            }

            if let Some(sel) = members.get(sel_idx) {
                ctx.set("selected_name", DataValue::Str(sel.name.clone()));
                ctx.set("selected_level", DataValue::Int(i64::from(sel.level)));
                ctx.set("selected_hp", DataValue::Int(i64::from(sel.hp)));
                ctx.set("selected_max_hp", DataValue::Int(i64::from(sel.max_hp)));
                ctx.set("selected_mp", DataValue::Int(i64::from(sel.mp)));
                ctx.set("selected_max_mp", DataValue::Int(i64::from(sel.max_mp)));
                ctx.set("selected_attack", DataValue::Int(i64::from(sel.attack)));
                ctx.set("selected_defense", DataValue::Int(i64::from(sel.defense)));
                ctx.set("selected_speed", DataValue::Int(i64::from(sel.speed)));
                ctx.set(
                    "selected_status",
                    DataValue::Str(sel.status.clone().unwrap_or_default()),
                );
            }
        } else {
            let row_vals: Vec<DataValue> = detail_or_menu_rows
                .into_iter()
                .map(DataValue::Str)
                .collect();
            ctx.set("items", DataValue::List(row_vals.clone()));
            ctx.set("rows", DataValue::List(row_vals));
        }
        ctx
    }

    /// Draw the Start menu over the frozen overworld.
    pub(crate) fn draw_menu(
        &self,
        fb: &mut FrameBuffer,
        state: &MenuState,
        retain: bool,
    ) -> Option<ListCursor> {
        let l = labels(&self.lang);
        let theme = self.project.ui_theme();
        if !self.touch_ui {
            let slot = match &state.view {
                MenuView::Root
                | MenuView::SaveSlots { .. }
                | MenuView::ConfirmOverwriteSave { .. } => Some(SystemScreenSlot::PauseMenu),
                MenuView::Bag => Some(SystemScreenSlot::BagMenu),
                MenuView::Party | MenuView::BagTarget { .. } | MenuView::Equip { .. } => {
                    Some(SystemScreenSlot::PartyMenu)
                }
                MenuView::Note { .. } => None,
            };
            if let Some(cached) = slot.and_then(|s| self.project.system_ui().system_screen(s)) {
                let ctx = self.menu_gui_context(state);
                if self.render_cached_gui(fb, cached, &ctx) {
                    return None;
                }
            }
        }

        match &state.view {
            MenuView::Root
            | MenuView::Bag
            | MenuView::BagTarget { .. }
            | MenuView::Equip { .. }
            | MenuView::SaveSlots { .. }
            | MenuView::ConfirmOverwriteSave { .. } => {
                let prompt = match state.view {
                    MenuView::Bag | MenuView::BagTarget { .. } => {
                        self.draw_money(fb);
                        matches!(state.view, MenuView::BagTarget { .. }).then_some(l.use_on_whom)
                    }
                    MenuView::SaveSlots { mode } => {
                        let (header, prompt) = match mode {
                            SaveSlotMode::Save => (l.save, l.save_slot_prompt),
                            SaveSlotMode::Load => (l.load, l.load_slot_prompt),
                        };
                        if self.touch_ui {
                            super::touch::draw_header(fb, header);
                        } else {
                            text(fb, header, 16, 12, theme.panel_ink);
                        }
                        (!self.touch_ui).then_some(prompt)
                    }
                    MenuView::ConfirmOverwriteSave { .. } => {
                        if self.touch_ui {
                            super::touch::draw_header(fb, l.overwrite_prompt);
                        } else {
                            text(fb, l.save, 16, 12, theme.panel_ink);
                        }
                        (!self.touch_ui).then_some(l.overwrite_prompt)
                    }
                    MenuView::Equip { member_idx } if self.touch_ui => {
                        let members = party_info_with_roster(
                            &self.project,
                            self.party_state.as_deref(),
                            self.active_party_roster(),
                        );
                        if let Some(member) = members.get(member_idx) {
                            super::touch::draw_header(fb, &member.name);
                        }
                        None
                    }
                    _ => None,
                };
                if let Some(prompt) = prompt {
                    self.draw_prompt(fb, prompt);
                }
                if self.touch_ui {
                    return None;
                }
                let rows = self.menu_lines_for(state);
                let position = if prompt.is_some() {
                    Placement::CornerWithPrompt
                } else {
                    Placement::Corner
                };
                return draw_list_themed(fb, &rows, state.cursor, position, retain, theme);
            }
            MenuView::Party => {
                if self.touch_ui {
                    super::touch::draw_header(fb, l.party);
                    return None;
                }
                let panel_w = fb.width.saturating_sub(16).max(64);
                let panel_h = fb.height.saturating_sub(16).max(48);
                draw_panel_themed(fb, 8, 8, panel_w, panel_h, theme);
                let owned;
                let layout = match &state.party_cache {
                    Some(cached) if cached.width == fb.width => cached,
                    _ => {
                        owned = self.build_party_detail_layout_for_width(fb.width);
                        &owned
                    }
                };
                let all_lines = &layout.lines;
                let sel_span = if layout.member_spans.is_empty() {
                    None
                } else {
                    layout
                        .member_spans
                        .get(state.party_member.min(layout.member_spans.len() - 1))
                        .copied()
                };
                let max_rows = ((panel_h.saturating_sub(24)) / 14).max(1) as usize;
                let scroll = state.scroll.min(all_lines.len().saturating_sub(max_rows));
                let sel_detail_col = if theme.is_custom {
                    theme.panel_ink
                } else {
                    Rgba::rgb(0xF8, 0xF8, 0xF8)
                };
                let unsel_hdr_col = if theme.is_custom {
                    theme.panel_ink
                } else {
                    Rgba::rgb(0xE0, 0xE6, 0xEC)
                };
                for (i, line) in all_lines.iter().skip(scroll).take(max_rows).enumerate() {
                    let line_idx = scroll + i;
                    let y = 20 + i as u32 * 14;
                    let is_header = layout.member_spans.iter().any(|&(s, _)| s == line_idx);
                    let in_selected = sel_span.is_some_and(|(s, e)| line_idx >= s && line_idx < e);
                    let scrolled_selected_top =
                        i == 0 && in_selected && sel_span.is_some_and(|(s, _)| s < scroll);
                    if (in_selected && is_header) || scrolled_selected_top {
                        dotzuki_renderer::embedded_font::draw_char(
                            '▶',
                            11,
                            y,
                            theme.panel_accent,
                            fb,
                        );
                    }
                    let color = if in_selected && is_header {
                        theme.panel_accent
                    } else if in_selected {
                        sel_detail_col
                    } else if is_header {
                        unsel_hdr_col
                    } else {
                        theme.panel_muted
                    };
                    let x = if is_header { 22 } else { 26 };
                    text(fb, line, x, y, color);
                }
                if scroll > 0 {
                    text(fb, "▲", panel_w.saturating_sub(6), 14, theme.panel_accent);
                }
                if scroll + max_rows < all_lines.len() {
                    text(
                        fb,
                        "▼",
                        panel_w.saturating_sub(6),
                        panel_h.saturating_sub(8),
                        theme.panel_accent,
                    );
                }
            }
            MenuView::Note { text, .. } => self.draw_textbox_with_portrait(fb, text, None),
        }
        None
    }

    pub(crate) fn party_panel_max_rows(&self) -> usize {
        let panel_h = self.screen_h.saturating_sub(16).max(48);
        ((panel_h.saturating_sub(24)) / 14).max(1) as usize
    }

    /// Currently visible slice of lines in `MenuView::Party` (accounting for
    /// `scroll` and viewport height `party_panel_max_rows`), or all menu lines
    /// in other `MenuView` states.
    pub fn visible_menu_lines(&self) -> Option<Vec<String>> {
        let Mode::Menu(state) = &self.mode else {
            return None;
        };
        if matches!(state.view, MenuView::Party) {
            let all = self.menu_lines_for(state);
            let max_rows = self.party_panel_max_rows();
            let scroll = state.scroll.min(all.len().saturating_sub(max_rows));
            return Some(all.into_iter().skip(scroll).take(max_rows).collect());
        }
        Some(self.menu_lines_for(state))
    }

    pub(crate) fn party_detail_lines(&self) -> Vec<String> {
        self.build_party_detail_layout().lines
    }

    pub(crate) fn build_party_detail_layout(&self) -> PartyDetailLayout {
        self.build_party_detail_layout_for_width(self.screen_w)
    }

    pub(crate) fn build_party_detail_layout_for_width(&self, screen_w: u32) -> PartyDetailLayout {
        let l = labels(&self.lang);
        let panel_w = screen_w.saturating_sub(16).max(64);
        // Panel outer range is `[8, 8 + panel_w)`, with scroll indicators drawn
        // at `x = panel_w - 6`. Keep wrapped glyphs clear of both the right
        // border and scroll arrows on compact `128×96` viewports as well as `320×240`.
        let right_edge = panel_w.saturating_sub(4);
        let header_budget_px = right_edge.saturating_sub(22).max(20) as usize;
        let detail_budget_px = right_edge.saturating_sub(26).max(20) as usize;

        let members = party_info_with_roster(
            &self.project,
            self.party_state.as_deref(),
            self.active_party_roster(),
        );
        if members.is_empty() {
            let mut empty_lines = Vec::new();
            push_wrapped_party_row(
                &mut empty_lines,
                l.no_party,
                header_budget_px,
                detail_budget_px,
            );
            return PartyDetailLayout {
                width: screen_w,
                lines: empty_lines,
                member_spans: Vec::new(),
            };
        }
        let mut lines = Vec::new();
        let mut member_spans = Vec::with_capacity(members.len());
        for m in members {
            let start = lines.len();
            let mut row = match m.exp_to_next {
                Some(_) => format!(
                    "{} Lv {} HP {}/{} MP {}/{}",
                    m.name, m.level, m.hp, m.max_hp, m.mp, m.max_mp
                ),
                None => format!(
                    "{} HP {}/{} MP {}/{}",
                    m.name, m.hp, m.max_hp, m.mp, m.max_mp
                ),
            };
            if let Some(status) = &m.status {
                row.push_str(&format!(" ({status})"));
            }
            push_wrapped_party_row(&mut lines, &row, header_budget_px, detail_budget_px);

            let mut stats = format!("ATK {} DEF {} SPD {}", m.attack, m.defense, m.speed);
            if let Some(element) = &m.element {
                stats.push_str(&format!(" {element}"));
            }
            push_wrapped_party_row(&mut lines, &stats, detail_budget_px, detail_budget_px);

            if let Some(need) = m.exp_to_next {
                push_wrapped_party_row(
                    &mut lines,
                    &format!("EXP {}/{need}", m.exp),
                    detail_budget_px,
                    detail_budget_px,
                );
            }
            if !m.equipment.is_empty() {
                let mut slots: Vec<&String> = m.equipment.keys().collect();
                slots.sort();
                let eq_names: Vec<String> = slots
                    .into_iter()
                    .filter_map(|s| {
                        m.equipment
                            .get(s)
                            .map(|id| item_info(&self.project, id).name)
                    })
                    .collect();
                push_wrapped_party_row(
                    &mut lines,
                    &format!("EQ: {}", eq_names.join(", ")),
                    detail_budget_px,
                    detail_budget_px,
                );
            }
            push_wrapped_party_row(
                &mut lines,
                &format!("{}: {}", l.skills, m.skills.join(", ")),
                detail_budget_px,
                detail_budget_px,
            );
            member_spans.push((start, lines.len()));
        }
        PartyDetailLayout {
            width: screen_w,
            lines,
            member_spans,
        }
    }
}

fn push_wrapped_party_row(
    out: &mut Vec<String>,
    raw: &str,
    first_budget_px: usize,
    cont_budget_px: usize,
) {
    use dotzuki_renderer::embedded_font::{char_advance, measure_text};
    if (measure_text(raw) as usize) <= first_budget_px {
        out.push(raw.to_string());
        return;
    }
    let mut cur = String::new();
    let mut cur_w = 0usize;
    let mut is_first = true;
    let flush =
        |cur: &mut String, cur_w: &mut usize, is_first: &mut bool, out: &mut Vec<String>| {
            let trimmed = cur.trim_end();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
                *is_first = false;
            }
            cur.clear();
            *cur_w = 0;
        };

    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        let budget = if is_first {
            first_budget_px
        } else {
            cont_budget_px
        };
        if ch == ' ' {
            if !cur.is_empty() {
                let sp_w = char_advance(' ') as usize;
                if cur_w + sp_w <= budget {
                    cur.push(' ');
                    cur_w += sp_w;
                } else {
                    flush(&mut cur, &mut cur_w, &mut is_first, out);
                }
            }
            continue;
        }
        let ch_w = char_advance(ch) as usize;
        if ch_w > 6 {
            if !cur.is_empty() && cur_w + ch_w > budget {
                flush(&mut cur, &mut cur_w, &mut is_first, out);
            }
            cur.push(ch);
            cur_w += ch_w;
            continue;
        }
        let mut word = String::new();
        word.push(ch);
        let mut word_w = ch_w;
        while let Some(&next_ch) = chars.peek() {
            if next_ch == ' ' || (char_advance(next_ch) as usize) > 6 {
                break;
            }
            chars.next();
            word.push(next_ch);
            word_w += char_advance(next_ch) as usize;
        }

        let active_budget = if is_first {
            first_budget_px
        } else {
            cont_budget_px
        };
        if !cur.is_empty() && cur_w + word_w <= active_budget {
            cur.push_str(&word);
            cur_w += word_w;
        } else {
            if !cur.is_empty() {
                flush(&mut cur, &mut cur_w, &mut is_first, out);
            }
            let line_budget = if is_first {
                first_budget_px
            } else {
                cont_budget_px
            };
            if word_w <= line_budget {
                cur.push_str(&word);
                cur_w = word_w;
            } else {
                for wch in word.chars() {
                    let ww = char_advance(wch) as usize;
                    let b = if is_first {
                        first_budget_px
                    } else {
                        cont_budget_px
                    };
                    if !cur.is_empty() && cur_w + ww > b {
                        flush(&mut cur, &mut cur_w, &mut is_first, out);
                    }
                    cur.push(wch);
                    cur_w += ww;
                }
            }
        }
    }
    if !cur.trim_end().is_empty() {
        out.push(cur.trim_end().to_string());
    } else if out.is_empty() {
        out.push(String::new());
    }
}

// ── RunnerGame: the shop ──────────────────────────────────────────────────────

impl RunnerGame {
    /// One frame of the shop: the root offers Buy / Sell / Exit (B on a
    /// list returns to the root; B/Exit on the root exits and resumes the
    /// suspended scene with `Void`). A buys on the shelf (unaffordable
    /// entries rejected) and sells one on the Sell list.
    pub(crate) fn update_shop(&mut self, mut state: ShopState, input: &InputState) {
        if state.note.is_some() {
            if input.is_just_pressed(GbButton::A) || input.is_just_pressed(GbButton::B) {
                state.note = None;
            }
            self.mode = Mode::Shop(Box::new(state));
            return;
        }
        let cancelled = input.is_just_pressed(GbButton::B);
        let confirmed = input.is_just_pressed(GbButton::A);
        match state.view {
            ShopView::Root => {
                move_cursor(input, &mut state.cursor, 3);
                if cancelled || (confirmed && state.cursor % 3 == 2) {
                    // B or Exit: close the shop, resume the scene.
                    let mut engine = state.engine;
                    let cmd = self.signal(&mut engine, CommandResult::Void);
                    self.pump(engine, cmd, false);
                    return;
                }
                if confirmed {
                    match state.cursor % 3 {
                        0 => state.view = ShopView::Buy,
                        _ => {
                            self.ensure_inventory();
                            state.view = ShopView::Sell;
                        }
                    }
                    state.cursor = 0;
                }
            }
            ShopView::Buy => {
                if cancelled {
                    state.view = ShopView::Root;
                    state.cursor = 0;
                } else if !state.items.is_empty() {
                    move_cursor(input, &mut state.cursor, state.items.len());
                    if confirmed {
                        let item = state.items[state.cursor % state.items.len()].clone();
                        if self.money >= item.price {
                            self.money -= item.price;
                            self.ensure_inventory();
                            if let Some(inv) = &mut self.inventory {
                                *inv.entry(item.id.clone()).or_insert(0) += 1;
                            }
                            state.note = Some(bought_line(&self.lang, &item.name));
                        } else {
                            state.note = Some(labels(&self.lang).no_money.to_string());
                        }
                    }
                }
            }
            ShopView::Sell => {
                if cancelled {
                    state.view = ShopView::Root;
                    state.cursor = 0;
                } else {
                    let entries = self.sell_entries();
                    if !entries.is_empty() {
                        move_cursor(input, &mut state.cursor, entries.len());
                        if confirmed {
                            let entry = entries[state.cursor % entries.len()].clone();
                            self.money = self.money.saturating_add(entry.price);
                            if let Some(inv) = &mut self.inventory {
                                let count = inv.entry(entry.id.clone()).or_insert(0);
                                *count = count.saturating_sub(1);
                                if *count == 0 {
                                    inv.remove(&entry.id);
                                }
                            }
                            state.note = Some(sold_line(&self.lang, &entry.name));
                        }
                    }
                }
            }
        }
        self.mode = Mode::Shop(Box::new(state));
    }

    /// The Sell list: the inventory entries with a positive count (sorted by
    /// item id), each at `floor(price / 2)` — items priced 0 sell for 0.
    fn sell_entries(&self) -> Vec<SellEntry> {
        self.bag_entries()
            .into_iter()
            .map(|id| {
                let info = item_info(&self.project, &id);
                let count = self
                    .inventory
                    .as_ref()
                    .and_then(|inv| inv.get(&id))
                    .copied()
                    .unwrap_or(0);
                SellEntry {
                    id,
                    name: info.name,
                    price: info.price / 2,
                    count,
                }
            })
            .collect()
    }

    /// The rows the shop displays (see [`RunnerGame::shop_lines`]).
    pub(crate) fn shop_lines_for(&self, state: &ShopState) -> Vec<String> {
        let mut rows = self.shop_rows(state);
        if let Some(note) = &state.note {
            rows.push(note.clone());
        }
        rows
    }

    /// The rows of the current view only (no note): the root entries, the
    /// shelf ("Potion 20 G", unaffordable prefixed ×), or the Sell list
    /// ("Potion ×3 10 G").
    pub(super) fn shop_rows(&self, state: &ShopState) -> Vec<String> {
        let l = labels(&self.lang);
        match state.view {
            ShopView::Root => [l.buy.to_string(), l.sell.to_string(), l.exit.to_string()].to_vec(),
            ShopView::Buy => {
                if state.items.is_empty() {
                    return vec![l.nothing_for_sale.to_string()];
                }
                let currency = self.currency();
                state
                    .items
                    .iter()
                    .map(|item| {
                        let row = format!("{} {} {}", item.name, item.price, currency);
                        if item.price > self.money {
                            format!("× {row}")
                        } else {
                            row
                        }
                    })
                    .collect()
            }
            ShopView::Sell => {
                let entries = self.sell_entries();
                if entries.is_empty() {
                    return vec![l.nothing_to_sell.to_string()];
                }
                let currency = self.currency();
                entries
                    .iter()
                    .map(|entry| {
                        format!(
                            "{} ×{} {} {}",
                            entry.name, entry.count, entry.price, currency
                        )
                    })
                    .collect()
            }
        }
    }

    /// Draw the shop over the frozen overworld: money header, the current
    /// view's list, prompt/note textbox.
    pub(crate) fn draw_shop(
        &self,
        fb: &mut FrameBuffer,
        state: &ShopState,
        retain: bool,
    ) -> Option<ListCursor> {
        let l = labels(&self.lang);
        if !self.touch_ui {
            if let Some(cached) = self
                .project
                .system_ui()
                .system_screen(SystemScreenSlot::ShopMenu)
            {
                let mut ctx = self.ui_context(&serde_json::Map::new());
                let view_str = match state.view {
                    ShopView::Root => "root",
                    ShopView::Buy => "buy",
                    ShopView::Sell => "sell",
                };
                ctx.set("view", DataValue::Str(view_str.to_string()));
                ctx.set("mode", DataValue::Str(view_str.to_string()));
                ctx.set("cursor", DataValue::Int(state.cursor as i64));
                let rows = self.shop_rows(state);
                let row_vals: Vec<DataValue> = rows.into_iter().map(DataValue::Str).collect();
                ctx.set("items", DataValue::List(row_vals.clone()));
                ctx.set("rows", DataValue::List(row_vals));
                let prompt = state.note.clone().unwrap_or_else(|| match state.view {
                    ShopView::Sell => l.sell_prompt.to_string(),
                    _ => l.buy_prompt.to_string(),
                });
                ctx.set("prompt", DataValue::Str(prompt.clone()));
                ctx.set("text", DataValue::Str(prompt));
                ctx.set(
                    "note",
                    DataValue::Str(state.note.clone().unwrap_or_default()),
                );
                ctx.set("has_note", DataValue::Bool(state.note.is_some()));
                ctx.set("money_label", DataValue::Str(self.money_label()));
                ctx.set("currency", DataValue::Str(self.currency().to_string()));
                if self.render_cached_gui(fb, cached, &ctx) {
                    return None;
                }
            }
        }
        self.draw_money(fb);
        match &state.note {
            Some(note) => self.draw_textbox_with_portrait(fb, note, None),
            None => match state.view {
                ShopView::Sell => self.draw_prompt(fb, l.sell_prompt),
                _ => self.draw_prompt(fb, l.buy_prompt),
            },
        }
        if self.touch_ui {
            return None;
        }
        let rows = self.shop_rows(state);
        draw_list_themed(
            fb,
            &rows,
            state.cursor,
            Placement::CornerWithPrompt,
            retain,
            self.project.ui_theme(),
        )
    }
}

/// One Sell-list entry: an inventory stack and its `floor(price / 2)` value.
#[derive(Debug, Clone)]
struct SellEntry {
    id: String,
    name: String,
    price: u32,
    count: u32,
}

// ── RunnerGame: the whiteout ──────────────────────────────────────────────────

impl RunnerGame {
    /// Open the whiteout: blackout, then the "<Name> collapsed…" line. The
    /// heal + respawn land when the message is dismissed ([`apply_whiteout`]).
    pub(crate) fn start_whiteout(&mut self) {
        let members = party_info_with_roster(
            &self.project,
            self.party_state.as_deref(),
            self.active_party_roster(),
        );
        let name = match members.first() {
            Some(first) => first.name.clone(),
            None if self.lang == "zh" => "你".to_string(),
            None => "You".to_string(),
        };
        self.mode = Mode::Whiteout(WhiteoutState {
            blackout: WHITEOUT_BLACKOUT_FRAMES,
            pages: paginate_for(&collapsed_line(&self.lang, &name), self.screen_w, false),
        });
    }

    /// One frame of the whiteout: count the blackout down, page the message
    /// on A/B, land the heal + respawn when it drains.
    pub(crate) fn update_whiteout(&mut self, mut state: WhiteoutState, input: &InputState) {
        if state.blackout > 0 {
            state.blackout -= 1;
            self.mode = Mode::Whiteout(state);
            return;
        }
        if input.is_just_pressed(GbButton::A) || input.is_just_pressed(GbButton::B) {
            state.pages.pop_front();
        }
        if state.pages.is_empty() {
            self.apply_whiteout();
        } else {
            self.mode = Mode::Whiteout(state);
        }
    }

    /// Land the whiteout: heal the whole party to full (status cleared) and
    /// return to the last heal point, falling back to the entry map's spawn.
    /// Map-less projects only heal.
    fn apply_whiteout(&mut self) {
        self.heal_party_to_full();
        let checkpoint = self.heal_point.as_ref().and_then(|point| {
            if !self.project.map_ids().contains(&point.map) {
                return None;
            }
            let map = self.project.load_map(&point.map).ok()?;
            let loc = &point.player;
            Some((map, (loc.x, loc.y), parse_facing(&loc.facing), loc.level))
        });
        if let Some((map, tile, facing, level)) = checkpoint {
            self.place_on_map(map, tile, facing, level);
        } else if let Ok(entry) = self.project.entry_map() {
            if let Ok(map) = self.project.load_map(&entry) {
                let spawn = find_spawn(&map);
                self.place_on_map(map, spawn, Direction::Down, 0);
            }
        }
        self.mode = if self.map.is_some() {
            Mode::Overworld
        } else {
            Mode::Idle
        };
        // A stable state again (the losing scene long finished): persist the
        // healed party/position when automatic saves are on.
        self.write_save();
        log::info!("whiteout: party healed");
    }

    /// Set every party member to full HP/MP from the records and clear
    /// status. With a `levels` block the pools heal to the GROWN maxima at
    /// the member's current level. The first battle starts an uninitialized party at full health.
    /// Heal every persisted party member to full HP/MP (including level growth
    /// and equipped-item stat bonuses) and clear non-volatile status.
    pub fn heal_party_to_full(&mut self) {
        let Some(battle) = self.project.manifest().battle.as_ref() else {
            return;
        };
        let Some(party_ref) = battle.party.as_ref() else {
            return;
        };
        let Some(dir) = self.project.table_dir_rel(&party_ref.table) else {
            return;
        };
        let stats = battle.stats.clone().unwrap_or_default();
        let resource = battle.resource.clone();
        let levels = battle.levels.clone();
        let Some(party) = &mut self.party_state else {
            return;
        };
        for member in party.iter_mut() {
            if let Ok(rec) = self.project.records.read(&dir, &member.id) {
                let grown = |raw: u32| match &levels {
                    Some(levels) => growth_stat(raw, member.level.max(1), levels.growth),
                    None => raw,
                };
                let mut eq_bonuses = EquipBonuses::default();
                if !member.equipment.is_empty() {
                    let mut keys: Vec<&String> = member.equipment.keys().collect();
                    keys.sort();
                    for k in keys {
                        if let Some(item_id) = member.equipment.get(k) {
                            let info = item_info(&self.project, item_id);
                            eq_bonuses.add(&info.equip_bonuses);
                        }
                    }
                }
                member.hp = apply_stat_bonus(
                    grown(get_num(&rec, &stats.hp).unwrap_or(1)),
                    eq_bonuses.hp,
                    1,
                );
                member.mp = apply_stat_bonus(
                    grown(
                        resource
                            .as_deref()
                            .and_then(|f| get_num(&rec, f))
                            .unwrap_or(0),
                    ),
                    eq_bonuses.mp,
                    0,
                );
                member.status = None;
            }
        }
        // Refresh `MenuState::party_cache`, accessible panel rows, and retained
        // framebuffer tracking so healing while `MenuView::Party` is open (e.g.
        // via the Playtest Debug Drawer) updates the display immediately.
        self.invalidate_menu_record_caches();
    }
}

// ── drawing helpers ───────────────────────────────────────────────────────────

/// Move a cursor over `n` entries with Up/Down.
fn move_cursor(input: &InputState, cursor: &mut usize, n: usize) {
    let n = n.max(1);
    if input.is_just_pressed(GbButton::Up) {
        *cursor = (*cursor + n - 1) % n;
    } else if input.is_just_pressed(GbButton::Down) {
        *cursor = (*cursor + 1) % n;
    }
}
