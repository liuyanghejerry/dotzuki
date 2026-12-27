impl RunnerGame {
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

