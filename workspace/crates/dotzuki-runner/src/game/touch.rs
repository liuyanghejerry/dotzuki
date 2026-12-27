//! Touch input for the zero-Rust player. The same layout paints the buttons
//! and resolves a tap, including when a wrapped label takes several rows.
use super::menu::{MenuView, SaveSlotMode, ShopView};
use super::*;
use dotzuki_engine::render::DirtyRegion;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tap {
    Advance,
    Start,
    Back,
    Right,
    Choose(usize),
    Page(usize),
    Talk(Direction),
}

// The host sees labels, never executable commands. It returns an index and
// the revision it actually displayed. All checks still run in update().
#[derive(Default, PartialEq, serde::Serialize)]
struct Panel {
    kind: &'static str,
    text: String,
    rows: Vec<String>,
    selected: usize,
    enabled: bool,
    back: bool,
    extra: Option<&'static str>,
    advance: bool,
}

#[derive(Default)]
pub(super) struct PanelState {
    revision: u32,
    current: Panel,
    json: String,
}

impl RunnerGame {
    /// Move standard dialogue, choices, battle and shop/menu UI out of the
    /// framebuffer. The opt-in host must render the panel and forward actions.
    pub fn enable_touch_panel(&mut self) {
        if self.panel.is_none() {
            self.set_touch_ui(true);
            self.cancel_pointer_input();
            self.panel = Some(PanelState::default());
            self.retained.invalidate();
            self.refresh_panel(false);
        }
    }

    /// JSON snapshot, only when it differs from the host's revision (initially 0).
    pub fn touch_panel(&self, after: u32) -> Option<&str> {
        let panel = self.panel.as_ref()?;
        (panel.revision != after).then_some(&panel.json)
    }

    pub(super) fn refresh_panel(&mut self, consumed: bool) {
        let mut next = self.touch_menu().unwrap_or_default();
        next.kind = match &self.mode {
            Mode::Title(s) => {
                if let Some(note) = &s.note {
                    next.text.clone_from(note);
                    next.advance = true;
                } else {
                    next.text = self.project.manifest().name.clone();
                }
                "title"
            }
            Mode::Choice(s) => {
                next.text.clone_from(&s.context_text);
                "choice"
            }
            Mode::Text(_) | Mode::Whiteout(_) if self.dialogue_text().is_some() => {
                next.text = self.dialogue_text().unwrap_or_default().into();
                next.advance = true;
                "dialogue"
            }
            Mode::Battle(s) => {
                next.text = s
                    .battle
                    .current_line()
                    .unwrap_or_else(|| s.battle.command_prompt())
                    .into();
                next.advance = !s.battle.in_menu();
                "battle"
            }
            Mode::Menu(_) | Mode::Shop(_) => {
                next.text = self.panel_prompt();
                next.advance = next.rows.is_empty() && !next.back;
                if matches!(self.mode, Mode::Menu(_)) {
                    "menu"
                } else {
                    "shop"
                }
            }
            _ if self.can_open_menu() => "map",
            _ => "idle",
        };
        let Some(state) = self.panel.as_mut() else {
            return;
        };
        // Consecutive pages may have identical text. A confirmed action
        // still retires the old target, even when its label is unchanged.
        if consumed || state.revision == 0 || next != state.current {
            self.host.cancel_contacts();
            state.revision = state.revision.wrapping_add(1).max(1);
            state.current = next;
            state.json = serde_json::json!({
                "revision": state.revision,
                "panel": state.current,
            })
            .to_string();
        }
    }

    /// Nonnegative values select a row. -1 continues, -2 goes back, -3
    /// invokes the contextual command, -4 opens the map menu.
    pub fn panel_action(&mut self, revision: u32, action: i32) -> bool {
        let Some(state) = self.panel.as_ref() else {
            return false;
        };
        if self.host.modal()
            || self.host.device.editing()
            || !self.host.device.active()
            || revision != state.revision
            || self.pending_tap.is_some()
            || self.transition.is_some()
            || self.flash != 0
        {
            return false;
        }
        let panel = &state.current;
        self.pending_tap = Some(match action {
            -1 if panel.advance => Tap::Advance,
            -2 if panel.back => Tap::Back,
            -3 if panel.extra.is_some() => Tap::Right,
            -4 if panel.kind == "map" && self.can_open_menu() => Tap::Start,
            n if panel.enabled && (n as usize) < panel.rows.len() => Tap::Choose(n as usize),
            _ => return false,
        });
        true
    }

    /// True when a host's Menu button can open the overworld pause menu.
    pub fn can_open_menu(&self) -> bool {
        matches!(self.mode, Mode::Overworld) && self.map.is_some() && self.transition.is_none()
    }

    /// Enable larger, centered menus and direct interaction in [`Self::tap`].
    /// Hosts should select the layout before drawing the first frame.
    pub fn set_touch_ui(&mut self, enabled: bool) {
        if self.touch_ui != enabled {
            self.cancel_pointer_input();
            self.touch_ui = enabled;
            self.panel = None;
            self.retained.invalidate();
        }
    }

    /// Handle one stationary, single-finger tap in framebuffer pixels. Outside
    /// the touch layout this preserves [`Self::click_to_move`]'s map-only behavior.
    /// A UI action takes effect on the next update and can be cancelled until then.
    pub fn tap(&mut self, x: f32, y: f32) -> bool {
        if self.host.modal() || self.host.device.editing() || !self.host.device.active() {
            return false;
        }
        if !self.touch_ui {
            return self.click_to_move(x, y);
        }
        if (self.panel.is_some() && !matches!(self.mode, Mode::Overworld))
            || self.transition.is_some()
            || self.flash > 0
            || self.pending_tap.is_some()
            || !(0.0..self.screen_w as f32).contains(&x)
            || !(0.0..self.screen_h as f32).contains(&y)
        {
            return false;
        }
        let (px, py) = (x as u32, y as u32);
        let dialog_ty = dialog_area_for(self.screen_w, self.screen_h).ty;
        let advance = (py >= dialog_ty * 8).then_some(Tap::Advance);
        self.pending_tap = match &self.mode {
            Mode::Overworld => {
                let talk = self
                    .npc_at_pixel(x, y)
                    .and_then(|(tx, ty)| self.adjacent_facing(tx, ty));
                let Some(facing) = talk else {
                    return self.click_to_move(x, y);
                };
                Some(Tap::Talk(facing))
            }
            Mode::Text(_) => advance,
            Mode::Whiteout(s) if s.blackout == 0 => advance,
            Mode::Menu(s) if matches!(s.view, MenuView::Note { .. }) => advance,
            Mode::Shop(s) if s.note.is_some() => advance,
            Mode::Title(s) if s.note.is_some() => advance,
            Mode::Battle(s) if !s.battle.in_menu() => advance,
            _ => self.touch_list().and_then(|list| list.hit(px, py)),
        };
        self.pending_tap.is_some()
    }

    /// Discard a pending tap and stop navigation when the host loses input.
    pub fn cancel_pointer_input(&mut self) {
        self.host.cancel_contacts();
        self.pending_tap = None;
        self.cancel_navigation();
    }

    // A real button edge wins the frame. Use a one-frame edge for the
    // normal mode handler so a tap cannot bypass a purchase or battle check,
    // modify the host's held state, or also activate the next screen.
    pub(super) fn consume_tap(&mut self, input: &InputState) -> Option<InputState> {
        let tap = self.pending_tap.take()?;
        if input.any_just_pressed() {
            return None;
        }
        let button = match tap {
            Tap::Talk(facing) if matches!(self.mode, Mode::Overworld) && !input.any_held() => {
                self.cancel_navigation();
                self.actor.set_facing(facing);
                GbButton::A
            }
            Tap::Talk(_) => return None,
            Tap::Start => GbButton::Start,
            Tap::Advance => GbButton::A,
            Tap::Back => GbButton::B,
            Tap::Right => GbButton::Right,
            Tap::Choose(row) | Tap::Page(row) => {
                match &mut self.mode {
                    Mode::Title(s) => s.cursor = row,
                    Mode::Choice(s) => s.cursor = row,
                    Mode::Menu(s) => {
                        s.cursor = row;
                        if matches!(s.view, super::menu::MenuView::Party) {
                            if let Some(cache) = &s.party_cache {
                                if let Some(idx) = cache
                                    .member_spans
                                    .iter()
                                    .position(|&(start, end)| row >= start && row < end)
                                {
                                    s.party_member = idx;
                                }
                            }
                        }
                    }
                    Mode::Shop(s) => s.cursor = row,
                    Mode::Battle(s) => s.battle.set_menu_cursor(row),
                    _ => return None,
                }
                if matches!(tap, Tap::Page(_)) {
                    return None;
                }
                GbButton::A
            }
        };
        Some(InputState::from_explicit_channels(
            input.raw_current(),
            input.raw_previous(),
            button.bit_mask(),
        ))
    }

    pub(super) fn touch_list(&self) -> Option<TouchList> {
        if !self.touch_ui || self.panel.is_some() {
            return None;
        }
        let menu = self.touch_menu()?;
        let mut list = TouchList::new_for(
            &menu.rows,
            menu.selected,
            menu.back,
            menu.enabled,
            &self.lang,
            self.screen_w,
            self.screen_h,
        );
        if let Some(label) = menu.extra {
            let box_w = WIDTH.min(self.screen_w.saturating_sub(8)).max(64);
            let left = self.screen_w.saturating_sub(box_w) / 2;
            let dialog_ty = dialog_area_for(self.screen_w, self.screen_h).ty;
            let row_h = ROW.min(self.screen_h.saturating_sub(dialog_ty * 8 + 8).max(12));
            list.buttons.push(Button {
                x: left,
                y: dialog_ty * 8 + 8,
                w: box_w,
                h: row_h,
                lines: vec![label.into()],
                action: Some(Tap::Right),
            });
        }
        Some(list)
    }

    fn touch_menu(&self) -> Option<Panel> {
        let make = |rows: Vec<String>, selected, back, enabled| {
            Some(Panel {
                rows,
                selected,
                back,
                enabled,
                ..Panel::default()
            })
        };
        let has_items = || {
            self.inventory
                .as_ref()
                .is_some_and(|inv| inv.values().any(|&n| n > 0))
        };
        match &self.mode {
            Mode::Title(s) if s.note.is_none() => make(
                self.title_lines_for(s),
                s.cursor,
                s.view != super::title::TitleSubView::Root,
                true,
            ),
            Mode::Choice(s) => make(s.options.clone(), s.cursor, false, true),
            Mode::Menu(s) => {
                let enabled = match s.view {
                    MenuView::Root
                    | MenuView::SaveSlots { .. }
                    | MenuView::ConfirmOverwriteSave { .. }
                    | MenuView::Equip { .. } => true,
                    MenuView::Party => false,
                    MenuView::Bag => has_items(),
                    MenuView::BagTarget { .. } => !self.active_party_ids().is_empty(),
                    _ => return None,
                };
                let mut list = make(
                    self.menu_lines_for(s),
                    s.cursor,
                    !matches!(s.view, MenuView::Root),
                    enabled,
                )?;
                // Right opens equipment, cycles members or toggles the slot
                // mode. Keep it separate from the page and Back controls.
                let label = match s.view {
                    MenuView::Party
                        if !self.active_party_ids().is_empty()
                            && !self.equip_slots().is_empty() =>
                    {
                        Some(("Equipment", "装备"))
                    }
                    MenuView::Equip { .. } if self.active_party_ids().len() > 1 => {
                        Some(("Next member", "下一位队员"))
                    }
                    MenuView::SaveSlots {
                        mode: SaveSlotMode::Save,
                    } => Some(("Switch to Load", "切换到读档")),
                    MenuView::SaveSlots {
                        mode: SaveSlotMode::Load,
                    } => Some(("Switch to Save", "切换到存档")),
                    _ => None,
                };
                if let Some((en, zh)) = label {
                    list.extra = Some(if self.lang == "zh" { zh } else { en });
                }
                Some(list)
            }
            Mode::Shop(s) if s.note.is_none() => {
                let enabled = match s.view {
                    ShopView::Root => true,
                    ShopView::Buy => !s.items.is_empty(),
                    ShopView::Sell => has_items(),
                };
                make(
                    self.shop_rows(s),
                    s.cursor,
                    s.view != ShopView::Root,
                    enabled,
                )
            }
            Mode::Battle(s) if s.battle.in_menu() => {
                let battle = &s.battle;
                let items = battle.menu_items();
                if items.is_empty() {
                    let empty = if self.lang == "zh" {
                        "（空）"
                    } else {
                        "(empty)"
                    };
                    return make(vec![empty.into()], 0, battle.can_go_back(), false);
                }
                make(items, battle.cursor(), battle.can_go_back(), true)
            }
            _ => None,
        }
    }

    // Reserve the dialogue arrow for boxes that can advance.
    pub(super) fn draw_prompt(&self, fb: &mut FrameBuffer, text: &str) {
        let mut config = dialog_config_for(fb.width, fb.height);
        if self.touch_ui {
            config.cursor.tile = None;
        }
        let theme = self.project.ui_theme();
        let mut painter = FrameBufferPainter::new(fb).with_box_bg(theme.box_bg);
        draw_dialog_styled(
            text,
            &[config],
            theme.box_border,
            theme.box_ink,
            theme.box_cursor,
            &mut painter,
        );
    }
}

// Stay between the thumb clusters and leave room for the money header and
// dialogue. Up to four rows, plus a shared strip for Back and page controls.
const WIDTH: u32 = 180;
#[allow(dead_code)]
const LEFT: u32 = (SCREEN_W as u32 - WIDTH) / 2;
#[allow(dead_code)]
const BOTTOM: u32 = DIALOG_AREA.ty * 8 - 8;
const ROW: u32 = 32;
const PAGE: u32 = ROW * 4;
const MAX_LINES: usize = (PAGE / ROW * 2) as usize;
// In a compact landscape window the pad and B key can cover the ends of
// the list. Keep the separate page controls closer to the center.
const PAGER_WIDTH: u32 = 120;

pub(super) fn draw_header(fb: &mut FrameBuffer, title: &str) {
    let w = embedded_font::measure_text(title);
    let box_w = WIDTH.min(fb.width.saturating_sub(8)).max(64);
    let left = fb.width.saturating_sub(box_w) / 2;
    fb.fill_rect(left, 2, box_w, 20, Rgba::rgb(25, 38, 51));
    embedded_font::draw_text(title, fb.width.saturating_sub(w) / 2, 6, Rgba::WHITE, fb);
}

#[allow(dead_code)]
pub(super) fn list_damage(with_dialogue: bool) -> DirtyRegion {
    list_damage_for(with_dialogue, SCREEN_W as u32, SCREEN_H as u32)
}

pub(super) fn list_damage_for(with_dialogue: bool, screen_w: u32, screen_h: u32) -> DirtyRegion {
    let bottom = (dialog_area_for(screen_w, screen_h).ty * 8).saturating_sub(8);
    let top = if bottom >= PAGE + ROW {
        bottom.saturating_sub(PAGE + ROW)
    } else {
        0
    };
    let box_w = WIDTH.min(screen_w.saturating_sub(8)).max(64);
    let left = screen_w.saturating_sub(box_w) / 2;
    if with_dialogue {
        DirtyRegion::new(0, top as i32, screen_w, screen_h.saturating_sub(top))
    } else {
        DirtyRegion::new(left as i32, top as i32, box_w, bottom.saturating_sub(top))
    }
}

struct Button {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    lines: Vec<String>,
    action: Option<Tap>,
}

pub(super) struct TouchList {
    buttons: Vec<Button>,
    cursor: usize,
    scale: u32,
}

impl TouchList {
    #[cfg(test)]
    fn new(items: &[String], cursor: usize, back: bool, enabled: bool, lang: &str) -> Self {
        Self::new_for(
            items,
            cursor,
            back,
            enabled,
            lang,
            SCREEN_W as u32,
            SCREEN_H as u32,
        )
    }

    fn new_for(
        items: &[String],
        cursor: usize,
        back: bool,
        enabled: bool,
        lang: &str,
        screen_w: u32,
        screen_h: u32,
    ) -> Self {
        let box_w = WIDTH.min(screen_w.saturating_sub(8)).max(64);
        let label_w = box_w.saturating_sub(36).max(24);
        let left = screen_w.saturating_sub(box_w) / 2;
        let bottom = (dialog_area_for(screen_w, screen_h).ty * 8).saturating_sub(8);
        // At 320×240 (`bottom = 184 >= 160`) keep exact `ROW = 32, PAGE = 128`
        // geometry; on compact viewports (e.g. 160×144 where `bottom = 88`),
        // scale row height & page budget so content rows never overlap the footer.
        let (row_h, page_cap) = if bottom >= PAGE + ROW {
            (ROW, PAGE)
        } else {
            let rh = (bottom / 4).clamp(14, ROW);
            let reserve = if back || items.len() > 1 { rh } else { 0 };
            (rh, bottom.saturating_sub(reserve).max(rh))
        };
        let cursor = cursor.min(items.len().saturating_sub(1));
        let large = row_h >= ROW
            && items
                .iter()
                .all(|s| !s.contains('\n') && embedded_font::measure_text(s) * 2 <= label_w);
        let scale = if large { 2 } else { 1 };
        let line_h = 12 * scale;
        let max_lines = ((page_cap.saturating_sub(6) / line_h).max(1) as usize).min(MAX_LINES);
        let mut buttons = Vec::new();
        let mut first = 0;
        let mut height = 0;
        let mut next = None;
        for (index, item) in items.iter().enumerate() {
            let mut lines = wrap_lines(item, label_w as usize, max_lines + 1);
            if lines.len() > max_lines {
                lines.truncate(max_lines);
                let last = &mut lines[max_lines - 1];
                while embedded_font::measure_text(last) + embedded_font::char_advance('…') > label_w
                {
                    last.pop();
                }
                last.push('…');
            }
            let min_text_h = line_h * lines.len() as u32 + 6;
            let rows_needed = (lines.len() as u32)
                .div_ceil(2)
                .max(min_text_h.div_ceil(row_h))
                .max(1);
            let h = (row_h * rows_needed).max(min_text_h).min(page_cap);
            if height + h > page_cap {
                if index > cursor {
                    next = Some(index);
                    break;
                }
                buttons.clear();
                height = 0;
                first = index;
            }
            buttons.push(Button {
                x: left,
                y: height,
                w: box_w,
                h,
                lines,
                action: enabled.then_some(Tap::Choose(index)),
            });
            height += h;
        }
        let paged = first > 0 || next.is_some();
        let footer = if paged || back { row_h } else { 0 };
        let offset_y = bottom.saturating_sub(footer + height);
        for b in &mut buttons {
            b.y += offset_y;
        }
        let zh = lang == "zh";
        let mut add = |x, w, text: &str, action| {
            buttons.push(Button {
                x,
                y: bottom.saturating_sub(row_h),
                w,
                h: row_h,
                lines: vec![text.to_owned()],
                action,
            })
        };
        let center = left + box_w / 2;
        let pager_w = PAGER_WIDTH.min(box_w);
        if paged {
            let w = pager_w / if back { 3 } else { 2 };
            add(
                center - pager_w / 2,
                w,
                if zh { "上一页" } else { "Prev" },
                first.checked_sub(1).map(Tap::Page),
            );
            add(
                center + pager_w / 2 - w,
                w,
                if zh { "下一页" } else { "Next" },
                next.map(Tap::Page),
            );
        }
        if back {
            let w = if paged { pager_w / 3 } else { box_w };
            add(
                center - w / 2,
                w,
                if zh { "返回" } else { "Back" },
                Some(Tap::Back),
            );
        }
        Self {
            buttons,
            cursor,
            scale,
        }
    }

    fn hit(&self, x: u32, y: u32) -> Option<Tap> {
        self.buttons
            .iter()
            .find(|b| (b.x..b.x + b.w).contains(&x) && (b.y..b.y + b.h).contains(&y))?
            .action
    }

    pub(super) fn draw(&self, fb: &mut FrameBuffer) {
        let ink = Rgba::rgb(25, 38, 51);
        for b in &self.buttons {
            let selected = b.action == Some(Tap::Choose(self.cursor));
            let (fill, color) = if selected {
                (Rgba::rgb(31, 98, 111), Rgba::WHITE)
            } else if b.action.is_none() {
                (Rgba::rgb(210, 216, 218), Rgba::rgb(80, 90, 99))
            } else if matches!(b.action, Some(Tap::Choose(_))) {
                (Rgba::rgb(248, 246, 232), ink)
            } else {
                (Rgba::rgb(50, 67, 87), Rgba::WHITE)
            };
            // Stepped corners and a one-pixel lower edge at the native resolution.
            fb.fill_rect(b.x + 3, b.y + 1, b.w - 6, b.h - 2, ink);
            fb.fill_rect(b.x + 1, b.y + 3, b.w - 2, b.h - 6, ink);
            fb.fill_rect(b.x + 3, b.y + 2, b.w - 6, b.h - 5, fill);
            fb.fill_rect(b.x + 2, b.y + 4, b.w - 4, b.h - 9, fill);
            if selected {
                embedded_font::draw_char(
                    '▶',
                    b.x + 8,
                    b.y + (b.h / 2).saturating_sub(7),
                    color,
                    fb,
                );
            }
            let scale = if matches!(b.action, Some(Tap::Choose(_))) {
                self.scale
            } else {
                1
            };
            let line_h = 12 * scale;
            let text_h = line_h * b.lines.len() as u32;
            let mut y = (b.y + b.h.saturating_sub(text_h) / 2).saturating_sub(1);
            for line in &b.lines {
                let w = embedded_font::measure_text_scaled(line, scale);
                embedded_font::draw_text_scaled(
                    line,
                    b.x + b.w.saturating_sub(w) / 2,
                    y,
                    scale,
                    color,
                    fb,
                );
                y += line_h;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_rows_keep_their_item_and_paging_never_confirms() {
        let items = vec![
            "拆开信封".to_owned(),
            "信".repeat(36),
            "Three".into(),
            "Four".into(),
        ];
        let list = TouchList::new(&items, 0, true, true, "zh");
        assert_eq!(list.hit(LEFT - 1, 42), None);
        assert_eq!(list.hit(LEFT + WIDTH, 42), None);
        assert_eq!(list.hit(LEFT, 24), Some(Tap::Choose(0)));
        assert_eq!(list.hit(160, 56), Some(Tap::Choose(1)));
        assert_eq!(list.hit(160, 119), Some(Tap::Choose(1)));
        assert_eq!(list.hit(160, 120), Some(Tap::Choose(2)));
        assert_eq!(list.hit(120, 168), None);
        assert_eq!(list.hit(160, 168), Some(Tap::Back));
        assert_eq!(list.hit(200, 168), Some(Tap::Page(3)));
        assert_eq!(list.hit(220, 168), None);
        let last = TouchList::new(&items, 3, true, true, "zh");
        assert_eq!(last.hit(120, 168), Some(Tap::Page(2)));
        assert_eq!(last.hit(200, 168), None);
        assert_eq!(last.hit(160, 136), Some(Tap::Choose(3)));
        assert_eq!(last.hit(160, 104), None);
    }

    #[test]
    fn compact_160x144_viewport_keeps_footer_clear_of_content_rows() {
        let items = vec![
            "One".to_string(),
            "Two".to_string(),
            "Three".to_string(),
            "Four".to_string(),
        ];
        let list = TouchList::new_for(&items, 0, true, true, "en", 160, 144);
        let footer_btns: Vec<&Button> = list
            .buttons
            .iter()
            .filter(|b| !matches!(b.action, Some(Tap::Choose(_))))
            .collect();
        let row_btns: Vec<&Button> = list
            .buttons
            .iter()
            .filter(|b| matches!(b.action, Some(Tap::Choose(_))))
            .collect();
        assert!(!footer_btns.is_empty());
        assert!(!row_btns.is_empty());
        for r in &row_btns {
            for f in &footer_btns {
                assert!(
                    r.y + r.h <= f.y,
                    "row ({}..{}) overlaps footer ({}..{}) on 160x144",
                    r.y,
                    r.y + r.h,
                    f.y,
                    f.y + f.h
                );
            }
        }
        // Back button must be directly clickable!
        let back_btn = footer_btns
            .iter()
            .find(|b| b.action == Some(Tap::Back))
            .expect("Back button present");
        assert_eq!(
            list.hit(back_btn.x + back_btn.w / 2, back_btn.y + back_btn.h / 2),
            Some(Tap::Back)
        );
    }

    #[test]
    fn compact_viewports_size_and_draw_wrapped_labels_without_underflow() {
        let items = vec![
            "A wrapped two-line menu label on compact GB viewport".to_string(),
            "信".repeat(28),
            "Short".to_string(),
        ];
        for (sw, sh) in [(160u32, 144u32), (128u32, 96u32)] {
            let list = TouchList::new_for(&items, 0, true, true, "en", sw, sh);
            for b in &list.buttons {
                if matches!(b.action, Some(Tap::Choose(_))) && b.lines.len() >= 2 {
                    assert!(
                        b.h >= 12 * b.lines.len() as u32,
                        "button height {} must hold {} wrapped lines on {sw}x{sh}",
                        b.h,
                        b.lines.len()
                    );
                }
            }
            let mut fb = FrameBuffer::new(
                dotzuki_engine::render_config::RenderConfig::new(sw, sh),
                Rgba::BLACK,
            );
            list.draw(&mut fb);
        }
    }

    #[test]
    fn canonical_24x32_walk_sheets_preserve_4col_and_5col_frame_boundaries() {
        use crate::game::{detect_walk_frame_size, WalkSheetMeta};
        assert_eq!(
            detect_walk_frame_size(72, 128, WalkSheetMeta::default()),
            (24, 32)
        );
        assert_eq!(
            detect_walk_frame_size(96, 128, WalkSheetMeta::default()),
            (24, 32)
        );
        assert_eq!(
            detect_walk_frame_size(120, 128, WalkSheetMeta::default()),
            (24, 32)
        );
        // 5-column square walk+run sheets (16×16, 24×24, 32×32, 48×48) must
        // resolve to square frames before 3-col / 4-col divisibility fallbacks.
        assert_eq!(
            detect_walk_frame_size(80, 64, WalkSheetMeta::default()),
            (16, 16)
        );
        assert_eq!(
            detect_walk_frame_size(120, 96, WalkSheetMeta::default()),
            (24, 24)
        );
        assert_eq!(
            detect_walk_frame_size(160, 128, WalkSheetMeta::default()),
            (32, 32)
        );
        assert_eq!(
            detect_walk_frame_size(240, 192, WalkSheetMeta::default()),
            (48, 48)
        );
    }
}
