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
