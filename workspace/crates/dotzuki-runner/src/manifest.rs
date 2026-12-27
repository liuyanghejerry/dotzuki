//! Serde model of `.dotzuki-editor.json`, the single manifest of a zero-Rust
//! game project. See `docs/reference/project-manifest.md` for the full
//! contract.
//!
//! Reads are lenient (unknown keys ignored, everything optional except the
//! fields every consumer needs) so old editor-written projects keep parsing.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Root-relative scene directory used when the manifest has no `game` section.
pub const DEFAULT_SCENES_DIR: &str = "assets/scenes";

/// Story-activity scenesDir fallback, mirroring the editor's SCENE_DEFAULT_DIR.
pub const DEFAULT_STORY_SCENES_DIR: &str = "maps";

/// Root-relative GUI layout directory used when no `ui` or `title-screen`
/// activity configures a non-empty `guiRoot`, mirroring the editor's
/// `/api/gui` fallback.
pub const DEFAULT_GUI_ROOT: &str = "assets/ui";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// Display name (not necessarily a slug).
    pub name: String,
    /// Game data root, relative to the project dir (e.g. "./data").
    #[serde(rename = "dataRoot")]
    pub data_root: String,
    /// Graphics root, relative to the project dir (e.g. "./gfx").
    #[serde(rename = "gfxRoot", default, skip_serializing_if = "Option::is_none")]
    pub gfx_root: Option<String>,
    #[serde(default)]
    pub activities: Vec<Activity>,
    /// Optional engine-facing section; absent in older editor projects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<GameSection>,
    /// Optional battle-system section; absent in projects without battles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battle: Option<BattleSection>,
    /// Optional shop/currency section; absent ⇒ the defaults below apply the
    /// moment money is first needed (a shop opens or the Bag shows money).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shop: Option<ShopSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Activity {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub enabled: bool,
    /// Free-form per-type config (see the spec for the known keys).
    #[serde(default)]
    pub config: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameSection {
    /// Stem of the `.scene` file under `scenesDir` the game boots into.
    #[serde(
        rename = "entryScene",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub entry_scene: Option<String>,
    /// Map to spawn on (engine-specific; no default).
    #[serde(rename = "entryMap", default, skip_serializing_if = "Option::is_none")]
    pub entry_map: Option<String>,
    /// Root-relative directory of story scenes (default: "assets/scenes").
    #[serde(rename = "scenesDir", default, skip_serializing_if = "Option::is_none")]
    pub scenes_dir: Option<String>,
    /// Whether to show the boot Title Screen (`New Game` / `Continue` / `Options`).
    #[serde(rename = "titleScreen", default, skip_serializing_if = "is_false_bool")]
    pub title_screen: bool,
    /// Optional BGM track id played while on the Title Screen.
    #[serde(
        rename = "titleMusic",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub title_music: Option<String>,
    /// Configurable logical screen width in pixels (default: 320).
    #[serde(
        rename = "screenWidth",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub screen_width: Option<u32>,
    /// Configurable logical screen height in pixels (default: 240).
    #[serde(
        rename = "screenHeight",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub screen_height: Option<u32>,
    /// Optional active `@theme` name for built-in UI widgets and `.gui` screens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Optional default UI/battle SFX cue overrides (`cursor`, `confirm`,
    /// `cancel`, `hit`, `heal`, `level_up` → track id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sfx: Option<HashMap<String, String>>,
}

fn is_false_bool(v: &bool) -> bool {
    !*v
}

// ── battle section ──────────────────────────────────────────────────────────

/// Default record field holding a combatant's skill id list.
pub const DEFAULT_SKILLS_FIELD: &str = "skills";
/// Default skill-record field holding the skill category.
pub const DEFAULT_CATEGORY_FIELD: &str = "type";
/// Default skill-record field holding the resource (MP) cost.
pub const DEFAULT_COST_FIELD: &str = "mpCost";
/// Default rules file (project-root-relative), used when `battle.rules` is
/// absent; parsed only when the file exists.
pub const DEFAULT_RULES_FILE: &str = "data/rules.ron";

/// Default record field making an item battle-usable (heal amount).
pub const DEFAULT_HEAL_FIELD: &str = "healHp";
/// Default record field holding an item's MP/resource restore amount.
pub const DEFAULT_MP_FIELD: &str = "healMp";
/// Default record field marking a revive item (`true` or HP amount).
pub const DEFAULT_REVIVE_FIELD: &str = "revive";
/// Default record field naming the status (or `"all"`) cured by an item.
pub const DEFAULT_CURE_FIELD: &str = "cureStatus";
/// Default item-record field holding the equipment slot id (e.g. `"weapon"`).
pub const DEFAULT_EQUIP_SLOT_FIELD: &str = "equipSlot";
/// Default item-record field holding a passive `rules.ron` effect id.
pub const DEFAULT_EQUIP_EFFECT_FIELD: &str = "effect";
/// Standard equipment slot ids when `battle.equipment.slots` is omitted.
pub const DEFAULT_EQUIP_SLOTS: &[&str] = &["weapon", "head", "body", "accessory"];

/// The optional top-level `battle` section: how project data tables map onto
/// the generic battle system. Every key is optional; the defaults match
/// the documented schema (see `docs/reference/project-manifest.md`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BattleSection {
    /// The player's party table (`{ "table": "<id>" }`); ALL records of the
    /// table form the party (sorted by record id), with switching in battle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party: Option<BattleTableRef>,
    /// The enemy table; `startBattle("<id>")` names a record in it (a single
    /// wild enemy) when the id is not an encounter record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enemies: Option<BattleTableRef>,
    /// The encounters table (enemy parties + trainer battles): when set AND
    /// `startBattle("<id>")` names a record in it, the battle runs against
    /// the encounter's ordered enemy list (a queue), with its trainer flag
    /// and money reward. Absent ⇒ every battle is a single wild enemy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encounters: Option<BattleTableRef>,
    /// The skills table + field-name mapping.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<BattleSkills>,
    /// Stat field mapping: stat role → record field name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<BattleStats>,
    /// Record field holding the combatant's resource pool (e.g. `"mp"`);
    /// absent ⇒ no resource gate (every skill is free).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// Project-root-relative rules file (dotzuki-rules `Ruleset` RON). Only the
    /// `type_chart` is consumed in v1. Default: `data/rules.ron` (used only
    /// when the file exists).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<String>,
    /// Battle-usable items (v2-b); absent ⇒ no Item menu in battle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<BattleItems>,
    /// EXP/level growth (v2-c); absent ⇒ no EXP is earned and records'
    /// `level` fields only feed RON level-ops (v1 behavior, unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<BattleLevels>,
    /// Equipment slots & record field mapping; absent ⇒ standard slots
    /// (`weapon`/`head`/`body`/`accessory`) apply whenever an item declares
    /// `equipSlot`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equipment: Option<BattleEquipment>,
    /// Default BGM track id played during battles (unless overridden by an
    /// encounter record's `"music"` field).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub music: Option<String>,
    /// Optional BGM/fanfare track id played when victory narration begins.
    #[serde(
        rename = "victoryMusic",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub victory_music: Option<String>,
}

/// Optional equipment configuration on [`BattleSection`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BattleEquipment {
    /// Ordered equipment slot ids (default: `["weapon", "head", "body", "accessory"]`).
    #[serde(default = "default_equip_slots")]
    pub slots: Vec<String>,
    /// Item record field naming which slot the item occupies (default `"equipSlot"`).
    #[serde(rename = "slotField", default = "default_equip_slot_field")]
    pub slot_field: String,
    /// Item record field naming a passive `rules.ron` effect id (default `"effect"`).
    #[serde(rename = "effectField", default = "default_equip_effect_field")]
    pub effect_field: String,
}

impl Default for BattleEquipment {
    fn default() -> Self {
        Self {
            slots: default_equip_slots(),
            slot_field: default_equip_slot_field(),
            effect_field: default_equip_effect_field(),
        }
    }
}

fn default_equip_slots() -> Vec<String> {
    DEFAULT_EQUIP_SLOTS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

fn default_equip_slot_field() -> String {
    DEFAULT_EQUIP_SLOT_FIELD.to_string()
}

fn default_equip_effect_field() -> String {
    DEFAULT_EQUIP_EFFECT_FIELD.to_string()
}

/// The battle items block: the items table, which record field makes an item
/// battle-usable (a positive heal amount), and the starting inventory.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BattleItems {
    /// Table id of the items table.
    pub table: String,
    /// Item record field holding the heal amount; an item is battle-usable
    /// iff its record has a positive number there (default `"healHp"`), or
    /// defines an MP restore, revive, or status cure effect.
    #[serde(rename = "healField", default = "default_heal_field")]
    pub heal_field: String,
    /// Optional override for the MP/resource restore field (default `"healMp"`).
    #[serde(rename = "mpField", default, skip_serializing_if = "Option::is_none")]
    pub mp_field: Option<String>,
    /// Optional override for the revive field (default `"revive"`).
    #[serde(
        rename = "reviveField",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub revive_field: Option<String>,
    /// Optional override for the status-cure field (default `"cureStatus"`).
    #[serde(rename = "cureField", default, skip_serializing_if = "Option::is_none")]
    pub cure_field: Option<String>,
    /// The starting inventory (record id → count), applied at first boot.
    #[serde(default)]
    pub starting: HashMap<String, u32>,
}

fn default_heal_field() -> String {
    DEFAULT_HEAL_FIELD.to_string()
}

// ── levels (EXP / stat growth) ────────────────────────────────────────────────

/// Default enemy-record field holding the EXP reward.
pub const DEFAULT_EXP_FIELD: &str = "exp";
/// Default combatant-record field holding its starting level.
pub const DEFAULT_LEVEL_FIELD: &str = "level";
/// Default stat growth per level above 1 (+5%).
pub const DEFAULT_GROWTH: f64 = 0.05;
/// Default level cap.
pub const DEFAULT_MAX_LEVEL: u32 = 100;
/// Default exp-curve base (`exp_to_next(L) = base × L^exponent`).
pub const DEFAULT_CURVE_BASE: u32 = 8;
/// Default exp-curve exponent.
pub const DEFAULT_CURVE_EXPONENT: u32 = 3;

/// The battle `levels` block (v2-c): EXP rewards and level growth. Every key
/// is optional (the defaults shown in the spec); an absent block keeps the v1
/// behavior exactly — no EXP is earned, stats never grow, and a record's
/// `level` field only feeds level-based RON ops/predicates.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BattleLevels {
    /// ENEMY record field holding the EXP reward (0 when absent on a record).
    #[serde(rename = "expField", default = "default_exp_field")]
    pub exp_field: String,
    /// Combatant record field holding its starting level (default 1).
    #[serde(rename = "levelField", default = "default_level_field")]
    pub level_field: String,
    /// The exp curve (`exp_to_next(L) = base × L^exponent`, integer).
    #[serde(default)]
    pub curve: ExpCurve,
    /// Stat growth per level above 1: effective stat =
    /// `floor(raw × (1 + growth × (level − 1)))`.
    #[serde(default = "default_growth")]
    pub growth: f64,
    /// Level cap (level-ups stop here; EXP keeps accumulating).
    #[serde(rename = "maxLevel", default = "default_max_level")]
    pub max_level: u32,
}

impl Default for BattleLevels {
    fn default() -> Self {
        Self {
            exp_field: default_exp_field(),
            level_field: default_level_field(),
            curve: ExpCurve::default(),
            growth: DEFAULT_GROWTH,
            max_level: DEFAULT_MAX_LEVEL,
        }
    }
}

/// The exp curve: `exp_to_next(L) = base × L^exponent` (integer).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpCurve {
    #[serde(default = "default_curve_base")]
    pub base: u32,
    #[serde(default = "default_curve_exponent")]
    pub exponent: u32,
}

impl Default for ExpCurve {
    fn default() -> Self {
        Self {
            base: DEFAULT_CURVE_BASE,
            exponent: DEFAULT_CURVE_EXPONENT,
        }
    }
}

fn default_exp_field() -> String {
    DEFAULT_EXP_FIELD.to_string()
}
fn default_level_field() -> String {
    DEFAULT_LEVEL_FIELD.to_string()
}
fn default_growth() -> f64 {
    DEFAULT_GROWTH
}
fn default_max_level() -> u32 {
    DEFAULT_MAX_LEVEL
}
fn default_curve_base() -> u32 {
    DEFAULT_CURVE_BASE
}
fn default_curve_exponent() -> u32 {
    DEFAULT_CURVE_EXPONENT
}

/// A `{ "table": "<id>" }` reference to a data table of the data activity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BattleTableRef {
    /// Table id (matched against the data activity's `config.tables[].id`).
    pub table: String,
    /// Optional initial active-party roster (`battle.party.starting`); when
    /// absent, every record of `table` starts in the party sorted by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starting: Option<Vec<String>>,
}

/// The skills table reference + the record field names the battle reads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BattleSkills {
    /// Table id of the skills table.
    pub table: String,
    /// Combatant record field listing skill ids (default `"skills"`).
    #[serde(default = "default_skills_field")]
    pub field: String,
    /// Skill record field holding the category (default `"type"`).
    #[serde(rename = "categoryField", default = "default_category_field")]
    pub category_field: String,
    /// Skill record field holding the resource cost (default `"mpCost"`).
    #[serde(rename = "costField", default = "default_cost_field")]
    pub cost_field: String,
}

fn default_skills_field() -> String {
    DEFAULT_SKILLS_FIELD.to_string()
}
fn default_category_field() -> String {
    DEFAULT_CATEGORY_FIELD.to_string()
}
fn default_cost_field() -> String {
    DEFAULT_COST_FIELD.to_string()
}

/// Stat role → record field name. Defaults: hp/atk/def/spd.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BattleStats {
    #[serde(default = "default_hp_field")]
    pub hp: String,
    #[serde(default = "default_atk_field")]
    pub attack: String,
    #[serde(default = "default_def_field")]
    pub defense: String,
    #[serde(default = "default_spd_field")]
    pub speed: String,
}

impl Default for BattleStats {
    fn default() -> Self {
        Self {
            hp: default_hp_field(),
            attack: default_atk_field(),
            defense: default_def_field(),
            speed: default_spd_field(),
        }
    }
}

fn default_hp_field() -> String {
    "hp".to_string()
}
fn default_atk_field() -> String {
    "atk".to_string()
}
fn default_def_field() -> String {
    "def".to_string()
}
fn default_spd_field() -> String {
    "spd".to_string()
}

// ── shop section ────────────────────────────────────────────────────────────

/// Default currency label when the manifest has no `shop` section.
pub const DEFAULT_CURRENCY: &str = "G";
/// Default starting money when the manifest has no `shop` section.
pub const DEFAULT_START_MONEY: u32 = 100;

/// The optional top-level `shop` section: the currency label and the money
/// the player starts with. Both keys optional; the defaults are `G` / `100`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShopSection {
    /// Currency label shown next to amounts (shop UI, Bag). Default `"G"`.
    #[serde(default = "default_currency")]
    pub currency: String,
    /// Money a fresh game starts with. Default `100`.
    #[serde(rename = "startMoney", default = "default_start_money")]
    pub start_money: u32,
}

fn default_currency() -> String {
    DEFAULT_CURRENCY.to_string()
}
fn default_start_money() -> u32 {
    DEFAULT_START_MONEY
}

/// A data-table definition lifted from the data activity's `config.tables[]`
/// (`{ id, dir, fields[] }`; field entries may be strings or objects — the
/// editor writes `{ "key": …, "type": … }`, hand-grown projects may use
/// `{ "id": … }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableDef {
    /// Table id (what the battle section's `table` values name).
    pub id: String,
    /// Records directory, relative to `dataRoot` (`<dir>/<record>.json`).
    pub dir: String,
    /// Field ids declared by the table schema.
    pub fields: Vec<String>,
}

impl Manifest {
    /// Every data table declared by the `data` activity (`config.tables[]`).
    pub fn data_tables(&self) -> Vec<TableDef> {
        let mut out = Vec::new();
        for activity in &self.activities {
            if activity.kind != "data" {
                continue;
            }
            let Some(tables) = activity.config.get("tables").and_then(|v| v.as_array()) else {
                continue;
            };
            for table in tables {
                let (Some(id), Some(dir)) = (
                    table.get("id").and_then(|v| v.as_str()),
                    table.get("dir").and_then(|v| v.as_str()),
                ) else {
                    continue;
                };
                let fields = table
                    .get("fields")
                    .and_then(|v| v.as_array())
                    .map(|fs| {
                        fs.iter()
                            .filter_map(|f| {
                                f.as_str().map(str::to_string).or_else(|| {
                                    // Editor schemas use `key`; some projects use `id`.
                                    f.get("key")
                                        .or_else(|| f.get("id"))
                                        .and_then(|v| v.as_str())
                                        .map(str::to_string)
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                out.push(TableDef {
                    id: id.to_string(),
                    dir: dir.to_string(),
                    fields,
                });
            }
        }
        out
    }

    /// The data table with id `table_id`, if declared.
    pub fn data_table(&self, table_id: &str) -> Option<TableDef> {
        self.data_tables().into_iter().find(|t| t.id == table_id)
    }

    /// Relative directory under `dataRoot` holding audio tracks (`activities`
    /// entry with `type == "audio"` → `config.audioDir`, default `"audio"`).
    pub fn audio_dir_rel(&self) -> &str {
        self.activities
            .iter()
            .find(|a| a.kind == "audio")
            .and_then(|a| a.config.get("audioDir"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("audio")
    }
}

impl Manifest {
    /// Logical viewport dimensions `(width, height)`, defaulting to `(320, 240)`.
    /// Clamped to at least `128×96` so tiny/zero values cannot panic layout math.
    pub fn screen_size(&self) -> (u32, u32) {
        let w = self
            .game
            .as_ref()
            .and_then(|g| g.screen_width)
            .unwrap_or(320)
            .clamp(128, 1920);
        let h = self
            .game
            .as_ref()
            .and_then(|g| g.screen_height)
            .unwrap_or(240)
            .clamp(96, 1080);
        (w, h)
    }

    /// Scene directory: `game.scenesDir`, or the default when absent.
    pub fn scenes_dir(&self) -> &str {
        self.game
            .as_ref()
            .and_then(|g| g.scenes_dir.as_deref())
            .unwrap_or(DEFAULT_SCENES_DIR)
    }

    /// Every directory that may hold DSL files, resolved against `root`:
    /// the [`dsl_dirs_rel`](Self::dsl_dirs_rel) paths joined onto `root`.
    ///
    /// Missing directories are kept in the list; callers decide how to treat
    /// them (`compile_dirs` silently skips them).
    pub fn dsl_dirs(&self, root: &Path) -> Vec<PathBuf> {
        self.dsl_dirs_rel().iter().map(|d| root.join(d)).collect()
    }

    /// Every directory that may hold DSL files, as project-relative POSIX
    /// paths (the VFS form of [`dsl_dirs`](Self::dsl_dirs)):
    ///
    /// - the scene directory (`game.scenesDir`, root-relative);
    /// - each `script` activity's `scriptsDir` (dataRoot-relative);
    /// - each `story` activity's `scenesDir` (dataRoot-relative, default `"maps"`);
    /// - each `ui` or `title-screen` activity's `guiRoot` (root-relative,
    ///   defaulting to [`DEFAULT_GUI_ROOT`] when `guiRoot` is omitted/empty,
    ///   or [`DEFAULT_GUI_ROOT`] when neither activity is declared).
    pub fn dsl_dirs_rel(&self) -> Vec<String> {
        let data_root = crate::vfs::join_path("", &self.data_root);
        let mut dirs = vec![crate::vfs::join_path("", self.scenes_dir())];
        let mut saw_gui_activity = false;
        for activity in &self.activities {
            match activity.kind.as_str() {
                "script" => {
                    if let Some(dir) = non_empty_config_str(&activity.config, "scriptsDir") {
                        dirs.push(crate::vfs::join_path(&data_root, dir));
                    }
                }
                "story" => {
                    let dir = non_empty_config_str(&activity.config, "scenesDir")
                        .unwrap_or(DEFAULT_STORY_SCENES_DIR);
                    dirs.push(crate::vfs::join_path(&data_root, dir));
                }
                "ui" | "title-screen" => {
                    let dir = non_empty_config_str(&activity.config, "guiRoot")
                        .unwrap_or(DEFAULT_GUI_ROOT);
                    dirs.push(crate::vfs::join_path("", dir));
                    saw_gui_activity = true;
                }
                _ => {}
            }
        }
        if !saw_gui_activity {
            dirs.push(crate::vfs::join_path("", DEFAULT_GUI_ROOT));
        }
        let mut seen = HashSet::new();
        dirs.retain(|d| seen.insert(d.clone()));
        dirs
    }
}

fn non_empty_config_str<'a>(config: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    config
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsl_dirs_rel_includes_title_screen_and_default_gui_root_fallbacks() {
        // 1. Explicit `ui.guiRoot` uses only that GUI root (no spurious `assets/ui`).
        let explicit_ui: Manifest = serde_json::from_str(
            r#"{
                "name": "ExplicitUi",
                "dataRoot": "./data",
                "activities": [
                    { "id": "ui", "type": "ui", "config": { "guiRoot": "ui_layouts" } }
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(
            explicit_ui.dsl_dirs_rel(),
            vec!["assets/scenes", "ui_layouts"]
        );

        // 2. `title-screen` activity with `guiRoot` (and no `ui` activity) is discovered.
        let title_only: Manifest = serde_json::from_str(
            r#"{
                "name": "TitleOnly",
                "dataRoot": "./data",
                "activities": [
                    { "id": "title-screen", "type": "title-screen", "config": { "guiRoot": "title_ui" } }
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(title_only.dsl_dirs_rel(), vec!["assets/scenes", "title_ui"]);

        // 3. `ui` activity with omitted/empty `guiRoot`, OR no `ui`/`title-screen`
        //    activity at all, falls back to `assets/ui` matching editor `/api/gui`.
        let ui_default: Manifest = serde_json::from_str(
            r#"{
                "name": "UiDefault",
                "dataRoot": "./data",
                "activities": [
                    { "id": "ui", "type": "ui", "config": {} }
                ]
            }"#,
        )
        .unwrap();
        assert_eq!(
            ui_default.dsl_dirs_rel(),
            vec!["assets/scenes", "assets/ui"]
        );

        let no_ui_activity: Manifest = serde_json::from_str(
            r#"{
                "name": "NoUiAct",
                "dataRoot": "./data",
                "activities": []
            }"#,
        )
        .unwrap();
        assert_eq!(
            no_ui_activity.dsl_dirs_rel(),
            vec!["assets/scenes", "assets/ui"]
        );
    }
}
