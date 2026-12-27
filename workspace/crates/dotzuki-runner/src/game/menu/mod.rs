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

// Fragments included flat into the `game::menu` module scope.
include!("types.rs");
include!("labels.rs");
include!("info.rs");
include!("shared.rs");
include!("start_menu_actions.rs");
include!("start_menu_view.rs");
include!("shop.rs");
