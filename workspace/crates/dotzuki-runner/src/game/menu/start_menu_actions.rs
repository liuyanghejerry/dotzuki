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

}
