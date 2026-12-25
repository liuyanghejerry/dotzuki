//! Save/load for `dotzuki run`: [`GameSave`], a versioned JSON snapshot.
//!
//! The save lives at `<project>/.dotzuki-save.json` (a dotfile in the project
//! dir; override with `--save-file`). It captures only *stable* overworld
//! state — current map, player tile + facing, persistent story flags,
//! language — never a suspended scene engine, so it is written at stable
//! points (see [`crate::game::RunnerGame`]) and resumes into a fresh
//! overworld.
//!
//! A plain versioned serde JSON file was chosen over the engine's binary
//! slot/CRC16 framework (`dotzuki_engine::save`): one file, human-readable,
//! trivially debuggable, and corruption tolerance is handled by the
//! load-then-validate path below. Loading never fails hard: a missing,
//! unreadable, corrupt or version-mismatched file logs a warning and
//! returns `None`, and the game boots fresh.

use std::collections::{BTreeSet, HashMap};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// Current save format version. Saves from a NEWER version are ignored
/// (fresh boot); older saves load with per-field defaults (v1 has no party
/// or inventory — both start fresh; v1/v2 have no money — the manifest's
/// `shop.startMoney` default applies; party members without `level`/`exp`
/// default to level 1 / 0 EXP — the levels fields are optional, so the
/// version stays 3).
pub const SAVE_VERSION: u32 = 3;

/// Default save file name in the project directory.
pub const DEFAULT_SAVE_FILE: &str = ".dotzuki-save.json";

/// Number of built-in save slots exposed in the Start menu.
pub const SAVE_SLOTS: usize = 3;

/// Persistent cross-scene variable stored in [`GameSave::vars`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SaveVar {
    /// Numeric variable (counters, affection, quest stages).
    Number(f64),
    /// String variable (player name, chosen faction, notes).
    Text(String),
}

impl SaveVar {
    /// Return the numeric value if this variable is a number.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            Self::Text(_) => None,
        }
    }

    /// Return the string value if this variable is text.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s),
            Self::Number(_) => None,
        }
    }
}

/// Summary metadata for one save slot, used by the Start menu slot picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSlotMeta {
    /// 0-based slot index (`0..SAVE_SLOTS`).
    pub slot: usize,
    /// Whether this slot currently holds a valid, loadable save.
    pub occupied: bool,
    /// Whether a file already exists on disk for this slot (including
    /// newer-version, unreadable, or corrupt saves that must not be silently
    /// overwritten without user confirmation).
    pub file_exists: bool,
    /// Map id recorded in the save, if any.
    pub map: Option<String>,
    /// Total play time in seconds.
    pub play_time_secs: u32,
    /// Lead party member level, if a party was saved.
    pub lead_level: Option<u8>,
    /// Number of party members in the save.
    pub party_size: usize,
}

/// Format elapsed seconds as `MM:SS` (or `H:MM:SS` once >= 1 hour).
pub fn format_play_time(secs: u32) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Resolve the file path for save slot `slot` (`0` = `base` verbatim for
/// backwards compatibility; `1` = `<stem>.slot2.<ext>`, etc.).
#[cfg(not(target_arch = "wasm32"))]
pub fn slot_path(base: &Path, slot: usize) -> PathBuf {
    if slot == 0 {
        return base.to_path_buf();
    }
    let slot_num = slot + 1;
    let parent = base.parent().unwrap_or_else(|| Path::new(""));
    let file_name = base
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(DEFAULT_SAVE_FILE);
    let name = if let Some((stem, ext)) = file_name.rsplit_once('.') {
        if stem.is_empty() {
            format!("{file_name}.slot{slot_num}")
        } else {
            format!("{stem}.slot{slot_num}.{ext}")
        }
    } else {
        format!("{file_name}.slot{slot_num}")
    };
    parent.join(name)
}

/// Convert a project display name into a filesystem-safe lowercase slug with a
/// deterministic 8-hex-digit FNV-1a discriminator (`<slug>-<hash8>`).
///
/// Every project name — ASCII or non-ASCII — carries the hash suffix of its
/// trimmed display name so titles that normalize to the same ASCII words
/// (such as `"Moon Vale"`, `"Moon-Vale"`, and `"moonvale"`) never collide on
/// the same fallback user-data save directory when installed read-only.
pub fn slugify_project_name(name: &str) -> String {
    let trimmed = name.trim();
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !slug.is_empty() && !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    let base = if slug.is_empty() {
        "dotzuki-game"
    } else {
        slug.as_str()
    };
    let hash = trimmed.bytes().fold(0x811C_9DC5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    format!("{base}-{hash:08x}")
}

/// Platform user-data save directory (`$XDG_DATA_HOME/dotzuki/<slug>` or
/// `$HOME/.local/share/dotzuki/<slug>` on Linux, `%APPDATA%/dotzuki/<slug>` on
/// Windows, `~/Library/Application Support/dotzuki/<slug>` on macOS).
#[cfg(not(target_arch = "wasm32"))]
pub fn user_data_save_dir(project_name: &str) -> PathBuf {
    let slug = slugify_project_name(project_name);
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("dotzuki").join(slug);
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.trim().is_empty() {
            return PathBuf::from(appdata).join("dotzuki").join(slug);
        }
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("dotzuki")
                .join(slug);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".local")
                .join("share")
                .join("dotzuki")
                .join(slug);
        }
    }
    std::env::temp_dir().join("dotzuki").join(slug)
}

/// Resolve the save path for a packaged/bundled game (`dotzuki-player`):
/// prefers `<bundle_dir>/.dotzuki-save.json` when `bundle_dir` is writable, and
/// falls back to [`user_data_save_dir`] when the bundle directory is read-only
/// (e.g. macOS `.app` inside `/Applications`, mounted DMG, or read-only dir).
#[cfg(not(target_arch = "wasm32"))]
pub fn resolve_bundle_save_path(bundle_dir: &Path, project_name: &str) -> PathBuf {
    let probe = bundle_dir.join(format!(".dotzuki-write-probe-{}", std::process::id()));
    let writable = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => true,
        Err(_) => false,
    };
    if writable {
        return bundle_dir.join(DEFAULT_SAVE_FILE);
    }
    let fallback_dir = user_data_save_dir(project_name);
    let _ = std::fs::create_dir_all(&fallback_dir);
    fallback_dir.join(DEFAULT_SAVE_FILE)
}

/// Saved player state (tile coordinates + facing + elevation level).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSave {
    /// Tile X.
    pub x: i32,
    /// Tile Y.
    pub y: i32,
    /// Facing (`"down"` / `"up"` / `"left"` / `"right"`).
    #[serde(default = "default_facing")]
    pub facing: String,
    /// Elevation level on the map (multi-level maps); absent ⇒ 0 (ground).
    #[serde(default, skip_serializing_if = "is_ground_level")]
    pub level: u8,
}

fn default_facing() -> String {
    "down".to_string()
}

fn is_ground_level(v: &u8) -> bool {
    *v == 0
}

/// One party member's persistent battle state (v2): current HP/MP and the
/// non-volatile status (a `kind: Status` record id) carried between battles.
/// Base stats are NOT saved — they are rebuilt from the records each battle.
/// With a `battle.levels` block, `level`/`exp` ride along as OPTIONAL fields
/// (the version stays 3: a save without them simply defaults to level 1 /
/// 0 EXP, and older tooling ignores unknown keys).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "PartyMemberSaveWire", into = "PartyMemberSaveWire")]
pub struct PartyMemberSave {
    /// Party record id.
    pub id: String,
    /// Current HP (0 = fainted until healed).
    pub hp: u32,
    /// Current MP (resource pool).
    pub mp: u32,
    /// The persistent status record id, if any.
    pub status: Option<String>,
    /// Current level (`battle.levels` or explicit recruitment override); absent ⇒ 1.
    pub level: u8,
    /// `true` when `"level"` was explicitly present in the save JSON or
    /// explicitly assigned at runtime (distinguishing `joinParty(id, 1)` from
    /// legacy saves that omitted `"level"`).
    pub level_explicit: bool,
    /// EXP progress toward the next level; absent ⇒ 0.
    pub exp: u32,
    /// Equipped item ids by slot (`slot` → `item_id`).
    pub equipment: HashMap<String, String>,
}

impl PartyMemberSave {
    /// Saved level when explicitly persisted or greater than 1; `None` when a
    /// legacy save omitted `"level"` (`level == 1 && !level_explicit`),
    /// allowing project-aware callers to consult `battle.levels` and the
    /// authored combatant record identically to `PartyMemberState`.
    #[inline]
    pub fn explicit_saved_level(&self) -> Option<u8> {
        (self.level_explicit || self.level > 1).then_some(self.level.max(1))
    }
}

#[derive(Serialize, Deserialize)]
struct PartyMemberSaveWire {
    id: String,
    hp: u32,
    mp: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    level: Option<u8>,
    #[serde(default, skip_serializing_if = "is_zero")]
    exp: u32,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    equipment: HashMap<String, String>,
}

impl From<PartyMemberSaveWire> for PartyMemberSave {
    fn from(w: PartyMemberSaveWire) -> Self {
        let level_explicit = w.level.is_some();
        Self {
            id: w.id,
            hp: w.hp,
            mp: w.mp,
            status: w.status,
            level: w.level.unwrap_or(1).max(1),
            level_explicit,
            exp: w.exp,
            equipment: w.equipment,
        }
    }
}

impl From<PartyMemberSave> for PartyMemberSaveWire {
    fn from(s: PartyMemberSave) -> Self {
        let emit_level = s.level != 1 || s.level_explicit;
        Self {
            id: s.id,
            hp: s.hp,
            mp: s.mp,
            status: s.status,
            level: emit_level.then_some(s.level.max(1)),
            exp: s.exp,
            equipment: s.equipment,
        }
    }
}

fn is_zero(v: &u32) -> bool {
    *v == 0
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

/// Persisted live placement of one NPC on [`GameSave::map`] when it has moved
/// or turned away from its authored `objects.json` definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NpcStateSave {
    /// NPC `id` in `objects.json`.
    pub id: u32,
    /// Optional 0-based index in `objects.json` `npcs` (disambiguates duplicate ids).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
    /// Current tile X coordinate.
    pub x: i32,
    /// Current tile Y coordinate.
    pub y: i32,
    /// Current facing (`"up"` | `"down"` | `"left"` | `"right"`).
    pub facing: String,
    /// Current patrol waypoint cursor (`0` when unused or at start).
    #[serde(default, rename = "patrolIdx", skip_serializing_if = "is_zero_usize")]
    pub patrol_idx: usize,
}

/// Last on-map healing location, including facing and elevation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealPoint {
    pub map: String,
    #[serde(flatten)]
    pub player: PlayerSave,
}

/// Persisted snapshot of one mounted `.gui` overlay screen (`showScene` / `updateUI`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MountedUiSave {
    /// Screen name passed to `showScene`.
    pub name: String,
    /// Optional inline layout JSON when mounted with custom inline JSON rather
    /// than a project `.gui` screen layout.
    #[serde(
        default,
        rename = "layoutJson",
        skip_serializing_if = "Option::is_none"
    )]
    pub layout_json: Option<String>,
    /// Merged key-value data bindings applied via `updateUI`.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub data: serde_json::Map<String, serde_json::Value>,
}

/// A `dotzuki run` save file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameSave {
    /// Format version; must be `<=` [`SAVE_VERSION`] to load (v1/v2 files
    /// parse fine — the newer fields simply default to absent).
    pub version: u32,
    /// Current map id; `None` for a dialogue-only (map-less) project.
    pub map: Option<String>,
    /// Player tile + facing.
    pub player: PlayerSave,
    /// Last healing location. Older saves respawn at the entry map.
    #[serde(default, rename = "healPoint", skip_serializing_if = "Option::is_none")]
    pub heal_point: Option<HealPoint>,
    /// Persistent story flags (cross-scene truth), restored verbatim.
    #[serde(default)]
    pub flags: HashMap<String, bool>,
    /// UI/script language at save time (informational; `--lang` wins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// Persistent party state (v2); absent ⇒ fresh party at the first battle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party: Option<Vec<PartyMemberSave>>,
    /// Persistent battle inventory (v2); absent ⇒ the manifest's
    /// `battle.items.starting` counts at the first battle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory: Option<HashMap<String, u32>>,
    /// The player's money (v3); absent ⇒ the manifest's `shop.startMoney`
    /// (or its default) applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub money: Option<u32>,
    /// Ordered active party member ids when customized via `party.starting`,
    /// `joinParty`, `giveMonster`, or `leaveParty`.
    #[serde(
        default,
        rename = "partyRoster",
        skip_serializing_if = "Option::is_none"
    )]
    pub party_roster: Option<Vec<String>>,
    /// Persistent map-object visibility overrides (`true` = shown, `false` = hidden).
    #[serde(
        default,
        rename = "objectStates",
        skip_serializing_if = "HashMap::is_empty"
    )]
    pub object_states: HashMap<String, bool>,
    /// Persistent typed cross-scene variables (`Number` or `Text`).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub vars: HashMap<String, SaveVar>,
    /// Currently mounted `.gui` overlay screens (`showScene` / `updateUI`),
    /// ordered bottom to top so persistent HUDs survive save/continue.
    #[serde(default, rename = "mountedUi", skip_serializing_if = "Vec::is_empty")]
    pub mounted_ui: Vec<MountedUiSave>,
    /// Storylines that have already run to completion, used to satisfy
    /// `@trigger(..., after = "<storyline>")` prerequisites across sessions.
    #[serde(
        default,
        rename = "completedStorylines",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    pub completed_storylines: BTreeSet<String>,
    /// Total play time in seconds at save time.
    #[serde(default, rename = "playTimeSecs", skip_serializing_if = "is_zero")]
    pub play_time_secs: u32,
    /// Active scripted overworld weather override (`"rain"`, `"snow"`, `"sandstorm"`),
    /// persisted so saving after `setWeather(...)` retains atmospheric effects.
    #[serde(
        default,
        rename = "scriptedWeather",
        skip_serializing_if = "Option::is_none"
    )]
    pub scripted_weather: Option<String>,
    /// Active scripted ambient tint override (`[r, g, b, a]`), persisted so saving
    /// after `setAmbientTint(...)` retains color grading across save/continue.
    #[serde(
        default,
        rename = "scriptedAmbientTint",
        skip_serializing_if = "Option::is_none"
    )]
    pub scripted_ambient_tint: Option<[u8; 4]>,
    /// Effective weather currently displayed on `map` when a script overrode the
    /// saved map's own declared weather (`objects.json` `weather`), so resuming on
    /// `map` keeps the active override while subsequent warps retain destination
    /// map precedence.
    #[serde(
        default,
        rename = "activeWeather",
        skip_serializing_if = "Option::is_none"
    )]
    pub active_weather: Option<String>,
    /// Effective ambient tint currently displayed on `map` when a script overrode
    /// the saved map's own declared `ambientTint`.
    #[serde(
        default,
        rename = "activeAmbientTint",
        skip_serializing_if = "Option::is_none"
    )]
    pub active_ambient_tint: Option<[u8; 4]>,
    /// Non-default live NPC placements on `map` (autonomous wander/patrol or
    /// scripted `setNpcPosition` / `faceNpc`), persisted so loading a save
    /// taken on an autonomous NPC's original spawn tile preserves both the
    /// player's saved position and moved NPC placements.
    #[serde(default, rename = "npcStates", skip_serializing_if = "Vec::is_empty")]
    pub npc_states: Vec<NpcStateSave>,
}

impl GameSave {
    /// Serialize as pretty JSON — the platform-neutral form a WASM shell
    /// persists to localStorage (see [`RunnerGame::export_save`]).
    ///
    /// [`RunnerGame::export_save`]: crate::game::RunnerGame::export_save
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("save serialization is infallible")
    }

    /// Parse a save from JSON (no version check — callers compare
    /// `version` against [`SAVE_VERSION`]).
    ///
    /// # Errors
    ///
    /// Fails when the text is not a valid [`GameSave`] JSON document.
    pub fn from_json(text: &str) -> Result<Self> {
        serde_json::from_str(text).context("failed to parse save JSON")
    }

    /// Read and validate a save file.
    ///
    /// Returns `None` — with a warning for anything but a simply-absent
    /// file — when the file is missing, unreadable, unparseable, or from a
    /// NEWER version: a bad save never crashes the boot. Older versions load
    /// with per-field defaults (a v1 save has no party/inventory, so both
    /// start fresh).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(path: &Path) -> Option<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                log::warn!("save: cannot read {}: {e} — starting fresh", path.display());
                return None;
            }
        };
        match Self::from_json(&text) {
            Ok(save) if save.version <= SAVE_VERSION => Some(save),
            Ok(save) => {
                log::warn!(
                    "save: {} is version {} (newer than {SAVE_VERSION}) — starting fresh",
                    path.display(),
                    save.version
                );
                None
            }
            Err(e) => {
                log::warn!(
                    "save: {} is corrupt ({e:#}) — starting fresh",
                    path.display()
                );
                None
            }
        }
    }

    /// Extract lightweight slot preview metadata from an optional [`GameSave`].
    pub fn slot_meta(slot: usize, save: Option<&Self>) -> SaveSlotMeta {
        match save {
            Some(s) => {
                let lead_member = match &s.party_roster {
                    Some(roster) => roster.first().and_then(|lead_id| {
                        s.party
                            .as_ref()
                            .and_then(|p| p.iter().find(|m| &m.id == lead_id))
                    }),
                    None => s.party.as_ref().and_then(|p| p.first()),
                };
                let lead_level = lead_member.and_then(PartyMemberSave::explicit_saved_level);
                let party_size = s
                    .party_roster
                    .as_ref()
                    .map_or_else(|| s.party.as_ref().map_or(0, Vec::len), Vec::len);
                SaveSlotMeta {
                    slot,
                    occupied: true,
                    file_exists: true,
                    map: s.map.clone(),
                    play_time_secs: s.play_time_secs,
                    lead_level,
                    party_size,
                }
            }
            None => SaveSlotMeta {
                slot,
                occupied: false,
                file_exists: false,
                map: None,
                play_time_secs: 0,
                lead_level: None,
                party_size: 0,
            },
        }
    }

    /// Read and validate save slot `slot` relative to `base`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_slot(base: &Path, slot: usize) -> Option<Self> {
        Self::load(&slot_path(base, slot))
    }

    /// Write this save to slot `slot` relative to `base`.
    ///
    /// # Errors
    ///
    /// Fails when the temp file can't be written or renamed into place.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write_slot(&self, base: &Path, slot: usize) -> Result<()> {
        self.write(&slot_path(base, slot))
    }

    /// Write the save as pretty JSON, via a temp file + rename so a crash
    /// mid-write can't leave a truncated save behind.
    ///
    /// # Errors
    ///
    /// Fails when the temp file can't be written or renamed into place.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn write(&self, path: &Path) -> Result<()> {
        let text = self.to_json();
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = Path::new(&tmp);
        std::fs::write(tmp, text).with_context(|| format!("failed to write {}", tmp.display()))?;
        std::fs::rename(tmp, path)
            .with_context(|| format!("failed to rename save into {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_ID: AtomicU32 = AtomicU32::new(0);

    /// A unique temp save path (no file written unless the test writes one).
    fn save_path(test: &str) -> std::path::PathBuf {
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "dotzuki-runner-save-{test}-{}-{id}.json",
            std::process::id()
        ))
    }

    fn base_save() -> GameSave {
        GameSave {
            version: SAVE_VERSION,
            map: Some("Town".to_string()),
            player: PlayerSave {
                x: 3,
                y: 4,
                facing: "down".to_string(),
                level: 0,
            },
            flags: HashMap::new(),
            lang: None,
            party: None,
            inventory: None,
            money: None,
            party_roster: None,
            object_states: HashMap::new(),
            vars: HashMap::new(),
            mounted_ui: Vec::new(),
            completed_storylines: BTreeSet::new(),
            play_time_secs: 0,
            scripted_weather: None,
            scripted_ambient_tint: None,
            active_weather: None,
            active_ambient_tint: None,
            npc_states: Vec::new(),
            heal_point: None,
        }
    }

    #[test]
    fn v2_round_trip_with_party_and_inventory() {
        let path = save_path("roundtrip");
        let mut save = base_save();
        save.party = Some(vec![
            PartyMemberSave {
                id: "aria".to_string(),
                hp: 32,
                mp: 20,
                status: Some("poison".to_string()),
                level: 1,
                level_explicit: false,
                exp: 0,
                equipment: HashMap::new(),
            },
            PartyMemberSave {
                id: "bryn".to_string(),
                hp: 0,
                mp: 55,
                status: None,
                level: 1,
                level_explicit: false,
                exp: 0,
                equipment: HashMap::new(),
            },
        ]);
        save.inventory = Some(HashMap::from([("potion".to_string(), 2)]));
        save.write(&path).expect("write");
        let loaded = GameSave::load(&path).expect("v2 save loads");
        let party = loaded.party.expect("party");
        assert_eq!(party.len(), 2);
        assert_eq!(
            (party[0].id.as_str(), party[0].hp, party[0].mp),
            ("aria", 32, 20)
        );
        assert_eq!(party[0].status.as_deref(), Some("poison"));
        assert_eq!((party[1].id.as_str(), party[1].hp), ("bryn", 0));
        assert_eq!(loaded.inventory.as_ref().unwrap().get("potion"), Some(&2));
        assert_eq!(loaded.money, None, "v2-shaped save ⇒ money defaults");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn v3_round_trip_with_money() {
        let path = save_path("v3money");
        let mut save = base_save();
        save.money = Some(750);
        save.write(&path).expect("write");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("\"version\": 3"),
            "written with the current version: {text}"
        );
        let loaded = GameSave::load(&path).expect("v3 save loads");
        assert_eq!(loaded.version, 3);
        assert_eq!(loaded.money, Some(750));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn v2_json_loads_with_money_defaulted() {
        // A hand-written v2 save (the previous shape: no money field).
        let path = save_path("v2");
        std::fs::write(
            &path,
            r#"{
  "version": 2,
  "map": "Town",
  "player": { "x": 1, "y": 2, "facing": "up" },
  "flags": { "MET_GUIDE": true },
  "party": [{ "id": "aria", "hp": 32, "mp": 20 }],
  "inventory": { "potion": 2 }
}"#,
        )
        .unwrap();
        let loaded = GameSave::load(&path).expect("v2 save must still load");
        assert_eq!(loaded.version, 2);
        assert_eq!(loaded.party.as_ref().unwrap()[0].hp, 32);
        assert_eq!(loaded.inventory.as_ref().unwrap().get("potion"), Some(&2));
        assert_eq!(loaded.money, None, "v2 ⇒ money defaults at boot");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn v1_json_loads_with_defaults() {
        // A hand-written v1 save (the old shape: no party/inventory fields).
        let path = save_path("v1");
        std::fs::write(
            &path,
            r#"{
  "version": 1,
  "map": "Town",
  "player": { "x": 1, "y": 2, "facing": "up" },
  "flags": { "MET_GUIDE": true },
  "lang": "en"
}"#,
        )
        .unwrap();
        let loaded = GameSave::load(&path).expect("v1 save must still load");
        assert_eq!(loaded.version, 1);
        assert_eq!(loaded.map.as_deref(), Some("Town"));
        assert!(loaded.flags.get("MET_GUIDE").copied().unwrap_or(false));
        assert!(loaded.party.is_none(), "v1 ⇒ fresh party");
        assert!(loaded.inventory.is_none(), "v1 ⇒ fresh inventory");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn party_member_level_exp_round_trip_and_defaults() {
        // level/exp ride the save when a levels block produced them…
        let path = save_path("levels");
        let mut save = base_save();
        save.party = Some(vec![PartyMemberSave {
            id: "aria".to_string(),
            hp: 63,
            mp: 21,
            status: None,
            level: 2,
            level_explicit: true,
            exp: 3,
            equipment: HashMap::new(),
        }]);
        save.write(&path).expect("write");
        let loaded = GameSave::load(&path).expect("save loads");
        let aria = &loaded.party.expect("party")[0];
        assert_eq!((aria.level, aria.exp), (2, 3));
        let _ = std::fs::remove_file(&path);

        // …and a member WITHOUT the fields (an older save shape) reads as
        // level 1 / 0 EXP — no version bump needed.
        let path = save_path("levelsdefault");
        std::fs::write(
            &path,
            r#"{
  "version": 3,
  "map": "Town",
  "player": { "x": 1, "y": 2 },
  "party": [{ "id": "aria", "hp": 32, "mp": 20 }]
}"#,
        )
        .unwrap();
        let loaded = GameSave::load(&path).expect("save without level/exp loads");
        let aria = &loaded.party.expect("party")[0];
        assert_eq!((aria.level, aria.exp), (1, 0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn player_level_round_trip_and_default() {
        // A non-zero elevation level rides the save…
        let path = save_path("playerlevel");
        let mut save = base_save();
        save.player.level = 2;
        save.write(&path).expect("write");
        let loaded = GameSave::load(&path).expect("save loads");
        assert_eq!(loaded.player.level, 2);
        let _ = std::fs::remove_file(&path);

        // …and a save without the field (the older shape) reads as ground.
        let path = save_path("playerleveldefault");
        std::fs::write(
            &path,
            r#"{ "version": 3, "map": "Town", "player": { "x": 1, "y": 2 } }"#,
        )
        .unwrap();
        let loaded = GameSave::load(&path).expect("save without level loads");
        assert_eq!(loaded.player.level, 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn future_version_is_a_fresh_boot() {
        let path = save_path("v99");
        std::fs::write(
            &path,
            r#"{ "version": 99, "map": "Town", "player": { "x": 0, "y": 0 } }"#,
        )
        .unwrap();
        assert!(GameSave::load(&path).is_none(), "version 99 ⇒ fresh boot");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn corrupt_save_is_a_fresh_boot() {
        let path = save_path("corrupt");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(GameSave::load(&path).is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn resolve_bundle_save_path_falls_back_when_dir_unwritable() {
        let vs_slug = slugify_project_name("Vertical Slice!");
        assert!(vs_slug.starts_with("vertical-slice-"), "{vs_slug}");
        // Distinct ASCII titles that normalize to the same words must NOT collide
        // on the same fallback user-data save directory!
        assert_ne!(
            slugify_project_name("Moon Vale"),
            slugify_project_name("Moon-Vale")
        );
        assert_ne!(
            slugify_project_name("MoonVale"),
            slugify_project_name("moonvale")
        );
        // Distinct non-ASCII / CJK game names must produce distinct deterministic slugs
        // rather than colliding on a shared `"dotzuki-game"` save directory.
        let cjk_a = slugify_project_name("月见山谷");
        let cjk_b = slugify_project_name("仙侠奇缘");
        assert_ne!(cjk_a, cjk_b);
        assert_eq!(cjk_a, slugify_project_name("  月见山谷  "));
        assert!(cjk_a.starts_with("dotzuki-game-"), "{cjk_a}");
        let mixed_a = slugify_project_name("Project 月");
        let mixed_b = slugify_project_name("Project 星");
        assert_ne!(mixed_a, mixed_b);
        assert!(mixed_a.starts_with("project-"), "{mixed_a}");

        let writable_dir =
            std::env::temp_dir().join(format!("dotzuki-save-writable-{}", std::process::id()));
        std::fs::create_dir_all(&writable_dir).unwrap();
        let resolved = resolve_bundle_save_path(&writable_dir, "Vertical Slice!");
        assert_eq!(resolved, writable_dir.join(DEFAULT_SAVE_FILE));
        let _ = std::fs::remove_dir_all(&writable_dir);

        // Non-existent / unwritable bundle directory falls back to user data dir.
        let missing = Path::new("/nonexistent-dotzuki-readonly-bundle-dir/sub");
        let fallback = resolve_bundle_save_path(missing, "Vertical Slice!");
        let expected_unix = format!("dotzuki/{vs_slug}/.dotzuki-save.json");
        let expected_win = format!("dotzuki\\{vs_slug}\\.dotzuki-save.json");
        assert!(
            fallback.to_string_lossy().contains(&expected_unix)
                || fallback.to_string_lossy().contains(&expected_win),
            "unexpected fallback path: {}",
            fallback.display()
        );
    }
}
