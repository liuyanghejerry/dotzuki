//! Boot Title Screen (`New Game` / `Continue` / `Options`), dialogue portraits,
//! default SFX cue resolution, and overworld weather & ambient tint rendering.

use dotzuki_engine::render::{FrameBuffer, Rgba};
use dotzuki_renderer::embedded_font;
use dotzuki_renderer::input::{GbButton, InputState};
use dotzuki_renderer::layout_engine::types::DataValue;

use super::system_ui::SystemScreenSlot;
use super::{dialog_area_for, draw_textbox_themed, Mode, RunnerGame};
use crate::battle::{blend_pixel, draw_panel_themed, get_str, text, BattleSprite};
use crate::manifest::DEFAULT_START_MONEY;
use crate::vfs::join_path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TitleSubView {
    Root,
    ContinueSlots,
    NewGameOverwriteSlots,
    ConfirmOverwrite { slot: usize },
    Options,
}

pub(crate) struct TitleState {
    pub view: TitleSubView,
    pub cursor: usize,
    pub bg: Option<BattleSprite>,
    pub note: Option<String>,
    /// Cached save-slot metadata so idle title frames do not re-read disk saves.
    pub slots: Vec<crate::save::SaveSlotMeta>,
    /// `false` when booted with `--fresh` (`RunnerOptions::fresh`): suppresses
    /// offering/defaulting to `Continue` while still preserving overwrite
    /// protection against occupied disk save slots.
    pub allow_continue: bool,
}

impl RunnerGame {
    /// Logical viewport dimensions `(width, height)` configured for this game
    /// (`game.screenWidth` × `game.screenHeight`, defaulting to `320×240`).
    pub fn screen_size(&self) -> (u32, u32) {
        (self.screen_w, self.screen_h)
    }

    /// Current UI/story language (`"en"` or `"zh"`).
    pub fn lang(&self) -> &str {
        &self.lang
    }

    /// Switch the active UI/story language (e.g. `"en"`, `"zh"`).
    pub fn set_lang(&mut self, lang: &str) {
        let trimmed = lang.trim();
        let next_lang = if trimmed.is_empty() {
            "en".to_string()
        } else {
            trimmed.to_string()
        };
        self.lang = next_lang.clone();
        if let Some(vm) = self.active_scene_vm_mut() {
            vm.set_lang(&next_lang);
        }
        match &mut self.mode {
            Mode::Menu(s) => s.party_cache = None,
            Mode::Battle(s) => s.battle.set_lang(&next_lang),
            _ => {}
        }
        self.retained.invalidate();
        self.invalidate_overlay();
        if self.panel.is_some() {
            self.refresh_panel(true);
        }
    }

    /// Whether the boot Title Screen currently owns input.
    pub fn in_title_screen(&self) -> bool {
        matches!(self.mode, Mode::Title(_))
    }

    /// Menu rows currently displayed on the boot Title Screen (`None` once in-game).
    pub fn title_lines(&self) -> Option<Vec<String>> {
        match &self.mode {
            Mode::Title(s) => Some(self.title_lines_for(s)),
            _ => None,
        }
    }

    /// Active visual overworld weather (`"rain"`, `"snow"`, `"sandstorm"`), if any.
    pub fn overworld_weather(&self) -> Option<&str> {
        self.overworld_weather.as_deref()
    }

    /// Active visual ambient tint color overlay, if any.
    pub fn ambient_tint(&self) -> Option<Rgba> {
        self.ambient_tint
    }

    /// Active dialogue portrait key currently rendered beside the dialogue box, if any.
    pub fn active_portrait(&self) -> Option<&str> {
        match &self.mode {
            Mode::Text(s) => s.portrait.as_deref(),
            _ => None,
        }
    }

    /// Play an optional default UI/battle SFX cue (`"cursor"`, `"confirm"`,
    /// `"cancel"`, `"hit"`, `"heal"`, `"level_up"`). Checks `manifest.game.sfx`
    /// overrides first, then `data/audio/<cue>` and `data/audio/sfx/<cue>`.
    /// Silent no-op when the project ships no matching track.
    pub(crate) fn play_sfx_cue(&mut self, cue: &str) {
        if self.audio.is_empty() {
            return;
        }
        let mapped = self
            .project
            .manifest()
            .game
            .as_ref()
            .and_then(|g| g.sfx.as_ref())
            .and_then(|m| m.get(cue))
            .cloned();
        if let Some(id) = mapped {
            if self.audio.has_track(&id) {
                self.audio.play_sound(&id);
                return;
            }
        }
        if self.audio.has_track(cue) {
            self.audio.play_sound(cue);
            return;
        }
        let prefixed = format!("sfx/{cue}");
        if self.audio.has_track(&prefixed) {
            self.audio.play_sound(&prefixed);
        }
    }

    pub(crate) fn load_title_bg(&self) -> Option<BattleSprite> {
        let gfx_root = self.project.gfx_root_rel();
        let mut bg_candidates = Vec::new();
        if let Some(cfg_bg) = self
            .project
            .manifest()
            .activities
            .iter()
            .find(|a| a.kind == "title-screen")
            .and_then(|a| a.config.get("bgImage"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            bg_candidates.push(join_path("", cfg_bg));
            bg_candidates.push(join_path(&gfx_root, cfg_bg));
        }
        bg_candidates.push(join_path(&gfx_root, "title.png"));
        bg_candidates.push(join_path(&gfx_root, "title/background.png"));
        bg_candidates.push(join_path(&gfx_root, "ui/title.png"));

        bg_candidates.into_iter().find_map(|p| {
            self.project
                .files()
                .read_bytes(&p)
                .ok()
                .and_then(|b| BattleSprite::from_png_bytes(&b, Some(1)).ok())
        })
    }

    pub(crate) fn open_title_screen(&mut self, fresh: bool) {
        let bg = self.load_title_bg();

        let title_track = self
            .project
            .manifest()
            .game
            .as_ref()
            .and_then(|g| g.title_music.clone())
            .or_else(|| self.audio.has_track("title").then(|| "title".to_string()))
            .or_else(|| {
                self.audio
                    .has_track("music/title")
                    .then(|| "music/title".to_string())
            })
            .or_else(|| {
                self.project
                    .entry_map()
                    .ok()
                    .and_then(|id| self.project.load_map(&id).ok())
                    .and_then(|m| m.music().map(str::to_string))
            });
        if let Some(track) = title_track {
            if self.audio.has_track(&track) {
                self.audio.play_music(&track);
            }
        }

        let slots = self.save_slots();
        let allow_continue = !fresh;
        let can_continue = allow_continue && slots.iter().any(|s| s.occupied);
        self.mode = Mode::Title(Box::new(TitleState {
            view: TitleSubView::Root,
            // Default to `Continue` (index 1) whenever continuation is enabled
            // and a save exists so a blind confirm never accidentally starts a
            // fresh game over prior progress.
            cursor: usize::from(can_continue),
            bg,
            note: None,
            slots,
            allow_continue,
        }));
        self.retained.invalidate();
    }

    /// Refresh cached save-slot availability on an active Title Screen after
    /// staging an external host save at boot.
    pub(crate) fn refresh_title_slots(&mut self) {
        let slots = self.save_slots();
        if let Mode::Title(state) = &mut self.mode {
            let can_continue = state.allow_continue && slots.iter().any(|s| s.occupied);
            state.slots = slots;
            if state.view == TitleSubView::Root {
                state.cursor = usize::from(can_continue);
            }
            self.retained.invalidate();
            self.invalidate_overlay();
            if self.panel.is_some() {
                self.refresh_panel(true);
            }
        }
    }

    pub(crate) fn title_slot_labels(&self, slots: &[crate::save::SaveSlotMeta]) -> Vec<String> {
        let zh = self.lang == "zh";
        let empty = if zh { "（空）" } else { "(empty)" };
        let unusable = if zh {
            "（不兼容存档）"
        } else {
            "(incompatible save)"
        };
        slots
            .iter()
            .map(|meta| {
                let n = meta.slot + 1;
                if !meta.occupied {
                    return if meta.file_exists {
                        format!("{n}: {unusable}")
                    } else {
                        format!("{n}: {empty}")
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

    pub(crate) fn title_lines_for(&self, state: &TitleState) -> Vec<String> {
        let zh = self.lang == "zh";
        let can_continue = state.allow_continue && state.slots.iter().any(|s| s.occupied);
        match state.view {
            TitleSubView::Root => {
                let mut rows = vec![if zh {
                    "新游戏".to_string()
                } else {
                    "New Game".to_string()
                }];
                if can_continue {
                    rows.push(if zh {
                        "继续游戏".to_string()
                    } else {
                        "Continue".to_string()
                    });
                }
                rows.push(if zh {
                    "设置".to_string()
                } else {
                    "Options".to_string()
                });
                rows
            }
            TitleSubView::ContinueSlots | TitleSubView::NewGameOverwriteSlots => {
                self.title_slot_labels(&state.slots)
            }
            TitleSubView::ConfirmOverwrite { slot } => {
                let n = slot + 1;
                if zh {
                    vec!["取消".to_string(), format!("覆盖槽位 {n}")]
                } else {
                    vec!["Cancel".to_string(), format!("Overwrite Slot {n}")]
                }
            }
            TitleSubView::Options => {
                let bgm_pct = (self.audio.bgm_volume() * 100.0).round() as u32;
                let sfx_pct = (self.audio.sfx_volume() * 100.0).round() as u32;
                if zh {
                    vec![
                        format!("音乐音量: {bgm_pct}%"),
                        format!("音效音量: {sfx_pct}%"),
                        "语言: 中文".to_string(),
                        "返回".to_string(),
                    ]
                } else {
                    vec![
                        format!("BGM Volume: {bgm_pct}%"),
                        format!("SFX Volume: {sfx_pct}%"),
                        "Language: English".to_string(),
                        "Back".to_string(),
                    ]
                }
            }
        }
    }

    pub(crate) fn update_title(&mut self, mut state: TitleState, input: &InputState) {
        if state.note.is_some() {
            if input.is_just_pressed(GbButton::A) || input.is_just_pressed(GbButton::B) {
                self.play_sfx_cue("cancel");
                state.note = None;
            }
            self.mode = Mode::Title(Box::new(state));
            return;
        }
        let rows = self.title_lines_for(&state);
        let n = rows.len().max(1);
        if input.is_just_pressed(GbButton::Up) {
            state.cursor = (state.cursor + n - 1) % n;
            self.play_sfx_cue("cursor");
        } else if input.is_just_pressed(GbButton::Down) {
            state.cursor = (state.cursor + 1) % n;
            self.play_sfx_cue("cursor");
        }

        let confirmed =
            input.is_just_pressed(GbButton::A) || input.is_just_pressed(GbButton::Start);
        let cancelled = input.is_just_pressed(GbButton::B);

        match state.view {
            TitleSubView::Root => {
                if confirmed {
                    let can_continue =
                        state.allow_continue && state.slots.iter().any(|s| s.occupied);
                    let pick = state.cursor % n;
                    if pick == 0 {
                        self.play_sfx_cue("confirm");
                        state.slots = self.save_slots();
                        if self.external_saves {
                            if state
                                .slots
                                .first()
                                .is_some_and(|s| s.occupied || s.file_exists)
                            {
                                state.view = TitleSubView::ConfirmOverwrite { slot: 0 };
                                // Default cursor to `Cancel` (0) so double-tapping never
                                // overwrites the staged external save without moving Down first.
                                state.cursor = 0;
                            } else if self.boot_new_game_from_title(0).is_ok() {
                                self.play_sfx_cue("confirm");
                                return;
                            } else {
                                self.fail_new_game_on_title(&mut state);
                            }
                        } else {
                            // Only auto-select a slot when NO file exists on disk for it;
                            // incompatible/corrupt save files still require explicit
                            // overwrite confirmation rather than being silently destroyed.
                            if let Some(empty_slot) = state
                                .slots
                                .iter()
                                .position(|s| !s.occupied && !s.file_exists)
                            {
                                if self.boot_new_game_from_title(empty_slot).is_ok() {
                                    self.play_sfx_cue("confirm");
                                    return;
                                }
                                self.fail_new_game_on_title(&mut state);
                            } else {
                                // Every save slot is occupied: ask which slot to overwrite
                                // (with a follow-up confirmation) before enabling autosaves.
                                state.view = TitleSubView::NewGameOverwriteSlots;
                                state.cursor = 0;
                            }
                        }
                    } else if can_continue && pick == 1 {
                        if self.external_saves {
                            if self.load_from_slot(0) {
                                self.play_sfx_cue("confirm");
                                return;
                            }
                            state.slots = self.save_slots();
                            self.play_sfx_cue("cancel");
                            state.note = Some(if self.lang == "zh" {
                                "该存档不可用。".to_string()
                            } else {
                                "Saved game is unavailable.".to_string()
                            });
                        } else {
                            self.play_sfx_cue("confirm");
                            state.slots = self.save_slots();
                            let first_occ =
                                state.slots.iter().position(|s| s.occupied).unwrap_or(0);
                            state.view = TitleSubView::ContinueSlots;
                            state.cursor = first_occ;
                        }
                    } else {
                        self.play_sfx_cue("confirm");
                        state.view = TitleSubView::Options;
                        state.cursor = 0;
                    }
                }
            }
            TitleSubView::NewGameOverwriteSlots => {
                if cancelled {
                    self.play_sfx_cue("cancel");
                    state.view = TitleSubView::Root;
                    state.cursor = 0;
                } else if confirmed {
                    let slot = state.cursor % crate::save::SAVE_SLOTS;
                    self.play_sfx_cue("confirm");
                    state.view = TitleSubView::ConfirmOverwrite { slot };
                    // Default cursor to `Cancel` (0) so double-tapping never
                    // overwrites an occupied save without moving Down first.
                    state.cursor = 0;
                }
            }
            TitleSubView::ConfirmOverwrite { slot } => {
                if cancelled {
                    self.play_sfx_cue("cancel");
                    if self.external_saves {
                        state.view = TitleSubView::Root;
                        state.cursor = usize::from(
                            state.allow_continue && state.slots.iter().any(|s| s.occupied),
                        );
                    } else {
                        state.view = TitleSubView::NewGameOverwriteSlots;
                        state.cursor = slot;
                    }
                } else if confirmed {
                    if state.cursor % 2 == 1 {
                        if self.boot_new_game_from_title(slot).is_ok() {
                            self.play_sfx_cue("confirm");
                            return;
                        }
                        self.fail_new_game_on_title(&mut state);
                    } else {
                        self.play_sfx_cue("cancel");
                        if self.external_saves {
                            state.view = TitleSubView::Root;
                            state.cursor = usize::from(
                                state.allow_continue && state.slots.iter().any(|s| s.occupied),
                            );
                        } else {
                            state.view = TitleSubView::NewGameOverwriteSlots;
                            state.cursor = slot;
                        }
                    }
                }
            }
            TitleSubView::ContinueSlots => {
                if cancelled {
                    self.play_sfx_cue("cancel");
                    state.view = TitleSubView::Root;
                    state.cursor =
                        usize::from(state.allow_continue && state.slots.iter().any(|s| s.occupied));
                } else if confirmed {
                    let slot = state.cursor % crate::save::SAVE_SLOTS;
                    if self.load_from_slot(slot) {
                        self.play_sfx_cue("confirm");
                        return;
                    }
                    state.slots = self.save_slots();
                    self.play_sfx_cue("cancel");
                    state.note = Some(if self.lang == "zh" {
                        "该槽位不可用或为空。".to_string()
                    } else {
                        "That slot is empty or unavailable.".to_string()
                    });
                }
            }
            TitleSubView::Options => {
                if cancelled {
                    self.play_sfx_cue("cancel");
                    state.view = TitleSubView::Root;
                    state.cursor =
                        usize::from(state.allow_continue && state.slots.iter().any(|s| s.occupied));
                } else {
                    let left = input.is_just_pressed(GbButton::Left);
                    let right = input.is_just_pressed(GbButton::Right);
                    match state.cursor % 4 {
                        0 if left || right || confirmed => {
                            let cur = self.audio.bgm_volume();
                            let next = if left || right {
                                let step = if right { 0.1 } else { -0.1 };
                                (((cur + step) * 10.0).round() / 10.0).clamp(0.0, 1.0)
                            } else {
                                // Touch/confirm tap cycles 100% → 0% → 20% → 40% → 60% → 80% → 100%
                                let pct = (cur * 100.0).round() as u32;
                                if pct >= 100 {
                                    0.0
                                } else {
                                    (pct + 20).min(100) as f32 / 100.0
                                }
                            };
                            self.audio.set_bgm_volume(next);
                            self.play_sfx_cue(if confirmed && !left && !right {
                                "confirm"
                            } else {
                                "cursor"
                            });
                        }
                        1 if left || right || confirmed => {
                            let cur = self.audio.sfx_volume();
                            let next = if left || right {
                                let step = if right { 0.1 } else { -0.1 };
                                (((cur + step) * 10.0).round() / 10.0).clamp(0.0, 1.0)
                            } else {
                                let pct = (cur * 100.0).round() as u32;
                                if pct >= 100 {
                                    0.0
                                } else {
                                    (pct + 20).min(100) as f32 / 100.0
                                }
                            };
                            self.audio.set_sfx_volume(next);
                            self.play_sfx_cue(if confirmed && !left && !right {
                                "confirm"
                            } else {
                                "cursor"
                            });
                        }
                        2 if left || right || confirmed => {
                            let next = if self.lang == "zh" { "en" } else { "zh" };
                            self.set_lang(next);
                            self.play_sfx_cue("confirm");
                        }
                        3 if confirmed => {
                            self.play_sfx_cue("cancel");
                            state.view = TitleSubView::Root;
                            state.cursor = usize::from(
                                state.allow_continue && state.slots.iter().any(|s| s.occupied),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
        self.mode = Mode::Title(Box::new(state));
    }

    fn fail_new_game_on_title(&mut self, state: &mut TitleState) {
        self.play_sfx_cue("cancel");
        state.slots = self.save_slots();
        state.view = TitleSubView::Root;
        state.cursor = usize::from(state.allow_continue && state.slots.iter().any(|s| s.occupied));
        state.note = Some(if self.lang == "zh" {
            "无法启动新游戏：入口地图加载失败。".to_string()
        } else {
            "Cannot start new game: entry failed to load.".to_string()
        });
    }

    pub(crate) fn boot_new_game_from_title(&mut self, slot: usize) -> Result<(), String> {
        let start_money = self
            .project
            .manifest()
            .shop
            .as_ref()
            .map(|s| s.start_money)
            .unwrap_or(DEFAULT_START_MONEY);
        // Validate and preload the destination map (or entry scene for genuinely
        // map-less dialogue projects) BEFORE clearing `external_save` or any live
        // progress so a broken entry map leaves the Title Screen and `Continue`
        // save completely intact.
        let has_configured_entry_map = self
            .project
            .manifest()
            .game
            .as_ref()
            .and_then(|g| g.entry_map.as_deref())
            .is_some_and(|s| !s.trim().is_empty());
        let preflight = if has_configured_entry_map || !self.project.map_ids().is_empty() {
            let map_id = self.project.entry_map().map_err(|e| {
                log::error!("title New Game failed to resolve entry map: {e:#}");
                format!("{e:#}")
            })?;
            let map = self.project.load_map(&map_id).map_err(|e| {
                log::error!("title New Game failed to load '{map_id}': {e:#}");
                format!("{e:#}")
            })?;
            Ok(Some(map))
        } else {
            self.preflight_dialogue_new_game(start_money).map(|_| None)
        }?;

        self.audio.clear_bgm_stack();
        self.external_save = None;
        self.external_save_present = false;
        self.active_scene = None;
        self.active_storyline = None;
        self.active_storyline_failed = false;
        self.completed_storylines.clear();
        self.flags = std::rc::Rc::default();
        self.vars.clear();
        self.party_state = None;
        self.party_roster = None;
        self.inventory = None;
        self.object_states.clear();
        self.mounted_ui.clear();
        self.pending_scenes.clear();
        self.opening_dispatch_pending = false;
        self.pending_whiteout = false;
        self.pending_weather = None;
        self.overworld_weather = None;
        self.scripted_weather = None;
        self.ambient_tint = None;
        self.scripted_ambient_tint = None;
        self.heal_point = None;
        self.overworld_rng = None;
        self.battle_count = 0;
        self.play_time_base_secs = 0;
        self.frame_count = 0;
        self.active_save_slot = slot % crate::save::SAVE_SLOTS;
        self.money = start_money;

        if let Some(map) = preflight {
            self.install_boot_map(map);
            self.mode = Mode::Overworld;
            self.dispatch_opening();
        } else {
            self.audio.stop_music();
            let scene = self
                .project
                .entry_scene_name()
                .expect("preflighted entry scene")
                .to_string();
            if !self.activate(&scene, "main") {
                self.mode = Mode::Idle;
            }
        }
        Ok(())
    }

    pub(crate) fn draw_title(&self, fb: &mut FrameBuffer, state: &TitleState) {
        let sw = fb.width();
        let sh = fb.height();
        let theme = self.project.ui_theme();
        let rows = self.title_lines_for(state);

        // 1. Always paint the title background first (`gfx/title.png` or the
        //    procedural twilight backdrop) so custom `Title.gui` layouts draw
        //    transparently on top, matching dotzuki-editor's TitleActivity.
        if let Some(bg) = &state.bg {
            fb.fill_rect(0, 0, sw, sh, Rgba::rgb(0x10, 0x12, 0x22));
            blit_scaled_image(fb, bg, 0, 0, sw, sh);
        } else {
            draw_procedural_title_backdrop(fb, self.frame_count);
        }

        // 2. Custom `Title` / `title.gui` layout overlay when present.
        let custom_title = self
            .project
            .system_ui()
            .system_screen(SystemScreenSlot::Title);
        let mut drew_custom_title = false;
        let mut custom_title_has_list = false;
        let mut custom_title_binds_note = false;
        if let Some(cached) = custom_title {
            let mut ctx = self.ui_context(&serde_json::Map::new());
            ctx.set(
                "title",
                DataValue::Str(self.project.manifest().name.clone()),
            );
            ctx.set("cursor", DataValue::Int(state.cursor as i64));
            let items_list: Vec<DataValue> = rows.iter().cloned().map(DataValue::Str).collect();
            ctx.set("items", DataValue::List(items_list.clone()));
            ctx.set("options", DataValue::List(items_list));
            let view_str = match state.view {
                TitleSubView::Root => "root",
                TitleSubView::ContinueSlots => "continue_slots",
                TitleSubView::NewGameOverwriteSlots => "new_game_slots",
                TitleSubView::ConfirmOverwrite { .. } => "confirm_overwrite",
                TitleSubView::Options => "options",
            };
            ctx.set("view", DataValue::Str(view_str.to_string()));
            ctx.set("is_root", DataValue::Bool(state.view == TitleSubView::Root));
            ctx.set(
                "note",
                DataValue::Str(state.note.clone().unwrap_or_default()),
            );
            ctx.set("has_note", DataValue::Bool(state.note.is_some()));
            if self.render_cached_gui(fb, cached, &ctx) {
                drew_custom_title = true;
                custom_title_has_list = cached.has_visible_list(&ctx);
                custom_title_binds_note = cached.binds_note;
            }
        }

        let row_h = if sh < 160 { 12u32 } else { 16u32 };
        let pad_v = if sh < 160 { 10u32 } else { 16u32 };
        let box_h = (rows.len() as u32 * row_h + pad_v).min(sh.saturating_sub(8));

        let title = &self.project.manifest().name;
        let scale = if sh >= 160 && embedded_font::measure_text_scaled(title, 2) + 24 <= sw {
            2
        } else {
            1
        };
        let plate_h = 14 * scale + 10;
        let max_ty = sh.saturating_sub(box_h + plate_h + 12).max(6);
        let ty = (sh / 6).clamp(6, max_ty);

        // 3. Built-in game title banner across the upper screen (skipped when a
        //    custom `Title.gui` already rendered).
        if !drew_custom_title {
            let tw = embedded_font::measure_text_scaled(title, scale);
            let tx = sw.saturating_sub(tw) / 2;
            let plate_x = tx.saturating_sub(12);
            let plate_w = (tw + 24).min(sw.saturating_sub(plate_x));
            for py in ty.saturating_sub(5)..(ty + plate_h - 5).min(sh) {
                for px in plate_x..(plate_x + plate_w).min(sw) {
                    blend_pixel(fb, px, py, Rgba::new(0x0E, 0x12, 0x24, 155));
                }
            }
            let title_col = if theme.is_custom {
                theme.panel_accent
            } else {
                Rgba::rgb(0xFF, 0xE6, 0x80)
            };
            embedded_font::draw_text_scaled(
                title,
                tx + scale,
                ty + scale,
                scale,
                Rgba::rgb(0x10, 0x10, 0x1C),
                fb,
            );
            embedded_font::draw_text_scaled(title, tx, ty, scale, title_col, fb);
        }

        if self.touch_ui && self.panel.is_some() {
            return;
        }
        if self.touch_ui {
            if let Some(note) = &state.note {
                self.draw_textbox_with_portrait(fb, note, None);
            }
            return;
        }
        if custom_title_has_list {
            if !custom_title_binds_note {
                if let Some(note) = &state.note {
                    self.draw_textbox_with_portrait(fb, note, None);
                }
            }
            return;
        }

        // 4. Interactive centered menu box (rendered when no `Title.gui` exists,
        //    or when `Title.gui` is header/logo-only without a `list` widget).
        let widest = rows
            .iter()
            .map(|r| embedded_font::measure_text(r))
            .max()
            .unwrap_or(80);
        let max_box_w = sw.saturating_sub(16).max(64).min(sw);
        let min_box_w = 136.min(max_box_w);
        let box_w = (widest + 36).clamp(min_box_w, max_box_w);
        let box_x = sw.saturating_sub(box_w) / 2;
        let margin_bottom = if sh < 160 { 8u32 } else { 24u32 };
        let min_box_y = (ty + plate_h + 4).min(sh.saturating_sub(box_h + 4));
        let box_y = sh.saturating_sub(box_h + margin_bottom).max(min_box_y);
        draw_panel_themed(fb, box_x, box_y, box_w, box_h, theme);
        let top_inset = pad_v / 2 + 1;
        let sel_col = if theme.is_custom {
            theme.panel_accent
        } else {
            Rgba::rgb(0xFF, 0xE6, 0x80)
        };
        let row_col = if theme.is_custom {
            theme.panel_ink
        } else {
            Rgba::rgb(0xE8, 0xEC, 0xF4)
        };
        for (i, row) in rows.iter().enumerate() {
            let ry = box_y + top_inset + i as u32 * row_h;
            let selected = i == state.cursor % rows.len().max(1);
            let col = if selected { sel_col } else { row_col };
            if selected {
                embedded_font::draw_char('▶', box_x + 10, ry, col, fb);
            }
            text(fb, row, box_x + 22, ry, col);
        }

        if !(drew_custom_title && custom_title_binds_note) {
            if let Some(note) = &state.note {
                self.draw_textbox_with_portrait(fb, note, None);
            }
        }
    }

    // ── Dialogue portraits ──────────────────────────────────────────────────

    /// Resolve an explicit `@speaker(..., portrait = "id")` / `setPortrait("id")`
    /// or a speaker-name fallback (`"Aria: ..."` → `gfx/portraits/aria.png` or
    /// party record `"portrait"` field), returning `Some(cache_key)` iff a real
    /// PNG exists and decodes.
    pub(crate) fn resolve_dialogue_portrait(
        &mut self,
        explicit: Option<String>,
        dialogue_text: &str,
    ) -> Option<String> {
        let candidate_id = match explicit {
            Some(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return None;
                }
                if let Some(cached) = self.portraits.get(trimmed) {
                    return cached.is_some().then(|| trimmed.to_string());
                }
                Some(trimmed.to_string())
            }
            None => {
                let (speaker_raw, _) = dialogue_text.split_once(": ")?;
                let speaker = speaker_raw.trim();
                if speaker.is_empty() || speaker.len() > 32 {
                    return None;
                }
                if let Some(cached_id) = self.speaker_portraits.get(speaker) {
                    let id = cached_id.as_ref()?;
                    if let Some(cached) = self.portraits.get(id) {
                        return cached.is_some().then(|| id.clone());
                    }
                    Some(id.clone())
                } else {
                    let inferred = self.infer_speaker_portrait_id(speaker);
                    self.speaker_portraits
                        .insert(speaker.to_string(), inferred.clone());
                    inferred
                }
            }
        }?;
        if let Some(cached) = self.portraits.get(&candidate_id) {
            return cached.is_some().then_some(candidate_id);
        }
        let sprite = self.load_portrait_png(&candidate_id);
        let hit = sprite.is_some();
        self.portraits.insert(candidate_id.clone(), sprite);
        hit.then_some(candidate_id)
    }

    fn infer_speaker_portrait_id(&self, speaker: &str) -> Option<String> {
        // Check party table records for a matching `name` or `id` with a `portrait` field.
        if let Some(party_ref) = self
            .project
            .manifest()
            .battle
            .as_ref()
            .and_then(|b| b.party.as_ref())
        {
            if let Some(dir) = self.project.table_dir_rel(&party_ref.table) {
                for id in self.project.records.ids(&dir).iter() {
                    if let Ok(rec) = self.project.records.read(&dir, id) {
                        let rec_name = get_str(&rec, "name").unwrap_or(id);
                        if rec_name.eq_ignore_ascii_case(speaker)
                            || id.eq_ignore_ascii_case(speaker)
                        {
                            if let Some(p) = get_str(&rec, "portrait")
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                return Some(p.to_string());
                            }
                            return Some(id.clone());
                        }
                    }
                }
            }
        }
        let slug = speaker.to_ascii_lowercase().replace(' ', "_");
        (!slug.is_empty()).then_some(slug)
    }

    pub(crate) fn load_portrait_png(&self, raw: &str) -> Option<BattleSprite> {
        let gfx_root = self.project.gfx_root_rel();
        let clean = raw.trim().trim_start_matches("./").trim_start_matches('/');
        let has_png = clean.to_ascii_lowercase().ends_with(".png");
        let slug = clean.to_ascii_lowercase().replace('-', "_");
        let mut paths = Vec::new();
        if has_png {
            paths.push(clean.to_string());
            paths.push(join_path(&gfx_root, clean));
            paths.push(join_path(&gfx_root, &format!("portraits/{clean}")));
        } else {
            paths.push(join_path(&gfx_root, &format!("portraits/{clean}.png")));
            paths.push(join_path(&gfx_root, &format!("portraits/{slug}.png")));
            paths.push(join_path(&gfx_root, &format!("{clean}.png")));
        }
        for path in paths {
            if let Ok(bytes) = self.project.files().read_bytes(&path) {
                if let Ok(sprite) = BattleSprite::from_png_bytes(&bytes, Some(1)) {
                    return Some(sprite);
                }
            }
        }
        None
    }

    pub(crate) fn draw_portrait_badge(&self, fb: &mut FrameBuffer, key: &str) -> Option<u32> {
        let portrait = self.portraits.get(key)?.as_ref()?;
        let area = dialog_area_for(fb.width, fb.height);
        let box_y = area.ty * 8;
        let thumb_x = 10u32;
        let thumb_y = box_y + 6;
        let thumb_sz = 36u32;
        fb.fill_rect(
            thumb_x.saturating_sub(1),
            thumb_y.saturating_sub(1),
            thumb_sz + 2,
            thumb_sz + 2,
            Rgba::rgb(0x38, 0x38, 0x48),
        );
        fb.fill_rect(
            thumb_x,
            thumb_y,
            thumb_sz,
            thumb_sz,
            Rgba::rgb(0xE8, 0xE6, 0xDC),
        );
        blit_scaled_image(fb, portrait, thumb_x, thumb_y, thumb_sz, thumb_sz);
        Some(thumb_x + thumb_sz + 8)
    }

    pub(crate) fn draw_textbox_with_portrait(
        &self,
        fb: &mut FrameBuffer,
        page: &str,
        portrait_key: Option<&str>,
    ) {
        let valid_portrait =
            portrait_key.filter(|k| self.portraits.get(*k).is_some_and(Option::is_some));
        if !self.touch_ui {
            if let Some(cached) = self
                .project
                .system_ui()
                .system_screen(SystemScreenSlot::DialogBox)
            {
                let mut ctx = self.ui_context(&serde_json::Map::new());
                let mut lines_iter = page.lines();
                let line1 = lines_iter.next().unwrap_or("");
                let line2 = lines_iter.next().unwrap_or("");
                ctx.set("text", DataValue::Str(page.to_string()));
                ctx.set("line1", DataValue::Str(line1.to_string()));
                ctx.set("line2", DataValue::Str(line2.to_string()));
                ctx.set(
                    "portrait",
                    DataValue::Str(valid_portrait.unwrap_or("").to_string()),
                );
                ctx.set("has_portrait", DataValue::Bool(valid_portrait.is_some()));
                if self.render_cached_gui(fb, cached, &ctx) {
                    return;
                }
            }
        }

        let theme = self.project.ui_theme();
        let Some(key) = valid_portrait else {
            draw_textbox_themed(fb, page, theme);
            return;
        };

        // Draw empty dialogue frame first, then portrait thumbnail on left + text on right.
        draw_textbox_themed(fb, "", theme);
        let area = dialog_area_for(fb.width, fb.height);
        let box_y = area.ty * 8;
        let text_x = self.draw_portrait_badge(fb, key).unwrap_or(16);
        let mut text_y = box_y + 10;
        for line in page.lines() {
            embedded_font::draw_text(line, text_x, text_y, theme.box_ink, fb);
            text_y += 14;
        }
    }

    // ── Overworld weather & ambient tint ────────────────────────────────────

    pub(crate) fn draw_weather_and_tint(&self, fb: &mut FrameBuffer, origin: (i32, i32)) {
        let w = fb.width;
        let h = fb.height;
        if w == 0 || h == 0 {
            return;
        }

        if let Some(tint) = self.ambient_tint {
            apply_fullscreen_tint(fb, tint);
        }

        let Some(weather) = self.overworld_weather.as_deref() else {
            return;
        };
        let kind = weather.trim().to_ascii_lowercase();
        let cam = self.camera_pixels();
        let wx_base = cam.0 + origin.0;
        let wy_base = cam.1 + origin.1;
        let t = self.frame_count as i32;

        match kind.as_str() {
            "rain" | "storm" | "downpour" => {
                apply_fullscreen_tint(fb, Rgba::new(0x18, 0x28, 0x48, 36));
                let cell = 24i32;
                let gx0 = (wx_base - cell).div_euclid(cell);
                let gx1 = (wx_base + w as i32 + cell).div_euclid(cell);
                let gy0 = (wy_base - cell).div_euclid(cell);
                let gy1 = (wy_base + h as i32 + cell).div_euclid(cell);
                for gy in gy0..=gy1 {
                    for gx in gx0..=gx1 {
                        let seed = (gx.wrapping_mul(73_856_093) ^ gy.wrapping_mul(19_349_663))
                            .unsigned_abs();
                        let px_world = gx * cell + (seed % 19) as i32
                            - ((t * 2 + (seed % 17) as i32).rem_euclid(cell));
                        let py_world =
                            gy * cell + ((t * 5 + (seed / 7 % 23) as i32).rem_euclid(cell));
                        let sx = px_world - wx_base;
                        let sy = py_world - wy_base;
                        for k in 0..5i32 {
                            let rx = sx - k / 2;
                            let ry = sy + k;
                            if rx >= 0 && ry >= 0 && rx < w as i32 && ry < h as i32 {
                                blend_pixel(
                                    fb,
                                    rx as u32,
                                    ry as u32,
                                    Rgba::new(0xA8, 0xD4, 0xFF, 165),
                                );
                            }
                        }
                    }
                }
            }
            "snow" | "hail" | "blizzard" => {
                apply_fullscreen_tint(fb, Rgba::new(0xD8, 0xEC, 0xFF, 22));
                let cell = 28i32;
                let gx0 = (wx_base - cell).div_euclid(cell);
                let gx1 = (wx_base + w as i32 + cell).div_euclid(cell);
                let gy0 = (wy_base - cell).div_euclid(cell);
                let gy1 = (wy_base + h as i32 + cell).div_euclid(cell);
                for gy in gy0..=gy1 {
                    for gx in gx0..=gx1 {
                        let seed = (gx.wrapping_mul(83_492_791) ^ gy.wrapping_mul(29_712_150))
                            .unsigned_abs();
                        let sway = (((t + (seed % 31) as i32) / 6).rem_euclid(8) - 4).abs() - 2;
                        let px_world = gx * cell + (seed % 23) as i32 + sway;
                        let py_world = gy * cell + ((t + (seed / 5 % 27) as i32).rem_euclid(cell));
                        let sx = px_world - wx_base;
                        let sy = py_world - wy_base;
                        for (ox, oy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let (rx, ry) = (sx + ox, sy + oy);
                            if rx >= 0 && ry >= 0 && rx < w as i32 && ry < h as i32 {
                                blend_pixel(
                                    fb,
                                    rx as u32,
                                    ry as u32,
                                    Rgba::new(0xF8, 0xFC, 0xFF, 200),
                                );
                            }
                        }
                    }
                }
            }
            "sandstorm" | "sand" => {
                apply_fullscreen_tint(fb, Rgba::new(0xC8, 0x96, 0x48, 52));
                let cell = 22i32;
                let gx0 = (wx_base - cell).div_euclid(cell);
                let gx1 = (wx_base + w as i32 + cell).div_euclid(cell);
                let gy0 = (wy_base - cell).div_euclid(cell);
                let gy1 = (wy_base + h as i32 + cell).div_euclid(cell);
                for gy in gy0..=gy1 {
                    for gx in gx0..=gx1 {
                        let seed = (gx.wrapping_mul(41_943_019) ^ gy.wrapping_mul(67_108_859))
                            .unsigned_abs();
                        let px_world = gx * cell + ((t * 6 + (seed % 21) as i32).rem_euclid(cell));
                        let py_world = gy * cell + ((t + (seed / 3 % 19) as i32).rem_euclid(cell));
                        let sx = px_world - wx_base;
                        let sy = py_world - wy_base;
                        for ox in 0..3i32 {
                            let rx = sx + ox;
                            if rx >= 0 && sy >= 0 && rx < w as i32 && sy < h as i32 {
                                blend_pixel(
                                    fb,
                                    rx as u32,
                                    sy as u32,
                                    Rgba::new(0xF0, 0xCE, 0x78, 175),
                                );
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn normalize_overworld_weather(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("clear") {
        None
    } else {
        Some(s.to_string())
    }
}

pub(crate) fn parse_ambient_tint_str(raw: &str) -> Option<Rgba> {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("clear") {
        return None;
    }
    match s.to_ascii_lowercase().as_str() {
        "night" | "midnight" => return Some(Rgba::new(0x10, 0x18, 0x48, 96)),
        "sunset" | "dusk" | "evening" => return Some(Rgba::new(0x96, 0x3C, 0x18, 72)),
        "dawn" | "morning" => return Some(Rgba::new(0x68, 0x48, 0x80, 52)),
        "fog" | "mist" => return Some(Rgba::new(0xC8, 0xD4, 0xDC, 68)),
        "cave" | "dark" => return Some(Rgba::new(0x08, 0x0A, 0x14, 120)),
        _ => {}
    }
    let hex = s.strip_prefix('#').unwrap_or(s);
    if !hex.is_ascii() {
        return None;
    }
    if hex.len() == 6 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Rgba::new(r, g, b, 80));
    }
    if hex.len() == 8 {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
        return Some(Rgba::new(r, g, b, a));
    }
    None
}

pub(crate) fn parse_ambient_tint_args(args: &[serde_json::Value]) -> Option<Rgba> {
    if args.len() >= 3 {
        let num = |i: usize, def: u8| -> Option<u8> {
            match args.get(i) {
                Some(serde_json::Value::Number(n)) => {
                    Some(n.as_f64().unwrap_or(0.0).round().clamp(0.0, 255.0) as u8)
                }
                None => Some(def),
                _ => None,
            }
        };
        if let (Some(r), Some(g), Some(b), Some(a)) = (num(0, 0), num(1, 0), num(2, 0), num(3, 80))
        {
            return Some(Rgba::new(r, g, b, a));
        }
    }
    args.first()
        .and_then(|v| v.as_str())
        .and_then(parse_ambient_tint_str)
}

fn apply_fullscreen_tint(fb: &mut FrameBuffer, tint: Rgba) {
    if tint.a == 0 {
        return;
    }
    let a = u16::from(tint.a);
    let inv = 255 - a;
    let tr = u16::from(tint.r) * a;
    let tg = u16::from(tint.g) * a;
    let tb = u16::from(tint.b) * a;
    for px in fb.data.chunks_exact_mut(4) {
        px[0] = ((tr + u16::from(px[0]) * inv + 127) / 255) as u8;
        px[1] = ((tg + u16::from(px[1]) * inv + 127) / 255) as u8;
        px[2] = ((tb + u16::from(px[2]) * inv + 127) / 255) as u8;
    }
}

fn blit_scaled_image(
    fb: &mut FrameBuffer,
    img: &BattleSprite,
    dst_x: u32,
    dst_y: u32,
    dst_w: u32,
    dst_h: u32,
) {
    if img.frame_w == 0 || img.frame_h == 0 || dst_w == 0 || dst_h == 0 {
        return;
    }
    let fb_w = fb.width();
    let fb_h = fb.height();
    for dy in 0..dst_h {
        let py = dst_y + dy;
        if py >= fb_h {
            break;
        }
        let sy = (dy * img.frame_h / dst_h).min(img.frame_h - 1);
        for dx in 0..dst_w {
            let px = dst_x + dx;
            if px >= fb_w {
                break;
            }
            let sx = (dx * img.frame_w / dst_w).min(img.frame_w - 1);
            let idx = ((sy * img.sheet_w + sx) * 4) as usize;
            if let Some(c) = img.pixels.get(idx..idx + 4) {
                blend_pixel(fb, px, py, Rgba::new(c[0], c[1], c[2], c[3]));
            }
        }
    }
}

fn draw_procedural_title_backdrop(fb: &mut FrameBuffer, frame_count: u64) {
    let sw = fb.width();
    let sh = fb.height();
    let horizon = sh * 62 / 100;
    // Vertical twilight gradient sky.
    for y in 0..horizon {
        let t = y as u32 * 255 / horizon.max(1);
        let r = (0x12 + (t * 0x28 / 255)) as u8;
        let g = (0x16 + (t * 0x22 / 255)) as u8;
        let b = (0x34 + (t * 0x38 / 255)) as u8;
        fb.fill_rect(0, y, sw, 1, Rgba::rgb(r, g, b));
    }
    // Twinkling stars.
    for i in 0..28u32 {
        let sx = (i.wrapping_mul(97) + 17) % sw.max(1);
        let sy = (i.wrapping_mul(53) + 11) % horizon.saturating_sub(16).max(1);
        let blink = ((frame_count as u32 / 16) + i).is_multiple_of(5);
        let col = if blink {
            Rgba::rgb(0xFF, 0xF8, 0xB0)
        } else {
            Rgba::rgb(0xB8, 0xC8, 0xE8)
        };
        fb.set_pixel(sx, sy, col);
    }
    // Distant mountain silhouettes & lush rolling foreground.
    for x in 0..sw {
        let peak1 = ((x as i32 * 3 / 7 + 18) % 36 - 18).abs() as u32;
        let m_top = horizon.saturating_sub(10 + peak1);
        if horizon > m_top {
            fb.fill_rect(x, m_top, 1, horizon - m_top, Rgba::rgb(0x1E, 0x24, 0x42));
        }
    }
    fb.fill_rect(0, horizon, sw, sh - horizon, Rgba::rgb(0x16, 0x2A, 0x24));
    fb.fill_rect(0, horizon, sw, 2, Rgba::rgb(0x38, 0x5C, 0x50));
}
