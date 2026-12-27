//! Classic JRPG screen widgets built on [`crate::Painter`].

/// Overworld inventory bag screen widget.
pub mod bag;
/// In-battle item selection bag widget.
pub mod battle_bag;
/// In-battle root action menu (Fight / Party / Bag / Run).
pub mod battle_main;
/// In-battle move/skill selection menu widget.
pub mod battle_move;
/// In-battle party switch screen widget.
pub mod battle_party;
/// In-battle narration text box widget.
pub mod battle_text;
/// Monster/bestiary encyclopedia list and detail widget.
pub mod dex;
mod dialog;
mod flex_menu;
/// Title / Start-menu vertical list widget.
pub mod main_menu_or_start;
/// Shop (buy / sell / quantity / confirmation) widgets.
pub mod mart;
/// Character naming keyboard grid widget.
pub mod naming_screen;
/// Settings / options menu widget.
pub mod options_menu;
/// Overworld party status list widget.
pub mod party_list;
/// Intro speech and preset-name choice widget.
pub mod prof_speech;
/// Save-file slot summary and confirmation widget.
pub mod save_menu;
/// Character stats and move-summary screen widget.
pub mod stats_screen;
mod yes_no;

pub use bag::{draw_bag, BagData, BagItemEntry};
pub use battle_bag::draw_battle_bag;
pub use battle_main::{draw_battle_main, BattleMainData};
pub use battle_move::{draw_move_menu, MoveEntry, MoveMenuData};
pub use battle_party::{draw_battle_party, BattlePartyData, BattlePartyEntry};
pub use battle_text::draw_battle_text;
pub use dex::{draw_dex, DexEntry};
pub use dialog::{draw_dialog, draw_dialog_styled, wrap_lines};
pub use flex_menu::{clamp, draw_flex_menu, FlexMenuState};
pub use main_menu_or_start::{draw_list_menu, ListMenuData};
pub use mart::{
    draw_mart_confirm, draw_mart_items, draw_mart_main, draw_mart_message, draw_mart_quantity,
    draw_mart_result, MartConfirmData, MartItemEntry, MartItemsData, MartMainData, MartMessageData,
    MartQuantityData, MartResultData,
};
pub use naming_screen::{draw_naming_screen, NamingScreenData, NamingScreenRow};
pub use options_menu::{draw_options_menu, OptionEntry, OptionsMenuData};
pub use party_list::{draw_party_list, PartyListData, PartyMemberEntry};
pub use prof_speech::{draw_name_choice, draw_prof_speech_phase};
pub use save_menu::{draw_save_menu, SaveEntry, SaveMenuData};
pub use stats_screen::{draw_stats_screen, MoveSummary, StatValue, StatsData};
pub use yes_no::draw_yes_no;
