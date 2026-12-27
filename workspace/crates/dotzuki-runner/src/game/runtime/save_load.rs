impl RunnerGame {
    // ── save/load ───────────────────────────────────────────────────────────

    /// Resume a save: seed the persistent flags, load its map and place the
    /// player at the saved tile (falling back to the spawn scan when that
    /// tile has become occupied). The opening dispatch is **skipped** on
    /// resume — the player is continuing, not entering; the restored
    /// `__played_main_*` flags keep `main` from replaying on later entries.
    ///
    /// Flags are restored from any valid save (they are the only resumable
    /// state of a dialogue-only project). Returns `false` — fresh boot —
    /// when the saved map can't be loaded.
    fn resume_from(&mut self, save: GameSave) -> bool {
        let saved_map = match &save.map {
            Some(id) => match self.project.load_map(id) {
                Ok(map) => Some(map),
                Err(e) => {
                    log::warn!("save: saved map '{id}' failed to load ({e:#})");
                    return false;
                }
            },
            None if self.project.map_ids().is_empty() => None,
            None => {
                log::warn!("save: save names no map on a map-based project — keeping current state");
                return false;
            }
        };
        self.transition = None;
        self.flash = 0;
        self.joy_ignore = 0;
        self.cancel_active_approach();
        self.cancel_navigation();
        self.cancel_pointer_input();
        self.retained.invalidate();
        self.audio.clear_bgm_stack();
        self.stop_music_if_unscored(saved_map.as_ref());
        self.mounted_ui.clear();
        self.pending_scenes.clear();
        self.opening_dispatch_pending = false;
        self.pending_whiteout = false;
        self.pending_portrait = None;
        self.pending_weather = None;
        self.scripted_weather = normalize_overworld_weather(save.scripted_weather.as_deref());
        self.overworld_weather = self.scripted_weather.clone();
        self.scripted_ambient_tint = save
            .scripted_ambient_tint
            .map(|[r, g, b, a]| Rgba::new(r, g, b, a));
        self.ambient_tint = self.scripted_ambient_tint;
        self.flags = Rc::new(save.flags);
        self.vars = save.vars;
        self.completed_storylines = save.completed_storylines;
        self.active_scene = None;
        self.active_storyline = None;
        self.active_storyline_failed = false;
        self.play_time_base_secs = save.play_time_secs;
        self.frame_count = 0;
        self.heal_point = save.heal_point;
        self.party_roster = save.party_roster;
        self.object_states = save.object_states;
        // v2 fields: a v1 save (or a v2 save that never battled) has neither —
        // the first battle then starts from the records / starting counts.
        self.party_state = save.party.map(|party| {
            party
                .into_iter()
                .map(|m| PartyMemberState {
                    id: m.id,
                    hp: m.hp,
                    mp: m.mp,
                    status: m.status,
                    level: m.level,
                    level_explicit: m.level_explicit,
                    exp: m.exp,
                    equipment: m.equipment,
                })
                .collect()
        });
        self.inventory = save.inventory;
        self.money = save.money.unwrap_or_else(|| {
            self.project
                .manifest()
                .shop
                .as_ref()
                .map(|s| s.start_money)
                .unwrap_or(DEFAULT_START_MONEY)
        });
        self.restore_mounted_ui(&save.mounted_ui);
        let Some(map) = saved_map else {
            log::info!("save: restored state (dialogue-only project)");
            self.pending_scenes.clear();
            self.opening_dispatch_pending = false;
            if let Ok(scene) = self.project.entry_scene_name().map(str::to_string) {
                if !self.activate(&scene, "main") {
                    self.mode = Mode::Idle;
                }
            } else {
                self.mode = Mode::Idle;
            }
            return true;
        };
        let (x, y) = (save.player.x, save.player.y);
        let facing = parse_facing(&save.player.facing);
        let level = save.player.level.min((map.level_count() - 1) as u8);
        self.resume_on_map(map, (x, y), facing, level, &save.npc_states);
        if let Some(active_w) = normalize_overworld_weather(save.active_weather.as_deref()) {
            self.overworld_weather = Some(active_w);
        }
        if let Some(active_t) = save
            .active_ambient_tint
            .map(|[r, g, b, a]| Rgba::new(r, g, b, a))
        {
            self.ambient_tint = Some(active_t);
        }
        self.mode = Mode::Overworld;
        true
    }

    fn export_npc_states(&self) -> Vec<crate::save::NpcStateSave> {
        let Some(map) = &self.map else {
            return Vec::new();
        };
        map.objects()
            .npcs
            .iter()
            .enumerate()
            .zip(&self.npc_states)
            .filter_map(|((index, def), state)| {
                let (x, y) = state.actor.tile();
                let facing = facing_name(state.actor.facing());
                let def_facing = facing_name(parse_facing(&def.facing));
                if (x, y) == (def.x, def.y) && facing == def_facing && state.patrol_idx == 0 {
                    return None;
                }
                Some(crate::save::NpcStateSave {
                    id: def.id,
                    index: Some(index),
                    x,
                    y,
                    facing: facing.to_string(),
                    patrol_idx: state.patrol_idx,
                })
            })
            .collect()
    }

    /// Install `map` during save restoration, restoring saved live NPC states
    /// and relocating any conflicting autonomous NPC away from a walkable
    /// `spawn` tile so saving on a wandering/patrolling NPC's authored spawn
    /// tile round-trips the player's position cleanly (including legacy saves
    /// without `npcStates`).
    fn resume_on_map(
        &mut self,
        map: RuntimeMap,
        spawn: (i32, i32),
        facing: Direction,
        level: u8,
        saved_npcs: &[crate::save::NpcStateSave],
    ) {
        let tile = map.tile_size().0 as i32;
        self.camera.clamp_to_bounds(Rect::new(
            0.0,
            0.0,
            map.pixel_width() as f32,
            map.pixel_height() as f32,
        ));
        self.retained.invalidate();
        self.install_map(map);

        // 1. Apply persisted live NPC positions/facings when valid on the loaded map,
        //    checking collisions against BOTH stationary/unmatched visible NPCs (already
        //    finalized at their authored tiles) and previously placed matched NPCs.
        if !saved_npcs.is_empty() {
            let mut needs_displace = Vec::new();
            if let Some(loaded_map) = &self.map {
                let npcs = &loaded_map.objects().npcs;
                let mut matched_override: Vec<Option<&crate::save::NpcStateSave>> =
                    vec![None; npcs.len()];
                for ns in saved_npcs {
                    let target_idx = ns
                        .index
                        .filter(|&i| {
                            i < npcs.len()
                                && matched_override[i].is_none()
                                && npcs[i].id == ns.id
                        })
                        .or_else(|| {
                            (0..npcs.len())
                                .find(|&i| matched_override[i].is_none() && npcs[i].id == ns.id)
                        });
                    if let Some(idx) = target_idx {
                        matched_override[idx] = Some(ns);
                    }
                }

                let mut occupied = std::collections::HashSet::new();
                for (j, def) in npcs.iter().enumerate() {
                    if matched_override[j].is_none()
                        && Self::npc_visible_in(loaded_map.id(), def, &self.object_states)
                    {
                        occupied.insert((def.x, def.y));
                    }
                }

                for (idx, opt_ns) in matched_override.into_iter().enumerate() {
                    let Some(ns) = opt_ns else {
                        continue;
                    };
                    let def = &npcs[idx];
                    let is_visible =
                        Self::npc_visible_in(loaded_map.id(), def, &self.object_states);
                    let is_autonomous = Self::npc_can_move_off_spawn(def);
                    let on_warp = is_autonomous
                        && loaded_map
                            .objects()
                            .warps
                            .iter()
                            .any(|w| (w.x, w.y) == (ns.x, ns.y) && !w.dest_map.is_empty());
                    let npc_clash = is_visible && occupied.contains(&(ns.x, ns.y));
                    let restored_facing = parse_facing(&ns.facing);
                    if let Some(state) = self.npc_states.get_mut(idx) {
                        if !loaded_map.is_blocked(ns.x, ns.y) && !on_warp && !npc_clash {
                            state.actor.place(ns.x, ns.y, restored_facing);
                            if is_visible {
                                occupied.insert((ns.x, ns.y));
                            }
                        } else {
                            state.actor.set_facing(restored_facing);
                            let default_tile = (def.x, def.y);
                            if is_visible {
                                if !loaded_map.is_blocked(default_tile.0, default_tile.1)
                                    && !occupied.contains(&default_tile)
                                {
                                    occupied.insert(default_tile);
                                } else if is_autonomous {
                                    needs_displace.push(idx);
                                }
                            }
                        }
                        if !def.patrol.is_empty() {
                            state.patrol_idx = ns.patrol_idx % def.patrol.len();
                        }
                    }
                }
            }
            for idx in needs_displace {
                let cur = self
                    .npc_states
                    .get(idx)
                    .map_or((i32::MIN, i32::MIN), |s| s.actor.tile());
                self.displace_autonomous_npc_from(idx, cur);
            }
        }

        // 2. If `spawn` is walkable on `level` and no stationary visible NPC occupies
        //    it, relocate any visible mobile/autonomous NPC currently sitting on `spawn`.
        let map_blocked = self
            .map
            .as_ref()
            .is_none_or(|m| m.is_blocked_at(level, spawn.0, spawn.1));
        if !map_blocked && !self.stationary_visible_npc_at(spawn) {
            let conflicting_auto: Vec<usize> = self
                .map
                .as_ref()
                .map(|m| {
                    (0..m.objects().npcs.len())
                        .filter(|&i| {
                            Self::npc_can_move_off_spawn(&m.objects().npcs[i])
                                && self.is_npc_visible(i)
                                && self
                                    .npc_states
                                    .get(i)
                                    .is_some_and(|s| s.actor.tile() == spawn)
                        })
                        .collect()
                })
                .unwrap_or_default();
            for idx in conflicting_auto {
                self.displace_autonomous_npc_from(idx, spawn);
            }
        }

        let (final_spawn, final_level) = if map_blocked || self.any_visible_live_npc_at(spawn) {
            let fallback = self.find_spawn_avoiding_live_npcs();
            if let Some(m) = &self.map {
                log::warn!(
                    "map {}: tile {spawn:?} on level {level} is blocked, using {fallback:?}",
                    m.id()
                );
            }
            (fallback, 0)
        } else {
            (spawn, level)
        };

        if let Some(m) = &self.map {
            log::info!("loaded map {} @ {final_spawn:?} on level {final_level}", m.id());
        }
        let mut actor = OverworldActor::new(final_spawn.0, final_spawn.1, tile);
        actor.place(final_spawn.0, final_spawn.1, facing);
        actor.set_elevation(final_level);
        self.actor = actor;
        self.center_camera();
        self.camera.update(0.0);
    }

    fn npc_can_move_off_spawn(def: &crate::map::NpcDef) -> bool {
        let mode = def.movement.trim();
        (mode.eq_ignore_ascii_case("wander") && def.radius > 0)
            || (mode.eq_ignore_ascii_case("patrol") && !def.patrol.is_empty())
            || def.sight_range > 0
    }

    fn any_visible_live_npc_at(&self, tile: (i32, i32)) -> bool {
        let Some(map) = &self.map else {
            return false;
        };
        (0..map.objects().npcs.len()).any(|i| {
            self.is_npc_visible(i)
                && self
                    .npc_states
                    .get(i)
                    .is_some_and(|s| s.actor.tile() == tile)
        })
    }

    fn stationary_visible_npc_at(&self, tile: (i32, i32)) -> bool {
        let Some(map) = &self.map else {
            return false;
        };
        (0..map.objects().npcs.len()).any(|i| {
            !Self::npc_can_move_off_spawn(&map.objects().npcs[i])
                && self.is_npc_visible(i)
                && self
                    .npc_states
                    .get(i)
                    .is_some_and(|s| s.actor.tile() == tile)
        })
    }

    fn find_spawn_avoiding_live_npcs(&self) -> (i32, i32) {
        let Some(map) = &self.map else {
            return (0, 0);
        };
        let (cx, cy) = (map.width() as i32 / 2, map.height() as i32 / 2);
        let max_r = (map.width().max(map.height()) as i32) + 1;
        for r in 0..max_r {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs().max(dy.abs()) != r {
                        continue;
                    }
                    let (x, y) = (cx + dx, cy + dy);
                    if !map.is_blocked(x, y) && !self.any_visible_live_npc_at((x, y)) {
                        return (x, y);
                    }
                }
            }
        }
        (cx, cy)
    }

    fn displace_autonomous_npc_from(&mut self, npc_index: usize, avoid_tile: (i32, i32)) {
        let Some(map) = &self.map else {
            return;
        };
        let Some(def) = map.objects().npcs.get(npc_index) else {
            return;
        };
        let origin = (def.x, def.y);
        let is_wander = def.movement.trim().eq_ignore_ascii_case("wander");
        let wander_r = if is_wander { def.radius.max(0) } else { 0 };
        let patrol = if def.movement.trim().eq_ignore_ascii_case("patrol") {
            def.patrol.clone()
        } else {
            Vec::new()
        };

        let is_free = |this: &Self, cand: (i32, i32)| -> bool {
            let Some(m) = &this.map else {
                return false;
            };
            if cand == avoid_tile || m.is_blocked(cand.0, cand.1) {
                return false;
            }
            if m.objects()
                .warps
                .iter()
                .any(|w| (w.x, w.y) == cand && !w.dest_map.is_empty())
            {
                return false;
            }
            !(0..m.objects().npcs.len()).any(|j| {
                j != npc_index
                    && this.is_npc_visible(j)
                    && this
                        .npc_states
                        .get(j)
                        .is_some_and(|s| s.actor.tile() == cand)
            })
        };

        // 1. Prefer an authored patrol waypoint (and advance patrol_idx past it).
        for (pidx, &wp) in patrol.iter().enumerate() {
            if is_free(self, wp) {
                if let Some(state) = self.npc_states.get_mut(npc_index) {
                    let f = state.actor.facing();
                    state.actor.place(wp.0, wp.1, f);
                    state.patrol_idx = (pidx + 1) % patrol.len();
                }
                return;
            }
        }

        // 2. Next prefer tiles within `wander` Chebyshev radius of authored origin.
        if wander_r > 0 {
            for r in 1..=wander_r {
                for dy in -r..=r {
                    for dx in -r..=r {
                        if dx.abs().max(dy.abs()) != r {
                            continue;
                        }
                        let cand = (origin.0 + dx, origin.1 + dy);
                        if is_free(self, cand) {
                            if let Some(state) = self.npc_states.get_mut(npc_index) {
                                let f = state.actor.facing();
                                state.actor.place(cand.0, cand.1, f);
                            }
                            return;
                        }
                    }
                }
            }
        }

        // 3. Fallback: nearest free walkable non-warp tile around authored origin.
        let max_r = self
            .map
            .as_ref()
            .map_or(1, |m| (m.width().max(m.height()) as i32) + 1);
        for r in 1..max_r {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs().max(dy.abs()) != r {
                        continue;
                    }
                    let cand = (origin.0 + dx, origin.1 + dy);
                    if is_free(self, cand) {
                        if let Some(state) = self.npc_states.get_mut(npc_index) {
                            let f = state.actor.facing();
                            state.actor.place(cand.0, cand.1, f);
                        }
                        return;
                    }
                }
            }
        }
    }

    /// Write the current state to the save file. Called only from **stable**
    /// states — after a completed warp transition and when a scene finishes
    /// into the overworld/idle — never mid-scene or mid-warp (a suspended
    /// scene engine can't be resumed). Closing the window mid-dialogue
    /// therefore keeps the save from the last stable point. No-op when
    /// [`RunnerOptions::write_saves`] is off.
    fn write_save(&self) {
        if !self.write_saves {
            return;
        }
        self.write_save_now();
    }

    /// Write the current state to the save file, unconditionally. The Start
    /// menu's Save entry uses this — saving from the menu is always allowed,
    /// even where automatic stable-state saves are off (headless runs).
    /// No-op on WASM (no disk; the shell persists [`export_save`] output).
    ///
    /// [`export_save`]: Self::export_save
    pub(crate) fn write_save_now(&self) {
        let _ = self.write_save_slot(self.active_save_slot);
    }

    /// Whether the live runtime is in a round-trippable gameplay state where
    /// persisting a save slot will not overwrite progress with an unbooted
    /// title screen or an unresumable mid-scene/mid-battle/mid-warp snapshot.
    /// Intentionally permits `Mode::Overworld` while `self.actor.is_moving()`,
    /// where `player_location()` records the step's origin tile.
    fn can_persist_slot_save(&self) -> bool {
        if self.transition.is_some() {
            return false;
        }
        if self.map.is_none() && !self.project.map_ids().is_empty() {
            return false;
        }
        matches!(self.mode, Mode::Overworld | Mode::Menu(_) | Mode::Idle)
    }

    /// Write the current state to save slot `slot` (`0..SAVE_SLOTS`).
    /// Returns `true` when `slot` is in bounds, the game is in a persistable
    /// state, and the save wrote cleanly.
    pub(crate) fn write_save_slot(&self, slot: usize) -> bool {
        if slot >= SAVE_SLOTS {
            log::warn!("save: slot index {slot} out of range (0..{SAVE_SLOTS})");
            return false;
        }
        if !self.can_persist_slot_save() {
            log::warn!("save: rejecting slot {} write from non-persistable mode", slot + 1);
            return false;
        }
        if self.external_saves {
            return slot == 0;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let save = self.current_save();
            let path = crate::save::slot_path(&self.save_path, slot);
            match save.write_slot(&self.save_path, slot) {
                Ok(()) => {
                    log::info!("save: wrote slot {} ({})", slot + 1, path.display());
                    true
                }
                Err(e) => {
                    log::warn!(
                        "save: write slot {} ({}) failed: {e:#}",
                        slot + 1,
                        path.display()
                    );
                    false
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (&self.save_path, slot); // disk saves are native-only
            true
        }
    }

    /// Read persistent variable `name`.
    pub fn var(&self, name: &str) -> Option<&SaveVar> {
        self.vars.get(name)
    }

    /// Set persistent variable `name`.
    pub fn set_var(&mut self, name: impl Into<String>, value: SaveVar) {
        self.vars.insert(name.into(), value);
    }

    /// Total elapsed play time in seconds (loaded base + current session frames).
    pub fn play_time_secs(&self) -> u32 {
        self.play_time_base_secs
            .saturating_add((self.frame_count / 60) as u32)
    }

    /// Attach a concrete Link Play transport session (TCP, BroadcastChannel,
    /// or local in-memory pair) to this runner.
    pub fn attach_link_session(&mut self, session: crate::link::RunnerLinkSession) {
        self.link_room = Some(session.room().to_string());
        self.link_session = Some(session);
    }

    /// Currently active Link Play room id, if any.
    pub fn link_room(&self) -> Option<&str> {
        self.link_room.as_deref()
    }

    /// Mutable handle to the attached Link Play session, if any.
    pub fn link_session_mut(&mut self) -> Option<&mut crate::link::RunnerLinkSession> {
        self.link_session.as_mut()
    }

    /// Resolve the effective leader level for `save` when `GameSave::slot_meta`
    /// could not determine it from an explicit saved `"level"` alone (either
    /// because `partyRoster` placed an un-battled recruit at index 0, or
    /// because a legacy save omitted `"level"` on the leader's party entry).
    /// Mirrors `PartyMemberState::effective_saved_level` + `resolve_combatant_level`
    /// so Continue / SaveSlots previews match `MenuView::Party` and `BattleSetup`.
    fn fallback_saved_leader_level(&self, save: &GameSave) -> Option<u8> {
        if save.party.is_none() {
            return None;
        }
        let (lead_id, saved_member) = match &save.party_roster {
            Some(roster) => {
                let id = roster.first()?;
                let member = save
                    .party
                    .as_ref()
                    .and_then(|p| p.iter().find(|m| &m.id == id));
                (id.as_str(), member)
            }
            None => {
                let member = save.party.as_ref()?.first()?;
                (member.id.as_str(), Some(member))
            }
        };
        let Some(battle) = self.project.manifest().battle.as_ref() else {
            return saved_member.map(|m| m.level.max(1));
        };
        let has_levels_block = battle.levels.is_some();
        let effective_saved = saved_member.and_then(|m| {
            (has_levels_block || m.level_explicit || m.level > 1).then_some(m.level.max(1))
        });
        let Some(party_ref) = battle.party.as_ref() else {
            return effective_saved.or_else(|| saved_member.map(|m| m.level.max(1)));
        };
        let Some(party_dir) = self.project.table_dir_rel(&party_ref.table) else {
            return effective_saved.or_else(|| saved_member.map(|m| m.level.max(1)));
        };
        let Ok(rec) = self.project.records.read(&party_dir, lead_id) else {
            return effective_saved.or_else(|| saved_member.map(|m| m.level.max(1)));
        };
        let level_field = battle.levels.as_ref().map(|l| l.level_field.as_str());
        Some(crate::battle::resolve_combatant_level(
            &rec,
            level_field,
            effective_saved,
            None,
        ))
    }

    /// Inspect metadata for all built-in save slots (`0..SAVE_SLOTS`).
    pub fn save_slots(&self) -> Vec<SaveSlotMeta> {
        (0..SAVE_SLOTS)
            .map(|slot| {
                if self.external_saves {
                    let raw_staged = (slot == 0).then_some(self.external_save.as_ref()).flatten();
                    let resumable = raw_staged.filter(|s| self.is_resumable_save(s));
                    let mut meta = GameSave::slot_meta(slot, resumable);
                    if meta.lead_level.is_none() {
                        if let Some(s) = resumable {
                            meta.lead_level = self.fallback_saved_leader_level(s);
                        }
                    }
                    if raw_staged.is_some() || (slot == 0 && self.external_save_present) {
                        meta.file_exists = true;
                    }
                    return meta;
                }
                #[cfg(not(target_arch = "wasm32"))]
                let (file_exists, loaded) = {
                    let path = crate::save::slot_path(&self.save_path, slot);
                    let exists = std::fs::symlink_metadata(&path).is_ok();
                    let resumable = GameSave::load(&path).filter(|s| self.is_resumable_save(s));
                    (exists, resumable)
                };
                #[cfg(target_arch = "wasm32")]
                let (file_exists, loaded): (bool, Option<GameSave>) = (false, None);
                let mut meta = GameSave::slot_meta(slot, loaded.as_ref());
                if meta.lead_level.is_none() {
                    if let Some(s) = loaded.as_ref() {
                        meta.lead_level = self.fallback_saved_leader_level(s);
                    }
                }
                if file_exists {
                    meta.file_exists = true;
                }
                meta
            })
            .collect()
    }

    /// Save the current game state into `slot` (`0..SAVE_SLOTS`) and, on
    /// success, remember `slot` as the active save slot. Returns `false` and
    /// leaves `active_save_slot` untouched if `slot >= SAVE_SLOTS` or writing
    /// fails.
    pub fn save_to_slot(&mut self, slot: usize) -> bool {
        if slot >= SAVE_SLOTS {
            log::warn!("save: slot index {slot} out of range (0..{SAVE_SLOTS})");
            return false;
        }
        if !self.can_persist_slot_save() {
            log::warn!("save: rejecting save_to_slot({}) from non-persistable mode", slot + 1);
            return false;
        }
        if self.external_saves {
            if slot != 0 {
                return false;
            }
            self.external_save = Some(self.current_save());
            self.external_save_present = true;
            self.active_save_slot = 0;
            self.refresh_open_save_slots_cache();
            return true;
        }
        if self.write_save_slot(slot) {
            self.active_save_slot = slot;
            self.refresh_open_save_slots_cache();
            true
        } else {
            false
        }
    }

    /// Load save slot `slot` (`0..SAVE_SLOTS`) into the running game. Returns
    /// `true` when `slot` is in bounds, existed, and resumed cleanly; on any
    /// failure (out-of-range slot, empty slot, newer save version, or missing
    /// destination map) the running game's state and active save slot remain
    /// completely untouched.
    pub fn load_from_slot(&mut self, slot: usize) -> bool {
        if slot >= SAVE_SLOTS {
            log::warn!("save: slot index {slot} out of range (0..{SAVE_SLOTS})");
            return false;
        }
        if self.external_saves {
            if slot != 0 {
                return false;
            }
            let Some(save) = self.external_save.clone() else {
                return false;
            };
            let prev_slot = self.active_save_slot;
            self.active_save_slot = 0;
            let resumed = self.resume_from(save);
            if resumed {
                if self.panel.is_some() {
                    self.cancel_pointer_input();
                    self.refresh_panel(true);
                }
            } else {
                self.active_save_slot = prev_slot;
            }
            return resumed;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(save) = GameSave::load_slot(&self.save_path, slot) else {
                return false;
            };
            if save.version > SAVE_VERSION {
                log::warn!(
                    "save: slot {} is version {} (newer than {SAVE_VERSION}) — keeping current state",
                    slot + 1,
                    save.version
                );
                return false;
            }
            let prev_slot = self.active_save_slot;
            self.active_save_slot = slot;
            let resumed = self.resume_from(save);
            if resumed {
                if self.panel.is_some() {
                    self.cancel_pointer_input();
                    self.refresh_panel(true);
                }
            } else {
                self.active_save_slot = prev_slot;
            }
            resumed
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = slot;
            false
        }
    }

    /// Currently active 0-based save slot (`0..SAVE_SLOTS`).
    pub fn active_save_slot(&self) -> usize {
        self.active_save_slot
    }

    /// In-memory [`GameSave`] snapshot of the live persistent state (including
    /// any pending flag mutations inside an actively suspended scene VM).
    pub fn snapshot_save(&self) -> GameSave {
        let mut save = self.current_save();
        if let Some(vm) = self.active_scene_vm() {
            vm.overlay_live_flags(&mut save.flags);
            vm.overlay_live_completed_storylines(&mut save.completed_storylines);
        }
        save
    }

    /// Whether the player actor is currently mid-step or a map warp transition is active.
    pub fn is_player_moving(&self) -> bool {
        self.actor.is_moving() || self.transition.is_some()
    }

    /// Default walk frames for 1 unobstructed tile on the current map (`ceil(tile_w / 2)`).
    pub fn current_tile_walk_frames(&self) -> u32 {
        self.map
            .as_ref()
            .map_or(8, |m| m.tile_size().0.div_ceil(2).max(1))
    }

    /// Maximum frame budget required to finish settling one initiated tile step
    /// plus a full two-phase map warp transition (`FADE_FRAMES * 2`) with slack.
    pub fn move_settle_budget_frames(&self) -> u32 {
        self.current_tile_walk_frames()
            .saturating_add(FADE_FRAMES * 2)
            .saturating_add(16)
    }

    /// Roster-aware party details with level-grown and equipment-adjusted maxima.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn live_party_info(&self) -> Vec<menu::MemberInfo> {
        menu::party_info_with_roster(
            &self.project,
            self.party_state.as_deref(),
            self.active_party_roster(),
        )
    }

    fn player_location(&self) -> PlayerSave {
        let (mut x, mut y) = self.actor.tile();
        if self.actor.is_moving() {
            let (dx, dy) = match self.actor.facing() {
                Direction::Up => (0, -1),
                Direction::Down => (0, 1),
                Direction::Left => (-1, 0),
                Direction::Right => (1, 0),
            };
            x -= dx;
            y -= dy;
        }
        PlayerSave {
            x,
            y,
            facing: facing_name(self.actor.facing()).to_string(),
            level: self.actor.elevation(),
        }
    }

    /// The current state as a [`GameSave`] (map, player tile/facing, flags,
    /// language, party, inventory, money).
    fn current_save(&self) -> GameSave {
        GameSave {
            version: SAVE_VERSION,
            map: self.current_map_id().map(str::to_string),
            player: self.player_location(),
            heal_point: self.heal_point.clone(),
            flags: self.flags.as_ref().clone(),
            lang: Some(self.lang.clone()),
            party: self.party_state.as_ref().map(|party| {
                party
                    .iter()
                    .map(|m| PartyMemberSave {
                        id: m.id.clone(),
                        hp: m.hp,
                        mp: m.mp,
                        status: m.status.clone(),
                        level: m.level,
                        level_explicit: m.level_explicit,
                        exp: m.exp,
                        equipment: m.equipment.clone(),
                    })
                    .collect()
            }),
            inventory: self.inventory.clone(),
            money: Some(self.money),
            party_roster: self.party_roster.clone(),
            object_states: self.object_states.clone(),
            vars: self.vars.clone(),
            mounted_ui: self.export_mounted_ui(),
            completed_storylines: self.completed_storylines.clone(),
            play_time_secs: self.play_time_secs(),
            scripted_weather: self.scripted_weather.clone(),
            scripted_ambient_tint: self.scripted_ambient_tint.map(|c| [c.r, c.g, c.b, c.a]),
            active_weather: {
                let map_default = self
                    .map
                    .as_ref()
                    .and_then(|m| normalize_overworld_weather(m.objects().weather.as_deref()));
                (self.overworld_weather != map_default)
                    .then(|| self.overworld_weather.clone())
                    .flatten()
            },
            active_ambient_tint: {
                let map_default = self
                    .map
                    .as_ref()
                    .and_then(|m| m.objects().ambient_tint.as_deref())
                    .and_then(parse_ambient_tint_str);
                (self.ambient_tint != map_default)
                    .then(|| self.ambient_tint.map(|c| [c.r, c.g, c.b, c.a]))
                    .flatten()
            },
            npc_states: self.export_npc_states(),
        }
    }

    /// Serialize the current state as save JSON — the persistence bridge for
    /// the WASM shell (`localStorage`), mobile/WeChat hosts, and the editor's
    /// live Debug Drawer. Returns `None` while the game is in a transient
    /// state that cannot round-trip (title screen, a scene engine suspended on
    /// text/choice/delay/battle/shop/cutscene/approach, mandatory defeat
    /// whiteout recovery, or a warp transition mid-flight); stable states
    /// (overworld — including mid-step walking, snapped to the step's settled
    /// origin tile via `player_location()` so arrival triggers are never
    /// skipped — pause menu, and idle) always export.
    pub fn export_save(&self) -> Option<String> {
        if self.transition.is_some()
            || (self.map.is_none() && !self.project.map_ids().is_empty())
            || matches!(
                self.mode,
                Mode::Title(_)
                    | Mode::Text(_)
                    | Mode::Choice(_)
                    | Mode::Delay(_)
                    | Mode::Cutscene(_)
                    | Mode::Approach(_)
                    | Mode::Battle(_)
                    | Mode::Shop(_)
                    | Mode::Whiteout(_)
            )
        {
            return None;
        }
        Some(self.current_save().to_json())
    }

    /// Whether `save` uses a supported save format version and names a destination
    /// map (when required by the project) that loads cleanly.
    fn is_resumable_save(&self, save: &GameSave) -> bool {
        if save.version > SAVE_VERSION {
            return false;
        }
        match &save.map {
            Some(id) => self.project.load_map(id).is_ok(),
            None => self.project.map_ids().is_empty(),
        }
    }
    /// Parse and validate an external save JSON string without mutating live
    /// gameplay state when invalid.
    fn parse_valid_save(&self, json: &str) -> Option<GameSave> {
        let save = match GameSave::from_json(json) {
            Ok(save) => save,
            Err(e) => {
                log::warn!("save: import failed ({e:#}) — keeping current state");
                return None;
            }
        };
        if save.version > SAVE_VERSION {
            log::warn!(
                "save: imported save is version {} (newer than {SAVE_VERSION}) — keeping current state",
                save.version
            );
            return None;
        }
        match &save.map {
            Some(id) => {
                if let Err(e) = self.project.load_map(id) {
                    log::warn!("save: saved map '{id}' failed to load ({e:#})");
                    return None;
                }
            }
            None if self.project.map_ids().is_empty() => {}
            None => {
                log::warn!(
                    "save: save names no map on a map-based project — keeping current state"
                );
                return None;
            }
        }
        Some(save)
    }

    /// Seed an external host save at boot (`WasmRunner` / `MobileRunner`):
    /// when the boot Title Screen is active (`game.titleScreen: true`), stages
    /// the validated save behind `Continue` so returning web and mobile players
    /// still see `New Game` / `Continue` / `Options`; otherwise resumes
    /// immediately into the saved state. Returns `false` if `json` is invalid,
    /// from a newer save version, or names a map that cannot load.
    pub fn boot_external_save(&mut self, json: &str) -> bool {
        let non_empty = !json.trim().is_empty();
        let Some(save) = self.parse_valid_save(json) else {
            if non_empty && self.in_title_screen() {
                self.external_save_present = true;
                self.refresh_title_slots();
            }
            return false;
        };
        if self.in_title_screen() {
            self.external_save = Some(save);
            self.external_save_present = true;
            self.refresh_title_slots();
            return true;
        }
        let cloned = save.clone();
        let resumed = self.resume_from(save);
        if resumed {
            if self.external_saves {
                self.external_save = Some(cloned);
                self.external_save_present = true;
            }
            if self.panel.is_some() {
                self.cancel_pointer_input();
                self.refresh_panel(true);
            }
        }
        resumed
    }

    /// Restore a save produced by [`export_save`](Self::export_save) (the
    /// WASM shell's localStorage bridge). Returns `false` — the game keeps
    /// its current state — on unparseable JSON, a NEWER save version, or a
    /// saved map that no longer loads.
    pub fn import_save(&mut self, json: &str) -> bool {
        let Some(save) = self.parse_valid_save(json) else {
            return false;
        };
        let cloned = save.clone();
        let resumed = self.resume_from(save);
        if resumed {
            if self.external_saves {
                self.external_save = Some(cloned);
                self.external_save_present = true;
            }
            if self.panel.is_some() {
                self.cancel_pointer_input();
                self.refresh_panel(true);
            }
        }
        resumed
    }

}
